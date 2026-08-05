//! 1.4e — error-biased truncation.
//!
//! The one stage that drops content on the basis of what it appears to mean, so it runs last.
//!
//! The shape of the algorithm follows from what it is protecting. P0's backstop (`shape::shape`)
//! keeps a fixed head and tail and elides the middle, which is content-blind by design: a failing
//! test announced at line 120 of 288 lands in the elided region and is gone. This stage keeps the
//! same head/tail *anchors* — they are what makes the output readable, telling the reader what ran
//! and how it ended — but funds the detected error regions ahead of them.
//!
//! **Priority order, stated once because everything below depends on it:**
//! 1. A one-line head anchor and a one-line tail anchor, **when they are affordable**. They are
//!    funded before anything else, because an output whose first and last lines are both elision
//!    markers has thrown away the command echo and the verdict. But an anchor is a line like any
//!    other, and a line wider than 1/[`ANCHOR_MAX_SHARE_DEN`] of the budget is elided instead of
//!    funded — see *Anchors are budget-funded, not exempt*.
//! 2. Detected error regions — each flagged line, one line of lead-in, and the block that
//!    continues it — taken **nearest the end of the payload first**, because a failure summary is
//!    conventionally last.
//! 3. Anchor expansion outward from both ends with whatever budget survived step 2.
//! 4. Everything else, elided into one `[manifold: …]` marker per contiguous gap.
//!
//! **The budget is a hard bound, and that is a correction of this stage's first design.** The
//! original rule was "retention beats budget: when they conflict, keep the error content and
//! overrun". Measured against real payloads that rule had no bound at all — a 5,000-line build
//! with 1,500 warnings returned all 206,126 bytes unchanged, because once error regions covered
//! enough of the payload the elision markers stopped paying for themselves and the stage gave up.
//! Past ~30 KB that is self-defeating rather than conservative: Claude Code persists output that
//! large and shows the model only the first ~2 KB of the preview, a **content-blind head cut**. So
//! emitting 50 KB does not deliver 50 KB of retained errors, it forfeits them to a cut we do not
//! control. Exceeding the budget past that point buys nothing and costs everything.
//!
//! What replaces it:
//! - `output.len() <= opts.max_shaped_bytes` whenever `truncated` is true, with one **kind** of
//!   exception: an overrun of up to [`OVERRUN_NUM`]/[`OVERRUN_DEN`] (25%) is allowed where cutting
//!   further would split a single error region mid-way. Past that the cap is absolute.
//!
//!   **"One" names the kind of carve-out, not a usage count.** The allowance is per-region and
//!   every region that needs it gets it. Gating it behind a global one-shot token was tried and
//!   *measurably regressed retention* — the token got spent on whichever small region reached it
//!   first, which then blocked every later region's [`keep_region_tail`] call on `room == 0`. Do
//!   not reintroduce it; the step-2 loop carries the same warning at the site.
//! - `output.len() <= raw.len()`, structurally: [`walk`] emits a gap's original lines instead of
//!   its marker whenever the marker would be the larger of the two, so growth is not possible.
//! - When error content alone exceeds the budget the stage **ranks and drops** rather than giving
//!   up: later regions are funded first, earlier ones are elided, and the marker over them says so
//!   in as many words.
//! - `truncated` is never `false` on a result that failed to fit.
//!
//! **Anchors are budget-funded, not exempt.** An earlier revision of this file claimed the anchors
//! were "two lines, always". They were not, in either direction, and the gap between the claim and
//! the code was the largest remaining hole:
//!
//! - The **head** anchor was unconditional, so a single wide first line escaped the cap
//!   proportionally — a 100 KB first line returned 100,102 B against a 2 KB cap, a 5 MB one
//!   returned 5,000,102 B. Position-specific: the same line mid-payload shaped to 1,454 B and as
//!   the last line to 111 B. A minified bundle, a one-line JSON dump or a long `java -cp` echoed
//!   at the top of a zero-exit build script is enough to trigger it, and the result crosses Claude
//!   Code's persistence threshold and gets cut content-blind — the exact failure this stage exists
//!   to prevent, through a narrower door.
//! - The **tail** anchor was silently droppable whenever two anchors plus a marker exceeded the
//!   cap, which on a wide-line payload meant the verdict — sometimes the only `[ERROR]` line —
//!   went without the doc admitting it could.
//!
//! One rule closes both, symmetrically: **an anchor line wider than 1/[`ANCHOR_MAX_SHARE_DEN`] of
//! `max_shaped_bytes` is not funded as a whole line; it is elided into a marker like any other
//! line.** Line-granular, so it stays inside this stage's scope — tearing a line in half is still
//! out. What the reader gets in place of an unaffordable anchor is an honest marker saying how much
//! went, which is strictly better than an output 48× the budget that will be cut blind.
//!
//! **A floor, stated so nobody tunes past it.** One rendered marker is ~104 bytes, so a
//! `max_shaped_bytes` below roughly 85 B cannot be met by any keep-set that elides anything: the
//! marker alone exceeds it. The stage degrades honestly there (it still shrinks, and `truncated`
//! stays true) but the cap is not achievable. The P2-derived default of 2 KB is 24× that floor.
//!
//! **The marker never misdescribes its gap.** A marker claiming "no error signal detected" over a
//! region that in fact holds detector-flagged lines is worse than no marker at all: it tells the
//! reader not to bother with the recovery fetch. [`marker`] counts what it is standing in for.
//!
//! **Not streamable, unlike `dedup`/`monotonic`.** Error-biased truncation cannot know whether a
//! line is droppable until it has seen the whole payload — a failure at the last line changes
//! what the budget can afford at the first. The line index is offsets into the caller's buffer,
//! not copies, so the cost is one `Vec<(usize, usize)>`, not a second copy of the payload.
//!
//! **Marker spoofing — closed by 1.6, not here.** A payload that contains its own `[manifold: …]`
//! line was indistinguishable from one this stage wrote. The convention now lives in
//! `crates/shape/src/lib.rs`: a line beginning with the marker prefix, in output Manifold replaced,
//! was emitted by Manifold, and the orchestrator quotes payload lines that would begin with it
//! before this stage ever runs. Nothing in this file needs to know about it, which is why the fix
//! is there and not here.

use crate::stages::detector::{self, CONTEXT_AFTER, CONTEXT_BEFORE};
use crate::{ShapeOpts, ShapedResult};

/// Lines the head anchor keeps at most, carried over from the P0 backstop. A cap, not a promise:
/// the budget decides how many are actually affordable, and error regions are funded first.
const HEAD_LINES: usize = 80;

/// Lines the tail anchor keeps at most. Same status as [`HEAD_LINES`].
const TAIL_LINES: usize = 80;

/// Below this many lines there is nothing sensible to elide — any gap would be a marker standing
/// in for one or two lines, which costs more bytes than it saves and reads worse. This is also
/// what keeps the single-enormous-line case as passthrough: **sub-line truncation is out of scope
/// for this stage** (it is line-granular, and tearing a line in half produces output no reader or
/// parser can trust). A payload that is one 40 KB line therefore passes through unshaped, which
/// is a real and currently-unclosed gap — no stage in the pipeline can shrink it. 1.6 examined it
/// and left it: bounding it needs sub-line truncation, and the composed pipeline has no cheaper
/// way to do it than this stage would. Pinned by
/// `shape::tests::a_single_enormous_line_still_passes_through_unshaped` so it stays a known gap
/// rather than becoming a surprise.
const MIN_LINES: usize = 3;

/// Numerator of the single permitted budget overrun: 5/4 of `max_shaped_bytes`.
const OVERRUN_NUM: usize = 5;

/// Denominator of the single permitted budget overrun. See [`OVERRUN_NUM`].
const OVERRUN_DEN: usize = 4;

/// Continuation lines a single error region may absorb past its flagged line.
///
/// A fixed two-line window cuts real error blocks in half: a Rust panic keeps `panicked at`, the
/// assertion, `stack backtrace:` and frames 0-1 — the boilerplate — and drops the user's own
/// frames. So a region grows over whatever *continues* the block (see [`continues_block`]) instead
/// of stopping at a fixed count. The bound is what keeps a pathological payload, where every line
/// reads as a continuation, from pinning itself whole.
const REGION_MAX_LINES: usize = 24;

/// Lines a `TestRunnerFailure` payload may bridge to keep a failure-summary block contiguous.
/// Paired with [`SUMMARY_BRIDGE_BYTES`]; both must hold.
const SUMMARY_BRIDGE_LINES: usize = 8;

/// Bytes a `TestRunnerFailure` bridge may span. The line count alone is not a bound — a build log
/// puts a single 800-byte compiler invocation between two error lines, and swallowing it to keep
/// them contiguous spends the whole budget on the one line nobody wanted.
const SUMMARY_BRIDGE_BYTES: usize = 400;

/// Upper bound on one rendered marker, used only to reserve room when splitting an oversized
/// region. Over-reserving costs a few bytes of budget; under-reserving costs a repair pass.
const MARKER_BUDGET: usize = 160;

/// The absolute ceiling for a given `cap`: the [`OVERRUN_NUM`]/[`OVERRUN_DEN`] allowance taken
/// rather than cutting a single error region in half.
///
/// Derived in one place so the two callers cannot disagree about it — [`truncate`] needs it for the
/// final honesty check and [`fund_span`] for the per-region allowance, and a `cap` is enough to
/// compute it, so passing both around invited them to drift.
fn ceiling_of(cap: usize) -> usize {
    cap.saturating_mul(OVERRUN_NUM) / OVERRUN_DEN
}

/// Reciprocal of the largest share of `max_shaped_bytes` a single anchor line may take: an anchor
/// wider than `max_shaped_bytes / ANCHOR_MAX_SHARE_DEN` is elided instead of funded.
///
/// A quarter is the point where funding the anchor stops being a favour to the reader. Below it
/// the anchor is cheap and worth its place unconditionally; above it, one decorative line is
/// crowding out the error content the budget exists to carry, and at the extreme it is the only
/// thing that ever escaped the cap. Applied identically at both ends — asymmetry here is what let
/// the head grow without limit while the tail was dropped in silence.
const ANCHOR_MAX_SHARE_DEN: usize = 4;

