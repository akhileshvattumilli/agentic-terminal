#![cfg(target_os = "macos")]

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use manifoldd::registry::{teardown, Registry, Session};
use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
use manifoldd::spawn::{SessionSpawner, SpawnSpec, Spawned};
use protocol::daemon_msg::{MonitorEventKind, TermSize};

const INITIAL: &[u8] = b"\x1b]133;A\x07STARTUP_PROMPT> \x1b]133;B\x07";
const PROMPT: &str = "printf '\\033]133;A\\007STARTUP_PROMPT> \\033]133;B\\007'; ";
static NEXT: AtomicU64 = AtomicU64::new(0);

// The eager path positively observes startup before returning, forcing the old attachment race.
struct InitialOutputFirst(PtySpawner);
impl SessionSpawner for InitialOutputFirst {
    fn spawn(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
        let spawned = self.0.spawn(spec)?;
        assert!(
            spawned
                .terminal
                .as_ref()
                .unwrap()
                .output()
                .wait_for(INITIAL, Duration::from_secs(3),),
            "child never produced its initial prompt"
        );
        Ok(spawned)
    }

    fn spawn_deferred(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
        self.0.spawn_deferred(spec)
    }
}

struct Shell {
    spec: SpawnSpec,
    directory: PathBuf,
}
impl Shell {
    fn new(script: String) -> Self {
        let directory = std::env::temp_dir().join(format!(
            "mac-startup-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let spec = SpawnSpec {
            program: "/usr/bin/env".into(),
            args: vec![
                format!("ZDOTDIR={}", directory.display()),
                format!("HISTFILE={}/history", directory.display()),
                format!("MANIFOLD_HOME={}/store", directory.display()),
                "/bin/zsh".into(),
                "-f".into(),
                "-c".into(),
                script,
            ],
            cwd: Some(directory.clone()),
            size: TermSize::new(24, 80),
        };
        Self { spec, directory }
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.directory).unwrap();
    }
}

struct Cleanup(Arc<Session>);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = teardown(&self.0, Some(Duration::from_millis(100)));
    }
}

fn wait(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}

fn assert_initial_capture(registry: &Registry, session: &Session) {
    let input = session.input_state().unwrap();
    // Independent positive witness: the pump has run during the otherwise silent interval.
    wait("input-state heartbeat", || input.observed().pump_ticks > 0);
    wait("initial detector bytes", || {
        input.observed().output_bytes == INITIAL.len() as u64
    });
    wait("initial rendered prompt", || {
        input
            .grid_snapshot()
            .rows
            .iter()
            .any(|r| r.contains("STARTUP_PROMPT>"))
    });
    assert_eq!(input.stream_position(), INITIAL.len() as u64);
    assert_eq!(input.observed().missed, 0);
    assert_eq!(session.terminal().unwrap().output().snapshot(), INITIAL);
    wait("initial monitor replay", || registry.events().get_events(0, 0).events.iter().any(|e|
        matches!(e.kind, MonitorEventKind::Changed { since: 0, until, region_bytes, .. }
            if until == INITIAL.len() as u64 && region_bytes == INITIAL.len() as u64)));
    let events = registry.events().get_events(0, 0).events;
    assert!(
        events.iter().any(|e| matches!(e.kind,
            MonitorEventKind::Changed { since: 0, until, region_bytes, .. }
                if until == INITIAL.len() as u64 && region_bytes == INITIAL.len() as u64
        )),
        "initial monitor replay was not complete: {events:?}"
    );
    assert!(!events
        .iter()
        .any(|e| matches!(e.kind, MonitorEventKind::ChangedUnavailable { .. })));
}

#[test]
fn registry_keeps_the_first_prompt_for_detector_grid_and_monitor() {
    let shell = Shell::new(format!("{PROMPT}read -r answer"));
    let registry = Registry::new();
    let spawner = InitialOutputFirst(PtySpawner::new(ConPtyHost::System).unwrap().0);
    let info = registry.create(&spawner, &shell.spec).unwrap();
    let session = registry.get(info.id).unwrap();
    let _cleanup = Cleanup(Arc::clone(&session));
    assert_initial_capture(&registry, &session);
}

