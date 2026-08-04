//! Task 2.5 acceptances for the headless VT grid.
//!
//! Two halves, deliberately separated:
//!
//! - **Fixture tests** are platform-neutral. They replay committed `PtyEvent` streams through
//!   [`GridCore`] and compare against expected screens that were derived by hand from the escape
//!   sequences, with the derivation committed alongside as data. No PTY is spawned, nothing is
//!   captured at test time, and they run identically on Linux.
//! - **Stream tests** drive a real [`Bridge`] to prove the things a fixture cannot: that a hole in
//!   a subscriber's queue reaches the grid as a readable state, and that the healthy path reports
//!   a read zero rather than an absence of complaint.
//!
//! The fixtures themselves live in `tests/fixtures/vt/`. `daemon/spikes/vt-grid-bakeoff/` is the
//! standalone crate that authored three of them, captured the fourth off a live PTY, and streamed
//! all four through both candidate crates; `daemon/spikes/vt-grid-bakeoff.md` is the decision.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use manifoldd::spawn::pty::bridge::{Bridge, RawReader, RawWriter};
use manifoldd::spawn::pty::PtyEvent;
use manifoldd::vt_grid::{GridCore, GridHealth, VtGrid};
use protocol::daemon_msg::TermSize;

// -------------------------------------------------------------------------------------------
// Fixture format — the reading half of `daemon/spikes/vt-grid-bakeoff/src/lib.rs`
// -------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Fixture {
    name: String,
    what_it_tests: String,
    provenance: Provenance,
    initial_size: Size,
    scrollback: usize,
    events: Vec<Ev>,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
