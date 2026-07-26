//! Task 1.7 acceptance, items 1 and 2: the kill-switch and fail-open, against the REAL pipeline.
//!
//! # Why this file exists when `smoke_0_1.rs` already tests fail-open
//!
//! Those fixtures were written against the P0 stub, when `hook post` did nothing but echo. They
//! prove `mfd` exits 0 and prints nothing; they cannot prove that a *store failure* suppresses
//! *shaping*, because in P0 there was no store and no shaping. Everything below drives the
//! composed 1.3 + 1.4 + 1.6 pipeline over a real filesystem.
//!
//! # Empty stdout with exit 0 is what BOTH outcomes look like
//!
//! That is the trap this whole file is arranged around, and it has caught this project repeatedly
//! (`docs/agent-workflow.md` §7). A passthrough and a fail-open are observationally identical from
//! outside the process, and so is a payload that was never eligible for shaping in the first
//! place — and so is a binary that crashed before it read stdin.
//!
//! So every case below is a PAIR:
//!
//! - a **control** run of the identical payload with the fault removed, asserted to shape and to
//!   commit a buffer — which establishes that the payload reaches the machinery at all;
//! - the **fault** run, asserted to be silent AND to have committed nothing.
//!
//! Without the control, each fault assertion would pass against a binary with `decide()` replaced
//! by `None`. [`assert_control_shapes`] is where that is enforced, and it is deliberately loud.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        let dir = std::env::temp_dir().join(format!(
            "mfd-1-7-fo-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&dir).expect("create temp home");
        Home(dir)
    }

    fn buf(&self) -> PathBuf {
        self.0.join("buf")
    }

    /// Committed buffer directories — those holding a `meta.json`.
    ///
    /// Committed, not merely present: an uncommitted directory is invisible to every reader by
    /// design, so counting bare directories would report a buffer nothing can recover as if the
    /// store had accepted it.
    fn committed(&self) -> Vec<PathBuf> {
        fs::read_dir(self.buf())
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.join("meta.json").is_file())
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run_hook(home: &Path, payload: &str, envs: &[(&str, &str)]) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mfd"));
    cmd.args(["hook", "post"])
        .env("MANIFOLD_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn mfd");
    // A hook that exits before draining stdin would give the writer a broken pipe; ignoring the
    // write error here is what lets this harness observe that case as an exit code rather than as
    // a panic in the test process.
    let _ = child.stdin.take().expect("stdin").write_all(payload.as_bytes());
    let out = child.wait_with_output().expect("wait");
    Run {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// Output large and incompressible enough that the pipeline genuinely shapes it. See
/// `noisy_lines` in `crates/shape/src/lib.rs` for why `format!("line {i}")` is a trap: it is one
/// monotonic run, collapses to a couple of hundred bytes on its own, and never contests a budget.
fn noisy_output(n: usize, width: usize) -> String {
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut s = String::with_capacity(n * (width + 1));
    for _ in 0..n {
        for _ in 0..width {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            s.push((b'a' + ((state >> 33) % 26) as u8) as char);
        }
        s.push('\n');
    }
    s
}

fn payload(id: &str, stdout: &str) -> Value {
    json!({
        "session_id": "sessfailopen",
        "transcript_path": "t",
        "cwd": "C:\\repo",
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": "cargo build" },
        "tool_response": {
            "stdout": stdout, "stderr": "", "interrupted": false,
            "isImage": false, "noOutputExpected": false
        },
        "tool_use_id": id,
        "duration_ms": 1
    })
}

/// **The control half of every pair below.** Run `payload` against a clean store and assert the
/// pipeline really does act on it: a replacement on stdout, and a committed buffer on disk.
///
/// This is what converts a later empty stdout from "proves nothing" into "the fault suppressed
/// it". Every fault case in this file calls it first, with the same payload.
fn assert_control_shapes(tag: &str, payload: &Value) {
    let home = Home::new(&format!("{tag}-control"));
    let run = run_hook(&home.0, &payload.to_string(), &[]);
    assert_eq!(run.code, Some(0), "{tag} control: exit {:?}", run.code);
    assert!(
        !run.stdout.is_empty(),
        "{tag} control: the payload was not shaped even with no fault injected, so the fault case \
         below would prove nothing. stderr: {}",
        run.stderr
    );
    let committed = home.committed();
    assert_eq!(
        committed.len(),
        1,
        "{tag} control: expected exactly one committed buffer, got {committed:?}"
    );
}

/// The fault half: silence on stdout, exit 0, and nothing committed to the store.
fn assert_fails_open(tag: &str, home: &Home, run: &Run) {
    assert_eq!(
        run.code,
        Some(0),
        "{tag}: a handled failure must exit 0, got {:?}; stderr: {}",
        run.code,
        run.stderr
    );
    assert!(
        run.stdout.is_empty(),
        "{tag}: fail-open must emit nothing, got: {}",
        run.stdout
    );
    let committed = home.committed();
    assert!(
        committed.is_empty(),
        "{tag}: a failed run left a committed buffer behind: {committed:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// 1. the kill-switch, against the real pipeline
// ---------------------------------------------------------------------------------------------

/// `MANIFOLD_DISABLE=1` must return nothing **and** write no buffer. Both halves: a kill-switch
/// that still writes to disk is not a kill-switch.
///
/// Verified here against the composed pipeline rather than the P0 stub — the payload is one the
/// control proves the real shaper acts on.
#[test]
fn the_kill_switch_shapes_nothing_and_stores_nothing() {
    let p = payload("toolu_killed", &noisy_output(600, 60));
    assert_control_shapes("killswitch", &p);

    let home = Home::new("killswitch");
    let run = run_hook(&home.0, &p.to_string(), &[("MANIFOLD_DISABLE", "1")]);
    assert_fails_open("killswitch", &home, &run);
    // Stronger than "nothing committed": the store root is never even created, so the kill-switch
    // leaves no trace of Manifold on the filesystem at all.
    assert!(
        !home.buf().exists(),
        "the kill-switch created the store root: {:?}",
        home.buf()
    );
}

/// The kill-switch must also be inert on the failure path, which writes a meta-only record and
/// takes an entirely separate branch through `decide`.
#[test]
fn the_kill_switch_suppresses_the_failure_record_too() {
    let failure = json!({
        "session_id": "sessfailopen", "transcript_path": "t", "cwd": "C:\\repo",
        "hook_event_name": "PostToolUseFailure", "tool_name": "Bash",
        "tool_input": { "command": "cargo test" },
        "tool_use_id": "toolu_failkill",
        "error": "Exit code 101\nsomething went wrong",
        "is_interrupt": false, "duration_ms": 9
    });

    // Control: without the kill-switch this payload DOES commit a meta-only record. It emits
    // nothing on stdout by design (failures are append-only), so stdout cannot be the control
    // signal here and the store is.
    let control = Home::new("failkill-control");
    let run = run_hook(&control.0, &failure.to_string(), &[]);
    assert_eq!(run.code, Some(0));
    assert_eq!(
        control.committed().len(),
        1,
        "control: the failure path did not write its meta-only record"
    );

    let home = Home::new("failkill");
    let run = run_hook(&home.0, &failure.to_string(), &[("MANIFOLD_DISABLE", "1")]);
    assert_fails_open("failkill", &home, &run);
}

// ---------------------------------------------------------------------------------------------
// 2. forced real failures
// ---------------------------------------------------------------------------------------------

/// The store root cannot be created: a plain file occupies the path `buf/` must be.
#[test]
fn an_unwritable_store_root_shapes_nothing() {
    let p = payload("toolu_rootfail", &noisy_output(600, 60));
    assert_control_shapes("rootfail", &p);

    let home = Home::new("rootfail");
    fs::write(home.buf(), b"not a directory").expect("occupy the buf path");
    let run = run_hook(&home.0, &p.to_string(), &[]);

    assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
    assert!(run.stdout.is_empty(), "shaped despite an unwritable store: {}", run.stdout);
}

/// The buffer directory exists but `raw.out` cannot be written.
///
/// **This is the "disk full" case, and the substitution is deliberate.** A real ENOSPC cannot be
/// produced on this machine without mounting a sized volume, which is not something a unit test
/// may do. What ENOSPC actually reaches is `File::create`/`write_all` inside `store::store_raw`,
/// after the root and the buffer directory already exist — so the fault is injected at that exact
/// call by making `raw.out` a directory, which fails the same call with a different `errno`.
/// `store_raw` propagates any `io::Error` identically, so the branch under test is the same one.
/// What this does NOT cover is a partial write followed by ENOSPC; `write_all` treats a short
/// write as an error, so that path also lands here, but it is reasoned rather than measured.
#[test]
fn an_unwritable_buffer_file_shapes_nothing() {
    let p = payload("toolu_writefail", &noisy_output(600, 60));
    assert_control_shapes("writefail", &p);

    let home = Home::new("writefail");
    // Pre-create the exact path the store will try to create as a file.
    fs::create_dir_all(home.buf().join("toolu_writefail").join("raw.out"))
        .expect("occupy raw.out with a directory");
    let run = run_hook(&home.0, &p.to_string(), &[]);

    assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
    assert!(run.stdout.is_empty(), "shaped despite a failed buffer write: {}", run.stdout);
    // Store-before-shape means the directory may exist; it must not be COMMITTED, because a
    // committed buffer with no content is a pointer to nothing.
    assert!(
        home.committed().is_empty(),
        "a buffer with no content was committed: {:?}",
        home.committed()
    );
}

/// A payload built to be a backtracking bomb for the redaction pattern set.
///
/// Rust's `regex` is a finite-automaton engine with no backtracking, so the claim under test is
/// not "it survives" in the abstract — it is that the *shipped* pattern set, which contains
/// `-----BEGIN …[\s\S]*?-----END …` and a dozen prefix-anchored alternatives, stays linear on
/// input engineered to be quadratic-or-worse for a backtracking engine: an unterminated PEM header
/// followed by tens of thousands of near-miss anchors.
///
/// The bound is generous on purpose. A wall-clock assertion is the only way to state "did not
/// explode", and a tight one would be flaky on a loaded CI box; catastrophic backtracking on this
/// input would not miss the bound by a factor of two, it would miss it by minutes.
#[test]
fn a_backtracking_bomb_completes_and_still_shapes() {
    let mut raw = String::from("-----BEGIN RSA PRIVATE KEY-----\n");
    for i in 0..20_000 {
        // Near misses for several anchored patterns at once: `sk-`, `ghp_`, `AKIA`, and the
        // generic `password=` assignment, each one character short of matching.
        raw.push_str(&format!(
            "sk-{i} ghp_{i} AKIA{i} password= aws_secret_access_key=\n"
        ));
    }
    // No `-----END`, so the lazy `[\s\S]*?` has to scan to the end and fail.
    let p = payload("toolu_bomb", &raw);

    let started = std::time::Instant::now();
    let home = Home::new("bomb");
    let run = run_hook(&home.0, &p.to_string(), &[]);
    let elapsed = started.elapsed();

    assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
    assert!(
        elapsed < std::time::Duration::from_secs(20),
        "redaction took {elapsed:?} on a backtracking-bomb payload"
    );
    // Not a fail-open case: this one must SUCCEED. Asserting only "it exited 0" would pass if the
    // pipeline had bailed, which is exactly the outcome a timeout-shaped bug produces.
    assert!(
        !run.stdout.is_empty(),
        "the bomb payload was not shaped; a silent bail is indistinguishable from a hang that \
         was cut short"
    );
    assert_eq!(home.committed().len(), 1, "the bomb payload was not stored");
}

/// Malformed and unrecognized payload shapes: every one is passthrough, none is a guess.
///
/// Table-driven because the failure mode being guarded is a single unhandled shape, and one
/// hand-written test per shape is how a shape gets left out.
#[test]
fn malformed_payloads_pass_through_without_guessing() {
    let cases: Vec<(&str, String)> = vec![
        ("not json at all", "this is not json".into()),
        ("empty stdin", String::new()),
        ("json but not an object", "[1, 2, 3]".into()),
        ("no tool_name", json!({ "tool_response": { "stdout": "x" } }).to_string()),
        (
            "tool_name is a number",
            json!({ "tool_name": 7, "tool_response": { "stdout": "x" } }).to_string(),
        ),
        (
            "unknown event name",
            json!({
                "hook_event_name": "PostToolUseSomethingElse",
                "tool_name": "Bash",
                "tool_use_id": "toolu_unknownevent",
                "tool_input": { "command": "cargo build" },
                // Shape-eligible on purpose. With a one-byte body this row passed whichever
                // dispatch arm ran, because nothing that small is shaped either way -- it tested
                // the store, not the dispatch its name is about.
                "tool_response": { "stdout": "aaaaaaaaaa
".repeat(600) }
            })
            .to_string(),
        ),
        (
            // The sibling of the unknown name above, and just as unidentifiable. `decide`
            // dispatches positively on the two names it knows, so an absent field is passthrough
            // rather than an assumed `PostToolUse`.
            "no event name at all",
            json!({
                "tool_name": "Bash",
                "tool_use_id": "toolu_noevent",
                "tool_input": { "command": "cargo build" },
                "tool_response": { "stdout": "aaaaaaaaaa\n".repeat(600) }
            })
            .to_string(),
        ),
        (
            "tool_response is a string",
            json!({
                "hook_event_name": "PostToolUse", "tool_name": "Bash",
                "tool_use_id": "toolu_strresp", "tool_response": "oops"
            })
            .to_string(),
        ),
        (
            "stdout is an object",
            json!({
                "hook_event_name": "PostToolUse", "tool_name": "Bash",
                "tool_use_id": "toolu_objout",
                "tool_response": { "stdout": { "nested": true } }
            })
            .to_string(),
        ),
        (
            "no tool_use_id, so no store key",
            json!({
                "hook_event_name": "PostToolUse", "tool_name": "Bash",
                "tool_response": { "stdout": "aaaaaaaaaa\n".repeat(600) }
            })
            .to_string(),
        ),
    ];

    // One control for the whole table: a well-formed payload of the same size class, proving the
    // binary under test shapes anything at all. Without it every row below is satisfied by a
    // binary that ignores its input.
    assert_control_shapes(
        "malformed",
        &payload("toolu_wellformed", &noisy_output(600, 60)),
    );

    for (tag, body) in cases {
        let home = Home::new("malformed");
        let run = run_hook(&home.0, &body, &[]);
        assert_fails_open(tag, &home, &run);
    }
}

/// Non-UTF-8 output, which can only arrive through Claude Code's own persisted file: a
/// `tool_response.stdout` is a JSON string and cannot carry invalid UTF-8 in the first place.
///
/// The requirement here is narrower than "passthrough" and is stated as such. Invalid bytes are
/// not a *failure* — there is nothing to fail open from — so the claim is: the hook does not
/// crash, and whatever it stores is **byte-identical** to the source. Byte-identity is the real
/// assertion; `String::from_utf8_lossy` in the shaping path would happily rewrite every invalid
/// byte to U+FFFD, and if that ever reached the store the buffer would be a corrupted record of a
/// command's output while the pointer header still promised full recovery.
#[test]
fn non_utf8_output_is_stored_byte_identically_and_does_not_crash() {
    let home = Home::new("nonutf8");
    // Valid text, then a run of bytes that is not valid UTF-8 in any encoding position: lone
    // continuation bytes and a truncated 3-byte sequence.
    let mut raw: Vec<u8> = noisy_output(600, 60).into_bytes();
    raw.extend_from_slice(&[0x80, 0xFF, 0xFE, 0xE4, 0xB8]);
    raw.push(b'\n');

    let persisted_dir = home.0.join("session-x").join("tool-results");
    fs::create_dir_all(&persisted_dir).unwrap();
    let persisted = persisted_dir.join("out.txt");
    fs::write(&persisted, &raw).unwrap();

    let mut p = payload("toolu_nonutf8", "a clamped ascii prefix\n");
    p["tool_response"]["persistedOutputPath"] = json!(persisted.to_string_lossy());
    p["tool_response"]["persistedOutputSize"] = json!(raw.len());

    let run = run_hook(&home.0, &p.to_string(), &[]);
    assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
    assert!(
        !run.stderr.contains("panicked"),
        "the hook panicked on non-UTF-8 output: {}",
        run.stderr
    );

    let committed = home.committed();
    assert_eq!(committed.len(), 1, "non-UTF-8 output was not stored: {committed:?}");
    let stored = fs::read(committed[0].join("raw.out")).expect("raw.out");
    assert_eq!(
        stored, raw,
        "the store must hold the raw bytes; lossy conversion corrupted the record"
    );
}
