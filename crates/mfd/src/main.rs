//! `mfd` — Manifold's single user-facing binary (P0 spike, task 0.1).
//!
//! Subcommands: `exec` (pipe-spawn passthrough), `shape` (identity stub),
//! `hook pre` / `hook post` (Claude Code hook entry points, no-op passthrough
//! until the 0.4 classifier lands), `--version`.
//!
//! Safety contract (the reason this file exists before anything clever):
//! - Kill-switch: `MANIFOLD_DISABLE=1` → the hook never modifies anything.
//! - Fail-open: any handled error → empty stdout + exit 0 (no changes).
//!   Any crash/abort → non-zero exit ≠ 2, which Claude Code treats as a
//!   non-blocking hook error and proceeds with the original input untouched.

use std::env;
use std::io::{self, Read, Write};
use std::process::{exit, Command};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => println!("mfd {}", env!("CARGO_PKG_VERSION")),
        Some("exec") => cmd_exec(&args[1..]),
        Some("shape") => cmd_shape(),
        Some("hook") => cmd_hook(args.get(1).map(String::as_str)),
        _ => {
            eprintln!("usage: mfd <exec -- <cmd> [args…] | shape | hook <pre|post> | --version>");
            exit(2);
        }
    }
}

/// Spawn the given command with inherited stdio and propagate its exit code.
/// P0 stub: pure passthrough — no capture, no shaping, no envelope (that's 1.3).
fn cmd_exec(rest: &[String]) {
    let argv: Vec<&String> = rest.iter().skip_while(|a| a.as_str() == "--").collect();
    let Some((program, prog_args)) = argv.split_first() else {
        eprintln!("mfd exec: no command given");
        exit(2);
    };
    match Command::new(program).args(prog_args).status() {
        Ok(status) => exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("mfd exec: failed to spawn {program}: {e}");
            exit(127);
        }
    }
}

/// stdin → shape() → stdout. Identity until Phase 1.
fn cmd_shape() {
    let mut raw = Vec::new();
    if io::stdin().read_to_end(&mut raw).is_err() {
        exit(1);
    }
    let shaped = shape::shape(&raw);
    if io::stdout().write_all(&shaped.output).is_err() {
        exit(1);
    }
}

/// Claude Code hook entry point (PreToolUse / PostToolUse).
/// Emitting NOTHING on stdout with exit 0 tells Claude Code "no changes".
fn cmd_hook(which: Option<&str>) {
    // Kill-switch FIRST — before parsing, before anything.
    if env::var_os("MANIFOLD_DISABLE").is_some_and(|v| v == "1") {
        drain_stdin();
        return;
    }
    // Debug trace for live hook verification (0.1 acceptance): prove the
    // exec-form registration fires. Never allowed to affect the hook result.
    if let Some(path) = env::var_os("MFD_HOOK_LOG") {
        let line = format!("hook {} fired\n", which.unwrap_or("?"));
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
    }
    // Fail-open: a handled error is a silent no-op. Never partial output.
    if hook_inner(which).is_err() {
        exit(0);
    }
}

fn hook_inner(which: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
    // Test hooks for the 0.1 fail-open fixtures.
    if env::var_os("MFD_TEST_PANIC").is_some_and(|v| v == "1") {
        panic!("forced test panic (fail-open fixture)");
    }
    if env::var_os("MFD_TEST_ERROR").is_some_and(|v| v == "1") {
        return Err("forced test error (fail-open fixture)".into());
    }

    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    let _payload: serde_json::Value = serde_json::from_str(&buf)?;

    match which {
        // 0.1 stub: always pass through. The 0.4 classifier decides rewrites.
        Some("pre") | Some("post") => Ok(()),
        _ => Err("unknown hook (expected `pre` or `post`)".into()),
    }
}

/// Consume stdin so the parent never sees a broken pipe from an early exit.
fn drain_stdin() {
    let mut sink = Vec::new();
    let _ = io::stdin().read_to_end(&mut sink);
}
