//! Offsets to diff-since-mark — task 2.8.
//!
//! [`crate::osc133::CommandEnvelope`] gives an absolute byte offset that can be replayed against
//! [`crate::vt_grid::GridCore`]: feed to `output.start`, snapshot, feed the rest, diff. This module
//! is that replay, done once, so every consumer of a mark gets the same answer instead of
//! reimplementing the recipe with its own bugs.
//!
//! # The three things 2.7's gate found and this module has to respect
//!
//! **1. A span is a byte-range anchor, not a command string.** PSReadLine render traffic lives
//! inside a `command` span, and even an `output` span's *bytes* are not reproducible run to run —
//! five takes of the same session measured 934/798/1016/798/762 bytes for an identical stats block.
//! This module therefore never reads the bytes a span covers as text and never compares two spans
//! by their content. The only thing ever done with `Span::start`/`Span::end` is use them as replay
//! cut points into the same byte sequence [`crate::vt_grid::GridCore::feed`] consumes — the
//! arithmetic reproduces even when the bytes do not.
//!
//! **2. `spans_resize` means the output span contains a ConPTY repaint.** This module does not try
//! to subtract the repaint back out — nothing here can, since the repaint is bytes indistinguishable
//! from ordinary output once it has been fed to the parser. What it does is refuse to hide the fact:
//! [`GridDiff::contains_repaint`] carries `envelope.spans_resize` straight through, so a caller
//! deciding whether `changed_rows` means "the program printed this" or "the program printed this,
//! partly rewritten by a viewport repaint you didn't ask for" has the fact in hand rather than a
//! confident-looking diff that quietly elides it.
//!
//! **3. `output: None` is a real shell shape, not a bug.** The documented Windows Terminal
//! PowerShell profile never emits `C` (`daemon/spikes/osc133-powershell.md`), so an envelope from
//! that shell has no output span to anchor a diff on until the PSReadLine Enter-handler snippet
//! ships — an open owner decision, not this module's to resolve. [`DiffOutcome::NoOutputSpan`]
//! exists so that world produces a value a caller must match on, never a diff that happens to be
//! empty for a different reason.
//!
//! # Does this conclude from an absence?
//!
//! Yes, deliberately guarded against it. `changed_rows.is_empty()` is produced by three unrelated
//! situations that must not collapse into one: a command that ran and printed nothing new; a
//! command whose entire declared region (`[mark, end)`) never showed up in the events handed to
//! this function; and a region whose replay was cut off partway through. Only the first is
//! [`DiffOutcome::Applied`] with an empty `changed_rows`. The second is
//! [`DiffOutcome::MarkNotReached`] — the "before" snapshot itself was never taken, so there is no
//! sense in which a diff ran at all. The third is [`DiffOutcome::Partial`] — a "before" exists, an
//! "after" was taken anyway (a still-running command's caller watching it live wants exactly that),
//! but `stream_len < end` is carried alongside it so the truncation is a fact the caller reads, not
//! one it has to infer from a suspiciously round number. `before` and `after` come from a
//! `GridCore` that consumed the retained bytes up to that offset. For a nonzero replay start,
//! discarded terminal/parser state is not reconstructed; snapshots are window approximations.
//!
//! Swept for siblings. **This claim was rewritten after task 2.8's review gate found the original
//! sweep had missed three of the four sites below** — an unenforced prose claim that a sweep was
//! performed is worse than no claim, so what follows is what the sweep now actually covers, and
//! each item names the code that carries it:
//!
//! 1. `region_bytes == 0` inside an `Applied` result is legitimate: `envelope.output` can be a
//!    genuinely empty span (`C` immediately followed by `D` at the same offset). Left alone rather
//!    than special-cased, because unlike the two cases above it is reached by the replay actually
//!    running to completion on both ends of a zero-width region.
//! 2. A zero-width region **that the replay reached** is classified by position — the `pos >= end`
//!    check governing the **whole** tail, both the "a before-snapshot exists" case and the "no
//!    event ever carried a byte" case — not by whether a `PtyEvent::Output` happened to follow the
//!    mark, or to exist at all. Classifying on either absence made the returned variant depend on
//!    PTY chunking, which is precisely what `mark_and_end_can_fall_on_either_side_of_a_chunk_boundary`
//!    asserts is semantically irrelevant; the two properties were not jointly satisfiable until
//!    this was fixed. A zero-width region the replay never reached is still `MarkNotReached`.
//!
//!    **This item is the one the sweep got wrong twice**, and the second miss is the more
//!    instructive: the first fix put the position check in the `Some(before)` arm only, leaving the
//!    `None` arm next door still concluding from an absence, and this list said the sweep was
//!    complete. Two of the review gate's own counterexamples were unaffected by that fix. The
//!    lesson banked in `docs/agent-workflow.md` §7: when a fix lands inside one arm of a `match` or
//!    `if`-chain, **the first siblings to sweep are the other arms of that same construct** — a
//!    syntactic sweep, before any semantic one.
//! 3. An inverted span (`end < start`) would otherwise produce a result byte-identical to a
//!    legitimate zero-width `Applied`, collapsing two of these outcomes into one.
//!    [`DiffOutcome::InvertedSpan`] names it instead of normalising it away — see that variant's
//!    doc for why the clamp on the construction side cannot be relied on here.
//! 4. `region_bytes` on the `Applied` path is measured from the replay's own position
//!    (`pos - mark`), not from the declared span width (`end - mark`). The field whose whole job is
//!    to prove the mechanism ran must not be derived from the declaration that would be wrong.
//!
//! Nothing in this module concludes "the replay did not complete" from the absence of an event —
//! neither the absence of a *further* event after the mark, nor the absence of any byte-carrying
//! event at all. **Every** such conclusion is taken from `pos`, which only advances when bytes were
//! actually fed to the grid, via the single `pos >= end` check that governs the entire tail.
//!
//! `before.is_none()` is still read, and the distinction is worth stating precisely because the
//! first attempt at this fix got it wrong: it decides only **whether a before/after pair can be
//! handed back** — `Partial` must carry one, `MarkNotReached` cannot — *after* `pos` has already
//! settled whether the region was replayed. It is never the thing that decides whether the
//! mechanism ran. That ordering is what makes the sentence above true rather than merely softened.

