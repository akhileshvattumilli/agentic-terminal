//! Argument parsing and the client half of every subcommand.
//!
//! Hand-rolled rather than `clap`, matching the rest of the workspace, which takes no
//! argument-parsing dependency. The grammar is six commands with one flag between them; a parser
//! generator would be more code in the manifest than it removes from this file.
//!
//! Every command except `start` is a client: it connects, sends exactly one request, reads
//! exactly one response, and exits. That is the connect-per-request shape spike 2.1 §5 requires
//! the daemon to support — so the daemon's primary client exercises it on every invocation,
//! rather than it being a secondary path only a shim ever takes.

use std::io::Write;

use protocol::daemon_msg::{
    read_frame, write_frame, CreateSession, Request, RequestPayload, Response, ResponsePayload,
    SessionId, SessionInfo, SessionState, Teardown, TermSize,
};

use crate::ipc;
use crate::server;

/// Everything went as asked.
pub const EXIT_OK: i32 = 0;
/// The command line could not be understood.
pub const EXIT_USAGE: i32 = 2;
/// The daemon could not be reached. **Distinct from [`EXIT_DAEMON_ERROR`] on purpose**: "nothing
/// answered" and "the daemon answered and said no" are different outcomes for a script.
pub const EXIT_NO_DAEMON: i32 = 3;
/// The daemon answered with an error.
pub const EXIT_DAEMON_ERROR: i32 = 4;

const USAGE: &str = "\
manifoldd — Manifold session daemon

USAGE:
  manifoldd start                       run the daemon in the foreground until `stop`
  manifoldd status                      report on the running daemon (exit 3 if none)
  manifoldd stop                        drain every session, then stop the daemon
  manifoldd kill <session-id>           force-terminate one session now
  manifoldd session create [--cwd DIR] [--pty [--size ROWSxCOLS]] -- <program> [args...]
  manifoldd session list                list every session, running and exited

  --pty runs the program under a real ConPTY (a terminal, not a pipe). --size defaults to
  24x80, the size every measurement in daemon/spikes/conpty.md was taken at.

EXIT CODES:
  0 ok   2 usage   3 no daemon reachable   4 daemon returned an error

The endpoint is derived from $MANIFOLD_HOME (else ~/.manifold): a named pipe on Windows, a
filesystem-path unix socket elsewhere. Never TCP.
";

pub fn run(args: Vec<String>) -> i32 {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        eprint!("{USAGE}");
        return EXIT_USAGE;
    };

    match command.as_str() {
        "start" => start(),
        "status" => status(),
        "stop" => stop(),
        "kill" => kill(args.next()),
        "session" => session(args),
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            EXIT_OK
        }
        other => {
            eprintln!("manifoldd: unknown command `{other}`\n");
            eprint!("{USAGE}");
            EXIT_USAGE
        }
    }
}

fn start() -> i32 {
    match server::serve() {
        Ok(()) => EXIT_OK,
        Err(e) => {
            eprintln!("manifoldd: could not start: {e}");
            // A bind failure is most often "a daemon is already listening there", which is a
            // transport-level answer, not the daemon refusing a request.
            EXIT_NO_DAEMON
        }
    }
}

/// Connect, send one request, read one response, close. The whole client.
fn ask(payload: RequestPayload) -> Result<ResponsePayload, i32> {
    let endpoint = match ipc::endpoint_label() {
        Ok(endpoint) => endpoint,
        Err(e) => {
            eprintln!("manifoldd: {e}");
            return Err(EXIT_NO_DAEMON);
        }
    };

    let mut stream = match ipc::connect() {
        Ok(stream) => stream,
        Err(e) => {
            eprintln!("{}", ipc::describe_connect_failure(&endpoint, &e));
            return Err(EXIT_NO_DAEMON);
        }
    };

    if let Err(e) = write_frame(&mut stream, &Request::new(payload)) {
        eprintln!("manifoldd: sending the request to {endpoint} failed: {e}");
        return Err(EXIT_NO_DAEMON);
    }

    match read_frame::<_, Response>(&mut stream) {
        Ok(Some(response)) => Ok(response.payload),
        Ok(None) => {
            eprintln!(
                "manifoldd: the daemon at {endpoint} closed the connection without answering"
            );
            Err(EXIT_NO_DAEMON)
        }
        Err(e) => {
            eprintln!("manifoldd: reading the reply from {endpoint} failed: {e}");
            Err(EXIT_NO_DAEMON)
        }
    }
}

