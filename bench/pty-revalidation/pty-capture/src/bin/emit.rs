//! The replayer. Writes one frozen fixture's bytes to stdout, verbatim, between two markers.
//!
//! This is the whole reason task 2.6 can be fully offline. The corpus is REPLAYED, not
//! re-generated: `npm install`, `docker build` and `cargo test` are not re-run, their frozen bytes
//! are re-emitted into a real ConPTY. What that measures is precisely the variable under test —
//! **the ConPTY transformation applied to a known byte sequence** — with the producing program held
//! constant instead of re-rolled.
//!
//! What it therefore does NOT measure, stated here because it is the honest limit of this arm: a
//! program's own `isatty`-gated behaviour. Real `npm install` under a PTY prints a progress bar it
//! never prints into a pipe; replaying the pipe capture cannot conjure one. That gap is covered
//! separately by `bench/pty-escapes/` (task 1.4-pre), which holds REAL PTY captures of exactly
//! those TTY-gated escapes, and this leg scores those fixtures too.
//!
//! Deliberately not a shell. `cmd.exe /c type file` would add a prompt, a banner, its own EOL
//! handling and a codepage translation between the fixture and ConPTY — four transformations
//! attributed to "the PTY" that are not ConPTY's. A bare child writing raw bytes to its stdout
//! makes the pseudoconsole the only thing between the fixture and the capture.

use std::io::{Read, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        eprintln!("usage: pty26-emit <payload-file> <begin-marker> <end-marker>");
        std::process::exit(2);
    }
    let mut payload = Vec::new();
    let mut f = match std::fs::File::open(&args[1]) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("pty26-emit: cannot open {}: {e}", args[1]);
            std::process::exit(3);
        }
    };
    if let Err(e) = f.read_to_end(&mut payload) {
        eprintln!("pty26-emit: cannot read {}: {e}", args[1]);
        std::process::exit(3);
    }

    // Markers on their own lines, CRLF-terminated. CRLF because the payload is CRLF and a bare LF
    // here would be the one line in the stream whose EOL differs from every other — a difference
    // introduced by the instrument, in the exact dimension the instrument exists to observe.
    //
    // The markers are plain ASCII, not an OSC or any other escape: ConPTY renders text through to
    // the capture, but it is free to consume, rewrite or reorder control sequences, so a marker
    // made of escapes could be silently eaten and the region-stripping would then cut in the wrong
    // place — while still producing a clean-looking result.
    let mut out = Vec::with_capacity(payload.len() + 256);
    out.extend_from_slice(args[2].as_bytes());
    out.extend_from_slice(b"\r\n");
    // NO trailing separator. The payload's own final CRLF is what puts the end marker on a fresh
    // line, and the region is then the payload's bytes exactly, terminator included.
    //
    // Two wrong versions preceded this one and both are worth recording, because each looked right:
    //
    //  1. "write a CRLF only if the payload does not end in one", paired with a strip that always
    //     removed one trailing CRLF. Every fixture here ends in CRLF, so no separator was written
    //     and the CRLF the strip removed was THE PAYLOAD'S OWN. Every capture came back two bytes
    //     short with its last line unterminated — in the arm under test only, in the dimension
    //     (line splitting) the whole comparison turns on.
    //  2. "always write the CRLF", paired with the same strip. That makes the payload's CRLF plus
    //     the separator's CRLF a BLANK LINE, and ConPTY renders a blank line as a `ESC[N;NH` cursor
    //     jump rather than as bytes — so the region no longer ended in CRLF at all and every strip
    //     failed. The instrument cannot write a separator that ConPTY is guaranteed to preserve.
    //
    // Hence: write nothing, strip nothing, and REQUIRE the payload to end in a newline (below) so
    // the marker cannot fuse onto a real line. Version 1 was found by the bite battery — a row that
    // appended an error-shaped line to a benign capture expected the detector to flag it, and it
    // did not, because the appended text had fused onto an unterminated last line.
    if !payload.ends_with(b"\n") {
        eprintln!(
            "pty26-emit: {} does not end with a newline. The end marker would fuse onto its last \
             line and a viewport wrap could then split the marker itself. Refusing rather than \
             capturing something whose boundary is a guess.",
            args[1]
        );
        std::process::exit(5);
    }
    out.extend_from_slice(&payload);
    out.extend_from_slice(args[3].as_bytes());
    out.extend_from_slice(b"\r\n");

    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    if lock.write_all(&out).is_err() || lock.flush().is_err() {
        std::process::exit(4);
    }
}
