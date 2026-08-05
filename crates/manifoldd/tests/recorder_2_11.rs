//! Task 2.11 acceptance: the asciicast **v3** schema validator, and the committed sample cast.
//!
//! Spec: <https://docs.asciinema.org/manual/asciicast/v3/>, revision **2025-10-20** (re-read
//! 2026-08-05; the document still lists exactly the two revisions the recorder's module docs
//! cite). The validator below is written from that document and is the hard gate for the task.
//!
//! **Replay in the real player was performed, not skipped** — see
//! `tests/fixtures/casts/player-replay.md`. `asciinema-player` 3.17.0 has a genuine
//! `parseAsciicastV3`, needs no account, and accepted the committed sample: it rebuilt 80x24,
//! 13 events (9 `o` / 3 `m` / 1 `r`), the resize payload `100x30`, all three marker labels in
//! order, and an end time of 2802 ms that equals the sum of the intervals this recorder wrote.
//! That last equality is the one worth having: it is an independent implementation agreeing
//! about what our delta timings mean.
//!
//! **The validator is itself under test.** A checker that accepts everything and a cast that is
//! correct produce the same green, so `the_validator_rejects_each_way_a_cast_can_be_malformed`
//! feeds it twenty-seven hand-broken casts and requires each to be rejected *for the stated reason*.
//! Without that, "the output validates" would be concluding from an absence. The table is kept
//! at one case per rejecting branch: a branch with no case in it is a guard nobody has proven
//! fires, which reads exactly like a guard that works. That standard is *enforced*, not merely
//! stated: each case is pinned to the exact number of complaints it provokes, because a case
//! that trips two branches proves neither.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use manifoldd::recorder::{Header, Recorder};
use manifoldd::spawn::pty::PtyEvent;
use protocol::daemon_msg::TermSize;

/// The committed artifact a human can drag into the web player.
const SAMPLE: &str = "tests/fixtures/casts/cmd-short-session.cast";