struct Provenance {
    kind: String,
    host: String,
    inherit_cursor: bool,
    answer_dsr: bool,
    program: String,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct Size {
    rows: u16,
    cols: u16,
}

impl From<Size> for TermSize {
    fn from(s: Size) -> Self {
        TermSize::new(s.rows, s.cols)
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Ev {
    Output {
        #[serde(default)]
        utf8: Option<String>,
        #[serde(default)]
        hex: Option<String>,
    },
    Resized {
        epoch: u64,
        size: Size,
    },
}

#[derive(Debug, Deserialize)]
struct Expected {
    derivation: String,
    derivation_notes: Vec<String>,
    #[serde(default)]
    screen: Option<Vec<String>>,
    #[serde(default)]
    cursor: Option<[u16; 2]>,
    #[serde(default)]
    markers: Option<MarkerExpectation>,
    final_size: Size,
}

#[derive(Debug, Deserialize)]
struct MarkerExpectation {
    visible_in_order: Vec<String>,
    head_suffix: String,
    max_occurrences: usize,
}

impl Ev {
    fn as_pty_event(&self) -> PtyEvent {
        match self {
            Ev::Output { utf8: Some(s), .. } => PtyEvent::Output(s.as_bytes().into()),
            Ev::Output {
                hex: Some(h),
                utf8: None,
            } => {
                let bytes: Vec<u8> = (0..h.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&h[i..i + 2], 16).expect("fixture hex"))
                    .collect();
                PtyEvent::Output(bytes.into())
            }
            Ev::Output { .. } => panic!("an output event carries neither utf8 nor hex"),
            Ev::Resized { epoch, size } => PtyEvent::Resized {
                epoch: *epoch,
                size: (*size).into(),
            },
        }
    }
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("vt")
}

fn load(name: &str) -> Fixture {
    let path = fixture_dir().join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("reading fixture {}: {e}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("parsing fixture {}: {e}", path.display()))
}

fn count_occurrences(haystack: &str, needle: &str) -> usize {
    let mut n = 0;
    let mut at = 0;
    while let Some(i) = haystack[at..].find(needle) {
        n += 1;
        at += i + 1;
    }
    n
}

/// Replay a fixture and check every expectation it carries.
fn replay(name: &str) {
    let f = load(name);
    assert_eq!(f.name, name, "fixture file name and contents disagree");

    // A fixture that does not name its host and its flags is measuring the developer's PATH and
    // the developer's PSEUDOCONSOLE_INHERIT_CURSOR — spike 2.2 §2 and 2.4's amendment. Asserted
    // rather than documented, so a future fixture cannot arrive without them.
    assert!(
        !f.provenance.host.is_empty() && !f.provenance.program.is_empty(),
        "fixture {name} does not name its host and program"
    );
    if f.provenance.kind == "captured" {
        assert_eq!(
            f.provenance.host, "os-kernel32",
            "a captured fixture taken under a non-OS ConPTY host measures the wrong thing"
        );
        assert!(
            !f.provenance.inherit_cursor,
            "captured under PSEUDOCONSOLE_INHERIT_CURSOR, which is not the daemon's regime"
        );
        assert!(f.provenance.answer_dsr);
    }

    // The derivation is the whole value of the expectation. A fixture whose expected screen was
    // read off an implementation proves determinism and nothing else, so the label is checked.
    assert_eq!(
        f.expected.derivation, "hand",
        "fixture {name} carries an expectation that was not derived by hand"
    );
    assert!(
        f.expected.derivation_notes.len() >= 3,
        "fixture {name} claims a hand derivation but does not show the working"
    );

    println!("fixture {name} ({}) — {}", f.provenance.kind, f.what_it_tests);

    let mut grid = GridCore::new(f.initial_size.into(), f.scrollback);
    for ev in &f.events {
        grid.apply(&ev.as_pty_event());
    }
    let snap = grid.snapshot();

    assert_eq!(
        snap.size,
        TermSize::from(f.expected.final_size),
        "final size"
    );
    assert_eq!(
        snap.rows.len(),
        f.expected.final_size.rows as usize,
        "viewport row count"
    );
    // The wezterm failure the bake-off found was exactly this: a row one cell wider than the
    // terminal. It costs nothing to hold every crate to it.
    for (i, row) in snap.rows.iter().enumerate() {
        assert!(
            row.chars().count() <= f.expected.final_size.cols as usize,
            "row {i} is {} cells wide in a {}-column grid: {row:?}",
            row.chars().count(),
            f.expected.final_size.cols
        );
    }

    if let Some(want) = &f.expected.screen {
        assert_eq!(want.len(), snap.rows.len(), "expected screen is the wrong height");
        for (i, w) in want.iter().enumerate() {
            assert_eq!(
                &snap.rows[i], w,
                "row {i}\n  want |{w}|\n  got  |{}|\n  derivation: {:#?}",
                snap.rows[i], f.expected.derivation_notes
            );
        }
    }

    if let Some([r, c]) = f.expected.cursor {
        assert_eq!(snap.cursor, (r, c), "cursor");
    }

    if let Some(m) = &f.expected.markers {
        let mut order = Vec::new();
        for row in &snap.rows {
            for marker in &m.visible_in_order {
                let head = format!("{marker}{}", m.head_suffix);
                if row.contains(&head) && !order.contains(marker) {
                    order.push(marker.clone());
                }
            }
        }
        assert_eq!(
            order, m.visible_in_order,
            "markers visible, in order of first appearance"
        );
        for marker in &m.visible_in_order {
            let head = format!("{marker}{}", m.head_suffix);
            let n: usize = snap.rows.iter().map(|r| count_occurrences(r, &head)).sum();
            assert!(
                n >= 1 && n <= m.max_occurrences,
                "marker {marker} appears {n} time(s) on the final screen, allowed 1..={}. \
                 More than once is spike 2.2 §5's double-count.",
                m.max_occurrences
            );
        }
    }

    // A replayed fixture must never look like a lagged stream. This is the acceptance-parity
    // read: a zero that was read, not a complaint that was absent.
    assert_eq!(snap.health, GridHealth::Intact);
    assert_eq!(snap.health.missed(), 0);
}

#[test]
fn fixture_plain_output() {
    replay("plain-output");
}

#[test]
fn fixture_reflow_conpty() {
    // THE acid test. Spike 2.2 §5: the OS console host re-emits the whole viewport unwrapped on
    // resize, a byte log double-counts 11 of 11 payload markers and a VT parser that is not
    // resized in step double-counts 9. This fixture is that stream, re-captured through the
    // frozen 2.4 event interface so the resize position is a marker rather than a byte offset
    // somebody computed.
    replay("reflow-conpty");
}

#[test]
fn fixture_resize_epoch() {
    replay("resize-epoch");
}

#[test]
fn fixture_sgr_cursor_soup() {
    replay("sgr-cursor-soup");
}

#[test]
fn every_committed_fixture_is_covered_by_a_test() {
    // Otherwise a fixture can be added, never replayed, and read as coverage by anyone who counts
    // files in the directory.
    let mut found: Vec<String> = std::fs::read_dir(fixture_dir())
        .expect("fixture directory")
        .map(|e| e.expect("dir entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".json"))
        .collect();
    found.sort();
    assert_eq!(
        found,
        vec![
            "plain-output.json",
            "reflow-conpty.json",
            "resize-epoch.json",
            "sgr-cursor-soup.json",
        ],
        "the fixture directory does not match the fixtures this file replays"
    );
}

// -------------------------------------------------------------------------------------------
// Stream tests — a real Bridge, because a hole is a property of the fan-out, not of the grid
// -------------------------------------------------------------------------------------------

/// Emits scripted chunks, then parks until told to stop. The §7 G1 shape: a read does not end
/// just because there is nothing more to say.
struct ScriptedReader {
    chunks: Vec<Vec<u8>>,
    at: usize,
    stop: Arc<AtomicBool>,
}

impl RawReader for ScriptedReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at < self.chunks.len() {
            let chunk = &self.chunks[self.at];
            self.at += 1;
            buf[..chunk.len()].copy_from_slice(chunk);
            return Ok(chunk.len());
        }
        while !self.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(0)
    }
}

#[derive(Default)]
struct SinkWriter(Mutex<Vec<u8>>);

impl RawWriter for SinkWriter {
    fn write_all(&self, bytes: &[u8]) -> std::io::Result<()> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }
}

struct Harness {
    bridge: Bridge,
    stop: Arc<AtomicBool>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        // Unpark the reader thread and close the stream, so no test leaves threads behind.
        self.stop.store(true, Ordering::Relaxed);
        self.bridge.shutdown();
    }
}

fn harness(chunks: Vec<Vec<u8>>) -> Harness {
    let stop = Arc::new(AtomicBool::new(false));
    let bridge = Bridge::start(
        "vt-grid-2-5",
        Box::new(ScriptedReader {
            chunks,
            at: 0,
            stop: Arc::clone(&stop),
        }),
        Arc::new(SinkWriter::default()) as Arc<dyn RawWriter>,
        TermSize::new(24, 80),
        64 * 1024,
        false,
    )
    .expect("starting the bridge");
    Harness { bridge, stop }
}

fn await_snapshot<F>(grid: &VtGrid, timeout: Duration, done: F) -> manifoldd::vt_grid::Snapshot
where
    F: Fn(&manifoldd::vt_grid::Snapshot) -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        let snap = grid.snapshot();
        if done(&snap) || Instant::now() >= deadline {
            return snap;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Publish `n` resize markers into the stream. Resizes are used rather than output because
/// `Publisher::resize_under_lock` publishes synchronously from the calling thread, so the count
/// is exact and the test does not race the reader thread.
fn publish_resizes(h: &Harness, n: u64) {
    for i in 0..n {
        let rows = 2 + (i % 20) as u16;
        h.bridge
            .publisher
            .resize_under_lock(TermSize::new(rows, 40), |_| Ok(()))
            .expect("publishing a resize marker");
    }
}

#[test]
fn the_healthy_path_reports_a_read_zero_and_the_grid_really_did_receive_the_events() {
    // The positive control, and it is the more important half of the pair. "Nothing reported a
    // lag" is what a grid that receives nothing at all also reports, so this asserts BOTH that
    // the counter reads zero AND that the events arrived — the epoch and the size are the proof
    // that the pump is alive and applying.
    let h = harness(vec![]);
    let stream = h.bridge.subscribe();
    let grid = VtGrid::attach(stream, TermSize::new(24, 80), 200).expect("attaching the grid");

    publish_resizes(&h, 5);

    let snap = await_snapshot(&grid, Duration::from_secs(10), |s| s.epoch == 5);
    assert_eq!(snap.epoch, 5, "the grid did not apply all five markers: {snap:?}");
    assert_eq!(
        snap.size,
        TermSize::new(2 + 4, 40),
        "the grid did not follow the last marker's size"
    );
    assert_eq!(snap.health, GridHealth::Intact);
    assert_eq!(
        snap.health.missed(),
        0,
        "the lag counter is readable and must read zero here"
    );
}

#[test]
fn a_starved_subscriber_surfaces_a_counted_hole_instead_of_rendering_silently() {
    // The subscriber queue is bounded and a subscriber that falls behind loses events WITH A
    // COUNT. Nothing is drained here until well after the queue has overflowed, so the hole is
    // real rather than simulated.
    const PUBLISHED: u64 = 600;

    let h = harness(vec![]);
    let stream = h.bridge.subscribe();
    publish_resizes(&h, PUBLISHED);

    // Instrument check before the verdict: if nothing was actually dropped, this test proves
    // nothing about holes and must fail saying so rather than passing quietly.
    let deadline = Instant::now() + Duration::from_secs(20);
    while stream.lagged() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let dropped = stream.lagged();
    assert!(
        dropped > 0,
        "the subscriber queue never overflowed, so this test cannot demonstrate a surfaced hole"
    );

    let grid = VtGrid::attach(stream, TermSize::new(24, 80), 200).expect("attaching the grid");

    // Every published event either reached the grid or was counted as missing. `epoch` is the
    // last marker applied and markers are numbered from 1 in publication order, so the arrived
    // count IS the epoch — which makes this an exact conservation law rather than an inequality.
    let snap = await_snapshot(&grid, Duration::from_secs(20), |s| {
        s.epoch + s.health.missed() == PUBLISHED
    });

    assert!(
        !snap.health.is_intact(),
        "the grid lost events and still claims to be a faithful model: {snap:?}"
    );
    assert!(
        snap.health.missed() > 0,
        "health is not Intact but reports no missing events: {snap:?}"
    );
    assert!(
        snap.epoch < PUBLISHED,
        "the grid claims to have applied every marker while also reporting a hole: {snap:?}"
    );
    assert_eq!(
        snap.epoch + snap.health.missed(),
        PUBLISHED,
        "events neither arrived nor were counted: applied {}, missed {}, published {PUBLISHED}",
        snap.epoch,
        snap.health.missed()
    );
    println!(
        "applied {} of {PUBLISHED} markers, {} counted as missing",
        snap.epoch,
        snap.health.missed()
    );
}

#[test]
fn a_lagged_grid_stays_lagged_when_the_session_goes_quiet() {
    // The hole must be visible while nothing is happening, which is exactly when a client
    // attaches and looks. A pump that only refreshed the counter on the next arriving event would
    // pass every busy test and report Intact for a quiet, broken session.
    const PUBLISHED: u64 = 600;

    let h = harness(vec![]);
    let stream = h.bridge.subscribe();
    publish_resizes(&h, PUBLISHED);
    let deadline = Instant::now() + Duration::from_secs(20);
    while stream.lagged() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(stream.lagged() > 0, "the queue never overflowed");

    let grid = VtGrid::attach(stream, TermSize::new(24, 80), 200).expect("attaching the grid");
    let settled = await_snapshot(&grid, Duration::from_secs(20), |s| {
        s.epoch + s.health.missed() == PUBLISHED
    });
    assert!(!settled.health.is_intact());

    // Nothing more is published. Read again well after the pump has gone idle.
    std::thread::sleep(Duration::from_millis(400));
    let quiet = grid.snapshot();
    assert_eq!(
        quiet.health, settled.health,
        "the reported hole changed while the session was silent"
    );
    assert!(!quiet.health.is_intact());
}

#[test]
fn a_degenerate_size_is_clamped_on_the_real_attach_path_too() {
    // Review finding F3: the clamp was guarded only by a lib unit test, so pruning that one test
    // would silently unguard a panic that spike 2.2 §7 G5 measured as REACHABLE — ConPTY returns
    // Ok(()) for resize(0, 0), so a zero is a value the system really produces.
    //
    // Measured while writing this, and worth stating because it changes what the clamp is for:
    // a degenerate size cannot reach the grid as a MARKER. `Publisher::resize_under_lock` calls
    // `size.clamped()` before it publishes, so by the time a `PtyEvent::Resized` exists it is
    // already >= 1x1. That is asserted below rather than assumed. What is NOT clamped by anyone
    // else is the size a caller hands to `VtGrid::attach`, which is the live degenerate path and
    // the one this test exists for.
    let h = harness(vec![]);
    let stream = h.bridge.subscribe();

    // The live path: a caller attaches with a degenerate size. Nothing upstream has clamped it.
    let grid = VtGrid::attach(stream, TermSize { rows: 0, cols: 0 }, 200).expect("attaching");
    let snap = grid.snapshot();
    assert_eq!(
        snap.size,
        TermSize::new(1, 1),
        "a degenerate attach size was not clamped: {snap:?}"
    );
    assert_eq!(snap.rows.len(), 1, "{snap:?}");

    // And the composite is safe end to end: publish a degenerate resize and confirm the grid
    // still holds a legal size, whichever layer did the clamping.
    h.bridge
        .publisher
        .resize_under_lock(TermSize { rows: 0, cols: 0 }, |_| Ok(()))
        .expect("publishing a degenerate resize");
    let settled = await_snapshot(&grid, Duration::from_secs(10), |s| s.epoch == 1);
    assert_eq!(settled.epoch, 1, "the marker never arrived: {settled:?}");
    assert_eq!(
        settled.size,
        TermSize::new(1, 1),
        "a degenerate resize marker left the grid at an illegal size: {settled:?}"
    );
}

/// Review finding F1: the prohibition on `alacritty_terminal`'s own PTY module was enforced by
/// nothing. The manifest says it and the bake-off record says it, and prose is not a guard.
///
/// The hazard is concrete rather than theoretical: the crate compiles `pub mod tty`
/// unconditionally, with no feature to disable it, so a second complete PTY implementation —
/// `rustix-openpty`, `polling`, `piper`, `miow` — is already in the lockfile and already
/// linkable. Task 2.4 owns spawning, and it owns it through ~450 lines of audited Win32 with a
/// Job Object, a pinned ConPTY host and a bounded teardown. A second path would have none of
/// that and would look, at the call site, exactly as legitimate.
#[test]
fn nothing_in_the_daemon_uses_alacrittys_own_pty_module() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rust_sources(&src, &mut files);
    files.sort();

    // THE INSTRUMENT CHECK, TAKEN BEFORE THE VERDICT. A source-scan guard is the easiest kind of
    // test to write vacuously: it reports "no violations" identically when the tree is clean,
    // when the walk reads ZERO files, and when it is pointed at the wrong root. **A zero-file
    // scan is a broken instrument, not a clean result**, and so is a scan that found four files
    // in a fifteen-file crate. So this asserts a READ NUMBER rather than an absence — and
    // specifically that `vt_grid.rs` was reached, because it is the only file in the crate that
    // imports this dependency at all and therefore the only place a violation can hide behind a
    // plausible-looking import.
    assert!(
        !files.is_empty(),
        "the source walk read ZERO files under {} — that is a broken instrument reporting a \
         clean result, not a clean result",
        src.display()
    );
    assert!(
        files.len() >= 10,
        "the source walk found only {} files under {} — it is not scanning the crate",
        files.len(),
        src.display()
    );
    assert!(
        files.iter().any(|p| p.ends_with("vt_grid.rs")),
        "the source walk did not reach vt_grid.rs, the one file that does use this crate"
    );

    let mut offenders = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
        for (line, statement) in offending_statements(&text) {
            offenders.push(format!(
                "{}:{}: {}",
                path.file_name().unwrap().to_string_lossy(),
                line,
                statement
            ));
        }
    }

