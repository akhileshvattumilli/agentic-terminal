//! Acceptance 3 — THE LOAD-BEARING MEASUREMENT.
//!
//! Fill the ConPTY with scrollback made of lines wider than the post-resize
//! width, resize the PTY, and capture exactly what conhost re-emits. Then read
//! the SAME captured byte stream three ways:
//!
//!   A. VT grid, resized in step with the PTY   (what 2.5 proposes)
//!   B. VT grid, NEVER resized                  (bridge forgets Term::resize)
//!   C. naive byte-log: strip escapes, tail N   (no VT parser at all)
//!
//! Run: cargo run --bin reflow -- cmd
//!      cargo run --bin reflow -- powershell

use std::collections::BTreeMap;
use std::time::Duration;

use conpty_spike::{count_occurrences, naive_text, vis, Grid, Session, TeardownOrder};

const N_LINES: usize = 30;
const START_ROWS: u16 = 24;
const START_COLS: u16 = 80;
const END_ROWS: u16 = 24;
const END_COLS: u16 = 40;

/// Marker tokens M01..M30; each printed line is 60 chars, so it fits on one row
/// at 80 cols and MUST occupy two rows at 40 cols.
fn markers() -> Vec<String> {
    (1..=N_LINES).map(|i| format!("M{i:02}")).collect()
}

fn payload_line(i: usize) -> String {
    let m = format!("M{i:02}");
    let filler = "=".repeat(60 - m.len() * 2);
    format!("{m}{filler}{m}")
}

/// Marker ids present in a set of text lines, in order of first appearance,
/// with a total occurrence count each.
fn marker_stats(lines: &[String]) -> (Vec<String>, BTreeMap<String, usize>) {
    let joined = lines.join("\n");
    let mut counts = BTreeMap::new();
    for m in markers() {
        // Count the marker only where it heads a payload line, so the trailing
        // copy inside the same line is not double-counted.
        let c = count_occurrences(&joined, &format!("{m}=="));
        if c > 0 {
            counts.insert(m.clone(), c);
        }
    }
    let mut order = Vec::new();
    for line in lines {
        for m in markers() {
            if line.contains(&format!("{m}==")) && !order.contains(&m) {
                order.push(m);
            }
        }
    }
    (order, counts)
}

fn report(label: &str, lines: &[String]) -> (usize, usize) {
    let (order, counts) = marker_stats(lines);
    let dupes: Vec<_> = counts.iter().filter(|(_, &c)| c > 1).collect();
    println!("--- {label} ---");
    println!("  distinct markers visible : {}", counts.len());
    println!("  markers seen more than once: {}", dupes.len());
    if !dupes.is_empty() {
        println!("  duplicated: {dupes:?}");
    }
    let ascending = order.windows(2).all(|w| w[0] < w[1]);
    println!("  order strictly ascending  : {ascending}");
    println!("  visible marker sequence   : {}", order.join(" "));
    (counts.len(), dupes.len())
}

