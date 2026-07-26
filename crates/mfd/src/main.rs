//! `mfd` — Manifold's single user-facing binary (P0 spike, tasks 0.1 + 0.4).
//!
//! Subcommands: `exec` (pipe-spawn passthrough, `--env K=V` per-command scoping),
//! `shape` (the composed 1.4a-e pipeline), `detect` (the 1.4e error classifier, line numbers only),
//! `hook pre` (classify + L1 rewrite) / `hook post` (L2 store + shape + pointer), `--version`.
//!
//! Safety contract (the reason this file exists before anything clever):
//! - Kill-switch: `MANIFOLD_DISABLE=1` → the hook never modifies anything.
//! - Fail-open: any handled error → empty stdout + exit 0 (no changes).
//!   Any crash/abort → non-zero exit ≠ 2, which Claude Code treats as a
//!   non-blocking hook error and proceeds with the original input untouched.

use mfd::{hook, init};
use std::env;
use std::io::{self, Read, Write};
use std::process::{exit, Command};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => println!("mfd {}", env!("CARGO_PKG_VERSION")),
        Some("exec") => cmd_exec(&args[1..]),
        Some("shape") => cmd_shape(),
        Some("detect") => cmd_detect(),
        Some("hook") => cmd_hook(args.get(1).map(String::as_str)),
        Some("init") => cmd_setup(init::init(&current_exe())),
        Some("uninstall") => cmd_setup(init::uninstall()),
        // Test-only argv oracle: prints each remaining arg on its own line. Used by
        // `tests/rewrite_quoting.rs` to prove bash reconstructs argv byte-for-byte from the
        // string `hook pre` emits. Undocumented in the usage line on purpose.
        Some("__echo-argv") => {
            let mut out = String::new();
            for a in &args[1..] {
                out.push_str(a);
                out.push('\n');
            }
            print!("{out}");
        }
        _ => {
            eprintln!("usage: mfd <init | uninstall | exec [--env K=V]… -- <cmd> [args…] | shape | detect | hook <pre|post> | --version>");
            exit(2);
        }
    }
}

/// Print an `init`/`uninstall` report, or the reason it could not be produced.
///
/// Exit 1 rather than 2 on failure: 2 is this binary's usage error, and a registration that could
/// not be written is not one. Neither of these subcommands is ever run as a hook, so the
/// hook-specific "never a non-zero exit" discipline does not apply — a user typing `mfd init`
/// needs to know it failed.
fn cmd_setup(result: std::io::Result<init::Report>) {
    match result {
        Ok(report) => {
            for line in report.lines {
                println!("{line}");
            }
        }
        Err(e) => {
            eprintln!("mfd: {e}");
            exit(1);
        }
    }
}

/// The path of the running binary, for the hook `command` string it registers.
///
/// Falls back to the bare name, which resolves against PATH. A registration that depends on PATH
/// is worse than an absolute one -- it breaks if the user's shell PATH differs from the one Claude
/// Code hands `bash -c` -- but it is better than refusing to install.
fn current_exe() -> std::path::PathBuf {
    env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("mfd"))
}

/// Spawn the given command with inherited stdio and propagate its exit code.
/// P0 stub: pure passthrough — no capture, no shaping, no envelope (that's 1.3).
///
/// `--env K=V` (repeatable) sets a variable on the CHILD's environment only. That is what makes
/// the rewrite of `FOO=bar npm test` faithful to bash's per-command prefix scoping: fixture
/// `W2-b2`'s oracle requires `FOO` NOT to leak into the persistent shell.
fn cmd_exec(rest: &[String]) {
    let mut envs: Vec<(&str, &str)> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--env" => {
                let Some(pair) = rest.get(i + 1) else {
                    eprintln!("mfd exec: --env needs a K=V argument");
                    exit(2);
                };
                let Some(kv) = pair.split_once('=') else {
                    eprintln!("mfd exec: --env expects K=V, got {pair}");
                    exit(2);
                };
                envs.push(kv);
                i += 2;
            }
            "--" => {
                i += 1;
                break;
            }
            _ => break,
        }
    }

    // Counterpart to MFD_HOOK_LOG: proves WHICH process actually ran, independently of what the
    // transcript's tool_use says. W7's pass criterion needs exactly this — the transcript only
    // records the pre-hook command, so without a trace from the child side there is no evidence
    // the rewrite took effect. Never allowed to affect the run.
    if let Some(path) = env::var_os("MFD_EXEC_LOG") {
        let line = format!("exec {:?}\n", &rest[i..]);
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
    }

    let Some((program, prog_args)) = rest[i..].split_first() else {
        eprintln!("mfd exec: no command given");
        exit(2);
    };
    let spawn = |prog: &str| {
        let mut cmd = Command::new(prog);
        cmd.args(prog_args);
        for (k, v) in &envs {
            cmd.env(k, v);
        }
        cmd.status()
    };

    let mut err = match spawn(program) {
        Ok(status) => exit(status.code().unwrap_or(1)),
        Err(e) => e,
    };

    // Windows PATHEXT fallback. `CreateProcess` does not append extensions, so a bare `npm`
    // resolves to nothing even though bash runs it fine — which would make the rewrite of
    // fixture LEAF-a1 (`npm install`) FAIL where the original command succeeds. That is a
    // false-positive rewrite, exactly what the fidelity claim forbids, so it is fixed here in
    // `exec` rather than by declining the rewrite. Retrying is safe: nothing ran.
    //
    // Known gap: bash can also execute EXTENSIONLESS shebang scripts (Git's `/c/Program
    // Files/nodejs/npm` is one). Those stay unsupported; `npm.cmd` covers the same tool, and no
    // fixture exercises the extensionless form.
    if cfg!(windows) && err.kind() == std::io::ErrorKind::NotFound && !program.contains('.') {
        let pathext = env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
        for ext in pathext.split(';').filter(|e| !e.is_empty()) {
            match spawn(&format!("{program}{ext}")) {
                Ok(status) => exit(status.code().unwrap_or(1)),
                Err(e) => err = e,
            }
        }
    }

    eprintln!("mfd exec: failed to spawn {program}: {err}");
    exit(127);
}