fn fixture(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

// -------------------------------------------------------------------------------------------
// The v3 schema validator
// -------------------------------------------------------------------------------------------

#[derive(Debug, Default)]
struct CastReport {
    events: usize,
    comments: usize,
    by_code: BTreeMap<String, usize>,
    /// Sum of every interval, in milliseconds.
    total_ms: u64,
    cols: u64,
    rows: u64,
}

/// Header keys the spec defines. Anything else is a fabrication and is reported.
const HEADER_KEYS: &[&str] = &[
    "version",
    "term",
    "timestamp",
    "idle_time_limit",
    "command",
    "title",
    "env",
    "tags",
];
const TERM_KEYS: &[&str] = &["cols", "rows", "type", "version", "theme"];
const EVENT_CODES: &[&str] = &["o", "i", "m", "r", "x"];

/// The `r` payload, exactly as the spec writes it: `"{COLS}x{ROWS}"`.
fn is_cols_x_rows(data: &str) -> bool {
    data.split_once('x').is_some_and(|(c, r)| {
        !c.is_empty()
            && !r.is_empty()
            && c.bytes().all(|b| b.is_ascii_digit())
            && r.bytes().all(|b| b.is_ascii_digit())
    })
}

/// Parse and check every line of a cast file. `Err` carries one message per violation.
fn validate(text: &str) -> Result<CastReport, Vec<String>> {
    let mut bad = Vec::new();
    let mut report = CastReport::default();

    let lines: Vec<&str> = text.split('\n').collect();
    // NDJSON: every line is terminated, so the split leaves exactly one empty tail.
    match lines.split_last() {
        Some((&"", _)) => {}
        _ => bad.push("the file does not end with a newline".into()),
    }
    let lines: Vec<&str> = lines[..lines.len().saturating_sub(1)].to_vec();
    if lines.is_empty() {
        return Err(vec!["the file has no header line".into()]);
    }

    // --- header -----------------------------------------------------------------------------
    if lines[0].starts_with('#') {
        bad.push("line 1 is a comment; the spec forbids the first line being one".into());
    }
    match serde_json::from_str::<serde_json::Value>(lines[0]) {
        Err(e) => bad.push(format!("line 1 is not JSON: {e}")),
        Ok(serde_json::Value::Object(h)) => {
            for key in h.keys() {
                if !HEADER_KEYS.contains(&key.as_str()) {
                    bad.push(format!("header has unknown key {key:?}"));
                }
            }
            match h.get("version") {
                Some(serde_json::Value::Number(n)) if n.as_u64() == Some(3) => {}
                other => bad.push(format!("header version is {other:?}, want the integer 3")),
            }
            match h.get("term") {
                Some(serde_json::Value::Object(t)) => {
                    for key in t.keys() {
                        if !TERM_KEYS.contains(&key.as_str()) {
                            bad.push(format!("header term has unknown key {key:?}"));
                        }
                    }
                    for (field, slot) in [("cols", &mut report.cols), ("rows", &mut report.rows)] {
                        match t.get(field).and_then(serde_json::Value::as_u64) {
                            Some(v) if v >= 1 => *slot = v,
                            other => bad.push(format!(
                                "header term.{field} is {other:?}, want an integer >= 1"
                            )),
                        }
                    }
                    if let Some(v) = t.get("type") {
                        if !v.is_string() {
                            bad.push(format!("header term.type is {v}, want a string"));
                        }
                    }
                }
                other => bad.push(format!("header term is {other:?}, want an object")),
            }
            for (field, want_string) in [("command", true), ("title", true)] {
                if let Some(v) = h.get(field) {
                    if want_string && !v.is_string() {
                        bad.push(format!("header {field} is {v}, want a string"));
                    }
                }
            }
            if let Some(v) = h.get("timestamp") {
                if v.as_u64().is_none() {
                    bad.push(format!("header timestamp is {v}, want an integer"));
                }
            }
            if let Some(v) = h.get("idle_time_limit") {
                if v.as_f64().is_none() {
                    bad.push(format!("header idle_time_limit is {v}, want a number"));
                }
            }
        }
        Ok(other) => bad.push(format!("line 1 is {other}, want a JSON object")),
    }

    // --- events -----------------------------------------------------------------------------
    for (idx, line) in lines.iter().enumerate().skip(1) {
        let no = idx + 1;
        if line.starts_with('#') {
            report.comments += 1;
            continue;
        }
        let value: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                bad.push(format!("line {no} is not JSON: {e}"));
                continue;
            }
        };
        let Some(arr) = value.as_array() else {
            bad.push(format!("line {no} is {value}, want a 3-element array"));
            continue;
        };
        if arr.len() != 3 {
            bad.push(format!("line {no} has {} elements, want 3", arr.len()));
            continue;
        }
        report.events += 1;

        match arr[0].as_f64() {
            Some(secs) if secs >= 0.0 => {
                // Read the written text, not the float: the file is what a player parses, and
                // "0.001" vs "1e-3" is a difference a float comparison cannot see.
                let written = line[1..].split(',').next().unwrap_or("").trim();
                match written.split_once('.') {
                    Some((s, ms))
                        if ms.len() == 3
                            && s.parse::<u64>().is_ok()
                            && ms.parse::<u64>().is_ok() =>
                    {
                        report.total_ms +=
                            s.parse::<u64>().unwrap() * 1000 + ms.parse::<u64>().unwrap();
                    }
                    _ => bad.push(format!(
                        "line {no} interval {written:?} is not fixed 3-decimal seconds"
                    )),
                }
            }
            Some(secs) => bad.push(format!("line {no} interval {secs} is negative")),
            None => bad.push(format!("line {no} interval is {}, want a number", arr[0])),
        }

        let code = match arr[1].as_str() {
            Some(c) if EVENT_CODES.contains(&c) => c,
            other => {
                bad.push(format!("line {no} code is {other:?}, not a v3 event code"));
                continue;
            }
        };
        *report.by_code.entry(code.to_string()).or_default() += 1;

        let Some(data) = arr[2].as_str() else {
            bad.push(format!("line {no} data is {}, want a string", arr[2]));
            continue;
        };
        match code {
            "r" if !is_cols_x_rows(data) => {
                bad.push(format!("line {no} resize data {data:?} is not COLSxROWS"));
            }
            "x" if data.parse::<i64>().is_err() => {
                bad.push(format!("line {no} exit data {data:?} is not a number"));
            }
            _ => {}
        }
    }

    if bad.is_empty() {
        Ok(report)
    } else {
        Err(bad)
    }
}

