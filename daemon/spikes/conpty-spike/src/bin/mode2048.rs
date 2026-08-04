//! Acceptance 4 — in-band resize notification, DECSET/DECRQM mode 2048.
//!
//! Two directions matter and they are NOT the same question:
//!
//!   UPSTREAM  (conhost -> us, the terminal): does ConPTY ever ASK us for
//!             in-band resize by emitting `ESC[?2048h`? What DOES it emit on
//!             resize? Measured by inspecting the startup + resize byte stream.
//!
//!   DOWNSTREAM (child app -> conhost): if an app inside the PTY queries
//!             DECRQM `ESC[?2048$p`, does conhost answer, and with what?
//!             Measured by having PowerShell emit the query and read the reply.
//!
//! Run: cargo run --bin mode2048

use std::time::Duration;

use conpty_spike::{naive_text, vis, Session, TeardownOrder};

fn main() {
    println!("== acceptance 4: in-band resize, mode 2048 ==");

    // ---------------- UPSTREAM ----------------
    println!("\n---- UPSTREAM: what ConPTY emits to the terminal ----");
    let mut s = Session::spawn("cmd.exe", 24, 80, true);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    let startup = s.snapshot();
    println!("startup bytes, escaped:\n  {}", vis(&startup[..startup.len().min(120)]));
    let st = String::from_utf8_lossy(&startup);
    println!("  contains DECSET 2048 (ESC[?2048h) : {}", st.contains("\u{1b}[?2048h"));
    println!("  contains DECSET 9001 (win32-input): {}", st.contains("\u{1b}[?9001h"));
    println!("  contains DECSET 1004 (focus event): {}", st.contains("\u{1b}[?1004h"));

    let before = s.len();
    s.resize(30, 100).expect("resize");
    std::thread::sleep(Duration::from_millis(800));
    let after = s.snapshot();
    let delta = &after[before..];
    println!("\n  on master.resize(30,100), ConPTY emitted {} bytes upstream:", delta.len());
    println!("  {}", vis(&delta[..delta.len().min(300)]));
    let dt = String::from_utf8_lossy(delta);
    println!("  is it a mode-2048 in-band notification (CSI 48 ; rows ; cols ... t)? {}", dt.contains("\u{1b}[48;"));
    println!("  is it XTWINOPS window-size report (CSI 8 ; rows ; cols t)?           {}", dt.contains("\u{1b}[8;30;100t"));
    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("  {line}");
    }

    // ---------------- DOWNSTREAM ----------------
    println!("\n---- DOWNSTREAM: does conhost answer DECRQM from an app inside the PTY? ----");
    let mut p = Session::spawn("powershell.exe", 24, 80, true);
    p.settle(Duration::from_millis(800), Duration::from_secs(20));

    let helper = r#"function Q($n,$sq){ $e=[char]27; [Console]::Write($e+$sq); Start-Sleep -Milliseconds 400; $r=''; while([Console]::KeyAvailable){ $r+=[Console]::ReadKey($true).KeyChar }; Write-Output ('REPLY['+$n+']=<'+($r -replace [char]27,'^[')+'>END') }"#;
    p.send(&format!("{helper}\r\n"));
    p.settle(Duration::from_millis(600), Duration::from_secs(15));

    // 2048 = in-band resize; 2026 = synchronized output; 1049 = alt screen
    // (1049 is a control: conhost definitely implements it, so a reply there
    // proves the DECRQM mechanism itself works).
    let queries = [
        ("mode2048-in-band-resize", "[?2048$p"),
        ("mode2026-sync-output", "[?2026$p"),
        ("mode1049-alt-screen-CONTROL", "[?1049$p"),
        ("mode25-cursor-visible-CONTROL", "[?25$p"),
    ];
    for (name, seq) in queries {
        let m = p.len();
        p.send(&format!("Q '{name}' '{seq}'\r\n"));
        p.settle(Duration::from_millis(700), Duration::from_secs(15));
        let all = p.snapshot();
        let text = naive_text(&all[m.min(all.len())..]);
        let reply = text
            .lines()
            .find(|l| l.contains(&format!("REPLY[{name}]=")) && l.contains("END"))
            .map(|l| l.trim().to_string())
            .unwrap_or_else(|| "<no REPLY line captured>".to_string());
        println!("  {reply}");
    }

    // Does DECSET 2048 from inside change anything / is it accepted?
    let m = p.len();
    p.send("$e=[char]27; [Console]::Write($e+'[?2048h'); Q 'mode2048-after-DECSET' '[?2048$p'\r\n");
    p.settle(Duration::from_millis(800), Duration::from_secs(15));
    let all = p.snapshot();
    let text = naive_text(&all[m.min(all.len())..]);
    println!(
        "  {}",
        text.lines()
            .find(|l| l.contains("REPLY[mode2048-after-DECSET]=") && l.contains("END"))
            .map(|l| l.trim().to_string())
            .unwrap_or_else(|| "<no REPLY line captured>".into())
    );

    for line in p.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("  {line}");
    }
    println!("\n(Interpretation: DECRPM value 0 = mode NOT RECOGNISED, 1 = set, 2 = reset,");
    println!(" 3 = permanently set, 4 = permanently reset. Empty reply = no answer at all.)");
}