/// stdin → the composed 1.4a-e pipeline → stdout.
///
/// Runs under [`shape::ShapeProfile::Generic`], and must: this entry point is a pipe with no
/// `tool_input` behind it, so there is no command to classify. Deny-by-default carries over —
/// an unprofiled caller gets the most conservative thresholds rather than a guess. `hook post` is
/// the path that has a command and routes a real profile through.
///
/// No pointer header is emitted here. The header advertises a buffer id from the store, and
/// `mfd shape` writes no buffer; a pointer to nothing is worse than none.
fn cmd_shape() {
    let mut raw = Vec::new();
    if io::stdin().read_to_end(&mut raw).is_err() {
        exit(1);
    }
    let opts = shape::ShapeOpts::for_profile(shape::ShapeProfile::Generic);
    let shaped = shape::shape(&raw, &opts);
    if io::stdout().write_all(&shaped.output).is_err() {
        exit(1);
    }
}

/// stdin → the 1-based line numbers the 1.4e detector flags, one per line, on stdout.
///
/// # Why this subcommand exists
///
/// `bench/injected-errors/harness.mjs` needs the same error/failure classification the shaping
/// pipeline uses, and it is a Node script. Until now it carried a **hand-written JS port** of
/// `detector.rs`'s sixteen rules — 165 lines duplicating logic that is already hard to get right,
/// kept honest only by a numeric drift guard (both sides' flagged-line counts recorded in
/// `bench/injected-errors/results-1.4e.md`, diffable via `--dump-flagged`). That guard detected
/// drift; it did not prevent it, and every rule change had to be made twice.
///
/// 1.4e recorded two routes to one implementation and could take neither: an `mfd detect`
/// subcommand meant editing `crates/mfd`, and a shared pattern table meant adding `regex` to
/// `crates/shape`'s frozen 1.3f manifest. 1.6 owns the composed path and `crates/mfd`, so it takes
/// the first — the manifest is untouched, and there is now exactly one detector.
///
/// Line numbering matches the harness's own (`split("\n")` with a trailing empty dropped) so the
/// two are directly comparable: `split_inclusive` yields no empty final element, and
/// `is_error_line` strips the trailing `\r\n` itself.
///
/// Read-only and side-effect free. It classifies; it never shapes, stores or emits a marker.
fn cmd_detect() {
    let mut raw = Vec::new();
    if io::stdin().read_to_end(&mut raw).is_err() {
        exit(1);
    }
    let mut out = String::new();
    for (i, line) in raw.split_inclusive(|&b| b == b'\n').enumerate() {
        if shape::stages::detector::is_error_line(line) {
            out.push_str(&(i + 1).to_string());
            out.push('\n');
        }
    }
    if io::stdout().write_all(out.as_bytes()).is_err() {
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
    let payload: serde_json::Value = serde_json::from_str(&buf)?;

    match which {
        Some("pre") => {
            // `None` (passthrough) and a formatting failure are the same observable event:
            // nothing on stdout, exit 0.
            if let Some(response) = hook::pre::decide(&payload) {
                io::stdout().write_all(response.as_bytes())?;
            }
            Ok(())
        }
        Some("post") => {
            if let Some(response) = hook::post::decide(&payload) {
                io::stdout().write_all(response.as_bytes())?;
            }
            Ok(())
        }
        _ => Err("unknown hook (expected `pre` or `post`)".into()),
    }
}

/// Consume stdin so the parent never sees a broken pipe from an early exit.
fn drain_stdin() {
    let mut sink = Vec::new();
    let _ = io::stdin().read_to_end(&mut sink);
}
