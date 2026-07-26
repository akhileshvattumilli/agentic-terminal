//! 1.4d — monotonic-compression.
//!
//! Collapses a run of lines that share one numeric field — same text before and after the
//! number — whose value is *strictly* increasing, with a *constant* step, into: the first line,
//! a `[manifold: ...]` marker naming the first/last value, step, and elided count, then the
//! last line. Everything else — equal, decreasing, template-broken, sign-ambiguous, or
//! variable-step sequences — is left untouched. That is the acceptance criterion this stage
//! exists to satisfy, and it is enforced by construction rather than by test alone: a run only
//! extends while the next candidate line's value is strictly greater than the previous one and
//! shares the same digit width, and a scanned run is only ever collapsed when its step turned
//! out constant and collapsing actually shrinks the output.
//!
//! Streamed via a `Peekable` line cursor over `(offset, line)` pairs: because lines are
//! contiguous slices of the same input buffer, a run that turns out not to qualify for
//! collapsing is re-emitted as a single `raw[start..end]` slice copy — no per-line buffering of
//! the run's interior, regardless of how long it turns out to be.

use crate::ShapedResult;

/// A run shorter than this is never collapsed: first+marker+last from only 3 lines already
/// barely pays for itself, and below that there's nothing meaningful to recover.
const MIN_RUN: usize = 3;

// Ruled by 1.6, which the previous note deferred to: KEEP THE DUPLICATE. The two iterators differ
// in Item type (plain slices in `dedup`, offsets here), so sharing one means every caller in
// the cheaper of the two pays for a tuple it discards, and the shared module would live in
// `crates/shape` where neither stage owns it. Twenty lines of obvious iterator against a
// cross-file refactor of two stages the orchestrator was told not to retune is not a trade worth
// making; the orchestrator's own line splitting uses `split_inclusive` and needs neither.
/// Iterate `raw` as `(start_offset, newline-inclusive line slice)` pairs via `memchr`. `Copy` so
/// it can be wrapped in `Peekable`. The offset is what lets a non-qualifying run be re-emitted as
/// one contiguous slice instead of a buffered list of its lines.
#[derive(Clone, Copy)]
struct Lines<'a> {
    raw: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for Lines<'a> {
    type Item = (usize, &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.raw.len() {
            return None;
        }
        let start = self.pos;
        match memchr::memchr(b'\n', &self.raw[start..]) {
            Some(p) => {
                let end = start + p + 1;
                self.pos = end;
                Some((start, &self.raw[start..end]))
            }
            None => {
                self.pos = self.raw.len();
                Some((start, &self.raw[start..]))
            }
        }
    }
}

fn lines(raw: &[u8]) -> Lines<'_> {
    Lines { raw, pos: 0 }
}

/// A line's numeric template: the bytes before/after its one digit run, the parsed value, and
/// (when the numeral carries a leading zero) the padded width it must keep to render correctly.
/// `None` for a line with zero or more-than-one digit run (ambiguous which number is "the"
/// counter) or a digit run immediately preceded by `-` (a signed/negative number — reading its
/// digits as an unsigned counter would silently misread a decreasing negative sequence, e.g.
/// "-1C, -2C, -3C", as increasing). Conservative by construction rather than guessed at.
struct Templated<'a> {
    prefix: &'a [u8],
    suffix: &'a [u8],
    value: u64,
    /// `Some(width)` when the numeral has a leading zero (e.g. "007" → `Some(3)`) — the marker
    /// must reproduce that width or its restated first/last values silently lose the padding
    /// that the kept literal lines still show right next to it.
    pad_width: Option<usize>,
}

fn template_of(line: &[u8]) -> Option<Templated<'_>> {
    let content = line.strip_suffix(b"\n").unwrap_or(line);
    let content = content.strip_suffix(b"\r").unwrap_or(content);

    let first_digit = content.iter().position(u8::is_ascii_digit)?;
    if first_digit > 0 && content[first_digit - 1] == b'-' {
        return None;
    }
    let digit_run_len = content[first_digit..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let digit_end = first_digit + digit_run_len;

    // A second digit run anywhere else on the line makes it ambiguous; reject rather than guess.
    if content[digit_end..].iter().any(u8::is_ascii_digit) {
        return None;
    }

    let numeral = &content[first_digit..digit_end];
    let value: u64 = std::str::from_utf8(numeral).ok()?.parse().ok()?;
    let pad_width = (numeral.len() > 1 && numeral[0] == b'0').then_some(numeral.len());

    Some(Templated {
        prefix: &content[..first_digit],
        suffix: &content[digit_end..],
        value,
        pad_width,
    })
}

fn same_template(a: &Templated, b: &Templated) -> bool {
    a.prefix == b.prefix && a.suffix == b.suffix
}

/// Format `value` respecting `pad_width` (zero-padded to that width when set), so a marker
/// restating a padded numeral ("007") doesn't silently render it bare ("7").
fn fmt_value(value: u64, pad_width: Option<usize>) -> String {
    match pad_width {
        Some(w) => format!("{value:0w$}", w = w),
        None => value.to_string(),
    }
}