/// Print a daemon-side error and turn it into an exit code.
fn unexpected(payload: ResponsePayload) -> i32 {
    match payload {
        ResponsePayload::Error(e) => {
            eprintln!("manifoldd: {:?}: {}", e.kind, e.message);
            EXIT_DAEMON_ERROR
        }
        other => {
            eprintln!("manifoldd: unexpected reply from the daemon: {other:?}");
            EXIT_DAEMON_ERROR
        }
    }
}

fn status() -> i32 {
    match ask(RequestPayload::Status) {
        Err(code) => code,
        Ok(ResponsePayload::Status(s)) => {
            println!("daemon   pid {} on {}", s.pid, s.endpoint);
            println!("uptime   {} ms", s.uptime_ms);
            println!(
                "sessions {} running, {} total",
                s.sessions_running, s.sessions_total
            );
            EXIT_OK
        }
        Ok(other) => unexpected(other),
    }
}

fn stop() -> i32 {
    match ask(RequestPayload::StopDaemon) {
        Err(code) => code,
        Ok(ResponsePayload::Stopping(outcome)) => {
            for t in &outcome.sessions {
                print_teardown(t);
            }
            println!("stopped: {} session(s) drained", outcome.sessions.len());
            // An abandoned session means something may still be running. Saying "stopped" and
            // exiting 0 over the top of that would be the report lying about the thing this
            // command exists to guarantee.
            if outcome.sessions.iter().any(|t| {
                matches!(t.outcome, protocol::daemon_msg::TeardownOutcome::Abandoned)
                    || t.release_timed_out
            }) {
                eprintln!("manifoldd: at least one session did not confirm teardown (see above)");
                return EXIT_DAEMON_ERROR;
            }
            EXIT_OK
        }
        Ok(other) => unexpected(other),
    }
}

fn kill(id: Option<String>) -> i32 {
    let Some(id) = id else {
        eprintln!("manifoldd: kill needs a session id\n");
        eprint!("{USAGE}");
        return EXIT_USAGE;
    };
    let Ok(id) = id.parse::<SessionId>() else {
        eprintln!("manifoldd: `{id}` is not a session id");
        return EXIT_USAGE;
    };

    match ask(RequestPayload::KillSession { id }) {
        Err(code) => code,
        Ok(ResponsePayload::Killed(t)) => {
            print_teardown(&t);
            if matches!(t.outcome, protocol::daemon_msg::TeardownOutcome::Abandoned) {
                return EXIT_DAEMON_ERROR;
            }
            EXIT_OK
        }
        Ok(other) => unexpected(other),
    }
}

fn session(mut args: impl Iterator<Item = String>) -> i32 {
    match args.next().as_deref() {
        Some("list") => match ask(RequestPayload::ListSessions) {
            Err(code) => code,
            Ok(ResponsePayload::Sessions(sessions)) => {
                if sessions.is_empty() {
                    println!("no sessions");
                }
                for s in &sessions {
                    print_session(s);
                }
                EXIT_OK
            }
            Ok(other) => unexpected(other),
        },
        Some("create") => create_session(args),
        _ => {
            eprintln!("manifoldd: session needs `create` or `list`\n");
            eprint!("{USAGE}");
            EXIT_USAGE
        }
    }
}