/// Truncate `raw` to fit `opts.max_shaped_bytes`, spending the budget on error content first.
///
/// Byte-identical passthrough when the payload is below `opts.line_threshold`/`opts.byte_threshold`,
/// when it is too short to elide anything meaningful, or when nothing could be removed and the
/// payload already fits the ceiling — `truncated` stays an honest signal of whether bytes were
/// removed, which is what makes the kill-switch trustworthy.
pub fn truncate(raw: &[u8], opts: &ShapeOpts) -> ShapedResult {
    let lines = line_ranges(raw);
    let n = lines.len();

    let over_threshold = raw.len() > opts.byte_threshold || n > opts.line_threshold;
    if !over_threshold || n < MIN_LINES {
        return passthrough(raw);
    }

    let flagged: Vec<bool> = lines
        .iter()
        .map(|&(s, e)| detector::is_error_line(&raw[s..e]))
        .collect();

    let cap = opts.max_shaped_bytes;
    let ceiling = ceiling_of(cap);

    // Step 1 — the two anchors, funded before anything else because their absence is what makes an
    // output unreadable, but only when affordable: an anchor is a line like any other and does not
    // get to escape the cap by being at the edge.
    let mut keep = vec![false; n];
    keep[0] = anchor_is_affordable(&lines, 0, cap);
    keep[n - 1] = anchor_is_affordable(&lines, n - 1, cap);

    // Step 2 — error regions, last first. A region that cannot be fully funded does not stop the
    // loop: it is ranked ahead of the regions still to come, not entitled to their room too. An
    // earlier revision treated "this region didn't fit" as "nothing else can fit either" and broke
    // here, which abandoned every lower-priority region — panic blocks included — UNEVALUATED, even
    // when real room remained. Continuing costs nothing on a genuinely exhausted budget: the next
    // region's trial is a superset of a `keep` already at or near `cap`, so it fails the same checks
    // and `keep_region_tail` computes `room == 0` and no-ops (see its own per-line reasoning).
    //
    // The ceiling allowance is per-region, not a single global token: the module doc's "**one**
    // exception" names the *kind* of carve-out (overrun rather than split), not a usage count, and
    // an earlier revision of this loop that gated it behind a one-shot `overrun_used` flag was
    // measurably worse — the exception got spent on whichever small region reached it first,
    // which then blocked every later region's `keep_region_tail` call on `room == 0` (their `base`
    // was already the overrun amount, over `cap`), including the one this fix exists to reach.
    for region in &error_regions(raw, &lines, &flagged, opts) {
        if fund_span(raw, &lines, &mut keep, &flagged, region.from, region.to, cap) {
            continue;
        }
        // The region will not fit as one span. When a **bridge** is what made it one span, fall back
        // to the spans it was bridged from before resorting to a split.
        //
        // This is the g33 defect, and it is worth stating in full because the flag involved was
        // doing the opposite of its stated job. A bridged region was an all-or-nothing unit: on
        // `bench/injected-errors/cargo-test-workspace-long` the failure-summary region merged six
        // sub-spans into one 18-line span whose trial rendered **2390 B against a 2360 B ceiling** —
        // 30 bytes over — so it fell to `keep_region_tail`, which reserves `2 * MARKER_BUDGET` out
        // of `cap` and therefore computed `room == 0` and funded **nothing at all**, not even a
        // 2-byte blank line. The same stretch under a non-bridging profile funded five of its six
        // sub-spans and kept the failure summary. Measured: 2039 B spent and 0 of 3 markers retained
        // under `TestRunnerFailure`, against 2036 B and 1 of 3 under `Generic`, at an identical
        // header width and stamp tax — *more* bytes spent to retain *fewer* markers, by the profile
        // whose entire purpose is retaining them.
        //
        // **What falling back does and does not preserve.** Two structural arguments, and note that
        // neither of them is "`keep_region_tail` already breaks contiguity so nothing is lost" — an
        // earlier revision of this comment leaned on that, and it holds only conditionally, because
        // `keep_region_tail` can fund a contiguous suffix and leave the summary's own lines
        // uninterrupted. These two do not depend on it:
        //
        // - **Whole-span-first.** The merged span is tried before its parts, so a region a bridge can
        //   actually afford is still funded whole and uncut and never reaches the fallback at all.
        //   `the_test_runner_profile_keeps_a_failure_summary_uncut` pins that case.
        // - **A gap between two parts holds only lines no region would have funded anyway.** Every
        //   flagged line lies inside some part — its own `block_start`/`block_end` span is what put it
        //   there — so the lines between two parts are unflagged and outside every block, under every
        //   profile. Funding the parts therefore reproduces the unbridged keep-set rather than
        //   inventing a cut no other profile would make.
        //
        // What those two buy, and all this comment claims, is an ORDERING:
        // `bridging_never_retains_less_than_not_bridging` measures that wherever a non-bridging
        // profile keeps the failure block, bridging keeps it too — at every cap in a swept band, on
        // four payloads.
        //
        // **It is NOT monotone improvement, and this comment used to say it was.** Measured on
        // `test_runner_payload` across caps 500-600: 92 caps improve (47 gain the verdict, 45 gain
        // both the verdict and the summary tag) and **nine caps, 540-548, TRADE** — before the fix
        // they kept the summary tag and lost the verdict; after it they keep the verdict and lose the
        // tag. A trade is not an improvement, so "monotonically better" was false. Recorded rather
        // than quietly narrowed, because a comment that overclaims about a retention guarantee is the
        // same failure this stage keeps finding in its own history.
        //
        // That band is a known exception rather than an open defect, on two measured grounds:
        // `Generic` drops the summary tag at all nine of those caps as well, in both states, so the
        // ordering above still holds there; and the shipping path cannot reach a cap that low — the
        // lowest body cap observed across all 40 `tool_use_id` widths on both workspace fixtures is
        // 1336 B, some 790 B above this band.
        //
        // Order is `.rev()` for the same reason the region list is reversed: later content is funded
        // first, and that rule applies among the parts of a region exactly as it does between
        // regions. So the fallback funds the same spans, in the same order, that a non-bridging
        // profile would have — it recovers the unbridged outcome rather than approximating it.
        if region.parts.len() > 1 {
            for &(from, to) in region.parts.iter().rev() {
                if !fund_span(raw, &lines, &mut keep, &flagged, from, to, cap) {
                    keep_region_tail(raw, &lines, &mut keep, &flagged, from, to, cap);
                }
            }
            continue;
        }
        // Too large to hold at any allowance, and not a bridge's doing, so it has to be split. Keep
        // its *end*: the conclusion of an error block is its assertion or its verdict, and the rule
        // that ranks later regions first applies inside a region exactly as it does between them.
        keep_region_tail(
            raw, &lines, &mut keep, &flagged, region.from, region.to, cap,
        );
    }

    // Step 3 — anchor expansion on what is left. Always attempted, for the same reason step 2 never
    // stops early: a split or an overrun-funded region does not mean the budget is gone, and
    // `expand_anchors` is self-limiting (it measures `rendered_len` before committing each line), so
    // calling it against a budget that is genuinely exhausted just closes both sides on the first try.
    expand_anchors(raw, &lines, &mut keep, &flagged, cap);

    let output = assemble(raw, &lines, &keep, &flagged);
    if output.len() < raw.len() && output.len() <= ceiling {
        return ShapedResult {
            output,
            truncated: true,
        };
    }

    // Nothing was droppable — every gap's marker cost more than the lines it replaced, so `walk`
    // kept them. Honest if the payload is already inside the ceiling.
    if raw.len() <= cap {
        return passthrough(raw);
    }

    // It is not, so the stage still has to shrink it. Markers do not pay for themselves here, so
    // fall back to a bounded head/tail — biased to the tail, which is where failure summaries and
    // the verdict live — rather than to the passthrough that made this unbounded in the first
    // place.
    ShapedResult {
        output: bounded_tail_fallback(raw, &lines, &flagged, cap),
        truncated: true,
    }
}

fn passthrough(raw: &[u8]) -> ShapedResult {
    ShapedResult {
        output: raw.to_vec(),
        truncated: false,
    }
}

/// One fundable error region, and the sub-spans a summary bridge merged into it.
///
/// `parts` is in payload order and is **never empty**. It holds exactly one element — the whole
/// region — unless a bridge actually crossed a gap: overlapping and touching spans grow the part
/// they ran into, because that merge happens under every profile and is not a bridge's doing, while
/// only a real gap admitted by [`SUMMARY_BRIDGE_LINES`]/[`SUMMARY_BRIDGE_BYTES`] opens a new part.
///
/// So under every profile with `protect_failure_summary() == false`, `parts.len() == 1` for every
/// region without exception, and the fallback in step 2 that reads it is unreachable. That is the
/// property that makes this structure incapable of moving a generic-path byte, and it is structural
/// rather than tuned — `bridge_lines == 0` makes `next - end <= max_lines` false for every real gap.
struct Region {
    from: usize,
    to: usize,
    parts: Vec<(usize, usize)>,
}

/// The spans worth funding, merged and ordered **last first**.
///
/// Each flagged line contributes itself, [`CONTEXT_BEFORE`] lines of lead-in and its continuation
/// block; overlapping spans merge. Under `ShapeProfile::TestRunnerFailure` near-adjacent spans also
/// merge across a short bridge, which is what keeps a failure-summary block from being cut through
/// by a marker sitting on the handful of unflagged lines inside it.
///
/// **Each region remembers what it was bridged from**, because a bridge is a contiguity preference
/// and not a funding decision. A merged span is wider than its parts, a wider span is likelier to be
/// refused, and a refusal used to fall on the whole region at once — see [`Region`] and the fallback
/// in step 2 for the defect that produced and why the parts are what closes it.
fn error_regions(
    raw: &[u8],
    lines: &[(usize, usize)],
    flagged: &[bool],
    opts: &ShapeOpts,
) -> Vec<Region> {
    let (bridge_lines, bridge_bytes) = if opts.protect_failure_summary() {
        (SUMMARY_BRIDGE_LINES, SUMMARY_BRIDGE_BYTES)
    } else {
        (0, 0)
    };

    let mut spans: Vec<Region> = Vec::new();
    for (i, _) in flagged.iter().enumerate().filter(|(_, &f)| f) {
        let from = block_start(raw, lines, i);
        let to = block_end(raw, lines, i);
        match spans.last_mut() {
            Some(last) if bridgeable(lines, last.to, from, bridge_lines, bridge_bytes) => {
                if from <= last.to {
                    // Overlapping or touching. Every profile performs this merge, so it grows the
                    // part it ran into rather than opening a new one — otherwise a non-bridging
                    // profile would acquire a multi-part region and with it a behaviour change.
                    let part = last
                        .parts
                        .last_mut()
                        .expect("Region::parts is non-empty by construction");
                    part.0 = part.0.min(from);
                    part.1 = part.1.max(to);
                } else {
                    // A real gap, crossed only because this profile asked for bridging. Recorded as
                    // its own part so the funding loop can still reach the unbridged spans if the
                    // merged region turns out to be unaffordable as one unit.
                    last.parts.push((from, to));
                }
                last.to = last.to.max(to);
            }
            _ => spans.push(Region {
                from,
                to,
                parts: vec![(from, to)],
            }),
        }
    }
    spans.reverse();
    spans
}

/// Fund `from..to` as one whole span if the budget can hold it, reporting whether it did.
///
/// Two allowances, and they are the two the module doc describes: inside `cap`, or inside `ceiling`
/// — the per-region overrun taken rather than cutting one region in half. `false` means neither
/// applied, and the caller decides how to degrade.
fn fund_span(
    raw: &[u8],
    lines: &[(usize, usize)],
    keep: &mut [bool],
    flagged: &[bool],
    from: usize,
    to: usize,
    cap: usize,
) -> bool {
    let mut trial = keep.to_vec();
    trial[from..to].fill(true);
    let len = rendered_len(raw, lines, &trial, flagged);
    if len <= cap || len <= ceiling_of(cap) {
        keep.copy_from_slice(&trial);
        return true;
    }
    false
}

/// Whether a span ending at `end` and the next one starting at `next` should become one span.
/// Overlapping and touching spans always merge; a real gap merges only under a profile that asked
/// for bridging, and only when it is short by both measures.
fn bridgeable(
    lines: &[(usize, usize)],
    end: usize,
    next: usize,
    max_lines: usize,
    max_bytes: usize,
) -> bool {
    if next <= end {
        return true;
    }
    next - end <= max_lines && lines[next - 1].1 - lines[end].0 <= max_bytes
}

/// Where the lead-in to line `i` starts: [`CONTEXT_BEFORE`] lines back, stopping at a blank.
///
/// A blank line is a paragraph break, and context taken across one is context from a different
/// block. On real `cargo test` output that is not a nicety — the line before the blank above the
/// verdict is an 800-byte rustc invocation, and hauling it in as "context" for the verdict spends a
/// third of the budget on the one line nobody asked for.
fn block_start(raw: &[u8], lines: &[(usize, usize)], i: usize) -> usize {
    let mut from = i;
    while from > 0
        && i - from < CONTEXT_BEFORE
        && !detector::body_of(&raw[lines[from - 1].0..lines[from - 1].1]).is_empty()
    {
        from -= 1;
    }
    from
}

/// Where the error block introduced at line `i` stops. At least [`CONTEXT_AFTER`] lines — again
/// stopping at a paragraph break, for the reason given on [`block_start`] — then as far as the
/// block keeps continuing, capped at [`REGION_MAX_LINES`].
fn block_end(raw: &[u8], lines: &[(usize, usize)], i: usize) -> usize {
    let n = lines.len();
    let indent = detector::indent_of(&raw[lines[i].0..lines[i].1]);
    let limit = (i + 1 + REGION_MAX_LINES).min(n);
    let mut end = i + 1;
    for j in i + 1..(i + CONTEXT_AFTER + 1).min(n) {
        if detector::body_of(&raw[lines[j].0..lines[j].1]).is_empty() {
            break;
        }
        end = j + 1;
    }
    let mut j = i + 1;
    while j < limit {
        let line = &raw[lines[j].0..lines[j].1];
        if detector::body_of(line).is_empty() {
            // A blank line belongs to the block only if the block is already running and what
            // follows the blank continues it. Requiring the run to be established first is what
            // keeps a flagged line from reaching *across* a paragraph break into whatever happens
            // to be indented next — real cargo output puts its blank-separated `   Compiling` /
            // `     Running` progress block right after the test verdict, and it is not part of it.
            let next = j + 1;
            if j > i + 1
                && next < limit
                && continues_block(&raw[lines[next].0..lines[next].1], indent)
            {
                j = next + 1;
                end = end.max(j);
                continue;
            }
            break;
        }
        if !continues_block(line, indent) {
            break;
        }
        j += 1;
        end = end.max(j);
    }
    end
}

