//! Task 2.9a wedge fixtures — the programs the spike watches.
//!
//! One binary, one mode argument. Every mode shares the same prologue/EOL/exit framing so that a
//! difference between two trajectories is a difference in what the program DOES, not in how two
//! separately-written fixtures happened to print.
//!
//! Modes:
//!
//! | mode | what it is | ground truth at the observation point |
//! |---|---|---|
//! | `password` | prompt, then a cooked read with `ENABLE_ECHO_INPUT` cleared | awaiting-input |
//! | `confirm` | `Proceed? [y/N] `, cooked read with echo ON | awaiting-input |
//! | `busyquiet` | prompt-shaped partial line, then a silent CPU spin | **running** (the negative fixture) |
//! | `running` | a line every 100 ms | running |
//! | `quickexit` | one line, then exit | exited |
//!
//! `busyquiet` is the fixture the whole spike turns on. It deliberately imitates every surface
//! feature of a prompt — it ends on a partial line with no newline, it leaves the cursor parked
//! one cell past a `: `, and it emits nothing at all for the whole observation window. If a
//! detector cannot separate it from `password`, the layered signal does not work and 2.9b needs
//! to know that before it is designed.
//!
//! **All prompts are written to stdout and flushed.** A prompt written to stderr, or left in a
//! buffer, would be a fixture bug that looks exactly like a ConPTY finding.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!(
            "usage: pty29-wedge <password|confirm|busyquiet|running|osc133|quickexit> [millis]"
        );
        std::process::exit(2);
    }
    let mode = args[1].as_str();
    let millis: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(4000);

    // A begin marker every capture anchors on, so "the fixture started" is a read fact and not an
    // inference from the first byte that happened to arrive. Task 2.6 §3's lesson: a capture with
    // no marker and a capture of a session that died at spawn are the same empty file.
    print!("PTY29-BEGIN {mode}\r\n");
    flush();

    match mode {
        "password" => {
            let restore = set_echo(false);
            print!("Password: ");
            flush();
            let line = read_line();
            let _ = restore;
            // The newline the terminal did not echo, so the trailing output is on its own row.
            print!("\r\nPTY29-GOT len={}\r\n", line.trim_end().len());
            flush();
        }
        "confirm" => {
            print!("Proceed? [y/N] ");
            flush();
            let line = read_line();
            let answer = line.trim().to_ascii_lowercase();
            print!("\r\nPTY29-GOT answer={}\r\n", if answer == "y" { "yes" } else { "no" });
            flush();
        }
        "busyquiet" => {
            // Prompt-shaped: partial line, cursor parked after "  ", no newline. Then silence.
            print!("Working: ");
            flush();
            let spin_until = Instant::now() + Duration::from_millis(millis);
            // A real spin, not a sleep. The point of the negative fixture is a program that is
            // genuinely doing work while emitting nothing; a sleeping process would be a
            // different (and easier) thing to detect if a CPU signal were ever added.
            let mut acc: u64 = 0;
            while Instant::now() < spin_until {
                for i in 0..200_000u64 {
                    acc = acc.wrapping_mul(6364136223846793005).wrapping_add(i);
                }
            }
            print!("\r\nPTY29-GOT acc={acc}\r\n");
            flush();
        }
        "running" => {
            let until = Instant::now() + Duration::from_millis(millis);
            let mut n = 0u32;
            while Instant::now() < until {
                print!("line {n}\r\n");
                flush();
                n += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            print!("PTY29-GOT lines={n}\r\n");
            flush();
        }
        // The layered signal in one bare fixture, with EXACT known bytes on the way in.
        //
        // Emits the OSC133 lifecycle by hand — A (prompt start), the prompt text, B (prompt end,
        // i.e. now waiting for the user's command) — then blocks on a read, then C (pre-exec),
        // output, D;0 (done). Nothing here depends on a shell integration being installed.
        //
        // Its purpose is a measurement `osc133-control` (a real PowerShell prompt) cannot make:
        // the bytes written are a known constant, so the capture's raw bytes can be diffed
        // against them and ConPTY's transformation of an OSC 133 sequence read off directly. Keep
        // `OSC133_A/B/C/D` in step with `analyze.mjs`'s `EXPECT_OSC133` table.
        "osc133" => {
            print!("\x1b]133;A\x07");
            print!("pty29$ ");
            print!("\x1b]133;B\x07");
            flush();
            let line = read_line();
            print!("\x1b]133;C\x07");
            print!("\r\nPTY29-GOT cmd={}\r\n", line.trim_end());
            print!("\x1b]133;D;0\x07");
            flush();
        }
        "quickexit" => {
            print!("PTY29-GOT done\r\n");
            flush();
        }
        other => {
            eprintln!("unknown mode: {other}");
            std::process::exit(2);
        }
    }

    print!("PTY29-END {mode}\r\n");
    flush();
}

fn flush() {
    std::io::stdout().flush().expect("flushing stdout");
}

/// Read one line from stdin. Byte-wise rather than `read_line`, because with echo cleared the
/// console still cooks the line and terminates it with CRLF, and a `BufRead` wrapper would hold
/// bytes we want to observe the timing of.
fn read_line() -> String {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    let mut stdin = std::io::stdin();
    loop {
        match stdin.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                if byte[0] == b'\n' {
                    break;
                }
                buf.push(byte[0]);
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Clear (or restore) `ENABLE_ECHO_INPUT` on the console input buffer.
///
/// This is what makes `password` a real password prompt rather than a fixture that merely
/// declines to print. The distinction matters to this spike specifically: a detector might key on
/// whether the *terminal* saw the typed characters come back, and that only exists as a signal if
/// the child really told the console to stop echoing.
///
/// Returns the previous mode so the caller can restore it; on failure it returns `None` and the
/// fixture reports `PTY29-NOECHO=0` so a capture cannot silently claim a no-echo arm it did not
/// get.
#[cfg(windows)]
fn set_echo(on: bool) -> Option<u32> {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE,
    };
    unsafe {
        let h = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode: u32 = 0;
        if GetConsoleMode(h, &mut mode) == 0 {
            print!("PTY29-NOECHO=0 reason=GetConsoleMode\r\n");
            flush();
            return None;
        }
        let new = if on { mode | ENABLE_ECHO_INPUT } else { mode & !ENABLE_ECHO_INPUT };
        if SetConsoleMode(h, new) == 0 {
            print!("PTY29-NOECHO=0 reason=SetConsoleMode\r\n");
            flush();
            return None;
        }
        print!("PTY29-NOECHO=1 mode_before={mode:#x} mode_after={new:#x}\r\n");
        flush();
        Some(mode)
    }
}

#[cfg(not(windows))]
fn set_echo(_on: bool) -> Option<u32> {
    print!("PTY29-NOECHO=0 reason=not-windows\r\n");
    flush();
    None
}