use crate::osc133::CommandEnvelope;
use crate::spawn::pty::PtyEvent;
use crate::vt_grid::{GridCore, Snapshot};
use protocol::daemon_msg::TermSize;

/// One command's declared output region, replayed against a grid, before and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridDiff {
    /// The grid as of `envelope.output.start` — before any of this command's output was fed.
    pub before: Snapshot,
    /// The grid as of the end of the replayed region (`envelope.output.end`, or as far as the
    /// provided events reached, for [`DiffOutcome::Partial`]).
    pub after: Snapshot,
    /// Viewport row indices (0-based) where `before.rows` and `after.rows` differ. Sized to the
    /// longer of the two, so a resize inside the region that changes row count still reports every
    /// affected index rather than truncating to the shorter viewport.
    pub changed_rows: Vec<usize>,
    /// `envelope.spans_resize`, carried through unchanged. When true, some of `changed_rows` may be
    /// a ConPTY viewport repaint rather than something the program printed — see the module's
    /// caveat 2. Never cleared or interpreted here; it is the caller's fact to act on.
    pub contains_repaint: bool,
    /// Bytes of this command's output actually replayed between `before` and `after`. Exists for
    /// the same reason [`crate::osc133::Osc133Stats::bytes`] exists: a caller asserting "no visible
    /// change" on the healthy path should be asserting a nonzero byte count alongside it, not just
    /// an empty `changed_rows`.
    pub region_bytes: u64,
}

