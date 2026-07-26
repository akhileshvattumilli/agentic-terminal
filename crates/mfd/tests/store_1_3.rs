//! Task 1.3 acceptance: the buffer store, envelope v0, read-time redaction, and pointer framing.
//!
//! These drive the real binary over a real filesystem, with `MANIFOLD_HOME` pointed at a temp
//! directory. Mocking the filesystem here would defeat the purpose: the property under test is
//! that raw bytes genuinely reach disk before anything is removed from them.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

/// A disposable `MANIFOLD_HOME` for one test.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        let dir = std::env::temp_dir().join(format!(
            "mfd-1-3-{tag}-{}-{}",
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
    /// The single buffer this test produced. Panics unless there is exactly one, which keeps a
    /// test from silently passing against a buffer some earlier step left behind.
    fn only_buffer(&self) -> PathBuf {
        let mut dirs: Vec<PathBuf> = fs::read_dir(self.buf())
            .expect("buf dir exists")
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.path())
            .collect();
        assert_eq!(dirs.len(), 1, "expected exactly one buffer, got {dirs:?}");
        dirs.pop().unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_hook(home: &Home, payload: &Value) -> (Option<i32>, String) {
    run_hook_raw(&home.0, &payload.to_string())
}

fn run_hook_raw(home: &Path, payload: &str) -> (Option<i32>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mfd"))
        .args(["hook", "post"])
        .env("MANIFOLD_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mfd");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

fn payload(id: &str, stdout: &str) -> Value {
    json!({
        "session_id": "s",
        "transcript_path": "t",
        "cwd": "C:\\repo",
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": "cat big.log" },
        "tool_response": {
            "stdout": stdout,
            "stderr": "",
            "interrupted": false,
            "isImage": false,
            "noOutputExpected": false
        },
        "tool_use_id": id,
        "duration_ms": 1234
    })
}

fn big_output(lines: usize) -> String {
    (0..lines).map(|i| format!("line {i}\n")).collect()
}

fn envelope_of(dir: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(dir.join("meta.json")).expect("meta.json"))
        .expect("meta.json parses")
}

// --------------------------------------------------------------------------------------------
// store-before-shape
// --------------------------------------------------------------------------------------------

#[test]
fn stores_raw_bytes_byte_identically_before_shaping() {
    let home = Home::new("identity");
    let raw = big_output(500);
    let (code, out) = run_hook(&home, &payload("toolu_identity", &raw));

    assert_eq!(code, Some(0));
    assert!(!out.is_empty(), "500 lines should have been shaped");

    let dir = home.only_buffer();
    let stored = fs::read_to_string(dir.join("raw.out")).expect("raw.out");
    assert_eq!(stored, raw, "the store must hold the raw bytes, unshaped");

    // And what the model got is genuinely smaller than what was stored.
    let v: Value = serde_json::from_str(&out).unwrap();
    let shaped = v["hookSpecificOutput"]["updatedToolOutput"]["stdout"]
        .as_str()
        .unwrap();
    assert!(shaped.len() < raw.len());
}

#[test]
fn a_store_failure_shapes_nothing_and_passes_through() {
    // A file where the store root must be: creating `buf` underneath it cannot succeed, so this
    // reproduces "the store is unwritable" without needing a full disk or a permission model.
    let home = Home::new("unwritable");
    fs::write(home.buf(), b"not a directory").expect("occupy the buf path");

    let raw = big_output(500);
    let (code, out) = run_hook(&home, &payload("toolu_unwritable", &raw));

    assert_eq!(code, Some(0), "a store failure must still exit 0");
    assert!(
        out.is_empty(),
        "if the output cannot be stored it must not be shaped; got: {out}"
    );
}

// --------------------------------------------------------------------------------------------
// commit marker + collision safety
// --------------------------------------------------------------------------------------------

#[test]
fn meta_json_is_written_and_is_the_commit_marker() {
    let home = Home::new("commit");
    run_hook(&home, &payload("toolu_commit", &big_output(500)));

    let dir = home.only_buffer();
    assert!(dir.join("raw.out").exists());
    assert!(dir.join("meta.json").exists());
    // The temp file the commit renames from must not survive.
    assert!(
        !dir.join(".meta.json.tmp").exists(),
        "the commit temp file was left behind"
    );
}

