//! Task 2.8 unit tests.
//!
//! Fixtures here are hand-built ASCII so every offset is a number written down in the test, not
//! one read back off the code under test. `output` is text-only — none of these fixtures include
//! an OSC 133 escape sequence, because this module never parses one; it only ever receives the
//! offsets [`crate::osc133::Osc133Scanner`] already found and replays bytes through
//! [`crate::vt_grid::GridCore`], which does not care what produced them.

use std::sync::Arc;

use super::*;
use crate::osc133::{ExitStatus, Outcome, Span};

/// `Span::new` is private to `osc133` (its clamp is an invariant that module enforces on its own
/// construction paths); its fields are `pub`, so a fixture that already knows `end >= start`
/// builds one directly rather than duplicating that clamp here.
fn span(start: u64, end: u64) -> Span {
    Span { start, end }
}

fn size() -> TermSize {
    TermSize::new(4, 20)
}

fn output_event(s: &str) -> PtyEvent {
    PtyEvent::Output(Arc::from(s.as_bytes()))
}

/// A minimal envelope with only the fields this module reads populated. `prompt`/`command` are
/// never touched by `diff_since_mark`, so they are left `None` rather than faked.
fn envelope(output: Option<Span>, spans_resize: bool) -> CommandEnvelope {
    CommandEnvelope {
        id: 1,
        prompt: None,
        command: None,
        output,
        exit: ExitStatus::Code(0),
        outcome: Outcome::Finished,
        continuation_prompts: 0,
        spans_resize,
    }
}

// -------------------------------------------------------------------------------------------
// caveat 3 — `output: None`
// -------------------------------------------------------------------------------------------

#[test]
fn no_output_span_is_explicit_not_an_empty_diff() {
    let env = envelope(None, false);
    let events = vec![output_event("anything")];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    assert_eq!(outcome, DiffOutcome::NoOutputSpan);
}

// -------------------------------------------------------------------------------------------
// the absence question — three ways `changed_rows` can be empty, and only one is `Applied`
// -------------------------------------------------------------------------------------------

#[test]
fn mark_not_reached_when_the_stream_ends_before_it() {
    // `mark` is 100; the stream is 8 bytes long. The replay never gets there.
    let env = envelope(Some(span(100, 120)), false);
    let events = vec![output_event("too shrt")];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    match outcome {
        DiffOutcome::MarkNotReached { mark, stream_len } => {
            assert_eq!(mark, 100);
            assert_eq!(stream_len, 8);
        }
        other => panic!("expected MarkNotReached, got {other:?}"),
    }
}

#[test]
fn partial_when_the_stream_ends_between_mark_and_end() {
    // 5 bytes before the mark, mark at 5, declared end at 50, but only 10 bytes of output ever
    // arrive — the region is truncated, not absent.
    let env = envelope(Some(span(5, 50)), false);
    let events = vec![output_event("01234"), output_event("ABCDE")];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    match outcome {
        DiffOutcome::Partial {
            partial,
            end,
            stream_len,
        } => {
            assert_eq!(end, 50);
            assert_eq!(stream_len, 10);
            assert_eq!(partial.region_bytes, 5); // 10 total - 5 before the mark
            // No newline in the fixture, so `after` accumulates on the same row as `before`
            // rather than resetting: it is a continuation of one grid, not two independent ones.
            assert_eq!(partial.after.rows[0], "01234ABCDE");
        }
        other => panic!("expected Partial, got {other:?}"),
    }
}

#[test]
fn empty_region_is_applied_with_no_change_not_absent() {
    // mark == end == 5: the command's `C` and `D` landed at the same offset. The replay still
    // *ran* — it reached byte 5 twice, deliberately — so this must read as Applied, not as either
    // of the "never ran" shapes above.
    let env = envelope(Some(span(5, 5)), false);
    let events = vec![output_event("01234remaining")];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    match outcome {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.region_bytes, 0);
            assert!(diff.changed_rows.is_empty());
            assert_eq!(diff.before, diff.after);
        }
        other => panic!("expected Applied, got {other:?}"),
    }
}

