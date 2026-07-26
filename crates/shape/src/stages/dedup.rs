//! 1.4c — dedup with recovery.
//!
//! Collapses a run of identical consecutive lines to a single copy of the line plus a marker
//! stating exactly how many repeats were elided, so the collapse is recoverable in wording (the
//! reader is told the precise count, never just "..."). Collapsing only happens when it
//! actually shrinks the output — a marker is ~60 bytes, so a run of a few short lines (blank
//! lines are the commonest repetition in real logs) can make the "shaped" output bigger than the
//! original, and `truncated` must stay an honest signal of that.
//!
//! Streamed via a `Peekable` line cursor: the only state carried between lines is the current
//! line's slice and a run-length counter, never a buffered list of all lines.

use crate::ShapedResult;

/// A run shorter than this is never even considered for collapsing — cheap pre-filter before
/// the real (byte-savings) gate below, since fewer than 3 repeats can't possibly outrun a ~60
/// byte marker for any line short enough to matter.
const MIN_RUN: usize = 3;

// Ruled by 1.6, which the previous note deferred to: KEEP THE DUPLICATE. The two iterators differ
// in Item type (offsets in `monotonic`, plain slices here), so sharing one means every caller in
// the cheaper of the two pays for a tuple it discards, and the shared module would live in
// `crates/shape` where neither stage owns it. Twenty lines of obvious iterator against a
// cross-file refactor of two stages the orchestrator was told not to retune is not a trade worth
// making; the orchestrator's own line splitting uses `split_inclusive` and needs neither.
/// Iterate `raw` as newline-inclusive line slices, using `memchr` to find each boundary. `Copy`
/// so it can be wrapped in `Peekable` without ever materializing a list of all lines — the run
/// in front of the cursor is a single "current line + count" pair, not a buffer.
#[derive(Clone, Copy)]
struct Lines<'a> {
    raw: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a [u8];
    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.raw.len() {
            return None;
        }
        let start = self.pos;
        match memchr::memchr(b'\n', &self.raw[start..]) {
            Some(p) => {
                let end = start + p + 1;
                self.pos = end;
                Some(&self.raw[start..end])
            }
            None => {
                self.pos = self.raw.len();
                Some(&self.raw[start..])
            }
        }
    }
}

fn lines(raw: &[u8]) -> Lines<'_> {
    Lines { raw, pos: 0 }
}

