//! The accept loop and request handling.
//!
//! # `start` runs until stopped; it does not daemonize
//!
//! The brief allows either for the skeleton, so: **`manifoldd start` runs in the foreground until
//! `manifoldd stop`**, and forking/service-registration is deliberately not built. Two reasons.
//! It keeps the process's stdout available as a readiness channel, which is what lets a client —
//! or a test — know the endpoint is bound without polling for it; and detaching is a
//! platform-specific decision (a Windows service, a launchd job, a double-fork) that should be
//! made once the daemon's supervision story exists, not guessed at now.
//!
//! # One request per connection is the supported shape
//!
//! Spike 2.1 §5 settled that Codex reaches the daemon through a shim it spawns rather than by
//! connecting itself, and that shim may be short-lived. So a connection carries no state: the
//! loop below reads frames until EOF and answers each one identically, whether it is the first
//! or the fifth. Nothing is remembered between them and nothing needs to be.

use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use interprocess::local_socket::traits::ListenerExt as _;
use protocol::daemon_msg::{
    read_frame, write_frame, DaemonError, DaemonStatus, ErrorKind, Request, RequestPayload,
    Response, ResponsePayload, DAEMON_PROTOCOL_VERSION,
};

use crate::bounded::run_bounded;
use crate::ipc;
use crate::registry::{teardown, Registry};
use crate::spawn::pty::{ConPtyHost, PtySpawner};
use crate::spawn::{ProcessSpawner, SessionSpawner, SpawnSpec};

/// Printed on stdout, and flushed, the moment the endpoint is bound and accepting.
///
/// A readiness line rather than a retry loop: a client that polls cannot distinguish "not up
/// yet" from "will never come up", and would have to pick a timeout that is either flaky or
/// slow. This says it exactly once, at the moment it becomes true.
pub const READY_PREFIX: &str = "manifoldd: listening on ";

/// How long the stop handler waits for the client to finish reading its response before the
/// process exits. See [`serve`].
const CLIENT_DRAIN: Duration = Duration::from_millis(500);

/// Printed on stderr once, at startup, naming the ConPTY implementation every PTY session in
/// this daemon will be created under.
///
/// Spike 2.2 §2: two implementations, chosen by `PATH`, disagreeing on the resize repaint the
/// VT-grid design rests on. A support transcript or a bug report from a daemon that did not say
/// which one it had is a measurement of the reporter's `PATH`, so the daemon says it unprompted.
pub const PINNED_HOST_PREFIX: &str = "manifoldd: conpty host ";

struct Daemon {
    registry: Registry,
    spawner: Box<dyn SessionSpawner>,
    /// `Err` on a platform or configuration where no PTY host could be pinned. Kept as the
    /// original error so a `CreateSession` asking for a PTY is told *why*, once, rather than the
    /// daemon refusing to start over a capability most sessions do not use.
    pty_spawner: Result<PtySpawner, String>,
    started: Instant,
    endpoint: String,
}

/// Bind, announce, and serve until a `StopDaemon` request arrives.
pub fn serve() -> io::Result<()> {
    let endpoint = ipc::endpoint_label()?;
    let listener = ipc::bind()?;

    // Pinned here, at process start, before any session exists — which is the constraint, not a
    // convenience. See `spawn/pty/mod.rs`.
    let pty_spawner = match PtySpawner::new(ConPtyHost::System) {
        Ok((spawner, pinned)) => {
            eprintln!("{PINNED_HOST_PREFIX}{pinned}");
            Ok(spawner)
        }
        Err(e) => {
            eprintln!("manifoldd: no ConPTY host could be pinned: {e}");
            Err(e.to_string())
        }
    };

    let daemon = Arc::new(Daemon {
        registry: Registry::new(),
        spawner: Box::new(ProcessSpawner),
        pty_spawner,
        started: Instant::now(),
        endpoint: endpoint.clone(),
    });

    println!("{READY_PREFIX}{endpoint}");
    use std::io::Write;
    io::stdout().flush()?;

    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let daemon = Arc::clone(&daemon);
                // A thread per connection, and connections are short. A hostile or hung client
                // must not be able to stop the daemon answering anyone else, which is what
                // handling connections inline on the accept loop would allow.
                let spawned = std::thread::Builder::new()
                    .name("manifoldd-conn".into())
                    .spawn(move || handle_connection(&daemon, stream));
                if let Err(e) = spawned {
                    eprintln!("manifoldd: could not start a connection thread: {e}");
                }
            }
            // One failed accept is not a reason to take the daemon down and strand every
            // running session with it.
            Err(e) => eprintln!("manifoldd: accept failed: {e}"),
        }
    }
    Ok(())
}

