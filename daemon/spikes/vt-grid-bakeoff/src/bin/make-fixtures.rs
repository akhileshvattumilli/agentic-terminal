//! Author the three hand-written fixtures. (The fourth, `reflow-conpty`, is CAPTURED off a real
//! PTY by `capture-reflow` and cannot be authored.)
//!
//! Every expected screen in here was derived by reading the escape sequences, cell by cell, and
//! the derivation is committed alongside it. **No terminal emulator was consulted.** That is the
//! point: a fixture whose expectation came out of an implementation proves that the
//! implementation is deterministic, and nothing else.
//!
//! Run: cargo run --bin make-fixtures

use vt_grid_bakeoff::{Ev, Expected, Fixture, Provenance, Size};

fn authored(note: &str) -> Provenance {
    Provenance {
        kind: "authored".into(),
        host: "n/a".into(),
        host_path: "n/a".into(),
        // An authored fixture has no pseudoconsole, so neither flag applies. They are recorded
        // as `false` and called out here rather than omitted, because a reader comparing this
        // fixture to the captured one must not have to guess which regime it is in.
        inherit_cursor: false,
        answer_dsr: false,
        program: "n/a (authored)".into(),
        os_build: "n/a (authored)".into(),
        note: note.into(),
    }
}

fn out(s: &str) -> Ev {
    Ev::output(s.as_bytes())
}

fn main() {
    let dir = vt_grid_bakeoff::fixture_dir();
    for f in [plain_output(), resize_epoch(), sgr_cursor_soup()] {
        let path = dir.join(format!("{}.json", f.name));
        f.save(&path);
        println!("wrote {}", path.display());
    }
}

// -------------------------------------------------------------------------------------------
// 1. Plain multi-line output
// -------------------------------------------------------------------------------------------

fn plain_output() -> Fixture {
    Fixture {
        name: "plain-output".into(),
        what_it_tests: "The unremarkable path, which is the one every session spends its life on: \
             CRLF-terminated lines, one line wider than the terminal, and enough of them to scroll \
             the viewport once."
            .into(),
        provenance: authored(
            "Authored. A 6x20 viewport is small enough that the whole expected screen can be \
             derived cell by cell and checked by eye, which a realistic 24x80 fixture cannot.",
        ),
        initial_size: Size { rows: 6, cols: 20 },
        scrollback: 20,
        events: vec![
            out("manifoldd 0.0.1\r\n"),
            out("0123456789abcdefghijklmno\r\n"),
            out("second\r\n"),
            out("third\r\n"),
            out("fourth\r\n"),
            out("$ "),
        ],
        expected: Expected {
            derivation: "hand".into(),
            derivation_notes: vec![
                "Viewport is 6 rows x 20 columns, rows numbered 0..5.".into(),
                "`manifoldd 0.0.1` (15 chars) fills row 0 columns 0..14; CR LF -> (1,0)."
                    .into(),
                "`0123456789abcdefghijklmno` is 25 characters. The first 20 fill row 1 exactly, \
                 then autowrap puts `klmno` in row 2 columns 0..4, leaving the cursor at (2,5). \
                 CR returns to column 0 and LF advances to (3,0)."
                    .into(),
                "`second` -> row 3, `third` -> row 4, cursor (5,0)."
                    .into(),
                "`fourth` fills row 5, and its LF has nowhere to advance to, so the viewport \
                 SCROLLS UP by one: `manifoldd 0.0.1` leaves for scrollback, every other row moves \
                 up one, row 5 becomes blank, and the cursor stays at (5,0)."
                    .into(),
                "`$ ` writes `$` at (5,0) and a space at (5,1), leaving the cursor at (5,2). The \
                 expected row is `$` because the read API trims trailing spaces — a cell holding a \
                 space and a cell never written are the same thing to a reader of text."
                    .into(),
            ],
            screen: Some(vec![
                "0123456789abcdefghij".into(),
                "klmno".into(),
                "second".into(),
                "third".into(),
                "fourth".into(),
                "$".into(),
            ]),
            cursor: Some([5, 2]),
            markers: None,
            final_size: Size { rows: 6, cols: 20 },
        },
    }
}

// -------------------------------------------------------------------------------------------
// 2. Resize epoch
// -------------------------------------------------------------------------------------------

