//! Acceptance 5 — reader/writer shape gotchas that task 2.4's I/O bridge must handle.
//! Run: cargo run --bin gotchas

use std::io::Write;
use std::time::{Duration, Instant};

use conpty_spike::{Session, TeardownOrder};

fn hdr(n: usize, s: &str) {
    println!("\n===== G{n}: {s} =====");
}

fn main() {
    // ---------------------------------------------------------------
    hdr(1, "does the reader see EOF when the child exits on its own?");
    let mut s = Session::spawn("cmd.exe", 24, 80, true);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    s.send("exit\r\n");
    let t = Instant::now();
    // Hold master + writer alive deliberately; only the child goes away.
    let got = s.eof_rx.recv_timeout(Duration::from_secs(5));
    match got {
        Ok(m) => println!("  reader unblocked {:?} after child exit: {m}", t.elapsed()),
        Err(_) => println!(
            "  reader STILL BLOCKED 5s after the child exited, while master+writer are alive"
        ),
    }
    println!("  (child.wait() now:)");
    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("    {line}");
    }

    // ---------------------------------------------------------------
    hdr(2, "teardown WITHOUT killing the child: drop writer, drop master, then wait");
    let mut s = Session::spawn("cmd.exe", 24, 80, true);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    s.send("ping -n 30 127.0.0.1 > nul\r\n"); // long-running child of the shell
    std::thread::sleep(Duration::from_millis(700));
    for line in s.shutdown_timed(TeardownOrder::DropMasterFirst) {
        println!("    {line}");
    }

    // ---------------------------------------------------------------
    hdr(3, "second take_writer() / try_clone_reader() after the first");
    let s = Session::spawn("cmd.exe", 24, 80, true);
    s.settle(Duration::from_millis(400), Duration::from_secs(10));
    match s.master.take_writer() {
        Ok(_) => println!("  second take_writer(): Ok  -> writers are NOT exclusive"),
        Err(e) => println!("  second take_writer(): Err({e}) -> exclusive, bridge must own one writer"),
    }
    match s.master.try_clone_reader() {
        Ok(_) => println!("  second try_clone_reader(): Ok -> readers ARE cloneable; each clone is an independent consumer"),
        Err(e) => println!("  second try_clone_reader(): Err({e})"),
    }
    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("    {line}");
    }

    // ---------------------------------------------------------------
    hdr(4, "write to the pty AFTER the child has exited");
    let mut s = Session::spawn("cmd.exe", 24, 80, true);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    s.send("exit\r\n");
    std::thread::sleep(Duration::from_millis(1500));
    let r = {
        let mut w = s.writer.lock().unwrap();
        w.write_all(b"echo AFTER-EXIT\r\n").and_then(|_| w.flush())
    };
    match r {
        Ok(()) => println!("  write after child exit: Ok(()) -- SILENTLY SUCCEEDS, no error surfaced"),
        Err(e) => println!("  write after child exit: Err({e}) kind={:?}", e.kind()),
    }
    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("    {line}");
    }

    // ---------------------------------------------------------------
    hdr(5, "resize() after the child has exited");
    let mut s = Session::spawn("cmd.exe", 24, 80, true);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    s.send("exit\r\n");
    std::thread::sleep(Duration::from_millis(1500));
    println!("  resize(10,40) after exit: {:?}", s.resize(10, 40));
    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("    {line}");
    }

    // ---------------------------------------------------------------
    hdr(6, "resize to degenerate sizes");
    let s = Session::spawn("cmd.exe", 24, 80, true);
    s.settle(Duration::from_millis(600), Duration::from_secs(15));
    for (r, c) in [(0u16, 0u16), (1, 1), (1, 500), (9999, 9999)] {
        println!("  resize({r},{c}) -> {:?}", s.resize(r, c).map(|_| "Ok"));
    }
    for line in s.shutdown_timed(TeardownOrder::KillThenDrop) {
        println!("    {line}");
    }

    println!("\nall gotcha probes complete");
}
