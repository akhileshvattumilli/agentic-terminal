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
//! # One budget, one number (task 1.6)
//!
//! Shaping, redaction and the header all spend from the same ~2 KB the model will actually read,
//! and until 1.6 only the first of the three was charged for it. [`shape_within_budget`] is where
//! that is reconciled, and its doc comment is the account of how — read it before changing
//! anything here that touches sizes.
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
use shape::ShapeOpts;

use super::profile::profile_of;
use super::store::{self, PendingBuffer};

/// Decide what (if anything) to print on stdout for a PostToolUse payload.
///
/// `None` = passthrough (print nothing, original tool output stands).
/// `Some(json)` = the complete response document, written in one `write_all`.
pub fn decide(payload: &Value) -> Option<String> {
    if payload.get("tool_name")?.as_str()? != "Bash" {
        return None;
    }
    // The two events partition Bash outcomes (probes P5 + P7), so dispatch on the event rather
    // than trying to infer success from the payload's shape.
    //
    // **Positively, on both names — not "failure, else success".** The exclusion form treated
    // every other value, and an absent field, as `PostToolUse`: a payload carrying an event this
    // version has never seen would be stored, shaped, and answered with a pointer header, on an
    // event whose `updatedToolOutput` semantics are unknown. That is a guess, and this file's
    // stated rule is that anything about the payload we do not recognize is passthrough.
    //
    // The cost is real and is accepted deliberately: if a future Claude Code renames or drops
    // `hook_event_name`, Manifold stops acting rather than acting wrongly — it silently becomes
    // uninstalled. That is the fail-open direction (nothing is removed, nothing is replaced), it
    // is what the kill-switch does on purpose, and platform drift of exactly this kind is what
    // task 1.10's cross-version job exists to catch. Every payload captured on 2.1.220 carries
    // the field; `tests/contract.rs` pins that against the live fixtures.
    match payload.get("hook_event_name").and_then(Value::as_str) {
        Some("PostToolUse") => {}
        Some("PostToolUseFailure") => {
            record_failure(payload);
            return None;
        }
        _ => return None,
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

    // Task 1.5's profile selection, routed through at the one place that has `tool_input`.
    // `crates/shape` never learns shell syntax; it is handed a class. An unreadable or absent
    // command yields `Generic`, so deny-by-default carries all the way through.
    let command = payload
        .pointer("/tool_input/command")
        .and_then(Value::as_str)
        .unwrap_or("");
    let opts = ShapeOpts::for_profile(profile_of(command));

    let reply = shape_within_budget(&combined, &opts, &pending);

    let envelope = build_envelope(payload, &pending, reply.as_deref(), &combined);
    // A failed commit leaves an uncommitted directory, which every reader skips by design. The
    // content IS on disk, so this is not a store-before-shape violation — but the buffer is
    // unreachable, so we must not advertise it in a header: passthrough instead.
    store::commit(&pending, &envelope).ok()?;
    housekeep(payload, &pending.id, pending.bytes_raw);

    // Byte-identical passthrough is the default, and it is what makes the kill-switch
    // trustworthy. When shaping changed nothing there is no header and no replacement.
    let reply = reply?;

    // One header per tool call, on stdout. `stderr` is left exactly as received: on this CC
    // version it is always empty, and inventing content for it would be a change we cannot
    // justify from the payload.
    let mut updated = response.clone();
    updated.insert("stdout".to_string(), Value::String(reply));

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

/// Shape `combined` and frame it, returning the **complete** replacement `stdout` — or `None` for
/// passthrough, when shaping changed nothing.
///
/// # The accounting gap this function exists to close
///
/// `shape()` enforces `max_shaped_bytes` on the text it produces. Two things then happened to that
/// text on the way to the model, and neither was charged against the same budget:
///
/// - **The pointer header is prepended after shaping** and is about 100 bytes — a twentieth of the
///   ~2 KB the model actually receives above Claude Code's persistence threshold.
/// - **Redaction runs after shaping and changes length.** `[manifold:redacted]` is 19 bytes and
///   replaces a match that may be shorter, so the body can *grow* between the cap being enforced
///   and the reply being sent.
///
/// So `shape()` could respect its budget and the model still receive more than it. The live
/// `git log -p` run in `probes/results/e2e-1-3-live-validation.json` is the measured version of the
/// same class of error from the other direction: `bytes_shaped` reported 9,642 while the model saw
/// about 2 KB, so roughly 79% of the shaper's output was discarded downstream and the metric named
/// a number nobody received.
///
/// # How it is closed
///
/// One number is authoritative: the byte length of the string handed back as `stdout`. It is what
/// the budget bounds and what `Envelope::bytes_shaped` records.
///
/// 1. **Reserve the header before shaping.** Its width depends only on the digit count of the total
///    it displays, and that total is bounded by the budget — so rendering it once with the budget
///    substituted gives an exact upper bound, and shaping is handed `budget - reserve`.
/// 2. **Re-check after redaction, and re-shape once if it grew past the reserve.** The retry
///    subtracts the growth actually observed rather than guessing at it, and is adopted only if it
///    comes out SMALLER than the first attempt — not "only if it fits", which an earlier revision
///    of this comment claimed and the code never did. Fitting is enforced afterwards, on the
///    finished reply, by the two refusals at the end of this function. Redaction
///    normally *shrinks* text — a 40-char GitHub token becomes a 19-byte placeholder — so this path
///    is rare, which is why it is a retry rather than a permanent tax on the budget.
/// 3. **Report the exact figure.** `bytes_shaped` is `reply.len()`, measured, not derived.
///
/// Rejected alternative: moving redaction *before* shaping, which removes the growth problem
/// entirely. `stages/ansi.rs` documents the strip-then-defang order as a dependency rather than a
/// preference — `defang_escapes` is the read-time security backstop over whatever the pipeline
/// produced, and running it first would leave shaping to operate on already-neutralized text while
/// `mfd-mcp`'s read path (which never passes through `crates/shape`) still needed its own pass.
/// Reordering another stage's documented contract is not something to do for a byte count.
fn shape_within_budget(combined: &str, opts: &ShapeOpts, pending: &PendingBuffer) -> Option<String> {
    let budget = opts.effective_max_shaped_bytes(combined.len());
    // Widest the header can ever render: `thousands()` grows monotonically with its argument, and
    // the total it displays can never exceed the budget.
    let reserve = pointer_header(pending, budget as u64).len();

    let body_opts = ShapeOpts {
        max_shaped_bytes: budget.saturating_sub(reserve),
        ..opts.clone()
    };
    let shaped = shape::shape(combined.as_bytes(), &body_opts);
    if !shaped.truncated {
        return None;
    }

    // Stamp, then run the read-time pass: defang terminal escapes and redact secrets. Applied to
    // what re-enters the model's context, never to the stored bytes, which stay raw as a local
    // forensic record.
    let mut body = finish_body(&shaped.output, &pending.id);

    if reserve + body.len() > budget {
        // Everything that happened to the shaped bytes on the way here — stamping and redaction
        // both — is measured as one number against what `shape()` produced, so the retry does not
        // need to know which of the two grew the body or by how much.
        let growth = body.len().saturating_sub(shaped.output.len());
        let retry = shape::shape(
            combined.as_bytes(),
            &ShapeOpts {
                max_shaped_bytes: body_opts.max_shaped_bytes.saturating_sub(growth),
                ..body_opts
            },
        );
        let retry_body = finish_body(&retry.output, &pending.id);
        if retry.truncated && retry_body.len() < body.len() {
            body = retry_body;
        }
    }

    let reply = frame(pending, body);

    // The last two refusals, and the reason `truncated` alone was never enough to gate on.
    //
    // `shape()` sets `truncated` when ANY byte changed — including bytes `ansi::strip` or
    // `progress::collapse` changed for reasons that have nothing to do with size. On a payload of
    // one or two enormous lines that is a trap, because `truncate`'s `MIN_LINES = 3` refuses to cut
    // and every other guard is looking the wrong way: `fit_to_budget`'s early return cannot fire
    // (the buffer is far over budget), and both retries return identical bytes and are rejected as
    // "not smaller". So a 25 KB single-line JSON payload plus ONE colour-coded warning line came
    // back as a 26,637 B replacement for a 26,535 B input — larger than what it replaced, with a
    // header announcing `shaped 26,535→26,637 B`. Strip the SGR and the same payload was silent
    // passthrough. That was a regression against the P0 backstop, which returned `truncated: false`
    // for anything under 160 lines regardless of size.
    //
    // Both checks are on the FINISHED string, after framing and after redaction, because that is
    // the only thing the model actually receives — checking the shaped body would have missed this
    // exact case, since the header is what pushed it over.
    if reply.len() >= combined.len() {
        // Never make it worse. Manifold's whole claim is that the model reads less, and a
        // replacement that is not smaller than what it replaces has nothing to offer at any price.
        return None;
    }
    if reply.len() > budget {
        // Missed the budget after every attempt — the `MIN_LINES` gap, or a marker floor at a very
        // small cap. Passthrough is the conservative fallback and the ruled one.
        //
        // Recorded because it is a real trade and not a free win: in this band both outcomes reach
        // the model as a ~2 KB preview anyway (CC has persisted the original either way), and the
        // emitted version would at least have led with the pointer header. Declining forgoes that.
        // It is the safe direction — passthrough removes nothing — and the band is confined to
        // payloads of one or two lines, which no stage can shrink regardless. Revisit only with a
        // measurement showing the emitted variant reads better.
        return None;
    }
    Some(reply)
}

/// Everything that happens to shaped bytes between `shape()` and framing: bind Manifold's markers
/// to the buffer id, then run the read-time pass.
///
/// The order is load-bearing in one direction only, and it is cheap to get right: stamping runs
/// **before** redaction so it cannot see `redact::PLACEHOLDER`. See [`stamp_markers`] for why the
/// placeholder is deliberately not stamped.
fn finish_body(shaped: &[u8], id: &str) -> String {
    redact::read_time_pass(&String::from_utf8_lossy(&stamp_markers(shaped, id)))
}

/// Rewrite every marker Manifold emitted into its self-identifying form: `[manifold: 572 lines …]`
/// becomes `[manifold:<id>: 572 lines …]`.
///
/// # The hole this closes, and why escaping could not
///
/// `shape::neutralize_foreign_markers` guarantees that a payload line beginning with `[manifold`
/// arrives quoted, so the model can tell it apart from ours. That guarantee is bounded by
/// `detector::indent_of`, which counts ASCII space and tab only — so NBSP (U+00A0), ideographic
/// space (U+3000), LRM (U+200E) and zero-width space (U+200B) all walk a forged marker straight
/// through, and the last two render as nothing, so the forgery appears at column 0. Widening the
/// indent rule to a Unicode whitespace table was rejected in `crates/shape/src/lib.rs`: the table
/// is large, it drifts with the standard, and it would still miss the next invisible codepoint.
///
/// Binding inverts the question. Instead of asking "can I prove this line is NOT ours", the reply
/// lets a reader ask "does this line carry the id the pointer header gave me". The buffer id is
/// `tool_use_id`, minted by Claude Code per tool call, so a command's output cannot contain it
/// before the command has run. **A marker without the id is not Manifold's.** That is a property a
/// language model can actually check, against a string it has already read at the top of the same
/// reply — which is the whole reason a nonce-and-verify scheme was rejected in the first place.
///
/// # It stamps exactly the lines the neutralizer declined to escape
///
/// Both use `detector::indent_of` — the same function, not two copies of the same rule — so the
/// two sets are complementary by construction. A forged marker hiding behind a zero-width space
/// bypasses the neutralizer, and bypasses this for the identical reason, so it stays a bare
/// `[manifold: …]` and is now the odd one out in a reply where every genuine marker names the
/// buffer. A drift between the two rules would be much worse than the original hole: it could
/// stamp a forged marker with a valid id.
///
/// # `[manifold:redacted]` is deliberately not stamped
///
/// It runs after this pass, so it is structurally out of reach — but that is the implementation,
/// not the reason. The placeholder is a fixed literal that makes no claim about how much content
/// was removed or whether any of it is recoverable, which is what the other markers claim and what
/// makes forging one worth anything. It also appears inline, mid-line, where no marker convention
/// applies. Stamping it would spend ~26 bytes of a ~2 KB budget per secret to defend a claim
/// nobody makes.
fn stamp_markers(shaped: &[u8], id: &str) -> Vec<u8> {
    // Cheap gate, mirroring the neutralizer's: the overwhelming majority of shaped payloads carry
    // one marker or none, and a payload with none is not copied at all.
    if memchr_find(shaped, shape::MARKER_PREFIX).is_none() {
        return shaped.to_vec();
    }
    let stamp = format!(":{id}");
    let mut out = Vec::with_capacity(shaped.len() + 64);
    for line in shaped.split_inclusive(|&b| b == b'\n') {
        // A lone `\r` also starts a rendered line, so each CR-delimited segment is a position a
        // marker can occupy. Same segmentation the neutralizer uses, for the same reason.
        for segment in line.split_inclusive(|&b| b == b'\r') {
            let indent = shape::stages::detector::indent_of(segment);
            let after = indent + shape::MARKER_PREFIX.len();
            if segment[indent..].starts_with(shape::MARKER_PREFIX) {
                out.extend_from_slice(&segment[..after]);
                out.extend_from_slice(stamp.as_bytes());
                out.extend_from_slice(&segment[after..]);
            } else {
                out.extend_from_slice(segment);
            }
        }
    }
    out
}

/// Substring search without pulling `memchr` into `mfd`'s own manifest for one call.
///
/// `crates/shape` has it and uses it on the hot path; this runs once per shaped reply over at most
/// a few kilobytes, so a naive scan is the right trade against a manifest entry.
fn memchr_find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Prepend the pointer header to `body`, with the header stating the size of the whole reply.
///
/// The two are mutually dependent — the header reports a total that includes the header itself —
/// so the total is solved rather than assumed. `thousands()` is a non-decreasing step function of
/// its argument, so the iteration is monotone and settles as soon as no digit boundary is crossed;
/// in practice that is one or two passes. The bound makes termination structural rather than
/// argued, and `the_header_states_the_true_reply_size` asserts the solution is exact.
fn frame(pending: &PendingBuffer, body: String) -> String {
    let mut total = body.len();
    let mut header = pointer_header(pending, total as u64);
    for _ in 0..4 {
        let next = header.len() + body.len();
        if next == total {
            break;
        }
        total = next;
        header = pointer_header(pending, total as u64);
    }
    header + &body
}

/// Write a META-ONLY store record for a failed command, and return nothing.
///
/// `PostToolUseFailure` is append-only: `updatedToolOutput` is ignored on it (probe P7, verified
/// against the transcript), so Manifold structurally cannot shrink or replace failing output.
/// That has two consequences this function encodes:
///
/// - **No buffer file.** The model was handed the error verbatim and we cannot elide any of it,
///   so there is nothing to make recoverable. Writing a `raw.out` here would duplicate the
///   transcript for no benefit and inflate the store.
/// - **No `additionalContext`.** It *is* honored on this event and would reach the model — which
///   is exactly why it must not be used. Failures cannot be shrunk, so a pointer would add tokens
///   against zero reduction. Ruled a net loss for P1.
///
/// What it does buy: the command, its real exit code, and enough error text to recognize it —
/// telemetry the success path cannot provide, and the failure half of criterion 3b's counts.
///
/// Errors are swallowed on purpose. This is pure telemetry on a path where Manifold changes
/// nothing the user or the model sees, so a store problem must never surface as a hook failure.
fn record_failure(payload: &Value) {
    let error = payload.get("error").and_then(Value::as_str).unwrap_or("");
    let (exit, exit_source) = match protocol::envelope::parse_exit_code(error) {
        Some(code) => (Some(code), ExitSource::Observed),
        // Most likely an interrupt (`is_interrupt: true`), which need not carry an exit line.
        // The ratified degraded branch, never a guess.
        None => (None, ExitSource::Unavailable),
    };

    let Ok(pending) = store::reserve_meta_only(payload) else {
        return;
    };
    let envelope = Envelope {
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
        exit,
        exit_source,
        duration_ms: payload.get("duration_ms").and_then(Value::as_u64),
        bytes_raw: 0,
        bytes_shaped: 0,
        truncated: false,
        shaped_output: String::new(),
        full_ref: Envelope::full_ref_for(&pending.id),
        persisted_source: pending.persisted_source,
        persisted_output_size: None,
        source_truncated_upstream: false,
        buffer_truncated: false,
        error_summary: Some(summarize_error(error, &pending.id)),
        // Without this a reader cannot tell a cancelled command from one whose error line simply
        // would not parse: both land on `exit: null` with `Unavailable`.
        is_interrupt: payload.get("is_interrupt").and_then(Value::as_bool),
    };
    if store::commit(&pending, &envelope).is_ok() {
        housekeep(payload, &pending.id, 0);
    }
}

/// Record the committed id against the session, then prune if the store warrants it.
///
/// **Strictly after the commit, and never on a path that returns early.** The order is what makes
/// the session index a superset of what is protectable: an id is registered only once the buffer
/// it names is readable, so the index can name a buffer that has since been evicted (harmless — a
/// protected id that is absent protects nothing) but can never fail to name one that exists and is
/// still being advertised.
///
/// Failures are swallowed inside `prune`. This runs after the model already has its pointer
/// header, so nothing here may turn into a hook failure.
fn housekeep(payload: &Value, id: &str, bytes_raw: u64) {
    let session = payload
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    super::prune::note_session_buffer(session, id);
    super::prune::maybe_prune(session, bytes_raw);
}

/// Bound the stored error text.
///
/// A large failing command's `error` runs to ~10 KB (probe P7), and a store record is telemetry,
/// not an archive — especially since the full text is already in Claude Code's own transcript and
/// Manifold could not have preserved more of it anyway. Cut on a char boundary so the field stays
/// valid UTF-8, and mark the cut so a reader knows it is a summary.
///
/// The cut marker carries the record's id for the same reason every other marker does
/// ([`stamp_markers`]): `mfd-mcp` serves this field to the model, and the failing command's own
/// output is what sits directly above it in the same string. Stamped at write time rather than at
/// read time because *this* marker is one Manifold adds to a record it is constructing — unlike
/// the buffer-cap marker, which is already on disk by the time a reader sees it.
fn summarize_error(error: &str, id: &str) -> String {
    const MAX: usize = 512;
    if error.len() <= MAX {
        return error.to_string();
    }
    let mut cut = MAX;
    while cut > 0 && !error.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n[manifold:{id}: error summary truncated]", &error[..cut])
}

/// `reply` is the complete replacement `stdout`, or `None` on passthrough.
fn build_envelope(
    payload: &Value,
    pending: &PendingBuffer,
    reply: Option<&str>,
    combined: &str,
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
        // Probes P5 + P7: the two events partition Bash outcomes exactly, so a PostToolUse
        // payload only ever exists for a command that exited 0. Its arrival IS the observation --
        // the platform reports success by choosing which event to fire.
        exit: Some(0),
        exit_source: ExitSource::Observed,
        duration_ms: payload.get("duration_ms").and_then(Value::as_u64),
        bytes_raw: pending.bytes_raw,
        // **What the model actually receives**, header included — not what shaping produced.
        //
        // This used to be the body alone, on the reasoning that the pointer header is Manifold's
        // own framing rather than shaped content. That reading made the field unusable as a
        // measurement: `probes/results/e2e-1-3-live-validation.json` recorded `bytes_shaped =
        // 9,642` for a `git log -p` whose model-visible form was about 2 KB. A reduction metric is
        // only worth anything if its numerator is the thing the context window is actually
        // charged, so the header — which spends a twentieth of the ~2 KB preview — counts, and the
        // number is measured off the finished string rather than derived from the parts.
        //
        // On passthrough it is `bytes_raw`: the model keeps the original in full, and reporting a
        // smaller figure would claim a reduction that did not happen.
        bytes_shaped: reply.map_or(combined.len(), str::len) as u64,
        truncated: reply.is_some(),
        // Only when shaping actually changed something. On a passthrough the "shaped output" is
        // just the input again, and storing a second copy of it next to `raw.out` would double
        // the store's size to say nothing. Holds the same string `bytes_shaped` measures, so the
        // two fields cannot drift apart.
        shaped_output: reply.unwrap_or_default().to_string(),
        full_ref: Envelope::full_ref_for(&pending.id),
        persisted_source: pending.persisted_source,
        persisted_output_size: pending.persisted_output_size,
        source_truncated_upstream: pending.source_truncated_upstream,
        buffer_truncated: pending.buffer_truncated,
        // Success records have no error summary; its absence is what distinguishes them from a
        // meta-only failure record, which has no `raw.out` beside it.
        error_summary: None,
        is_interrupt: None,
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
///
/// The `raw→shaped B` form is chosen so it can sit inside CC's own `<persisted-output>` wrapper
/// without the two reading as a contradiction. Above ~30 KB the model sees that wrapper, which
/// quotes the **original** size, wrapped around our replacement — so the header must present a
/// pair of numbers that explains the relationship rather than a single figure that appears to
/// disagree with CC's.
///
/// Budget note: in that same >30 KB case the model sees only the first ~2 KB of what we return,
/// so this line is spending a real fraction of the whole budget. Keep it one line.
///
/// `shaped` is the size of the **entire reply, this header included**, which is what the model
/// receives and what [`shape_within_budget`] bounds. Taken as an argument rather than read off an
/// `Envelope` because the header has to be rendered twice before an envelope exists: once to
/// reserve its cost out of the budget, and once to state the total it is itself part of.
fn pointer_header(pending: &PendingBuffer, shaped: u64) -> String {
    let scope = if pending.source_truncated_upstream {
        "recoverable up to Claude Code's own truncation"
    } else {
        "full output recoverable"
    };
    // The id appears twice, and the repetition is the point rather than an oversight. In the
    // `recover:` clause it is an argument the model passes to a tool. In the `[manifold:<id>]`
    // prefix it is the reply's own identity, in the same position every marker below now carries
    // it — so "this line names the same buffer as the header" is a comparison of two prefixes
    // rather than a comparison of a prefix against an argument buried mid-line. It costs the
    // id's length once, out of a header that is already spending ~95 bytes to be readable.
    format!(
        "[manifold:{}] shaped {}\u{2192}{} B - {} - recover: manifold_fetch_full(id=\"{}\")\n",
        pending.id,
        thousands(pending.bytes_raw),
        thousands(shaped),
        scope,
        pending.id
    )
}

/// Group digits with commas. Hand-rolled because pulling a formatting crate into a binary spawned
/// once per Bash command is not a trade worth making for one line of output.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
