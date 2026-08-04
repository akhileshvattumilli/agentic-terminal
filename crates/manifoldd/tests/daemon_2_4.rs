//! Task 2.4 acceptance tests: real ConPTY, real shells, real console hosts.
//!
//! Everything here that claims something about the operating system is measured against the
//! operating system. The 2.3 suite's two instruments are reused and a third is added, and all
//! three are checked before anything concludes from them:
//!
//! - **The nonce process-tree check** (`processes_with_nonce`), asserted non-zero while the
//!   processes are known to be alive before any zero is believed.
//! - **The console-host identity check** (`console_host_identity`), which reads a pid *and* its
//!   creation time, because a pid alone can be reused and "the pid is gone" would then be a claim
//!   about a different process. Its positive control is that the identity must be readable while
//!   the session is running.
//! - **The pinned host**, recorded in every assertion that involves a PTY. Spike 2.2 §2: a
//!   fixture that does not name its host is measuring the developer's `PATH`.
//!
//! # Why so much of this is `#[cfg(windows)]`
//!
//! There is no Unix PTY (`spawn/pty/unix.rs` says so and refuses to pretend). A test that cannot
//! exercise the mechanism it names reads as coverage, so these do not exist on that platform at
//! all.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use manifoldd::registry::{teardown, Registry, GRACE};
use manifoldd::spawn::pty::{
    what_the_search_path_finds, ConPtyHost, PinnedHost, PtyEvent, PtyOptions, PtySpawner,
    DSR_QUERY,
};
use manifoldd::spawn::{SessionSpawner, SpawnSpec};
use protocol::daemon_msg::{SessionState, TeardownOutcome, TermSize};

// -------------------------------------------------------------------------------------------
// Fixtures and instruments
// -------------------------------------------------------------------------------------------

fn probe_bin() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_BIN_EXE_manifoldd-tty-probe"));
    assert!(path.is_file(), "the tty probe was not built at {path:?}");
    path
}

fn child_bin() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_BIN_EXE_manifoldd-test-child"));
    assert!(path.is_file(), "the test child was not built at {path:?}");
    path
}

fn nonce(tag: &str) -> String {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    format!("MFDPTY{tag}x{}x{micros}", std::process::id())
}