/// The result of replaying an envelope's declared output region against a grid.
///
/// Named outcomes keep unavailable replay distinct from a completed, possibly empty diff.
///
/// **Do not collapse `MarkNotReached` or `Partial` into a `debug_assert!` on the theory that this
/// module's own scanner always hands back a consistent `(events, envelope)` pair.** That is true
/// today, but task 2.12 puts an MCP tool — `term_output(since)` — directly in front of this
/// function, with `since` an offset supplied by an external MCP client (task 2.14 is the Codex CLI
/// on the other end of it). At that boundary a mismatched or stale offset is not a caller bug, it
/// is routine untrusted input, and `debug_assert!` compiles out in release builds — so the
/// collapse would make a production daemon fed a bogus `since` return an empty diff
/// indistinguishable from "nothing changed", which is the exact failure this module exists to
/// rule out. These two variants are that interface's contract, not defensive clutter for a
/// same-process caller that happens not to need them yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffOutcome {
    /// The region `[mark, end)` was replayed in full — the replay's position reached `end`.
    /// `changed_rows` may legitimately be empty, and for a zero-width region (`mark == end`) that
    /// the replay reached, `region_bytes` is legitimately 0: reached-in-full is a statement about
    /// position, not about how many bytes the region happened to contain.
    Applied(GridDiff),
    /// `envelope.output` was `None`. There is no anchor to diff since — caveat 3. Build for this
    /// world explicitly; do not fall through to an empty diff.
    NoOutputSpan,
    /// `envelope.output` was inverted (`end < start`). Nothing was replayed.
    ///
    /// **Not clamped to a zero-width region on purpose.** A zero-width span is a real shell shape
    /// that legitimately yields [`DiffOutcome::Applied`] with `region_bytes: 0`, so normalising an
    /// inverted span into one would make a malformed offset byte-indistinguishable from a silent
    /// command that genuinely ran — the exact class of wrong-answer-that-looks-empty this module
    /// exists to rule out. [`crate::osc133::Span::new`] does clamp, but it is private to
    /// [`crate::osc133`] while [`crate::osc133::Span`]'s fields are `pub`, so a span assembled from
    /// an untrusted `term_output(since)` offset (task 2.12, task 2.14 on the other end) reaches
    /// this function without ever passing through that clamp. This variant is where that arrives.
    InvertedSpan { start: u64, end: u64 },
    /// The mark precedes the retained replay window. Its bytes have been evicted, so retrying
    /// the same window cannot reach it. No replay was performed.
    MarkEvicted { mark: u64, window_start: u64 },
    /// The provided events ended at `stream_len` bytes, at or before `mark` (`stream_len <= mark`)
    /// and **strictly** short of `end` (`stream_len < end`; equality is [`DiffOutcome::Applied`],
    /// for the same reason it is on `Partial`). No "before"
    /// snapshot was ever taken, so nothing here is a diff of anything — this is "the mechanism did
    /// not run", not "it ran and found no change".
    MarkNotReached { mark: u64, stream_len: u64 },
    /// The "before" snapshot was taken at `mark`, but the provided events ended at `stream_len`
    /// bytes, **strictly** short of `end` (`stream_len < end`; equality is
    /// [`DiffOutcome::Applied`]). `partial` is the diff of whatever was actually replayed — a caller
    /// watching a still-running command's live output wants exactly that — but the truncation is
    /// explicit rather than indistinguishable from a complete replay.
    Partial {
        partial: GridDiff,
        end: u64,
        stream_len: u64,
    },
}

/// Replay `events` against a fresh [`GridCore`] and diff the grid immediately before
/// `envelope.output.start` against the grid at the end of that span (or as much of it as `events`
/// covers).
///
/// `events` must be the same `PtyEvent` stream, in the same order, that produced `envelope` — the
/// offsets inside `envelope` are only meaningful against that stream. `initial_size` and
/// `scrollback` are the same construction parameters [`GridCore::new`] takes; pass whatever the
/// live grid for this session was built with, so a resize inside the region (caveat 2) starts from
/// the size the session actually had.
pub fn diff_since_mark<'a, I>(
    events: I,
    initial_size: TermSize,
    scrollback: usize,
    envelope: &CommandEnvelope,
) -> DiffOutcome
where
    I: IntoIterator<Item = &'a PtyEvent>,
{
    diff_since_mark_from(events, initial_size, scrollback, envelope, 0)
}

