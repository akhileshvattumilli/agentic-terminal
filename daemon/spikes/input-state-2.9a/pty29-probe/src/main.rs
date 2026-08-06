//! Task 2.9a — the trajectory capture driver. One wedge per process, by design.
//!
//! Spawns one fixture through the merged task 2.4 machinery (`PtySpawner::new(ConPtyHost::System)`,
//! `inherit_cursor = false`, the registry's bounded teardown), attaches a task 2.5 [`GridCore`] to
//! the session's event stream, and records a **time series** rather than a final screen. The
//! question 2.9a asks is not "what did the screen end up saying" but "what does an observer see
//! WHILE the program is wedged", so a final-state capture cannot answer it.
//!
//! # The scripted timeline, and why the input write is the instrument
//!
//! ```text
//!   t=0 ............ observe_ms ............ | write input | ..... post_input_ms ..... teardown
//!        phase = "pre"                          input_at      phase = "post"
//! ```
//!
//! **`unwedged` is the liveness control of this whole spike.** Quiescence is not evidence that a
//! program is waiting for input — a program computing silently produces the identical trace, which
//! is exactly what the `busyquiet` fixture exists to prove. The only thing that establishes
//! "this fixture really was blocked on a read" is that **feeding it input made it proceed**. So
//! every capture writes its scripted input at a known instant and records how many bytes arrived
//! afterwards. A wedge arm with `post_bytes == 0` is a VOID capture, not a quiet one; a negative
//! arm with `post_bytes > 0` means the fixture is not the negative control it claims to be.
//!
//! This is `docs/agent-workflow.md` §7 applied to the fixture rather than to the assertion: the
//! absence of output during the wedge window is only interpretable once the mechanism producing
//! it has been independently proven to be a blocking read.
//!
//! # What is recorded, and what is deliberately not
//!
//! Recorded per sample: cursor position, milliseconds since the last output event, the cursor's
//! own row text, the screen tail, damage row count, grid health, and whether the child is still
//! running. Those are the signals a 2.9b detector could actually read on a live session.
//!
//! Not recorded: anything requiring a syscall against the child (CPU time, thread state, handle
//! introspection). The roadmap's premise is that no portable such signal exists, and a spike that
//! quietly used a Windows-only one would answer a question 2.9b is not allowed to ask.
//!
//! Everything on stdout is `key=value`, one per line. The Node harness refuses to score a capture
//! whose report is missing a key it needs — task 2.6 §3's rule, for the same reason.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use manifoldd::registry::{teardown, Registry, Session};
use manifoldd::spawn::pty::{ConPtyHost, PtyEvent, PtySpawner};
use manifoldd::spawn::SpawnSpec;
use manifoldd::vt_grid::{GridCore, DEFAULT_SCROLLBACK};
use protocol::daemon_msg::TermSize;
use serde::{Deserialize, Serialize};

/// How long the event loop blocks in one `recv_timeout` before re-checking the clock. Well under
/// the sample interval, so a sample is never late by more than this.
const RECV_POLL: Duration = Duration::from_millis(5);

/// Grace handed to the registry's bounded teardown, matching task 2.6's capture driver.
const TEARDOWN_GRACE: Duration = Duration::from_millis(500);

#[derive(Deserialize)]
struct Spec {
    /// Fixture name, echoed into the trajectory so a stray file cannot be mistaken for another arm.
    name: String,
    /// What this arm's GROUND TRUTH is at the observation point, declared before the run:
    /// `awaiting-input`, `running`, or `exited`. The analyzer scores against this, so an arm
    /// cannot be re-labelled after its trace is seen.
    truth: String,
    rows: u16,
    cols: u16,
    program: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    observe_ms: u64,
    sample_ms: u64,
    /// Bytes written to the child at `observe_ms`. `null` means write nothing — used by the
    /// control arms, where there is no wedge to break.
    #[serde(default)]
    input: Option<String>,
    post_input_ms: u64,
}

