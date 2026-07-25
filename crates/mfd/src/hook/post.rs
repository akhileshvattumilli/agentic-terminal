//! `mfd hook post` — the PostToolUse entry point (task 0.5, the L2 backstop).
//!
//! L1 (`hook pre`, 0.4) only rewrites Bash commands the classifier recognizes as
//! shapeable; everything else passes through untouched. For those, this hook is the
//! only place output can still be shaped before it reaches the model. It applies the
//! same mechanical head/tail truncation as `mfd shape` (`shape::shape`) — deliberately
//! content-blind; the real pipeline is Phase 1.
//!
//! Payload schema (captured live against CC 2.1.220, `tests/fixtures/post-payload-sample.json`):
//! `tool_response` is an OBJECT — `{ stdout, stderr, interrupted, isImage, noOutputExpected }` —
//! not a single string. `updatedToolOutput` must therefore carry the whole object back with only
//! the text fields replaced, so fields we don't understand (`interrupted`, etc.) survive
//! untouched. Verified live in a scratch project that CC 2.1.220 actually applies
//! `updatedToolOutput` from a PostToolUse hook: a marker prepended to `tool_response.stdout` this
//! way showed up verbatim in the model's final answer.
//!
//! Fail-open discipline: only Bash tool calls are ours; anything about the payload we don't
//! recognize (missing `tool_response`, wrong type, non-string `stdout`/`stderr`) is passthrough
//! (`None`) rather than a guess. The kill-switch and top-level parse-error handling live in
//! `main.rs`, same as `hook pre`.

use serde_json::{json, Map, Value};

/// Decide what (if anything) to print on stdout for a PostToolUse payload.
///
/// `None` = passthrough (print nothing, original tool output stands).
/// `Some(json)` = the complete response document, written in one `write_all`.
pub fn decide(payload: &Value) -> Option<String> {
    if payload.get("tool_name")?.as_str()? != "Bash" {
        return None;
    }
    let response = payload.get("tool_response")?.as_object()?;

    let mut updated = response.clone();
    let mut changed = false;
    for field in ["stdout", "stderr"] {
        if shape_field(&mut updated, field) {
            changed = true;
        }
    }
    if !changed {
        return None;
    }

    Some(
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PostToolUse",
                "updatedToolOutput": Value::Object(updated),
            }
        })
        .to_string(),
    )
}

/// Shape `map[field]` in place if it is a string whose shaped form differs from the original.
/// Returns whether it changed anything. A missing field, or a field that isn't a string, is left
/// alone — not every tool response has both `stdout` and `stderr`.
fn shape_field(map: &mut Map<String, Value>, field: &str) -> bool {
    let Some(text) = map.get(field).and_then(Value::as_str) else {
        return false;
    };
    let shaped = shape::shape(text.as_bytes());
    if !shaped.truncated {
        return false;
    }
    map.insert(
        field.to_string(),
        Value::String(String::from_utf8_lossy(&shaped.output).into_owned()),
    );
    true
}
