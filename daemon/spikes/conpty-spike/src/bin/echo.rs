//! Acceptance 1 — ConPTY spawn + echo, for cmd.exe and PowerShell.
//! Run: cargo run --bin echo -- cmd
//!      cargo run --bin echo -- powershell
//!      cargo run --bin echo -- cmd nocpr     (do NOT answer conhost's ESC[6n)

use std::time::Duration;

use conpty_spike::{vis, Session, TeardownOrder};

fn main() {
    let which = std::env::args().nth(1).unwrap_or_else(|| "cmd".into());
    let auto_cpr = std::env::args().nth(2).as_deref() != Some("nocpr");
    let (shell, marker_cmd, marker) = match which.as_str() {
        "cmd" => ("cmd.exe", "echo SPIKE-ECHO-OK\r\n", "SPIKE-ECHO-OK"),
        "powershell" => (
            "powershell.exe",
            "Write-Output ('SPIKE-ECHO' + '-OK')\r\n",
            "SPIKE-ECHO-OK",
        ),
        other => panic!("unknown shell {other}"),
    };

    println!("== acceptance 1: spawn + echo ==");
    println!("shell        : {shell}");
    println!("pty size     : 24 rows x 80 cols");
    println!("auto-answer ESC[6n (DSR-CPR): {auto_cpr}");

    let mut s = Session::spawn(shell, 24, 80, auto_cpr);
    // Wait for the shell banner/prompt before typing.
    s.settle(Duration::from_millis(500), Duration::from_secs(10));
    println!("banner bytes : {}", s.len());
    println!("ESC[6n queries seen so far: {}", s.cpr_count());

    s.send(marker_cmd);
    let found = s.wait_for(marker, Duration::from_secs(15));
    s.settle(Duration::from_millis(500), Duration::from_secs(10));

    let out = s.snapshot();
    println!("total bytes  : {}", out.len());
    println!("marker seen  : {found}");
    println!("ESC[6n queries total: {}", s.cpr_count());
    println!("---- first 200 bytes, control chars escaped ----");
    println!("{}", vis(&out[..out.len().min(200)]));
    println!("---- last 300 bytes, control chars escaped ----");
    println!("{}", vis(&out[out.len().saturating_sub(300)..]));

    println!("---- teardown (kill -> wait -> drop writer -> drop master) ----");
    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("  {line}");
    }

    println!("VERDICT: {}", if found { "PASS" } else { "FAIL" });
    std::process::exit(if found { 0 } else { 1 });
}
