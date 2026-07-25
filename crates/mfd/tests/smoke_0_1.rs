//! Task 0.1 acceptance tests: kill-switch, fail-open (3 fixtures), --version,
//! exec passthrough, shape identity.

use std::io::Write;
use std::process::{Command, Stdio};

fn mfd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mfd"))
}

/// Run `mfd hook pre` with the given stdin and env, return (exit_code, stdout).
fn run_hook_pre(stdin: &str, envs: &[(&str, &str)]) -> (Option<i32>, String) {
    let mut cmd = mfd();
    cmd.args(["hook", "pre"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn mfd");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
}

const VALID_PAYLOAD: &str =
    r#"{"tool_name":"Bash","tool_input":{"command":"npm install"},"cwd":"C:\\repo"}"#;

#[test]
fn version_runs() {
    let out = mfd().arg("--version").output().expect("run");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("mfd "));
}

#[test]
fn kill_switch_is_verbatim_noop() {
    let (code, stdout) = run_hook_pre(VALID_PAYLOAD, &[("MANIFOLD_DISABLE", "1")]);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty(), "kill-switch must emit nothing (no changes)");
}

#[test]
fn fail_open_fixture_1_malformed_json() {
    let (code, stdout) = run_hook_pre("{this is not json", &[]);
    assert_eq!(code, Some(0), "handled error must exit 0");
    assert!(stdout.is_empty(), "handled error must emit nothing");
}

#[test]
fn fail_open_fixture_2_forced_internal_error() {
    let (code, stdout) = run_hook_pre(VALID_PAYLOAD, &[("MFD_TEST_ERROR", "1")]);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty());
}

#[test]
fn fail_open_fixture_3_panic_is_nonblocking() {
    // A crash must never exit 2 (2 = blocking error in Claude Code's hook
    // contract). Any other non-zero exit is a non-blocking error: CC proceeds
    // with the ORIGINAL input — fail-open at the harness level.
    let (code, stdout) = run_hook_pre(VALID_PAYLOAD, &[("MFD_TEST_PANIC", "1")]);
    assert_ne!(code, Some(0), "panic should not report success");
    assert_ne!(code, Some(2), "panic must never be a blocking error");
    assert!(
        serde_json::from_str::<serde_json::Value>(&stdout).is_err(),
        "no valid JSON may reach Claude Code from a crashed hook"
    );
}

#[test]
fn hook_stub_passes_through_valid_payload() {
    let (code, stdout) = run_hook_pre(VALID_PAYLOAD, &[]);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty(), "0.1 stub must not modify anything");
}

#[test]
fn exec_passthrough_propagates_exit_code() {
    #[cfg(windows)]
    let status = mfd().args(["exec", "--", "cmd", "/c", "exit 3"]).status();
    #[cfg(not(windows))]
    let status = mfd().args(["exec", "--", "sh", "-c", "exit 3"]).status();
    assert_eq!(status.expect("run").code(), Some(3));
}

#[test]
fn shape_is_byte_identical() {
    let input = "with \x1b[31mansi\x1b[0m and \r progress\r\n";
    let mut child = mfd()
        .arg("shape")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().expect("wait");
    assert!(out.status.success());
    assert_eq!(out.stdout, input.as_bytes(), "P0 shape must be identity");
}
