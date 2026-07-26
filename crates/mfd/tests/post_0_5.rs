//! Task 0.5 acceptance tests: `mfd hook post` (L2 backstop) and `mfd shape`
//! (same truncation, reachable outside the hook for `measure-tokens.mjs`).

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn mfd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mfd"))
}

/// Run `mfd hook post` with the given stdin, return (exit_code, stdout).
///
/// `MANIFOLD_HOME` points the task-1.3 buffer store at a per-test temp directory. Without it
/// every run of this suite would write real buffers into the developer's own `~/.manifold`,
/// which is both a side effect a test has no business having and a slow leak of junk buffers.
fn run_hook_post(stdin: &[u8]) -> (Option<i32>, Vec<u8>) {
    let home = std::env::temp_dir().join(format!(
        "mfd-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    let mut cmd = mfd();
    cmd.args(["hook", "post"])
        .env("MANIFOLD_HOME", &home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn mfd");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin)
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    (out.status.code(), out.stdout)
}

fn run_shape(stdin: &[u8]) -> Vec<u8> {
    let mut cmd = mfd();
    cmd.arg("shape")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn mfd");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin)
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    assert!(out.status.success());
    out.stdout
}

fn long_stdout_payload(lines: usize) -> String {
    let mut stdout = String::new();
    for i in 0..lines {
        stdout.push_str(&format!("line {i}\\n"));
    }
    // `tool_use_id` is present on every real payload (see tests/contract.rs) and is the buffer
    // store's key. Task 1.3 passes through rather than shaping when it is missing, because output
    // that cannot be stored must not be shaped — so a synthetic payload without one is not a
    // valid stand-in for a real one.
    //
    // `hook_event_name` is required for the same reason since task 1.7: `decide` dispatches
    // positively on the two names it knows and passes through on anything else, an absent field
    // included. Do not remove it here — the fail-open tests below would then all pass on the
    // missing event name rather than on the malformation each one names.
    format!(
        r#"{{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_use_id":"toolu_test_long_stdout","cwd":"C:\\repo","tool_input":{{"command":"cat huge.log"}},"tool_response":{{"stdout":"{stdout}","stderr":"","interrupted":false,"isImage":false,"noOutputExpected":false}}}}"#
    )
}

#[test]
fn hook_post_passthrough_on_the_real_captured_fixture() {
    // tests/fixtures/post-payload-sample.json is a real CC 2.1.220 PostToolUse payload
    // (5-line `git log` output) — well under threshold, so this must be a no-op.
    let fixture = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/post-payload-sample.json"),
    )
    .expect("read fixture");
    let (code, stdout) = run_hook_post(&fixture);
    assert_eq!(code, Some(0));
    assert!(
        stdout.is_empty(),
        "small stdout must pass through untouched"
    );
}

#[test]
fn hook_post_ignores_non_bash_tools() {
    let payload = br#"{"hook_event_name":"PostToolUse","tool_name":"Read","tool_response":{"stdout":"x"}}"#;
    let (code, stdout) = run_hook_post(payload);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty());
}

#[test]
fn hook_post_truncates_a_large_stdout_and_emits_updated_tool_output() {
    let payload = long_stdout_payload(500);
    let original_stdout = serde_json::from_str::<serde_json::Value>(&payload).unwrap()
        ["tool_response"]["stdout"]
        .as_str()
        .unwrap()
        .to_string();
    let (code, stdout) = run_hook_post(payload.as_bytes());
    assert_eq!(code, Some(0));
    let v: serde_json::Value = serde_json::from_slice(&stdout).expect("response is JSON");
    let out = &v["hookSpecificOutput"];
    assert_eq!(out["hookEventName"], "PostToolUse");
    let new_stdout = out["updatedToolOutput"]["stdout"]
        .as_str()
        .expect("updatedToolOutput.stdout");
    assert!(
        new_stdout.len() < original_stdout.len(),
        "must have shrunk: {} -> {}",
        original_stdout.len(),
        new_stdout.len()
    );
    assert!(
        new_stdout.contains("manifold:"),
        "must contain the elision marker"
    );
    // Other fields of tool_response must survive untouched.
    assert_eq!(out["updatedToolOutput"]["interrupted"], false);
}

#[test]
fn hook_post_fail_open_malformed_json() {
    let (code, stdout) = run_hook_post(b"{this is not json");
    assert_eq!(code, Some(0), "handled error must exit 0");
    assert!(stdout.is_empty());
}

#[test]
fn hook_post_fail_open_truncated_json() {
    // Simulates a stdin cut off mid-payload.
    let payload = long_stdout_payload(500);
    let cut = &payload.as_bytes()[..payload.len() / 2];
    let (code, stdout) = run_hook_post(cut);
    assert_eq!(code, Some(0), "truncated stdin must exit 0");
    assert!(stdout.is_empty());
}

#[test]
fn hook_post_fail_open_missing_tool_response() {
    let payload = br#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"echo hi"}}"#;
    let (code, stdout) = run_hook_post(payload);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty());
}

#[test]
fn hook_post_fail_open_wrong_type_tool_response() {
    // `tool_response` as a bare string (not the object schema we captured) must not crash.
    let payload = br#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_response":"just some text"}"#;
    let (code, stdout) = run_hook_post(payload);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty());
}

#[test]
fn hook_post_fail_open_non_string_stdout_field() {
    let payload = br#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_response":{"stdout":12345,"stderr":""}}"#;
    let (code, stdout) = run_hook_post(payload);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty());
}

#[test]
fn shape_reduces_the_docker_build_canonical_fixture() {
    // Acceptance criterion "reduces size >= 1 passthrough": run a real canonical fixture
    // (25 KB of docker build stderr) through the same path `measure-tokens.mjs` uses
    // (`mfd shape`, stdin -> stdout) and show bytes-out < bytes-in.
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../bench/canonical/fixtures/docker-build/raw.stderr.txt");
    let raw = match std::fs::read(&fixture_path) {
        Ok(raw) => raw,
        Err(_) => {
            // Fall back to a generated fixture if the canonical bench tree isn't present
            // (e.g. a partial checkout) rather than failing the whole suite on a path.
            let mut generated = Vec::new();
            for i in 0..500 {
                generated.extend_from_slice(format!("build step {i}\n").as_bytes());
            }
            generated
        }
    };
    assert!(
        raw.len() > 16 * 1024,
        "fixture must be large enough to trigger truncation"
    );
    let shaped = run_shape(&raw);
    assert!(
        shaped.len() < raw.len(),
        "shaped ({} bytes) must be smaller than raw ({} bytes)",
        shaped.len(),
        raw.len()
    );
}