#[test]
fn immediate_exit_keeps_the_initial_prompt_for_every_capture_consumer() {
    let shell = Shell::new(format!("{PROMPT}exit 19"));
    let registry = Registry::new();
    let spawner = InitialOutputFirst(PtySpawner::new(ConPtyHost::System).unwrap().0);
    let info = registry.create(&spawner, &shell.spec).unwrap();
    let session = registry.get(info.id).unwrap();
    let _cleanup = Cleanup(Arc::clone(&session));
    wait("immediate process exit", || !session.is_running());
    assert_initial_capture(&registry, &session);
}

#[test]
fn a_large_startup_producer_can_be_stopped_while_capture_is_deferred() {
    let shell = Shell::new(
        "print -r -- $$ > started; repeat 262144 print -rn -- '0123456789abcdef'".into(),
    );
    let spawner = PtySpawner::new(ConPtyHost::System).unwrap().0;
    let spawned = spawner.spawn_deferred(&shell.spec).unwrap();
    let terminal = Arc::clone(spawned.terminal.as_ref().unwrap());
    wait("startup producer acknowledgement", || {
        std::fs::read_to_string(shell.directory.join("started"))
            .ok()
            .is_some_and(|s| s.trim() == spawned.pid.to_string())
    });
    // The producer is independently running while its reader is still gated.
    assert_eq!(unsafe { libc::kill(spawned.pid as i32, 0) }, 0);
    let query = Arc::clone(&terminal);
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        tx.send(query.info().size).unwrap();
    });
    let responsive = rx.recv_timeout(Duration::from_millis(250));
    let captured_before_activation = terminal.output().snapshot();
    let started = Instant::now();
    spawned.control.force_kill().unwrap();
    spawned.control.release();
    let exit = spawned.waiter.wait();
    worker.join().unwrap();
    assert!(exit.is_ok());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "deferred stop hung"
    );
    assert_eq!(
        responsive.unwrap(),
        shell.spec.size,
        "size query blocked behind startup output"
    );
    assert!(
        captured_before_activation.is_empty(),
        "deferred reader consumed the startup burst"
    );
    wait("deferred capture close", || terminal.output().is_closed());
    assert_ne!(unsafe { libc::kill(spawned.pid as i32, 0) }, 0);
}

#[cfg(feature = "win32-fault-injection")]
#[test]
fn a_wait_thread_failure_cleans_an_activated_startup_session() {
    use manifoldd::faults::{self, FaultPoint};
    use std::sync::atomic::AtomicU32;
    struct Recorded(PtySpawner, Arc<AtomicU32>);
    impl SessionSpawner for Recorded {
        fn spawn(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
            self.0.spawn(spec)
        }
        fn spawn_deferred(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
            let spawned = self.0.spawn_deferred(spec)?;
            assert_eq!(unsafe { libc::kill(spawned.pid as i32, 0) }, 0);
            self.1.store(spawned.pid, Ordering::SeqCst);
            Ok(spawned)
        }
    }
    let _exclusive = faults::exclusive();
    let shell = Shell::new(format!("{PROMPT}read -r answer"));
    let pid = Arc::new(AtomicU32::new(0));
    let spawner = Recorded(
        PtySpawner::new(ConPtyHost::System).unwrap().0,
        Arc::clone(&pid),
    );
    let registry = Registry::new();
    faults::arm(FaultPoint::WaitThreadSpawn);
    let error = registry.create(&spawner, &shell.spec).unwrap_err();
    assert!(faults::fired(FaultPoint::WaitThreadSpawn));
    assert!(error.to_string().contains("starting the wait thread"));
    assert!(pid.load(Ordering::SeqCst) > 0);
    assert_ne!(
        unsafe { libc::kill(pid.load(Ordering::SeqCst) as i32, 0) },
        0
    );
    assert!(registry.list().is_empty());
}