/// Replay a retained event window whose first payload byte is at absolute `stream_start`.
///
/// Marks before that offset are explicitly evicted; future marks remain not reached. Byte offsets
/// stay absolute, but replay still starts from a fresh grid: discarded terminal/parser state is
/// not reconstructed, so bounded-window snapshots are approximations of the live screen.
pub fn diff_since_mark_from<'a, I>(
    events: I,
    initial_size: TermSize,
    scrollback: usize,
    envelope: &CommandEnvelope,
    stream_start: u64,
) -> DiffOutcome
where
    I: IntoIterator<Item = &'a PtyEvent>,
{
    let Some(output) = envelope.output else {
        return DiffOutcome::NoOutputSpan;
    };
    let mark = output.start;
    let end = output.end;
    if end < mark {
        // Checked before the replay rather than clamped into it: see `InvertedSpan`'s doc.
        return DiffOutcome::InvertedSpan { start: mark, end };
    }

    if mark < stream_start {
        return DiffOutcome::MarkEvicted {
            mark,
            window_start: stream_start,
        };
    }

    let mut grid = GridCore::new(initial_size, scrollback);
    let mut pos = stream_start;
    let mut before: Option<Snapshot> = None;

    for event in events {
        match event {
            // Carries no payload bytes, so it never advances `pos` — same rule
            // `Osc133Scanner::note_resize` follows, and the reason a resize inside the region is
            // reported (`contains_repaint`) rather than silently absorbed into `after`.
            PtyEvent::Resized { .. } => grid.apply(event),
            PtyEvent::Output(bytes) => {
                let mut rest: &[u8] = bytes;
                while !rest.is_empty() {
                    // Before `mark` is captured, cut at `mark`; after, cut at `end`. Never at both
                    // in the same pass — `before.is_none()` picks exactly one bound per byte.
                    let bound = if before.is_none() { mark } else { end };
                    let take = (bound.saturating_sub(pos) as usize).min(rest.len());
                    if take > 0 {
                        grid.feed(&rest[..take]);
                        pos += take as u64;
                        rest = &rest[take..];
                    }
                    if pos < bound {
                        // `rest` ran out before reaching the bound. Move on to the next event;
                        // `pos` carries forward so the next event's slicing picks up exactly here.
                        break;
                    }
                    if before.is_none() {
                        before = Some(grid.snapshot());
                        // `rest` may still hold bytes belonging to `[mark, end)` — a zero-width gap
                        // between `mark` and this event's start, or `mark == end`. Loop again with
                        // the same `rest`; `bound` recomputes to `end` on the next pass.
                        continue;
                    }
                    let after = grid.snapshot();
                    // Measured from the replay's own position, not from the declared span width.
                    // `pos == end` on every path that reaches here, so this is identical on all
                    // healthy input — but it is derived from the mechanism rather than from the
                    // declaration the mechanism exists to check.
                    return DiffOutcome::Applied(finish(
                        before.unwrap(),
                        after,
                        envelope,
                        pos.saturating_sub(mark),
                    ));
                }
            }
        }
    }

    // The position discriminator, applied to the whole tail rather than to one arm of it. Whether
    // the declared region was replayed in full is a fact about `pos`, and `pos` only advances when
    // bytes were actually fed to the grid. Neither outcome below may be reached by concluding
    // anything from the *absence* of a `PtyEvent::Output` — which is a fact about PTY chunking, and
    // is the mistake this check replaced in both arms in turn.
    if pos >= end {
        // Reachable only for `mark == end`: for `end > mark` the byte at `end - 1` lies inside some
        // `Output` event, and that iteration returns `Applied` from the loop before getting here.
        // This is the silent-command shape (`C` and `D` at the same offset) the module header calls
        // legitimate and expected.
        //
        // With no payload, the retained window's starting boundary is already reached. This
        // includes a zero-width span at a nonzero `stream_start`; snapshots have the same
        // bounded-window approximation documented on `diff_since_mark_from`.
        let before = before.unwrap_or_else(|| grid.snapshot());
        let after = grid.snapshot();
        DiffOutcome::Applied(finish(before, after, envelope, pos.saturating_sub(mark)))
    } else if let Some(before) = before {
        let after = grid.snapshot();
        DiffOutcome::Partial {
            partial: finish(before, after, envelope, pos.saturating_sub(mark)),
            end,
            stream_len: pos,
        }
    } else {
        // `pos <= mark` whenever no "before" was captured (the replay never fed past `mark`), and
        // `pos < end` from the check above, so the region genuinely was not replayed.
        DiffOutcome::MarkNotReached {
            mark,
            stream_len: pos,
        }
    }
}

fn finish(
    before: Snapshot,
    after: Snapshot,
    envelope: &CommandEnvelope,
    region_bytes: u64,
) -> GridDiff {
    let changed_rows = changed_rows(&before, &after);
    GridDiff {
        before,
        after,
        changed_rows,
        contains_repaint: envelope.spans_resize,
        region_bytes,
    }
}

/// Row indices where `before` and `after` differ, sized to the longer of the two so a resize that
/// changes row count cannot hide rows outside the shorter viewport.
fn changed_rows(before: &Snapshot, after: &Snapshot) -> Vec<usize> {
    let n = before.rows.len().max(after.rows.len());
    (0..n)
        .filter(|&i| before.rows.get(i) != after.rows.get(i))
        .collect()
}

#[cfg(test)]
mod tests;