#[test]
fn a_reached_empty_region_is_applied_no_matter_how_the_stream_is_chunked() {
    // Task 2.8's review gate, F1. Three re-chunkings of the *same* bytes with the *same* offsets.
    // The third is the counterexample: before the fix it returned `Partial { end: 5, stream_len:
    // 5 }` — "truncated" for a region that had been replayed in full — purely because no further
    // `Output` event followed the mark. That made the answer depend on PTY chunking, contradicting
    // `mark_and_end_can_fall_on_either_side_of_a_chunk_boundary` below; the two committed
    // properties were not jointly satisfiable. The discriminator is now position (`pos >= end`).
    let env = envelope(Some(span(5, 5)), false);
    let streams: Vec<(&str, Vec<PtyEvent>)> = vec![
        ("mark mid-event", vec![output_event("01234remaining")]),
        ("mark at end of stream", vec![output_event("01234")]),
        (
            "mark at end of stream, payload-free event after",
            vec![
                output_event("01234"),
                PtyEvent::Resized {
                    epoch: 1,
                    // Same size the grid was built with, so the event is a genuine no-op and the
                    // only thing varying across the three cases is the chunking.
                    size: TermSize::new(4, 20),
                },
            ],
        ),
    ];
    for (label, events) in streams {
        match diff_since_mark(&events, size(), 10, &env) {
            DiffOutcome::Applied(diff) => {
                assert_eq!(diff.region_bytes, 0, "{label}");
                assert_eq!(diff.changed_rows, Vec::<usize>::new(), "{label}");
                // Rows, not the whole `Snapshot`: a `Resized` event bumps `Snapshot::epoch` even
                // when the size is unchanged, so the third case's before/after differ in epoch
                // while their grids are identical. `changed_rows` compares rows, so rows is the
                // comparison that corresponds to it.
                assert_eq!(diff.before.rows, diff.after.rows, "{label}");
                // A positive fact about the replay, so an empty `changed_rows` is corroborated
                // rather than assumed: 5 bytes really were fed before the mark in all three.
                assert_eq!(diff.after.rows[0], "01234", "{label}");
            }
            other => panic!("expected Applied for {label}, got {other:?}"),
        }
    }
}

#[test]
fn an_empty_region_the_stream_never_reached_is_still_mark_not_reached() {
    // The other side of the `pos >= end` discriminator, and the reason it is `pos >= end` rather
    // than "a `before` snapshot exists": `mark == end == 5` against a 3-byte stream has genuinely
    // not reached the mark, so it must not be rescued into `Applied` along with the case above.
    let env = envelope(Some(span(5, 5)), false);
    let events = vec![output_event("abc")];
    assert_eq!(
        diff_since_mark(&events, size(), 10, &env),
        DiffOutcome::MarkNotReached {
            mark: 5,
            stream_len: 3
        }
    );
}

#[test]
fn a_reached_empty_region_is_applied_even_when_no_event_ever_carried_a_byte() {
    // The re-review's residual F1: the position discriminator first went into the `Some(before)`
    // arm only, so the `None` arm still concluded "the mechanism did not run" from the absence of
    // a byte-carrying `Output` event without ever consulting `pos`. `span(0, 0)` is reached at
    // position 0 — before any byte — so the initial grid IS the snapshot at `mark`, and no
    // `Output` event is needed to take it. Three stream shapes over the SAME span; the variant
    // must not depend on which one the PTY happened to produce.
    let env = envelope(Some(span(0, 0)), false);
    let streams: Vec<(&str, Vec<PtyEvent>)> = vec![
        ("no events at all", vec![]),
        (
            "events that carry zero bytes",
            vec![output_event(""), output_event("")],
        ),
        ("events that carry bytes", vec![output_event("abc")]),
    ];
    for (label, events) in streams {
        match diff_since_mark(&events, size(), 10, &env) {
            DiffOutcome::Applied(diff) => {
                assert_eq!(diff.region_bytes, 0, "{label}");
                assert_eq!(diff.changed_rows, Vec::<usize>::new(), "{label}");
                assert_eq!(diff.before.rows, diff.after.rows, "{label}");
                // Positive fact about the snapshot, so the empty `changed_rows` is corroborated:
                // `mark` is 0, so both sides are the grid before anything was fed.
                assert_eq!(diff.before.rows.len(), 4, "{label}");
                assert_eq!(diff.before.rows[0], "", "{label}");
            }
            other => panic!("expected Applied for {label}, got {other:?}"),
        }
    }
}

