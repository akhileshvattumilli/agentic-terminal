//! 1.4b — CR/progress collapse.
//!
//! Progress bars and spinners redraw a line (or a small region) repeatedly using `\r` and/or
//! cursor-repositioning CSI sequences, rather than emitting a new line per frame. 1.4a strips
//! color/OSC noise but deliberately leaves those redraw bytes intact — resolving what they *do*
//! is this stage's job. Per the roadmap: feed the affected region through `avt`'s terminal
//! emulation and read back the resolved visible text; never hand-reimplement cursor semantics
//! (e.g. treating `\r` as "truncate to start of line" breaks the moment a redraw is shorter than
//! the line it overwrites, or a sequence repositions the cursor mid-screen instead of to column
//! 0 — exactly the class of bug a real terminal emulator exists to avoid).
//!
//! Input with no redraw signal at all (no bare `\r`, no cursor-moving/erasing CSI) passes
//! straight through unchanged — running an ordinary log through a terminal emulator would
//! needlessly risk altering trailing whitespace or line wrapping for no benefit, since there is
//! nothing to resolve.
//!
//! v2 note [C3] (roadmap): progress redraws are TTY-gated, so pipe-mode input rarely contains
//! them at all — this stage's real value is against the 1.4-pre PTY fixtures and P2's PTY
//! future. A near-zero pipe-mode contribution is the expected result here, not a failure.

use avt::Vt;

/// A virtual terminal generously sized so realistic single-command output resolves without
/// hitting scrollback or column-wrap limits. The 1.4-pre PTY fixtures were captured at 120x30;
/// wider/taller than the real capture is the safe direction, since it can only avoid wrapping
/// content the real terminal would have wrapped, never invent content that was not there.
const VT_COLS: usize = 512;
const VT_ROWS: usize = 4096;

/// Resolve `\r`/cursor-redraw sequences in `input` into their final visible text via `avt`.
/// Byte-identical passthrough when there is no redraw signal to resolve.
pub fn collapse(input: &[u8]) -> Vec<u8> {
    if !has_redraw_signal(input) {
        return input.to_vec();
    }

    let text = String::from_utf8_lossy(input);
    let mut vt = Vt::new(VT_COLS, VT_ROWS);
    vt.feed_str(&text);

    // `Vt::text()` already trims trailing whitespace per line; drop the trailing blank rows the
    // fixed-size virtual terminal pads out with, since those never held real content.
    let mut lines = vt.text();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }

    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out.into_bytes()
}

/// True if `input` contains anything a redraw could plausibly rely on: a bare carriage return
/// (not part of an ordinary CRLF line ending), or a CSI sequence whose final byte moves the
/// cursor or erases part of the screen. This is detection only, not a reimplementation of what
/// the sequence does — the resolution itself is left entirely to `avt`.
fn has_redraw_signal(input: &[u8]) -> bool {
    let mut i = 0;
    while i < input.len() {
        match input[i] {
            b'\r' if input.get(i + 1) != Some(&b'\n') => return true,
            0x1b if input.get(i + 1) == Some(&b'[') => {
                let mut j = i + 2;
                while j < input.len() && matches!(input[j], 0x30..=0x3f) {
                    j += 1;
                }
                while j < input.len() && matches!(input[j], 0x20..=0x2f) {
                    j += 1;
                }
                if let Some(&final_byte) = input.get(j) {
                    if matches!(
                        final_byte,
                        b'A' | b'B' | b'C' | b'D' | b'E' | b'F' | b'G' | b'H' | b'f' | b'J'
                            | b'K' | b'S' | b'T' | b'd'
                    ) {
                        return true;
                    }
                }
                i = j;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            "{}/../../bench/pty-escapes/fixtures/{name}/raw.pty-bytes.txt",
            env!("CARGO_MANIFEST_DIR")
        );
        fs::read(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
    }

    #[test]
    fn passthrough_when_there_is_no_redraw_signal() {
        let input = b"plain line one\nplain line two\r\nplain line three\n";
        assert_eq!(collapse(input), input);
    }

    #[test]
    fn plain_carriage_return_redraw_keeps_only_the_final_frame() {
        let input = b"spin |\rspin /\rspin -\rspin done\n";
        let out = collapse(input);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("spin done"));
        assert!(!text.contains("spin |"));
        assert!(!text.contains("spin /"));
        assert!(!text.contains("spin -"));
    }

    #[test]
    fn shorter_redraw_does_not_leave_stale_trailing_characters() {
        // A real terminal blanks the rest of the line only on an explicit erase — a hand-rolled
        // "\r means truncate to column 0" implementation would get this case right by accident
        // and the erase-in-line case wrong; avt gets both right because it is a real emulator.
        let input = b"loading 100%\r\x1b[Kdone\n";
        let out = collapse(input);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("done"));
        assert!(!text.contains("100%"));
    }

    #[test]
    fn npm_spinner_fixture_collapses_to_the_final_frame_once() {
        let input = fixture("npm-install-pty");
        let out = collapse(&input);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(
            text.matches("added 85 packages").count(),
            1,
            "final summary line must appear exactly once, not once per redraw frame"
        );
        // None of the individual spinner frames should survive as standalone content.
        assert!(!text.contains('\r'));
    }

    #[test]
    fn git_clone_fixture_keeps_final_progress_percentage_once() {
        let input = fixture("git-clone-progress-pty");
        let out = collapse(&input);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(
            text.matches("Receiving objects: 100%").count(),
            1,
            "the final redraw frame must survive exactly once, not every intermediate percentage"
        );
        assert!(!text.contains("Receiving objects:   0%"));
    }

    #[test]
    fn docker_build_fixture_resolves_multi_line_cursor_redraws() {
        let input = fixture("docker-build-pty");
        let out = collapse(&input);
        let text = String::from_utf8(out).unwrap();
        // Some resolved content must remain — the multi-line cursor-positioned redraw region
        // must not collapse to nothing.
        assert!(!text.trim().is_empty());
        assert!(!text.contains('\r'), "a raw redraw carriage return survived collapse");
    }

    #[test]
    fn non_utf8_input_does_not_panic() {
        let mut input = b"loading\r".to_vec();
        input.push(0xff);
        input.extend_from_slice(b"done\n");
        // Must not panic; from_utf8_lossy substitutes U+FFFD for the invalid byte.
        let out = collapse(&input);
        assert!(String::from_utf8(out).is_ok());
    }
}
