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

/// The `Envelope::decline_reason` vocabulary: one frozen string per path on which this hook decides
/// not to hand the model a replacement.
///
/// # Why the product states this instead of letting a reader work it out
///
/// A hook that declines and a hook whose shaping stage is dead both write nothing to stdout and exit
/// 0. Those two outcomes are byte-identical from outside, so anything reading the silence has to
/// reconstruct the decision — and every reconstruction so far predicted it from
/// `(lines, bytes, thresholds)`, which is not the variable set the decision is made on. Stating the
/// outcome removes the reconstruction.
///
/// # Why the refusal SITE alone was not enough
///
/// [`shape_within_budget`]'s two end refusals can each arrive for opposite reasons. A reply can miss
/// "smaller than the input" because the body respected its budget and the ~95 B header out-framed a
/// small payload, or because the body was never cut at all. Only the second is a dead-stage symptom,
/// so the two refusals that can arrive either way say which it was.
///
/// # What the vocabulary deliberately does NOT let a reader conclude
///
/// A body over its budget is not by itself evidence that truncation failed, and the first revision of
/// these comments said otherwise in two places. `shape()` can return byte-identical output WITHOUT
/// reaching `fit_to_budget` at all (its eligibility gate short-circuits), and `truncate`'s `MIN_LINES`
/// floor is counted on the POST-COMPRESSION buffer rather than the raw payload. Both are documented on
/// the individual constants below, because both produced a false failure in a reader that trusted the
/// earlier wording. Where this module cannot distinguish health from a dead stage it says so rather
/// than picking the reading that sounds more useful.
///
/// The measurement that decides it is `body.len()` against the budget available to the body — the
/// profile's budget MINUS the header reserve. That is the number no out-of-process reader can
/// derive, because the reserve is the width of a header carrying the `tool_use_id` twice: predicating
/// on the profile's raw 2,048 B instead put the boundary in the wrong place, and the count of sizes
/// that slipped through swung 155 -> 1 on id length alone.
///
/// # What is NOT reachable here, so nothing may conclude from its absence
///
/// Only the paths that reach a committed record can carry a reason. Everything earlier in [`decide`]
/// — a non-Bash tool, an `hook_event_name` this version does not recognize, a background launch, an
/// absent or empty `stdout`, a failed `store_raw`, a failed `commit` — returns before an envelope
/// exists. Those declines are structurally unable to say anything, and a reader that finds no record
/// at all has learned "the hook did not get that far", not "the hook declined".
mod decline {
    /// `shape()` returned the input byte for byte, and the input already fits the body budget: no
    /// stage had anything to remove, and truncation in particular had nothing to cut. The benign
    /// class, and the one a reader may treat as a healthy passthrough.
    pub const UNCHANGED_WITHIN_BUDGET: &str = "unchanged_within_budget";

    /// `shape()` returned the input byte for byte even though it does NOT fit the body budget.
    ///
    /// **A reader must not infer a dead truncation stage from this alone.** An earlier revision of
    /// this comment claimed that on a healthy binary it means "a payload of fewer than `MIN_LINES`
    /// lines", and that was false in a way that made a downstream reader false-ERROR healthy runs.
    /// There are TWO legitimate routes, and the second was missed:
    ///
    /// 1. **The eligibility gate short-circuits before `fit_to_budget` is ever reached.** `shape()`
    ///    returns `passthrough(raw)` when `is_eligible` is false (`crates/shape/src/lib.rs:87-88`,
    ///    gate `:123`), so truncation is not consulted at all. Any INELIGIBLE payload that merely
    ///    happens to be larger than the body budget lands here — the whole
    ///    `(body_budget, thresholds]` band of every profile.
    /// 2. **`truncate`'s `MIN_LINES` refusal** (`truncate.rs:157`), for an eligible payload. Note the
    ///    refusal counts the lines of the buffer truncate is HANDED, which for a byte-identical
    ///    result is the raw payload — that equality is what makes this reason interpretable at all,
    ///    and it is exactly what the two `*_over_budget` reasons below lack.
    ///
    /// So what this reason establishes is narrow and worth stating precisely: the body missed its
    /// budget AND no stage changed a byte. A reader holding the payload's own line count and the
    /// profile's thresholds can then rule out both legitimate routes; a reader without them cannot.
    pub const UNCHANGED_OVER_BUDGET: &str = "unchanged_over_budget";

    /// The never-make-it-worse refusal, with a body that DID fit its budget — shaping worked and the
    /// header is what tipped the finished reply past the input.
    pub const NOT_SMALLER_BODY_WITHIN_BUDGET: &str = "not_smaller_body_within_budget";

