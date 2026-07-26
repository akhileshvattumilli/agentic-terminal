//! `mfd hook pre` — the PreToolUse entry point (task 0.4, the L1 rewrite).
//!
//! Reads a PreToolUse payload, classifies `tool_input.command`, and for a shapeable leaf
//! command emits the hook response that swaps the command for an `mfd exec` invocation.
//!
//! Fail-open discipline: every step that can fail returns `None`, which means "emit nothing,
//! exit 0" — Claude Code then runs the ORIGINAL command untouched. A rewrite is only emitted
//! when tokenizing, classifying, resolving the `mfd` path, and formatting all succeeded.

use crate::hook::classify::{classify, Decision};
use serde_json::{json, Value};

/// Decide what (if anything) to print on stdout for a PreToolUse payload.
///
/// `None` = passthrough (print nothing). `Some(json)` = the complete response document; it is
/// written in a single `write_all` so a partial rewrite can never reach Claude Code.
pub fn decide(payload: &Value) -> Option<String> {
    // Only Bash tool calls are ours. Anything else — including a payload shape we do not
    // recognise — is passthrough.
    if payload.get("tool_name")?.as_str()? != "Bash" {
        return None;
    }
    let tool_input = payload.get("tool_input")?.as_object()?;
    let command = tool_input.get("command")?.as_str()?;

    let (env, argv) = match classify(command) {
        Decision::Passthrough { .. } => return None,
        Decision::Rewrite { env, argv } => (env, argv),
    };
    if argv.is_empty() {
        return None; // classify never does this; belt-and-braces.
    }

    let rewritten = mfd_exec_command(&mfd_path()?, &env, &argv);

    // Carry the rest of `tool_input` (e.g. `description`) forward unchanged and replace only
    // `command`, so the rewrite cannot drop a field Claude Code relies on.
    let mut updated = tool_input.clone();
    updated.insert("command".to_string(), Value::String(rewritten));

    Some(
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "updatedInput": Value::Object(updated),
            }
        })
        .to_string(),
    )
}

/// Absolute path to this binary, with backslashes converted to forward slashes.
///
/// Forward slashes are mandatory, not cosmetic: `bench/overhead/early-findings.md` records that
/// CC 2.1.220 on Windows runs every command through `/usr/bin/bash -c`, and bash eats the
/// backslashes in `C:\Users\...`, turning it into `C:Users...`.
fn mfd_path() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.to_str()?.replace('\\', "/"))
}

/// Build the command string bash must run to reproduce exactly this env + argv:
/// `<mfd> exec --env 'K=V' … -- 'argv0' 'argv1' …`
///
/// Every substituted value is single-quote escaped, so bash performs no expansion of any kind on
/// it — which is the whole point, since the classifier only ever hands us tokens whose literal
/// text is already the final argv.
pub fn mfd_exec_command(mfd: &str, env: &[(String, String)], argv: &[String]) -> String {
    let mut s = sq(mfd);
    s.push_str(" exec");
    for (k, v) in env {
        s.push_str(" --env ");
        s.push_str(&sq(&format!("{k}={v}")));
    }
    s.push_str(" --");
    for a in argv {
        s.push(' ');
        s.push_str(&sq(a));
    }
    s
}

/// Single-quote a string for bash: wrap in `'…'`; an internal `'` becomes `'\''`.
fn sq(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}
