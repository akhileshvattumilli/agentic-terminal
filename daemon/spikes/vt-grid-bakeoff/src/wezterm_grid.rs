//! Candidate 2: `wezterm-term`, git, rev `d1b7c0c9`.
//!
//! Two knobs matter and are exposed as constructor arguments rather than buried, because the
//! bake-off has to report on both: `enable_conpty_quirks` (wezterm has an explicit ConPTY mode —
//! `Screen::resize` reads it as `resize_preserves_scrollback`, and `Performer` reads it when
//! deciding whether a full-width line is marked wrapped) and the scrollback size.

use std::sync::Arc;

use wezterm_term::color::ColorPalette;
use wezterm_term::{Terminal, TerminalConfiguration, TerminalSize};

use crate::{GridUnderTest, Size};

#[derive(Debug)]
struct Config {
    scrollback: usize,
}

impl TerminalConfiguration for Config {
    fn scrollback_size(&self) -> usize {
        self.scrollback
    }
    fn color_palette(&self) -> ColorPalette {
        ColorPalette::default()
    }
}

pub struct WeztermGrid {
    term: Terminal,
    /// The seqno the last `damaged_rows` call read up to. wezterm's damage model is a monotonic
    /// sequence number per line rather than a dirty set the consumer resets.
    ///
    /// Spelled `usize` rather than `SequenceNo`, because **`wezterm-term` does not re-export the
    /// type its own damage API takes** (`use wezterm_surface::SequenceNo;` is a private import).
    /// Naming it properly would mean adding `wezterm-surface` as a second pinned git dependency
    /// purely to spell a type alias. Recorded as an API-fit observation, not worked around
    /// silently.
    damage_seqno: usize,
    conpty_quirks: bool,
}

impl WeztermGrid {
    pub fn new(size: Size, scrollback: usize, conpty_quirks: bool) -> Self {
        let mut term = Terminal::new(
            TerminalSize {
                rows: size.rows as usize,
                cols: size.cols as usize,
                pixel_width: 0,
                pixel_height: 0,
                dpi: 0,
            },
            Arc::new(Config { scrollback }),
            "manifoldd",
            "0.0.1",
            // The daemon owns the write path (`Terminal::write` with a `WriteOrigin`); a grid that
            // could write to the child behind its back would break that seam. So this sink is not
            // a placeholder — it is the correct wiring, and the answerback bytes wezterm would
            // have sent are deliberately discarded here.
            Box::new(std::io::sink()),
        );
        if conpty_quirks {
            term.enable_conpty_quirks();
        }
        Self {
            term,
            damage_seqno: 0,
            conpty_quirks,
        }
    }
}

impl GridUnderTest for WeztermGrid {
    fn feed(&mut self, bytes: &[u8]) {
        self.term.advance_bytes(bytes);
    }

    fn resize(&mut self, size: Size) {
        self.term.resize(TerminalSize {
            rows: size.rows as usize,
            cols: size.cols as usize,
            pixel_width: 0,
            pixel_height: 0,
            dpi: 0,
        });
    }

    fn screen(&self) -> Vec<String> {
        let screen = self.term.screen();
        let rows = screen.physical_rows;
        // `Screen::visible_lines()` is `#[cfg(test)]` and therefore invisible to a dependent
        // crate; this is the public route to the same rows.
        let phys = screen.phys_range(&(0..rows as i64));
        screen
            .lines_in_phys_range(phys)
            .iter()
            .map(|l| l.as_str().trim_end().to_string())
            .collect()
    }

    fn cursor(&self) -> (u16, u16) {
        let c = self.term.cursor_pos();
        (c.y.max(0) as u16, c.x as u16)
    }

    fn damaged_rows(&mut self) -> Vec<usize> {
        let screen = self.term.screen();
        let rows = screen.physical_rows as isize;
        let first_visible = screen.visible_row_to_stable_row(0);
        let changed =
            screen.get_changed_stable_rows(first_visible..first_visible + rows, self.damage_seqno);
        self.damage_seqno = self.term.current_seqno();
        changed
            .into_iter()
            .map(|s| (s - first_visible) as usize)
            .collect()
    }

    fn label(&self) -> &'static str {
        if self.conpty_quirks {
            "wezterm-term d1b7c0c9 (conpty quirks ON)"
        } else {
            "wezterm-term d1b7c0c9 (conpty quirks off)"
        }
    }
}