/// Whether `line` reads as a continuation of a block introduced at `parent_indent`.
///
/// Deeper indentation is the general signal, and requiring it to be *strictly* deeper is what
/// keeps this from running away: jest prints `  × failing` and `  ✓ passing` at the same indent, so
/// a flagged jest line stops at the next test rather than absorbing the suite. The literal shapes
/// are the diagnostic scaffolding that is not always indented.
///
/// **What this rule does and does not hold together, measured rather than assumed.** Strict-deeper
/// never fires at equal indent, so it is doing real work only for genuinely indented continuations:
/// Java `at …` frames, Rust backtrace frames, jest detail, go's `    file_test.go:42:` line,
/// pytest's traceback body. Flat same-indent blocks — npm's `npm ERR!` run, Maven's `[ERROR]` run,
/// a sequence of bare `error:` lines — are held together by each line being flagged in its own
/// right plus [`CONTEXT_AFTER`], **not** by this function. An earlier revision of this doc credited
/// npm and Maven to continuation; that was wrong, and a same-indent block with one unflagged line
/// in it keeps 3 of 4.
fn continues_block(line: &[u8], parent_indent: usize) -> bool {
    let body = detector::body_of(line);
    if body.is_empty() {
        return false;
    }
    detector::indent_of(line) > parent_indent
        || body.starts_with(b"at ")
        || body.starts_with(b"-->")
        || body.starts_with(b"|")
        || body.starts_with(b"= note:")
        || body.starts_with(b"= help:")
        // pytest renders the failing source line as `>       assert …` and every line of its
        // explanation as `E       …`, both at column 0. Without these two the line that says what
        // actually failed is elided and the reader is left with the tally.
        || body.starts_with(b"E ")
        || body.starts_with(b">")
        // pytest's per-test separator, `______ test_subtract ______`, which sits between the
        // `FAILURES` banner and the traceback it introduces.
        || body.starts_with(b"_")
}

/// Keep as much of `from..to`'s end as `cap` allows, walking backward from `to`. Sizing is done on
/// line bytes with room reserved for the markers the split introduces, so the loop does not
/// re-render per line; the repair afterwards is what makes the reserve an optimization rather than
/// a guess.
///
/// **Per-line, not cumulative-only, and the per-line bound is a fixed width share, not just
/// "whatever room happens to remain".** An earlier revision stopped outright the moment one line
/// didn't fit the remaining cumulative room, which meant a single oversized line — an 810 B
/// rustdoc invocation was the measured case — could fund nothing at all from the region, even
/// though smaller, more valuable lines further back (an assertion, a verdict) would have fit in
/// the same room had that one line been passed over.
///
/// A purely dynamic "skip if it doesn't fit what's left" rule is not enough either: walking
/// backward, a wide line encountered *early* in the walk (when `used` is still small) still gets
/// funded on nothing but the accident of where it sits in the region, at the expense of every
/// smaller line still ahead of it — the same failure mode wearing a subtler face, since it still
/// lets one ~800 B boilerplate line outbid several ~50-200 B assertion lines it happens to be
/// nearer to `to`. So the bound is **static**, extending the one width precedent this file already
/// has: [`anchor_is_affordable`] refuses to fund an anchor line wider than
/// `cap / ANCHOR_MAX_SHARE_DEN`, and a line here is refused on the identical rule — its width is
/// weighed against the whole budget, not against whatever happened to survive so far. Skipping
/// (rather than stopping) breaks the contiguous "suffix of the region" shape this function's name
/// describes, but [`walk`] never assumed contiguity — it renders whatever `keep` says, one
/// gap-marker per contiguous run of drops — so a region with a hole in it is exactly as renderable
/// as one without.
fn keep_region_tail(
    raw: &[u8],
    lines: &[(usize, usize)],
    keep: &mut [bool],
    flagged: &[bool],
    from: usize,
    to: usize,
    cap: usize,
) {
    let base = rendered_len(raw, lines, keep, flagged);
    let room = cap.saturating_sub(base + 2 * MARKER_BUDGET);
    let max_line = cap / ANCHOR_MAX_SHARE_DEN;
    let mut used = 0;
    let mut kept: Vec<usize> = Vec::new();
    for i in (from..to).rev() {
        let len = lines[i].1 - lines[i].0;
        if len > max_line || len > room - used {
            // Too wide outright, or too wide for what's left; skip it and keep walking backward
            // for a narrower line rather than abandoning everything still ahead of it in the
            // region, or letting it outbid several smaller lines on position alone.
            continue;
        }
        used += len;
        kept.push(i);
    }
    if kept.is_empty() {
        return;
    }
    for &i in &kept {
        keep[i] = true;
    }
    // The reserve is an estimate, so repair against the real render. Trim the earliest lines of
    // the region first — `kept` was built by a *backward* walk (`(from..to).rev()`), so its FIRST
    // element is the line nearest `to` and its LAST element is the one farthest from it. Iterating
    // `kept` in reverse therefore surrenders the lines farthest from `to` first and preserves the
    // end of the region, which is the whole point of this function. **The `.rev()` is load-bearing
    // and is not a redundant re-reversal:** dropping it would trim from `to` backwards, i.e. throw
    // away the assertion or verdict first — silently, since the region would still be non-empty.
    for &i in kept.iter().rev() {
        if rendered_len(raw, lines, keep, flagged) <= cap {
            break;
        }
        keep[i] = false;
    }
}

/// Grow the head and tail anchors outward, one line at a time, alternating and tail-first, until
/// each side's next line would break `cap`.
///
/// Re-rendering to measure is O(n) per step, but each side closes the first time it does not fit,
/// so the step count is bounded by what the budget can hold rather than by [`HEAD_LINES`].
fn expand_anchors(
    raw: &[u8],
    lines: &[(usize, usize)],
    keep: &mut [bool],
    flagged: &[bool],
    cap: usize,
) {
    let n = lines.len();
    let head_limit = HEAD_LINES.min(n);
    let tail_start = n.saturating_sub(TAIL_LINES);
    let (mut head_open, mut tail_open) = (true, true);
    let mut take_tail = true;
    let (mut h, mut t) = (0usize, n);

    while head_open || tail_open {
        // Lines already funded cost nothing to pass over.
        while h < head_limit && keep[h] {
            h += 1;
        }
        while t > tail_start && keep[t - 1] {
            t -= 1;
        }
        let head_avail = head_open && h < head_limit && h < t;
        let tail_avail = tail_open && t > tail_start && t > h;

        let (idx, is_tail) = if tail_avail && (take_tail || !head_avail) {
            (t - 1, true)
        } else if head_avail {
            (h, false)
        } else {
            break;
        };

        keep[idx] = true;
        if rendered_len(raw, lines, keep, flagged) > cap {
            keep[idx] = false;
            if is_tail {
                tail_open = false;
            } else {
                head_open = false;
            }
            continue;
        }
        take_tail = !take_tail;
    }
}

/// Whether line `i` is cheap enough to be funded as an anchor. See [`ANCHOR_MAX_SHARE_DEN`].
fn anchor_is_affordable(lines: &[(usize, usize)], i: usize, cap: usize) -> bool {
    lines[i].1 - lines[i].0 <= cap / ANCHOR_MAX_SHARE_DEN
}

/// The last resort: the first line, then as much of the tail as `cap` allows. Reached only when
/// the marker-based shaping could not shrink the payload at all and the payload is over the cap.
///
/// The head anchor is subject to the same affordability rule as everywhere else — this function is
/// named for the tail, and seeding an unaffordable head here would be the one place that quietly
/// spent the tail's budget on the head.
fn bounded_tail_fallback(
    raw: &[u8],
    lines: &[(usize, usize)],
    flagged: &[bool],
    cap: usize,
) -> Vec<u8> {
    let n = lines.len();
    let mut keep = vec![false; n];
    keep[0] = anchor_is_affordable(lines, 0, cap);
    for i in (1..n).rev() {
        keep[i] = true;
        if rendered_len(raw, lines, &keep, flagged) > cap {
            keep[i] = false;
            break;
        }
    }
    assemble(raw, lines, &keep, flagged)
}

/// Newline-inclusive `(start, end)` byte ranges, one per line, via `memchr`.
fn line_ranges(raw: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < raw.len() {
        let end = match memchr::memchr(b'\n', &raw[pos..]) {
            Some(p) => pos + p + 1,
            None => raw.len(),
        };
        out.push((pos, end));
        pos = end;
    }
    out
}

/// Emit the shaped result as a sequence of byte chunks: kept lines verbatim, and one marker per
/// contiguous run of dropped lines. Shared by the measuring pass and the building pass so the two
/// can never disagree about what the output would be.
///
/// A gap whose marker would be at least as large as the lines it replaces is emitted verbatim
/// instead. That is the per-gap form of `dedup`'s honesty gate, and it is what makes
/// `output.len() <= raw.len()` structural rather than a check bolted on at the end.
fn walk<F: FnMut(&[u8])>(
    raw: &[u8],
    lines: &[(usize, usize)],
    keep: &[bool],
    flagged: &[bool],
    mut emit: F,
) {
    let n = lines.len();
    let mut i = 0;
    while i < n {
        if keep[i] {
            emit(&raw[lines[i].0..lines[i].1]);
            i += 1;
            continue;
        }
        let from = i;
        while i < n && !keep[i] {
            i += 1;
        }
        let span = &raw[lines[from].0..lines[i - 1].1];
        let m = marker(raw, lines, flagged, from, i);
        if m.len() < span.len() {
            emit(&m);
        } else {
            emit(span);
        }
    }
}

fn assemble(
    raw: &[u8],
    lines: &[(usize, usize)],
    keep: &[bool],
    flagged: &[bool],
) -> Vec<u8> {
    let mut output = Vec::with_capacity(raw.len().min(64 * 1024));
    walk(raw, lines, keep, flagged, |chunk| {
        output.extend_from_slice(chunk)
    });
    output
}

fn rendered_len(
    raw: &[u8],
    lines: &[(usize, usize)],
    keep: &[bool],
    flagged: &[bool],
) -> usize {
    let mut total = 0;
    walk(raw, lines, keep, flagged, |chunk| total += chunk.len());
    total
}

