//! 1.4a — ANSI/OSC strip.
//!
//! Removes purely decorative escape sequences using `vte`'s `Perform` trait rather than a bare
//! `strip-ansi-escapes` crate, because a naive stripper deletes CSI bytes indiscriminately and
//! leaves `\r`/cursor-repositioning semantics unresolved — exactly the failure mode 1.4b exists
//! to fix. This stage only drops two escape families that have no bearing on the resolved text
//! grid:
//! - SGR (`CSI ... m`) — color/style, pure decoration;
//! - OSC / DCS / SOS / PM / APC strings — window-title writes, hyperlinks, and other
//!   side-channel commands.
//!
//! **Required order, not idempotence:** `crates/protocol/src/redact.rs::defang_escapes` also
//! neutralizes OSC/DCS, but the two are not an interchangeable pass run twice — they run at
//! different layers for different reasons, in a fixed order. This stage runs first, inside the
//! shaping pipeline, as a *shaping* concern (decluttering color/title noise from the text a model
//! reads). `defang_escapes` runs later, at read time, as the *security* backstop on whatever
//! replacement text this stage (and the rest of the pipeline) produced — and on every `mfd-mcp`
//! response, which never passes through `crates/shape` at all. Running `defang_escapes` before
//! this stage, or in its place, would leave a raw hostile OSC sequence sitting in the store's read
//! path with no shaping applied yet. The order is a dependency, not a coincidence of both existing.
//!
//! **Why OSC/DCS/SOS/PM/APC are hand-scanned instead of left to `vte`'s `Perform` callbacks:**
//! `vte` buffers a string-type sequence internally and only calls `osc_dispatch`/`hook`/`unhook`
//! *after* it sees a terminator (BEL or ST) — for an unterminated sequence, none of those
//! callbacks ever fire, so there is no `Perform` hook this stage could override to recover it: the
//! loss happens inside `vte`, before `Perform` is consulted at all. That is exactly the bug
//! `redact.rs`'s own comment documents fixing for `defang_escapes` ("a single stray `ESC ]`...
//! silently deleted the entire rest of the output"). So this stage intercepts the five string-type
//! introducers itself, *before* handing bytes to `vte::Parser`, using the identical bounded scan:
//! a terminated sequence is dropped whole; an unterminated one — bounded at the first newline,
//! since a real payload never contains one — has its collected payload emitted rather than
//! deleted. Only the introducer's two bytes (`ESC` + the family byte) are ever silently consumed,
//! exactly as in `redact.rs`. Everything else — CSI, plain ESC sequences, printable text, C0
//! controls — still goes through `vte::Parser`/`Perform` as normal, since CSI's own grammar is
//! self-bounding (a final byte in `0x40..=0x7E` always arrives within the sequence) and carries
//! none of the unbounded-string risk.
//!
//! Every CSI/ESC sequence other than SGR is reconstructed and passed through byte-for-byte,
//! because 1.4b's `avt` stage needs those bytes intact to resolve a progress-bar redraw into its
//! final visible text. Raw control bytes reached via `execute` (`\r`, `\n`, `\t`, ...) pass
//! through unchanged for the same reason, except BEL, which has no textual meaning here (it is
//! only ever an already-consumed OSC terminator or an inaudible alert).
//!
//! **Known, accepted gaps:**
//! - A CSI sequence with more than two intermediate bytes or an over-long parameter list sets
//!   `vte`'s `ignore` flag; this stage does not special-case it, so the reconstructed sequence is
//!   whatever `vte` still reports rather than a byte-exact echo of the pathological input. This is
//!   not a preservation guarantee for that case — only for well-formed CSI, which is what every
//!   known real terminal emitter (and the 1.4-pre PTY fixtures) produces.
//! - 8-bit C1 control introducers (e.g. the single byte `0x9B` as a C1 "CSI") are not
//!   special-cased and are handled however `vte`'s own 7-bit-oriented state table treats them
//!   (per `vte`'s own doc comment: "Only supports 7-bit codes. Some 8-bit codes are still
//!   supported, but they no longer work in all states."); real terminal emitters overwhelmingly
//!   use the 7-bit `ESC [` form, which is handled fully.