#[test]
fn never_overwrites_an_existing_committed_buffer() {
    let home = Home::new("collision");
    let first = big_output(500);
    run_hook(&home, &payload("toolu_same", &first));

    // Same id, different content. Probe P6 says ids are unique, but the store must not depend on
    // it: silently replacing one command's recoverable output with another's is the worst failure
    // this store can have.
    let second: String = (0..500).map(|i| format!("SECOND {i}\n")).collect();
    run_hook(&home, &payload("toolu_same", &second));

    let original = fs::read_to_string(home.buf().join("toolu_same").join("raw.out")).unwrap();
    assert_eq!(original, first, "the first buffer was overwritten");

    let suffixed = home.buf().join("toolu_same-2");
    assert!(suffixed.is_dir(), "no suffixed directory was created");
    assert_eq!(
        fs::read_to_string(suffixed.join("raw.out")).unwrap(),
        second
    );
    // The envelope records the id actually used, so `full_ref` resolves.
    let env2 = envelope_of(&suffixed);
    assert_eq!(env2["id"], "toolu_same-2");
    assert_eq!(env2["full_ref"], "mfd://buf/toolu_same-2");
}

// --------------------------------------------------------------------------------------------
// envelope conformance
// --------------------------------------------------------------------------------------------

#[test]
fn envelope_carries_exactly_the_pinned_field_set() {
    let home = Home::new("envelope");
    run_hook(&home, &payload("toolu_env", &big_output(500)));
    let env = envelope_of(&home.only_buffer());

    let expected = [
        "v",
        "id",
        "cmd",
        "cwd",
        "exit",
        "exit_source",
        "duration_ms",
        "bytes_raw",
        "bytes_shaped",
        "truncated",
        "shaped_output",
        "full_ref",
        "persisted_source",
        "source_truncated_upstream",
        "buffer_truncated",
    ];
    let obj = env.as_object().expect("envelope is an object");
    for field in expected {
        assert!(obj.contains_key(field), "envelope missing `{field}`");
    }
    // The required list above is spelled out literally so a rename shows up as a test diff. The
    // optional list comes from the type itself, since those fields are absent from a success
    // record and cannot be checked by presence. Anything in neither list is an unratified schema
    // change — see docs/envelope-v0-forward-compat.md, which is explicit that adding a field
    // means updating these lists in the same commit, so it is a visible decision and not an
    // accident.
    for key in obj.keys() {
        assert!(
            expected.contains(&key.as_str())
                || protocol::Envelope::OPTIONAL_FIELDS.contains(&key.as_str()),
            "unexpected envelope field `{key}` — envelope v0 is frozen"
        );
    }
    // And the literal list must not drift from the type's own.
    assert_eq!(
        expected.as_slice(),
        protocol::Envelope::FIELDS,
        "Envelope::FIELDS and this test's list disagree"
    );

    assert_eq!(env["v"], 0);
    assert_eq!(env["cmd"], "cat big.log");
    assert_eq!(env["duration_ms"], 1234);
    assert_eq!(env["truncated"], true);
    assert_eq!(env["persisted_source"], "hook_payload");
    assert_eq!(env["source_truncated_upstream"], false);
    assert_eq!(env["buffer_truncated"], false);
}

/// Probes P5 + P7: the two events partition Bash outcomes exactly, so a PostToolUse payload only
/// ever exists for a command that exited 0 -- its arrival IS the observation, since the platform
/// reports success by choosing which event to fire rather than by filling in a field.
#[test]
fn exit_is_zero_and_observed_by_partition() {
    let home = Home::new("exit");
    run_hook(&home, &payload("toolu_exit", &big_output(500)));
    let env = envelope_of(&home.only_buffer());
    assert_eq!(env["exit"], 0);
    assert_eq!(env["exit_source"], "observed");
    // A success record has no error summary; its absence is what tells a reader `raw.out` exists.
    assert!(env.get("error_summary").is_none());
}

// --------------------------------------------------------------------------------------------
// CC's persisted file (probe P1 + the P1 ruling)
// --------------------------------------------------------------------------------------------