/// A scratch directory carrying this agent's prefix, per `docs/agent-workflow.md` §2.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "pty-2-4-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_micros()
        ));
        std::fs::create_dir_all(&path).expect("creating the scratch directory");
        Scratch(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn powershell(script: &str) -> String {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .expect("running the process query");
    assert!(
        out.status.success(),
        "the query itself failed, so its answer means nothing: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn processes_with_nonce(nonce: &str) -> usize {
    let text = powershell(&format!(
        "@(Get-CimInstance Win32_Process | Where-Object {{ $_.ProcessId -ne $PID -and \
         $_.CommandLine -like '*{nonce}*' }}).Count"
    ));
    text.parse()
        .unwrap_or_else(|e| panic!("unparseable process count {text:?}: {e}"))
}

fn await_process_count(nonce: &str, want: usize, timeout: Duration) -> usize {
    let deadline = Instant::now() + timeout;
    loop {
        let seen = processes_with_nonce(nonce);
        if seen == want || Instant::now() >= deadline {
            return seen;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `Name|CreationDate` for a pid, or the empty string if nothing is there.
///
/// The creation date is what makes this an *identity* rather than a pid: Windows reuses pids, and
/// "pid 43696 is gone" is not a claim anyone can check later without knowing which pid 43696.
fn console_host_identity(pid: u32) -> String {
    powershell(&format!(
        "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}' -ErrorAction \
         SilentlyContinue; if ($p) {{ \"$($p.Name)|$($p.CreationDate.Ticks)\" }} else {{ '' }}"
    ))
}

fn await_identity_gone(pid: u32, was: &str, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let now = console_host_identity(pid);
        if now != was || Instant::now() >= deadline {
            return now;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A spawner pinned to the OS host, plus the pin, which every assertion below reports.
fn os_spawner() -> (PtySpawner, PinnedHost) {
    PtySpawner::new(ConPtyHost::System).expect("pinning the OS ConPTY host")
}

fn spec(program: &str, args: &[&str], size: TermSize) -> SpawnSpec {
    SpawnSpec {
        program: program.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        cwd: None,
        size,
    }
}

/// Everything a test spawns is torn down here, whatever the assertions did.
struct Live {
    registry: Registry,
    id: protocol::daemon_msg::SessionId,
}

impl Live {
    fn start(spawner: &dyn SessionSpawner, spec: &SpawnSpec) -> Self {
        let registry = Registry::new();
        let info = registry.create(spawner, spec).expect("spawning the session");
        Live {
            registry,
            id: info.id,
        }
    }

    fn session(&self) -> Arc<manifoldd::registry::Session> {
        self.registry.get(self.id).expect("the session")
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(session) = self.registry.get(self.id) {
            teardown(&session, None);
        }
    }
}

// -------------------------------------------------------------------------------------------
// The host pin (brief non-negotiable 2, and the instrument for non-negotiable 8)
// -------------------------------------------------------------------------------------------

#[test]
fn the_pinned_host_is_the_os_implementation_not_whatever_the_search_path_finds() {
    // THE substitution test. It fails if the daemon silently binds something other than the OS
    // implementation — spike 2.2 §2's realistic Windows failure, where `PATH` decides which
    // ConPTY you get and the two disagree on the resize repaint the VT grid depends on.
    let (_spawner, pinned) = os_spawner();
    println!("pinned host: {pinned}");
    assert!(pinned.is_os(), "kind was {}", pinned.kind);

    let path = pinned.path.to_string_lossy().to_ascii_lowercase();
    assert!(
        path.ends_with("\\system32\\kernel32.dll"),
        "the pinned module is not the OS one: {}",
        pinned.path.display()
    );
    assert!(
        !path.contains("wezterm") && !path.contains("conpty.dll"),
        "a sideloaded implementation answered: {}",
        pinned.path.display()
    );

    // And the pin is not a value that was simply echoed back: it is read out of the loaded module
    // with GetModuleFileNameW, so this is the module that answered, not the one requested.
    assert!(pinned.path.is_file(), "{}", pinned.path.display());
}

#[test]
fn the_substitution_hazard_is_live_on_this_machine() {
    // The positive control for the test above. If nothing on this machine's search path shadows
    // ConPTY, then "we pinned the OS host" is true for free and proves nothing about the pin.
    match what_the_search_path_finds().expect("probing the search path") {
        Some(found) => {
            println!("an unqualified LoadLibrary(\"conpty.dll\") resolves to: {}", found.display());
            let (_spawner, pinned) = os_spawner();
            assert_ne!(
                found, pinned.path,
                "the search path and the pin resolved to the same module, so this control is \
                 vacuous on this machine"
            );
        }
        None => panic!(
            "no conpty.dll is reachable on this machine's search path, so the substitution \
             control cannot run here. This is NOT a pass: re-run on a machine with a sideloading \
             application installed (WezTerm and Windows Terminal both ship one), or accept that \
             the pin is untested against a real shadow."
        ),
    }
}

#[test]
fn a_sideloaded_host_is_pinned_when_it_is_asked_for_and_reported_as_such() {
    // Proves the pin *selects* rather than always landing on kernel32 by construction. Without
    // this, a `pin` that ignored its argument would pass the OS-host test above.
    let Some(sideload) = what_the_search_path_finds().expect("probing the search path") else {
        panic!("no sideloadable conpty.dll on this machine; see the note in the control test");
    };
    let (_spawner, pinned) =
        PtySpawner::new(ConPtyHost::Sideloaded(sideload.clone())).expect("pinning the sideload");
    println!("pinned host: {pinned}");
    assert_eq!(pinned.path, sideload);
    assert_eq!(pinned.kind, "sideloaded");
    assert!(!pinned.is_os());

    // Both hosts pinned in one process, which is exactly what `portable-pty`'s per-process
    // memoization makes impossible and why 2.4 binds ConPTY itself.
    let (_os, os) = os_spawner();
    assert_ne!(os.path, pinned.path);
}

#[test]
fn a_module_that_is_not_a_conpty_implementation_is_refused() {
    let ntdll = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()))
        .join("System32")
        .join("ntdll.dll");
    let err = PtySpawner::new(ConPtyHost::Sideloaded(ntdll)).unwrap_err();
    assert!(
        err.to_string().contains("does not export CreatePseudoConsole"),
        "{err}"
    );
}

#[test]
fn a_relative_sideload_path_is_refused_rather_than_searched_for() {
    let err = PtySpawner::new(ConPtyHost::Sideloaded("conpty.dll".into())).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{err}");
    assert!(err.to_string().contains("absolute path"), "{err}");
}

// -------------------------------------------------------------------------------------------
// Acceptance: a real TTY, versus pipe-exec (brief non-negotiable 7)
// -------------------------------------------------------------------------------------------

#[test]
fn the_same_program_sees_a_console_under_the_pty_spawner_and_not_under_the_plain_one() {
    let scratch = Scratch::new("ttyvspipe");
    let (spawner, pinned) = os_spawner();
    println!("pinned host: {pinned}");

    // ---- arm 1: the PTY spawner ----
    let pty_out = scratch.file("pty.txt");
    let live = Live::start(
        &spawner,
        &spec(
            probe_bin().to_str().unwrap(),
            &["--out", pty_out.to_str().unwrap(), "--nonce", "ptyarm"],
            TermSize::new(31, 91),
        ),
    );
    let terminal = live.session().terminal().expect("a PTY session has a terminal").clone();
    // The second, independent channel: what came back through the pseudoconsole itself.
    assert!(
        terminal.output().wait_for(b"TTYPROBE", Duration::from_secs(20)),
        "the probe's stdout never arrived through the PTY; tap held {:?}",
        String::from_utf8_lossy(&terminal.output().snapshot())
    );
    let through_pty = String::from_utf8_lossy(&terminal.output().snapshot()).into_owned();
    let from_file = await_file(&pty_out, Duration::from_secs(20));
    drop(live);

    println!("--- PTY arm, via file   : {from_file}");
    println!("--- PTY arm, via the PTY: {}", through_pty.replace(['\r', '\n'], " ").trim());
    assert!(from_file.contains("console=yes"), "{from_file}");
    assert!(
        from_file.contains("viewport=31x91"),
        "the child must see the size the daemon asked ConPTY for, not merely *a* console: \
         {from_file}"
    );
    assert!(
        through_pty.contains("console=yes"),
        "the two channels disagree; one of the instruments is wrong"
    );

    // ---- arm 2: the 2.3 plain spawner, same program ----
    let plain_out = scratch.file("plain.txt");
    let plain = Live::start(
        &manifoldd::spawn::ProcessSpawner,
        &spec(
            probe_bin().to_str().unwrap(),
            &["--out", plain_out.to_str().unwrap(), "--nonce", "plainarm"],
            TermSize::new(31, 91),
        ),
    );
    assert!(
        plain.session().terminal().is_none(),
        "a pipe-exec session must not claim a terminal"
    );
    let plain_verdict = await_file(&plain_out, Duration::from_secs(20));
    drop(plain);
    println!("--- plain arm, via file : {plain_verdict}");
    assert!(
        plain_verdict.contains("console=no"),
        "the plain spawner gave the child a console: {plain_verdict}"
    );
    assert!(plain_verdict.contains("viewport=none"), "{plain_verdict}");

    // ---- arm 3: the literal word in the acceptance ----
    //
    // The brief says the plain arm should "detect a pipe". It detects `NUL`, because
    // `spawn/windows.rs` hardcodes `Stdio::null()` for a session's stdout and changing that would
    // alter a merged task's behaviour for a test's benefit. `NUL` is `FILE_TYPE_CHAR`, the same
    // as a console — which is exactly why `console=` and not `filetype=` is the discriminator
    // above. This arm runs the same probe over a genuine pipe so the third case is measured
    // rather than argued about.
    let piped = Command::new(probe_bin())
        .args(["--nonce", "pipearm"])
        .output()
        .expect("running the probe over a pipe");
    let piped = String::from_utf8_lossy(&piped.stdout).trim().to_string();
    println!("--- pipe arm, via stdout: {piped}");
    assert!(piped.contains("filetype=pipe"), "{piped}");
    assert!(piped.contains("console=no"), "{piped}");
}

fn await_file(path: &PathBuf, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            if !text.trim().is_empty() {
                return text.trim().to_string();
            }
        }
        assert!(
            Instant::now() < deadline,
            "nothing was written to {} within the deadline",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

// -------------------------------------------------------------------------------------------
// Acceptance: interactive echo through the PTY, both shells
// -------------------------------------------------------------------------------------------

/// Type a command into a live shell and read its output back.
///
/// The marker is assembled by the shell from two fragments, so the string being searched for
/// **cannot** appear in the echo of what was typed — only in the command's output. Matching a
/// terminal's echo of your own input is the easy way to write a test that passes against a shell
/// that never ran anything.
fn echo_through(shell: &str, command: &dyn Fn(&str) -> String) {
    let (spawner, pinned) = os_spawner();
    println!("--- {shell} under {pinned}");
    let tag = nonce("echo");
    let live = Live::start(&spawner, &spec(shell, &[], TermSize::new(24, 80)));
    let session = live.session();
    let terminal = session.terminal().expect("a terminal").clone();

    assert!(
        terminal.output().wait_for(b"\x1b[?25h", Duration::from_secs(20)),
        "the shell never got as far as showing a cursor; tap held {:?}",
        String::from_utf8_lossy(&terminal.output().snapshot())
    );

    session
        .write_input(command(&tag).as_bytes())
        .expect("writing into a live session");

    let found = terminal
        .output()
        .wait_for(format!("MFDECHO-{tag}").as_bytes(), Duration::from_secs(30));
    let seen = String::from_utf8_lossy(&terminal.output().snapshot()).into_owned();
    println!(
        "--- last 400 bytes from {shell} ---\n{}",
        seen.chars().rev().take(400).collect::<String>().chars().rev().collect::<String>()
    );
    assert_eq!(terminal.output().dropped_bytes(), 0, "the tap overflowed, so a miss means nothing");
    assert!(found, "the command's output never came back through the PTY");
}

#[test]
fn cmd_echoes_a_command_back_through_the_pty() {
    // `%M%` is expanded by cmd, so the assembled marker exists only in the command's output —
    // never in the terminal's echo of the typed line.
    echo_through("cmd.exe", &|tag| {
        format!("set M={tag}\r\necho MFDECHO-%M%\r\n")
    });
}

#[test]
fn powershell_echoes_a_command_back_through_the_pty() {
    echo_through("powershell.exe", &|tag| {
        format!("Write-Output ('MFDECHO' + '-{tag}')\r\n")
    });
}

// -------------------------------------------------------------------------------------------
// Acceptance: resize is one operation (brief non-negotiable 4)
// -------------------------------------------------------------------------------------------

#[test]
fn resizing_moves_the_pty_and_the_recorded_size_together_and_the_child_sees_it() {
    let (spawner, pinned) = os_spawner();
    println!("pinned host: {pinned}");
    let live = Live::start(&spawner, &spec("cmd.exe", &[], TermSize::new(24, 80)));
    let session = live.session();
    let terminal = session.terminal().expect("a terminal").clone();
    assert!(terminal.output().wait_for(b"\x1b[?25h", Duration::from_secs(20)));
    assert_eq!(terminal.info().size, TermSize::new(24, 80));

    let stream = terminal.subscribe();
    session.resize(TermSize::new(40, 120)).expect("resizing");

    // Both sides moved, and the marker that ties them together is *in the stream* — which is
    // what lets 2.5's grid resize at exactly this point instead of drifting out of step with the
    // PTY (spike 2.2 §5 arm B: 9 of 11 markers double-counted by a parser that did not).
    assert_eq!(terminal.info().size, TermSize::new(40, 120), "the recorded size did not move");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut marker = None;
    while marker.is_none() && Instant::now() < deadline {
        match stream.recv_timeout(Duration::from_secs(1)) {
            Ok(PtyEvent::Resized { epoch, size }) => marker = Some((epoch, size)),
            // Output before the marker is expected; the guarantee is that none arrives *after*
            // the resize was published and before the marker.
            Ok(PtyEvent::Output(_)) => {}
            Err(_) => {}
        }
    }
    assert_eq!(
        marker,
        Some((1, TermSize::new(40, 120))),
        "no resize marker reached a subscriber"
    );
}

#[test]
fn the_child_sees_the_new_size_after_a_resize() {
    let (spawner, pinned) = os_spawner();
    println!("pinned host: {pinned}");
    let live = Live::start(&spawner, &spec("cmd.exe", &[], TermSize::new(24, 80)));
    let session = live.session();
    let terminal = session.terminal().expect("a terminal").clone();
    assert!(terminal.output().wait_for(b"\x1b[?25h", Duration::from_secs(20)));

    session.resize(TermSize::new(40, 120)).expect("resizing");
    assert_eq!(terminal.info().size, TermSize::new(40, 120));
    // The child asks the Win32 console API, which is the only way it can learn — there is no
    // SIGWINCH and spike 2.2 §6 established there is no in-band notification either.
    session.write_input(b"mode con\r\n").expect("writing");
    assert!(
        terminal.output().wait_for(b"Columns:        120", Duration::from_secs(20)),
        "the child still reports the old size; tap held {:?}",
        String::from_utf8_lossy(&terminal.output().snapshot())
    );
    assert!(terminal.output().wait_for(b"Lines:          40", Duration::from_secs(20)));
    assert!(terminal.output().resizes_seen() >= 1, "no resize marker reached the consumer");
}

#[test]
fn a_degenerate_resize_is_clamped_rather_than_handed_to_conpty() {
    // §7 G5 measured `resize(0,0)` returning `Ok(())`, so nothing downstream catches this.
    let (spawner, _pinned) = os_spawner();
    let live = Live::start(&spawner, &spec("cmd.exe", &[], TermSize::new(24, 80)));
    let session = live.session();
    session.resize(TermSize { rows: 0, cols: 0 }).expect("resizing");
    assert_eq!(
        session.terminal().unwrap().info().size,
        TermSize::new(1, 1),
        "a 0x0 terminal was recorded"
    );
}

// -------------------------------------------------------------------------------------------
// Acceptance: liveness, and the write that must not lie (§7 G4)
// -------------------------------------------------------------------------------------------

#[test]
fn a_write_into_an_exited_session_is_an_error_even_though_conpty_would_accept_it() {
    let (spawner, _pinned) = os_spawner();
    let live = Live::start(
        &spawner,
        &spec("cmd.exe", &["/c", "exit"], TermSize::new(24, 80)),
    );
    let session = live.session();

    // POSITIVE CONTROL, and it has to be a *different* session to be one.
    //
    // This used to be `let _ = session.write_input(b"\r\n");` on the session under test, with the
    // result discarded and the label left on it. That asserted nothing: `write_input` could have
    // been broken for every session in existence and the `unwrap_err` below would still have
    // succeeded, for the wrong reason. The result was discarded because the session under test is
    // `cmd /c exit` and racing its own exit, which makes its write genuinely unpredictable — so
    // the fix is to control against a session that is not racing anything, and to *assert*.
    let control = Live::start(&spawner, &spec("cmd.exe", &[], TermSize::new(24, 80)));
    let control_session = control.session();
    assert!(
        control_session.is_running(),
        "the control session exited immediately; it cannot control for anything"
    );
    control_session
        .write_input(b"\r\n")
        .expect("writing into a live session must succeed, or the error below proves nothing");

    let deadline = Instant::now() + Duration::from_secs(20);
    while session.is_running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!session.is_running(), "the child never exited");
    assert!(matches!(session.info().state, SessionState::Exited { .. }));

    let err = session.write_input(b"hello\r\n").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe, "{err}");
    assert!(err.to_string().contains("not running"), "{err}");
}

// -------------------------------------------------------------------------------------------
// Acceptance: 2.3's lifecycle guarantees, for PTY sessions (brief non-negotiable 1)
// -------------------------------------------------------------------------------------------

#[test]
fn a_pty_session_leaves_no_orphan_including_its_console_host() {
    let tag = nonce("orphan");
    let (spawner, pinned) = os_spawner();
    println!("pinned host: {pinned}");

    let registry = Registry::new();
    let info = registry
        .create(
            &spawner,
            &spec(
                child_bin().to_str().unwrap(),
                &["--mode", "wedged", "--nonce", &tag, "--grandchild"],
                TermSize::new(24, 80),
            ),
        )
        .expect("spawning");
    let session = registry.get(info.id).unwrap();

    // POSITIVE CONTROL 1: the child and its reparented grandchild are both alive. Without this
    // the zero asserted after teardown would prove nothing.
    let alive = await_process_count(&tag, 2, Duration::from_secs(20));
    assert_eq!(alive, 2, "expected the child and its grandchild alive, saw {alive}");

    // POSITIVE CONTROL 2: the console host was identified, and it exists. `None` here would mean
    // the no-orphan claim below is only about processes we happened to know about.
    let host_pid = info
        .terminal
        .as_ref()
        .expect("a PTY session reports its terminal")
        .console_host_pid
        .expect(
            "the console host was not identified, so it could not be adopted into the job — this \
             is spike 2.2 §1's orphan waiting to happen, not a passing test",
        );
    let host_was = console_host_identity(host_pid);
    println!("console host {host_pid} identity: {host_was:?}");
    assert!(
        !host_was.is_empty(),
        "the identified console host {host_pid} is not running, so the identification is wrong"
    );
    let name = host_was.to_ascii_lowercase();
    assert!(
        name.starts_with("conhost.exe|") || name.starts_with("openconsole.exe|"),
        "pid {host_pid} is not a console host: {host_was}"
    );
    // A corroboration of the pin from the other side: the OS ConPTY starts `conhost.exe`, and
    // WezTerm's sideloaded one starts its own `OpenConsole.exe` (spike 2.2 §1 quotes that exact
    // command line). The host process is therefore independent evidence of which
    // implementation answered.
    assert_eq!(
        name.starts_with("conhost.exe|"),
        pinned.is_os(),
        "the console host does not match the pinned implementation: {host_was} under {pinned}"
    );

    let t = teardown(&session, Some(GRACE));
    println!("teardown: {t:?}");
    assert!(!t.release_timed_out, "release blocked on a session whose DSR was answered");

    let left = await_process_count(&tag, 0, Duration::from_secs(20));
    assert_eq!(left, 0, "{left} process(es) survived teardown");
    let host_now = await_identity_gone(host_pid, &host_was, Duration::from_secs(20));
    assert_ne!(
        host_now, host_was,
        "the console host survived teardown — exactly spike 2.2 §1's reparented orphan"
    );
}

#[test]
fn killing_a_wedged_pty_session_takes_under_two_seconds() {
    let tag = nonce("kill");
    let (spawner, pinned) = os_spawner();
    println!("pinned host: {pinned}");

    let registry = Registry::new();
    let info = registry
        .create(
            &spawner,
            &spec(
                child_bin().to_str().unwrap(),
                &["--mode", "wedged", "--nonce", &tag, "--grandchild"],
                TermSize::new(24, 80),
            ),
        )
        .expect("spawning");
    let session = registry.get(info.id).unwrap();
    assert_eq!(
        await_process_count(&tag, 2, Duration::from_secs(20)),
        2,
        "positive control: both processes must be alive before the kill"
    );

    let started = Instant::now();
    let t = teardown(&session, None);
    let elapsed = started.elapsed();
    println!("kill of a wedged PTY session took {elapsed:?}: {t:?}");
    assert_eq!(t.outcome, TeardownOutcome::Forced);
    assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    assert_eq!(await_process_count(&tag, 0, Duration::from_secs(20)), 0);
}

// -------------------------------------------------------------------------------------------
// The DSR/CPR handshake (brief non-negotiables 3 and 6)
//
// Spike 2.2 §1 measured a mandatory startup handshake: 20 bytes, then a hang forever, unless the
// terminal answers `ESC[6n`. Task 2.4 found the cause — `PSEUDOCONSOLE_INHERIT_CURSOR`, which
// `portable-pty` sets on every call and which this daemon does not — so the three tests below
// separate what the spike had bundled together: that the handshake does not happen by default,
// that it still happens when the flag is on, and that answering is what unblocks it.
// -------------------------------------------------------------------------------------------

#[test]
fn a_default_session_reaches_a_prompt_with_no_cursor_position_handshake_at_all() {
    let (spawner, pinned) = os_spawner();
    println!("pinned host: {pinned}");
    let live = Live::start(&spawner, &spec("cmd.exe", &[], TermSize::new(24, 80)));
    let terminal = live.session().terminal().expect("a terminal").clone();

    assert!(
        terminal
            .output()
            .wait_for(b"Microsoft Windows", Duration::from_secs(20)),
        "the shell never reached its banner; tap held {:?}",
        String::from_utf8_lossy(&terminal.output().snapshot())
    );
    let seen = terminal.output().snapshot();
    println!("startup bytes: {}", seen.len());
    // The spike's control arm produced exactly 20 bytes and stopped. This one runs to a prompt.
    assert!(
        !contains(&seen, DSR_QUERY),
        "ConPTY asked for the cursor position without INHERIT_CURSOR, which contradicts the \
         measurement this default rests on: {:?}",
        String::from_utf8_lossy(&seen)
    );
    assert_eq!(
        terminal.output().dsr_answered(),
        0,
        "nothing was asked, so nothing should have been answered"
    );
}

#[test]
fn with_inherit_cursor_the_handshake_returns_and_the_daemon_answers_it() {
    // The positive control for the test above *and* for the responder: with the flag the spike's
    // `portable-pty` was setting, the query comes back — and the session still reaches a prompt,
    // because the daemon answers from its own write path with synthesised bytes.
    let (spawner, pinned) = PtySpawner::with_options(
        ConPtyHost::System,
        PtyOptions {
            inherit_cursor: true,
            ..PtyOptions::default()
        },
    )
    .expect("pinning");
    println!("pinned host: {pinned}");
    let live = Live::start(&spawner, &spec("cmd.exe", &[], TermSize::new(24, 80)));
    let terminal = live.session().terminal().expect("a terminal").clone();

    assert!(
        terminal.output().wait_for(DSR_QUERY, Duration::from_secs(20)),
        "INHERIT_CURSOR did not produce the query it is supposed to"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while terminal.output().dsr_answered() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(terminal.output().dsr_answered(), 1, "the query was never answered");
    assert!(
        terminal
            .output()
            .wait_for(b"Microsoft Windows", Duration::from_secs(20)),
        "the shell did not get past the handshake even though it was answered; tap held {:?}",
        String::from_utf8_lossy(&terminal.output().snapshot())
    );
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn without_the_dsr_reply_the_shell_wedges_and_teardown_still_leaves_nothing_behind() {
    // The necessity proof for the CPR stopgap: with the handshake requested and unanswered, the
    // shell never gets past it. The brief expected this session to also reproduce spike 2.2 §1's
    // unbounded `ClosePseudoConsole` and so make `Teardown::release_timed_out` true. **It does
    // not** — see `close_pseudoconsole_completes_within_a_generous_bound_even_on_a_wedged_session`
    // in `spawn/pty/windows.rs` for the measurement, including the run where the call did take
    // over 750 ms. So what is asserted here is what actually holds: the wedge happens, teardown
    // is bounded, and nothing survives it either way.
    let tag = nonce("wedge");
    let (spawner, pinned) = PtySpawner::with_options(
        ConPtyHost::System,
        PtyOptions {
            // Both knobs: `inherit_cursor` puts the startup handshake back (it is what spike 2.2
            // was measuring through `portable-pty`), and `answer_dsr` off leaves it unanswered.
            // That is the exact configuration §1 measured, reconstructed deliberately.
            inherit_cursor: true,
            answer_dsr: false,
            ..PtyOptions::default()
        },
    )
    .expect("pinning");
    println!("pinned host: {pinned}");

    let registry = Registry::new();
    let info = registry
        .create(
            &spawner,
            &spec(
                "cmd.exe",
                &["/k", &format!("rem {tag}")],
                TermSize::new(24, 80),
            ),
        )
        .expect("spawning");
    let session = registry.get(info.id).unwrap();
    let terminal = session.terminal().unwrap().clone();

    // The measured shape: ConPTY's query arrives, and then nothing else ever does.
    assert!(
        terminal.output().wait_for(DSR_QUERY, Duration::from_secs(20)),
        "the query itself never arrived, so this is not the wedge under test"
    );
    assert_eq!(terminal.output().dsr_answered(), 0, "something answered anyway");
    std::thread::sleep(Duration::from_secs(1));
    let banner = terminal.output().snapshot();
    println!("wedged session produced {} bytes: {:?}", banner.len(), String::from_utf8_lossy(&banner));
    assert!(
        banner.len() < 64,
        "the shell reached a prompt without a CPR reply, which contradicts spike 2.2 §1: {} bytes",
        banner.len()
    );

    let started = Instant::now();
    let t = teardown(&session, None);
    let elapsed = started.elapsed();
    println!("teardown of the wedged session: {t:?} (wall {elapsed:?})");
    // Bounded either way. `release_timed_out` is not asserted in either direction, because it is
    // the honest report of a race whose timing this machine does not settle: asserting `true`
    // fails on the fast run and asserting `false` would encode a timing accident as a guarantee.
    // What must hold is that teardown finishes inside its own deadlines, and that is asserted.
    assert!(
        elapsed < Duration::from_secs(5),
        "teardown of a wedged session was not bounded: {elapsed:?}"
    );

    // And the process guarantee holds regardless of which way that race went — which is the whole
    // reason `release` drops the job before it calls `ClosePseudoConsole`.
    assert_eq!(
        await_process_count(&tag, 0, Duration::from_secs(20)),
        0,
        "a wedged release leaked the session's processes"
    );
    let host_pid = info.terminal.as_ref().unwrap().console_host_pid.expect("a console host");
    let gone = await_identity_gone(host_pid, &console_host_identity(host_pid), Duration::from_secs(20));
    println!("console host {host_pid} after the wedged release: {gone:?}");
}

// -------------------------------------------------------------------------------------------
// The same thing through the daemon, because that is what the acceptance says
// -------------------------------------------------------------------------------------------

/// A running daemon, killed on drop whatever the test did.
struct Daemon {
    child: std::process::Child,
    home: PathBuf,
    stderr: Option<std::process::ChildStderr>,
    _stdout: std::io::BufReader<std::process::ChildStdout>,
}

impl Daemon {
    fn start(home: &PathBuf) -> Self {
        use std::io::BufRead;
        let mut child = Command::new(env!("CARGO_BIN_EXE_manifoldd"))
            .arg("start")
            .env("MANIFOLD_HOME", home)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawning the daemon");
        let stdout = child.stdout.take().expect("daemon stdout");
        let mut reader = std::io::BufReader::new(stdout);
        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("reading daemon stdout");
            assert_ne!(read, 0, "the daemon exited before announcing readiness");
            if line.starts_with(manifoldd::server::READY_PREFIX) {
                break;
            }
        }
        let stderr = child.stderr.take();
        Daemon {
            child,
            home: home.clone(),
            stderr,
            _stdout: reader,
        }
    }

    fn cli(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_manifoldd"))
            .args(args)
            .env("MANIFOLD_HOME", &self.home)
            .output()
            .expect("running the client");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn session_create_pty_through_the_daemon_runs_a_real_shell_and_names_its_host() {
    let scratch = Scratch::new("daemon");
    let mut daemon = Daemon::start(&scratch.0);

    // The daemon announces its pin unprompted, before any session exists. A daemon that did not
    // would leave every report from it ambiguous between two implementations (spike 2.2 §2).
    let announced;
    {
        use std::io::Read;
        let mut stderr = daemon.stderr.take().expect("daemon stderr");
        // Read only what is there: the daemon keeps running, so reading to EOF would block.
        let mut buf = [0u8; 512];
        let n = stderr.read(&mut buf).expect("reading daemon stderr");
        announced = String::from_utf8_lossy(&buf[..n]).into_owned();
    }
    println!("--- daemon startup stderr ---\n{}", announced.trim_end());
    assert!(
        announced.contains(manifoldd::server::PINNED_HOST_PREFIX),
        "the daemon did not announce which ConPTY it pinned:\n{announced}"
    );
    assert!(announced.contains("os-kernel32"), "{announced}");

    let (code, stdout, stderr) = daemon.cli(&[
        "session", "create", "--pty", "--size", "30x100", "--", "cmd.exe",
    ]);
    println!("--- session create --pty ---\n{stdout}");
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("pty 30x100"), "{stdout}");
    assert!(stdout.contains("host os-kernel32"), "{stdout}");
    assert!(
        stdout.contains("console-host") && !stdout.contains("UNIDENTIFIED"),
        "the daemon could not name the session's console host:\n{stdout}"
    );

    // A plain session through the same daemon reports no terminal at all — so the line above is
    // reporting something real rather than being printed unconditionally.
    let (code, plain, _) = daemon.cli(&["session", "create", "--", "cmd.exe", "/c", "exit"]);
    assert_eq!(code, 0);
    assert!(!plain.contains("pty "), "a pipe-exec session claimed a terminal:\n{plain}");

    let (code, list, _) = daemon.cli(&["session", "list"]);
    assert_eq!(code, 0);
    println!("--- session list ---\n{list}");
    assert_eq!(
        list.matches("host os-kernel32").count(),
        1,
        "exactly one of the two sessions is PTY-backed:\n{list}"
    );

    let (code, stop, stderr) = daemon.cli(&["stop"]);
    println!("--- stop ---\n{stop}");
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stop.contains("2 session(s) drained"), "{stop}");
    assert!(!stop.contains("Abandoned"), "{stop}");
}

#[test]
fn size_without_pty_is_a_usage_error_rather_than_a_silently_ignored_flag() {
    let scratch = Scratch::new("usage");
    let daemon = Daemon::start(&scratch.0);
    let (code, _, stderr) = daemon.cli(&["session", "create", "--size", "10x10", "--", "cmd.exe"]);
    assert_eq!(code, 2, "stderr:\n{stderr}");
    assert!(stderr.contains("only means something with --pty"), "{stderr}");

    let (code, _, stderr) = daemon.cli(&["session", "create", "--pty", "--size", "0x80", "--", "cmd.exe"]);
    assert_eq!(code, 2, "stderr:\n{stderr}");
    assert!(stderr.contains("cannot be 0x80"), "{stderr}");
}

// -------------------------------------------------------------------------------------------
// Cooperative stop: does closing the PTY's input actually reach the child as EOF?
// -------------------------------------------------------------------------------------------

/// `request_stop` claims a chain: drop the write channel -> writer thread ends -> it closes the
/// input handle -> the child sees EOF. **Every link of that was asserted in a comment and none of
/// it was ever measured**, and for one commit the chain was silently broken end to end (the
/// consumer never exited, so the writer never did either). Nothing caught it, because no
/// acceptance asserted a PTY session is drained *gracefully* — force-kill produces the same
/// no-orphan result and every PTY session was quietly riding the grace window.
///
/// So this asserts the outcome the chain exists to produce, on a child that reads its input to
/// EOF and exits: `Graceful`, not `Forced`.
#[test]
fn a_pty_session_that_reads_its_input_is_drained_gracefully_not_force_killed() {
    let tag = nonce("graceful");
    let (spawner, pinned) = os_spawner();
    println!("pinned host: {pinned}");

    let registry = Registry::new();
    let info = registry
        .create(
            &spawner,
            &spec(
                child_bin().to_str().unwrap(),
                &["--mode", "tame", "--nonce", &tag],
                TermSize::new(24, 80),
            ),
        )
        .expect("spawning");
    let session = registry.get(info.id).unwrap();

    // POSITIVE CONTROL: it is really running before anything is asked of it.
    assert_eq!(
        await_process_count(&tag, 1, Duration::from_secs(20)),
        1,
        "the child was not alive, so a later Graceful would mean nothing"
    );

    let started = Instant::now();
    let t = teardown(&session, Some(GRACE));
    let elapsed = started.elapsed();
    println!("teardown of a tame PTY session: {t:?} (wall {elapsed:?})");

    assert_eq!(
        t.outcome,
        TeardownOutcome::Graceful,
        "the child never saw EOF on its input, so the cooperative-stop chain that \
         `PtyControl::request_stop` describes is not working: {t:?}"
    );
    assert!(
        matches!(session.info().state, SessionState::Exited { .. }),
        "a child that ended on its own must not be recorded as terminated by us"
    );
    assert_eq!(await_process_count(&tag, 0, Duration::from_secs(20)), 0);
}
