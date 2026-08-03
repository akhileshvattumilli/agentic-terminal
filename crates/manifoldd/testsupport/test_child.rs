//! A child process for the task-2.3 integration tests. Not product code — it lives outside
//! `src/` and the daemon never references it. It is nonetheless a `[[bin]]`, because `cargo test`
//! does not build examples; see the note in `Cargo.toml`.
//!
//! It exists because the acceptances are about *other people's processes*: "no orphan" and
//! "force-terminate a wedged child" cannot be demonstrated against a cooperative child, and they
//! cannot be demonstrated at all against a mock. So this provides the two shapes that matter:
//!
//! - `--mode tame` reads stdin to EOF and exits, which is what the graceful path expects;
//! - `--mode wedged` never reads stdin and never exits, which is what it expects to fail against.
//!
//! `--grandchild` makes it spawn a copy of itself first. That is the case a naive teardown gets
//! wrong: killing the process the daemon spawned leaves the one *it* spawned behind, reparented
//! and unreachable from the daemon's own process tree — the exact shape of the orphaned console
//! host spike 2.2 §1 measured.
//!
//! `--nonce` puts a unique string in the process's command line so a process-tree check can find
//! every process belonging to one test, by identity rather than by pid (pids are reused; a test
//! that concludes "gone" from a dead pid can be reading a different process entirely).

use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode = "tame";
    let mut nonce = String::new();
    let mut grandchild = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                mode = match args.get(i) {
                    Some(m) => Box::leak(m.clone().into_boxed_str()),
                    None => panic!("--mode needs a value"),
                };
            }
            "--nonce" => {
                i += 1;
                nonce = args.get(i).cloned().expect("--nonce needs a value");
            }
            "--grandchild" => grandchild = true,
            other => panic!("fixture_child: unknown argument {other}"),
        }
        i += 1;
    }

    if grandchild {
        spawn_grandchild(&nonce);
    }
    match mode {
        "tame" => {
            // Read to EOF. When the daemon closes the stdin pipe, this returns and we exit —
            // the cooperative response to a graceful stop.
            let mut sink = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut sink);
        }
        "wedged" => loop {
            // Never reads stdin, so EOF on it is not observable here; never returns. On Unix
            // SIGTERM would still land, which is why the wedged-session tests are Windows-only
            // (see `spawn/unix.rs` — that path is typechecked, not exercised).
            thread::sleep(Duration::from_millis(50));
        },
        other => panic!("fixture_child: unknown mode {other}"),
    }
}

/// Spawn a wedged copy of ourselves and **deliberately never wait for it**.
///
/// `clippy::zombie_processes` is right in general and wrong here: this process is meant to leave
/// a descendant behind when it goes, because that descendant is the orphan the no-orphan
/// acceptance has to detect. Reaping it would delete the thing under test.
#[allow(clippy::zombie_processes)]
fn spawn_grandchild(nonce: &str) {
    let me = std::env::current_exe().expect("current_exe");
    Command::new(me)
        // Always wedged: its whole job is to still be there if teardown only reached the process
        // the daemon spawned directly.
        .args(["--mode", "wedged", "--nonce", nonce])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawning the grandchild");
}