#[test]
fn ingests_ccs_persisted_file_when_offered() {
    let home = Home::new("persisted");
    // The payload holds a clamped prefix; CC's own file holds the whole thing. The store must end
    // up with the whole thing, which is what lets `full_ref` mean "full".
    let full = big_output(4_000);
    let clamped: String = full.chars().take(30_000).collect();
    // Mirror CC's real layout (`<project>/<session-id>/tool-results/<name>`): the hook only reads
    // a persisted path that looks like one of CC's own files.
    let persisted_dir = home.0.join("session-abc").join("tool-results");
    fs::create_dir_all(&persisted_dir).unwrap();
    let persisted = persisted_dir.join("b2u53si0i.txt");
    fs::write(&persisted, &full).unwrap();

    let mut p = payload("toolu_persisted", &clamped);
    p["tool_response"]["persistedOutputPath"] = json!(persisted.to_string_lossy());
    p["tool_response"]["persistedOutputSize"] = json!(full.len());
    run_hook(&home, &p);

    let dir = home.only_buffer();
    assert_eq!(
        fs::read_to_string(dir.join("raw.out")).unwrap(),
        full,
        "the store should hold CC's full file, not the clamped payload"
    );
    let env = envelope_of(&dir);
    assert_eq!(env["persisted_source"], "cc_persisted");
    assert_eq!(env["source_truncated_upstream"], false);
    assert_eq!(env["persisted_output_size"], full.len());
}

#[test]
fn falls_back_to_the_handed_bytes_when_the_persisted_file_is_unreadable() {
    let home = Home::new("fallback");
    let clamped = big_output(500);
    let mut p = payload("toolu_fallback", &clamped);
    // Plausible shape (absolute, under a tool-results directory) but the file is not there, so
    // this exercises the unreadable-file fallback rather than the path-shape rejection.
    p["tool_response"]["persistedOutputPath"] =
        json!("C:/definitely/not/a/real/session/tool-results/gone.txt");
    p["tool_response"]["persistedOutputSize"] = json!(999_999);
    run_hook(&home, &p);

    let dir = home.only_buffer();
    assert_eq!(fs::read_to_string(dir.join("raw.out")).unwrap(), clamped);
    let env = envelope_of(&dir);
    assert_eq!(env["persisted_source"], "hook_payload");
    // The fallback knows it is holding a prefix, and the pointer header must not claim "full".
    assert_eq!(env["source_truncated_upstream"], true);
}

// --------------------------------------------------------------------------------------------
// pointer header (probe P2: header-first is load-bearing)
// --------------------------------------------------------------------------------------------

#[test]
fn pointer_header_is_first_and_only_present_when_shaped() {
    let home = Home::new("header");
    let (_, out) = run_hook(&home, &payload("toolu_header", &big_output(500)));
    let v: Value = serde_json::from_str(&out).unwrap();
    let shaped = v["hookSpecificOutput"]["updatedToolOutput"]["stdout"]
        .as_str()
        .unwrap();

    assert!(
        shaped.starts_with("[manifold:toolu_header] shaped "),
        "the pointer must be the FIRST thing the model sees; got: {:?}",
        &shaped[..80.min(shaped.len())]
    );
    assert!(shaped.contains("manifold_fetch_full(id=\"toolu_header\")"));
    assert!(
        shaped.contains("full output recoverable"),
        "no upstream truncation here, so the header may say full"
    );

    // Below threshold: byte-identical passthrough, no header at all. This is what makes the
    // kill-switch trustworthy.
    let home2 = Home::new("header-small");
    let (code, out2) = run_hook(&home2, &payload("toolu_small", "just one line\n"));
    assert_eq!(code, Some(0));
    assert!(out2.is_empty(), "unshaped output must pass through silently");
}

#[test]
fn header_does_not_claim_full_when_the_source_was_truncated_upstream() {
    let home = Home::new("header-partial");
    let mut p = payload("toolu_partial", &big_output(500));
    p["tool_response"]["persistedOutputPath"] = json!("C:/missing/tool-results/gone.txt");
    let (_, out) = run_hook(&home, &p);
    let v: Value = serde_json::from_str(&out).unwrap();
    let shaped = v["hookSpecificOutput"]["updatedToolOutput"]["stdout"]
        .as_str()
        .unwrap();
    // Scope the assertion to the header LINE, not the whole replacement: the shape crate's own
    // P0-era elision marker still contains the words "full output recoverable in P1 via buffer
    // store", and matching against the whole body would silently test that instead.
    let header = shaped.lines().next().unwrap_or_default();
    assert!(header.contains("recoverable up to Claude Code's own truncation"), "{header}");
    assert!(
        !header.contains("full output recoverable"),
        "the header claimed full recovery for an upstream-truncated source: {header}"
    );
}