fn resize_epoch() -> Fixture {
    Fixture {
        name: "resize-epoch".into(),
        what_it_tests: "That the grid applies `PtyEvent::Resized` AT the marker's position in the \
             stream. The output after the marker is column-sensitive: it addresses a column that \
             exists at the old width and does not exist at the new one, so a grid that resizes \
             late puts it somewhere a grid that resizes on time does not."
            .into(),
        provenance: authored(
            "Authored. Honest limits of this fixture, stated so nobody over-reads it: it \
             discriminates LATE application (resize deferred until after the output) and it does \
             NOT discriminate EARLY application. It cannot: reflow-on-resize is precisely the \
             operation that makes an early resize converge on the same final screen. Early \
             application is covered instead by an in-grid assertion that reads the grid's size \
             BETWEEN events, and never-applied is covered by `reflow-conpty`.",
        ),
        initial_size: Size { rows: 6, cols: 20 },
        scrollback: 20,
        events: vec![
            out("\x1b[2J\x1b[H"),
            out("alpha\r\nbeta\r\n"),
            Ev::Resized {
                epoch: 1,
                size: Size { rows: 6, cols: 12 },
            },
            out("\x1b[3;15Hxy"),
            out("\x1b[6;1Hend"),
        ],
        expected: Expected {
            derivation: "hand".into(),
            derivation_notes: vec![
                "Starts 6x20. `ESC[2J` clears, `ESC[H` homes to (0,0).".into(),
                "`alpha` -> row 0, `beta` -> row 1, cursor (2,0). Both are shorter than 12 \
                 columns, so neither is touched by the resize and neither depends on reflow \
                 policy — the fixture is about the marker, not about how a crate reflows."
                    .into(),
                "The marker resizes the grid to 6x12 HERE.".into(),
                "`ESC[3;15H` is CUP to 1-based row 3, column 15 = 0-based (2,14). At 12 columns \
                 column 14 does not exist, so it clamps to the last column, 11. `x` is written at \
                 (2,11) — the final column — which sets the deferred-wrap flag, so `y` wraps to \
                 (3,0). Cursor (3,1)."
                    .into(),
                "A grid that had NOT yet resized would still be 20 wide: (2,14) is a real column \
                 there, `xy` lands at columns 14 and 15 with no wrap, and the later reflow to 12 \
                 columns cannot reproduce `x` alone on row 2 and `y` alone on row 3. That is the \
                 discrimination."
                    .into(),
                "`ESC[6;1H` -> (5,0), `end` -> row 5, cursor (5,3). Row 4 is never written."
                    .into(),
                "Row 2 is eleven spaces then `x`; trailing-space trimming does not touch it \
                 because the `x` is last."
                    .into(),
            ],
            screen: Some(vec![
                "alpha".into(),
                "beta".into(),
                "           x".into(),
                "y".into(),
                String::new(),
                "end".into(),
            ]),
            cursor: Some([5, 3]),
            markers: None,
            final_size: Size { rows: 6, cols: 12 },
        },
    }
}

// -------------------------------------------------------------------------------------------
// 3. SGR / cursor-movement soup
// -------------------------------------------------------------------------------------------

fn sgr_cursor_soup() -> Fixture {
    Fixture {
        name: "sgr-cursor-soup".into(),
        what_it_tests: "A full-screen-ish burst: SGR attributes including 256-colour and \
             truecolour, absolute cursor addressing, erase-to-end-of-line, autowrap, and a CSI \
             sequence deliberately SPLIT ACROSS TWO OUTPUT EVENTS. Nothing here assumes mode 2048 \
             or mode 2026 — spike 2.2 §6 measured both unsupported by ConPTY in both directions."
            .into(),
        provenance: authored(
            "Authored. The read API under test is text + cursor, so what this proves about SGR is \
             that the parser CONSUMES it rather than that the grid stores it faithfully: a crate \
             that mishandled `ESC[38;5;196m` would leak `38;5;196m` into the text and fail. \
             Attribute fidelity is deliberately NOT compared, because 2.5's read API does not \
             expose attributes and asserting on what is not exposed would be theatre.",
        ),
        initial_size: Size { rows: 8, cols: 24 },
        scrollback: 20,
        events: vec![
            out("\x1b[2J\x1b[H"),
            out("\x1b[1;31mRED BOLD\x1b[0m\r\n"),
            out("\x1b[4munder\x1b[24m normal\r\n"),
            out("\x1b[7mrev\x1b[27m|\x1b[3mital\x1b[23m\r\n"),
            out("\x1b[38;5;196m256col\x1b[39m \x1b[48;2;10;20;30mtruecolor\x1b[49m\r\n"),
            // The split. Everything up to and including the `;` arrives in one event and the rest
            // in the next, which is exactly what a chunked PTY read does to a sequence that
            // straddles a 16 KB boundary.
            out("\x1b[5;"),
            out("3Hmid"),
            out("\x1b[6;1H0123456789012345678901234567890"),
            out("\x1b[8;1Hx"),
            out("\x1b[3;4H\x1b[K"),
            out("\x1b[7;5H"),
        ],
        expected: Expected {
            derivation: "hand".into(),
            derivation_notes: vec![
                "Viewport 8 rows x 24 columns, rows 0..7. `ESC[2J ESC[H` clears and homes."
                    .into(),
                "`RED BOLD` -> row 0. `under normal` -> row 1. `rev|ital` -> row 2. \
                 `256col truecolor` -> row 3. Every SGR introducer is consumed and contributes no \
                 cells; cursor is (4,0) after the fourth CR LF."
                    .into(),
                "`ESC[5;` then `3Hmid` in two separate events is ONE sequence: CUP to 1-based \
                 (5,3) = 0-based (4,2). `mid` occupies row 4 columns 2..4, so the row reads two \
                 spaces then `mid`. Cursor (4,5)."
                    .into(),
                "`ESC[6;1H` -> (5,0). The payload is 31 characters. The first 24 fill row 5 \
                 exactly (`012345678901234567890123`), autowrap carries the remaining 7 \
                 (`4567890`) to row 6 columns 0..6, cursor (6,7)."
                    .into(),
                "`ESC[8;1H` -> (7,0), `x` -> row 7, cursor (7,1)."
                    .into(),
                "`ESC[3;4H` -> 0-based (2,3); `ESC[K` erases from the cursor to the end of the \
                 row, so `rev|ital` becomes `rev`. Cursor stays at (2,3)."
                    .into(),
                "`ESC[7;5H` -> 0-based (6,4). This is the final cursor position and it is on a row \
                 that already has content, so it is not confusable with a cursor left wherever the \
                 last write happened to end."
                    .into(),
            ],
            screen: Some(vec![
                "RED BOLD".into(),
                "under normal".into(),
                "rev".into(),
                "256col truecolor".into(),
                "  mid".into(),
                "012345678901234567890123".into(),
                "4567890".into(),
                "x".into(),
            ]),
            cursor: Some([6, 4]),
            markers: None,
            final_size: Size { rows: 8, cols: 24 },
        },
    }
}
