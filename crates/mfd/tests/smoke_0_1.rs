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
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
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
    assert!(
        stdout.is_empty(),
        "kill-switch must emit nothing (no changes)"
    );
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

// The 0.1 version of this file had one test asserting that a valid `npm install` payload emitted
// nothing, because `hook pre` was a stub. Task 0.4 makes `npm install` fixture LEAF-a1 — a rewrite —
// so that assertion is now in direct conflict with the 0.2 contract and had to change. The kill-
// switch and fail-open fixtures above are untouched: those are the safety contract.

/// Regression for the live 0.4 finding: bash resolves a bare `npm` on Windows, `CreateProcess`
/// does not, so without the PATHEXT fallback the rewrite of fixture LEAF-a1 turns a working
/// `npm install` into exit 127. Skips if the shim isn't installed on this machine.
#[cfg(windows)]
#[test]
fn exec_resolves_windows_pathext_shims() {
    let probe = mfd().args(["exec", "--", "npm.cmd", "--version"]).output();
    if !probe.is_ok_and(|o| o.status.success()) {
        eprintln!("SKIP exec_resolves_windows_pathext_shims: npm.cmd not installed");
        return;
    }
    let out = mfd()
        .args(["exec", "--", "npm", "--version"])
        .output()
        .expect("run");
    assert!(
        out.status.success(),
        "bare `npm` must resolve via PATHEXT: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn exec_missing_program_is_127() {
    let out = mfd()
        .args(["exec", "--", "mfd-no-such-program-xyz"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(127));
}

#[test]
fn hook_pre_passthrough_emits_nothing() {
    let payload = r#"{"tool_name":"Bash","tool_input":{"command":"cd /tmp/foo"}}"#;
    let (code, stdout) = run_hook_pre(payload, &[]);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty(), "passthrough must not modify anything");
}

#[test]
fn hook_pre_ignores_non_bash_tools() {
    let payload = r#"{"tool_name":"Read","tool_input":{"file_path":"npm install"}}"#;
    let (code, stdout) = run_hook_pre(payload, &[]);
    assert_eq!(code, Some(0));
    assert!(stdout.is_empty(), "only Bash tool calls are ours");
}

#[test]
fn hook_pre_rewrites_a_leaf_command() {
    let (code, stdout) = run_hook_pre(VALID_PAYLOAD, &[]);
    assert_eq!(code, Some(0));
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("response is JSON");
    let out = &v["hookSpecificOutput"];
    assert_eq!(out["hookEventName"], "PreToolUse");
    let rewritten = out["updatedInput"]["command"]
        .as_str()
        .expect("updatedInput.command");
    assert!(
        rewritten.contains("exec -- 'npm' 'install'"),
        "unexpected rewrite: {rewritten}"
    );
    assert!(
        rewritten.contains('/') && !rewritten.contains('\\'),
        "the mfd path must use forward slashes (bash eats backslashes): {rewritten}"
    );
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