/// Collapse a run of `MIN_RUN`+ same-template, same-pad-width, strictly-increasing,
/// constant-step lines — when doing so actually shrinks the output — to first line + marker +
/// last line. Byte-identical passthrough otherwise.
///
/// See `stages::dedup`'s doc comment for the marker-spoofing note: it applied here too, and 1.6
/// closed it upstream of both stages rather than in either of them.
pub fn compress_monotonic(raw: &[u8]) -> ShapedResult {
    let mut output = Vec::with_capacity(raw.len());
    let mut truncated = false;

    let mut it = lines(raw).peekable();
    while let Some((run_start, first_line)) = it.next() {
        let first_tmpl = template_of(first_line);
        let mut run_len = 1;
        let mut last_line = first_line;
        let mut last_end = run_start + first_line.len();
        let mut prev_value = first_tmpl.as_ref().map(|t| t.value);
        let pad_width = first_tmpl.as_ref().and_then(|t| t.pad_width);
        let mut first_diff: Option<u64> = None;
        let mut step_constant = true;

        if let Some(first) = &first_tmpl {
            while let Some(&(next_start, next_line)) = it.peek() {
                let Some(next_tmpl) = template_of(next_line) else {
                    break;
                };
                if !same_template(first, &next_tmpl) || next_tmpl.pad_width != pad_width {
                    break;
                }
                let pv = prev_value.expect("prev_value is Some whenever first_tmpl is Some");
                if next_tmpl.value <= pv {
                    break;
                }
                let diff = next_tmpl.value - pv;
                match first_diff {
                    None => first_diff = Some(diff),
                    Some(fd) if diff != fd => step_constant = false,
                    Some(_) => {}
                }
                prev_value = Some(next_tmpl.value);
                last_line = next_line;
                last_end = next_start + next_line.len();
                run_len += 1;
                it.next();
            }
        }

        let collapsed = run_len >= MIN_RUN
            && step_constant
            && try_collapse(
                run_start,
                first_line,
                last_line,
                last_end,
                run_len,
                first_tmpl.as_ref().map(|t| t.value),
                prev_value,
                first_diff,
                pad_width,
                &mut output,
            );

        if !collapsed {
            // Not collapsing (below threshold, non-constant step, template/width break, or not
            // worth the bytes): re-emit the whole scanned range as one contiguous slice — safe
            // because lines are contiguous slices of `raw` in source order, so this is exactly
            // the bytes the loop walked over, without ever having buffered them individually.
            output.extend_from_slice(&raw[run_start..last_end]);
        } else {
            truncated = true;
        }
    }

    ShapedResult { output, truncated }
}