/// Parse `ROWSxCOLS`. Rejects rather than clamps: a user who typed `0x80` made a mistake, and
/// silently running them at 1x80 would hide it. The clamp exists for the wire, where the peer may
/// not be a person.
fn parse_size(text: &str) -> Result<TermSize, String> {
    let (rows, cols) = text
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("`{text}` is not a size; write it as ROWSxCOLS, e.g. 24x80"))?;
    let rows: u16 = rows
        .trim()
        .parse()
        .map_err(|_| format!("`{rows}` is not a row count"))?;
    let cols: u16 = cols
        .trim()
        .parse()
        .map_err(|_| format!("`{cols}` is not a column count"))?;
    if rows == 0 || cols == 0 {
        return Err(format!("a terminal cannot be {rows}x{cols}"));
    }
    Ok(TermSize::new(rows, cols))
}

fn create_session(args: impl Iterator<Item = String>) -> i32 {
    let mut cwd = None;
    let mut pty = false;
    let mut size = TermSize::default();
    let mut rest = args.peekable();

    while let Some(arg) = rest.peek() {
        match arg.as_str() {
            "--pty" => {
                rest.next();
                pty = true;
            }
            "--size" => {
                rest.next();
                match rest.next().as_deref().map(parse_size) {
                    Some(Ok(parsed)) => size = parsed,
                    Some(Err(why)) => {
                        eprintln!("manifoldd: {why}");
                        return EXIT_USAGE;
                    }
                    None => {
                        eprintln!("manifoldd: --size needs a value, e.g. 24x80");
                        return EXIT_USAGE;
                    }
                }
            }
            "--cwd" => {
                rest.next();
                match rest.next() {
                    Some(dir) => cwd = Some(dir),
                    None => {
                        eprintln!("manifoldd: --cwd needs a directory");
                        return EXIT_USAGE;
                    }
                }
            }
            "--" => {
                rest.next();
                break;
            }
            other => {
                eprintln!("manifoldd: unexpected argument `{other}`; the program goes after `--`");
                return EXIT_USAGE;
            }
        }
    }

    let mut program_and_args = rest;
    let Some(program) = program_and_args.next() else {
        eprintln!("manifoldd: session create needs a program after `--`\n");
        eprint!("{USAGE}");
        return EXIT_USAGE;
    };

    if !pty && size != TermSize::default() {
        eprintln!("manifoldd: --size only means something with --pty");
        return EXIT_USAGE;
    }

    let payload = RequestPayload::CreateSession(CreateSession {
        program,
        args: program_and_args.collect(),
        cwd,
        pty: pty.then_some(size),
    });

    match ask(payload) {
        Err(code) => code,
        Ok(ResponsePayload::Session(s)) => {
            print_session(&s);
            EXIT_OK
        }
        Ok(other) => unexpected(other),
    }
}

fn print_session(s: &SessionInfo) {
    let state = match &s.state {
        SessionState::Running => "running".to_string(),
        SessionState::Exited { code } => format!("exited({})", show_code(*code)),
        SessionState::Terminated { code } => format!("terminated({})", show_code(*code)),
    };
    let command = if s.args.is_empty() {
        s.program.clone()
    } else {
        format!("{} {}", s.program, s.args.join(" "))
    };
    println!("{:<4} pid {:<8} {:<22} {}", s.id, s.pid, state, command);
    // Named on every listing, not only on request: spike 2.2 §2 measured two ConPTY
    // implementations disagreeing on the behaviour the VT grid depends on, so a session record
    // that does not say which one it ran under is missing the fact that explains it.
    if let Some(t) = &s.terminal {
        println!(
            "     pty {} host {} ({}) console-host {}",
            t.size,
            t.host,
            t.host_path,
            t.console_host_pid
                .map(|p| p.to_string())
                .unwrap_or_else(|| "UNIDENTIFIED".into())
        );
    }
    let _ = std::io::stdout().flush();
}

fn print_teardown(t: &Teardown) {
    println!(
        "{:<4} pid {:<8} {:?} in {} ms{}",
        t.id,
        t.pid,
        t.outcome,
        t.elapsed_ms,
        if t.release_timed_out {
            "  [release timed out]"
        } else {
            ""
        }
    );
}

fn show_code(code: Option<i32>) -> String {
    code.map(|c| c.to_string())
        .unwrap_or_else(|| "no code".into())
}
