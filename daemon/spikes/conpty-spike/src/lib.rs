//! Shared helpers for the ConPTY spike bins. Throwaway quality by design.

use std::io::{Read, Write};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

/// A spawned PTY session with a background reader thread accumulating raw bytes.
pub struct Session {
    pub master: Box<dyn MasterPty + Send>,
    pub child: Box<dyn portable_pty::Child + Send + Sync>,
    pub writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pub buf: Arc<Mutex<Vec<u8>>>,
    /// Number of DSR-CPR (`ESC[6n`) queries the child/conhost has issued.
    pub cpr_seen: Arc<Mutex<usize>>,
    /// Signalled when the reader thread observes EOF/error on the master.
    pub eof_rx: mpsc::Receiver<String>,
}

impl Session {
    /// `auto_cpr`: answer conhost's `ESC[6n` cursor-position query from the
    /// reader thread. Set false to measure what happens when a naive bridge
    /// does not answer it.
    pub fn spawn(shell: &str, rows: u16, cols: u16, auto_cpr: bool) -> Session {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
            .expect("openpty");

        let mut cmd = CommandBuilder::new(shell);
        // Keep the child's environment predictable across bins.
        cmd.env("PROMPT", "$G");
        let child = pair.slave.spawn_command(cmd).expect("spawn");

        // GOTCHA (Windows): the slave must be dropped or the reader never sees EOF.
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().expect("clone reader");
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pair.master.take_writer().expect("take writer")));

        let buf = Arc::new(Mutex::new(Vec::new()));
        let buf2 = Arc::clone(&buf);
        let writer2 = Arc::clone(&writer);
        let cpr_seen = Arc::new(Mutex::new(0usize));
        let cpr2 = Arc::clone(&cpr_seen);
        let (eof_tx, eof_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => {
                        let _ = eof_tx.send("Ok(0) / clean EOF".to_string());
                        break;
                    }
                    Ok(n) => {
                        let slice = &chunk[..n];
                        let hits = count_occurrences(
                            &String::from_utf8_lossy(slice),
                            "\u{1b}[6n",
                        );
                        if hits > 0 {
                            *cpr2.lock().unwrap() += hits;
                            if auto_cpr {
                                let mut w = writer2.lock().unwrap();
                                for _ in 0..hits {
                                    let _ = w.write_all(b"\x1b[1;1R");
                                }
                                let _ = w.flush();
                            }
                        }
                        buf2.lock().unwrap().extend_from_slice(slice);
                    }
                    Err(e) => {
                        let _ = eof_tx.send(format!("Err({:?}) kind={:?}", e, e.kind()));
                        break;
                    }
                }
            }
        });

        Session { master: pair.master, child, writer, buf, cpr_seen, eof_rx }
    }

    pub fn send(&mut self, s: &str) {
        let mut w = self.writer.lock().unwrap();
        w.write_all(s.as_bytes()).expect("write");
        w.flush().expect("flush");
    }

    pub fn cpr_count(&self) -> usize {
        *self.cpr_seen.lock().unwrap()
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.buf.lock().unwrap().clone()
    }

    pub fn len(&self) -> usize {
        self.buf.lock().unwrap().len()
    }

    /// Wait until the accumulated output contains `needle`, or timeout.
    pub fn wait_for(&self, needle: &str, timeout: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if String::from_utf8_lossy(&self.snapshot()).contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    /// Wait until no new bytes have arrived for `quiet` (output has settled).
    pub fn settle(&self, quiet: Duration, max: Duration) {
        let start = Instant::now();
        let mut last_len = self.len();
        let mut last_change = Instant::now();
        while start.elapsed() < max {
            std::thread::sleep(Duration::from_millis(30));
            let n = self.len();
            if n != last_len {
                last_len = n;
                last_change = Instant::now();
            } else if last_change.elapsed() >= quiet {
                return;
            }
        }
    }

    pub fn resize(&self, rows: u16, cols: u16) -> std::io::Result<()> {
        self.master
            .resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| std::io::Error::other(e.to_string()))
    }

    /// Instrumented teardown. Each step is timed on a helper thread so a step
    /// that BLOCKS FOREVER is reported rather than hanging the process.
    /// Returns the step log; steps never reached are reported as `BLOCKED`.
    pub fn shutdown_timed(self, order: TeardownOrder) -> Vec<String> {
        let (tx, rx) = mpsc::channel::<String>();
        let eof_rx = self.eof_rx;
        std::thread::spawn(move || {
            let mut child = self.child;
            let writer = self.writer;
            let master = self.master;
            let t = |tx: &mpsc::Sender<String>, label: &str, start: Instant| {
                let _ = tx.send(format!("{label} completed in {:?}", start.elapsed()));
            };
            match order {
                TeardownOrder::KillThenDrop => {
                    let s = Instant::now();
                    let _ = child.kill();
                    t(&tx, "child.kill()", s);
                    let s = Instant::now();
                    let _ = child.wait();
                    t(&tx, "child.wait()", s);
                    let s = Instant::now();
                    drop(writer);
                    t(&tx, "drop(writer)", s);
                    let s = Instant::now();
                    drop(master);
                    t(&tx, "drop(master)", s);
                }
                TeardownOrder::DropMasterFirst => {
                    let s = Instant::now();
                    drop(writer);
                    t(&tx, "drop(writer)", s);
                    let s = Instant::now();
                    drop(master);
                    t(&tx, "drop(master)", s);
                    let s = Instant::now();
                    let _ = child.wait();
                    t(&tx, "child.wait()", s);
                }
            }
            let _ = tx.send("__done__".into());
        });

        let mut log = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(m) if m == "__done__" => break,
                Ok(m) => log.push(m),
                Err(_) => {
                    log.push("NEXT STEP BLOCKED >5s (teardown did not complete)".into());
                    break;
                }
            }
        }
        match eof_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(m) => log.push(format!("reader thread exited: {m}")),
            Err(_) => log.push(
                "reader thread STILL BLOCKED in read() 3s after teardown (no EOF)".into(),
            ),
        }
        log
    }
}

