//! Capture the spike-2.2 §5 reflow stream **through the frozen 2.4 interface** and write it out
//! as a fixture.
//!
//! Spike 2.2 captured a flat byte log and split it at a byte offset it computed itself. That is
//! precisely the thing 2.5 must not have to do: the split point is now an event in the stream
//! (`PtyEvent::Resized`), published under the lock that also orders output, so the grid resizes
//! exactly where the PTY did. This binary records what a subscriber sees, verbatim and in order,
//! and that recording is the fixture.
//!
//! Windows-only, and it spawns a real PTY with a real console host. Every process it starts is
//! torn down through `registry::teardown` before it exits, including on the assertion paths.
//!
//! Run: cargo run --bin capture-reflow

#[cfg(not(windows))]
fn main() {
    eprintln!("capture-reflow is Windows-only: it drives ConPTY through manifoldd's PtySpawner");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    windows_capture::run();
}

#[cfg(windows)]
mod windows_capture {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use manifoldd::registry::{teardown, Registry};
    use manifoldd::spawn::pty::{ConPtyHost, PtyEvent, PtySpawner};
    use manifoldd::spawn::SpawnSpec;
    use protocol::daemon_msg::TermSize;

    use vt_grid_bakeoff::{Ev, Expected, Fixture, MarkerExpectation, Provenance, Size};

    const N_LINES: usize = 30;
    const START: (u16, u16) = (24, 80);
    const END: (u16, u16) = (24, 40);

    /// `M01====...====M01`, 60 characters, so every payload line fits one row at 80 columns and
    /// must occupy two at 40. Identical to spike 2.2 §5's fixture, deliberately.
    fn payload_line(i: usize) -> String {
        let m = format!("M{i:02}");
        format!("{m}{}{m}", "=".repeat(60 - m.len() * 2))
    }

