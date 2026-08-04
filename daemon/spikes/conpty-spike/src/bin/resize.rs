//! Acceptance 2 — `master.resize(PtySize)` and proving the CHILD sees it.
//! Windows has no SIGWINCH; resize is a `ResizePseudoConsole` API call.
//! Run: cargo run --bin resize -- cmd
//!      cargo run --bin resize -- powershell

use std::time::Duration;

use conpty_spike::{naive_text, Session, TeardownOrder};

fn tail_text(s: &Session, from: usize) -> String {
    let all = s.snapshot();
    naive_text(&all[from.min(all.len())..])
}

fn main() {
    let which = std::env::args().nth(1).unwrap_or_else(|| "cmd".into());
    let (shell, probe) = match which.as_str() {
        "cmd" => ("cmd.exe", "mode con\r\n"),
        "powershell" => (
            "powershell.exe",
            "$s=$Host.UI.RawUI.WindowSize; Write-Output ('PROBE rows=' + $s.Height + ' cols=' + $s.Width)\r\n",
        ),
        other => panic!("unknown shell {other}"),
    };

    println!("== acceptance 2: resize via API, child-observed ==");
    println!("shell: {shell}");

    let mut s = Session::spawn(shell, 24, 80, true);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));

    let m0 = s.len();
    s.send(probe);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    println!("---- child-reported size BEFORE resize (spawned 24x80) ----");
    println!("{}", tail_text(&s, m0).trim());

    println!("\n---- master.resize(rows=40, cols=120) ----");
    let r = s.resize(40, 120);
    println!("resize() returned: {r:?}");
    std::thread::sleep(Duration::from_millis(400));

    let m1 = s.len();
    s.send(probe);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    println!("---- child-reported size AFTER resize ----");
    println!("{}", tail_text(&s, m1).trim());

    // Second resize, shrinking, to show it is not one-way.
    println!("\n---- master.resize(rows=12, cols=40) ----");
    let r = s.resize(12, 40);
    println!("resize() returned: {r:?}");
    std::thread::sleep(Duration::from_millis(400));
    let m2 = s.len();
    s.send(probe);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    println!("---- child-reported size AFTER shrink ----");
    println!("{}", tail_text(&s, m2).trim());

    let seen_after = tail_text(&s, m1);
    let ok = seen_after.contains("120") || seen_after.contains("cols=120");
    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("  {line}");
    }
    println!("VERDICT: {}", if ok { "PASS" } else { "FAIL" });
    std::process::exit(if ok { 0 } else { 1 });
}
