//! Task 2.3 acceptance tests, driven against a real daemon process and real child processes.
//!
//! Nothing here mocks a process. The acceptances are claims about the operating system's process
//! table — "no orphan", "force-terminates a wedged child" — and a mock cannot be wrong about the
//! process table in the way a real implementation can.
//!
//! # Two instruments, and why each one is checked before it is believed
//!
//! **The process-tree check.** [`processes_with_nonce`] asks the OS for every process whose
//! command line carries a per-test nonce. A count of zero is the evidence for "no orphan", and
//! `docs/agent-workflow.md` §7 is exactly about that shape: an empty result and a broken
//! instrument are indistinguishable. So every use of it asserts a **non-zero count first**, while
//! the processes are known to be alive, and
//! [`the_process_tree_check_can_see_a_process_it_should`] checks the instrument standalone.
//! Identity is by nonce rather than by pid because pids are reused — a test that concludes "gone"
//! from a dead pid may be reading a different process entirely.
//!
//! **The readiness line.** The daemon prints [`READY_PREFIX`] once the endpoint is bound.
//! [`Daemon::start`] blocks on that line rather than sleeping, so a test never proceeds against a
//! daemon that is not listening, and never mistakes a daemon that died at startup for one that is
//! merely slow (the reader sees EOF and fails, loudly, with the daemon's own stderr attached).
//!
//! # Platform
//!
//! The teardown tests are `#[cfg(windows)]`. The Unix lifecycle in `spawn/unix.rs` is typechecked
//! against the Linux target but has never been executed, and a test that silently cannot exercise
//! the mechanism it names is worse than no test — it reads as coverage.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use manifoldd::cli::{EXIT_NO_DAEMON, EXIT_OK};
use manifoldd::server::READY_PREFIX;

// -------------------------------------------------------------------------------------------
// Fixtures
// -------------------------------------------------------------------------------------------

fn daemon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_manifoldd"))
}

/// The child binary the tests spawn as a session.
///
/// Cargo supplies the path, rather than the test guessing at `target/<profile>/`: a guessed path
/// that is merely stale reads as "the mechanism is fine, the file moved", and this fixture is the
/// instrument every process test depends on. The `is_file` assert is kept anyway — cheap, and it
/// turns a missing instrument into a loud failure instead of a confusing one.
// Gated with the tests it serves: on a platform whose lifecycle has never been run, an
// unused helper is the honest signal that the coverage is not there either.
#[cfg(windows)]
fn fixture_bin() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_BIN_EXE_manifoldd-test-child"));
    assert!(
        path.is_file(),
        "the test child was not built at {path:?}; without it every process test below would be \
         measuring nothing"
    );
    path
}

/// A disposable `MANIFOLD_HOME`, which is also what makes the endpoint unique — so a test starts
/// its own daemon rather than finding, or becoming, the developer's.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let unique = format!(
            "manifoldd-2-3-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        );
        let path = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&path).expect("creating the scratch home");
        Home(path)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A per-test nonce, carried in the command line of every process the test spawns.
// Gated with the tests it serves: on a platform whose lifecycle has never been run, an
// unused helper is the honest signal that the coverage is not there either.
#[cfg(windows)]
fn nonce(tag: &str) -> String {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    format!("MFDNONCE{tag}x{}x{micros}", std::process::id())
}

/// A running daemon process. Killed on drop whatever the test did, so a failing assertion cannot
/// leave a daemon (and its sessions) behind.
struct Daemon {
    child: Child,
    home: PathBuf,
    _stdout: BufReader<std::process::ChildStdout>,
}