#[allow(clippy::too_many_arguments)]
fn try_collapse(
    run_start: usize,
    first_line: &[u8],
    last_line: &[u8],
    last_end: usize,
    run_len: usize,
    first_value: Option<u64>,
    last_value: Option<u64>,
    step: Option<u64>,
    pad_width: Option<usize>,
    output: &mut Vec<u8>,
) -> bool {
    let (Some(first_value), Some(last_value), Some(step)) = (first_value, last_value, step) else {
        return false;
    };

    let elided = run_len - 2; // first and last line are both kept verbatim
    let word = if elided == 1 { "line" } else { "lines" };
    let ending: &[u8] = if first_line.ends_with(b"\r\n") { b"\r\n" } else { b"\n" };
    let marker = format!(
        "[manifold: {elided} monotonic {word} elided ({}..{}, step {step})]",
        fmt_value(first_value, pad_width),
        fmt_value(last_value, pad_width)
    );

    let interior_bytes = (last_end - run_start) - first_line.len() - last_line.len();
    if marker.len() + ending.len() >= interior_bytes {
        return false;
    }

    output.extend_from_slice(first_line);
    output.extend_from_slice(marker.as_bytes());
    output.extend_from_slice(ending);
    output.extend_from_slice(last_line);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(fmt: impl Fn(u64) -> String, values: &[u64]) -> Vec<u8> {
        let mut buf = Vec::new();
        for v in values {
            buf.extend_from_slice(fmt(*v).as_bytes());
            buf.push(b'\n');
        }
        buf
    }

    #[test]
    fn strictly_increasing_constant_step_compresses_with_first_last_step() {
        let raw = lines_of(|v| format!("progress {v}%"), &[10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
        let shaped = compress_monotonic(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        let out_lines: Vec<&str> = text.lines().collect();
        assert_eq!(out_lines[0], "progress 10%");
        assert!(out_lines[1].starts_with("[manifold: "));
        assert!(out_lines[1].contains("10..100"));
        assert!(out_lines[1].contains("step 10"));
        assert!(out_lines[1].contains("8 monotonic lines elided"));
        assert_eq!(out_lines[2], "progress 100%");
        assert_eq!(out_lines.len(), 3);
    }

    /// RULING: variable-step runs are never compressed — recoverability is the phase's core
    /// guarantee, and a marker restating only first/last cannot reconstruct what the interior
    /// values actually were, unlike the constant-step case where step + count fully determines
    /// them.
    #[test]
    fn strictly_increasing_variable_step_is_not_compressed() {
        let raw = lines_of(|v| format!("downloaded {v} bytes"), &[100, 250, 4000, 8000, 20000]);
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn non_monotonic_sequence_is_not_compressed() {
        // No strictly-increasing sub-run of length >= MIN_RUN exists anywhere in this sequence.
        let raw = lines_of(|v| format!("progress {v}%"), &[45, 20, 60, 10, 80]);
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn constant_value_repeated_is_not_compressed() {
        // Equal, not increasing — must never qualify as a monotonic run.
        let raw = lines_of(|v| format!("progress {v}%"), &[50, 50, 50, 50, 50]);
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn decreasing_sequence_is_not_compressed() {
        let raw = lines_of(|v| format!("progress {v}%"), &[90, 70, 50, 30, 10]);
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn below_min_run_is_passthrough() {
        let raw = lines_of(|v| format!("progress {v}%"), &[10, 20]); // only 2 increasing
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn differing_template_breaks_the_run() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"item 1 done\n");
        raw.extend_from_slice(b"item 2 done\n");
        raw.extend_from_slice(b"widget 3 done\n"); // template changed, breaks the run
        raw.extend_from_slice(b"item 4 done\n");
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn ambiguous_multi_number_lines_are_never_candidates() {
        // Two digit runs per line (e.g. "1.207") — must not be misread as a single counter.
        let raw = lines_of(|v| format!("#5 {v}.207 fetching"), &[1, 2, 3, 4]);
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    /// HIGH-1: ignoring the sign, "1", "2", "3", "4" look increasing — which is exactly the bug
    /// this rejection prevents. "temp -1C" .. "temp -4C" is a DECREASING temperature (colder
    /// each line), and must never be read as an increasing run with the wrong values in a
    /// "recovering" marker.
    #[test]
    fn negative_prefixed_digit_runs_are_never_candidates() {
        let raw = lines_of(|v| format!("temp -{v}C"), &[1, 2, 3, 4]);
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn zero_padded_run_preserves_width_in_marker() {
        let raw = lines_of(|v| format!("chunk {v:03}"), &(7..=20).collect::<Vec<_>>());
        let shaped = compress_monotonic(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        assert!(text.contains("(007..020, step 1)"), "text was: {text}");
        assert!(text.starts_with("chunk 007\n"));
        assert!(text.trim_end().ends_with("chunk 020"));
    }

    /// A run whose padding width changes partway (e.g. an overflow boundary) breaks rather than
    /// risk restating a value at the wrong width.
    #[test]
    fn padding_width_change_breaks_the_run() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"chunk 007\n");
        raw.extend_from_slice(b"chunk 008\n");
        raw.extend_from_slice(b"chunk 5000\n"); // no longer zero-padded / different width
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    /// HIGH-2 (monotonic side): a handful of short lines cannot outrun the marker's own bytes —
    /// collapsing here would make the output bigger, so it must stay passthrough.
    #[test]
    fn short_line_run_that_would_grow_the_output_stays_passthrough() {
        let raw = lines_of(|v| format!("{v}"), &[1, 2, 3]); // "1\n2\n3\n" — 6 bytes total
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn crlf_run_uses_crlf_marker_ending() {
        let mut raw = Vec::new();
        for v in [10, 20, 30, 40, 50, 60, 70, 80, 90, 100] {
            raw.extend_from_slice(format!("progress {v}%\r\n").as_bytes());
        }
        let shaped = compress_monotonic(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        assert!(text.contains(")]\r\n")); // marker's closing bracket is followed by \r\n, not bare \n
        assert!(text.starts_with("progress 10%\r\n"));
        assert!(text.trim_end().ends_with("progress 100%"));
    }

    #[test]
    fn non_utf8_input_does_not_panic() {
        let mut raw = Vec::new();
        raw.push(0xFF);
        raw.extend_from_slice(b" progress 1%\n\xFF progress 2%\n\xFF progress 3%\n");
        let shaped = compress_monotonic(&raw);
        // Just must not panic; correctness of the templating on this input isn't asserted.
        let _ = shaped;
    }

    /// Real captured corpus data (task 1.1) — a safety/passthrough check. The container-build
    /// log's numeric lines (docker's `#N M.MMM ...` step-index + timestamp prefixes) carry two
    /// digit runs per line, which `template_of` deliberately rejects as ambiguous, so this
    /// fixture is expected to pass through unchanged; the point is proving real bytes never
    /// panic the scanner, not asserting a specific compression.
    #[test]
    fn real_container_build_fixture_is_safe_passthrough() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/corpus/fixtures/container-build/raw.stderr.txt"
        );
        let raw = std::fs::read(path).expect("corpus fixture must exist");
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn real_compiler_build_verbose_fixture_is_safe_passthrough() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/corpus/fixtures/compiler-build-verbose/raw.stderr.txt"
        );
        let raw = std::fs::read(path).expect("corpus fixture must exist");
        let shaped = compress_monotonic(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }
}