    /// The never-make-it-worse refusal, with a body that did NOT fit its budget. The same site as
    /// [`NOT_SMALLER_BODY_WITHIN_BUDGET`] and the opposite diagnosis, which is the whole reason the
    /// site is not the unit of vocabulary.
    ///
    /// **Not attributable to truncation, and no reader may treat it as such.** Bytes changed on the
    /// way here, so the buffer `truncate` was handed is NOT the raw payload — and `MIN_LINES` is
    /// counted on what it is handed (`truncate.rs:157`, thresholds zeroed by `fit_to_budget`). A
    /// payload with plenty of raw lines can therefore arrive at truncate already collapsed below the
    /// floor and be refused legitimately: five identical 3,000 B lines dedup to fewer than three, and
    /// a healthy binary declines. The same reason is what a dead truncation stage produces. Nothing
    /// on this record separates the two; the post-compression line count is not on it.
    pub const NOT_SMALLER_BODY_OVER_BUDGET: &str = "not_smaller_body_over_budget";

    /// The missed-the-budget refusal. Necessarily a body over its own budget as well: the reply is
    /// the body plus a header that is never wider than the reserve taken out of the budget for it,
    /// so a reply over `budget` implies a body over `budget - reserve`.
    ///
    /// Carries the same non-attributability as [`NOT_SMALLER_BODY_OVER_BUDGET`], for the same reason:
    /// bytes changed, so the line count truncate saw is unknown from here.
    pub const REPLY_OVER_BUDGET: &str = "reply_over_budget";

    /// `PostToolUseFailure`. `updatedToolOutput` is ignored on that event (probe P7), so there is no
    /// reply to withhold and nothing was declined that could have been emitted. Recorded on the
    /// meta-only failure record so a reader of that record is not left inferring the event.
    pub const EVENT_APPEND_ONLY: &str = "event_append_only";
}

/// What [`shape_within_budget`] concluded: a replacement, or a named refusal.
///
/// One value carries both, deliberately. The alternative — returning `Option<String>` and computing
/// the reason beside it — puts "is there a reply" and "why is there no reply" in two places that can
/// disagree, and a record claiming `truncated: true` beside a decline reason is not a state any
/// reader should have to handle.
enum Shaped {
    Reply(String),
    Declined(&'static str),
}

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

    let shaped = shape_within_budget(&combined, &opts, &pending);

    let envelope = build_envelope(payload, &pending, &shaped, &combined);
    // A failed commit leaves an uncommitted directory, which every reader skips by design. The
    // content IS on disk, so this is not a store-before-shape violation — but the buffer is
    // unreachable, so we must not advertise it in a header: passthrough instead.
    store::commit(&pending, &envelope).ok()?;
    housekeep(payload, &pending.id, pending.bytes_raw);