fn check(text: &str) -> CastReport {
    match validate(text) {
        Ok(r) => r,
        Err(problems) => panic!("cast failed v3 validation:\n  {}", problems.join("\n  ")),
    }
}

// -------------------------------------------------------------------------------------------
// The validator's own positive control
// -------------------------------------------------------------------------------------------

/// The header line of [`GOOD`], separately, for the cases that replace it wholesale. `concat!`
/// only takes literals, so this cannot be spliced into `GOOD` itself; the test below asserts the
/// two agree rather than trusting them to be edited together.
const HEADER_LINE: &str = r#"{"version": 3, "term": {"cols": 80, "rows": 24}}"#;

const GOOD: &str = concat!(
    r#"{"version": 3, "term": {"cols": 80, "rows": 24}}"#,
    "\n",
    r#"[0.100, "o", "hi"]"#,
    "\n",
    "# a comment, legal after line 1\n",
    r#"[0.000, "r", "90x30"]"#,
    "\n",
    r#"[1.250, "m", ""]"#,
    "\n",
    r#"[0.003, "x", "0"]"#,
    "\n",
);

#[test]
fn the_validator_accepts_a_cast_built_straight_from_the_spec_example() {
    let report = check(GOOD);
    assert_eq!(report.events, 4);
    assert_eq!(report.comments, 1);
    // The four intervals, including the resize's 0.000, which contributes nothing.
    assert_eq!(report.total_ms, 100 + 1250 + 3);
    assert_eq!(report.cols, 80);
    assert_eq!(report.rows, 24);
}