impl Daemon {
    fn start(home: &Home) -> Self {
        let mut child = Command::new(daemon_bin())
            .arg("start")
            .env("MANIFOLD_HOME", &home.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawning the daemon");

        // Block on the readiness line, not on a sleep. If the daemon died instead of binding,
        // `lines()` ends and this fails with the reason rather than with a timeout.
        let stdout = child.stdout.take().expect("daemon stdout");
        let mut reader = BufReader::new(stdout);
        let ready = loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("reading daemon stdout");
            if read == 0 {
                let mut stderr = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut stderr);
                }
                panic!("the daemon exited before it announced readiness; stderr:\n{stderr}");
            }
            if let Some(rest) = line.strip_prefix(READY_PREFIX) {
                break rest.trim().to_string();
            }
        };
        assert!(!ready.is_empty(), "the readiness line carried no endpoint");
        assert!(
            !ready.contains("127.0.0.1") && !ready.contains("localhost"),
            "the daemon bound a TCP address; spike 2.1 §2c measured loopback TCP blocked: {ready}"
        );

        // The reader is kept rather than dropped: dropping it closes the read end of the
        // daemon's stdout pipe, and a later `println!` in the daemon would then panic on a
        // broken pipe. Nothing prints after readiness today; this keeps that from becoming a
        // trap for whoever adds the first log line.
        Daemon { child, home: home.0.clone(), _stdout: reader }
    }

    /// Run a client subcommand against this daemon.
    fn cli(&self, args: &[&str]) -> Run {
        run_cli(&self.home, args)
    }

    fn wait_for_exit(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.child.try_wait().expect("try_wait").is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn ok(&self) -> &Self {
        assert_eq!(
            self.code, EXIT_OK,
            "expected success\n--- stdout ---\n{}\n--- stderr ---\n{}",
            self.stdout, self.stderr
        );
        self
    }
}

