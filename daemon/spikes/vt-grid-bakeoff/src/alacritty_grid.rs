//! Candidate 1: `alacritty_terminal` 0.26.0 from crates.io.

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermDamage};
use alacritty_terminal::vte::ansi::Processor;

use crate::{GridUnderTest, Size};

/// `alacritty_terminal::term::test::TermSize` exists but pins `total_lines == screen_lines`, i.e.
/// no scrollback at all, which would silently discard the very rows a reflow fixture is about.
struct Dims {
    rows: usize,
    cols: usize,
    scrollback: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows + self.scrollback
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct AlacrittyGrid {
    term: Term<VoidListener>,
    parser: Processor,
    scrollback: usize,
}

impl AlacrittyGrid {
    pub fn new(size: Size, scrollback: usize) -> Self {
        let dims = Dims {
            rows: size.rows as usize,
            cols: size.cols as usize,
            scrollback,
        };
        let mut term = Term::new(Config::default(), &dims, VoidListener);
        term.reset_damage();
        Self {
            term,
            parser: Processor::new(),
            scrollback,
        }
    }
}

impl GridUnderTest for AlacrittyGrid {
    fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    fn resize(&mut self, size: Size) {
        self.term.resize(Dims {
            rows: size.rows as usize,
            cols: size.cols as usize,
            scrollback: self.scrollback,
        });
    }

    fn screen(&self) -> Vec<String> {
        let grid = self.term.grid();
        (0..grid.screen_lines())
            .map(|row| {
                let line = &grid[Line(row as i32)];
                let mut s = String::new();
                for col in 0..grid.columns() {
                    let cell = &line[Column(col)];
                    // A wide character occupies two cells; the second one is a spacer carrying a
                    // duplicate of nothing. Emitting it would put a stray space inside CJK text.
                    if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                        continue;
                    }
                    s.push(cell.c);
                }
                s.trim_end().to_string()
            })
            .collect()
    }

    fn cursor(&self) -> (u16, u16) {
        let p = self.term.grid().cursor.point;
        (p.line.0.max(0) as u16, p.column.0 as u16)
    }

    fn damaged_rows(&mut self) -> Vec<usize> {
        let rows = self.term.grid().screen_lines();
        let out = match self.term.damage() {
            TermDamage::Full => (0..rows).collect(),
            TermDamage::Partial(iter) => iter.map(|d| d.line).collect(),
        };
        self.term.reset_damage();
        out
    }

    fn label(&self) -> &'static str {
        "alacritty_terminal 0.26.0"
    }
}
