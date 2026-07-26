//! 1.4c — dedup with recovery.
//!
//! Collapses a run of identical consecutive lines to a single copy of the line plus a marker
//! stating exactly how many repeats were elided, so the collapse is recoverable in wording (the
//! reader is told the precise count, never just "..."). Lines are split with `memchr` and the
//! run is tracked with a single "current line + run length" pair — no whole-input hashing, no
//! per-line bookkeeping beyond the run in progress.

use crate::ShapedResult;

/// A run shorter than this is left alone: the marker line costs more bytes than collapsing one
/// or two repeats would save, so there is nothing to recover and nothing worth eliding.
const MIN_RUN: usize = 3;

/// Iterate `raw` as newline-inclusive line slices, using `memchr` to find each boundary. The
/// final line is yielded even without a trailing newline.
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

/// Collapse runs of `MIN_RUN` or more identical consecutive lines to one copy of the line plus
/// a `[manifold: ...]` marker naming the exact repeat count and how many were elided.
/// Byte-identical passthrough when no run reaches `MIN_RUN` — the default, and what keeps the
/// kill-switch trustworthy.
pub fn dedup(raw: &[u8]) -> ShapedResult {
    let all_lines: Vec<&[u8]> = lines(raw).collect();
    if all_lines.is_empty() {
        return ShapedResult {
            output: raw.to_vec(),
            truncated: false,
        };
    }

    let mut output = Vec::with_capacity(raw.len());
    let mut truncated = false;
    let mut i = 0;
    while i < all_lines.len() {
        let current = all_lines[i];
        let mut run_len = 1;
        while i + run_len < all_lines.len() && all_lines[i + run_len] == current {
            run_len += 1;
        }

        if run_len >= MIN_RUN {
            // `current` is guaranteed to end with `\n` here: the only line in `raw` that can
            // lack a trailing newline is the file's final physical line, and nothing else can
            // be byte-equal to a newline-less line while itself carrying one — so that line can
            // only ever start a run of length 1, which never reaches `MIN_RUN`.
            output.extend_from_slice(current);
            let elided = run_len - 1;
            output.extend_from_slice(
                format!("[manifold: previous line repeated {run_len} times total, {elided} elided]\n")
                    .as_bytes(),
            );
            truncated = true;
        } else {
            for _ in 0..run_len {
                output.extend_from_slice(current);
            }
        }
        i += run_len;
    }

    ShapedResult { output, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repeat_line(line: &str, n: usize) -> Vec<u8> {
        line.repeat(n).into_bytes()
    }

    #[test]
    fn below_min_run_is_passthrough() {
        let raw = b"a\nb\nb\nc\n".to_vec(); // "b" repeats only twice
        let shaped = dedup(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn run_of_500_identical_lines_collapses_with_exact_count() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"start\n");
        raw.extend_from_slice(&repeat_line("noisy line\n", 500));
        raw.extend_from_slice(b"end\n");

        let shaped = dedup(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        let out_lines: Vec<&str> = text.lines().collect();

        assert_eq!(out_lines[0], "start");
        assert_eq!(out_lines[1], "noisy line");
        assert!(out_lines[2].starts_with("[manifold: "));
        assert!(out_lines[2].contains("500 times total"));
        assert!(out_lines[2].contains("499 elided"));
        assert_eq!(out_lines[3], "end");
        assert_eq!(out_lines.len(), 4);
    }

    #[test]
    fn mixed_content_collapses_only_the_qualifying_run() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"unique1\n");
        raw.extend_from_slice(b"unique2\n");
        raw.extend_from_slice(&repeat_line("dup\n", 10));
        raw.extend_from_slice(b"unique3\n");

        let shaped = dedup(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        let out_lines: Vec<&str> = text.lines().collect();
        assert_eq!(out_lines[0], "unique1");
        assert_eq!(out_lines[1], "unique2");
        assert_eq!(out_lines[2], "dup");
        assert!(out_lines[3].contains("10 times total, 9 elided"));
        assert_eq!(out_lines[4], "unique3");
    }

    #[test]
    fn trailing_newline_less_final_line_cannot_qualify_as_a_run() {
        // The file's last physical line has no \n, so it can never be byte-equal to the
        // newline-carrying copies before it — it always starts (and ends) a run of length 1,
        // which is below MIN_RUN and must pass through untouched.
        let mut raw = Vec::new();
        raw.extend_from_slice(b"dup\ndup\ndup\n");
        raw.extend_from_slice(b"dup"); // same text, but no trailing \n — a distinct line
        let shaped = dedup(&raw);
        assert!(shaped.truncated); // the first 3 "dup\n" copies still collapse
        let text = String::from_utf8(shaped.output).unwrap();
        assert!(text.contains("3 times total, 2 elided"));
        assert!(text.ends_with("dup")); // trailing newline-less "dup" preserved verbatim
    }

    #[test]
    fn non_utf8_input_does_not_panic() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"ok\n");
        for _ in 0..5 {
            raw.push(0xFF);
            raw.push(b'\n');
        }
        let shaped = dedup(&raw);
        assert!(shaped.truncated);
        assert!(shaped.output.starts_with(b"ok\n\xFF\n[manifold: "));
    }

    /// Real captured corpus data (task 1.1), not synthetic — a safety/passthrough check rather
    /// than an assertion of a specific collapse, since this fixture's measured
    /// `redundant_line_ratio` (0.0156, see bench/corpus/manifest.json) is far below anything
    /// that would produce a 3-line-identical run. The load-bearing invariant this proves: real
    /// build-log bytes run through `dedup` without panicking, and if nothing qualifies for
    /// collapse the output is byte-identical to the input.
    #[test]
    fn real_container_build_fixture_is_safe_passthrough() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/corpus/fixtures/container-build/raw.stderr.txt"
        );
        let raw = std::fs::read(path).expect("corpus fixture must exist");
        let shaped = dedup(&raw);
        if !shaped.truncated {
            assert_eq!(shaped.output, raw);
        }
    }

    /// Same rationale, for the fixture with the highest measured `redundant_line_ratio`
    /// (0.3364) of the six — the ratio counts non-consecutive duplicate lines too (repeated
    /// clippy help/note boilerplate across separate warnings), so it does not by itself imply a
    /// 3-in-a-row consecutive run exists; this only asserts dedup handles the real bytes safely.
    #[test]
    fn real_generic_noisy_other_fixture_is_safe_passthrough() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/corpus/fixtures/generic-noisy-other/raw.stderr.txt"
        );
        let raw = std::fs::read(path).expect("corpus fixture must exist");
        let shaped = dedup(&raw);
        if !shaped.truncated {
            assert_eq!(shaped.output, raw);
        }
    }
}