    assert!(
        offenders.is_empty(),
        "manifoldd must not use the VT crate's own PTY module — task 2.4 owns spawning, and \
         that path has the Job Object, the pinned ConPTY host and the bounded teardown that \
         this one does not. Offending statements:\n  {}",
        offenders.join("\n  ")
    );
    println!("scanned {} source files under src/", files.len());
}

/// Statements that reach `alacritty_terminal`'s PTY module, as `(line, text)`.
///
/// **Scans STATEMENTS, not lines, and that is the whole design.** A line-based scan catches
/// `use alacritty_terminal::{grid, tty};` but misses
///
/// ```ignore
/// use alacritty_terminal::{
///     grid,
///     tty,
/// };
/// ```
///
/// because no single line holds both names — and that is the shape `rustfmt` produces as soon as
/// the group grows. That hole was measured on the previous version of this guard with a planted,
/// compiling violation: single-line form caught, multi-line form missed. Splitting on `;` puts a
/// whole `use` declaration in one segment however it is wrapped.
///
/// Two other forms are handled deliberately:
/// - **The crate name itself ends in "tty"** (`alacri-tty`), so it is blanked out of a segment
///   before the module name is looked for. Without that every `use alacritty_terminal::...` is a
///   false positive and the guard becomes noise somebody deletes.
/// - **Aliasing the crate** (`use alacritty_terminal as at;` then `at::tty::…`) defeats every
///   name-based scan downstream, so the alias is itself refused. There is no legitimate reason to
///   rename this dependency.
///
/// Known limits, stated rather than papered over: a module aliased through a *re-export* chain in
/// another crate is not detectable this way, and neither are block comments or string literals —
/// but those two can only ever cause a FALSE POSITIVE, which is loud and immediately fixable,
/// never a false negative. This guards against an accident, not against someone determined to
/// route around it.
fn offending_statements(text: &str) -> Vec<(usize, String)> {
    // Split literals so this test cannot match itself if the scan is ever widened past `src/`.
    // `concat!` joins them at compile time, so what is compared is the real path.
    const CRATE: &str = concat!("alacritty", "_terminal");
    const MODULE: &str = concat!("t", "ty");

    // Blank line comments but KEEP their newlines, so reported line numbers still refer to the
    // real file. A mention in prose is not a use, and the module doc and the manifest both name
    // this module on purpose.
    let mut code = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("//") {
            code.push('\n');
        } else {
            code.push_str(line);
        }
    }

    let mut out = Vec::new();
    let mut start = 0usize;
    for (end, _) in code.match_indices(';') {
        let segment = &code[start..end];
        if segment.contains(CRATE) {
            let blanked = segment.replace(CRATE, "\u{1}");
            // `blanked`, not `segment`. The first version of this line normalised the ORIGINAL
            // text and then looked for the placeholder in it, so the alias arm could never fire
            // — a guard that existed and was dead. Bite row P5 is what found it; it was passing
            // for the same reason a masked guard passes.
            let aliased = normalize(&blanked).contains("use \u{1} as");
            if aliased || has_path_segment(&blanked, MODULE) {
                out.push((1 + code[..start].matches('\n').count(), normalize(segment)));
            }
        }
        start = end + 1;
    }
    out
}

/// Whether `needle` appears as a whole path segment rather than inside a longer identifier.
fn has_path_segment(haystack: &str, needle: &str) -> bool {
    let boundary = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    haystack.match_indices(needle).any(|(i, _)| {
        boundary(haystack[..i].chars().next_back())
            && boundary(haystack[i + needle.len()..].chars().next())
    })
}

/// Collapse whitespace so a wrapped statement reads as one line in a failure message.
fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_rust_sources(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()))
    {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_rust_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn a_grid_stops_its_pump_and_does_not_outlive_the_session() {
    let h = harness(vec![]);
    let stream = h.bridge.subscribe();
    let mut grid = VtGrid::attach(stream, TermSize::new(24, 80), 200).expect("attaching");
    publish_resizes(&h, 3);
    let _ = await_snapshot(&grid, Duration::from_secs(10), |s| s.epoch == 3);

    let started = Instant::now();
    grid.stop();
    grid.stop(); // idempotent
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "stopping the pump took {elapsed:?}; it is bounded by one PUMP_POLL by construction"
    );
    // The snapshot is still readable after the pump is gone — a stopped grid is a frozen model,
    // not a poisoned one.
    assert_eq!(grid.snapshot().epoch, 3);
}