#[derive(Serialize)]
struct Sample {
    t_ms: u64,
    phase: &'static str,
    /// Cumulative output bytes delivered through the SUBSCRIBER (the grid's own view).
    ev_bytes: u64,
    ev_count: u64,
    /// Milliseconds since the last non-empty `PtyEvent::Output`. The quiescence signal.
    quiet_ms: u64,
    cursor_row: u16,
    cursor_col: u16,
    /// The text of the row the cursor is on, trailing spaces trimmed by the grid.
    cursor_row_text: String,
    /// Character length of the cursor's row AFTER the grid's trailing-space trim.
    row_trimmed_len: u16,
    /// `cursor_col - row_trimmed_len`. Zero means the cursor sits exactly on the first unwritten
    /// cell; **one means the row's last written cell was a space** — which is the shape almost
    /// every prompt leaves (`"Password: "`, `"Proceed? [y/N] "`).
    ///
    /// This distinction is a finding in its own right, and it is why this is a signed gap rather
    /// than the boolean the first version of this driver recorded. `GridCore::screen()` trims
    /// trailing spaces (documented there as a deliberate decision), so a detector that asks "is
    /// the cursor at the end of the text?" gets `false` for a prompt ending in a space — the most
    /// common prompt shape there is. Recorded here rather than reconstructed later because it has
    /// to be read off the same `Snapshot` as the cursor.
    cursor_gap: i32,
    /// Nothing is printed to the right of the cursor on its own row. True for both gaps above.
    cursor_at_or_past_row_end: bool,
    /// Last three non-blank viewport rows, oldest first.
    screen_tail: Vec<String>,
    /// Viewport rows damaged since the previous sample. Reads WIDE — `GridCore::take_damage`
    /// documents that an idle read still reports the cursor row, so 1 is the floor, not 0.
    damage_rows: usize,
    health_missed: u64,
    child_running: bool,
}