#[derive(Clone, Copy)]
pub enum TeardownOrder {
    KillThenDrop,
    DropMasterFirst,
}

// ---------------------------------------------------------------------------
// VT grid (alacritty_terminal) — the "real VT implementation" arm.
// ---------------------------------------------------------------------------

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;

#[derive(Clone, Copy)]
pub struct Size {
    pub rows: usize,
    pub cols: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows + 1000 // scrollback
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone)]
pub struct NoopListener;
impl EventListener for NoopListener {
    fn send_event(&self, _: Event) {}
}

pub struct Grid {
    pub term: Term<NoopListener>,
    parser: Processor,
}

impl Grid {
    pub fn new(rows: usize, cols: usize) -> Grid {
        let term = Term::new(Config::default(), &Size { rows, cols }, NoopListener);
        Grid { term, parser: Processor::new() }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, rows: usize, cols: usize) {
        self.term.resize(Size { rows, cols });
    }

    /// Visible screen as text lines, trailing blanks trimmed.
    pub fn screen(&self) -> Vec<String> {
        let grid = self.term.grid();
        let rows = grid.screen_lines();
        let cols = grid.columns();
        let mut out = Vec::new();
        for r in 0..rows {
            let mut line = String::new();
            for c in 0..cols {
                line.push(grid[Line(r as i32)][Column(c)].c);
            }
            out.push(line.trim_end().to_string());
        }
        while out.last().map(|l| l.is_empty()).unwrap_or(false) {
            out.pop();
        }
        out
    }

    /// Full scrollback + screen as text lines.
    pub fn all_lines(&self) -> Vec<String> {
        let grid = self.term.grid();
        let cols = grid.columns();
        let top = -(grid.history_size() as i32);
        let bottom = grid.screen_lines() as i32;
        let mut out = Vec::new();
        for r in top..bottom {
            let mut line = String::new();
            for c in 0..cols {
                line.push(grid[Line(r)][Column(c)].c);
            }
            out.push(line.trim_end().to_string());
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Naive byte-log arm — what 2.4/2.5 would get WITHOUT a VT parser.
// ---------------------------------------------------------------------------

/// Strip CSI/OSC/ESC sequences and return printable text lines. This is the
/// "raw byte-log" reading the roadmap claims is insufficient.
pub fn naive_text(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            match it.peek() {
                Some('[') => {
                    it.next();
                    // CSI: params then a final byte in 0x40..=0x7e
                    while let Some(&p) = it.peek() {
                        it.next();
                        if ('\u{40}'..='\u{7e}').contains(&p) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    it.next();
                    // OSC: until BEL or ST
                    while let Some(p) = it.next() {
                        if p == '\u{7}' {
                            break;
                        }
                        if p == '\x1b' {
                            it.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    it.next();
                }
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn count_occurrences(hay: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let mut n = 0;
    let mut i = 0;
    while let Some(p) = hay[i..].find(needle) {
        n += 1;
        i += p + needle.len();
    }
    n
}

/// Escape control bytes for readable pasting into the finding doc.
pub fn vis(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes {
        match b {
            0x1b => s.push_str("<ESC>"),
            b'\r' => s.push_str("<CR>"),
            b'\n' => s.push_str("<LF>\n"),
            0x07 => s.push_str("<BEL>"),
            0x20..=0x7e => s.push(b as char),
            _ => s.push_str(&format!("<{:02x}>", b)),
        }
    }
    s
}