fn handle_connection(daemon: &Daemon, mut stream: ipc::Stream) {
    loop {
        let request: Request = match read_frame(&mut stream) {
            Ok(Some(request)) => request,
            // Clean end of a connect-per-request client. Nothing to clean up: there is no
            // per-connection state by design.
            Ok(None) => return,
            Err(e) => {
                // A malformed frame ends this connection and nothing else. The daemon owns other
                // clients' sessions; it does not get to die because one of them sent garbage.
                let _ = write_frame(
                    &mut stream,
                    &Response::new(ResponsePayload::Error(DaemonError {
                        kind: ErrorKind::BadRequest,
                        message: format!("unreadable frame: {e}"),
                    })),
                );
                return;
            }
        };

        let (response, stop) = handle_request(daemon, request);
        if write_frame(&mut stream, &response).is_err() {
            return;
        }

        if stop {
            // Every session is already down; what is left is making sure the client got its
            // report. Waiting for the peer to close is that confirmation, and it is bounded
            // because a client that never closes must not keep a drained daemon alive.
            run_bounded(CLIENT_DRAIN, move || {
                use std::io::Read;
                let mut sink = [0u8; 1];
                let _ = stream.read(&mut sink);
            });
            // Deliberate: teardown is complete and the accept loop has no wakeup channel. The
            // alternative — a shutdown flag the loop checks — cannot be checked while blocked in
            // `accept`, so it would need a self-connect to unblock, which is more moving parts
            // than exiting a process that has nothing left to do.
            std::process::exit(0);
        }
    }
}

fn handle_request(daemon: &Daemon, request: Request) -> (Response, bool) {
    if request.version != DAEMON_PROTOCOL_VERSION {
        return (
            error(
                ErrorKind::UnsupportedVersion,
                format!(
                    "client speaks daemon protocol v{}, this daemon speaks v{DAEMON_PROTOCOL_VERSION}",
                    request.version
                ),
            ),
            false,
        );
    }

    match request.payload {
        RequestPayload::Status => {
            let (total, running) = daemon.registry.counts();
            (
                Response::new(ResponsePayload::Status(DaemonStatus {
                    pid: std::process::id(),
                    endpoint: daemon.endpoint.clone(),
                    sessions_total: total,
                    sessions_running: running,
                    uptime_ms: daemon.started.elapsed().as_millis() as u64,
                })),
                false,
            )
        }

        RequestPayload::ListSessions => (
            Response::new(ResponsePayload::Sessions(daemon.registry.list())),
            false,
        ),

        RequestPayload::CreateSession(create) => {
            if create.program.trim().is_empty() {
                return (
                    error(ErrorKind::BadRequest, "no program to run".into()),
                    false,
                );
            }
            let spec = SpawnSpec {
                program: create.program,
                args: create.args,
                cwd: create.cwd.map(Into::into),
                // Clamped on arrival: the size came off the wire and §7 G5 measured ConPTY
                // accepting 0x0 without complaint.
                size: create.pty.unwrap_or_default().clamped(),
            };
            // The choice of spawner is the *only* thing `pty` changes. Everything below the seam
            // — registry, wait thread, teardown state machine — is identical for both.
            let spawner: &dyn SessionSpawner = if create.pty.is_some() {
                match daemon.pty_spawner.as_ref() {
                    Ok(spawner) => spawner,
                    Err(why) => return (error(ErrorKind::SpawnFailed, no_pty_host(why)), false),
                }
            } else {
                daemon.spawner.as_ref()
            };
            match daemon.registry.create(spawner, &spec) {
                Ok(info) => (Response::new(ResponsePayload::Session(info)), false),
                Err(e) => (error(ErrorKind::SpawnFailed, e.to_string()), false),
            }
        }

        RequestPayload::KillSession { id } => match daemon.registry.get(id) {
            Some(session) => (
                Response::new(ResponsePayload::Killed(teardown(&session, None))),
                false,
            ),
            None => (
                error(ErrorKind::NoSuchSession, format!("no session {id}")),
                false,
            ),
        },

        RequestPayload::StopDaemon => {
            // **Close the bus before draining, not after.** Every client parked in a `GetEvents` is
            // woken immediately and told `closed: true`, so a drain does not wait out an abandoned
            // wait — and a parked client learns the daemon is going away rather than timing out and
            // being unable to tell that from a quiet session.
            daemon.registry.events().close();
            let outcome = daemon.registry.drain_all();
            (Response::new(ResponsePayload::Stopping(outcome)), true)
        }

        // Task 2.10. The blocking read side: this thread parks on the bus's `Condvar` until an
        // event after `since` exists, the bus closes, or `wait_ms` elapses. A thread per connection
        // is what makes that affordable — see the module header.
        RequestPayload::GetEvents { since, wait_ms } => (
            Response::new(ResponsePayload::Events(
                daemon.registry.events().get_events(since, wait_ms),
            )),
            false,
        ),
    }
}

fn error(kind: ErrorKind, message: String) -> Response {
    Response::new(ResponsePayload::Error(DaemonError { kind, message }))
}

