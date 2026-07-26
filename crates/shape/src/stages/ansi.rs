//! 1.4a — ANSI/OSC strip.
//!
//! Removes purely decorative escape sequences using `vte`'s `Perform` trait rather than a bare
//! `strip-ansi-escapes` crate, because a naive stripper deletes CSI bytes indiscriminately and
//! leaves `\r`/cursor-repositioning semantics unresolved — exactly the failure mode 1.4b exists
//! to fix. This stage only drops the two escape families that have no bearing on the resolved
//! text grid:
//! - SGR (`CSI ... m`) — color/style, pure decoration;
//! - OSC / DCS strings — window-title writes, hyperlinks, and other side-channel commands
//!   (`crates/protocol/src/redact.rs::defang_escapes` already neutralizes OSC/DCS as a security
//!   backstop at read-time; stripping them here too is the shaping half of the same job and is
//!   idempotent with that pass — vte's default `Perform::osc_dispatch`/`hook`/`put`/`unhook` are
//!   no-ops, so they need no override to be dropped).
//!
//! Every other CSI/ESC sequence — cursor movement, erase-in-line/screen, save/restore cursor,
//! scroll, DECSET/DECRST mode toggles like cursor-hide — is reconstructed and passed through
//! byte-for-byte, because 1.4b's `avt` stage needs those bytes intact to resolve a progress-bar
//! redraw into its final visible text. Raw control bytes reached via `execute` (`\r`, `\n`,
//! `\t`, ...) pass through unchanged for the same reason, except BEL, which has no textual
//! meaning here (it is only ever an already-consumed OSC terminator or an inaudible alert).

use vte::{Params, Parser, Perform};

/// Strip SGR color/style and OSC/DCS escape sequences from `input`, preserving every other
/// control/escape sequence so 1.4b can resolve cursor-driven redraws correctly. Operates on raw
/// bytes throughout, matching the rest of `crates/shape`: non-UTF-8 input is handled the same as
/// any other byte (vte's own UTF-8 decoder substitutes U+FFFD rather than panicking), not
/// rejected.
pub fn strip(input: &[u8]) -> Vec<u8> {
    let mut performer = AnsiStrip {
        out: Vec::with_capacity(input.len()),
    };
    let mut parser = Parser::new();
    for &byte in input {
        parser.advance(&mut performer, byte);
    }
    performer.out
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
        self.out.extend_from_slice(intermediates);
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
        // Cursor-up (A), erase-in-line (K), and absolute positioning (H) must survive. vte fills
        // in the default `0` for an omitted parameter (`ESC[K` and `ESC[0K` are the same control
        // function), so the reconstruction is checked for the final byte, not exact source bytes.
        let input = b"\x1b[2Aline\x1b[K\x1b[1;1Hmore\n";
        let out = strip(input);
        assert!(out.windows(4).any(|w| w == b"\x1b[2A"));
        assert!(out.windows(4).any(|w| w.ends_with(b"K") && w.starts_with(b"\x1b[")));
        assert!(out.windows(6).any(|w| w == b"\x1b[1;1H"));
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