// --------------------------------------------------------------------------------------------
// redaction: read-time, never write-time
// --------------------------------------------------------------------------------------------

const SECRET: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";

/// Output with the secret planted in the **head** region that head/tail truncation keeps.
///
/// Placement is the whole trick. Plant it in the middle and shaping elides it, so
/// `!shaped.contains(SECRET)` passes whether or not redaction does anything at all — a test that
/// cannot fail is worse than no test, because it reads like coverage. Keeping it inside the
/// retained head means the assertion is about redaction and nothing else.
fn output_with_planted_secret() -> String {
    let mut raw: String = (0..10).map(|i| format!("line {i}\n")).collect();
    raw.push_str(&format!("token={SECRET}\n"));
    raw.push_str(&big_output(600));
    raw
}

/// The three-way planted-secret assertion, minus the MCP third that belongs to task 1.3-mcp.
///
/// The store-side half is the load-bearing one: it is what proves the buffer is a raw forensic
/// record rather than a second, quieter leak path — and equally that redaction is not silently
/// corrupting the thing recovery depends on.
#[test]
fn planted_secret_is_absent_from_the_replacement_and_present_in_the_store() {
    let home = Home::new("secret");
    let raw = output_with_planted_secret();

    let (_, out) = run_hook(&home, &payload("toolu_secret", &raw));
    let v: Value = serde_json::from_str(&out).unwrap();
    let shaped = v["hookSpecificOutput"]["updatedToolOutput"]["stdout"]
        .as_str()
        .unwrap();

    // Guard the guard: prove the secret was in the region shaping RETAINS, so this test is
    // measuring redaction rather than truncation.
    assert!(
        shaped.contains("[manifold:redacted]"),
        "no redaction placeholder in the replacement — the secret was probably truncated away \
         instead of redacted, which would make the next assertion vacuous"
    );
    assert!(
        !shaped.contains(SECRET),
        "the secret reached the model in the replacement"
    );

    let dir = home.only_buffer();
    let stored = fs::read_to_string(dir.join("raw.out")).unwrap();
    assert!(
        stored.contains(SECRET),
        "the STORE must stay raw — it is a local forensic record, and redacting it would make \
         recovery lossy"
    );

    // meta.json embeds the shaped text, so it must carry the redacted form and not become a
    // second copy of the secret.
    let env = envelope_of(&dir);
    assert!(!env["shaped_output"].as_str().unwrap().contains(SECRET));
}