#[test]
fn a_non_empty_region_no_event_ever_reached_is_still_mark_not_reached() {
    // The `None`-arm complement, and the reason the uniform check is `pos >= end` rather than
    // "`mark` was reached": `span(0, 5)` over a stream that fed nothing HAS reached `mark` (0) but
    // has not replayed the region, so it must stay `MarkNotReached` rather than being swept into
    // `Applied` alongside the zero-width case above.
    let env = envelope(Some(span(0, 5)), false);
    for (label, events) in [
        ("no events at all", vec![]),
        ("events that carry zero bytes", vec![output_event("")]),
    ] {
        assert_eq!(
            diff_since_mark(&events, size(), 10, &env),
            DiffOutcome::MarkNotReached {
                mark: 0,
                stream_len: 0
            },
            "{label}"
        );
    }
}

#[test]
fn an_inverted_span_is_named_rather_than_normalised_into_a_zero_width_applied() {
    // Task 2.8's review gate, F3. `Span::new`'s clamp is private to `osc133` while `Span`'s
    // fields are `pub`, so 2.12 building a span from an untrusted `since` offset cannot reach it.
    // Unnamed, `span(10, 5)` and `span(10, 10)` returned byte-identical results.
    let events = vec![output_event("0123456789abcdef")];
    assert_eq!(
        diff_since_mark(&events, size(), 10, &envelope(Some(span(10, 5)), false)),
        DiffOutcome::InvertedSpan { start: 10, end: 5 }
    );
    // ...and the legitimate case it must not be confused with still behaves as before.
    match diff_since_mark(&events, size(), 10, &envelope(Some(span(10, 10)), false)) {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.region_bytes, 0);
            assert_eq!(diff.before, diff.after);
        }
        other => panic!("expected Applied for the zero-width span, got {other:?}"),
    }
}

// -------------------------------------------------------------------------------------------
// §6.3 — cutting mid-UTF-8 and mid-escape-sequence
//
// The rest of this file is deliberately ASCII (see the module header). These two are the
// exception, and they exist because the chunk-boundary test below justifies its ASCII-only
// fixtures by citing `GridCore::feed`'s *documentation* — a prose claim about a dependency
// standing in for a test of the integration. The behaviour is correct today; these pin it
// independently, since this module is the one that slices at arbitrary byte offsets.
// -------------------------------------------------------------------------------------------

#[test]
fn a_mark_splitting_a_multi_byte_glyph_reassembles_it_across_the_cut() {
    // "héllo" is 6 bytes: h, then é as C3 A9, then l l o. `mark` 2 lands *between* C3 and A9, so
    // the before-snapshot is taken with half a UTF-8 sequence consumed. Slicing a `&[u8]` has no
    // char-boundary requirement, and the incomplete byte is held in the parser's state rather
    // than rendered — so `before` shows "h", not "h" plus a replacement character.
    assert_eq!("héllo".len(), 6, "fixture offsets assume a 6-byte string");
    let env = envelope(Some(span(2, 6)), false);
    let events = vec![output_event("héllo")];
    match diff_since_mark(&events, size(), 10, &env) {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.before.rows[0], "h");
            assert_eq!(diff.after.rows[0], "héllo");
            assert_eq!(diff.changed_rows, vec![0]);
            assert_eq!(diff.region_bytes, 4);
        }
        other => panic!("expected Applied, got {other:?}"),
    }
}

#[test]
fn a_mark_inside_an_escape_sequence_reassembles_it_and_renders_no_escape_bytes() {
    // "\x1b[31mRED" is 8 bytes; `mark` 2 lands inside the CSI, between `[` and `3`. `end` (9) is
    // past the 8-byte stream, so this is a genuine `Partial` — the point being that cutting
    // mid-sequence neither panics nor leaks the escape bytes into the grid as text.
    assert_eq!("\x1b[31mRED".len(), 8, "fixture offsets assume an 8-byte string");
    let env = envelope(Some(span(2, 9)), false);
    let events = vec![output_event("\x1b[31mRED")];
    match diff_since_mark(&events, size(), 10, &env) {
        DiffOutcome::Partial {
            partial,
            end,
            stream_len,
        } => {
            assert_eq!(end, 9);
            assert_eq!(stream_len, 8);
            assert_eq!(partial.region_bytes, 6); // 8 total - 2 before the mark
            assert_eq!(partial.before.rows.len(), 4);
            assert_eq!(partial.before.rows[0], ""); // "\x1b[" rendered nothing
            assert_eq!(partial.after.rows[0], "RED");
            assert_eq!(partial.changed_rows, vec![0]);
        }
        other => panic!("expected Partial, got {other:?}"),
    }
}

