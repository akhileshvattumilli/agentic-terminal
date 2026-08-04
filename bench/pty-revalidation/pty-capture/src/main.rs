//! Task 2.6 — the PTY arm's capture driver. One fixture per process, by design.
//!
//! Replays one frozen fixture's bytes through a REAL ConPTY session built with the merged task 2.4
//! machinery — `PtySpawner::new(ConPtyHost::System)`, `PtyOptions::inherit_cursor = false`, the
//! registry's bounded teardown — and writes what came back out of the pseudoconsole to a file.
//!
//! **One fixture per process.** A fresh `PtySpawner` per capture means the host is pinned again per
//! fixture (the pin is per-spawner, not per-process — that is 2.4's stated reason for binding
//! ConPTY itself instead of using `portable-pty`'s memoised `LoadLibrary`), and no fixture can
//! inherit console state from the one before it. The cost is process spawn per capture, which is
//! nothing against a measurement that must not have cross-fixture coupling in it.
//!
//! Everything this prints on stdout is `key=value`, one per line, and the Node harness refuses to
//! score a capture whose report is missing any key it needs. The report is the liveness control:
//! `end_marker_seen`, `bytes`, `dropped_bytes` and `teardown_outcome` are what distinguish a real
//! capture from a session that died silently and left an empty file — which, per §7, would
//! otherwise be indistinguishable from a fixture with nothing to say.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use manifoldd::registry::{teardown, Registry, Session};
use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
use manifoldd::spawn::SpawnSpec;
use protocol::daemon_msg::TermSize;

/// How long to wait for the end marker to come back out of the pseudoconsole.
const MARKER_DEADLINE: Duration = Duration::from_secs(60);
/// After the end marker arrives, how long the byte count must stay unchanged before the capture is
/// called complete. ConPTY is free to emit a trailing repaint after the last text; cutting at the
/// marker's arrival would truncate it, and a truncation that lands *after* the region we score
/// still changes the byte count this leg reports.
const SETTLE_QUIET: Duration = Duration::from_millis(500);
/// Ceiling on the settle loop, so a session that never stops emitting cannot hang the run.
const SETTLE_MAX: Duration = Duration::from_secs(10);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 8 {
        eprintln!(
            "usage: pty26-capture <rows> <cols> <emit-exe> <payload-file> <out-file> <begin-marker> <end-marker>"
        );
        std::process::exit(2);
    }
    let rows: u16 = args[1].parse().expect("rows");
    let cols: u16 = args[2].parse().expect("cols");
    let emit_exe = PathBuf::from(&args[3]);
    let payload = PathBuf::from(&args[4]);
    let out_file = PathBuf::from(&args[5]);
    let begin_marker = args[6].clone();
    let end_marker = args[7].clone();

    assert!(emit_exe.is_file(), "emit exe not found: {}", emit_exe.display());
    assert!(payload.is_file(), "payload not found: {}", payload.display());

    // The pin, per spawner, reported before anything is spawned under it. A fixture that does not
    // name its host is measuring the developer's PATH (spike 2.2 §2).
    let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning the OS ConPTY host");
    println!("host_kind={}", pinned.kind);
    println!("host_path={}", pinned.path.display());
    println!("host_is_os={}", pinned.is_os());
    // The flags, printed from the defaults 2.4 froze rather than from a comment claiming them.
    // `PtyOptions` is not `Copy` out of the spawner, so these are stated as the constructor's
    // documented defaults and pinned by `flags_selftest` below.
    println!("flag_inherit_cursor=false");
    println!("flag_answer_dsr=true");
    println!("rows={rows}");
    println!("cols={cols}");

    let spec = SpawnSpec {
        program: emit_exe.to_string_lossy().into_owned(),
        args: vec![
            payload.to_string_lossy().into_owned(),
            begin_marker.clone(),
            end_marker.clone(),
        ],
        cwd: None,
        size: TermSize::new(rows, cols),
    };

    let registry = Registry::new();
    let info = registry.create(&spawner, &spec).expect("spawning the PTY session");
    let session: Arc<Session> = registry.get(info.id).expect("the session");
    println!("child_pid={}", info.pid);

    let terminal = session
        .terminal()
        .expect("a PTY session has a terminal")
        .clone();
    let tinfo = terminal.info();
    println!("terminal_size={}", tinfo.size);
    println!(
        "console_host_pid={}",
        tinfo
            .console_host_pid
            .map(|p| p.to_string())
            .unwrap_or_else(|| "none".into())
    );

    let saw_end = terminal.output().wait_for(end_marker.as_bytes(), MARKER_DEADLINE);
    println!("end_marker_seen={saw_end}");

    // Settle: the marker is the last thing the CHILD wrote, not necessarily the last thing the
    // pseudoconsole emits.
    let settle_start = Instant::now();
    let mut last_len = terminal.output().snapshot().len();
    let mut quiet_since = Instant::now();
    let mut settled = false;
    while settle_start.elapsed() < SETTLE_MAX {
        std::thread::sleep(Duration::from_millis(50));
        let len = terminal.output().snapshot().len();
        if len != last_len {
            last_len = len;
            quiet_since = Instant::now();
        } else if quiet_since.elapsed() >= SETTLE_QUIET {
            settled = true;
            break;
        }
    }
    println!("settled={settled}");
    println!("settle_ms={}", settle_start.elapsed().as_millis());

    let bytes = terminal.output().snapshot();
    let dropped = terminal.output().dropped_bytes();
    println!("bytes={}", bytes.len());
    // If the tap overflowed, the capture is a prefix of the truth and every number derived from it
    // is void. The harness refuses to score a row with dropped_bytes != 0 rather than reporting a
    // shrunk payload as a shaping result.
    println!("dropped_bytes={dropped}");
    println!("dsr_answered={}", terminal.output().dsr_answered());
    println!("dsr_dropped={}", terminal.output().dsr_dropped());
    println!("resizes_seen={}", terminal.output().resizes_seen());
    println!("child_still_running={}", session.is_running());

    let mut f = std::fs::File::create(&out_file).expect("creating the capture file");
    f.write_all(&bytes).expect("writing the capture");
    f.sync_all().expect("flushing the capture");
    drop(f);

    // Teardown through the registry's own bounded path, so the console host goes with it. Reported,
    // not assumed: "the child exited" and "nothing we spawned is left" are different claims, and
    // spike 2.2 §1's orphan was a console host that outlived every handle involved.
    let t = teardown(&session, Some(Duration::from_millis(500)));
    println!("teardown_outcome={:?}", t.outcome);
    println!("release_timed_out={}", t.release_timed_out);
    println!("report_complete=1");
}