fn run_cli(home: &Path, args: &[&str]) -> Run {
    let out = Command::new(daemon_bin())
        .args(args)
        .env("MANIFOLD_HOME", home)
        .output()
        .expect("running the manifoldd client");
    Run {
        // A signalled client would have no code; there is nothing here that signals one, so
        // treating that as a distinct sentinel is clearer than defaulting it to a real code.
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// Create a session running the fixture child, and return its session id.
// Gated with the tests it serves: on a platform whose lifecycle has never been run, an
// unused helper is the honest signal that the coverage is not there either.
#[cfg(windows)]
fn create_session(daemon: &Daemon, nonce: &str, mode: &str, grandchild: bool) -> String {
    let fixture = fixture_bin();
    let fixture = fixture.to_str().expect("fixture path is utf-8");
    let mut args = vec!["session", "create", "--", fixture, "--mode", mode, "--nonce", nonce];
    if grandchild {
        args.push("--grandchild");
    }
    let run = daemon.cli(&args);
    run.ok();
    run.stdout
        .split_whitespace()
        .next()
        .unwrap_or_else(|| panic!("no session id in `session create` output:\n{}", run.stdout))
        .to_string()
}

// -------------------------------------------------------------------------------------------
// The process-tree instrument
// -------------------------------------------------------------------------------------------

/// How many live processes carry `nonce` in their command line.
///
/// `$PID` is excluded because the query process's *own* command line contains the nonce — it is
/// written right there in the script. Without that exclusion every count would be one too high,
/// and "no orphan" would never be observable.
#[cfg(windows)]
fn processes_with_nonce(nonce: &str) -> usize {
    let script = format!(
        "@(Get-CimInstance Win32_Process | Where-Object {{ $_.ProcessId -ne $PID -and \
         $_.CommandLine -like '*{nonce}*' }}).Count"
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .expect("running the process-tree query");
    assert!(
        out.status.success(),
        "the process-tree query itself failed, so its answer means nothing: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim()
        .parse()
        .unwrap_or_else(|e| panic!("unparseable process count {text:?}: {e}"))
}

/// Wait for the count to reach `want`, up to `timeout`. Process teardown is asynchronous at the
/// OS level even once the kill has been accepted, so polling to a deadline is the honest read;
/// it returns the last observed count either way so the assertion can report it.
#[cfg(windows)]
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

// -------------------------------------------------------------------------------------------
// Acceptance 2 — `start` persists, `status` is 0 fresh and nonzero with no daemon
// -------------------------------------------------------------------------------------------

#[test]
fn status_is_nonzero_and_explains_itself_when_no_daemon_is_running() {
    let home = Home::new("nodaemon");
    let run = run_cli(&home.0, &["status"]);
    assert_eq!(run.code, EXIT_NO_DAEMON, "stderr:\n{}", run.stderr);
    assert!(
        run.stderr.contains("cannot reach a daemon"),
        "the message must say what happened:\n{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("manifoldd start"),
        "the message must say what to do about it:\n{}",
        run.stderr
    );
    // Spike 2.1 §7.6: a pipe denial and a TCP denial arrive as different errnos, so the message
    // must not present "nothing is listening" as the only possible reading.
    assert!(
        run.stderr.contains("not the only cause"),
        "the diagnostic overclaims a single cause:\n{}",
        run.stderr
    );
}

#[test]
fn status_is_zero_against_a_fresh_daemon_and_the_daemon_persists() {
    let home = Home::new("status");
    let mut daemon = Daemon::start(&home);

    let first = daemon.cli(&["status"]);
    first.ok();
    assert!(first.stdout.contains("0 running, 0 total"), "{}", first.stdout);

    // "Persists" is the acceptance word: the daemon is still there for a second, independent
    // client after the first one has exited. A one-shot server would pass the first call.
    assert!(!daemon.wait_for_exit(Duration::from_millis(200)), "the daemon exited on its own");
    daemon.cli(&["status"]).ok();
    daemon.cli(&["session", "list"]).ok();

    daemon.cli(&["stop"]).ok();
    assert!(
        daemon.wait_for_exit(Duration::from_secs(5)),
        "the daemon was still running after `stop` returned"
    );
    // And it is really gone, not just unreaped: a fresh client cannot reach it.
    assert_eq!(run_cli(&home.0, &["status"]).code, EXIT_NO_DAEMON);
}

// -------------------------------------------------------------------------------------------
// The instrument, checked before anything concludes from it
// -------------------------------------------------------------------------------------------

#[cfg(windows)]
#[test]
fn the_process_tree_check_can_see_a_process_it_should() {
    let tag = nonce("instrument");

    // Nothing has been spawned yet: a nonce nobody carries must read zero, or the check is
    // matching something it should not.
    assert_eq!(processes_with_nonce(&tag), 0, "a fresh nonce already matched something");

    let mut child = Command::new(fixture_bin())
        .args(["--mode", "wedged", "--nonce", &tag])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawning the control process");

    let alive = await_process_count(&tag, 1, Duration::from_secs(10));
    assert_eq!(
        alive, 1,
        "the check could not see a process that is definitely running (pid {}), so every zero it \
         reports elsewhere is worthless",
        child.id()
    );

    child.kill().expect("killing the control process");
    child.wait().expect("reaping the control process");
    assert_eq!(
        await_process_count(&tag, 0, Duration::from_secs(10)),
        0,
        "the check still sees a process that has been reaped"
    );
}

// -------------------------------------------------------------------------------------------
// Acceptance 3 — `stop` graceful-drains every session, no orphan
// -------------------------------------------------------------------------------------------

#[cfg(windows)]
#[test]
fn stop_drains_every_session_and_leaves_no_orphan() {
    let home = Home::new("stop");
    let tag = nonce("stop");
    let mut daemon = Daemon::start(&home);

    // Two sessions, each of which spawns a grandchild. The grandchild is the whole point: it is
    // reparented the moment its parent dies, so it is unreachable from the daemon's own process
    // tree — the shape of the orphaned console host spike 2.2 §1 measured. A teardown that only
    // kills the process it spawned leaves it running.
    create_session(&daemon, &tag, "tame", true);
    create_session(&daemon, &tag, "wedged", true);

    // POSITIVE CONTROL. Four processes must be visible here. If they are not, the zero asserted
    // after `stop` would prove nothing at all.
    let alive = await_process_count(&tag, 4, Duration::from_secs(10));
    assert_eq!(alive, 4, "expected 2 children + 2 grandchildren alive before stop, saw {alive}");

    let stop = daemon.cli(&["stop"]);
    // Printed so a run of this test is its own evidence: the per-session outcome and timing the
    // daemon reported, not just a green tick.
    println!("--- manifoldd stop ---\n{}", stop.stdout.trim_end());
    stop.ok();
    assert!(stop.stdout.contains("2 session(s) drained"), "{}", stop.stdout);
    assert!(
        !stop.stdout.contains("Abandoned"),
        "a session was abandoned rather than torn down:\n{}",
        stop.stdout
    );

    let left = await_process_count(&tag, 0, Duration::from_secs(10));
    assert_eq!(left, 0, "{left} process(es) survived `stop` — orphans");

    assert!(daemon.wait_for_exit(Duration::from_secs(5)), "the daemon outlived its own `stop`");
}

#[cfg(windows)]
#[test]
fn a_cooperative_session_is_drained_gracefully_rather_than_forced() {
    let home = Home::new("graceful");
    let tag = nonce("graceful");
    let daemon = Daemon::start(&home);
    create_session(&daemon, &tag, "tame", false);
    assert_eq!(await_process_count(&tag, 1, Duration::from_secs(10)), 1, "positive control");

    let stop = daemon.cli(&["stop"]);
    stop.ok();
    // "Graceful drain" is the acceptance, not "everything ends up dead". Force-killing every
    // session would satisfy the no-orphan check while quietly failing this one, so the outcome
    // the daemon reports has to distinguish them.
    assert!(
        stop.stdout.contains("Graceful"),
        "a child that exits on stdin EOF must be drained gracefully, not forced:\n{}",
        stop.stdout
    );
    assert_eq!(await_process_count(&tag, 0, Duration::from_secs(10)), 0);
}

// -------------------------------------------------------------------------------------------
// Acceptance 4 — `kill` force-terminates a wedged child in under 2s
// -------------------------------------------------------------------------------------------

#[cfg(windows)]
#[test]
fn kill_force_terminates_a_wedged_child_in_under_two_seconds() {
    let home = Home::new("kill");
    let tag = nonce("kill");
    let daemon = Daemon::start(&home);

    // `--mode wedged` never reads its stdin, so the graceful signal (stdin EOF) cannot reach it.
    let id = create_session(&daemon, &tag, "wedged", true);
    assert_eq!(
        await_process_count(&tag, 2, Duration::from_secs(10)),
        2,
        "positive control: the wedged child and its grandchild must both be alive before the kill"
    );

    let started = Instant::now();
    let run = daemon.cli(&["kill", &id]);
    let elapsed = started.elapsed();
    println!("--- manifoldd kill {id} (client wall time {elapsed:?}) ---\n{}", run.stdout.trim_end());
    run.ok();

    // The measurement includes client process startup, connect, the daemon's whole teardown, and
    // the response — i.e. what a user actually waits for, not just the internal step.
    assert!(
        elapsed < Duration::from_secs(2),
        "kill took {elapsed:?}, over the 2s acceptance\n{}",
        run.stdout
    );
    assert!(run.stdout.contains("Forced"), "a wedged child must take the forced path:\n{}", run.stdout);

    let left = await_process_count(&tag, 0, Duration::from_secs(10));
    assert_eq!(left, 0, "{left} process(es) survived `kill`");

    let list = daemon.cli(&["session", "list"]);
    list.ok();
    assert!(
        list.stdout.contains("terminated"),
        "the session must be recorded as terminated by us, not as a self-exit:\n{}",
        list.stdout
    );

    daemon.cli(&["stop"]).ok();
}

// -------------------------------------------------------------------------------------------
// The client model spike 2.1 §5 requires: short-lived, connect-per-request peers
// -------------------------------------------------------------------------------------------

#[test]
fn a_connect_per_request_client_is_a_first_class_client() {
    use protocol::daemon_msg::{read_frame, write_frame, Request, RequestPayload, Response};

    let home = Home::new("shim");
    let daemon = Daemon::start(&home);

    // Three separate connections, each carrying exactly one request and then closing — the shape
    // the out-of-process shim Codex spawns will use, since it cannot connect from inside the
    // sandbox and may be short-lived (spike 2.1 §5). Nothing may be remembered between them.
    for _ in 0..3 {
        let mut stream = manifoldd::ipc::connect_at(&home.0).expect("connecting");
        write_frame(&mut stream, &Request::new(RequestPayload::Status)).expect("sending");
        let response: Response =
            read_frame(&mut stream).expect("reading").expect("a response, not EOF");
        assert!(matches!(response.payload, protocol::daemon_msg::ResponsePayload::Status(_)));
    }

    // And the long-lived case still works: two requests down one connection.
    let mut stream = manifoldd::ipc::connect_at(&home.0).expect("connecting");
    for _ in 0..2 {
        write_frame(&mut stream, &Request::new(RequestPayload::ListSessions)).expect("sending");
        let response: Response =
            read_frame(&mut stream).expect("reading").expect("a response, not EOF");
        assert!(matches!(response.payload, protocol::daemon_msg::ResponsePayload::Sessions(_)));
    }
    drop(stream);

    daemon.cli(&["status"]).ok();
    daemon.cli(&["stop"]).ok();
}

#[test]
fn a_client_speaking_the_wrong_protocol_version_is_told_so() {
    use protocol::daemon_msg::{
        read_frame, write_frame, ErrorKind, Request, RequestPayload, Response, ResponsePayload,
    };

    let home = Home::new("version");
    let daemon = Daemon::start(&home);

    let mut stream = manifoldd::ipc::connect_at(&home.0).expect("connecting");
    let mut request = Request::new(RequestPayload::Status);
    request.version = 999;
    write_frame(&mut stream, &request).expect("sending");
    let response: Response = read_frame(&mut stream).expect("reading").expect("a response");
    match response.payload {
        ResponsePayload::Error(e) => assert_eq!(e.kind, ErrorKind::UnsupportedVersion, "{e:?}"),
        other => panic!("expected an UnsupportedVersion error, got {other:?}"),
    }

    daemon.cli(&["stop"]).ok();
}

#[test]
fn a_malformed_frame_is_answered_with_bad_request_and_ends_that_connection_only() {
    use protocol::daemon_msg::{read_frame, ErrorKind, Response, ResponsePayload};

    let home = Home::new("garbage");
    let daemon = Daemon::start(&home);

    {
        // A valid length prefix with a body that is not JSON. The daemon owns other clients'
        // sessions; one client sending nonsense must not be able to take those down with it.
        let mut stream = manifoldd::ipc::connect_at(&home.0).expect("connecting");
        let body = b"this is not a frame";
        stream.write_all(&(body.len() as u32).to_le_bytes()).expect("writing the header");
        stream.write_all(body).expect("writing the body");
        stream.flush().expect("flushing");

        // Read the reply rather than just draining the socket. The daemon does answer a bad
        // frame with a BadRequest before closing, and a test that reads bytes without looking
        // at them would pass identically if it stopped doing so — leaving the client with a
        // bare disconnect and no way to tell a rejected frame from a crashed daemon.
        let response: Response = read_frame(&mut stream)
            .expect("reading the reply")
            .expect("the daemon closed without answering a malformed frame");
        match response.payload {
            ResponsePayload::Error(e) => {
                assert_eq!(e.kind, ErrorKind::BadRequest, "{e:?}");
                assert!(e.message.contains("unreadable frame"), "{e:?}");
            }
            other => panic!("expected a BadRequest error, got {other:?}"),
        }
    }

    daemon.cli(&["status"]).ok();
    daemon.cli(&["stop"]).ok();
}

#[test]
fn killing_an_unknown_session_is_an_error_not_a_crash() {
    let home = Home::new("nosuch");
    let daemon = Daemon::start(&home);
    let run = daemon.cli(&["kill", "4242"]);
    assert_ne!(run.code, EXIT_OK);
    assert!(run.stderr.contains("NoSuchSession"), "{}", run.stderr);
    daemon.cli(&["status"]).ok();
    daemon.cli(&["stop"]).ok();
}
