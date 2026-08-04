//! Characterise the one behavioural difference the bake-off found, before calling it a defect.
//!
//! `resize-epoch` failed on wezterm-term with `x` landing one column past the right edge of a
//! 12-column grid. Two very different causes would produce that, and the record must say which:
//!
//!   (a) CUP is clamped to `cols` instead of `cols - 1` — a plain off-by-one in cursor
//!       addressing, present with or without a resize; or
//!   (b) something about `resize` leaves the width state inconsistent — a resize bug, which would
//!       matter far more to this task.
//!
//! Also probes plain autowrap at the same width, so a failure can be attributed to CUP rather than
//! to the wrap rule.
//!
//! Run: cargo run --bin probe-cup-clamp

use vt_grid_bakeoff::{alacritty_grid::AlacrittyGrid, wezterm_grid::WeztermGrid, GridUnderTest, Size};

fn grids(size: Size) -> Vec<Box<dyn GridUnderTest>> {
    vec![
        Box::new(AlacrittyGrid::new(size, 20)),
        Box::new(WeztermGrid::new(size, 20, false)),
        Box::new(WeztermGrid::new(size, 20, true)),
    ]
}

fn show(tag: &str, grid: &dyn GridUnderTest, row: usize) {
    let screen = grid.screen();
    let r = &screen[row];
    let (cr, cc) = grid.cursor();
    println!(
        "  {:<42} row{row} len={:<3} |{}|   cursor=({cr},{cc})   rows={}",
        format!("{} [{tag}]", grid.label()),
        r.chars().count(),
        r,
        screen.len()
    );
}

fn main() {
    let small = Size { rows: 6, cols: 12 };
    let big = Size { rows: 6, cols: 20 };

    println!("A. CUP past the right edge, NO resize (born 6x12, ESC[3;15H then `xy`)");
    println!("   expected: column 15 clamps to the last column (0-based 11); `x` there sets");
    println!("   deferred wrap; `y` goes to (3,0). Row 2 is 11 spaces + x = 12 chars.");
    for mut g in grids(small) {
        g.feed(b"\x1b[2J\x1b[H\x1b[3;15Hxy");
        show("no resize", g.as_ref(), 2);
    }

    println!("\nB. Same thing AFTER a resize 6x20 -> 6x12");
    for mut g in grids(big) {
        g.feed(b"\x1b[2J\x1b[H");
        g.resize(small);
        g.feed(b"\x1b[3;15Hxy");
        show("after resize", g.as_ref(), 2);
    }

    println!("\nC. Plain autowrap at 6x12, no CUP at all (13 characters from column 0)");
    println!("   expected: row 2 is the first 12, row 3 is the 13th.");
    for mut g in grids(small) {
        g.feed(b"\x1b[2J\x1b[H\r\n\r\n0123456789abc");
        show("wrap", g.as_ref(), 2);
        show("wrap", g.as_ref(), 3);
    }

    println!("\nD. CUP exactly to the last column (ESC[3;12H then `xy`), 6x12, no resize");
    for mut g in grids(small) {
        g.feed(b"\x1b[2J\x1b[H\x1b[3;12Hxy");
        show("last col", g.as_ref(), 2);
        show("last col", g.as_ref(), 3);
    }
}