// -------------------------------------------------------------------------------------------
// the region is exactly [mark, end) — not "the rest of the stream"
// -------------------------------------------------------------------------------------------

#[test]
fn applied_diffs_exactly_the_declared_region_and_nothing_past_end() {
    // before: "before" (6 bytes, offsets 0..6)
    // region: "NEW"    (3 bytes, offsets 6..9)
    // after:  "later"  (5 bytes, offsets 9..14) — must not appear in `after`'s snapshot.
    let env = envelope(Some(span(6, 9)), false);
    let events = vec![
        output_event("before"),
        output_event("NEW"),
        output_event("later"),
    ];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    match outcome {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.region_bytes, 3);
            assert_eq!(diff.before.rows[0], "before");
            assert_eq!(diff.after.rows[0], "beforeNEW");
            assert!(
                !diff.after.rows.iter().any(|r| r.contains("later")),
                "the region past `end` leaked into the after-snapshot: {:?}",
                diff.after.rows
            );
            assert_eq!(diff.changed_rows, vec![0]);
            // The `false` direction of `spans_resize`. Without this, hardcoding
            // `contains_repaint: true` survives the whole lib suite.
            assert!(!diff.contains_repaint);
        }
        other => panic!("expected Applied, got {other:?}"),
    }
}

#[test]
fn mark_and_end_can_fall_on_either_side_of_a_chunk_boundary() {
    // Same logical text as the test above, chunked so `mark` (6) lands inside the first Output
    // event and `end` (9) lands inside the second — proving the splitter, not just whole-event
    // boundaries. `GridCore::feed`'s own chunk-boundary guarantee (module docs) means the grid
    // itself does not care; this pins that *this* module's slicing doesn't either.
    let env = envelope(Some(span(6, 9)), false);
    let events = vec![
        output_event("befor"),  // 0..5
        output_event("eNEWla"), // 5..11, mark(6) and end(9) both fall inside this one
        output_event("ter"),    // 11..14
    ];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    match outcome {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.region_bytes, 3);
            assert_eq!(diff.before.rows[0], "before");
            assert_eq!(diff.after.rows[0], "beforeNEW");
        }
        other => panic!("expected Applied, got {other:?}"),
    }
}

// -------------------------------------------------------------------------------------------
// caveat 2 — `spans_resize`
// -------------------------------------------------------------------------------------------

#[test]
fn contains_repaint_carries_the_envelopes_flag_through_unchanged() {
    let env = envelope(Some(span(0, 4)), true);
    let events = vec![output_event("abcd")];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    match outcome {
        DiffOutcome::Applied(diff) => assert!(diff.contains_repaint),
        other => panic!("expected Applied, got {other:?}"),
    }
}

#[test]
fn a_resize_inside_the_region_does_not_panic_and_changed_rows_covers_the_longer_viewport() {
    // Shrink from 4x20 to 2x20 partway through the region. `after.rows.len()` becomes shorter
    // than `before.rows.len()`; `changed_rows` must still be sized to the longer of the two.
    let env = envelope(Some(span(0, 4)), true);
    let events = vec![
        output_event("ab"),
        PtyEvent::Resized {
            epoch: 1,
            size: TermSize::new(2, 20),
        },
        output_event("cd"),
    ];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    match outcome {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.before.rows.len(), 4);
            assert_eq!(diff.after.rows.len(), 2);
            // An equality, not a bound. `all(|&r| r < 4)` was a floor: it passes on an empty
            // vector and it passes under `.min()` in `changed_rows`, because every index of the
            // shorter 2-row viewport is also `< 4`. Rows 2 and 3 — the ones that exist in
            // `before` and are gone from `after` — are exactly what the "sized to the longer"
            // guarantee exists to surface, so they have to be named.
            assert_eq!(diff.changed_rows, vec![0, 2, 3]);
        }
        other => panic!("expected Applied, got {other:?}"),
    }
}

// -------------------------------------------------------------------------------------------
// bite-check anchor: a deliberately wrong bound must fail for the right reason
// -------------------------------------------------------------------------------------------