use vte::{Params, Parser, Perform};

/// Strip SGR color/style and OSC/DCS/SOS/PM/APC escape sequences from `input`, preserving every
/// other control/escape sequence so 1.4b can resolve cursor-driven redraws correctly. Operates on
/// raw bytes throughout, matching the rest of `crates/shape`: non-UTF-8 input is handled the same
/// as any other byte (vte's own UTF-8 decoder substitutes U+FFFD rather than panicking), not
/// rejected.
pub fn strip(input: &[u8]) -> Vec<u8> {
    let mut performer = AnsiStrip {
        out: Vec::with_capacity(input.len()),
    };
    let mut parser = Parser::new();
    let mut i = 0;
    while i < input.len() {
        if input[i] == 0x1b
            && matches!(
                input.get(i + 1),
                Some(b']') | Some(b'P') | Some(b'X') | Some(b'^') | Some(b'_')
            )
        {
            i = consume_string_sequence(input, i, &mut performer.out);
            continue;
        }
        parser.advance(&mut performer, input[i]);
        i += 1;
    }
    performer.out
}

/// Consume a string-type escape sequence (OSC `ESC ]`, DCS `ESC P`, SOS `ESC X`, PM `ESC ^`, APC
/// `ESC _`) starting at `input[start]` (which must be the `ESC` byte). Returns the index just
/// past what was consumed. See the module doc for why this exists instead of a `vte::Perform`
/// override: bounded exactly like `redact::defang_escapes` — a newline ends the scan, and an
/// unterminated payload is emitted into `out` rather than dropped, so a lone unterminated
/// introducer can only ever cost two bytes, never the rest of the buffer.
///
/// A bare `ESC` encountered *inside* an unterminated payload is dropped, not copied into the
/// emitted text — matching `defang_escapes` exactly, and for the identical reason: the payload of
/// an unterminated string sequence is untrusted, uninterpreted bytes, and copying an interior ESC
/// verbatim would let a live escape sequence (e.g. `ESC[2J`, erase-entire-screen) ride through
/// disguised as "emitted, uninterpreted text" and then actually execute once 1.4b's `avt` stage
/// consumes it. Only the two bytes of the *outer* introducer (`ESC` + the family byte) are ever
/// silently consumed; every other byte of the payload is preserved except a bare `ESC`.
fn consume_string_sequence(input: &[u8], start: usize, out: &mut Vec<u8>) -> usize {
    let mut i = start + 2; // past ESC and the family byte
    let mut payload = Vec::new();
    let mut terminated = false;
    while i < input.len() {
        match input[i] {
            0x07 => {
                i += 1;
                terminated = true;
                break;
            }
            b'\n' => break,
            0x1b if input.get(i + 1) == Some(&b'\\') => {
                i += 2;
                terminated = true;
                break;
            }
            // A bare ESC inside the payload: drop it and keep scanning, so it can never smuggle
            // a live escape sequence through as "just text" (see the doc comment above).
            0x1b => i += 1,
            b => {
                payload.push(b);
                i += 1;
            }
        }
    }
    if !terminated {
        out.extend_from_slice(&payload);
    }
    i
}

struct AnsiStrip {
    out: Vec<u8>,
}

impl Perform for AnsiStrip {
    fn print(&mut self, c: char) {
        let mut buf = [0u8; 4];
        self.out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }

