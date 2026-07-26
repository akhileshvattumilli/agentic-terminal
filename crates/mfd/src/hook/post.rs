//! `mfd hook post` — the PostToolUse entry point, and the whole of Manifold's L2 surface.
//!
//! # What this hook is, after P0 and the task-1.0 probes
//!
//! Claude Code runs Bash itself. Manifold sees the result only here, as text, and may never alter
//! a command. So the entire product is: persist the raw output somewhere recoverable, hand the
//! model a smaller version, and tell it how to get the rest.
//!
//! # Ordering, which is the safety property
//!
//! ```text
//! Bash? -> background launch? -> STORE RAW -> shape -> redact -> header -> reply
//!            (passthrough,       (fail here =
//!             no buffer)          passthrough,
//!                                 shape nothing)
//! ```
//!
//! Store-before-shape is an invariant, not a sequencing preference. Manifold never removes text
//! it has not first made recoverable, so a store failure must produce byte-identical passthrough
//! rather than "shape anyway and hope".
//!
//! # What CC 2.1.220 does around us (task 1.0, `docs/l2-payload-contract.md`)
//!
//! - `tool_response.stdout` is clamped to 30,000 chars; `stderr` is always empty because CC folds
//!   it into stdout. There is one stream, not two.
//! - Above ~30 KB CC persists the full output itself and hands us `persistedOutputPath`. We copy
//!   that file during the hook window, which is what lets `full_ref` mean "full".
//! - This event is **success-only**: a non-zero exit fires `PostToolUseFailure` instead, which is
//!   append-only and out of scope here. So a payload arriving at all means the command exited 0.
//! - Our replacement is itself re-processed: above the threshold the model sees a
//!   `<persisted-output>` wrapper containing only the first ~2 KB of what we return. That is why
//!   the pointer goes in a **header** and never a footer — a footer is the part that gets eaten.
//!
//! # Fail-open discipline
//!
//! Anything about the payload we do not recognize is passthrough (`None`), never a guess. The
//! kill-switch and top-level parse-error handling live in `main.rs`.

use protocol::envelope::{ExitSource, ENVELOPE_VERSION};
use protocol::{redact, Envelope};
use serde_json::{json, Value};

use super::store::{self, PendingBuffer};

/// Decide what (if anything) to print on stdout for a PostToolUse payload.
///
/// `None` = passthrough (print nothing, original tool output stands).
/// `Some(json)` = the complete response document, written in one `write_all`.
pub fn decide(payload: &Value) -> Option<String> {
    if payload.get("tool_name")?.as_str()? != "Bash" {
        return None;
    }
    let response = payload.get("tool_response")?.as_object()?;
    let response_value = Value::Object(response.clone());

    // Probe P3: a background launch fires immediately with empty output and a task id. Pass it
    // through WITHOUT writing a buffer — zero-byte buffers would corrupt `list_recent` and the
    // pruning floor.
    if store::is_background_launch(&response_value) {
        return None;
    }

    let stdout = response.get("stdout").and_then(Value::as_str)?;
    // `stderr` is empty on every payload observed on 2.1.220, but read it rather than assume: if
    // a future CC separates the streams again, this concatenation keeps the buffer complete
    // instead of silently dropping half the output.
    let stderr = response.get("stderr").and_then(Value::as_str).unwrap_or("");
    let combined = if stderr.is_empty() {
        stdout.to_string()
    } else {
        format!("{stdout}{stderr}")
    };

    // Nothing to store and nothing to shape; an empty buffer would cost a directory and buy
    // nothing.
    if combined.is_empty() {
        return None;
    }

    // STORE BEFORE SHAPE. A failure here means passthrough: no shaping, no header, no buffer.
    let pending = store::store_raw(payload, &response_value, &combined).ok()?;

    let shaped = shape::shape(combined.as_bytes());
    let shaped_text = String::from_utf8_lossy(&shaped.output);

    // Read-time pass: defang terminal escapes, then redact secrets. Applied to what re-enters the
    // model's context, never to the stored bytes, which stay raw as a local forensic record.
    let replacement_body = redact::read_time_pass(&shaped_text);

    let envelope = build_envelope(payload, &pending, &replacement_body, shaped.truncated);
    // A failed commit leaves an uncommitted directory, which every reader skips by design. The
    // content IS on disk, so this is not a store-before-shape violation — but the buffer is
    // unreachable, so we must not advertise it in a header: passthrough instead.
    store::commit(&pending, &envelope).ok()?;

    // Byte-identical passthrough is the default, and it is what makes the kill-switch
    // trustworthy. When shaping changed nothing there is no header and no replacement.
    if !shaped.truncated {
        return None;
    }

    // One header per tool call, on stdout. `stderr` is left exactly as received: on this CC
    // version it is always empty, and inventing content for it would be a change we cannot
    // justify from the payload.
    let mut updated = response.clone();
    updated.insert(
        "stdout".to_string(),
        Value::String(format!("{}{}", pointer_header(&envelope), replacement_body)),
    );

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

fn build_envelope(
    payload: &Value,
    pending: &PendingBuffer,
    replacement_body: &str,
    truncated: bool,
) -> Envelope {
    Envelope {
        v: ENVELOPE_VERSION,
        id: pending.id.clone(),
        cmd: payload
            .pointer("/tool_input/command")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        cwd: payload
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        // Probe P5: PostToolUse is success-only on this version, so the mere existence of this
        // payload is the exit status. `Implied`, not `Observed` — nothing was read from a field,
        // and a reader is entitled to know the difference.
        exit: Some(0),
        exit_source: ExitSource::Implied,
        duration_ms: payload.get("duration_ms").and_then(Value::as_u64),
        bytes_raw: pending.bytes_raw,
        // The body only: the pointer header is Manifold's own framing, not shaped content, and
        // counting it here would overstate what shaping produced.
        bytes_shaped: replacement_body.len() as u64,
        truncated,
        shaped_output: replacement_body.to_string(),
        full_ref: Envelope::full_ref_for(&pending.id),
        persisted_source: pending.persisted_source,
        persisted_output_size: pending.persisted_output_size,
        source_truncated_upstream: pending.source_truncated_upstream,
        buffer_truncated: pending.buffer_truncated,
    }
}

/// The one-line pointer, emitted only when something was shaped, and always FIRST.
///
/// Header rather than footer is load-bearing, not stylistic: probe P2 showed an oversized
/// replacement reaches the model as a 2 KB head-preview, so a trailing pointer is exactly the
/// part that gets cut — and a pointer the model never sees is worse than none, because the text
/// it referred to is already gone.
///
/// The wording distinguishes the two fidelity cases honestly. When the bytes came from CC's own
/// persisted file the buffer really is the complete output; when they are only what the hook was
/// handed, the header says so and never claims "full".
fn pointer_header(envelope: &Envelope) -> String {
    let scope = if envelope.source_truncated_upstream {
        "recoverable up to Claude Code's own truncation"
    } else {
        "full output recoverable"
    };
    format!(
        "[manifold] shaped {} to {} B - {} - recover: manifold_fetch_full(id=\"{}\")\n",
        thousands(envelope.bytes_raw),
        thousands(envelope.bytes_shaped),
        scope,
        envelope.id
    )
}

/// Group digits with commas. Hand-rolled because pulling a formatting crate into a binary spawned
/// once per Bash command is not a trade worth making for one line of output.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
