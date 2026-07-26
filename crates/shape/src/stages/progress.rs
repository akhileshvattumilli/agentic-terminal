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
//! Input with no redraw signal at all (no bare `\r`, no cursor-moving/erasing/mode-toggling CSI,
//! no save/restore-cursor `ESC 7`/`ESC 8`) passes straight through unchanged — running an ordinary
//! log through a terminal emulator would needlessly risk altering trailing whitespace or line
//! wrapping for no benefit, since there is nothing to resolve. Two further bail-outs, both to
//! plain passthrough: alternate-screen content (a full TUI, out of scope — see
//! `uses_alternate_screen`), and input over the size ceiling below (a redraw signal is cheap to
//! plant; the `avt` grid it triggers is not).
//!
//! v2 note [C3] (roadmap): progress redraws are TTY-gated, so pipe-mode input rarely contains
//! them at all — this stage's real value is against the 1.4-pre PTY fixtures and P2's PTY
//! future. A near-zero pipe-mode contribution is the expected result here, not a failure.

use avt::Vt;

/// A virtual terminal sized to resolve realistic single-command output without hitting
/// scrollback or column-wrap limits, while staying cheap to allocate. The 1.4-pre PTY fixtures
/// were captured at 120x30; wider/taller than the real capture is the safe direction for
/// fidelity, since it can only avoid wrapping content the real terminal would have wrapped, never
/// invent content that was not there. 200 columns (verified to reproduce identical resolved text
/// to a wider grid against all three 1.4-pre fixtures, at roughly a third of the allocation cost)
/// is the fidelity/cost balance point; `MAX_COLLAPSE_BYTES`/`MAX_COLLAPSE_LINES` below are what
/// actually bound the worst case, not this constant.
const VT_COLS: usize = 200;
const VT_ROWS: usize = 4096;

/// Ceiling above which `collapse` bails to byte-identical passthrough rather than allocating an
/// `avt` grid. `crates/shape` is a library P2 will feed full PTY buffers into, not just the P1
/// hook's ~30 KB payload — a redraw signal as cheap as one stray `CSI K` inside an otherwise
/// enormous, unrelated buffer must not force a multi-hundred-MB terminal grid or a slow resolve
/// pass over content that was never a progress bar to begin with. Both bytes and lines are
/// checked because either alone can be cheaply gamed (one very long line stays under a line
/// ceiling; many empty lines stay under a byte ceiling for their size).
const MAX_COLLAPSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_COLLAPSE_LINES: usize = 50_000;