#[derive(Serialize)]
struct Trajectory {
    name: String,
    truth: String,
    host_kind: String,
    host_path: String,
    host_is_os: bool,
    flag_inherit_cursor: bool,
    flag_answer_dsr: bool,
    rows: u16,
    cols: u16,
    program: String,
    args: Vec<String>,
    observe_ms: u64,
    sample_ms: u64,
    post_input_ms: u64,
    input: Option<String>,
    input_written: bool,
    input_write_error: Option<String>,
    input_at_ms: u64,
    /// Output bytes that arrived AFTER the input write. The unwedge proof.
    post_bytes: u64,
    /// Output bytes at the moment of the input write.
    pre_bytes: u64,
    samples: Vec<Sample>,
    /// Full raw byte count off the 2.4 output tap — everything the pseudoconsole emitted.
    tap_bytes: u64,
    /// Bytes the tap saw that the subscriber did not, i.e. published before `subscribe()`
    /// returned. Reported rather than assumed to be zero; see the note at the subscribe site.
    subscriber_missed_prefix: i64,
    dropped_bytes: u64,
    dsr_answered: u64,
    dsr_dropped: u64,
    resizes_seen: u64,
    grid_health_missed: u64,
    child_still_running: bool,
    teardown_outcome: String,
    release_timed_out: bool,
    final_screen: Vec<String>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        eprintln!("usage: pty29-capture <spec.json> <raw-out.bin> <trajectory-out.json>");
        std::process::exit(2);
    }
    let spec_path = PathBuf::from(&args[1]);
    let raw_out = PathBuf::from(&args[2]);
    let traj_out = PathBuf::from(&args[3]);

    let spec: Spec = serde_json::from_slice(&std::fs::read(&spec_path).expect("reading the spec"))
        .expect("parsing the spec");

    // The pin, per spawner, reported before anything is spawned under it. A fixture that does not
    // name its host is measuring the developer's PATH (spike 2.2 §2).
    let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning the OS ConPTY host");
    println!("host_kind={}", pinned.kind);
    println!("host_path={}", pinned.path.display());
    println!("host_is_os={}", pinned.is_os());
    println!("flag_inherit_cursor=false");
    println!("flag_answer_dsr=true");
    println!("fixture={}", spec.name);
    println!("truth={}", spec.truth);
    println!("rows={}", spec.rows);
    println!("cols={}", spec.cols);

    let size = TermSize::new(spec.rows, spec.cols);
    let sspec = SpawnSpec {
        program: spec.program.clone(),
        args: spec.args.clone(),
        cwd: spec.cwd.clone().map(PathBuf::from),
        size,
    };

    let registry = Registry::new();
    let info = registry.create(&spawner, &sspec).expect("spawning the PTY session");
    let session: Arc<Session> = registry.get(info.id).expect("the session");
    println!("child_pid={}", info.pid);

    let terminal = session.terminal().expect("a PTY session has a terminal").clone();
    println!("terminal_size={}", terminal.info().size);
    println!(
        "console_host_pid={}",
        terminal
            .info()
            .console_host_pid
            .map(|p| p.to_string())
            .unwrap_or_else(|| "none".into())
    );

    // Subscribe as early as possible. Anything the bridge published between `create` returning and
    // this call went to no subscriber and is not in the grid's view — that is a real (small)
    // window and it is REPORTED as `subscriber_missed_prefix` rather than assumed away. What it
    // can contain is bounded: it is the session prologue task 2.6 §3 measured
    // (`ESC[?9001h ESC[?1004h ESC[?25l ESC[2J ESC[m ESC[H`), whose entire effect is to clear a
    // screen this grid was already constructed empty. A non-trivial value here means the fixture
    // wrote before the subscription and the trajectory's early rows are not to be trusted.
    let stream = terminal.subscribe();
    let mut grid = GridCore::new(size, DEFAULT_SCROLLBACK);

    let t0 = Instant::now();
    let mut last_output = t0;
    let mut ev_bytes: u64 = 0;
    let mut ev_count: u64 = 0;
    let mut samples: Vec<Sample> = Vec::new();

    let observe = Duration::from_millis(spec.observe_ms);
    let total = Duration::from_millis(spec.observe_ms + spec.post_input_ms);
    let sample_every = Duration::from_millis(spec.sample_ms);
    let mut next_sample = sample_every;

    let mut input_written = false;
    let mut input_write_error: Option<String> = None;
    let mut input_at_ms: u64 = 0;
    let mut pre_bytes: u64 = 0;

    loop {
        let now = t0.elapsed();
        if now >= total {
            break;
        }

        // The scripted input, at the scripted instant. Written through
        // `Session::write_input`, which checks liveness first — a write into a dead session
        // returns Ok(()) at the ConPTY layer (spike 2.2 §7 G4), and a capture that recorded a
        // successful write into a corpse would report `unwedged=false` as a property of the
        // fixture rather than of the timing.
        if !input_written && now >= observe {
            input_at_ms = now.as_millis() as u64;
            pre_bytes = ev_bytes;
            match spec.input.as_deref() {
                Some(text) => match session.write_input(text.as_bytes()) {
                    Ok(()) => input_written = true,
                    Err(e) => {
                        input_write_error = Some(e.to_string());
                        input_written = false;
                    }
                },
                None => {
                    // No input scripted. Recorded as "not written" with no error, which the
                    // analyzer distinguishes from a failed write.
                    input_written = false;
                }
            }
        }

        match stream.recv_timeout(RECV_POLL) {
            Ok(event) => {
                if let PtyEvent::Output(bytes) = &event {
                    if !bytes.is_empty() {
                        last_output = Instant::now();
                        ev_bytes += bytes.len() as u64;
                        ev_count += 1;
                    }
                }
                grid.apply(&event);
                grid.note_lagged(stream.lagged());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                grid.note_lagged(stream.lagged());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                // The session is gone. Keep sampling to the scheduled end so every arm has the
                // same number of rows and an early exit is visible as `child_running=false`
                // rather than as a short file.
                grid.note_lagged(stream.lagged());
                std::thread::sleep(RECV_POLL);
            }
        }

        let now = t0.elapsed();
        while now >= next_sample && next_sample <= total {
            let t_ms = next_sample.as_millis() as u64;
            let snap = grid.snapshot();
            let damage = grid.take_damage().len();
            let row = snap.rows.get(snap.cursor.0 as usize).cloned().unwrap_or_default();
            let trimmed_len = row.chars().count();
            let mut tail: Vec<String> = snap
                .rows
                .iter()
                .filter(|r| !r.trim().is_empty())
                .rev()
                .take(3)
                .cloned()
                .collect();
            tail.reverse();
            samples.push(Sample {
                t_ms,
                phase: if input_at_ms == 0 || t_ms < input_at_ms { "pre" } else { "post" },
                ev_bytes,
                ev_count,
                quiet_ms: last_output.elapsed().as_millis() as u64,
                cursor_row: snap.cursor.0,
                cursor_col: snap.cursor.1,
                cursor_row_text: row,
                row_trimmed_len: trimmed_len as u16,
                cursor_gap: snap.cursor.1 as i32 - trimmed_len as i32,
                cursor_at_or_past_row_end: snap.cursor.1 as usize >= trimmed_len,
                screen_tail: tail,
                damage_rows: damage,
                health_missed: snap.health.missed(),
                child_running: session.is_running(),
            });
            next_sample += sample_every;
        }
    }

    let post_bytes = ev_bytes.saturating_sub(pre_bytes);

    let tap = terminal.output();
    let raw = tap.snapshot();
    let mut f = std::fs::File::create(&raw_out).expect("creating the raw capture");
    f.write_all(&raw).expect("writing the raw capture");
    f.sync_all().expect("flushing the raw capture");
    drop(f);

    let final_screen = grid.snapshot().rows;
    let traj = Trajectory {
        name: spec.name.clone(),
        truth: spec.truth.clone(),
        host_kind: pinned.kind.to_string(),
        host_path: pinned.path.display().to_string(),
        host_is_os: pinned.is_os(),
        flag_inherit_cursor: false,
        flag_answer_dsr: true,
        rows: spec.rows,
        cols: spec.cols,
        program: spec.program.clone(),
        args: spec.args.clone(),
        observe_ms: spec.observe_ms,
        sample_ms: spec.sample_ms,
        post_input_ms: spec.post_input_ms,
        input: spec.input.clone(),
        input_written,
        input_write_error,
        input_at_ms,
        post_bytes,
        pre_bytes,
        samples,
        tap_bytes: raw.len() as u64,
        subscriber_missed_prefix: raw.len() as i64 - ev_bytes as i64,
        dropped_bytes: tap.dropped_bytes(),
        dsr_answered: tap.dsr_answered(),
        dsr_dropped: tap.dsr_dropped(),
        resizes_seen: tap.resizes_seen(),
        grid_health_missed: grid.health().missed(),
        child_still_running: session.is_running(),
        teardown_outcome: String::new(),
        release_timed_out: false,
    final_screen,
    };

    println!("tap_bytes={}", traj.tap_bytes);
    println!("ev_bytes={ev_bytes}");
    println!("subscriber_missed_prefix={}", traj.subscriber_missed_prefix);
    println!("dropped_bytes={}", traj.dropped_bytes);
    println!("dsr_answered={}", traj.dsr_answered);
    println!("resizes_seen={}", traj.resizes_seen);
    println!("grid_health_missed={}", traj.grid_health_missed);
    println!("input_written={input_written}");
    println!("post_bytes={post_bytes}");
    println!("child_still_running={}", traj.child_still_running);

    // Teardown through the registry's own bounded path, so the console host goes with it.
    let t = teardown(&session, Some(TEARDOWN_GRACE));
    let mut traj = traj;
    traj.teardown_outcome = format!("{:?}", t.outcome);
    traj.release_timed_out = t.release_timed_out;
    println!("teardown_outcome={}", traj.teardown_outcome);
    println!("release_timed_out={}", traj.release_timed_out);

    std::fs::write(&traj_out, serde_json::to_vec_pretty(&traj).expect("serialising"))
        .expect("writing the trajectory");
    println!("report_complete=1");
}
