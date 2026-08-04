//! Stream every fixture through every candidate and report. Same fixtures, same driver, same
//! assertions — the only variable is the crate.
//!
//! Exit code is the verdict: 0 if at least one candidate passed everything, 1 otherwise. A
//! candidate failing a fixture is a *finding*, not an error, so the run always completes and
//! prints the whole table.
//!
//! Run: cargo run --bin bakeoff

use vt_grid_bakeoff::{
    alacritty_grid::AlacrittyGrid, judge, run_fixture, wezterm_grid::WeztermGrid, Fixture,
    GridUnderTest, Size, FIXTURES,
};

fn candidates(size: Size, scrollback: usize) -> Vec<Box<dyn GridUnderTest>> {
    vec![
        Box::new(AlacrittyGrid::new(size, scrollback)),
        // Both wezterm regimes are run, because `enable_conpty_quirks` is not cosmetic: it is
        // what `Screen::resize` reads as `resize_preserves_scrollback`, and what `Performer`
        // reads when deciding whether a line that exactly fills the width counts as wrapped.
        // Reporting only one of them would be choosing the crate's configuration for it.
        Box::new(WeztermGrid::new(size, scrollback, false)),
        Box::new(WeztermGrid::new(size, scrollback, true)),
    ]
}

fn main() {
    let dir = vt_grid_bakeoff::fixture_dir();
    let mut table: Vec<(String, Vec<(String, bool)>)> = Vec::new();

    for file in FIXTURES {
        let fixture = Fixture::load(&dir.join(file));
        println!("\n================================================================");
        println!("FIXTURE {}  ({})", fixture.name, fixture.provenance.kind);
        println!("  {}", fixture.what_it_tests);
        println!(
            "  provenance: host={} inherit_cursor={} answer_dsr={} program={}",
            fixture.provenance.host,
            fixture.provenance.inherit_cursor,
            fixture.provenance.answer_dsr,
            fixture.provenance.program
        );
        println!(
            "  expectation derived: {}  ({} events, {} -> {})",
            fixture.expected.derivation,
            fixture.events.len(),
            fmt(fixture.initial_size),
            fmt(fixture.expected.final_size)
        );

        let mut row = Vec::new();
        for mut grid in candidates(fixture.initial_size, fixture.scrollback) {
            run_fixture(grid.as_mut(), &fixture);
            let outcome = judge(grid.as_ref(), &fixture);
            let label = grid.label().to_string();
            println!(
                "\n  --- {label} --- {}",
                if outcome.ok() { "PASS" } else { "FAIL" }
            );
            if !outcome.ok() {
                for f in &outcome.failures {
                    println!("      {f}");
                }
                println!("      actual screen:");
                for (i, r) in grid.screen().iter().enumerate() {
                    println!("      {i:>2}|{r}|");
                }
                let (cr, cc) = grid.cursor();
                println!("      actual cursor: ({cr},{cc})");
            }
            row.push((label, outcome.ok()));
        }
        table.push((fixture.name.clone(), row));
    }

    println!("\n================================================================");
    println!("SUMMARY");
    let labels: Vec<String> = table[0].1.iter().map(|(l, _)| l.clone()).collect();
    for (i, label) in labels.iter().enumerate() {
        let results: Vec<String> = table
            .iter()
            .map(|(name, row)| format!("{name}={}", if row[i].1 { "PASS" } else { "FAIL" }))
            .collect();
        let all = table.iter().all(|(_, row)| row[i].1);
        println!(
            "  {:<40} {}   => {}",
            label,
            results.join("  "),
            if all { "ALL PASS" } else { "DISQUALIFIED" }
        );
    }

    let any = (0..labels.len()).any(|i| table.iter().all(|(_, row)| row[i].1));
    println!(
        "\nVERDICT: {}",
        if any {
            "at least one candidate is correct on all four fixtures"
        } else {
            "NO candidate passed all four — escalate, do not pick a least-bad option"
        }
    );
    std::process::exit(if any { 0 } else { 1 });
}

fn fmt(s: Size) -> String {
    format!("{}x{}", s.rows, s.cols)
}
