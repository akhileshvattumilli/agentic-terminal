//! Shaping pipeline (P0: mechanical head/tail truncation, task 0.5).
//!
//! This is the L2 backstop: a byte-level, content-blind truncation that keeps the
//! process alive when neither the L1 rewrite (0.4) nor a real shaping pipeline
//! (Phase 1, task 1.4) applies. It graduates into Phase 1 rather than being thrown
//! away, so the constants below are chosen conservatively and documented, not tuned.
//!
//! Operates on raw bytes throughout — no `String` conversion of the payload — so
//! non-UTF-8 output (binary noise mixed into a build log, a stray invalid byte
//! sequence) is truncated the same as any other input instead of panicking.

pub mod opts;
pub mod stages;

// The shaping interface is frozen in `opts` (task 1.3f) so Wave 2's parallel tracks all compile
// against one definition. Re-exported here because `shape::shape` returns `ShapedResult` and
// callers should not need to know which module it lives in.
pub use opts::{ShapeOpts, ShapeProfile, ShapedResult};

/// Lines above this count make a payload eligible for truncation. 200 is a placeholder:
/// large enough that ordinary command output (a typical `npm install`, a short test run)
/// passes untouched, small enough that a runaway build/log dump gets caught. Tune with
/// real fixture data in Phase 1.
const LINE_THRESHOLD: usize = 200;

/// Bytes above this count make a payload eligible for truncation, independent of line
/// count (catches a few enormous lines that wouldn't trip `LINE_THRESHOLD`). 16 KiB is a
/// placeholder guess at "meaningfully bigger than a normal tool result."
const BYTE_THRESHOLD: usize = 16 * 1024;

/// Lines kept from the start of a truncated payload.
const HEAD_LINES: usize = 80;

/// Lines kept from the end of a truncated payload.
const TAIL_LINES: usize = 80;

/// Split `raw` into head/tail-truncated output when it exceeds threshold, else return it
/// unchanged. Byte-identical passthrough below threshold is load-bearing: it is what lets
/// the P0 spike measure interception fidelity for small/ordinary output, not shaping.
pub fn shape(raw: &[u8]) -> ShapedResult {
    let lines: Vec<&[u8]> = raw.split_inclusive(|&b| b == b'\n').collect();

    let over_threshold = raw.len() > BYTE_THRESHOLD || lines.len() > LINE_THRESHOLD;
    // If there aren't enough lines to leave a real gap between head and tail, truncating
    // would either duplicate lines or elide nothing — so passthrough instead. This also
    // covers the pathological case of one giant line: `lines.len() == 1` never exceeds
    // `HEAD_LINES + TAIL_LINES`, so it correctly falls back to passthrough rather than
    // being torn mid-line.
    if !over_threshold || lines.len() <= HEAD_LINES + TAIL_LINES {
        return ShapedResult {
            output: raw.to_vec(),
            truncated: false,
        };
    }

    let head = &lines[..HEAD_LINES];
    let tail = &lines[lines.len() - TAIL_LINES..];
    let elided = &lines[HEAD_LINES..lines.len() - TAIL_LINES];
    let elided_bytes: usize = elided.iter().map(|l| l.len()).sum();

    let mut output = Vec::with_capacity(raw.len());
    for l in head {
        output.extend_from_slice(l);
    }
    output.extend_from_slice(
        format!(
            "[manifold: {} lines / {} bytes elided — full output recoverable in P1 via buffer store]\n",
            elided.len(),
            elided_bytes
        )
        .as_bytes(),
    );
    for l in tail {
        output.extend_from_slice(l);
    }

    ShapedResult {
        output,
        truncated: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_of(n: usize, prefix: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        for i in 0..n {
            buf.extend_from_slice(format!("{prefix}{i}\n").as_bytes());
        }
        buf
    }

    #[test]
    fn identity_stub_is_byte_identical() {
        let raw = b"line1\r\nline2 \x1b[31mred\x1b[0m\n";
        let shaped = shape(raw);
        assert_eq!(shaped.output, raw);
        assert!(!shaped.truncated);
    }

    #[test]
    fn below_threshold_is_passthrough() {
        let raw = lines_of(150, "l");
        let shaped = shape(&raw);
        assert_eq!(shaped.output, raw);
        assert!(!shaped.truncated);
    }

    #[test]
    fn above_line_threshold_truncates_with_marker_and_preserves_head_tail() {
        let raw = lines_of(500, "l");
        let shaped = shape(&raw);
        assert!(shaped.truncated);

        let text = String::from_utf8(shaped.output).unwrap();
        let out_lines: Vec<&str> = text.lines().collect();

        // Head preserved exactly.
        for (i, line) in out_lines.iter().enumerate().take(HEAD_LINES) {
            assert_eq!(*line, format!("l{i}"));
        }
        // Tail preserved exactly.
        for i in 0..TAIL_LINES {
            assert_eq!(
                out_lines[out_lines.len() - TAIL_LINES + i],
                format!("l{}", 500 - TAIL_LINES + i)
            );
        }
        // Marker sits between head and tail with the correct elided count.
        let marker = out_lines[HEAD_LINES];
        assert!(marker.starts_with("[manifold: "));
        assert!(marker.contains(&format!("{} lines", 500 - HEAD_LINES - TAIL_LINES)));
        assert!(marker.contains("bytes elided"));
    }

    #[test]
    fn above_byte_threshold_with_few_lines_truncates() {
        // One line under LINE_THRESHOLD but well over BYTE_THRESHOLD per line, repeated
        // enough times to leave a real head/tail gap.
        let mut raw = Vec::new();
        for i in 0..300 {
            raw.extend_from_slice(format!("{i}:{}\n", "x".repeat(100)).as_bytes());
        }
        assert!(raw.len() > BYTE_THRESHOLD);
        let shaped = shape(&raw);
        assert!(shaped.truncated);
        assert!(shaped.output.len() < raw.len());
    }

    #[test]
    fn too_few_lines_to_leave_a_gap_is_passthrough_even_if_huge() {
        // A single enormous line: over BYTE_THRESHOLD, but only 1 line — nothing sensible
        // to elide between a head and a tail, so this must fall back to passthrough.
        let raw = "x".repeat(BYTE_THRESHOLD * 2).into_bytes();
        let shaped = shape(&raw);
        assert_eq!(shaped.output, raw);
        assert!(!shaped.truncated);
    }

    #[test]
    fn non_utf8_input_does_not_panic() {
        let mut raw = Vec::new();
        for i in 0..500u32 {
            raw.extend_from_slice(format!("l{i}").as_bytes());
            raw.push(0xFF); // invalid UTF-8 byte
            raw.push(b'\n');
        }
        let shaped = shape(&raw);
        assert!(shaped.truncated);
        // Head/tail preserved byte-for-byte, invalid bytes included.
        assert!(shaped.output.starts_with(b"l0\xFF\n"));
    }

    #[test]
    fn crlf_input_is_handled() {
        let mut raw = Vec::new();
        for i in 0..500 {
            raw.extend_from_slice(format!("l{i}\r\n").as_bytes());
        }
        let shaped = shape(&raw);
        assert!(shaped.truncated);
        let text = String::from_utf8(shaped.output).unwrap();
        let out_lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(out_lines[0], "l0\r");
        assert_eq!(out_lines[HEAD_LINES - 1], format!("l{}\r", HEAD_LINES - 1));
    }
}