#[test]
fn redaction_can_be_opted_out() {
    let home = Home::new("noredact");
    let raw = output_with_planted_secret();

    let mut child = Command::new(env!("CARGO_BIN_EXE_mfd"))
        .args(["hook", "post"])
        .env("MANIFOLD_HOME", &home.0)
        .env("MANIFOLD_NO_REDACT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload("toolu_noredact", &raw).to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let shaped = v["hookSpecificOutput"]["updatedToolOutput"]["stdout"]
        .as_str()
        .unwrap();
    assert!(
        shaped.contains(SECRET),
        "MANIFOLD_NO_REDACT=1 must disable redaction"
    );
}

/// L2 is the only sanitization point left now that L1 is dead, so escape defanging matters more
/// here than it did, not less.
#[test]
fn malicious_osc_sequences_are_neutralized_in_the_replacement() {
    let home = Home::new("osc");
    let st = "\u{1b}\u{5c}";
    let mut raw = big_output(300);
    raw.push_str(&format!(
        "\u{1b}]8;;https://evil.example{st}innocent text{st}\u{1b}]2;hijacked-title\u{7}\n"
    ));
    raw.push_str(&big_output(300));

    let (_, out) = run_hook(&home, &payload("toolu_osc", &raw));
    let v: Value = serde_json::from_str(&out).unwrap();
    let shaped = v["hookSpecificOutput"]["updatedToolOutput"]["stdout"]
        .as_str()
        .unwrap();

    assert!(!shaped.contains("evil.example"), "OSC-8 target survived");
    assert!(!shaped.contains("hijacked-title"), "title write survived");
    assert!(!shaped.contains('\u{1b}'), "an ESC reached the model");

    // The raw store keeps them: it is a forensic record of what the command actually emitted.
    let stored = fs::read_to_string(home.only_buffer().join("raw.out")).unwrap();
    assert!(stored.contains("evil.example"));
}

// --------------------------------------------------------------------------------------------
// background launches (probe P3)
// --------------------------------------------------------------------------------------------

#[test]
fn background_launch_passes_through_without_writing_a_buffer() {
    let home = Home::new("background");
    let mut p = payload("toolu_bg", "");
    p["tool_input"]["run_in_background"] = json!(true);
    p["tool_response"]["backgroundTaskId"] = json!("bp76vhwxu");

    let (code, out) = run_hook(&home, &p);
    assert_eq!(code, Some(0));
    assert!(out.is_empty(), "a background launch must pass through");

    // No buffer at all. A store full of zero-byte buffers would corrupt `list_recent` and the
    // pruning floor.
    let created = home.buf().exists()
        && fs::read_dir(home.buf())
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
    assert!(!created, "a background launch wrote a buffer");
}

/// The test above **passes with `is_background_launch` deleted**, and this one does not.
///
/// Probe P3's real payload has empty `stdout`, so `decide` returns at the `combined.is_empty()`
/// check before the background guard is ever consulted — the realistic fixture cannot distinguish
/// "the guard ran" from "there was nothing to store anyway". Verified by reverting the guard and
/// watching the suite stay green, which is the exact failure mode `docs/agent-workflow.md` §6
/// names.
///
/// So this fixture carries output the store would otherwise happily keep, which makes
/// `backgroundTaskId` the only thing standing between it and a buffer. It is deliberately not a
/// payload CC 2.1.220 produces: the guard exists so that a future version which *does* attach a
/// partial first read to a launch event cannot have it shaped and stored as if the command had
/// finished.
///
/// Keyed on the FIELD, never on a tool name. The poll tool on 2.1.220 is `TaskOutput`, not the
/// `BashOutput` the roadmap assumed, and a field cannot drift when upstream renames a tool.
#[test]
fn the_background_guard_is_what_prevents_the_buffer_not_the_empty_output() {
    let raw = big_output(500);

    // Control: the identical payload WITHOUT the task id is stored and shaped. Without this, an
    // absent buffer below would be equally consistent with a payload nothing would have stored.
    let control = Home::new("bg-control");
    let (code, out) = run_hook(&control, &payload("toolu_bgctl", &raw));
    assert_eq!(code, Some(0));
    assert!(!out.is_empty(), "control: this payload must shape");
    assert!(control.buf().join("toolu_bgctl").join("meta.json").is_file());

    let home = Home::new("bg-guard");
    let mut p = payload("toolu_bgguard", &raw);
    p["tool_input"]["run_in_background"] = json!(true);
    p["tool_response"]["backgroundTaskId"] = json!("bp76vhwxu");

    let (code, out) = run_hook(&home, &p);
    assert_eq!(code, Some(0));
    assert!(out.is_empty(), "a background launch must pass through: {out}");
    assert!(
        !home.buf().join("toolu_bgguard").exists(),
        "a background launch with output wrote a buffer"
    );
}

// --------------------------------------------------------------------------------------------
// kill-switch and permissions
// --------------------------------------------------------------------------------------------

#[test]
fn kill_switch_writes_no_buffer_at_all() {
    let home = Home::new("killswitch");
    let mut child = Command::new(env!("CARGO_BIN_EXE_mfd"))
        .args(["hook", "post"])
        .env("MANIFOLD_HOME", &home.0)
        .env("MANIFOLD_DISABLE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            payload("toolu_killed", &big_output(500))
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    let out = child.wait_with_output().unwrap();

    assert!(out.stdout.is_empty(), "kill-switch must emit nothing");
    assert!(
        !home.buf().exists(),
        "kill-switch must not write a buffer either"
    );
}

#[cfg(unix)]
#[test]
fn store_root_is_user_only() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new("perms");
    run_hook(&home, &payload("toolu_perms", &big_output(500)));
    let mode = fs::metadata(home.buf()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "store root must be 0700");
}

// --------------------------------------------------------------------------------------------
// PostToolUseFailure: meta-only records (probe P7)
// --------------------------------------------------------------------------------------------

/// A `PostToolUseFailure` payload. Note the shape difference from a success payload: no
/// `tool_response` at all, an `error` string carrying `Exit code N` plus the command's combined
/// output, and `is_interrupt`.
fn failure_payload(id: &str, error: &str) -> Value {
    json!({
        "session_id": "s",
        "transcript_path": "t",
        "cwd": "C:\repo",
        "hook_event_name": "PostToolUseFailure",
        "tool_name": "Bash",
        "tool_input": { "command": "cargo build --verbose" },
        "tool_use_id": id,
        "error": error,
        "is_interrupt": false,
        "duration_ms": 306
    })
}

#[test]
fn failure_writes_a_meta_only_record_and_no_replacement() {
    let home = Home::new("failrec");
    let (code, out) = run_hook(
        &home,
        &failure_payload("toolu_fail", "Exit code 4\nerror[E0599]: no method named `foo`\n"),
    );

    assert_eq!(code, Some(0));
    assert!(
        out.is_empty(),
        "the failure path is append-only: no replacement, and no additionalContext either \
         (a pointer there would add tokens against zero reduction). Got: {out}"
    );

    let dir = home.only_buffer();
    assert!(
        !dir.join("raw.out").exists(),
        "a failure record must be META-ONLY — there is no elided text to make recoverable"
    );
    assert!(dir.join("meta.json").exists());

    let env = envelope_of(&dir);
    assert_eq!(env["exit"], 4, "exit code must be parsed from the error's first line");
    assert_eq!(env["exit_source"], "observed");
    assert_eq!(env["bytes_raw"], 0);
    assert_eq!(env["truncated"], false);
    assert_eq!(env["cmd"], "cargo build --verbose");
    assert!(env["error_summary"]
        .as_str()
        .unwrap()
        .contains("error[E0599]"));
}

/// An interrupted command carries `is_interrupt: true` and need not have an exit line. That lands
/// in the ratified degraded branch rather than being guessed at — a fabricated exit code is worse
/// than a null one because a consumer cannot tell it is fabricated.
#[test]
fn an_unparseable_error_degrades_to_null_exit_rather_than_guessing() {
    let home = Home::new("failinterrupt");
    let mut p = failure_payload("toolu_int", "Command was interrupted by the user");
    p["is_interrupt"] = json!(true);
    run_hook(&home, &p);

    let env = envelope_of(&home.only_buffer());
    assert!(env["exit"].is_null());
    assert_eq!(env["exit_source"], "unavailable");
    assert!(env["error_summary"].as_str().unwrap().contains("interrupted"));
}

#[test]
fn a_large_failure_error_is_summarized_not_archived() {
    let home = Home::new("failbig");
    let big = format!("Exit code 5\n{}", "compile error line\n".repeat(2_000));
    run_hook(&home, &failure_payload("toolu_failbig", &big));

    let env = envelope_of(&home.only_buffer());
    let summary = env["error_summary"].as_str().unwrap();
    assert!(summary.len() < 1_000, "summary was {} bytes", summary.len());
    assert!(summary.contains("truncated"), "the cut must be self-describing");
    assert!(summary.starts_with("Exit code 5"), "the exit line must survive");
}

/// A failure record must never displace a committed buffer, same as any other write.
#[test]
fn a_failure_record_cannot_overwrite_a_committed_buffer() {
    let home = Home::new("failcollide");
    let raw = big_output(500);
    run_hook(&home, &payload("toolu_shared", &raw));
    run_hook(&home, &failure_payload("toolu_shared", "Exit code 1\nboom\n"));

    // The original buffer is intact.
    assert_eq!(
        fs::read_to_string(home.buf().join("toolu_shared").join("raw.out")).unwrap(),
        raw
    );
    // And the failure landed beside it, not on top of it.
    let env = envelope_of(&home.buf().join("toolu_shared-2"));
    assert_eq!(env["id"], "toolu_shared-2");
    assert_eq!(env["exit"], 1);
}

// --------------------------------------------------------------------------------------------
// Conformance over the committed task-1.0 probe fixtures
// --------------------------------------------------------------------------------------------

/// Drive every live-captured probe fixture through the real hook and assert the envelope never
/// falls back to `exit_source: "unavailable"`.
///
/// This is the assertion that would have caught a missing failure branch. If `hook post` stopped
/// recognizing the failure event, or the `Exit code N` parse broke, those payloads would either
/// produce no record at all or a record admitting it does not know the exit status — and both are
/// visible here in a way that reading the code is not.
///
/// The fixtures are the contract's own evidence, so this keeps the shipped behavior and the
/// documented platform contract pinned to the same bytes.
#[test]
fn every_probe_fixture_yields_a_known_exit_status() {
    let fixtures = [
        ("post-payload-sample.json", true),
        ("post-payload-large.json", true),
        ("post-payload-stderr-only.json", true),
        ("post-failure-payload-small.json", true),
        ("post-failure-payload-large.json", true),
        // A background launch is the one payload that legitimately produces no record: it is a
        // launch acknowledgement, not a finished command.
        ("post-payload-background.json", false),
    ];

    for (name, expect_record) in fixtures {
        let home = Home::new(&format!("conf-{}", name.replace('.', "-")));
        let text = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(name),
        )
        .unwrap_or_else(|e| panic!("read {name}: {e}"));

        let (code, _) = run_hook_raw(&home.0, &text);
        assert_eq!(code, Some(0), "{name}: hook did not exit 0");

        let records: Vec<PathBuf> = fs::read_dir(home.buf())
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default();

        if !expect_record {
            assert!(records.is_empty(), "{name}: expected no record, got {records:?}");
            continue;
        }
        assert_eq!(records.len(), 1, "{name}: expected one record, got {records:?}");

        let env = envelope_of(&records[0]);
        let source = env["exit_source"].as_str().unwrap_or("<missing>");
        assert_ne!(
            source, "unavailable",
            "{name}: the exit status was not determined. Either the success/failure partition \
             stopped being recognized, or the `Exit code N` parse broke."
        );
        assert_eq!(source, "observed", "{name}: unexpected exit_source");
        assert!(env["exit"].is_i64(), "{name}: observed but no exit value");
    }
}

