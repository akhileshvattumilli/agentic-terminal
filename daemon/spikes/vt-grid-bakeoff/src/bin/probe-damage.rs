//! Damage-tracking fit, which is a stated bake-off criterion because 2.7 (client attach) and 2.9
//! (rendering) read it rather than re-diffing whole screens.
//!
//! The question is not "does the crate have damage tracking" — both do — but whether the shape it
//! exposes answers *"which viewport rows changed since I last looked"*, which is the only question
//! the daemon has. Three things are measured: precision on a one-row write, behaviour across a
//! resize, and whether a read with no intervening output reports nothing.
//!
//! Run: cargo run --bin probe-damage

use vt_grid_bakeoff::{alacritty_grid::AlacrittyGrid, wezterm_grid::WeztermGrid, GridUnderTest, Size};

fn grids(size: Size) -> Vec<Box<dyn GridUnderTest>> {
    vec![
        Box::new(AlacrittyGrid::new(size, 20)),
        Box::new(WeztermGrid::new(size, 20, false)),
        Box::new(WeztermGrid::new(size, 20, true)),
    ]
}

fn main() {
    let size = Size { rows: 6, cols: 20 };

    for mut g in grids(size) {
        println!("\n--- {} ---", g.label());

        // Everything before the first read is setup; drain it so what follows is attributable.
        g.feed(b"\x1b[2J\x1b[H");
        let initial = g.damaged_rows();
        println!("  after clear+home            : {initial:?}");

        println!("  IDLE read (no output since) : {:?}   <- must be empty", g.damaged_rows());

        g.feed(b"\x1b[3;1Hone-row-write");
        println!("  after writing row 2 only    : {:?}   <- ideally [2] (+ cursor rows)", g.damaged_rows());

        g.feed(b"\x1b[5;1Ha");
        g.feed(b"\x1b[6;1Hb");
        println!("  after writing rows 4 and 5  : {:?}", g.damaged_rows());

        println!("  IDLE read again             : {:?}   <- must be empty", g.damaged_rows());

        g.resize(Size { rows: 6, cols: 10 });
        println!("  after a resize              : {:?}", g.damaged_rows());

        g.feed(b"\x1b[1;1Hz");
        println!("  after writing row 0         : {:?}", g.damaged_rows());
    }
}