/// Resolve `\r`/cursor-redraw sequences in `input` into their final visible text via `avt`.
/// Byte-identical passthrough when there is no redraw signal to resolve, when the input uses the
/// alternate screen (out of scope), or when it exceeds the size ceiling above.
pub fn collapse(input: &[u8]) -> Vec<u8> {
    if !has_redraw_signal(input) || uses_alternate_screen(input) {
        return input.to_vec();
    }
    if input.len() > MAX_COLLAPSE_BYTES || count_lines(input) > MAX_COLLAPSE_LINES {
        return input.to_vec();
    }

    let text = String::from_utf8_lossy(input);
    let mut vt = Vt::new(VT_COLS, VT_ROWS);
    // Enable Line Feed/New Line Mode (LNM, `CSI 20 h`) before feeding any content. `avt`, like a
    // real terminal, starts with LNM off, meaning a bare `\n` moves the cursor down one row
    // WITHOUT returning it to column 0 — correct for a raw PTY byte stream (which always pairs
    // `\r\n`, or uses only cursor-position CSI, never a bare `\n` to mean "next line"), but wrong
    // for the LF-only text this stage will also see in pipe mode ([C3]: rare in practice, but the
    // fixtures a naive LF-only redraw could still occur in). Without this, a multi-line LF-only
    // input staircases: each line starts one column further right than the last, corrupting
    // content next to any redraw and — pathologically — inflating output size, since none of the
    // rows ever return to column 0 to be overwritten. With LNM on, LF-only input resolves
    // byte-for-byte identically to the equivalent CRLF input, which was verified directly.
    vt.feed_str("\x1b[20h");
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

/// Number of newline-terminated lines in `input`, for the size ceiling above. Uses `memchr`
/// (already a `crates/shape` dependency for the other stages) rather than a naive byte loop.
fn count_lines(input: &[u8]) -> usize {
    memchr::memchr_iter(b'\n', input).count()
}

/// True if `input` switches into the alternate screen buffer (`CSI ?1049h` or the older
/// `CSI ?47h`). `avt::Vt::text()` reads only the primary buffer, so a TUI drawing into the
/// alternate screen would silently vanish from the resolved output rather than being represented
/// — mis-resolving is worse than not resolving, so this bails the whole input to passthrough
/// instead. Full TUI capture is out of P1's scope (see the roadmap's cut list).
fn uses_alternate_screen(input: &[u8]) -> bool {
    input.windows(8).any(|w| w == b"\x1b[?1049h") || input.windows(6).any(|w| w == b"\x1b[?47h")
}

/// True if `input` contains anything a redraw could plausibly rely on: a bare carriage return
/// (not part of an ordinary CRLF line ending), a CSI sequence whose final byte moves the cursor,
/// erases part of the screen, or toggles a terminal mode, or a save/restore-cursor `ESC 7`/`ESC
/// 8`. This is detection only, not a reimplementation of what the sequence does — the resolution
/// itself is left entirely to `avt`.
///
/// Mode-toggle final bytes (`h`/`l` — DECSET/DECRST and ANSI SM/RM, e.g. `?25l`/`?25h` cursor
/// hide/show, which appear in essentially every real spinner) are included even though they don't
/// themselves move the cursor: 1.4a preserves them verbatim for this stage to consume, and
/// `redact::defang_escapes` never touches CSI at all (deferred to this pipeline). If `collapse`
/// didn't treat their presence as a signal, an input using only mode toggles (no `\r`, no
/// cursor-movement CSI) would pass through with those bytes intact, and they would reach the
/// model as literal text (`[?25l`) after the read-time pass — running it through `avt` here
/// harmlessly consumes them instead, since a mode toggle has no visible effect on `text()`.
fn has_redraw_signal(input: &[u8]) -> bool {
    let mut i = 0;
    while i < input.len() {
        match input[i] {
            b'\r' if input.get(i + 1) != Some(&b'\n') => return true,
            // Save/restore cursor (DECSC/DECRC) — not CSI, a bare two-byte ESC sequence.
            0x1b if matches!(input.get(i + 1), Some(&b'7') | Some(&b'8')) => return true,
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
                            | b'K' | b'L' | b'M' | b'P' | b'S' | b'T' | b'X' | b'd' | b'h'
                            | b'l' | b's' | b'u'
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
    fn lf_only_multiline_redraw_matches_the_crlf_result_byte_for_byte() {
        // CRITICAL regression: avt starts with LNM off, so a bare `\n` moves down WITHOUT a
        // carriage return. Pipe-mode input ([C3]: the common case) is LF-only, not CRLF — without
        // enabling LNM, a multi-line LF-only redraw staircases (each line starts one column
        // further right than the last) instead of resolving like the equivalent CRLF input.
        let crlf = b"line one\r\nline two\r\nline three\r\n\x1b[2A\x1b[Kreplaced two\r\n\r\n".to_vec();
        let lf = b"line one\nline two\nline three\n\x1b[2A\x1b[Kreplaced two\n\n".to_vec();
        assert_eq!(collapse(&crlf), collapse(&lf));
        let text = String::from_utf8(collapse(&lf)).unwrap();
        assert!(text.contains("replaced two"));
        assert!(!text.contains("line two"));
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
    fn cursor_visibility_toggle_alone_is_treated_as_a_redraw_signal() {
        // No \r, no cursor-movement CSI — just DECTCEM hide/show, as many real spinners emit
        // around a single printed character. Without treating h/l as a signal, this would pass
        // through untouched and leak `[?25l`/`[?25h` as literal text after 1.4a preserves them.
        let input = b"\x1b[?25lworking\x1b[?25h\n";
        let out = collapse(input);
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains('\x1b'));
        assert!(text.contains("working"));
    }

    #[test]
    fn alternate_screen_content_bails_to_passthrough() {
        let input = b"\x1b[?1049hfull screen tui content\x1b[?1049l\n";
        assert_eq!(collapse(input), input);
    }

    #[test]
    fn legacy_alternate_screen_content_bails_to_passthrough() {
        // Regression: `?47h` is 6 bytes (`ESC [ ? 4 7 h`), not 7 — a length mismatch here means
        // this branch of the guard can never match, and a legacy-TUI payload using the older
        // `?47h`/`?47l` pair (rather than `?1049h`/`?1049l`) would silently be mis-resolved
        // instead of bailing.
        let input = b"\x1b[?47hlegacy tui content\x1b[?47l\n";
        assert_eq!(collapse(input), input);
    }

    #[test]
    fn oversized_input_with_a_cheap_redraw_signal_bails_to_passthrough() {
        // A single CSI K inside an otherwise enormous, unrelated buffer must not force a large
        // avt grid allocation or a slow resolve over content that isn't a progress bar.
        let mut input = Vec::with_capacity(MAX_COLLAPSE_BYTES + 1024);
        input.extend(std::iter::repeat_n(b'x', MAX_COLLAPSE_BYTES + 1024));
        input.extend_from_slice(b"\x1b[K\n");
        assert_eq!(collapse(&input), input);
    }

    #[test]
    fn oversized_line_count_with_a_cheap_redraw_signal_bails_to_passthrough() {
        let mut input = Vec::new();
        for i in 0..(MAX_COLLAPSE_LINES + 10) {
            input.extend_from_slice(format!("l{i}\n").as_bytes());
        }
        input.extend_from_slice(b"\x1b[K\n");
        assert_eq!(collapse(&input), input);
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

    #[test]
    fn ansi_strip_prevents_a_leaked_escape_from_wiping_content_here() {
        // Pipeline-level regression for the fix in ansi::consume_string_sequence: an unterminated
        // OSC whose payload contains a live `ESC[2J` (erase-entire-screen) must not let that
        // escape survive 1.4a and reach this stage, where `avt` would actually execute it and
        // wipe everything printed before it.
        let raw = b"a\x1b]0;t\x1b[2Jx\nafter\n";
        let stripped = crate::stages::ansi::strip(raw);
        assert!(!stripped.contains(&0x1b), "an ESC survived 1.4a: {stripped:?}");
        let text = String::from_utf8(collapse(&stripped)).unwrap();
        assert!(text.contains('a'), "content before the leak point was wiped");
        assert!(text.contains("after"), "content after the leak point was wiped");
    }
}