    fn execute(&mut self, byte: u8) {
        if byte != 0x07 {
            self.out.push(byte);
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        // SGR is pure color/style — the one CSI family this stage actually strips.
        if action == 'm' {
            return;
        }
        self.out.push(0x1b);
        self.out.push(b'[');
        // CSI grammar order is parameter bytes, then intermediate bytes, then the final byte.
        // `vte` reports private-marker bytes (0x3c..=0x3f: '<','=','>','?', which precede the
        // parameters in the source) and ordinary intermediate bytes (0x20..=0x2f, which follow
        // them) in the same `intermediates` slice. The two ranges are mutually exclusive, so
        // splitting by byte value — rather than assuming everything in the slice goes before the
        // parameters — reconstructs both correctly (e.g. `CSI 5 SP q` stays `5 q`, not ` 5q`).
        for &b in intermediates.iter().filter(|&&b| (0x3c..=0x3f).contains(&b)) {
            self.out.push(b);
        }
        let mut first_param = true;
        for subparams in params.iter() {
            if !first_param {
                self.out.push(b';');
            }
            first_param = false;
            for (i, sub) in subparams.iter().enumerate() {
                if i > 0 {
                    self.out.push(b':');
                }
                self.out.extend_from_slice(sub.to_string().as_bytes());
            }
        }
        for &b in intermediates.iter().filter(|&&b| (0x20..=0x2f).contains(&b)) {
            self.out.push(b);
        }
        let mut buf = [0u8; 4];
        self.out.extend_from_slice(action.encode_utf8(&mut buf).as_bytes());
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        self.out.push(0x1b);
        self.out.extend_from_slice(intermediates);
        self.out.push(byte);
    }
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
    fn strips_sgr_color_but_keeps_visible_text() {
        let input = b"before \x1b[31mred\x1b[0m after\n";
        let out = strip(input);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text, "before red after\n");
    }

