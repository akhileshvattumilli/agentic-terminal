//! 1.4e — error-biased truncation.
//!
//! The one stage that drops content on the basis of what it appears to mean, so it runs last and
//! it is the only stage with a hard retention invariant: **a line the detector flags is never
//! dropped.** Everything else — head anchor, tail anchor, budget — yields to that.
//!
//! The shape of the algorithm follows from what it is protecting. P0's backstop (`shape::shape`)
//! keeps a fixed head and tail and elides the middle, which is content-blind by design: a failing
//! test announced at line 120 of 288 lands in the elided region and is gone. This stage keeps the
//! same head/tail *anchors* — they are what makes the output readable, telling the reader what ran
//! and how it ended — but treats them as budget-funded rather than guaranteed, and funds the
//! detected error regions first.
//!
//! **Priority order, stated once because everything below depends on it:**
//! 1. Detected error regions (each flagged line plus a small context window). Never dropped.
//! 2. The tail anchor, taken from the end inward. Tail before head because the summary verdict
//!    is where a reader looks first.
//! 3. The head anchor, taken from the start outward.
//! 4. Everything else, elided into one `[manifold: …]` marker per contiguous gap.
//!
//! **When retention and budget conflict, retention wins and the budget is exceeded.** With
//! `max_shaped_bytes` at its P2-derived default of ~2 KB this is not a corner case: a real
//! 288-line `cargo test` run with three failures carries more than 2 KB of failure detail on its
//! own, so the anchors shrink to nothing and the result still overruns. That is the honest
//! outcome — the alternative is dropping the error content the phase's §12 criterion exists to
//! protect — but it means 1.6 must expect an over-budget result from this stage and decide what
//! to do about it at composition time. Flagged in the 1.4e report rather than papered over.
//!
//! **Not streamable, unlike `dedup`/`monotonic`.** Error-biased truncation cannot know whether a
//! line is droppable until it has seen the whole payload — a failure at the last line changes
//! what the budget can afford at the first. The line index is offsets into the caller's buffer,
//! not copies, so the cost is one `Vec<(usize, usize)>`, not a second copy of the payload.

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
/// is a real and currently-unclosed gap — no stage in the pipeline can shrink it. Routed to 1.6.
const MIN_LINES: usize = 3;