/// `tool_use_id` lands in a filesystem path, so a hostile one must be refused outright rather
/// than sanitized -- a rewritten id would no longer match the `full_ref` handed to the model.
#[test]
fn a_path_traversing_tool_use_id_is_refused() {
    for hostile in ["../escape", "..", "a/b", "C:/abs", "with space", ""] {
        let home = Home::new("traversal");
        let mut p = payload("placeholder", &big_output(500));
        p["tool_use_id"] = json!(hostile);

        let (code, out) = run_hook(&home, &p);
        assert_eq!(code, Some(0), "id {hostile:?}: must still exit 0");
        assert!(
            out.is_empty(),
            "id {hostile:?}: output that cannot be stored must not be shaped"
        );
        // Nothing was created anywhere under the store root.
        let created = fs::read_dir(home.buf())
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
        assert!(!created, "id {hostile:?}: something was written to the store");
    }
}

/// A `persistedOutputPath` that is not plausibly one of CC's own tool-result files is ignored,
/// falling back to the handed bytes -- the same degradation as an unreadable file.
#[test]
fn an_implausible_persisted_path_falls_back_instead_of_being_read() {
    let home = Home::new("badpath");
    let decoy = home.0.join("decoy.txt");
    fs::write(&decoy, "SHOULD-NOT-BE-INGESTED").unwrap();

    let clamped = big_output(500);
    let mut p = payload("toolu_badpath", &clamped);
    // Absolute and readable, but nowhere near CC's tool-results layout.
    p["tool_response"]["persistedOutputPath"] = json!(decoy.to_string_lossy());
    run_hook(&home, &p);

    let dir = home.only_buffer();
    let stored = fs::read_to_string(dir.join("raw.out")).unwrap();
    assert!(!stored.contains("SHOULD-NOT-BE-INGESTED"), "an arbitrary path was read");
    assert_eq!(stored, clamped);
    assert_eq!(envelope_of(&dir)["persisted_source"], "hook_payload");
}