    #[test]
    fn strips_osc_title_write() {
        let input = "\u{1b}]0;window title\u{7}visible\n".as_bytes();
        let out = strip(input);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text, "visible\n");
    }

    #[test]
    fn preserves_carriage_return_for_the_next_stage() {
        let input = b"one\rtwo\r\nthree\n";
        let out = strip(input);
        assert_eq!(out, input);
    }

    #[test]
    fn preserves_cursor_movement_csi_for_the_next_stage() {
        // Cursor-up (A), erase-in-line (K), and absolute positioning (H) must survive. `vte`
        // fills in the default `0` for an omitted parameter, and `avt` (1.4b) clamps that default
        // per spec identically to an explicit `0` for every cursor-move/erase code exercised
        // here — that downstream clamping is what makes the byte difference from the source
        // harmless, not an accident.
        let input = b"\x1b[2Aline\x1b[K\x1b[1;1Hmore\n";
        let out = strip(input);
        assert!(out.windows(4).any(|w| w == b"\x1b[2A"));
        assert!(out.windows(4).any(|w| w.ends_with(b"K") && w.starts_with(b"\x1b[")));
        assert!(out.windows(6).any(|w| w == b"\x1b[1;1H"));
    }

    #[test]
    fn reconstructs_trailing_intermediate_after_the_parameter() {
        // DECSCUSR: `CSI Ps SP q` — the space is a trailing intermediate that belongs AFTER the
        // parameter, not before it. Placing it first (`CSI SP 5 q`) is a different, malformed
        // sequence a real terminal parser would reject.
        let input = b"\x1b[5 q";
        let out = strip(input);
        assert_eq!(out, input);
    }

    #[test]
    fn reconstructs_private_marker_and_trailing_intermediate_together() {
        // DECRQM: `CSI ? Ps $ p` — `?` is a leading private marker (before the parameter), `$` is
        // a trailing intermediate (after it). Both must land on the correct side of `25`.
        let input = b"\x1b[?25$p";
        let out = strip(input);
        assert_eq!(out, input);
    }

    #[test]
    fn passthrough_when_there_is_nothing_to_strip() {
        let input = b"plain build output\nline two\n";
        assert_eq!(strip(input), input);
    }

    #[test]
    fn non_utf8_input_does_not_panic() {
        let mut input = b"before \xff after \x1b[32mgreen\x1b[0m\n".to_vec();
        input.push(0xff);
        // Must not panic; the invalid byte becomes U+FFFD via vte's UTF-8 decoder.
        let out = strip(&input);
        assert!(String::from_utf8(out).is_ok());
    }

    #[test]
    fn unterminated_osc_does_not_swallow_the_rest_of_the_output() {
        // Regression for the exact bug `redact::defang_escapes` fixed: a stray, never-terminated
        // OSC introducer must not delete everything after it.
        let body: String = (0..200).map(|i| format!("important line {i}\n")).collect();
        let hostile = format!("\u{1b}]0;never-closed{body}");
        let out = strip(hostile.as_bytes());
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("important line 0"), "the head was eaten");
        assert!(text.contains("important line 199"), "the tail was eaten");
        assert!(!text.contains('\u{1b}'));
    }

    #[test]
    fn unterminated_osc_stops_at_the_first_newline() {
        let out = strip(b"\x1b]0;title-never-closed\nplain text after\n");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("plain text after"));
        assert!(!text.contains('\u{1b}'));
    }

    #[test]
    fn unterminated_dcs_does_not_swallow_the_rest_of_the_output() {
        let body: String = (0..50).map(|i| format!("line {i}\n")).collect();
        let hostile = format!("\u{1b}Pnever-closed-dcs{body}");
        let out = strip(hostile.as_bytes());
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("line 0"));
        assert!(text.contains("line 49"));
    }

    #[test]
    fn unterminated_apc_does_not_swallow_the_rest_of_the_output() {
        let body: String = (0..50).map(|i| format!("line {i}\n")).collect();
        let hostile = format!("\u{1b}_never-closed-apc{body}");
        let out = strip(hostile.as_bytes());
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("line 0"));
        assert!(text.contains("line 49"));
    }

    #[test]
    fn unterminated_osc_does_not_leak_an_interior_escape_sequence() {
        // Regression: an unterminated OSC whose payload itself contains a live escape (here
        // `ESC[2J`, erase-entire-screen) must not let that ESC survive into the emitted text —
        // otherwise it reaches 1.4b's `avt` stage as a real, executable sequence rather than as
        // the inert text an "emit what we couldn't safely interpret" fallback is supposed to
        // produce.
        let out = strip(b"a\x1b]0;t\x1b[2Jx\nafter\n");
        assert!(!out.contains(&0x1b), "an ESC survived stripping: {out:?}");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains('a'));
        // The bytes after the dropped ESC ("[2Jx") are preserved as inert text, not executed.
        assert!(text.contains("[2Jx"));
        assert!(text.contains("after"));
    }

    #[test]
    fn unterminated_dcs_does_not_leak_an_interior_escape_sequence() {
        let out = strip(b"a\x1bPt\x1b[2Jx\nafter\n");
        assert!(!out.contains(&0x1b), "an ESC survived stripping: {out:?}");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains('a'));
        assert!(text.contains("after"));
    }

    #[test]
    fn npm_spinner_fixture_strips_cleanly_to_the_summary_lines() {
        let input = fixture("npm-install-pty");
        let out = strip(&input);
        let text = String::from_utf8(out).unwrap();
        // Color (SGR) is gone...
        assert!(!text.contains("\x1b[32m"));
        assert!(!text.contains("\x1b[1m"));
        // ...and so is the OSC title payload, which this fixture sets twice ("npm", then
        // "npm install") — dropping OSC content entirely is the point, not just its escape bytes.
        assert!(!text.contains("npm install"));
        // But cursor-visibility/positioning survives for 1.4b.
        assert!(text.contains("\x1b[?25h") || text.contains("\x1b[?25l"));
        assert!(text.contains("added 85 packages"));
        assert!(text.contains("0 vulnerabilities"));
    }

    #[test]
    fn docker_build_fixture_strips_cleanly_and_keeps_cursor_bytes() {
        let input = fixture("docker-build-pty");
        let out = strip(&input);
        let text = String::from_utf8(out).unwrap();
        // No SGR/OSC survives...
        assert!(!text.contains("\x1b[36m"));
        assert!(!text.contains("\x1b[m"));
        // ...but absolute cursor positioning, needed by 1.4b, does.
        assert!(text.contains("\x1b[2;1H"));
    }
}