fn main() {
    let which = std::env::args().nth(1).unwrap_or_else(|| "cmd".into());
    let shell = match which.as_str() {
        "cmd" => "cmd.exe",
        "powershell" => "powershell.exe",
        other => panic!("unknown shell {other}"),
    };

    println!("== acceptance 3: resize-triggered conhost reflow ==");
    println!("shell {shell}, {START_ROWS}x{START_COLS} -> {END_ROWS}x{END_COLS}, {N_LINES} payload lines of 60 chars");

    let mut s = Session::spawn(shell, START_ROWS, START_COLS, true);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));

    // Emit the payload as ONE command line so the shell's own echo of the
    // input does not itself dominate the byte stream.
    let body: Vec<String> = (1..=N_LINES).map(payload_line).collect();
    let cmdline = match which.as_str() {
        "cmd" => format!(
            "{}\r\n",
            body.iter().map(|l| format!("echo {l}")).collect::<Vec<_>>().join(" & ")
        ),
        _ => format!(
            "{}\r\n",
            body.iter().map(|l| format!("Write-Output '{l}'")).collect::<Vec<_>>().join("; ")
        ),
    };
    s.send(&cmdline);
    s.settle(Duration::from_millis(800), Duration::from_secs(25));

    let pre = s.snapshot();
    println!("\nbytes emitted BEFORE resize: {}", pre.len());

    // ---- the resize ----
    s.resize(END_ROWS, END_COLS).expect("resize");
    s.settle(Duration::from_millis(1200), Duration::from_secs(20));
    let post = s.snapshot();
    let reflow = &post[pre.len()..];
    println!("bytes RE-EMITTED BY CONHOST ON RESIZE: {}", reflow.len());
    println!("---- first 700 bytes of the resize re-emission, escaped ----");
    println!("{}", vis(&reflow[..reflow.len().min(700)]));
    let reflow_text = naive_text(reflow);
    let reflow_markers = markers()
        .into_iter()
        .filter(|m| reflow_text.contains(&format!("{m}==")))
        .collect::<Vec<_>>();
    println!(
        "---- payload markers RE-SENT inside that re-emission: {} ({}) ----",
        reflow_markers.len(),
        reflow_markers.join(" ")
    );

    // ---- arm A: VT grid resized in step ----
    let mut a = Grid::new(START_ROWS as usize, START_COLS as usize);
    a.feed(&pre);
    a.resize(END_ROWS as usize, END_COLS as usize);
    a.feed(reflow);

    // ---- arm B: VT grid never resized ----
    let mut b = Grid::new(START_ROWS as usize, START_COLS as usize);
    b.feed(&post);

    // ---- arm C: naive byte-log ----
    let all_text = naive_text(&post);
    let c_lines: Vec<String> = all_text
        .replace('\r', "\n")
        .lines()
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let c_tail: Vec<String> =
        c_lines[c_lines.len().saturating_sub(END_ROWS as usize)..].to_vec();

    println!("\n===== FINAL-SCREEN READINGS =====");
    let (a_seen, a_dupes) = report("A. VT grid (alacritty_terminal 0.26), resized with the PTY", &a.screen());
    let (b_seen, b_dupes) = report("B. VT grid, Term::resize NEVER called", &b.screen());
    let (c_seen, c_dupes) = report("C. naive byte-log, escapes stripped, last 24 non-empty lines", &c_tail);

    println!("\n--- whole-stream duplication (scrollback included) ---");
    let (_, a_all) = marker_stats(&a.all_lines());
    let a_all_dupes = a_all.values().filter(|&&c| c > 1).count();
    let (_, c_all) = marker_stats(&c_lines);
    let c_all_dupes = c_all.values().filter(|&&c| c > 1).count();
    println!("  A. VT grid scrollback   : {} markers present, {} appearing more than once", a_all.len(), a_all_dupes);
    println!("  C. naive whole byte-log : {} markers present, {} appearing more than once", c_all.len(), c_all_dupes);
    println!("  C duplicate detail      : {:?}", c_all.iter().filter(|(_, &v)| v > 1).collect::<Vec<_>>());

    println!("\n---- arm A final screen, verbatim ----");
    for (i, l) in a.screen().iter().enumerate() {
        println!("  {i:>2}|{l}");
    }
    println!("---- arm C final screen, verbatim ----");
    for (i, l) in c_tail.iter().enumerate() {
        println!("  {i:>2}|{l}");
    }

    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("  {line}");
    }

    println!(
        "\nSUMMARY  A(seen={a_seen},dupes={a_dupes})  B(seen={b_seen},dupes={b_dupes})  C(seen={c_seen},dupes={c_dupes})"
    );
    let verdict_pass = a_dupes == 0;
    println!("VERDICT (arm A free of double-counting): {}", if verdict_pass { "PASS" } else { "FAIL" });
    std::process::exit(if verdict_pass { 0 } else { 1 });
}