/// Collapse runs of `MIN_RUN` or more identical consecutive lines — when doing so actually
/// shrinks the output — to one copy of the line plus a `[manifold: ...]` marker naming the
/// exact repeat count and how many were elided. Byte-identical passthrough otherwise: the
/// default, and what keeps the kill-switch trustworthy.
///
/// Note on the marker text itself: it is plain text indistinguishable from a real log line that
/// happens to carry the same words, so a coincidental or crafted `[manifold: ...]` line already
/// in the input would read as if this stage produced it. That spoofing/collision question was a
/// crate-wide marker-format concern, not something one stage could resolve alone — **closed by
/// 1.6**, which quotes payload lines that would begin with the marker prefix before any
/// marker-emitting stage runs. See `crate::neutralize_foreign_markers`. This stage is free to keep
/// emitting a plain marker precisely because that guarantee is made upstream of it.
pub fn dedup(raw: &[u8]) -> ShapedResult {
    let mut output = Vec::with_capacity(raw.len());
    let mut truncated = false;

    let mut it = lines(raw).peekable();
    while let Some(current) = it.next() {
        let mut run_len = 1;
        while it.peek() == Some(&current) {
            it.next();
            run_len += 1;
        }

        if run_len >= MIN_RUN {
            let elided = run_len - 1;
            // The run's own line ending, not a hardcoded `\n` — the corpus is Windows-captured
            // and plenty of real output is CRLF; a marker that silently switches line-ending
            // convention mid-stream is its own small corruption.
            let ending: &[u8] = if current.ends_with(b"\r\n") { b"\r\n" } else { b"\n" };
            let marker =
                format!("[manifold: previous line repeated {run_len} times total, {elided} elided]");
            let bytes_removed = elided * current.len();
            if marker.len() + ending.len() < bytes_removed {
                output.extend_from_slice(current);
                output.extend_from_slice(marker.as_bytes());
                output.extend_from_slice(ending);
                truncated = true;
                continue;
            }
        }

        for _ in 0..run_len {
            output.extend_from_slice(current);
        }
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
        raw.extend_from_slice(&repeat_line("dup\n", 20)); // long enough to beat the marker
        raw.extend_from_slice(b"unique3\n");

        let shaped = dedup(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        let out_lines: Vec<&str> = text.lines().collect();
        assert_eq!(out_lines[0], "unique1");
        assert_eq!(out_lines[1], "unique2");
        assert_eq!(out_lines[2], "dup");
        assert!(out_lines[3].contains("20 times total, 19 elided"));
        assert_eq!(out_lines[4], "unique3");
    }

    /// HIGH-2: a marker costs real bytes. Blank-line runs are the commonest repetition in real
    /// logs, and a handful of them cannot possibly outrun a ~60-byte marker — collapsing here
    /// would make "shaped" output bigger than the input, and `truncated` would then be lying
    /// about which direction the transform went.
    #[test]
    fn short_line_run_that_would_grow_the_output_stays_passthrough() {
        let raw = "\n".repeat(8).into_bytes(); // 8 blank lines, 1 byte each
        let shaped = dedup(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    #[test]
    fn trailing_newline_less_final_line_is_a_distinct_line_from_its_newline_terminated_twin() {
        // Even though the text before the newline matches, the file's final line (no \n) is
        // byte-distinct from the newline-carrying copies before it, so it can never join their
        // run — it always starts (and ends) a run of length 1, below MIN_RUN by construction.
        let mut raw = Vec::new();
        raw.extend_from_slice(&repeat_line("dup\n", 20)); // well over the byte-savings bar
        raw.extend_from_slice(b"dup"); // no trailing \n — a distinct line
        let shaped = dedup(&raw);
        assert!(shaped.truncated); // the 20 newline-carrying copies still collapse
        let text = String::from_utf8(shaped.output).unwrap();
        assert!(text.contains("20 times total, 19 elided"));
        assert!(text.ends_with("dup")); // trailing newline-less "dup" preserved verbatim
    }

    #[test]
    fn crlf_run_uses_crlf_marker_ending() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"head\r\n");
        raw.extend_from_slice(&repeat_line("dup line here\r\n", 20));
        raw.extend_from_slice(b"tail\r\n");
        let shaped = dedup(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        assert!(text.contains("elided]\r\n")); // marker itself ends with \r\n, not bare \n
        assert!(text.ends_with("tail\r\n")); // untouched trailing line intact, no stray bare \n
    }

    #[test]
    fn non_utf8_input_does_not_panic() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"ok\n");
        // 10 invalid bytes per line so the run's byte savings clear the marker overhead.
        for _ in 0..20 {
            raw.extend_from_slice(&[0xFF; 10]);
            raw.push(b'\n');
        }
        let shaped = dedup(&raw);
        assert!(shaped.truncated);
        assert!(shaped.output.starts_with(b"ok\n\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\n[manifold: "));
    }

    /// Real captured corpus data (task 1.1), not synthetic — a safety/passthrough check. This
    /// fixture's measured `redundant_line_ratio` (0.0156, see bench/corpus/manifest.json) is far
    /// below anything that would produce a 3-line-identical run, so real build-log bytes are
    /// expected to run through `dedup` without panicking and with byte-identical output.
    #[test]
    fn real_container_build_fixture_is_safe_passthrough() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/corpus/fixtures/container-build/raw.stderr.txt"
        );
        let raw = std::fs::read(path).expect("corpus fixture must exist");
        let shaped = dedup(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }

    /// Same rationale, for the fixture with the highest measured `redundant_line_ratio`
    /// (0.3364) of the six — that ratio counts non-consecutive duplicate lines too (repeated
    /// clippy help/note boilerplate across separate warnings), so it does not by itself imply a
    /// 3-in-a-row consecutive run exists.
    #[test]
    fn real_generic_noisy_other_fixture_is_safe_passthrough() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/corpus/fixtures/generic-noisy-other/raw.stderr.txt"
        );
        let raw = std::fs::read(path).expect("corpus fixture must exist");
        let shaped = dedup(&raw);
        assert!(!shaped.truncated);
        assert_eq!(shaped.output, raw);
    }
}