#[test]
fn a_mark_past_the_true_command_start_produces_a_visibly_wrong_before_snapshot() {
    // This is not a defect fixture — it is the negative control that proves `before` is actually
    // read from the byte offset given, rather than always being (e.g.) the initial empty grid.
    // `mark` here (3) lands mid-word, so `before` must show a truncated word, not "before".
    let env = envelope(Some(span(3, 9)), false);
    let events = vec![output_event("before"), output_event("NEW")];
    let outcome = diff_since_mark(&events, size(), 10, &env);
    match outcome {
        DiffOutcome::Applied(diff) => assert_eq!(diff.before.rows[0], "bef"),
        other => panic!("expected Applied, got {other:?}"),
    }
}

// Retained windows use absolute offsets while keeping their fresh-grid approximation explicit.
#[test]
fn a_nonzero_replay_start_preserves_region_offsets_across_chunks_and_resize() {
    let events = vec![
        output_event("pref"),
        PtyEvent::Resized {
            epoch: 1,
            size: size(),
        },
        output_event("ix"),
        output_event("HELLO"),
        output_event("tail"),
    ];
    let env = envelope(Some(span(106, 111)), true);
    match diff_since_mark_from(&events, size(), 10, &env, 100) {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.region_bytes, 5);
            assert_eq!(diff.before.rows[0], "prefix");
            assert_eq!(diff.after.rows[0], "prefixHELLO");
            assert_eq!(diff.changed_rows, vec![0]);
            assert!(diff.contains_repaint);
        }
        other => panic!("expected Applied, got {other:?}"),
    }
}

#[test]
fn replay_marks_before_at_and_after_the_retained_window_stay_distinct() {
    let events = vec![output_event("abc")];
    assert_eq!(
        diff_since_mark_from(
            &events,
            size(),
            10,
            &envelope(Some(span(99, 102)), false),
            100
        ),
        DiffOutcome::MarkEvicted {
            mark: 99,
            window_start: 100
        },
    );
    match diff_since_mark_from(
        &events,
        size(),
        10,
        &envelope(Some(span(100, 103)), false),
        100,
    ) {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.region_bytes, 3);
            assert_eq!(diff.before.rows[0], "");
            assert_eq!(diff.after.rows[0], "abc");
        }
        other => panic!("window boundary must be retained, got {other:?}"),
    }
    assert_eq!(
        diff_since_mark_from(
            &events,
            size(),
            10,
            &envelope(Some(span(105, 106)), false),
            100
        ),
        DiffOutcome::MarkNotReached {
            mark: 105,
            stream_len: 103
        },
    );
    match diff_since_mark_from(
        &events,
        size(),
        10,
        &envelope(Some(span(102, 106)), false),
        100,
    ) {
        DiffOutcome::Partial {
            partial,
            end,
            stream_len,
        } => {
            assert_eq!((end, stream_len), (106, 103));
            assert_eq!(partial.region_bytes, 1);
            assert_eq!(partial.before.rows[0], "ab");
            assert_eq!(partial.after.rows[0], "abc");
        }
        other => panic!("expected Partial, got {other:?}"),
    }
}

#[test]
fn an_empty_nonzero_window_reaches_only_its_starting_boundary() {
    let events: Vec<PtyEvent> = vec![];
    match diff_since_mark_from(
        &events,
        size(),
        10,
        &envelope(Some(span(100, 100)), false),
        100,
    ) {
        DiffOutcome::Applied(diff) => {
            assert_eq!(diff.region_bytes, 0);
            assert_eq!(diff.before, diff.after);
        }
        other => panic!("expected zero-width Applied, got {other:?}"),
    }
    assert_eq!(
        diff_since_mark_from(
            &events,
            size(),
            10,
            &envelope(Some(span(101, 101)), false),
            100
        ),
        DiffOutcome::MarkNotReached {
            mark: 101,
            stream_len: 100
        },
    );
    assert_eq!(
        diff_since_mark_from(
            &events,
            size(),
            10,
            &envelope(Some(span(99, 98)), false),
            100
        ),
        DiffOutcome::InvertedSpan { start: 99, end: 98 },
    );
    assert_eq!(
        diff_since_mark_from(&events, size(), 10, &envelope(None, false), 100),
        DiffOutcome::NoOutputSpan,
    );
}