/// The elision marker for dropped lines `from..to`. States the exact line and byte counts and what
/// the detector found in the region — the reader is told what went and on what grounds, never just
/// "...".
///
/// The claim is **conditional on the gap's actual contents**. "No error signal detected" over a gap
/// holding flagged lines is the one thing this marker must never say: it is a positive instruction
/// not to run the recovery fetch, on the one region where the fetch is worth running. When error
/// content was dropped to fit the budget the marker says that instead, and counts it.
///
/// The marker takes its line ending from the region it replaces, not a hardcoded `\n`: the corpus
/// is Windows-captured and plenty of real output is CRLF, and switching convention mid-stream is
/// its own small corruption (same rule as `stages::dedup`).
fn marker(
    raw: &[u8],
    lines: &[(usize, usize)],
    flagged: &[bool],
    from: usize,
    to: usize,
) -> Vec<u8> {
    let elided_lines = to - from;
    let elided_bytes = lines[to - 1].1 - lines[from].0;
    let dropped_errors = flagged[from..to].iter().filter(|&&f| f).count();
    let first = &raw[lines[from].0..lines[from].1];
    let ending: &[u8] = if first.ends_with(b"\r\n") { b"\r\n" } else { b"\n" };

    let claim = match dropped_errors {
        0 => "no error signal detected".to_string(),
        1 => "including 1 error line dropped to fit the budget".to_string(),
        k => format!("including {k} error lines dropped to fit the budget"),
    };
    let mut m = format!(
        "[manifold: {elided_lines} lines / {elided_bytes} bytes elided, {claim} — recoverable via buffer store]"
    )
    .into_bytes();
    m.extend_from_slice(ending);
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShapeProfile;

    fn opts(max_shaped_bytes: usize) -> ShapeOpts {
        ShapeOpts {
            max_shaped_bytes,
            ..ShapeOpts::default()
        }
    }

    fn lines_of(n: usize, prefix: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        for i in 0..n {
            buf.extend_from_slice(format!("{prefix}{i}\n").as_bytes());
        }
        buf
    }

    /// `total` lines of ordinary build output with every `every`-th line an error. `every == 1`
    /// makes the whole payload error content.
    fn payload_with_error_density(total: usize, every: usize) -> Vec<u8> {
        let mut raw = Vec::with_capacity(total * 34);
        for i in 0..total {
            if i % every == 0 {
                raw.extend_from_slice(format!("error: step {i} did not complete\n").as_bytes());
            } else {
                raw.extend_from_slice(format!("ordinary build line {i} compiling\n").as_bytes());
            }
        }
        raw
    }

    /// A 541-line zero-exit suite run with `1`-in-`density` error lines, a command echo first and
    /// a verdict last. `anchor_pad` widens both anchors by that many bytes, which is how the same
    /// payload exercises the affordable and unaffordable cases.
    fn suite_payload(
        density: Option<usize>,
        echo: &str,
        head_pad: usize,
        tail_pad: usize,
    ) -> Vec<u8> {
        let mut raw = format!("{echo}{}\n", "-".repeat(head_pad)).into_bytes();
        for i in 0..539 {
            if density.is_some_and(|d| i % d == 0) {
                raw.extend_from_slice(format!("error: step {i} failed\n").as_bytes());
            } else {
                raw.extend_from_slice(format!("progress line {i}\n").as_bytes());
            }
        }
        raw.extend_from_slice(
            format!("suite finished with 0 blocking problems{}\n", "-".repeat(tail_pad)).as_bytes(),
        );
        raw
    }

    /// The `E` run is eight lines because that is what a real assertion diff looks like, and
    /// because a two-line `E` run is shorter than one marker: the per-gap honesty gate emits it
    /// verbatim, and `continues_block`'s `E ` shape stops being load-bearing. Bite-check found
    /// that; a fixture that cannot fail without the rule is not testing the rule.
    const PYTEST_BLOCK_RENDERED: [&str; 18] = [
        "=================================== FAILURES ===================================",
        "________________________________ test_subtract _________________________________",
        "",
        "    def test_subtract():",
        ">       assert subtract(3, 1) == 2",
        "E       assert 1 == 2",
        "E        +  where 1 = subtract(3, 1)",
        "E        +    where subtract = module_under_test.subtract",
        "E        +  and   2 = expected_difference(3, 1)",
        "E        +    where expected_difference = module_under_test.expected_difference",
        "E        assert left == right",
        "E        E   left  = 1",
        "E        E   right = 2",
        "",
        "tests/test_a.py:7: AssertionError",
        "=========================== short test summary info ============================",
        "FAILED tests/test_a.py::test_subtract - assert 1 == 2",
        "1 failed, 3 passed in 0.03s",
    ];

    /// A 300-line zero-exit pytest wrapper with a real failure block in the middle, rendered the
    /// way pytest actually renders one.
    fn pytest_wrapper_payload() -> Vec<u8> {
        let mut raw = Vec::new();
        for i in 0..150 {
            raw.extend_from_slice(
                format!("[setup {i}] collecting fixtures for the suite\n").as_bytes(),
            );
        }
        for line in PYTEST_BLOCK_RENDERED {
            raw.extend_from_slice(line.as_bytes());
            raw.push(b'\n');
        }
        for i in 0..150 {
            raw.extend_from_slice(
                format!("[teardown {i}] removing temporary directories\n").as_bytes(),
            );
        }
        raw.extend_from_slice(b"wrapper: suite attempted, exiting 0\n");
        raw
    }

    fn count_flagged(raw: &[u8]) -> usize {
        raw.split_inclusive(|&b| b == b'\n')
            .filter(|l| detector::is_error_line(l))
            .count()
    }

    /// A zero-exit wrapper that runs two suites: the first one fails, the second passes, and the
    /// script exits 0. The failure block therefore sits in the *middle* of the payload — outside
    /// either anchor's reach, so what happens to it is decided by region funding alone — and it
    /// carries six lines of the failing test's own captured stdout. Those six lines have no error
    /// signal and no indentation, so nothing but the profile keeps them from being elided out of
    /// the middle of the summary.
    fn test_runner_payload() -> Vec<u8> {
        let mut raw = Vec::new();
        for i in 0..200 {
            raw.extend_from_slice(format!("test suite_a::case_{i:03} ... ok\n").as_bytes());
        }
        for line in [
            "",
            "failures:",
            "",
            "---- case_137 stdout ----",
            "thread 'case_137' panicked at src/lib.rs:88:5:",
            "assertion `left == right` failed: SUMMARY_TAG_5b1",
            "  left: 1",
            " right: 2",
        ] {
            raw.extend_from_slice(line.as_bytes());
            raw.push(b'\n');
        }
        for i in 0..6 {
            raw.extend_from_slice(
                format!("captured stdout {i} from the case under test\n").as_bytes(),
            );
        }
        raw.extend_from_slice(b"test result: FAILED. 199 passed; 1 failed; 0 ignored\n");
        for i in 0..200 {
            raw.extend_from_slice(format!("test suite_b::case_{i:03} ... ok\n").as_bytes());
        }
        raw.extend_from_slice(b"wrapper: both suites attempted, exiting 0\n");
        raw
    }

    fn read_fixture(kind: &str, name: &str) -> Vec<u8> {
        let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../../bench/");
        let mut raw = std::fs::read(format!("{base}{kind}/{name}/raw.stdout.txt"))
            .unwrap_or_else(|e| panic!("{kind}/{name} stdout: {e}"));
        raw.extend_from_slice(
            &std::fs::read(format!("{base}{kind}/{name}/raw.stderr.txt"))
                .unwrap_or_else(|e| panic!("{kind}/{name} stderr: {e}")),
        );
        raw
    }

    // --- retention: the acceptance criterion --------------------------------------------

    /// The 1.4e gate, measured directly through this stage rather than through the composed
    /// pipeline (which does not include it until 1.6): every marker text in
    /// `bench/injected-errors/markers.json` survives truncation, at every position.
    #[test]
    fn every_injected_marker_survives_truncation() {
        let cases: [(&str, &[&str]); 4] = [
            (
                "cargo-test-long",
                &[
                    "test test_010_marker_early ... FAILED",
                    "test test_120_marker_mid ... FAILED",
                    "test test_230_marker_late ... FAILED",
                ],
            ),
            (
                "jest-test-long",
                &[
                    "  × t010_marker_early (1 ms)",
                    "  × t120_marker_mid",
                    "  × t230_marker_late (1 ms)",
                ],
            ),
            (
                "docker-build-fail",
                &["MARKER_EARLY_LAYER_OK_9d1c", "MARKER_FAIL_LAYER_b48e"],
            ),
            ("git-fail", &["MARKER_GIT_FAIL_a12f"]),
        ];

        for (fixture, markers) in cases {
            let raw = read_fixture("injected-errors", fixture);
            let shaped = truncate(&raw, &ShapeOpts::default());
            let text = String::from_utf8_lossy(&shaped.output);
            for m in markers {
                assert!(text.contains(m), "{fixture}: marker dropped — {m:?}");
            }
        }
    }

    /// The mid-position marker is the one the content-blind P0 backstop provably drops (see
    /// markers.json's `why_mid_is_at_risk`). Asserted on its own so a regression here cannot hide
    /// behind the early/late markers passing.
    ///
    /// The precondition used to be "`crate::shape` drops this", which was a live check while
    /// `crate::shape` *was* the backstop. Task 1.6 composed the pipeline, so that call now routes
    /// through this very stage and the check would assert the opposite of what 1.6 delivers. It is
    /// replaced by the property it was standing in for: the marker sits in the region a fixed
    /// 80-line head and 80-line tail cannot reach, so retaining it cannot be an accident of
    /// position.
    #[test]
    fn the_mid_marker_p0_drops_is_retained() {
        let raw = read_fixture("injected-errors", "cargo-test-long");
        const P0_HEAD_TAIL_LINES: usize = 80;
        let all: Vec<&[u8]> = raw.split_inclusive(|&b| b == b'\n').collect();
        let at = all
            .iter()
            .position(|l| detector::body_of(l).starts_with(b"test test_120_marker_mid ... FAILED"))
            .expect("fixture must contain the mid marker");
        assert!(
            at >= P0_HEAD_TAIL_LINES && at < all.len() - P0_HEAD_TAIL_LINES,
            "precondition: the marker must sit where a content-blind head/tail cut drops it \
             (line {at} of {})",
            all.len()
        );
        let shaped = truncate(&raw, &ShapeOpts::default());
        assert!(shaped.truncated);
        assert!(String::from_utf8_lossy(&shaped.output)
            .contains("test test_120_marker_mid ... FAILED"));
    }

    /// Retention must not depend on where in the payload the error sits. Synthetic so the error
    /// can be placed at an exact index, which real fixtures cannot do.
    #[test]
    fn an_error_at_any_position_survives() {
        for pos in [0, 1, 100, 250, 499] {
            let mut raw = Vec::new();
            for i in 0..500 {
                if i == pos {
                    raw.extend_from_slice(b"error: the one line that matters\n");
                } else {
                    raw.extend_from_slice(format!("ordinary log line {i}\n").as_bytes());
                }
            }
            let shaped = truncate(&raw, &opts(1024));
            assert!(
                String::from_utf8_lossy(&shaped.output).contains("the one line that matters"),
                "error at line {pos} was dropped"
            );
        }
    }

    /// When the error content cannot all fit, the stage ranks and drops rather than giving up.
    /// The *last* failures survive — a failure summary is conventionally last — a deep-middle one
    /// is elided, and the result still respects the cap.
    ///
    /// This replaces an assertion that every one of these thirty error lines survived a 64-byte
    /// budget. It did, by ignoring the budget; that is the unbounded behavior finding #1 named.
    ///
    /// The dropped probe is number **150**, not number 0. Gap 20's fix means step 2 no longer
    /// stops the instant one region is fully funded and step 3 (anchor expansion) always runs —
    /// so on this fixture the head anchor's own outward growth reaches as far as line 1, "error:
    /// failure number 0", for free, on room that has nothing to do with region ranking. That is
    /// the fix working, not the fix failing: the claim under test is about *ranking*, and 150 is
    /// far enough from both anchors that only ranking — never anchor adjacency — decides whether
    /// it survives.
    #[test]
    fn error_regions_are_ranked_and_dropped_not_abandoned() {
        let mut raw = Vec::new();
        for i in 0..300 {
            raw.extend_from_slice(format!("noise line {i}\n").as_bytes());
            if i % 10 == 0 {
                raw.extend_from_slice(format!("error: failure number {i}\n").as_bytes());
            }
        }
        let shaped = truncate(&raw, &opts(512));
        let text = String::from_utf8_lossy(&shaped.output);

        assert!(shaped.truncated);
        assert!(shaped.output.len() <= 512 * OVERRUN_NUM / OVERRUN_DEN);
        assert!(
            text.contains("error: failure number 290"),
            "the last failure must be the one that survives"
        );
        assert!(
            !text.contains("error: failure number 150\n"),
            "a deep-middle failure must be the one dropped, at this budget"
        );
        assert!(
            text.contains("error lines dropped to fit the budget"),
            "and the marker over the dropped ones must say so"
        );
    }

    /// Gap 20, fault 1, pinned directly: a single very wide line inside an oversized region must
    /// not starve every smaller, more valuable line around it. Mirrors the measured shape from
    /// markers.json — an ~800 B `Running` invocation sitting next to a short assertion, inside the
    /// region highest-priority funding reaches first, at a budget where the whole region has to be
    /// split. Before the fix, `keep_region_tail`'s backward walk hit the wide line, found it wider
    /// than the room its cumulative check had left, and `break` — returning zero lines from the
    /// region even though the short assertion beside it would have fit on its own.
    #[test]
    fn a_wide_line_inside_an_oversized_region_does_not_starve_its_neighbors() {
        let mut raw = Vec::new();
        for i in 0..300 {
            raw.extend_from_slice(format!("filler line {i}\n").as_bytes());
        }
        raw.extend_from_slice(b"error: build failed\n");
        raw.extend_from_slice(b"short assertion: value was WRONG_VALUE_9f2\n");
        raw.extend_from_slice(format!("running command: {}\n", "x".repeat(800)).as_bytes());
        for i in 0..300 {
            raw.extend_from_slice(format!("trailing filler {i}\n").as_bytes());
        }

        let shaped = truncate(&raw, &opts(700));
        let text = String::from_utf8_lossy(&shaped.output);
        assert!(
            shaped.output.len() <= 700 * OVERRUN_NUM / OVERRUN_DEN,
            "over the ceiling: {} bytes",
            shaped.output.len()
        );
        assert!(
            text.contains("WRONG_VALUE_9f2"),
            "a short, valuable line must survive rather than be starved by the wide one"
        );
        assert!(
            !text.contains(&"x".repeat(800)),
            "an 800 B line must not be funded whole against a 700 B cap"
        );
    }

    /// The other half of fault 1's fix, isolated: a *dynamic-only* "skip if it doesn't fit what's
    /// left" rule is not sufficient on its own, and this is the test that tells the two apart. The
    /// wide line here sits early in the backward walk, while room is still large — a purely
    /// dynamic check funds it anyway (on the accident of *where* it sits, not because it is cheap)
    /// and only then runs out of room for two small, valuable lines still ahead of it. The static
    /// `cap / ANCHOR_MAX_SHARE_DEN` bound rejects the wide line outright, on width alone,
    /// regardless of how much room happens to remain at that point in the walk.
    #[test]
    fn a_wide_line_is_rejected_on_width_alone_not_on_leftover_room() {
        let mut raw = Vec::new();
        for i in 0..300 {
            raw.extend_from_slice(format!("filler line {i}\n").as_bytes());
        }
        for i in 0..20 {
            raw.extend_from_slice(
                format!("error: bulk padding line {i} to force a split\n").as_bytes(),
            );
        }
        raw.extend_from_slice(b"error: build failed\n");
        raw.extend_from_slice(b"error: AAA_TAG_2b1 detail\n");
        raw.extend_from_slice(b"error: BBB_TAG_4d3 detail\n");
        raw.extend_from_slice(format!("error: {}\n", "x".repeat(300)).as_bytes());
        raw.extend_from_slice(b"error: CCC_TAG_6f5 detail\n");
        raw.extend_from_slice(b"error: DDD_TAG_8h7 detail\n");
        for i in 0..300 {
            raw.extend_from_slice(format!("trailing filler {i}\n").as_bytes());
        }

        let shaped = truncate(&raw, &opts(890));
        let text = String::from_utf8_lossy(&shaped.output);
        assert!(
            shaped.output.len() <= 890 * OVERRUN_NUM / OVERRUN_DEN,
            "over the ceiling: {} bytes",
            shaped.output.len()
        );
        for tag in ["AAA_TAG_2b1", "BBB_TAG_4d3", "CCC_TAG_6f5", "DDD_TAG_8h7"] {
            assert!(
                text.contains(tag),
                "{tag} must survive — a wide line earlier in the walk must not be funded ahead \
                 of it on room that happened to still be large at that point"
            );
        }
        assert!(
            !text.contains(&"x".repeat(300)),
            "the wide line must be rejected on width alone"
        );
    }

    /// Gap 20, fault 2, pinned directly: a lower-priority region must still be evaluated after a
    /// higher-priority one needed `keep_region_tail`'s split. Before the fix, the loop's
    /// `exhausted = true; break;` fired the moment ANY region required splitting, abandoning every
    /// region still to come — panic blocks included — without ever measuring whether room
    /// remained for them. The mid-payload probe sits well outside either anchor's 80-line reach,
    /// so its retention can only be explained by ranking continuing past the split, not by anchor
    /// expansion picking it up for free.
    #[test]
    fn a_lower_priority_region_is_still_evaluated_after_a_split() {
        let mut raw = Vec::new();
        for i in 0..300 {
            raw.extend_from_slice(format!("filler line {i}\n").as_bytes());
        }
        raw.extend_from_slice(b"error: a mid-payload failure MID_TAG_71c\n");
        for i in 0..300 {
            raw.extend_from_slice(format!("more filler line {i}\n").as_bytes());
        }
        for i in 0..20 {
            raw.extend_from_slice(
                format!(
                    "error: trailing failure {i} with substantial padding padding padding padding\n"
                )
                .as_bytes(),
            );
        }

        let shaped = truncate(&raw, &opts(700));
        let text = String::from_utf8_lossy(&shaped.output);
        assert!(
            shaped.output.len() <= 700 * OVERRUN_NUM / OVERRUN_DEN,
            "over the ceiling: {} bytes",
            shaped.output.len()
        );
        assert!(
            text.contains("MID_TAG_71c"),
            "a lower-priority region must still be funded once the highest-priority one needed \
             splitting, rather than the whole pass aborting on the first split"
        );
    }

    /// Gap 20, fault 2, **half (b)** — the half that had no test at all until the gate found it.
    ///
    /// Fault 2's fix is two changes, not one: the step-2 loop stopped aborting (covered by
    /// [`a_lower_priority_region_is_still_evaluated_after_a_split`]) *and* step 3's
    /// [`expand_anchors`] call stopped being gated on the loop having finished cleanly. The second
    /// half reverts in complete silence: re-gating `expand_anchors` behind the old `if !exhausted`
    /// while leaving the loop continuing kept the whole workspace green, and gave a seventh of the
    /// budget back on the real fixtures. Nothing saw it, because every size assertion in this
    /// module was an *upper* bound — see [`the_single_mid_fixture_keeps_the_budget_it_reclaimed`]
    /// for the same point made against a real payload.
    ///
    /// The payload is built so that the three funding mechanisms are separable by inspection:
    /// - line 0 is the command echo — funded by step 1, present in every state;
    /// - `filler line 299` is the region's one line of lead-in context — funded by step 2, so it is
    ///   present in every state too and is deliberately *not* the probe;
    /// - the `HEAD_TAG_*` lines sit at indices 1.. — no error signal, outside every error region,
    ///   inside [`HEAD_LINES`] reach. **Nothing but head expansion can fund them.**
    ///
    /// The trailing region is ~3 KB against a 700 B cap, so it cannot be held at any allowance and
    /// [`keep_region_tail`] must split it. The split marker is asserted first as a *precondition*:
    /// it is present in both the fixed and the re-gated state, so it proves the mechanism under
    /// test was actually reached rather than standing in as the discriminator itself.
    ///
    /// Measured band, both states built and run (`\n` is written by this fixture, so the numbers
    /// are the same on every platform): fixed **673 B**, re-gated **407 B**, and `HEAD_TAG_00`
    /// present vs absent. The byte floor below is the midpoint of `(407, 673]`, 133 B clear of
    /// either side — computed from the two measurements, not picked.
    #[test]
    fn anchor_expansion_still_runs_after_a_region_had_to_be_split() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"cmd: cargo test --workspace\n");
        for i in 0..40 {
            raw.extend_from_slice(format!("HEAD_TAG_{i:02} setting up the run\n").as_bytes());
        }
        for i in 0..300 {
            raw.extend_from_slice(format!("filler line {i}\n").as_bytes());
        }
        for i in 0..40 {
            raw.extend_from_slice(
                format!(
                    "error: trailing failure {i:02} with substantial padding padding padding\n"
                )
                .as_bytes(),
            );
        }

        let shaped = truncate(&raw, &opts(700));
        let text = String::from_utf8_lossy(&shaped.output);

        assert!(
            text.contains("error lines dropped to fit the budget"),
            "precondition: the trailing region must have been SPLIT, so that the gate this test \
             exists to pin — step 3 running after a split — is actually reached"
        );
        assert!(
            text.contains("HEAD_TAG_00"),
            "anchor expansion must still run after a region was split: HEAD_TAG_00 is outside \
             every error region and outside step 1's one-line anchor, so only expansion can fund it"
        );
        assert!(
            shaped.output.len() >= 540,
            "under-utilisation: {} bytes of a 700 B budget — expansion gave the reclaimed budget \
             back (measured 673 B fixed, 407 B with step 3 re-gated)",
            shaped.output.len()
        );
        assert!(
            shaped.output.len() <= 700 * OVERRUN_NUM / OVERRUN_DEN,
            "over the ceiling: {} bytes",
            shaped.output.len()
        );
    }

    // --- budget -------------------------------------------------------------------------

    #[test]
    fn error_free_payload_is_truncated_within_budget() {
        let raw = lines_of(500, "ordinary build line ");
        let shaped = truncate(&raw, &opts(2048));
        assert!(shaped.truncated);
        assert!(
            shaped.output.len() <= 2048,
            "over budget: {} bytes",
            shaped.output.len()
        );
    }

    #[test]
    fn head_and_tail_anchors_are_both_present_after_truncation() {
        let raw = lines_of(500, "l");
        let shaped = truncate(&raw, &opts(2048));
        let text = String::from_utf8(shaped.output).unwrap();
        assert!(text.starts_with("l0\n"), "head anchor missing");
        assert!(text.ends_with("l499\n"), "tail anchor missing");
        assert!(text.contains("[manifold: "), "no elision marker");
    }

    /// Finding #6: the only anchor test used an error-free payload, and on an error-bearing one
    /// both anchors could vanish — a 541-line payload with 40 error lines shaped to output whose
    /// first *and* last lines were elision markers, losing the command echo and the verdict.
    /// Affordable anchors are now funded before anything else, so this holds at any density and
    /// budget.
    #[test]
    fn anchors_survive_an_error_bearing_payload() {
        for (density, cap) in [(4, 256), (7, 512), (13, 2048), (1, 512)] {
            let raw = suite_payload(Some(density), "$ ./run-suite.sh --all", 0, 0);
            let text = String::from_utf8(truncate(&raw, &opts(cap)).output).unwrap();
            assert_eq!(
                text.lines().next().unwrap(),
                "$ ./run-suite.sh --all",
                "1-in-{density}/{cap}: head"
            );
            assert_eq!(
                text.lines().next_back().unwrap(),
                "suite finished with 0 blocking problems",
                "1-in-{density}/{cap}: tail"
            );
        }
    }

    /// The other half of the same claim, and the half the narrow-line sweep above could not see.
    ///
    /// An anchor is a line like any other: one wider than a quarter of the budget is elided rather
    /// than funded, at **both** ends. The asymmetry this replaces is what let the head grow without
    /// limit (finding #1) while the tail was dropped in silence (finding #2). What must hold is
    /// that the elision is *marked* — the reader is told the echo went, not left to infer it.
    ///
    /// The ends are padded **independently**, and the widths and densities here were chosen by
    /// bite-check rather than by eye. A first version used 4,000 bytes at both ends and passed
    /// even with the width rule reverted, because at that width an unconditional anchor blows past
    /// the ceiling and `bounded_tail_fallback` catches it anyway — the test was exercising the
    /// safety net, not the rule. 2,400 bytes sits in the band where an unconditional anchor still
    /// *fits* the 2,560-byte ceiling, which is exactly where the old code returned an over-cap
    /// result instead of falling back — 2,300 rather than 2,400 because at 2,400 the anchor plus a
    /// marker plus the other anchor comes to 2,567, seven bytes past the ceiling, and the fallback
    /// takes over again. The error-free row (`None`) is what makes the *tail* side discriminating:
    /// with error regions competing for the budget the result lands past the ceiling and the
    /// fallback rescues it regardless of the rule.
    #[test]
    fn unaffordable_anchors_are_elided_and_marked_at_both_ends() {
        let cap = 2048;
        for (head_pad, tail_pad) in [(2_300, 0), (0, 2_300), (4_000, 4_000)] {
            for density in [Some(4), Some(13), None] {
                let raw = suite_payload(density, "$ ./run-suite.sh --all", head_pad, tail_pad);
                let shaped = truncate(&raw, &opts(cap));
                let at = format!("head_pad={head_pad} tail_pad={tail_pad} density={density:?}");
                assert!(shaped.truncated, "{at}: passthrough");
                assert!(
                    shaped.output.len() <= cap * OVERRUN_NUM / OVERRUN_DEN,
                    "{at}: {} bytes",
                    shaped.output.len()
                );
                let text = String::from_utf8(shaped.output).unwrap();
                if head_pad > cap / ANCHOR_MAX_SHARE_DEN {
                    assert!(
                        text.lines().next().unwrap().starts_with("[manifold: "),
                        "{at}: an unaffordable head must be elided AND marked"
                    );
                }
                if tail_pad > cap / ANCHOR_MAX_SHARE_DEN {
                    assert!(
                        text.lines().next_back().unwrap().starts_with("[manifold: "),
                        "{at}: an unaffordable tail must be elided AND marked"
                    );
                }
            }
        }
    }

    /// `bounded_tail_fallback` is the one place the head could still have been funded unchecked,
    /// and with the width rule in place it is defensive code the composed path no longer reaches:
    /// an unkept wide head always makes its gap's marker the cheaper option, so `walk` shrinks the
    /// payload and the fallback is never entered. Called directly rather than left uncovered, so
    /// the symmetry is asserted somewhere rather than only claimed in a comment.
    #[test]
    fn the_last_resort_fallback_does_not_fund_an_unaffordable_head() {
        let mut raw = vec![b'x'; 3_000];
        raw.push(b'\n');
        raw.extend_from_slice(&lines_of(10, "short line "));
        let lines = line_ranges(&raw);
        let flagged = vec![false; lines.len()];

        let out = bounded_tail_fallback(&raw, &lines, &flagged, 2048);
        assert!(out.len() <= 2048, "{} bytes", out.len());
        assert!(String::from_utf8_lossy(&out).starts_with("[manifold: "));
    }

    /// Finding #1, the measured shape of it. A wide **first** line was the one position that
    /// escaped the cap, and it escaped proportionally: 100 KB in, 100,102 B out against a 2 KB cap;
    /// 5 MB in, 5,000,102 B out — 2,441×. Mid-payload and last-line placements of the same line
    /// were already bounded, which is what pinned the cause to `keep[0]`.
    ///
    /// Asserted against **`max_shaped_bytes` itself, not the ceiling**. The 25% allowance exists
    /// only for not splitting an error region mid-way, and this payload has no error content at
    /// all, so it has no claim on it. Asserting the ceiling here let the 2,400-byte row through at
    /// 2,533 B — over cap, under ceiling — which is the band the width rule exists for and the one
    /// band `bounded_tail_fallback` never sees. Found by bite-check.
    #[test]
    fn a_wide_first_line_cannot_escape_the_cap() {
        for width in [2_400usize, 2_600, 5_000, 20_000, 100_000, 5_000_000] {
            let mut raw = vec![b'x'; width];
            raw.push(b'\n');
            raw.extend_from_slice(&lines_of(400, "ordinary build line "));
            raw.extend_from_slice(b"build finished with 0 problems\n");

            let shaped = truncate(&raw, &ShapeOpts::default());
            assert!(shaped.truncated, "{width}-byte first line: passthrough");
            assert!(
                shaped.output.len() <= 2048,
                "{width}-byte first line shaped to {} bytes — over the 2048-byte cap",
                shaped.output.len()
            );
        }
    }

    /// Finding #2 in the shape that made it matter: a zero-exit build script whose first line is a
    /// long `java -cp` echo and whose last line is the only `[ERROR]` in the payload. The head is
    /// unaffordable; the tail must not be what pays for it.
    ///
    /// The classpath length puts the head in the band where an unconditional anchor would still
    /// fit the ceiling; at 4 KB the result overshoots, `bounded_tail_fallback` rescues it, and the
    /// test stops discriminating between the rule and the safety net.
    #[test]
    fn a_wide_head_anchor_does_not_cost_the_tail_its_place() {
        let mut raw = format!(
            "$ java -cp {} com.acme.Build\n",
            "lib/some-artifact-name.jar:".repeat(85)
        )
        .into_bytes();
        raw.extend_from_slice(&lines_of(400, "[INFO] compiling module "));
        raw.extend_from_slice(b"[ERROR] Failed to execute goal: 1 module did not compile\n");

        let shaped = truncate(&raw, &ShapeOpts::default());
        assert!(shaped.output.len() <= 2048 * OVERRUN_NUM / OVERRUN_DEN);
        let text = String::from_utf8(shaped.output).unwrap();
        assert_eq!(
            text.lines().next_back().unwrap(),
            "[ERROR] Failed to execute goal: 1 module did not compile",
            "the verdict — and the only error line — was dropped to pay for the head"
        );
        assert!(
            text.lines().next().unwrap().starts_with("[manifold: "),
            "the unaffordable head must be elided and marked"
        );
    }

    /// A generous budget reproduces the P0 backstop's shape: the first 80 and last 80 lines, one
    /// marker between them. This is what makes 1.6's swap of `shape::shape` for this stage a
    /// superset rather than a behavior change.
    #[test]
    fn a_generous_budget_reproduces_the_p0_head_tail_shape() {
        let raw = lines_of(500, "l");
        let shaped = truncate(&raw, &opts(1024 * 1024));
        let text = String::from_utf8(shaped.output).unwrap();
        let out: Vec<&str> = text.lines().collect();
        assert_eq!(out.len(), HEAD_LINES + 1 + TAIL_LINES);
        assert_eq!(out[0], "l0");
        assert_eq!(out[HEAD_LINES - 1], format!("l{}", HEAD_LINES - 1));
        assert!(out[HEAD_LINES].starts_with("[manifold: "));
        assert!(out[HEAD_LINES].contains(&format!("{} lines", 500 - HEAD_LINES - TAIL_LINES)));
        assert_eq!(out[out.len() - 1], "l499");
    }

    // --- passthrough ---------------------------------------------------------------------

    #[test]
    fn below_threshold_is_byte_identical_passthrough() {
        let raw = lines_of(150, "l");
        let shaped = truncate(&raw, &ShapeOpts::default());
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    /// Sub-line truncation is out of scope (see `MIN_LINES`): one enormous line passes through
    /// rather than being torn.
    #[test]
    fn one_enormous_line_is_passthrough() {
        let raw = "x".repeat(64 * 1024).into_bytes();
        let shaped = truncate(&raw, &opts(2048));
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    /// Every line flagged used to mean "nothing is droppable, hand back the input" — which is how
    /// a 3.2 MB all-error payload passed through untouched. It is still true that nothing here can
    /// be dropped *without loss*; it is not true that handing back 3.2 MB delivers any of it, since
    /// Claude Code cuts anything that large to a blind 2 KB head. So the cap holds and the marker
    /// is honest about what went.
    #[test]
    fn an_all_error_payload_is_capped_not_passed_through() {
        let mut raw = Vec::new();
        for i in 0..300 {
            raw.extend_from_slice(format!("error: everything is broken, line {i}\n").as_bytes());
        }
        let shaped = truncate(&raw, &opts(512));
        assert!(shaped.truncated);
        assert!(
            shaped.output.len() <= 512 * OVERRUN_NUM / OVERRUN_DEN,
            "over the ceiling: {} bytes",
            shaped.output.len()
        );
        let text = String::from_utf8_lossy(&shaped.output);
        assert!(text.contains("error: everything is broken, line 299"));
        assert!(text.contains("error lines dropped to fit the budget"));
    }

    /// Real captured corpus data (task 1.1), not synthetic. `container-build` is 152 lines, below
    /// both thresholds, so the safety property to assert is untouched passthrough.
    #[test]
    fn real_corpus_fixtures_are_safe() {
        for name in ["container-build", "generic-noisy-other"] {
            let path = format!(
                "{}/../../bench/corpus/fixtures/{name}/raw.stderr.txt",
                env!("CARGO_MANIFEST_DIR")
            );
            let raw = std::fs::read(&path).expect("corpus fixture must exist");
            let shaped = truncate(&raw, &ShapeOpts::default());
            if shaped.truncated {
                assert!(shaped.output.len() < raw.len());
            } else {
                assert_eq!(shaped.output, raw);
            }
        }
    }

    // --- robustness ------------------------------------------------------------------------

    #[test]
    fn crlf_payload_gets_a_crlf_marker_and_intact_anchors() {
        let mut raw = Vec::new();
        for i in 0..500 {
            raw.extend_from_slice(format!("l{i}\r\n").as_bytes());
        }
        let shaped = truncate(&raw, &opts(2048));
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        assert!(text.contains("store]\r\n"), "marker must end with CRLF");
        assert!(text.starts_with("l0\r\n"));
        assert!(text.ends_with("l499\r\n"));
    }

    #[test]
    fn non_utf8_input_does_not_panic() {
        let mut raw = Vec::new();
        for i in 0..500u32 {
            raw.extend_from_slice(format!("l{i}").as_bytes());
            raw.push(0xFF);
            raw.push(b'\n');
        }
        let shaped = truncate(&raw, &opts(2048));
        assert!(shaped.truncated);
        assert!(shaped.output.starts_with(b"l0\xFF\n"));
    }

    #[test]
    fn final_line_without_a_newline_is_preserved_verbatim() {
        let mut raw = lines_of(500, "l");
        raw.extend_from_slice(b"no trailing newline");
        let shaped = truncate(&raw, &opts(2048));
        assert!(shaped.truncated);
        assert!(shaped.output.ends_with(b"no trailing newline"));
    }

    /// The marker must state exactly what went, not "...". Counting bytes off the raw input
    /// independently of the implementation is the point.
    #[test]
    fn marker_states_exact_line_and_byte_counts() {
        let raw = lines_of(500, "l");
        let shaped = truncate(&raw, &opts(1024 * 1024));
        let text = String::from_utf8(shaped.output).unwrap();
        let marker = text.lines().nth(HEAD_LINES).unwrap();
        let elided: Vec<Vec<u8>> = (HEAD_LINES..500 - TAIL_LINES)
            .map(|i| format!("l{i}\n").into_bytes())
            .collect();
        let bytes: usize = elided.iter().map(|l| l.len()).sum();
        assert!(marker.contains(&format!("{} lines / {bytes} bytes elided", elided.len())));
        assert!(marker.contains("no error signal detected"));
    }

    /// **The bound, swept.** This replaces a test that asserted
    /// `(2048..2600).contains(&cargo.output.len())` on one fixture — which pinned two numbers and
    /// proved nothing about any other input. A density sweep is what actually distinguishes "the
    /// overrun is bounded" from "the overrun happened to be 2,428 bytes here": every one of these
    /// densities returned the *entire* payload unchanged before finding #1, from 1-in-2 through
    /// 1-in-8 and again at all-error.
    #[test]
    fn the_cap_holds_at_every_error_density() {
        let cap = 2048;
        let ceiling = cap * OVERRUN_NUM / OVERRUN_DEN;
        // `wide_head` prepends a 20 KB first line. Every density is swept twice, because the one
        // position that ever escaped the cap was position 0 (finding #1) and a sweep that only
        // ever puts a narrow line there cannot see it.
        for wide_head in [false, true] {
            for every in [1, 2, 4, 8, 20, 100] {
                let mut raw = Vec::new();
                if wide_head {
                    raw.extend_from_slice(&vec![b'x'; 20_000]);
                    raw.push(b'\n');
                }
                raw.extend_from_slice(&payload_with_error_density(5_000, every));
                let shaped = truncate(&raw, &opts(cap));
                assert!(
                    shaped.truncated,
                    "1-in-{every} (wide_head={wide_head}): {} bytes returned as passthrough",
                    raw.len()
                );
                assert!(
                    shaped.output.len() <= ceiling,
                    "1-in-{every} (wide_head={wide_head}): {} bytes shaped from {} — over the \
                     {ceiling}-byte ceiling",
                    shaped.output.len(),
                    raw.len()
                );
                assert!(shaped.output.len() < raw.len());
            }
        }
    }

    /// The largest row of the finding's table, kept separate because it is the one that shows the
    /// bound is a bound and not a small-input artefact: 100k all-error lines, ~3.2 MB.
    #[test]
    fn the_cap_holds_on_a_multi_megabyte_all_error_payload() {
        let raw = payload_with_error_density(100_000, 1);
        assert!(raw.len() > 3_000_000, "precondition: {} bytes", raw.len());
        let shaped = truncate(&raw, &ShapeOpts::default());
        assert!(shaped.truncated);
        assert!(
            shaped.output.len() <= 2048 * OVERRUN_NUM / OVERRUN_DEN,
            "shaped to {} bytes",
            shaped.output.len()
        );
    }

    /// `truncated` is the kill-switch's honesty signal, so it may never be `false` on a result the
    /// budget rejected. Before finding #1 that is exactly what a dense payload produced: the whole
    /// input back, `truncated: false`, no indication anything had gone wrong.
    #[test]
    fn truncated_is_never_false_on_a_result_that_missed_the_budget() {
        for every in [1, 2, 3, 5, 8, 13, 50] {
            let raw = payload_with_error_density(2_000, every);
            let shaped = truncate(&raw, &opts(2048));
            if shaped.output.len() > 2048 * OVERRUN_NUM / OVERRUN_DEN {
                panic!("1-in-{every}: {} bytes, over the ceiling", shaped.output.len());
            }
            assert!(
                shaped.truncated || shaped.output.len() <= 2048,
                "1-in-{every}: passthrough of {} bytes against a 2048-byte cap",
                shaped.output.len()
            );
        }
    }

    /// The two real fixtures, so the sweep's synthetic shapes are not the only evidence.
    #[test]
    fn the_real_injected_fixtures_fit_the_budget() {
        for name in ["cargo-test-long", "jest-test-long"] {
            let shaped = truncate(&read_fixture("injected-errors", name), &ShapeOpts::default());
            assert!(shaped.truncated);
            assert!(
                shaped.output.len() <= 2048,
                "{name} shaped to {} bytes",
                shaped.output.len()
            );
        }
    }

    /// **The floor.** Gap 20 was an *under*-utilisation defect — a run ending 45% under budget with
    /// error regions abandoned unevaluated — and until this test the module had 20+ `<=` size
    /// assertions and not one `>=`. A 100 B output passed every one of them, which is why re-gating
    /// [`expand_anchors`] could hand a seventh of the budget back with the workspace still green.
    /// An upper bound cannot see a regression whose whole signature is *emitting less*.
    ///
    /// `cargo-test-workspace-single-mid` is the leg's headline payload. Direct through this stage,
    /// at the default 2048 B cap, it reclaims **2043 B (99.8%)** where the pre-fix code reached
    /// 1026 B (50.1%).
    ///
    /// **How the floor was computed** — measured, not chosen. The narrowest known regression is
    /// step 3 re-gated behind the old `if !exhausted`, and this fixture carries no `.gitattributes`
    /// so it is CRLF on a Windows checkout and LF on a POSIX one, which moves every number. All
    /// four states were run:
    ///
    /// | | fixed | step 3 re-gated |
    /// |---|---|---|
    /// | CRLF checkout | 2043 B | 1881 B |
    /// | LF checkout | 2026 B | 1847 B |
    ///
    /// The band that discriminates on *both* checkouts is therefore `(1881, 2026]` — bounded below
    /// by the best the regression achieves and above by the worst the fix achieves. 1953 is its
    /// midpoint: 72 B above anything the regression can reach, 73 B below anything the fix does.
    /// Padding this out to a round 1900 or 2000 would sit inside one of the two margins and stop
    /// discriminating on one of the two checkouts — this file's own scar tissue on picking a big
    /// number instead of computing the band.
    ///
    /// **A byte count alone measures the proxy, not the goal, so the marker is asserted too.** The
    /// floor says the budget was *kept*; it cannot say it was *spent on the right thing*. Filling
    /// 2 KB with passing-test filler while dropping the one line that names the failure satisfies
    /// every numeric bound here — which is §7's own shape (two mechanisms, one end state, an
    /// instrument that cannot say which ran) reappearing inside the fix for it. `markers.json`
    /// records this fixture's single marker as measured LOST pre-fix and it is retained now, so it
    /// is the strongest discriminator available and it costs one line.
    ///
    /// **Use the full marker text, not a `Racecar` substring.** The fixture also contains
    /// `test lowercase_palindrome_racecar ... ok` at raw line 204 — a *passing* test, 13 lines
    /// above the marker at 217. A case-insensitive or shortened probe would be satisfied by that
    /// line alone and would stop discriminating. `markers.json` verifies the full string occurs
    /// exactly once in the capture.
    ///
    /// **This was a pattern of two, not one site.** `every_injected_marker_survives_truncation`
    /// covers four fixtures and neither workspace fixture is among them — see
    /// [`the_workspace_long_fixture_keeps_the_failure_it_recovered`] for the other half. A sweep of
    /// all 13 markers in `markers.json` across both EOL materialisations and both code states found
    /// exactly these two newly-retained-and-unasserted; every other marker was already retained
    /// before the fix and is already covered.
    #[test]
    fn the_single_mid_fixture_keeps_the_budget_it_reclaimed() {
        /// The fixture's one marker, verbatim from `bench/injected-errors/markers.json`.
        const MARKER: &str = r#"assertion failed: is_palindrome_ignore_case("Racecar")"#;

        let raw = read_fixture("injected-errors", "cargo-test-workspace-single-mid");
        let shaped = truncate(&raw, &ShapeOpts::default());
        assert!(shaped.truncated);
        assert!(
            String::from_utf8_lossy(&shaped.output).contains(MARKER),
            "the budget was kept but not spent on the failure: {} bytes retained and the one \
             marker dropped. markers.json scores this fixture on exactly this line",
            shaped.output.len()
        );
        assert!(
            shaped.output.len() >= 1953,
            "under-utilisation regression: {} bytes of a {} B budget, below the 1953 B floor",
            shaped.output.len(),
            ShapeOpts::default().max_shaped_bytes
        );
        assert!(
            shaped.output.len() <= ShapeOpts::default().max_shaped_bytes,
            "over the cap: {} bytes",
            shaped.output.len()
        );
    }

    /// The sibling of [`the_single_mid_fixture_keeps_the_budget_it_reclaimed`], and the second half
    /// of the same absence. `every_injected_marker_survives_truncation` covers four fixtures;
    /// **neither workspace fixture is one of them**, and they are precisely the two this leg moved.
    /// So the leg's headline recovery — `cargo-test-workspace-long`'s `[late]` marker, dropped
    /// before the fix and retained after it — had no assertion anywhere in the module.
    ///
    /// **The whole three-line block is asserted, not its heading.** `markers.json` is explicit that
    /// the multi-line span *is* the marker: the heading `assertion `left == right` failed` does
    /// occur exactly once, but on its own it says an equality assertion failed and not which values,
    /// so shaping could keep raw line 382 and cut 383-384 and a heading-only probe would score
    /// RETAINED while the reader learned nothing. Requiring the contiguous block means retention can
    /// only mean the whole fact survived — which is also what makes this a real test of fault 2:
    /// the block is funded as one region or it is cut through.
    ///
    /// **Stated precisely, because the distinction is not measured:** in all three states checked
    /// (fixed, pre-fix, and funding no region) the heading and the whole block agree — both present
    /// or both absent — so no state was found in which a heading-only probe would have scored
    /// differently. The block form is adopted because `markers.json` defines the marker that way and
    /// because a stricter probe cannot be weaker than a looser one, **not** because the mid-block
    /// cut was observed. Treat it as a guard against a hazard, not as a reproduction of one.
    ///
    /// CRs are normalised out of both sides because this fixture has no `.gitattributes` and
    /// materialises CRLF on Windows and LF on POSIX; `markers.json` stores the block CRLF-joined.
    /// Verified present on both materialisations.
    ///
    /// **Floor derivation, and it differs from the single-mid one — deliberately.** There the
    /// narrowest measured regression is step 3 re-gated, so the floor is tuned to it. Here that same
    /// mutation moves this fixture **not at all** (2489 B → 2489 B), so no tighter band exists from
    /// it and the floor is computed against the regression this fixture actually documents, the
    /// pre-fix stage:
    ///
    /// | | pre-fix (`e5e33f2`) | fixed |
    /// |---|---|---|
    /// | CRLF checkout | 1120 B | 2489 B |
    /// | LF checkout | 1112 B | 2523 B |
    ///
    /// Discriminating on both checkouts: `(1120, 2489]`, midpoint **1804** (+684 / −685). Note the
    /// output legitimately exceeds the 2048 B cap here and sits inside the 5/4 ceiling — this is the
    /// per-region overrun allowance in use, so the upper bound is the ceiling, not the cap.
    ///
    /// The floor and the marker are **independently** load-bearing, proven by mutation: funding no
    /// region at all leaves 2045 B (floor satisfied) with the block gone (marker fires), while the
    /// pre-fix state fails the floor. Neither assertion masks the other.
    #[test]
    fn the_workspace_long_fixture_keeps_the_failure_it_recovered() {
        /// The `[late]` marker, verbatim from `bench/injected-errors/markers.json`, as its three
        /// lines. Joined with `\n` and compared CR-insensitively — see this test's doc.
        const MARKER_LINES: [&str; 3] = [
            "assertion `left == right` failed",
            "  left: 6",
            " right: 10",
        ];

        let raw = read_fixture("injected-errors", "cargo-test-workspace-long");
        let shaped = truncate(&raw, &ShapeOpts::default());
        let text = String::from_utf8_lossy(&shaped.output).replace('\r', "");
        assert!(shaped.truncated);
        assert!(
            text.contains(&MARKER_LINES.join("\n")),
            "the leg's headline recovery regressed: {} bytes retained and the [late] failure block \
             is gone or cut through. markers.json scores this fixture on the whole block, not its \
             heading",
            shaped.output.len()
        );
        assert!(
            shaped.output.len() >= 1804,
            "under-utilisation regression: {} bytes, below the 1804 B floor",
            shaped.output.len()
        );
        assert!(
            shaped.output.len()
                <= ShapeOpts::default().max_shaped_bytes * OVERRUN_NUM / OVERRUN_DEN,
            "over the ceiling: {} bytes",
            shaped.output.len()
        );
    }

    // --- error blocks are kept whole ------------------------------------------------------

    /// Finding #4: a fixed two-line window keeps a panic's boilerplate and drops the user's own
    /// frames. The region now grows over whatever continues the block.
    #[test]
    fn an_error_block_is_kept_past_the_fixed_two_line_window() {
        let mut raw = lines_of(200, "ordinary log line ");
        for line in [
            "thread 'main' panicked at src/main.rs:12:9:",
            "assertion `left == right` failed",
            "  left: 1",
            " right: 2",
            "stack backtrace:",
            "   0: rust_begin_unwind",
            "   1: core::panicking::panic_fmt",
            "   2: my_crate::do_thing",
            "   3: my_crate::main",
        ] {
            raw.extend_from_slice(line.as_bytes());
            raw.push(b'\n');
        }
        raw.extend_from_slice(&lines_of(200, "more ordinary log line "));

        let text = String::from_utf8(truncate(&raw, &opts(2048)).output).unwrap();
        for frame in ["   2: my_crate::do_thing", "   3: my_crate::main"] {
            assert!(text.contains(frame), "frame dropped: {frame}");
        }
    }

    /// Finding #3. pytest retained **2 of 7** meaningful lines from a real failure block in a
    /// 300-line zero-exit wrapper: the agent learned *that* a test failed and not *why*, on one of
    /// the most common runners. Two causes compounded — `====== FAILURES ======` was not detected
    /// at all (`FAILURE` fails the token test on the trailing `S`, `FAIL` on the `U`), and the
    /// blank line after the `___ test ___` separator ended the block before the traceback started.
    ///
    /// The line that has to survive is `E       assert 1 == 2`. It is the one that says what
    /// actually failed, it carries no error signal of its own, and it is four lines and a blank
    /// past the nearest flagged line.
    #[test]
    fn a_pytest_failure_block_survives_end_to_end() {
        const WANTED: [&str; 7] = [
            "=================================== FAILURES ===================================",
            "________________________________ test_subtract _________________________________",
            "    def test_subtract():",
            ">       assert subtract(3, 1) == 2",
            "E       assert 1 == 2",
            "tests/test_a.py:7: AssertionError",
            "1 failed, 3 passed in 0.03s",
        ];
        let raw = pytest_wrapper_payload();
        for profile in [ShapeProfile::Generic, ShapeProfile::TestRunnerFailure] {
            let shaped = truncate(
                &raw,
                &ShapeOpts {
                    profile,
                    ..ShapeOpts::default()
                },
            );
            assert!(shaped.output.len() <= 2048 * OVERRUN_NUM / OVERRUN_DEN);
            let text = String::from_utf8(shaped.output).unwrap();
            for line in WANTED {
                assert!(text.contains(line), "{profile:?} dropped: {line}");
            }
        }
    }

    /// The bound on that growth. A payload where every line reads as a continuation must not pin
    /// itself whole — [`REGION_MAX_LINES`] is what stops it.
    #[test]
    fn a_runaway_continuation_block_is_bounded() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"error: one flagged line at the top\n");
        for i in 0..1_000 {
            raw.extend_from_slice(format!("    indented continuation {i}\n").as_bytes());
        }
        let shaped = truncate(&raw, &opts(2048));
        assert!(shaped.truncated);
        assert!(shaped.output.len() <= 2048 * OVERRUN_NUM / OVERRUN_DEN);
        let kept = String::from_utf8(shaped.output)
            .unwrap()
            .lines()
            .filter(|l| l.trim_start().starts_with("indented continuation"))
            .count();
        assert!(
            kept <= REGION_MAX_LINES + TAIL_LINES,
            "{kept} continuation lines kept"
        );
    }

    // --- marker honesty -------------------------------------------------------------------

    /// Finding #4: `no error signal detected` over a gap that holds flagged lines is a positive
    /// instruction not to run the recovery fetch, on the one region where it is worth running.
    ///
    /// Checked by conservation rather than by wording alone: every flagged line in the input is
    /// either present in the output or counted by exactly one marker.
    #[test]
    fn every_dropped_error_line_is_counted_by_the_marker_that_covers_it() {
        let raw = payload_with_error_density(2_000, 4);
        let shaped = truncate(&raw, &opts(2048));
        let text = String::from_utf8(shaped.output).unwrap();

        let in_raw = count_flagged(&raw);
        let retained = text
            .lines()
            .filter(|l| detector::is_error_line(l.as_bytes()))
            .count();
        let claimed: usize = text
            .lines()
            .filter_map(|l| l.split_once("elided, including "))
            .filter_map(|(_, rest)| rest.split_once(" error line"))
            .filter_map(|(k, _)| k.parse::<usize>().ok())
            .sum();

        assert!(in_raw > retained, "precondition: some errors were dropped");
        assert_eq!(
            in_raw - retained,
            claimed,
            "{} flagged lines dropped but markers account for {claimed}",
            in_raw - retained
        );
    }

    /// And the clean claim is still used when it is true: a payload whose only error sits inside
    /// the retained region must not have its markers hedge.
    #[test]
    fn a_gap_with_no_error_signal_still_says_so() {
        let mut raw = lines_of(500, "ordinary build line ");
        raw.extend_from_slice(b"error: the only failure, at the very end\n");
        let text = String::from_utf8(truncate(&raw, &opts(2048)).output).unwrap();
        assert!(text.contains("error: the only failure"));
        assert!(text.contains("no error signal detected"));
        assert!(!text.contains("dropped to fit the budget"));
    }

    // --- profile --------------------------------------------------------------------------

    /// Finding #2. `ShapeProfile::TestRunnerFailure` is documented in the frozen 1.3f interface as
    /// "the class with the strictest retention requirement: truncation must not cut through the
    /// failure-summary region", and truncation is this stage, so the behavior lives here.
    ///
    /// The payload is a passing run with one failure whose block carries six lines of captured
    /// stdout — unflagged, unindented, and therefore ordinary elision fodder. Under `Generic` a
    /// marker lands in the middle of the failure block. Under `TestRunnerFailure` it does not.
    ///
    /// This replaces `profile_does_not_yet_change_behavior`, which asserted the two were
    /// byte-identical and so pinned the feature shut.
    #[test]
    fn the_test_runner_profile_keeps_a_failure_summary_uncut() {
        let raw = test_runner_payload();
        let cut = |profile| {
            let shaped = truncate(
                &raw,
                &ShapeOpts {
                    profile,
                    max_shaped_bytes: 900,
                    ..ShapeOpts::default()
                },
            );
            let len = shaped.output.len();
            let text = String::from_utf8(shaped.output).unwrap();
            let start = text.find("SUMMARY_TAG_5b1").expect("summary tag retained");
            let end = text.find("test result: FAILED").expect("verdict retained");
            assert!(start < end);
            (text[start..end].contains("[manifold: "), len)
        };

        let (generic_cut, generic_len) = cut(ShapeProfile::Generic);
        let (runner_cut, runner_len) = cut(ShapeProfile::TestRunnerFailure);
        assert!(
            generic_cut,
            "precondition: Generic is supposed to cut through this block"
        );
        assert!(
            !runner_cut,
            "TestRunnerFailure cut through the failure-summary region"
        );
        for len in [generic_len, runner_len] {
            assert!(len <= 900 * OVERRUN_NUM / OVERRUN_DEN, "over ceiling: {len}");
        }
    }

    // --- g33: a bridge must not cost the retention it exists to buy ------------------------

    /// **The g33 defect, stated as the invariant rather than as a byte count.**
    ///
    /// `protect_failure_summary` bridges near-adjacent spans so that a marker cannot sit on the
    /// handful of unflagged lines inside a failure-summary block. A merged span is wider than its
    /// parts, and the funding rules refuse a wider span sooner — so on both workspace fixtures the
    /// profile whose entire purpose is retaining the summary spent MORE bytes than `Generic` and
    /// retained FEWER markers: 2039 B / 0-of-3 against 2036 B / 1-of-3 on
    /// `cargo-test-workspace-long`, through the real `mfd hook post` path, at an identical header
    /// width and stamp tax.
    ///
    /// Traced inside this file: the merged 18-line span rendered 2390 B against a 2360 B ceiling —
    /// **30 bytes over** — so it fell to [`keep_region_tail`], whose
    /// `cap - (base + 2 * MARKER_BUDGET)` reserve computed `room == 0`, and it funded not one line
    /// of the region, blank lines included.
    ///
    /// A single cap would be brittle, because the shipping path reaches this stage at several
    /// different caps depending on the width of a `tool_use_id` and on how many markers the stamp
    /// tax charged for. So this sweeps the band and asserts the ordering that has to hold at every
    /// point in it: anywhere `Generic` keeps the block, `TestRunnerFailure` must keep it too.
    ///
    /// **Non-vacuity is asserted, not assumed** (`agent-workflow.md` §7). The ordering is satisfied
    /// for free at any cap where `Generic` drops the block as well, so the count of caps where
    /// `Generic` keeps it is asserted non-zero — otherwise a stage that had stopped shaping these
    /// payloads at all, or a fixture that had lost its marker, would pass this in silence.
    #[test]
    fn bridging_never_retains_less_than_not_bridging() {
        // `[late]` and `mid` verbatim from `bench/injected-errors/markers.json`. CR-normalised on
        // both sides: neither fixture has a `.gitattributes`, so both materialise CRLF on Windows
        // and LF on POSIX, and the manifest stores the block CRLF-joined.
        let mut cases: Vec<(&str, Vec<u8>, String)> = vec![
            (
                "cargo-test-workspace-long",
                read_fixture("injected-errors", "cargo-test-workspace-long"),
                ["assertion `left == right` failed", "  left: 6", " right: 10"].join("\n"),
            ),
            (
                "cargo-test-workspace-single-mid",
                read_fixture("injected-errors", "cargo-test-workspace-single-mid"),
                r#"assertion failed: is_palindrome_ignore_case("Racecar")"#.to_string(),
            ),
        ];

        // Two payloads beyond the two fixtures the defect was found on, and they are here for
        // opposite reasons.
        //
        // `test_runner_payload` is the payload bridging was WRITTEN for, and the one
        // `the_test_runner_profile_keeps_a_failure_summary_uncut` uses to prove the flag earns its
        // place: its summary block carries six unflagged, unindented lines of the failing case's own
        // stdout, so nothing but the bridge keeps a marker out of the middle of it. Checking the
        // ordering invariant here is what makes "the fix does not weaken the flag" a measurement over
        // a whole cap band rather than a claim about one budget.
        //
        // `pytest_wrapper_payload` is the other direction: a real-shaped traceback held together by
        // `continues_block`'s literal shapes rather than by bridging, so it exercises the invariant on
        // a payload where the bridge is mostly not the mechanism.
        cases.push((
            "test_runner_payload",
            test_runner_payload(),
            "assertion `left == right` failed: SUMMARY_TAG_5b1".to_string(),
        ));
        cases.push((
            "pytest_wrapper_payload",
            pytest_wrapper_payload(),
            "E       assert 1 == 2".to_string(),
        ));

        // A coarse sweep, plus every cap the shipping path was **measured** to present at the
        // harness's 13 B id and at a production 29-30 B one, so the step cannot land either side of
        // the exact points the defect was found at.
        let mut caps: Vec<usize> = (700..=2_100).step_by(7).collect();
        caps.extend([
            1_336, 1_386, 1_448, 1_481, 1_510, 1_537, 1_671, 1_702, 1_733, 1_810, 1_852, 1_888,
            1_922,
            // The cap `the_test_runner_profile_keeps_a_failure_summary_uncut` uses. That test proves
            // the bridge earns its place at this budget; this one proves the fix did not cost
            // retention at the same budget, so the two must not be measured in disjoint bands.
            900,
        ]);
        caps.sort_unstable();
        caps.dedup();

        let n_cases = cases.len();
        let mut verdicts: Vec<String> = Vec::new();
        for (fixture, raw, needle) in cases {
            // The marker has to be in the payload before its absence from the output can mean
            // anything: a needle that is simply not there reads exactly like a dropped one (§7).
            assert!(
                String::from_utf8_lossy(&raw).replace('\r', "").contains(&needle),
                "{fixture}: the marker text is not present in the RAW payload, so every retention \
                 reading below would be a broken scorer rather than a measurement"
            );
            let kept = |profile, cap| {
                let out = truncate(
                    &raw,
                    &ShapeOpts {
                        profile,
                        max_shaped_bytes: cap,
                        ..ShapeOpts::default()
                    },
                )
                .output;
                String::from_utf8_lossy(&out)
                    .replace('\r', "")
                    .contains(&needle)
            };

            let mut generic_keeps = 0usize;
            let mut lost = Vec::new();
            for &cap in &caps {
                let generic = kept(ShapeProfile::Generic, cap);
                let runner = kept(ShapeProfile::TestRunnerFailure, cap);
                if generic {
                    generic_keeps += 1;
                }
                if generic && !runner {
                    lost.push(cap);
                }
            }
            assert!(
                generic_keeps > 0,
                "{fixture}: Generic retained the failure block at NO cap in the swept band, so the \
                 ordering assertion for it is vacuous — the stage or the fixture moved, not the bridge"
            );
            if !lost.is_empty() {
                verdicts.push(format!(
                    "{fixture}: LOST at {} of the {generic_keeps} caps where not bridging kept it \
                     (first: {:?})",
                    lost.len(),
                    lost[..lost.len().min(8)].to_vec()
                ));
            }
        }

        // Reported for EVERY payload rather than asserted per payload, so a run tells you which
        // payloads the ordering breaks on instead of only the first. A per-payload assert made the
        // bite-check for this test uninformative: the sweep died on `cargo-test-workspace-long` and
        // said nothing about whether the other three exercise the fallback at all.
        assert!(
            verdicts.is_empty(),
            "summary bridging cost retention on {} of {} payloads. Bridging is a contiguity \
             preference and must never cost retention.\n  {}",
            verdicts.len(),
            n_cases,
            verdicts.join("\n  ")
        );
    }

    /// The structural half of [`bridging_never_retains_less_than_not_bridging`]: the sub-span
    /// fallback it relies on is **unreachable** under every profile that does not ask for bridging,
    /// which is what makes the fix incapable of moving a generic-path byte. [`Region::parts`] having
    /// exactly one element is the property that guarantees it, and it is asserted here rather than
    /// argued from the merge condition.
    ///
    /// Two-sided, because "no multi-part region" is also what a payload with no bridgeable gaps
    /// produces, and the two read identically (§7). So the bridging profile must produce one on the
    /// same payload, or the loop below is measuring an opportunity that was never there.
    #[test]
    fn only_a_bridging_profile_produces_a_multi_part_region() {
        let raw = read_fixture("injected-errors", "cargo-test-workspace-long");
        let regions = |profile| {
            let opts = ShapeOpts {
                profile,
                ..ShapeOpts::default()
            };
            let lines = line_ranges(&raw);
            let flagged: Vec<bool> = lines
                .iter()
                .map(|&(s, e)| detector::is_error_line(&raw[s..e]))
                .collect();
            error_regions(&raw, &lines, &flagged, &opts)
        };

        let bridged = regions(ShapeProfile::TestRunnerFailure);
        let multi = bridged.iter().filter(|r| r.parts.len() > 1).count();
        assert!(
            multi > 0,
            "TestRunnerFailure bridged nothing on this payload, so the non-bridging check below has \
             no opportunity to catch anything — the fixture or the bridge bounds moved"
        );

        // Every region's parts must reconstruct it, under both kinds of profile: the parts are what
        // the fallback funds, so parts that did not span the region would silently fund less of it.
        for r in bridged.iter().chain(regions(ShapeProfile::Generic).iter()) {
            assert!(!r.parts.is_empty(), "region {}..{} has no parts", r.from, r.to);
            assert_eq!(r.parts[0].0, r.from, "parts do not start at the region start");
            assert_eq!(
                r.parts[r.parts.len() - 1].1,
                r.to,
                "parts do not end at the region end"
            );
            for w in r.parts.windows(2) {
                assert!(w[0].1 < w[1].0, "parts {:?} and {:?} are not disjoint", w[0], w[1]);
            }
        }

        for profile in [
            ShapeProfile::Generic,
            ShapeProfile::VcsLog,
            ShapeProfile::PackageManagerInstall,
            ShapeProfile::ContainerBuild,
            ShapeProfile::CompilerBuildVerbose,
            ShapeProfile::GenericNoisyOther,
        ] {
            assert!(
                !profile.protects_failure_summary(),
                "{} asks for bridging, so it does not belong in this list",
                profile.as_str()
            );
            for r in regions(profile) {
                assert_eq!(
                    r.parts.len(),
                    1,
                    "{} produced a {}-part region {}..{} without asking for bridging, so the \
                     step-2 fallback is reachable on a non-bridging path and this change is no \
                     longer provably generic-path-neutral",
                    profile.as_str(),
                    r.parts.len(),
                    r.from,
                    r.to
                );
            }
        }
    }
}





