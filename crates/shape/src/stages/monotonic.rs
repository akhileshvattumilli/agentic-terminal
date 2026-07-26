//! 1.4d — monotonic-compression.
//!
//! Collapses a run of lines that share one numeric field — same text before and after the
//! number — whose value is *strictly* increasing line-over-line into: the first line, a marker
//! naming the first/last value and the step (when constant across the run), and the last line.
//! A sequence that is not strictly increasing (equal, decreasing, or the template breaks) is
//! left untouched — that is the acceptance criterion this stage exists to satisfy, and it is
//! enforced by construction: a run only extends while the next candidate line's value is
//! strictly greater than the previous one.

use crate::ShapedResult;

/// A run shorter than this is left alone: collapsing 2 lines to first+marker+last saves
/// nothing (or loses ground) versus just keeping both.
const MIN_RUN: usize = 3;

/// Iterate `raw` as newline-inclusive line slices via `memchr`. The final line is yielded even
/// without a trailing newline.
fn lines(raw: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start >= raw.len() {
            return None;
        }
        match memchr::memchr(b'\n', &raw[start..]) {
            Some(pos) => {
                let end = start + pos + 1;
                let line = &raw[start..end];
                start = end;
                Some(line)
            }
            None => {
                let line = &raw[start..];
                start = raw.len();
                Some(line)
            }
        }
    })
}

/// A line's numeric template: the bytes before/after its one digit run, plus the parsed value.
/// `None` for a line with zero or more-than-one digit run — ambiguous which number would be
/// "the" counter, so such lines are never compression candidates. Conservative by construction.
struct Templated<'a> {
    prefix: &'a [u8],
    suffix: &'a [u8],
    value: u64,
}

fn template_of(line: &[u8]) -> Option<Templated<'_>> {
    let content = line.strip_suffix(b"\n").unwrap_or(line);
    let content = content.strip_suffix(b"\r").unwrap_or(content);

    let first_digit = content.iter().position(u8::is_ascii_digit)?;
    let digit_run_len = content[first_digit..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let digit_end = first_digit + digit_run_len;

    // A second digit run anywhere else on the line makes it ambiguous; reject rather than guess.
    if content[digit_end..].iter().any(u8::is_ascii_digit) {
        return None;
    }

    let value: u64 = std::str::from_utf8(&content[first_digit..digit_end])
        .ok()?
        .parse()
        .ok()?;

    Some(Templated {
        prefix: &content[..first_digit],
        suffix: &content[digit_end..],
        value,
    })
}

fn same_template(a: &Templated, b: &Templated) -> bool {
    a.prefix == b.prefix && a.suffix == b.suffix
}

/// Collapse a run of `MIN_RUN` or more same-template, strictly-increasing lines to first line +
/// marker + last line. Byte-identical passthrough when no run qualifies.
pub fn compress_monotonic(raw: &[u8]) -> ShapedResult {
    let all_lines: Vec<&[u8]> = lines(raw).collect();
    if all_lines.is_empty() {
        return ShapedResult {
            output: raw.to_vec(),
            truncated: false,
        };
    }
    let templates: Vec<Option<Templated>> = all_lines.iter().map(|l| template_of(l)).collect();

    let mut output = Vec::with_capacity(raw.len());
    let mut truncated = false;
    let mut i = 0;
    while i < all_lines.len() {
        let mut run_len = 1;
        if let Some(first) = &templates[i] {
            let mut prev_value = first.value;
            loop {
                let next_idx = i + run_len;
                if next_idx >= all_lines.len() {
                    break;
                }
                match &templates[next_idx] {
                    Some(t) if same_template(first, t) && t.value > prev_value => {
                        prev_value = t.value;
                        run_len += 1;
                    }
                    _ => break,
                }
            }
        }

        if run_len >= MIN_RUN {
            let first = templates[i].as_ref().unwrap();
            let last = templates[i + run_len - 1].as_ref().unwrap();
            let elided = run_len - 2; // first and last line are both kept verbatim

            // Step is only stated as a fixed number when every consecutive pair in the run
            // agrees on it; otherwise say so explicitly rather than pick one pair arbitrarily.
            let mut step_diffs = (i..i + run_len - 1).map(|k| {
                templates[k + 1].as_ref().unwrap().value - templates[k].as_ref().unwrap().value
            });
            let first_diff = step_diffs.next().unwrap();
            let step_desc = if step_diffs.all(|d| d == first_diff) {
                format!("step {first_diff}")
            } else {
                "step varies".to_string()
            };

            output.extend_from_slice(all_lines[i]);
            if !all_lines[i].ends_with(b"\n") {
                output.push(b'\n');
            }
            output.extend_from_slice(
                format!(
                    "[manifold: {elided} monotonic lines elided ({}..{}, {step_desc})]\n",
                    first.value, last.value
                )
                .as_bytes(),
            );
            output.extend_from_slice(all_lines[i + run_len - 1]);
            truncated = true;
        } else {
            // Not collapsing: every line the scan consumed (all of `run_len`, not just the
            // first) must still reach the output, or a below-threshold run silently drops its
            // interior lines.
            for line in &all_lines[i..i + run_len] {
                output.extend_from_slice(line);
            }
        }
        i += run_len;
    }

    ShapedResult { output, truncated }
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

    #[test]
    fn strictly_increasing_variable_step_compresses_and_says_step_varies() {
        let raw = lines_of(|v| format!("downloaded {v} bytes"), &[100, 250, 4000]);
        let shaped = compress_monotonic(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        assert!(text.contains("100..4000"));
        assert!(text.contains("step varies"));
        assert!(text.contains("1 monotonic lines elided"));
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
        if !shaped.truncated {
            assert_eq!(shaped.output, raw);
        }
    }

    #[test]
    fn real_compiler_build_verbose_fixture_is_safe_passthrough() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/corpus/fixtures/compiler-build-verbose/raw.stderr.txt"
        );
        let raw = std::fs::read(path).expect("corpus fixture must exist");
        let shaped = compress_monotonic(&raw);
        if !shaped.truncated {
            assert_eq!(shaped.output, raw);
        }
    }
}