/// Truncate `raw` to fit `opts.max_shaped_bytes` while never dropping a line the detector flags.
///
/// Byte-identical passthrough when the payload is below `opts.line_threshold`/`opts.byte_threshold`,
/// when it is too short to elide anything meaningful, or when truncating would not actually shrink
/// it — `truncated` stays an honest signal of whether bytes were removed, which is what makes the
/// kill-switch trustworthy.
pub fn truncate(raw: &[u8], opts: &ShapeOpts) -> ShapedResult {
    let lines = line_ranges(raw);
    let n = lines.len();

    let over_threshold = raw.len() > opts.byte_threshold || n > opts.line_threshold;
    if !over_threshold || n < MIN_LINES {
        return passthrough(raw);
    }

    // Step 1 — fund the error regions. These are marked before anything else and never unmarked.
    let mut keep = vec![false; n];
    for i in 0..n {
        if detector::is_error_line(&raw[lines[i].0..lines[i].1]) {
            let from = i.saturating_sub(CONTEXT_BEFORE);
            let to = (i + CONTEXT_AFTER + 1).min(n);
            keep[from..to].fill(true);
        }
    }

    // Step 2 — spend what is left of the budget on the anchors, tail first, one line at a time,
    // stopping a side as soon as its next line would not fit. Re-rendering to measure is O(n) per
    // step and there are at most HEAD_LINES + TAIL_LINES steps; the payloads this runs on are
    // tool output, not a data set, so the clarity is worth more than the constant factor.
    let head_limit = HEAD_LINES.min(n);
    let tail_start = n.saturating_sub(TAIL_LINES);
    let (mut head_open, mut tail_open) = (true, true);
    let mut take_tail = true;
    let (mut h, mut t) = (0usize, n);

    while head_open || tail_open {
        // Lines already funded by step 1 cost nothing to pass over.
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
        if rendered_len(raw, &lines, &keep) > opts.max_shaped_bytes {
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

    // An output consisting only of an elision marker tells the reader nothing at all. If the
    // budget could not afford even one anchor line, keep the first one and overrun.
    if !keep.iter().any(|&k| k) {
        keep[0] = true;
    }

    if keep.iter().all(|&k| k) {
        return passthrough(raw);
    }

    let mut output = Vec::with_capacity(opts.max_shaped_bytes.min(raw.len()));
    walk(raw, &lines, &keep, |chunk| output.extend_from_slice(chunk));

    // Honesty gate, as in `dedup`: markers cost bytes, and a "truncation" that grew the payload
    // is not a truncation.
    if output.len() >= raw.len() {
        return passthrough(raw);
    }
    ShapedResult {
        output,
        truncated: true,
    }
}

fn passthrough(raw: &[u8]) -> ShapedResult {
    ShapedResult {
        output: raw.to_vec(),
        truncated: false,
    }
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
fn walk<F: FnMut(&[u8])>(raw: &[u8], lines: &[(usize, usize)], keep: &[bool], mut emit: F) {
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
        emit(&marker(raw, lines, from, i));
    }
}

fn rendered_len(raw: &[u8], lines: &[(usize, usize)], keep: &[bool]) -> usize {
    let mut total = 0;
    walk(raw, lines, keep, |chunk| total += chunk.len());
    total
}

/// The elision marker for dropped lines `from..to`. States the exact line and byte counts, and
/// that the detector found nothing in the region — the reader is told what went and on what
/// grounds, never just "...".
///
/// The marker takes its line ending from the region it replaces, not a hardcoded `\n`: the corpus
/// is Windows-captured and plenty of real output is CRLF, and switching convention mid-stream is
/// its own small corruption (same rule as `stages::dedup`).
fn marker(raw: &[u8], lines: &[(usize, usize)], from: usize, to: usize) -> Vec<u8> {
    let elided_lines = to - from;
    let elided_bytes = lines[to - 1].1 - lines[from].0;
    let first = &raw[lines[from].0..lines[from].1];
    let ending: &[u8] = if first.ends_with(b"\r\n") { b"\r\n" } else { b"\n" };

    let mut m = format!(
        "[manifold: {elided_lines} lines / {elided_bytes} bytes elided, no error signal detected — recoverable via buffer store]"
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
    #[test]
    fn the_mid_marker_p0_drops_is_retained() {
        let raw = read_fixture("injected-errors", "cargo-test-long");
        assert!(
            !String::from_utf8_lossy(&crate::shape(&raw).output)
                .contains("test test_120_marker_mid ... FAILED"),
            "precondition: the P0 backstop is supposed to drop this marker"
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

    /// Retention outranks the budget, and the overrun is bounded by the error content itself —
    /// not by how much surrounding noise there was.
    #[test]
    fn error_content_survives_a_budget_far_too_small_to_hold_it() {
        let mut raw = Vec::new();
        for i in 0..300 {
            raw.extend_from_slice(format!("noise line {i}\n").as_bytes());
            if i % 10 == 0 {
                raw.extend_from_slice(format!("error: failure number {i}\n").as_bytes());
            }
        }
        let shaped = truncate(&raw, &opts(64));
        let text = String::from_utf8_lossy(&shaped.output);
        for i in (0..300).step_by(10) {
            assert!(text.contains(&format!("error: failure number {i}")));
        }
        assert!(shaped.output.len() < raw.len(), "still a net reduction");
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

    /// Every line flagged means nothing is droppable, so the result must be the input, not the
    /// input plus zero markers and a `truncated: true` lie.
    #[test]
    fn an_all_error_payload_is_passthrough() {
        let mut raw = Vec::new();
        for i in 0..300 {
            raw.extend_from_slice(format!("error: everything is broken, line {i}\n").as_bytes());
        }
        let shaped = truncate(&raw, &opts(512));
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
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

    /// The profile is carried but not yet consulted — 1.5 is what parameterizes per-profile
    /// behavior (at minimum protecting `TestRunnerFailure`'s summary region). Asserted so the
    /// current answer to "does the profile change anything here?" is written down rather than
    /// assumed either way.
    #[test]
    fn profile_does_not_yet_change_behavior() {
        let raw = read_fixture("injected-errors", "cargo-test-long");
        let generic = truncate(&raw, &ShapeOpts::default());
        let test_runner = truncate(
            &raw,
            &ShapeOpts {
                profile: ShapeProfile::TestRunnerFailure,
                ..ShapeOpts::default()
            },
        );
        assert_eq!(generic.output, test_runner.output);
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

    /// Pins the retention-vs-budget overrun documented at the top of this file, so it stays a
    /// known, sized number rather than a surprise 1.6 discovers at composition time.
    /// `cargo-test-long` carries 16 detected lines whose regions total more than the 2 KB
    /// `max_shaped_bytes` default; `jest-test-long`, with 12, fits. Both figures are recorded in
    /// `bench/injected-errors/results-1.4e.md`.
    #[test]
    fn the_budget_overrun_is_bounded_and_only_where_expected() {
        let cargo = truncate(
            &read_fixture("injected-errors", "cargo-test-long"),
            &ShapeOpts::default(),
        );
        assert!(
            (2048..2600).contains(&cargo.output.len()),
            "cargo-test-long shaped to {} bytes; the documented overrun is ~2428",
            cargo.output.len()
        );

        let jest = truncate(
            &read_fixture("injected-errors", "jest-test-long"),
            &ShapeOpts::default(),
        );
        assert!(
            jest.output.len() <= 2048,
            "jest-test-long fits the budget; got {} bytes",
            jest.output.len()
        );
    }
}