    pub fn run() {
        let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning the OS ConPTY");
        println!("pinned host: {pinned}");
        assert!(
            pinned.is_os(),
            "refusing to capture a fixture under a host that is not the OS implementation: {}",
            pinned.kind
        );

        let registry = Registry::new();
        let spec = SpawnSpec {
            program: "cmd.exe".into(),
            args: vec![],
            // `C:\` and not the repo, deliberately. `cmd`'s prompt is its cwd, the prompt is on
            // the final screen, and a fixture whose expected screen contains this machine's
            // checkout path is a fixture nobody else can hand-check. At `C:\` the prompt is
            // `C:\>` and the whole expected screen is derivable from the payload alone.
            cwd: Some(std::path::PathBuf::from("C:\\")),
            size: TermSize::new(START.0, START.1),
        };
        let info = registry.create(&spawner, &spec).expect("spawning the session");
        let session = registry.get(info.id).expect("the session");

        // Everything below runs inside a closure whose result is reported *after* teardown, so a
        // panic in the capture cannot leave a console host behind. Spike 2.2 §1's orphan is why.
        let captured = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let terminal = session.terminal().expect("a PTY session").clone();

            // Subscribe BEFORE anything is typed: a fixture that starts mid-stream starts from a
            // screen state nothing in the fixture explains.
            let stream = terminal.subscribe();
            let events: Arc<Mutex<Vec<Ev>>> = Arc::new(Mutex::new(Vec::new()));
            let last_activity = Arc::new(Mutex::new(Instant::now()));
            let stop = Arc::new(AtomicBool::new(false));

            let collector = {
                let events = Arc::clone(&events);
                let last_activity = Arc::clone(&last_activity);
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        match stream.recv_timeout(Duration::from_millis(50)) {
                            Ok(PtyEvent::Output(bytes)) => {
                                events.lock().unwrap().push(Ev::output(&bytes));
                                *last_activity.lock().unwrap() = Instant::now();
                            }
                            Ok(PtyEvent::Resized { epoch, size }) => {
                                events.lock().unwrap().push(Ev::Resized {
                                    epoch,
                                    size: Size {
                                        rows: size.rows,
                                        cols: size.cols,
                                    },
                                });
                                *last_activity.lock().unwrap() = Instant::now();
                            }
                            Err(_) => {}
                        }
                    }
                    // The subscriber's own lag counter, read at the end. A non-zero value would
                    // mean this recording has a hole in it and is not a fixture at all.
                    stream.lagged()
                })
            };

            let settle = |quiet: Duration, cap: Duration| {
                let deadline = Instant::now() + cap;
                loop {
                    let idle = last_activity.lock().unwrap().elapsed();
                    if idle >= quiet || Instant::now() >= deadline {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            };

            settle(Duration::from_millis(600), Duration::from_secs(15));

            // One command line, so the shell's echo of the input does not dominate the stream.
            let body: Vec<String> = (1..=N_LINES).map(payload_line).collect();
            let cmdline = format!(
                "{}\r\n",
                body.iter()
                    .map(|l| format!("echo {l}"))
                    .collect::<Vec<_>>()
                    .join(" & ")
            );
            session
                .write_input(cmdline.as_bytes())
                .expect("writing the payload");
            settle(Duration::from_millis(800), Duration::from_secs(25));
            let before = events.lock().unwrap().len();

            // THE RESIZE. Every payload line is now wider than the terminal.
            session
                .resize(TermSize::new(END.0, END.1))
                .expect("resizing");
            settle(Duration::from_millis(1200), Duration::from_secs(20));

            stop.store(true, Ordering::Relaxed);
            let lagged = collector.join().expect("collector thread");
            assert_eq!(
                lagged, 0,
                "the capture subscriber lagged {lagged} event(s) — this recording has a hole in it"
            );

            let events = events.lock().unwrap().clone();
            (events, before, terminal.info())
        }));

        // Process accounting, with the positive control taken FIRST. An "it is gone" reading is
        // worthless unless the same instrument was shown to see the process while it was there —
        // spike 2.2 §1 orphaned a console host that every naive check reported absent.
        let child_pid = info.pid;
        let host_pid = session.terminal().and_then(|t| t.info().console_host_pid);
        let child_before = process_identity(child_pid);
        let host_before = host_pid.map(process_identity);
        println!("BEFORE teardown: child {child_pid} -> {child_before:?}, console host {host_pid:?} -> {host_before:?}");
        assert!(
            !child_before.is_empty(),
            "the process instrument cannot see a child that is definitely running — a later \
             'nothing survived' reading from it would mean nothing"
        );

        let t = teardown(&session, None);
        println!("teardown: {t:?}");

        let child_after = await_identity_gone(child_pid, &child_before, Duration::from_secs(10));
        assert!(
            child_after.is_empty(),
            "the session child survived teardown: {child_after}"
        );
        if let (Some(pid), Some(was)) = (host_pid, host_before) {
            assert!(
                !was.is_empty(),
                "the console host was already unidentifiable before teardown"
            );
            let after = await_identity_gone(pid, &was, Duration::from_secs(10));
            assert!(
                after.is_empty(),
                "the console host survived teardown — spike 2.2 §1's reparented orphan: {after}"
            );
            println!("console host {pid} gone (was {was})");
        } else {
            panic!("no console host pid recorded; the capture cannot prove it killed one");
        }

        let (events, before, term_info) = match captured {
            Ok(v) => v,
            Err(e) => std::panic::resume_unwind(e),
        };

        let resize_at = events
            .iter()
            .position(|e| matches!(e, Ev::Resized { .. }))
            .expect("no Resized marker in the captured stream");
        let post_bytes: usize = events[resize_at + 1..]
            .iter()
            .filter_map(|e| e.bytes())
            .map(|b| b.len())
            .sum();
        println!("events captured           : {}", events.len());
        println!("events before the resize  : {before}");
        println!("Resized marker at index   : {resize_at}");
        println!("bytes AFTER the marker    : {post_bytes}  (spike 2.2 §5 measured 749 as one blob)");

        // The bytes that arrived after the marker are the conhost repaint plus whatever the pipe
        // still held. Print them so the fixture's contents are reviewable without a JSON reader.
        let after: Vec<u8> = events[resize_at + 1..]
            .iter()
            .filter_map(|e| e.bytes())
            .flatten()
            .collect();
        println!("---- first 700 bytes after the marker, escaped ----");
        println!("{}", vt_grid_bakeoff::vis(&after[..after.len().min(700)]));

        let fixture = Fixture {
            name: "reflow-conpty".into(),
            what_it_tests: "Spike 2.2 §5's acid test, re-captured on the frozen 2.4 event stream: \
                 conhost re-emits an UNWRAPPED repaint of the viewport on resize, and a consumer \
                 that appends it (or that resizes out of step with the PTY) double-counts every \
                 re-sent line. The grid must land 11 payload markers, each exactly once."
                .into(),
            provenance: Provenance {
                kind: "captured".into(),
                host: term_info.host.clone(),
                host_path: term_info.host_path.clone(),
                // The daemon's regime, and the reason this differs from spike 2.2's capture.
                inherit_cursor: false,
                answer_dsr: true,
                program: "cmd.exe".into(),
                os_build: os_build(),
                note: format!(
                    "Captured by daemon/spikes/vt-grid-bakeoff/src/bin/capture-reflow.rs through \
                     Terminal::subscribe(). {} payload lines of 60 chars printed into {}x{}, then \
                     Terminal::resize to {}x{}. The subscriber's lagged() was 0, so the recording \
                     has no hole. Console host pid at capture: {:?}.",
                    N_LINES, START.0, START.1, END.0, END.1, term_info.console_host_pid
                ),
            },
            initial_size: Size {
                rows: START.0,
                cols: START.1,
            },
            scrollback: 200,
            events,
            expected: Expected {
                derivation: "hand".into(),
                derivation_notes: hand_derivation_notes(),
                screen: Some(hand_derived_screen()),
                // `ESC[K` leaves the cursor where it is: after `C:\>` at column 4 of the last row.
                cursor: Some([END.0 - 1, 4]),
                markers: Some(MarkerExpectation {
                    visible_in_order: (20..=30).map(|i| format!("M{i:02}")).collect(),
                    head_suffix: "==".into(),
                    max_occurrences: 1,
                }),
                final_size: Size {
                    rows: END.0,
                    cols: END.1,
                },
            },
        };

        let path = vt_grid_bakeoff::fixture_dir().join("reflow-conpty.json");
        fixture.save(&path);
        println!("wrote {}", path.display());
    }

    // ---------------------------------------------------------------------------------------
    // The hand derivation
    //
    // Everything below is derived by READING the repaint bytes, not by running a grid. It is
    // written as code only so that re-running the capture regenerates a byte-identical fixture;
    // no terminal emulator is consulted, and the two crates in the bake-off are judged against
    // it. If either of them disagrees, the derivation is what is right until someone shows
    // otherwise.
    // ---------------------------------------------------------------------------------------

    fn hand_derivation_notes() -> Vec<String> {
        vec![
            "The whole 24x40 viewport is derivable from the repaint ALONE, because the repaint \
             overwrites every row of it. That is the property spike 2.2 §5 named: conhost homes \
             the cursor (ESC[H) and rewrites the visible rows in place with ESC[K. Nothing from \
             before the resize survives on screen, so the expected screen does not depend on the \
             Windows version banner, the scroll position, or anything else this machine happened \
             to have."
                .into(),
            "The bytes after the Resized marker, in order: ESC[?25l (hide cursor, no cell \
             effect); ESC[8;24;40t (XTWINOPS; the grid is ALREADY 24x40 because it resized at the \
             marker, so this is a no-op whether an emulator acts on it or ignores it); ESC[H \
             (home, row 0 col 0); then eleven payload lines each followed by ESC[K CR LF; then \
             ESC[K CR LF; then `C:\\>` ESC[K; then ESC[?25h."
                .into(),
            "Each payload line is `Mnn` + 54 '=' + `Mnn` = 60 characters. At 40 columns it \
             autowraps into exactly two rows: the first 40 characters (`Mnn` + 37 '=') and the \
             remaining 20 (17 '=' + `Mnn`). Eleven lines therefore occupy rows 0..21."
                .into(),
            "Row 22: the cursor is at row 22 column 0 after M30's CR LF; ESC[K erases the row and \
             CR LF moves to row 23. Row 23: `C:\\>` at columns 0..3, ESC[K erases columns 4..39, \
             cursor stays at column 4. Hence cursor (23, 4) — and note ConPTY agrees, because in \
             the FIRST capture of this fixture (taken with a long cwd) conhost followed the \
             prompt with an explicit ESC[24;37H that landed on exactly the column this same \
             derivation predicts."
                .into(),
            "The failure this fixture exists to catch: if the grid is not resized at the marker, \
             the same 60-character lines fit on ONE row of an 80-column grid, the repaint lands \
             on top of content that is still there, and markers appear twice. Spike 2.2 measured \
             9 of 11 duplicated that way (arm B) and 11 of 11 for a raw byte log (arm C)."
                .into(),
        ]
    }

    fn hand_derived_screen() -> Vec<String> {
        let cols = END.1 as usize;
        let mut rows = Vec::new();
        for i in 20..=30 {
            let line = payload_line(i);
            rows.push(line[..cols].to_string());
            rows.push(line[cols..].to_string());
        }
        rows.push(String::new());
        rows.push("C:\\>".into());
        assert_eq!(
            rows.len(),
            END.0 as usize,
            "the derivation does not fill the viewport"
        );
        rows
    }

    /// `Name|CreationTicks` for a pid, or empty. The creation time is what makes this an identity
    /// rather than a pid: Windows reuses pids, so "pid N is gone" is uncheckable on its own.
    fn process_identity(pid: u32) -> String {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}' -ErrorAction \
                     SilentlyContinue; if ($p) {{ \"$($p.Name)|$($p.CreationDate.Ticks)\" }} else {{ '' }}"
                ),
            ])
            .output()
            .expect("running the process query");
        assert!(
            out.status.success(),
            "the query itself failed, so its answer means nothing: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn await_identity_gone(pid: u32, was: &str, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let now = process_identity(pid);
            if now != was || Instant::now() >= deadline {
                return now;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn os_build() -> String {
        std::process::Command::new("cmd.exe")
            .args(["/c", "ver"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_else(|| "unknown".into())
    }
}