    // Byte-identical passthrough is the default, and it is what makes the kill-switch
    // trustworthy. When shaping changed nothing there is no header and no replacement — and the
    // record committed just above says which refusal this was.
    let Shaped::Reply(reply) = shaped else {
        return None;
    };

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

/// Rounds [`shape_within_budget`] may spend solving for the post-shape growth reserve.
///
/// The same bound-and-iterate shape as [`frame`]'s header solve, and bounded for a stronger reason.
/// `frame` iterates over `thousands()`, which is non-decreasing, so its fixed point is reached
/// monotonically. The growth here is the stamp tax — `markers × (1 + len(id))` — and the number of
/// markers a keep-set produces is not a monotone function of the cap, so successive rounds could in
/// principle alternate. The bound is what makes termination independent of that.
const GROWTH_RESERVE_ROUNDS: usize = 4;

/// Shape `combined` and frame it, returning the **complete** replacement `stdout` — or `None` for
/// passthrough, when shaping changed nothing.
///
/// # The accounting gap this function exists to close
///
/// `shape()` enforces `max_shaped_bytes` on the text it produces. Two things then happened to that
/// text on the way to the model, and neither was charged against the same budget:
///
/// - **The pointer header is prepended after shaping.** It carries the `tool_use_id` twice, so its
///   width is not a constant of the code but a function of an id the payload has nothing to do with:
///   measured at 126 B against the retention harness's 13 B synthetic id and 160 B against the
///   29–30 B ids Claude Code actually mints. An earlier revision of this comment called it "about
///   100 bytes", which is below every value it has ever been measured at.
/// - **Marker stamping runs after shaping and makes the body LONGER.** [`stamp_markers`] rewrites
///   `[manifold` into `[manifold:<id>` on every marker Manifold emitted, so it costs
///   `markers × (1 + len(id))` — measured at **70–217 B** across the two workspace fixtures at the
///   two id widths, which at the top of that range is 11% of the model's entire 2 KB spent
///   re-printing one 30-byte id seven times. This is the growth this function has to absorb, and
///   until g33 nothing reserved for it.
///
/// **Redaction contributes exactly 0 B, and this comment used to blame it for all of the above.**
/// The previous revision explained the post-shape re-check as a defence against
/// `[manifold:redacted]` being longer than the match it replaces. That mechanism is real, and the
/// stage is live — a GitHub-token-shaped string seeded into the payload does come back as the
/// placeholder — but it never fires on these payloads: measured at 0 B on every fixture at every id
/// width from 1 to 40, while stamping accounted for all of it. The re-check was right and the reason
/// given for it was wrong.
///
/// That mattered rather than being a cosmetic slip, because the comment went on to propose moving
/// redaction *before* shaping as the fix that "removes the growth problem entirely". It would have
/// removed none of it, and it would have reordered a documented contract to do so. The proposal is
/// deleted rather than reworded: the ordering question belongs to `stages/ansi.rs`, which documents
/// strip-then-defang as a dependency and not a preference, and it was never a byte-count decision.
///
/// # How it is closed
///
/// One number is authoritative: the byte length of the string handed back as `stdout`. It is what
/// the budget bounds and what `Envelope::bytes_shaped` records.
///
/// 1. **Reserve the header before shaping.** Its width depends only on the digit count of the total
///    it displays, and that total is bounded by the budget — so rendering it once with the budget
///    substituted gives an exact upper bound, and shaping is handed `budget - reserve`.
/// 2. **Reserve the stamp too, by solving for it.** The stamp tax cannot be known before shaping —
///    it is a function of how many markers the keep-set happened to produce — so the first pass
///    discovers it and every pass after that has it *reserved* out of the cap instead of discovering
///    it again. The loop iterates to a fixed point the way [`frame`] solves the header total: a cap
///    that stops moving is the answer. It replaces a single-shot retry that was adopted only if it
///    came back smaller, and therefore had a path on which it came back no smaller and left the
///    `reply.len() > budget` refusal below discarding the reply outright — which on
///    `cargo-test-workspace-long` handed the model the whole 17,749 B payload in place of a 2 KB
///    reply at 11 of 40 id widths.
/// 3. **Report the exact figure.** `bytes_shaped` is `reply.len()`, measured, not derived.
fn shape_within_budget(combined: &str, opts: &ShapeOpts, pending: &PendingBuffer) -> Shaped {
    let budget = opts.effective_max_shaped_bytes(combined.len());
    // Widest the header can ever render: `thousands()` grows monotonically with its argument, and
    // the total it displays can never exceed the budget.
    let reserve = pointer_header(pending, budget as u64).len();
    // What is genuinely left for the body once the header is paid for, and the number every
    // `decline` variant below is measured against. Named rather than left inline because it is the
    // real boundary of this function's decisions and it is NOT `budget`: it moves with the width of
    // an id, which is why a reader outside this process cannot compute it.
    let body_budget = budget.saturating_sub(reserve);

    let body_opts = ShapeOpts {
        max_shaped_bytes: body_budget,
        ..opts.clone()
    };
    let shaped = shape::shape(combined.as_bytes(), &body_opts);
    if !shaped.truncated {
        // Which of the two unchanged cases this is, measured — not inferred from the payload's line
        // count, which this function has no business recounting.
        return Shaped::Declined(if combined.len() <= body_budget {
            decline::UNCHANGED_WITHIN_BUDGET
        } else {
            decline::UNCHANGED_OVER_BUDGET
        });
    }

    // Stamp, then run the read-time pass: defang terminal escapes and redact secrets. Applied to
    // what re-enters the model's context, never to the stored bytes, which stay raw as a local
    // forensic record.
    let mut body = finish_body(&shaped.output, &pending.id);

    // Solve for the growth reserve rather than discovering it once and hoping.
    //
    // Everything that happened to the shaped bytes on the way here — stamping, and redaction if it
    // ever fires — is measured as ONE number against what `shape()` produced, so the reserve does
    // not need to know which of the two grew the body or by how much. Each round re-shapes at
    // `body_budget` minus the growth the previous round actually produced, so from the second pass
    // on the stamp is *reserved* out of the cap rather than charged to a body whose cap was already
    // fixed.
    //
    // Termination is structural, not argued, and it needs both halves. An adopted body is strictly
    // shorter than the one it replaces, so the loop makes progress; and the round count is bounded,
    // which forecloses the cycle a non-monotone growth function could otherwise produce — the stamp
    // tax is `markers × (1 + len(id))` and the marker count is *not* monotone in the cap, so "the
    // cap only ever falls" is not available as an argument here the way it is for [`frame`].
    // The solve tracks the MOST RECENT attempt, while `body` keeps the smallest result seen. The two
    // have to be separate, and that is the whole reason this is a solve and not a retry: a *smaller*
    // cap can produce a *larger* stamped body, because a tighter keep-set leaves more gaps, more gaps
    // mean more markers, and every marker pays the id again. Measured on
    // `cargo-test-workspace-long` at a 18 B id: dropping the cap from 1912 to 1779 shrank `shape()`'s
    // own output from 1781 B to 1771 B and grew the stamped body from 1914 B to 1923 B.
    //
    // A single-shot retry read that as "no improvement available" and gave up 2 bytes over budget,
    // and the refusal at the end of this function then discarded the reply entirely — the model got
    // all 17,749 B. Reserving against the latest attempt instead keeps the cap falling, so the next
    // round asks for 1760 and gets there.
    let mut attempt_shaped = shaped.output.len();
    let mut attempt_body = body.len();
    let mut cap = body_budget;
    for _ in 0..GROWTH_RESERVE_ROUNDS {
        if reserve + body.len() <= budget {
            break;
        }
        let next = body_budget.saturating_sub(attempt_body.saturating_sub(attempt_shaped));
        if next == cap {
            // A fixed point: another pass at this cap shapes the same bytes and grows by the same
            // amount, so iterating further cannot move anything. This is the condition that makes
            // the loop settle instead of spending its whole budget of rounds every time.
            break;
        }
        cap = next;
        let retry = shape::shape(
            combined.as_bytes(),
            &ShapeOpts {
                max_shaped_bytes: cap,
                ..body_opts.clone()
            },
        );
        if !retry.truncated {
            // Nothing was cut at this cap, so there is no shaped body to weigh and no growth to
            // measure from — the solve has nothing left to work with.
            break;
        }
        let retry_body = finish_body(&retry.output, &pending.id);
        attempt_shaped = retry.output.len();
        attempt_body = retry_body.len();
        // Keeping only a strictly smaller body cannot cost a reply that would have fit: if a larger
        // candidate fits the budget then `body`, being smaller, fits it too — so the loop would
        // already have broken at the top. The smallest body is therefore also the best one.
        if retry_body.len() < body.len() {
            body = retry_body;
        }
    }

    // Read before `body` is moved into the reply. This is the fact that separates "shaping worked
    // and framing out-priced it" from "the body was never cut", and the two are indistinguishable
    // once the header is on the front.
    let body_within_budget = body.len() <= body_budget;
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
        return Shaped::Declined(if body_within_budget {
            decline::NOT_SMALLER_BODY_WITHIN_BUDGET
        } else {
            decline::NOT_SMALLER_BODY_OVER_BUDGET
        });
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
        return Shaped::Declined(decline::REPLY_OVER_BUDGET);
    }
    Shaped::Reply(reply)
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
        // Not "we chose not to shape this" but "there was never a reply to make": the event ignores
        // `updatedToolOutput`. Recorded so a reader of a meta-only record does not have to infer the
        // event from the shape of what is missing.
        decline_reason: Some(decline::EVENT_APPEND_ONLY.to_string()),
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

/// `shaped` is [`shape_within_budget`]'s verdict: the complete replacement `stdout`, or the named
/// refusal that stands in place of one.
///
/// Both `truncated`/`bytes_shaped` and `decline_reason` are derived from that one value, which is
/// what makes "a reply was emitted" and "no reply was emitted, and here is why" the same fact read
/// two ways rather than two facts that have to be kept in step.
fn build_envelope(
    payload: &Value,
    pending: &PendingBuffer,
    shaped: &Shaped,
    combined: &str,
) -> Envelope {
    let reply = match shaped {
        Shaped::Reply(reply) => Some(reply.as_str()),
        Shaped::Declined(_) => None,
    };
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
        // Absent exactly when a replacement was emitted, so it cannot contradict `truncated`.
        decline_reason: match shaped {
            Shaped::Declined(why) => Some((*why).to_string()),
            Shaped::Reply(_) => None,
        },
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
