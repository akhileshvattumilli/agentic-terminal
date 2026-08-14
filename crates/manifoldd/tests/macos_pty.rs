#![cfg(target_os = "macos")]

use std::io;
use std::mem::{size_of, MaybeUninit};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use manifoldd::registry::{teardown, Registry, Session};
use manifoldd::spawn::pty::{ConPtyHost, PtyEvent, PtySpawner};
use manifoldd::spawn::{SessionSpawner, SpawnSpec, WriteOrigin};
use protocol::daemon_msg::{SessionState, TeardownOutcome, TermSize};

// FD/thread counts and shell environment are process-wide; these fixtures run serially even when
// the test runner's default parallelism is used. The fixture supplies external ZDOTDIR/HISTFILE.
static SERIAL: Mutex<()> = Mutex::new(());
fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|p| p.into_inner())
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
fn spawner() -> PtySpawner {
    PtySpawner::new(ConPtyHost::System)
        .expect("macOS kernel PTY")
        .0
}
fn spec(args: &[&str]) -> SpawnSpec {
    let config = std::env::temp_dir().join(format!("mpty-zsh-{}", std::process::id()));
    std::fs::create_dir_all(&config).expect("external shell fixture directory");
    // Every caller holds SERIAL. Only this test process changes these inherited shell settings.
    std::env::set_var("ZDOTDIR", &config);
    std::env::set_var("HISTFILE", config.join("history"));
    SpawnSpec {
        program: "/bin/zsh".into(),
        args: args.iter().map(|a| (*a).into()).collect(),
        cwd: Some(std::env::temp_dir()),
        size: TermSize::new(24, 80),
    }
}
struct Fixture {
    session: Arc<Session>,
    // Test-owned fallback cleanup runs after assertions, including under broken-cleanup mutants.
    jobs: Mutex<Vec<(i32, i32)>>,
}
impl Fixture {
    fn zsh() -> Self {
        let registry = Registry::new();
        let info = registry
            .create(&spawner(), &spec(&["-f", "-i"]))
            .expect("spawning real zsh");
        let fixture = Self {
            session: registry.get(info.id).expect("registered session"),
            jobs: Mutex::new(Vec::new()),
        };
        fixture.send(b"unsetopt BANG_HIST; printf 'READY_%s\\n' PTY\n");
        fixture.output(b"READY_PTY");
        fixture
    }
    fn send(&self, command: &[u8]) {
        self.session.write_input(command).expect("writing input");
    }
    fn output(&self, marker: &[u8]) {
        assert!(
            self.session
                .terminal()
                .unwrap()
                .output()
                .wait_for(marker, Duration::from_secs(3)),
            "missing executed output {:?}; got {:?}",
            String::from_utf8_lossy(marker),
            self.text()
        );
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.session.terminal().unwrap().output().snapshot()).into_owned()
    }
    fn job_pid(&self, prefix: &str) -> i32 {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let text = self.text();
            if let Some(pid) = text.match_indices(prefix).find_map(|(at, _)| {
                let digits: String = text[at + prefix.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                digits.parse().ok()
            }) {
                return pid;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("missing executed PID {prefix}; output: {:?}", self.text());
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = teardown(&self.session, None);
        for &(pid, group) in self.jobs.lock().unwrap_or_else(|p| p.into_inner()).iter() {
            // SAFETY: only positively observed fixture jobs are recorded. Re-check both session
            // and group before test-only fallback cleanup; never kill an unrelated/reused PID.
            unsafe {
                if libc::getsid(pid) == self.session.pid as i32 && libc::getpgid(pid) == group {
                    eprintln!("macos_pty fixture cleanup: stopping owned job {pid}");
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }
}

// Independent observation through ps: zombies are no longer executable jobs, although launchd
// may still be reaping their records. This does not use the backend's libproc enumeration.
fn alive(pid: i32) -> bool {
    let output = Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "stat="])
        .output()
        .expect("ps");
    output.status.success()
        && !output.stdout.is_empty()
        && !String::from_utf8_lossy(&output.stdout)
            .trim()
            .starts_with('Z')
}
fn assert_owned_job(fixture: &Fixture, pid: i32) {
    assert!(alive(pid), "job did not start");
    // SAFETY: integer-only identity queries; the positive live process is fixture-owned.
    unsafe {
        assert_eq!(libc::getsid(pid), fixture.session.pid as i32);
        let group = libc::getpgid(pid);
        fixture
            .jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((pid, group));
        assert_ne!(
            group, fixture.session.pid as i32,
            "fixture failed to create a separate job-control group"
        );
    }
}
fn jobs(cooperative: bool) -> (Fixture, i32, i32) {
    let fixture = Fixture::zsh();
    if cooperative {
        fixture.send(b"unsetopt CHECK_JOBS; trap 'exit 0' TERM; printf 'TRAP_%s\\n' READY\n");
        fixture.output(b"TRAP_READY");
    }
    fixture.send(br#"sleep 60 & printf '\nBG_%s\n' "$!"; /bin/zsh -fc 'printf "\nFG_%s\n" "$$"; exec sleep 60'
"#);
    let bg = fixture.job_pid("BG_");
    let fg = fixture.job_pid("FG_");
    assert_owned_job(&fixture, bg);
    assert_owned_job(&fixture, fg);
    (fixture, fg, bg)
}
fn fd_count() -> usize {
    std::fs::read_dir("/dev/fd").expect("fd list").count()
}
fn thread_count() -> u32 {
    let mut info = MaybeUninit::<libc::proc_taskinfo>::zeroed();
    // SAFETY: the exact-sized task-info buffer is read only after libproc fills it.
    let bytes = unsafe {
        libc::proc_pidinfo(
            std::process::id() as i32,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size_of::<libc::proc_taskinfo>() as i32,
        )
    };
    assert_eq!(bytes, size_of::<libc::proc_taskinfo>() as i32);
    // SAFETY: the complete initialized structure was returned.
    unsafe { info.assume_init().pti_threadnum as u32 }
}

#[test]
fn real_zsh_has_three_tty_streams_and_accepts_computed_output() {
    let _serial = serial();
    let fixture = Fixture::zsh();
    let info = fixture.session.terminal().unwrap().info();
    assert_eq!(info.size, TermSize::new(24, 80));
    assert_eq!(info.host, "macos-pty");
    fixture.send(b"test -t 0 && test -t 1 && test -t 2 && printf 'TTY_%s\\n' 'PASS'\n");
    fixture.output(b"TTY_PASS");
    fixture.send(b"printf '\\nSIZE_%s\\n' \"$(stty size)\"\n");
    fixture.output(b"SIZE_24 80");
}

#[test]
fn resize_reaches_the_child_and_the_ordered_subscriber() {
    let _serial = serial();
    let fixture = Fixture::zsh();
    let stream = fixture.session.terminal().unwrap().subscribe();
    let size = TermSize::new(31, 97);
    fixture.session.resize(size).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        assert!(Instant::now() < deadline, "no resize marker");
        if let PtyEvent::Resized {
            epoch,
            size: observed,
        } = stream.recv_timeout(Duration::from_secs(1)).unwrap()
        {
            assert_eq!(observed, size);
            assert!(epoch > 0);
            break;
        }
    }
    fixture.send(b"printf '\\nRESIZED_%s\\n' \"$(stty size)\"\n");
    fixture.output(b"RESIZED_31 97");
    wait("the attached grid to resize", || {
        fixture.session.input_state().unwrap().grid_snapshot().size == size
    });
}

#[test]
fn natural_exit_preserves_status_and_refuses_later_input() {
    let _serial = serial();
    let fixture = Fixture::zsh();
    fixture.send(b"printf 'LIVE_%s\\n' 'READY'\n");
    fixture.output(b"LIVE_READY");
    fixture.send(b"exit 17\n");
    wait("zsh exit", || !fixture.session.is_running());
    assert_eq!(
        fixture.session.info().state,
        SessionState::Exited { code: Some(17) }
    );
    assert_eq!(
        fixture.session.write_input(b"late").unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(
        teardown(&fixture.session, None).outcome,
        TeardownOutcome::AlreadyExited
    );
    assert_eq!(
        teardown(&fixture.session, None).outcome,
        TeardownOutcome::AlreadyExited
    );
}

#[test]
fn forced_stop_removes_foreground_and_background_job_groups() {
    let _serial = serial();
    let (fixture, fg, bg) = jobs(false);
    let started = Instant::now();
    let result = teardown(&fixture.session, None);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(result.outcome, TeardownOutcome::Forced);
    wait("both owned job groups to stop", || !alive(fg) && !alive(bg));
}

#[test]
fn cooperative_stop_reaps_foreground_and_background_jobs_gracefully() {
    let _serial = serial();
    let (fixture, fg, bg) = jobs(true);
    let started = Instant::now();
    let result = teardown(&fixture.session, Some(Duration::from_millis(750)));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        result.outcome,
        TeardownOutcome::Graceful,
        "cooperative shell output: {:?}",
        fixture.text()
    );
    wait("cooperative jobs to stop", || !alive(fg) && !alive(bg));
}

#[test]
fn natural_shell_exit_cleans_a_background_job_with_hup_disabled() {
    let _serial = serial();
    let fixture = Fixture::zsh();
    fixture.send(b"unsetopt CHECK_JOBS HUP; sleep 60 & printf '\\nBG_%s\\n' \"$!\"\n");
    let bg = fixture.job_pid("BG_");
    assert_owned_job(&fixture, bg);
    fixture.send(b"exit 23\n");
    wait("natural shell exit", || !fixture.session.is_running());
    assert_eq!(
        fixture.session.info().state,
        SessionState::Exited { code: Some(23) }
    );
    wait("background job cleanup before leader reap", || !alive(bg));
}

#[test]
fn dropping_an_unregistered_spawn_reaps_the_child() {
    let _serial = serial();
    let spawned = spawner().spawn(&spec(&["-f", "-i"])).unwrap();
    let pid = spawned.pid as i32;
    assert!(alive(pid), "the child never started");
    let started = Instant::now();
    drop(spawned);
    assert!(started.elapsed() < Duration::from_secs(2));
    wait("unregistered child cleanup", || !alive(pid));
}

#[test]
fn failed_exec_and_cwd_setup_do_not_leak_descriptors() {
    let _serial = serial();
    let spawner = spawner();
    let before = fd_count();
    for _ in 0..8 {
        let mut missing = spec(&["-f", "-i"]);
        missing.program = std::env::temp_dir()
            .join("nonexistent-macos-pty-program")
            .to_string_lossy()
            .into_owned();
        assert!(spawner.spawn(&missing).is_err());
        let mut bad_cwd = spec(&["-f", "-i"]);
        bad_cwd.cwd = Some(std::env::temp_dir().join("nonexistent-macos-pty-cwd"));
        assert!(spawner.spawn(&bad_cwd).is_err());
    }
    assert!(fd_count() <= before, "failed setup leaked descriptors");
}

#[test]
fn release_cancels_idle_reader_and_a_blocked_writer_without_child_cooperation() {
    let _serial = serial();
    let before_fds = fd_count();
    let before_threads = thread_count();
    let spawned = spawner()
        .spawn(&spec(&[
            "-fc",
            "trap '' HUP TERM; stty raw -echo; printf 'BLOCK_%s\\n' READY; exec sleep 60",
        ]))
        .unwrap();
    let terminal = spawned.terminal.as_ref().unwrap();
    assert!(terminal
        .output()
        .wait_for(b"BLOCK_READY", Duration::from_secs(3)));
    let chunk = vec![b'x'; 64 * 1024];
    let mut queued = 0;
    let mut full = false;
    for _ in 0..300 {
        match terminal.write(WriteOrigin::User, &chunk) {
            Ok(()) => queued += 1,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                full = true;
                break;
            }
            Err(error) => panic!("unexpected write error: {error}"),
        }
    }
    assert!(
        full && queued > 1,
        "the non-draining child did not fill the writer queue"
    );
    let started = Instant::now();
    spawned.control.release();
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "I/O release blocked"
    );
    assert!(
        alive(spawned.pid as i32),
        "child exited, so independent I/O cancellation was not demonstrated"
    );
    wait(
        "the idle reader and blocked writer to release descriptors and threads",
        || fd_count() <= before_fds && thread_count() <= before_threads,
    );
    spawned.control.force_kill().unwrap();
    drop(spawned);
}

#[test]
fn immediate_exit_drains_multiple_chunks_through_the_computed_tail() {
    let _serial = serial();
    let spawned = spawner().spawn(&spec(&["-fc", r"for i in {1..2000}; do printf 'row-%04d abcdefghijklmnopqrstuvwxyz0123456789\n' $i; done; printf 'TAIL_%s\n' DONE; exit 19"])).unwrap();
    let terminal = spawned.terminal.as_ref().unwrap();
    // No output wait before this blocking exit observation: the backend must drain its own tail.
    assert_eq!(spawned.waiter.wait().unwrap(), Some(19));
    wait("the output consumer to drain and close", || {
        terminal.output().is_closed()
    });
    let output = String::from_utf8_lossy(&terminal.output().snapshot()).into_owned();
    assert!(
        output.contains("TAIL_DONE"),
        "the computed tail was lost after exit"
    );
    let rows = output
        .lines()
        .filter(|line| {
            line.starts_with("row-") && line.as_bytes().get(4).is_some_and(u8::is_ascii_digit)
        })
        .count();
    assert_eq!(rows, 2000, "output was lost before the tail");
    assert_eq!(terminal.output().dropped_bytes(), 0);
}