/// What a client is told when it asks for a PTY session on a daemon that could not bind ConPTY.
///
/// Three things, in order, because a client that only learns "it failed" cannot act:
///
/// 1. **What failed**, verbatim from `PtySpawner::new` — which names the module it tried and what
///    the OS said, so a missing export and a load failure are distinguishable.
/// 2. **What still works.** The daemon did not refuse to start; sessions without a terminal never
///    touch ConPTY and are unaffected. That is the difference between a degraded daemon and a
///    dead one, and the response is the only place a client can learn which it is talking to.
/// 3. **That there is no fallback**, stated rather than left to be discovered. The Windows 11
///    floor means no winpty ships with the OS and `manifoldd` bundles none, so an error that
///    merely says "PTY unavailable" invites a search for a switch that does not exist.
fn no_pty_host(why: &str) -> String {
    format!(
        "this daemon could not bind a ConPTY host at startup, so PTY-backed sessions are \
         unavailable for its whole life: {why}. Sessions created without a terminal are \
         unaffected and still work — they are spawned as plain child processes and never touch \
         ConPTY. There is no fallback PTY implementation: this daemon does not bundle winpty and \
         Windows 11 does not ship one, so this is not a mode that can be re-enabled at runtime."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::daemon_msg::CreateSession;

    /// A daemon in exactly the state item B is about: ConPTY could not be bound, everything else
    /// is fine. Built directly rather than through `serve`, because the failure has to be
    /// *arranged* — on this machine `PtySpawner::new(ConPtyHost::System)` succeeds, and a test
    /// that could only observe the healthy path would be asserting nothing about the sick one.
    fn daemon_without_a_pty_host(why: &str) -> Daemon {
        Daemon {
            registry: Registry::new(),
            spawner: Box::new(ProcessSpawner),
            pty_spawner: Err(why.to_string()),
            started: Instant::now(),
            endpoint: "test-endpoint".into(),
        }
    }

    fn create(program: &str, pty: Option<protocol::daemon_msg::TermSize>) -> Request {
        Request::new(RequestPayload::CreateSession(CreateSession {
            program: program.into(),
            args: vec![],
            cwd: None,
            pty,
        }))
    }

    fn error_message(response: &Response) -> &str {
        match &response.payload {
            ResponsePayload::Error(e) => &e.message,
            other => panic!("expected an error, got {other:?}"),
        }
    }

    /// **Item B's acceptance, at the layer a client actually sees it.**
    ///
    /// A daemon that could not bind ConPTY must still be a working daemon: it answers, it says
    /// what failed, it says what still works, and it does not invent a fallback that does not
    /// exist on this platform.
    #[test]
    fn a_daemon_that_could_not_bind_conpty_says_what_failed_and_what_still_works() {
        let daemon = daemon_without_a_pty_host(
            "loading the ConPTY host for System: The specified module could not be found. \
             (os error 126)",
        );
        let (response, stop) = handle_request(
            &daemon,
            create("cmd.exe", Some(protocol::daemon_msg::TermSize::new(24, 80))),
        );
        assert!(!stop, "a failed PTY create must not stop the daemon");
        let message = error_message(&response);

        assert!(
            message.contains("os error 126"),
            "the original binding failure is not carried through: {message}"
        );
        assert!(
            message.contains("without a terminal are unaffected"),
            "the response does not say what still works: {message}"
        );
        assert!(
            message.contains("no fallback"),
            "the response does not rule out a fallback that does not exist: {message}"
        );
        assert!(
            !message.to_ascii_lowercase().contains("try ")
                && !message.contains("winpty is available"),
            "the response points at a fallback: {message}"
        );
    }

    /// The other half, and the one that makes the first half a *degradation* rather than an
    /// outage: the same daemon still creates non-PTY sessions.
    #[test]
    fn the_plain_spawner_still_works_on_a_daemon_with_no_conpty_host() {
        let daemon = daemon_without_a_pty_host("no ConPTY host");
        // `cmd.exe` with no arguments, so it parks reading the stdin pipe `ProcessSpawner` gives
        // it and is still running when the assertions below look. `CARGO_BIN_EXE_*` is not
        // available to unit tests, only to integration tests, so the crate's own fixture child
        // cannot be named from here.
        let (response, _) = handle_request(&daemon, create("cmd.exe", None));
        let info = match &response.payload {
            ResponsePayload::Session(info) => info.clone(),
            other => panic!("a non-PTY create was refused on a daemon with no PTY: {other:?}"),
        };
        assert!(info.pid != 0, "no pid was reported");
        assert!(
            info.terminal.is_none(),
            "a pipe-exec session must not report a terminal"
        );
        // Kill what the test spawned, through the daemon's own path.
        let session = daemon.registry.get(info.id).expect("the session");
        teardown(&session, None);
        assert!(!session.is_running(), "the test left a session running");
    }
}