#[test]
fn the_validator_rejects_each_way_a_cast_can_be_malformed() {
    // Without this table the acceptance "output validates against the v3 schema" would be
    // satisfied by a validator that returns Ok unconditionally.
    assert!(
        GOOD.starts_with(HEADER_LINE),
        "HEADER_LINE has drifted from GOOD's first line; the cases that replace it wholesale \
         would silently replace nothing and pass for the wrong reason"
    );
    let cases: &[(&str, String, &str)] = &[
        (
            "version 2",
            GOOD.replacen(r#""version": 3"#, r#""version": 2"#, 1),
            "version",
        ),
        (
            "version as a string",
            GOOD.replacen(r#""version": 3"#, r#""version": "3""#, 1),
            "version",
        ),
        (
            "no term object",
            GOOD.replacen(r#", "term": {"cols": 80, "rows": 24}"#, "", 1),
            "term is",
        ),
        (
            "term missing rows",
            GOOD.replacen(r#", "rows": 24"#, "", 1),
            "term.rows",
        ),
        (
            "zero cols",
            GOOD.replacen(r#""cols": 80"#, r#""cols": 0"#, 1),
            "term.cols",
        ),
        (
            "invented header key",
            GOOD.replacen(r#""version": 3"#, r#""version": 3, "speed": 2"#, 1),
            "unknown key",
        ),
        (
            "header is not first",
            format!("# leading comment\n{GOOD}"),
            "first line",
        ),
        (
            "two-element event",
            GOOD.replacen(r#"[0.100, "o", "hi"]"#, r#"[0.100, "o"]"#, 1),
            "want 3",
        ),
        (
            "absolute time going backwards is still fine, but a negative one is not",
            GOOD.replacen(r#"[0.100, "o", "hi"]"#, r#"[-0.100, "o", "hi"]"#, 1),
            "negative",
        ),
        (
            "unknown event code",
            GOOD.replacen(r#""o", "hi""#, r#""q", "hi""#, 1),
            "not a v3 event code",
        ),
        (
            "resize payload as ROWSxCOLS with junk",
            GOOD.replacen(r#""r", "90x30""#, r#""r", "90 by 30""#, 1),
            "not COLSxROWS",
        ),
        (
            "no trailing newline",
            GOOD.trim_end().to_string(),
            "newline",
        ),
        // The interval is checked as written text rather than as a float, because a player
        // reads the text. These two are the cases that distinguish those readings: both parse
        // to a fine `f64`, and only the textual check can refuse them.
        (
            "interval with fewer than three decimals",
            GOOD.replacen("[0.100,", "[0.1,", 1),
            "fixed 3-decimal",
        ),
        (
            "interval in scientific notation",
            GOOD.replacen("[0.003,", "[3e-3,", 1),
            "fixed 3-decimal",
        ),
        (
            "event data is a number, not a string",
            GOOD.replacen(r#""o", "hi""#, r#""o", 42"#, 1),
            "want a string",
        ),
        (
            "exit payload is not a number",
            GOOD.replacen(r#""x", "0""#, r#""x", "ok""#, 1),
            "not a number",
        ),
        (
            "invented term key",
            GOOD.replacen(r#""cols": 80"#, r#""cols": 80, "dpi": 96"#, 1),
            "term has unknown key",
        ),
        (
            "term.type is not a string",
            GOOD.replacen(r#""cols": 80"#, r#""cols": 80, "type": 7"#, 1),
            "term.type",
        ),
        (
            "timestamp is not an integer",
            GOOD.replacen(r#""version": 3"#, r#""version": 3, "timestamp": "yesterday""#, 1),
            "timestamp",
        ),
        (
            "event line is an object, not an array",
            GOOD.replacen(r#"[0.100, "o", "hi"]"#, r#"{"t": 0.1, "code": "o"}"#, 1),
            "want a 3-element array",
        ),
        // The seven below finish the job `619b3e1` started. Each is the only case reaching its
        // branch: three branches had two cases apiece while these had none, which is exactly the
        // shape where "the table is big" and "the table is complete" come apart.
        ("an empty file", String::new(), "no header line"),
        (
            "line 1 is neither a comment nor JSON",
            GOOD.replacen(HEADER_LINE, "not json at all", 1),
            "line 1 is not JSON",
        ),
        (
            "line 1 is valid JSON but not an object",
            GOOD.replacen(HEADER_LINE, "[1, 2, 3]", 1),
            "want a JSON object",
        ),
        (
            "header title is not a string",
            GOOD.replacen(r#""version": 3"#, r#""version": 3, "title": 5"#, 1),
            "header title",
        ),
        (
            "idle_time_limit is not a number",
            GOOD.replacen(
                r#""version": 3"#,
                r#""version": 3, "idle_time_limit": "forever""#,
                1,
            ),
            "idle_time_limit",
        ),
        (
            "an event line is not JSON",
            GOOD.replacen(r#"[0.100, "o", "hi"]"#, "[oops", 1),
            "line 2 is not JSON",
        ),
        (
            "event interval is not a number at all",
            GOOD.replacen(r#"[0.100, "o", "hi"]"#, r#"["x", "o", "hi"]"#, 1),
            "interval is",
        ),
    ];

    // Pinned so the table cannot quietly shrink back to covering only the easy branches.
    assert_eq!(cases.len(), 27, "the module doc names this count");

    for (name, text, want) in cases {
        match validate(text) {
            Ok(_) => panic!("the validator accepted a malformed cast: {name}"),
            Err(problems) => {
                assert!(
                    problems.iter().any(|p| p.contains(want)),
                    "{name}: wanted a complaint containing {want:?}, got {problems:?}"
                );
                // `any()` alone cannot see this, and it is the property that makes the table
                // evidence of *branch coverage* rather than merely evidence that the validator
                // is not vacuous: a case that provokes two complaints might be riding a
                // neighbouring branch, leaving its own dead and the table none the wiser.
                //
                // One case legitimately breaks three rules at once, and is pinned at three
                // rather than reshaped to fit the rule: prepending a comment makes line 1 a
                // comment, makes line 1 unparseable as JSON, *and* displaces the real header
                // into an event position. Trimming it to trip only one would test less than it
                // does today.
                let want_len = if *name == "header is not first" { 3 } else { 1 };
                assert_eq!(
                    problems.len(),
                    want_len,
                    "{name}: expected exactly {want_len} complaint(s). A different number means \
                     this case no longer isolates the one branch it was written for: {problems:?}"
                );
            }
        }
    }
}

// -------------------------------------------------------------------------------------------
// Acceptance: what the recorder writes validates
// -------------------------------------------------------------------------------------------

#[test]
fn a_recording_validates_against_the_v3_schema() {
    // Everything the recorder can emit, at hand-driven times.
    let clock = std::rc::Rc::new(std::cell::RefCell::new(Duration::ZERO));
    let read = std::rc::Rc::clone(&clock);
    let mut header = Header::new(TermSize::new(24, 80));
    header.term.term_type = Some("xterm-256color".into());
    header.timestamp = Some(1_504_467_315);
    header.command = Some("cmd.exe".into());
    header.title = Some("task 2.11 synthetic".into());
    let mut r = Recorder::new(Vec::new(), move || *read.borrow(), &header).expect("header");

    *clock.borrow_mut() = Duration::from_micros(1_500);
    r.record(&PtyEvent::Output(std::sync::Arc::from(
        &b"\x1b[2J\x1b[Hhello \xe2\x94\x80 world\r\n"[..],
    )))
    .expect("output");
    *clock.borrow_mut() = Duration::from_micros(1_900);
    r.note_marker("command finished").expect("marker");
    *clock.borrow_mut() = Duration::from_millis(2_300);
    r.record(&PtyEvent::Resized {
        epoch: 1,
        size: TermSize::new(30, 90),
    })
    .expect("resize");
    let text = String::from_utf8(r.finish().expect("finish")).expect("utf-8");

    let report = check(&text);
    assert_eq!(report.events, 3);
    assert_eq!(report.by_code["o"], 1);
    assert_eq!(report.by_code["m"], 1);
    assert_eq!(report.by_code["r"], 1);
    // 1.5 ms -> 0.002, then 1.9 ms -> 0.000 (cumulative 2 ms already written), then 2300 ms.
    assert_eq!(report.total_ms, 2_300);
    assert!(
        text.contains(r#"[0.002, "o", "\u001b[2J\u001b[Hhello ─ world\r\n"]"#),
        "unexpected output event in:\n{text}"
    );
    assert!(
        text.contains(r#"[0.000, "m", "command finished"]"#),
        "{text}"
    );
    assert!(text.contains(r#"[2.298, "r", "90x30"]"#), "{text}");
}

#[test]
fn the_smallest_possible_recording_is_a_header_and_nothing_else() {
    let mut r = Recorder::new(
        Vec::new(),
        || Duration::ZERO,
        &Header::new(TermSize::new(1, 1)),
    )
    .expect("header");
    r.record(&PtyEvent::Output(std::sync::Arc::from(&b""[..])))
        .expect("empty output");
    let text = String::from_utf8(r.finish().expect("finish")).expect("utf-8");
    let report = check(&text);
    assert_eq!(report.events, 0, "an empty chunk must not write an event");
    assert_eq!(report.cols, 1);
}

// -------------------------------------------------------------------------------------------
// Acceptance: the committed sample cast, from a real ConPTY session
// -------------------------------------------------------------------------------------------

#[test]
fn the_committed_sample_cast_is_a_valid_v3_recording() {
    let path = fixture(SAMPLE);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    let report = check(&text);
    println!("{}: {report:?}", path.display());

    // The repo is `core.autocrlf=true`, so without the `.gitattributes` beside the fixture a
    // checkout would hand this file back CRLF-terminated — a recorded artifact silently altered
    // between the recorder and the player.
    // A carriage return the session emitted is JSON-escaped into the two characters `\r`, so a
    // raw CR byte anywhere in the file can only have come from EOL translation.
    assert_eq!(
        text.matches('\r').count(),
        0,
        "the cast was checked out with CRLF line endings"
    );

    // A cast that validated because it was empty would prove nothing about the recorder.
    assert!(
        report.by_code.get("o").copied().unwrap_or(0) >= 5,
        "the sample has too little output to be a real session: {report:?}"
    );
    assert_eq!(
        report.by_code.get("r").copied(),
        Some(1),
        "the sample must carry the resize the session performed: {report:?}"
    );
    // Exact, not `>= 1`. A `>= 1` here stayed green with two of the three markers destroyed,
    // which is the whole artifact's marker seam half gone and nobody told. The driven session in
    // `provenance.md` emits exactly these three, in this order, so the fixture is pinned to the
    // provenance rather than to a floor it cannot fall through.
    let markers: Vec<String> = text
        .lines()
        .filter(|l| l.starts_with('['))
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v[1] == "m")
        .filter_map(|v| v[2].as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        markers,
        ["prompt", "resize", "exit"],
        "the sample's markers are not the three the provenance documents: {report:?}"
    );
    // The `m` seam is what 2.7's envelopes will feed, so it is the one thing in this artifact a
    // downstream leg depends on being present and ordered.
    assert!(
        text.contains("echo hello from manifoldd 2.11"),
        "the sample is not the session provenance.md describes"
    );
    assert!(
        report.total_ms > 0,
        "every interval is zero, so the clock was never wired: {report:?}"
    );
    // Provenance: spike 2.2 §2 — a PTY fixture that does not name its host is measuring PATH.
    let header: serde_json::Value =
        serde_json::from_str(text.lines().next().unwrap()).expect("header");
    let title = header["title"].as_str().unwrap_or_default();
    assert!(
        title.contains("ConPTY host"),
        "the sample's header does not name the host it was captured on: {title:?}"
    );
    assert!(
        fixture("tests/fixtures/casts/provenance.md").exists(),
        "the sample cast has no provenance note"
    );
    // The player replay is the independent second opinion on this file, and it lives outside
    // `cargo test` because it needs node. Pinning both halves here means deleting the evidence
    // or the means of reproducing it breaks the suite rather than passing quietly.
    for beside in ["player-replay.md", "replay-check.mjs"] {
        assert!(
            fixture(&format!("tests/fixtures/casts/{beside}")).exists(),
            "the sample cast's player-replay evidence is missing: {beside}"
        );
    }
}

/// Regenerates the committed sample. Not part of the suite: it spawns a real console host, takes
/// a few seconds, and its output is a committed artifact rather than an assertion.
///
/// Run with `cargo test -p manifoldd --test recorder_2_11 -- --ignored regenerate`.
#[cfg(windows)]
#[test]
#[ignore = "spawns a real ConPTY session and rewrites the committed fixture"]
fn regenerate_the_sample_cast() {
    use std::io::BufWriter;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    use manifoldd::registry::{teardown, Registry};
    use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
    use manifoldd::spawn::SpawnSpec;

    const START: TermSize = TermSize { rows: 24, cols: 80 };
    const AFTER: TermSize = TermSize {
        rows: 30,
        cols: 100,
    };
    const PROGRAM: &str = "cmd.exe";

    let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning the OS host");
    println!("pinned host: {pinned}");

    let registry = Registry::new();
    let info = registry
        .create(
            &spawner,
            &SpawnSpec {
                program: PROGRAM.into(),
                args: Vec::new(),
                cwd: None,
                size: START,
            },
        )
        .expect("spawning the session");
    let session = registry.get(info.id).expect("the session");
    let terminal = session.terminal().expect("a terminal").clone();
    let term_info = terminal.info();
    let stream = terminal.subscribe();

    let mut header = Header::new(START);
    header.timestamp = Some(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default(),
    );
    header.command = Some(PROGRAM.into());
    header.title = Some(format!(
        "manifoldd task 2.11 sample — ConPTY host {} ({}), {PROGRAM}, no args, {}x{} then {}x{}",
        term_info.host, term_info.host_path, START.cols, START.rows, AFTER.cols, AFTER.rows,
    ));

    let path = fixture(SAMPLE);
    std::fs::create_dir_all(path.parent().unwrap()).expect("fixture dir");
    let file = BufWriter::new(std::fs::File::create(&path).expect("creating the cast"));
    let start = Instant::now();
    let recorder = Arc::new(Mutex::new(Some(
        Recorder::new(file, move || start.elapsed(), &header).expect("header"),
    )));

    let stop = Arc::new(AtomicBool::new(false));
    let pump = {
        let recorder = Arc::clone(&recorder);
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || loop {
            match stream.recv_timeout(Duration::from_millis(100)) {
                Ok(event) => {
                    if let Some(r) = recorder.lock().unwrap().as_mut() {
                        r.record(&event).expect("recording");
                    }
                }
                Err(_) if stop.load(Ordering::SeqCst) => break,
                Err(_) => {}
            }
            if stream.lagged() > 0 {
                panic!("the recorder fell behind the session; the sample would have a hole");
            }
        })
    };

    let mark = |label: &str| {
        if let Some(r) = recorder.lock().unwrap().as_mut() {
            r.note_marker(label).expect("marker");
        }
    };
    let settle = || std::thread::sleep(Duration::from_millis(700));

    settle();
    mark("prompt");
    session
        .write_input(b"echo hello from manifoldd 2.11\r\n")
        .expect("writing");
    settle();
    mark("resize");
    session.resize(AFTER).expect("resizing");
    settle();
    session.write_input(b"ver\r\n").expect("writing");
    settle();
    mark("exit");
    session.write_input(b"exit\r\n").expect("writing");
    settle();

    stop.store(true, Ordering::SeqCst);
    pump.join().expect("the pump thread");
    let recorder = recorder.lock().unwrap().take().expect("the recorder");
    assert_eq!(recorder.clock_regressions(), 0, "the clock went backwards");
    // `finish` flushes the `BufWriter` it was handed, so the bytes are on disk before the
    // read-back below; dropping it here closes the file.
    drop(recorder.finish().expect("finishing"));

    let outcome = teardown(&session, None);
    println!("teardown: {outcome:?}");

    std::fs::write(
        fixture("tests/fixtures/casts/provenance.md"),
        format!(
            "# `cmd-short-session.cast` — provenance\n\
             \n\
             Regenerate with `cargo test -p manifoldd --test recorder_2_11 -- --ignored regenerate`.\n\
             \n\
             - Format: asciicast **v3**, spec revision 2025-10-20.\n\
             - Captured through the task 2.4 ConPTY machinery on Windows 11.\n\
             - **ConPTY host (the pin, spike 2.2 §2):** `{}` at `{}`\n\
             - **Console host pid at capture:** {:?}\n\
             - **Program and flags:** `{PROGRAM}`, no arguments, no cwd override.\n\
             - **Initial size:** {}x{} (cols x rows); **resized to** {}x{} mid-session.\n\
             - **Driven input:** `echo hello from manifoldd 2.11`, `ver`, `exit`.\n\
             - **Markers:** `prompt`, `resize`, `exit`.\n\
             - Recorded at unix timestamp {}.\n\
             \n\
             The recording starts at `Terminal::subscribe()`, which is a moment after the spawn, so\n\
             the first bytes ConPTY emitted may not be in the file. That is a property of the seam,\n\
             not of the recorder.\n",
            term_info.host,
            term_info.host_path,
            term_info.console_host_pid,
            START.cols,
            START.rows,
            AFTER.cols,
            AFTER.rows,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or_default(),
        ),
    )
    .expect("provenance");

    let text = std::fs::read_to_string(&path).expect("reading back");
    let report = check(&text);
    println!("wrote {} — {report:?}", path.display());
}
