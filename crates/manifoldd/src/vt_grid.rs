//! The per-session headless VT grid — task 2.5.
//!
//! One session's screen, modelled from the frozen 2.4 event stream. This is the consumer
//! [`crate::spawn::Terminal::subscribe`] was built for, and the thing 2.6/2.7/2.9/2.11 read
//! instead of reading bytes.
//!
//! # Why a grid and not a byte log
//!
//! Spike 2.2 §5 measured it. When a ConPTY session is resized, the OS console host re-emits the
//! whole visible viewport — homed with `ESC[H`, each row rewritten in place with `ESC[K`, and the
//! lines re-sent **unwrapped** at their original width for the receiving terminal to wrap. It is
//! an overwrite, and a consumer that appends it counts every re-sent line twice. Measured on 11
//! payload lines: a raw byte log duplicated 11 of them, a real VT parser that was never resized
//! duplicated 9, and a VT parser resized in step with the PTY duplicated none.
//!
//! That last arm is what this module is. `daemon/spikes/vt-grid-bakeoff.md` is the crate
//! selection (`alacritty_terminal` 0.26, from crates.io) and the evidence behind it.
//!
//! # The three things this module is careful about
//!
//! **1. The resize is applied at the marker, not around it.** `PtyEvent::Resized` is published
//! under the same lock the reader thread must hold to enqueue output, so its position in the
//! stream is exactly where the pseudoconsole changed size. [`GridCore::apply`] resizes there and
//! nowhere else. There is deliberately no public "just resize the grid" that a caller could get
//! out of step — [`GridCore::resize`] exists because [`GridCore::apply`] calls it, and the
//! fixture-driven tests call it to *reproduce* a marker, not to substitute for one.
//!
//! **2. A hole in the stream is a state, not a silence.** Each subscriber gets a bounded queue;
//! a subscriber that falls behind has events dropped **with a count** rather than stalling the
//! PTY. A grid that lost an event is no longer a faithful model of the session, and the only
//! honest thing it can do is say so: [`GridHealth::Lagged`], carried on every [`Snapshot`], and
//! never cleared by subsequent healthy events. It is a counter and not a flag precisely so that
//! "healthy" is a *read* value of zero rather than an absence of evidence.
//!
//! **3. Bytes produced at the old size can arrive after the marker.** This is documented on
//! [`crate::spawn::Terminal::resize`] and it is unfixable: draining the OS pipe before resizing
//! would mean blocking on a read that may never return (spike 2.2 §7 G1). So the tail of output
//! that was already in flight when `ResizePseudoConsole` was called is laid out at the *new*
//! size. The grid must tolerate that, and does — it is ordinary output arriving at an ordinary
//! grid, it cannot panic, and under the OS host the repaint that follows overwrites the whole
//! viewport anyway. **2.7 and 2.9 must not treat the rows immediately after a resize marker as
//! authoritative until the next output arrives.**
//!
//! # The DSR seam, and what is deliberately not done here
//!
//! 2.4 answers an in-session `ESC[6n` with a hardcoded `ESC[1;1R` ([`crate::spawn::pty::DSR_REPLY`]).
//! This grid knows the real cursor position, and [`GridCore::dsr_reply`] renders it in exactly the
//! form the responder would need. **It is not wired in.** The responder lives inside the bridge's
//! consumer thread, which is `spawn/pty/**` — task 2.13's files — and moving it changes bridge
//! behaviour. The accessor is the seam; the move is a separate decision. See the note on
//! [`GridCore::dsr_reply`] for the shape that would be needed.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermDamage};
use alacritty_terminal::vte::ansi::Processor;
use protocol::daemon_msg::TermSize;

use crate::spawn::pty::{EventStream, PtyEvent};

/// How long the pump blocks in one `recv_timeout` before checking whether it was asked to stop.
///
/// Same reasoning as the bridge consumer's `CONSUMER_POLL`: `mpsc` cannot wake a parked `recv`
/// from the receiver's side, so a thread that must be stoppable has to come up for air.
const PUMP_POLL: Duration = Duration::from_millis(100);

/// Scrollback rows kept per session, on top of the visible viewport.
///
/// Not a tuning parameter anybody has measured, and it is deliberately a named constant rather
/// than a caller argument so that when someone does measure it there is one place to change. The
/// roadmap's ban on `vt100` cites structural memory usage, so the axis is live — and the
/// bake-off did **not** measure memory for the chosen crate either. See the closing section of
/// `daemon/spikes/vt-grid-bakeoff.md`.
pub const DEFAULT_SCROLLBACK: usize = 2000;

// -------------------------------------------------------------------------------------------
// Health
// -------------------------------------------------------------------------------------------

/// Whether this grid is still a faithful model of its session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridHealth {
    /// Every event published since this grid subscribed has been applied to it.
    Intact,
    /// The subscriber's bounded queue dropped `missed` events because this grid was behind.
    ///
    /// **The screen is not trustworthy and cannot be repaired by waiting.** The dropped events
    /// were output, resize markers, or both; nothing later in the stream restates them. A
    /// consumer's options are to resynchronise the session (ask the program to repaint) or to
    /// tell the user their view has a hole in it. What it must not do is render this as if it
    /// were correct, which is the failure mode the count exists to prevent.
    Lagged { missed: u64 },
}

impl GridHealth {
    pub fn is_intact(&self) -> bool {
        matches!(self, GridHealth::Intact)
    }

    /// Events lost. Zero exactly when [`GridHealth::Intact`].
    ///
    /// Exists so a caller can assert a *read number* on the healthy path rather than asserting
    /// that nothing bad was reported — an absent report and a broken instrument look the same.
    pub fn missed(&self) -> u64 {
        match self {
            GridHealth::Intact => 0,
            GridHealth::Lagged { missed } => *missed,
        }
    }
}

// -------------------------------------------------------------------------------------------
// Snapshot
// -------------------------------------------------------------------------------------------

/// A consistent read of the grid: the screen, where the cursor is, and whether to believe it.
///
/// One struct rather than several accessors because the three have to agree with each other. A
/// caller that read the screen and then the cursor through separate locks could render a cursor
/// that belongs to a screen it is not looking at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// The visible viewport, one string per row, trailing spaces trimmed. Exactly `size.rows`
    /// entries, each at most `size.cols` characters.
    pub rows: Vec<String>,
    /// `(row, column)`, 0-based, within the viewport.
    pub cursor: (u16, u16),
    pub size: TermSize,
    /// The last resize epoch this grid applied. `0` means it has not seen one.
    pub epoch: u64,
    pub health: GridHealth,
}

// -------------------------------------------------------------------------------------------
// The core: no threads, no channels, fully deterministic
// -------------------------------------------------------------------------------------------

/// The screen model. Feed it events; read it back.
///
/// Split out from [`VtGrid`] because these are two different things: this is a pure function of
/// the event sequence, which is what a fixture drives and what a test can reason about, and
/// [`VtGrid`] is that plus the thread that keeps it fed. Everything correctness-critical lives
/// here where no scheduling is involved.
pub struct GridCore {
    term: Term<VoidListener>,
    parser: Processor,
    scrollback: usize,
    epoch: u64,
    lagged: u64,
}

/// `alacritty_terminal::term::test::TermSize` pins `total_lines == screen_lines`, i.e. no
/// scrollback at all, which would discard exactly the rows a reflow fixture is about.
struct Dims {
    rows: usize,
    cols: usize,
    scrollback: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows + self.scrollback
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

impl GridCore {
    pub fn new(size: TermSize, scrollback: usize) -> Self {
        let size = size.clamped();
        let dims = Dims {
            rows: size.rows as usize,
            cols: size.cols as usize,
            scrollback,
        };
        let mut term = Term::new(Config::default(), &dims, VoidListener);
        // Construction damages everything. Clearing it here means the first `take_damage` reports
        // what the *session* did, not what the constructor did.
        term.reset_damage();
        Self {
            term,
            parser: Processor::new(),
            scrollback,
            epoch: 0,
            lagged: 0,
        }
    }

    /// Apply one event at its position in the stream. This is the only ordering that exists.
    pub fn apply(&mut self, event: &PtyEvent) {
        match event {
            PtyEvent::Output(bytes) => self.feed(bytes),
            PtyEvent::Resized { epoch, size } => {
                self.epoch = *epoch;
                self.resize(*size);
            }
        }
    }

    /// Feed output bytes. Chunk boundaries are safe: the parser carries its own state, so a CSI
    /// sequence split across two events is still one sequence.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    /// Resize the model. **Call this from [`GridCore::apply`], or from a test reproducing a
    /// marker — not as a way to resize a live session.** The PTY and the grid move together
    /// through [`crate::spawn::Terminal::resize`]; a second path would be spike 2.2 §5 arm B.
    pub fn resize(&mut self, size: TermSize) {
        // **Not redundant with `TermSize::new`'s clamp, and not prunable as an unused guard.**
        // `TermSize`'s fields are `pub`, so `TermSize { rows: 0, cols: 0 }` is constructible by
        // any caller in the workspace without going through `new`; this method is `pub` and has
        // direct callers outside this module (2.7's scanner and 2.9's input-state both take a
        // size from the same protocol type, and fixture-driven tests call `resize` to reproduce a
        // marker). Spike 2.2 §7 G5 measured ConPTY accepting `resize(0, 0)` with `Ok(())`, so a
        // zero really does reach the stream — and a zero-row `Dims` is what `alacritty_terminal`
        // indexes into. Anyone deleting this must argue against that live path, not against the
        // wire path `clamped()` was originally written for.
        let size = size.clamped();
        self.term.resize(Dims {
            rows: size.rows as usize,
            cols: size.cols as usize,
            scrollback: self.scrollback,
        });
    }

    /// Record that the stream dropped events before they reached this grid.
    ///
    /// Monotonic: the count only ever rises, because a hole cannot be filled in later.
    pub fn note_lagged(&mut self, total: u64) {
        self.lagged = self.lagged.max(total);
    }

    pub fn health(&self) -> GridHealth {
        if self.lagged == 0 {
            GridHealth::Intact
        } else {
            GridHealth::Lagged {
                missed: self.lagged,
            }
        }
    }

    pub fn size(&self) -> TermSize {
        TermSize::new(
            self.term.grid().screen_lines() as u16,
            self.term.grid().columns() as u16,
        )
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// `(row, column)`, 0-based, within the viewport.
    pub fn cursor(&self) -> (u16, u16) {
        let p = self.term.grid().cursor.point;
        (p.line.0.max(0) as u16, p.column.0 as u16)
    }

    /// The visible viewport as text, trailing spaces trimmed.
    ///
    /// Trimming is a decision, not a convenience: a cell holding a space and a cell never written
    /// are the same thing to a reader of text, and leaving 80-column padding on every row would
    /// make every comparison and every delta noisier for no information.
    pub fn screen(&self) -> Vec<String> {
        let grid = self.term.grid();
        (0..grid.screen_lines())
            .map(|row| {
                let line = &grid[Line(row as i32)];
                let mut s = String::new();
                for col in 0..grid.columns() {
                    let cell = &line[Column(col)];
                    // A wide character occupies two cells and the second is a spacer holding
                    // nothing. Emitting it would put a stray space inside CJK text.
                    if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                        continue;
                    }
                    s.push(cell.c);
                }
                s.trim_end().to_string()
            })
            .collect()
    }

    /// One viewport row in **column space**: exactly `size.cols` entries, one per column, with no
    /// trimming and with the [`Flags::WIDE_CHAR_SPACER`] cell included. `None` for a row outside
    /// the viewport.
    ///
    /// **Additive, and granted to task 2.9b as an explicit exception** to "`vt_grid.rs` belongs to
    /// 2.5" (decision D9(ii)). Nothing existing changes: [`GridCore::screen`]'s contract, its
    /// trimming and its spacer-skipping are untouched, and this is a second reading beside it.
    ///
    /// It exists because those two properties make `screen()` unusable for one specific
    /// comparison. `screen()` trims trailing spaces *by documented decision* and additionally
    /// skips spacer cells, so **the length of a row it returns is a character count, not a column
    /// count** — off by one per wide character, and off by the whole run of trailing blanks.
    /// Reconstructing a signed cursor-versus-end-of-text gap from it is therefore wrong on any row
    /// containing CJK text, in a way no happy-path fixture would show. Deriving it instead from a
    /// row that has one entry per column rests the comparison on the grid's own geometry rather
    /// than on inferring erased-from-space, which is exactly the ambiguity `screen()`'s trimming
    /// deliberately collapses.
    ///
    /// The spacer cell is **included rather than interpreted**: what it holds is the crate's
    /// business, and a consumer counting columns needs the column to exist.
    pub fn row_untrimmed(&self, row: u16) -> Option<Vec<char>> {
        let grid = self.term.grid();
        if row as usize >= grid.screen_lines() {
            return None;
        }
        let line = &grid[Line(row as i32)];
        Some((0..grid.columns()).map(|col| line[Column(col)].c).collect())
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            rows: self.screen(),
            cursor: self.cursor(),
            size: self.size(),
            epoch: self.epoch,
            health: self.health(),
        }
    }

    /// Viewport rows that changed since the last call, and reset.
    ///
    /// **Reads wide.** `alacritty_terminal` always reports the cursor's row, and the previous
    /// cursor row when the cursor moved — documented behaviour in `Term::damage`, not a defect —
    /// so an idle read returns the cursor row rather than nothing. A consumer that wants a strict
    /// "did anything change" signal must filter against [`GridCore::cursor`]; it must not read an
    /// empty result as the only sign of quiescence, because it will never get one. Measured
    /// alternatives are in `daemon/spikes/vt-grid-bakeoff.md` §"damage-tracking fit".
    pub fn take_damage(&mut self) -> Vec<usize> {
        let rows = self.term.grid().screen_lines();
        let mut out: Vec<usize> = match self.term.damage() {
            TermDamage::Full => (0..rows).collect(),
            TermDamage::Partial(iter) => iter.map(|d| d.line).collect(),
        };
        self.term.reset_damage();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The CPR reply that answers an `ESC[6n` **truthfully**, as `ESC[row;colR`, 1-based.
    ///
    /// 2.4 answers with a hardcoded `ESC[1;1R` because in 2.4 nothing knew where the cursor was.
    /// This does. It is **not wired in**, and that is deliberate: the responder runs in the
    /// bridge's consumer thread (`spawn/pty/bridge.rs`, task 2.13's files) and moving it changes
    /// bridge behaviour, which is not this task's to change.
    ///
    /// The seam that would be needed, for whoever does it: the consumer currently answers from a
    /// constant, synchronously, while holding nothing. To answer truthfully it needs a
    /// `Fn() -> Vec<u8>` supplied at `Bridge::start`, defaulting to the constant, that the
    /// consumer calls in place of `DSR_REPLY`. It must stay non-blocking — the consumer is the
    /// only thing keeping the publisher lock short-lived, so it can never wait on a lock a
    /// resize might hold. Reading this grid takes a lock, so the closure has to be a `try_lock`
    /// that falls back to `ESC[1;1R` rather than a `lock` that could park. And the reply is
    /// answering a query the grid may not have consumed yet: the `ESC[6n` is detected in the
    /// consumer, which runs *ahead* of every subscriber, so the honest guarantee is "the cursor
    /// as of the last event this grid applied", not "the cursor at the moment of the query".
    ///
    /// **The closure must also fall back when [`GridCore::health`] is not
    /// [`GridHealth::Intact`], and that condition matters more than the `try_lock` one.** A
    /// lagged grid computed its cursor from a stream with a hole in it: the dropped events were
    /// output, resize markers, or both, and the cursor this method renders from them is a
    /// confident, specific, wrong answer. `ESC[1;1R` is *also* wrong, but it is wrong in the way
    /// a program can survive — it is the conservative constant every ConPTY session has been
    /// answered with since 2.4, and no program has yet been misled by it into drawing over
    /// content it should not have. Substituting a plausible-looking lie for a known-crude
    /// default is a downgrade, not an upgrade, and it would be invisible precisely because the
    /// reply *looks* better. Same shape as the reason [`GridHealth::Lagged`] exists at all: a
    /// grid that cannot vouch for its state must say so rather than serve it.
    ///
    /// Which means the honest wiring is a three-way: intact and uncontended, answer truthfully;
    /// lagged **or** contended, answer `DSR_REPLY`; and count the fallbacks, so "we answered
    /// truthfully" is a read number rather than an assumption — the lesson 2.4 learned from
    /// `dsr_dropped`.
    pub fn dsr_reply(&self) -> Vec<u8> {
        let (row, col) = self.cursor();
        format!("\x1b[{};{}R", row as u32 + 1, col as u32 + 1).into_bytes()
    }
}

// -------------------------------------------------------------------------------------------
// The pumped grid
// -------------------------------------------------------------------------------------------

/// A [`GridCore`] attached to a live session, kept fed by its own thread.
///
/// The thread is not optional. Each subscriber has a bounded queue and a grid that is not drained
/// falls behind and starts losing events — so "attach a grid and read it occasionally" is not a
/// mode this interface can offer without lying about fidelity.
pub struct VtGrid {
    core: Arc<Mutex<GridCore>>,
    stop: Arc<AtomicBool>,
    pump: Option<JoinHandle<()>>,
}

impl VtGrid {
    /// Attach to a session's event stream and start consuming it.
    ///
    /// `size` must be the session's size at the moment `stream` was obtained. There is no way to
    /// ask the stream, and starting at the wrong size means every row before the first resize
    /// marker wraps in the wrong place.
    pub fn attach(stream: EventStream, size: TermSize, scrollback: usize) -> io::Result<Self> {
        let core = Arc::new(Mutex::new(GridCore::new(size, scrollback)));
        let stop = Arc::new(AtomicBool::new(false));

        let pump = {
            let core = Arc::clone(&core);
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("manifoldd-vt-grid".to_string())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        match stream.recv_timeout(PUMP_POLL) {
                            Ok(event) => {
                                let mut core = lock(&core);
                                core.apply(&event);
                                // Read the counter on the SAME turn the event was applied. It is
                                // incremented by the publisher, not by us, so it can rise at any
                                // moment; reading it here bounds how long a hole stays invisible
                                // to one event rather than to the next arrival.
                                core.note_lagged(stream.lagged());
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                // Idle, and this read is a BACKSTOP, not a second guard — said
                                // plainly because a mutation test proved it cannot be isolated
                                // and the first version of this comment claimed more than is
                                // true.
                                //
                                // Events are only dropped when the subscriber queue is FULL, and
                                // a full queue means 256 events are still waiting behind the
                                // drop — so the arm above almost always observes it on one of
                                // those turns. What is left over is the tail: the final drop of
                                // a session, where the publisher's `fetch_add` may not be
                                // visible to this thread by the time it takes its last reading
                                // and no further event ever arrives to prompt another. This
                                // read closes that window within one `PUMP_POLL`.
                                //
                                // Deleting either read alone leaves the suite green (bite-checks
                                // B4a and B4b); deleting both fails two tests with `epoch: 256,
                                // health: Intact` (B4c) — a grid that lost 344 events and says
                                // it is fine. So the mechanism is proven and the split is not,
                                // which is the honest description of it.
                                lock(&core).note_lagged(stream.lagged());
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                })
                .map_err(|e| {
                    io::Error::new(e.kind(), format!("starting the vt-grid pump thread: {e}"))
                })?
        };

        Ok(Self {
            core,
            stop,
            pump: Some(pump),
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.core).snapshot()
    }

    pub fn health(&self) -> GridHealth {
        lock(&self.core).health()
    }

    pub fn take_damage(&self) -> Vec<usize> {
        lock(&self.core).take_damage()
    }

    /// See [`GridCore::row_untrimmed`], including why it is not [`GridCore::screen`].
    pub fn row_untrimmed(&self, row: u16) -> Option<Vec<char>> {
        lock(&self.core).row_untrimmed(row)
    }

    /// See [`GridCore::dsr_reply`] — including why it is not wired into the responder.
    pub fn dsr_reply(&self) -> Vec<u8> {
        lock(&self.core).dsr_reply()
    }

    /// Stop the pump and join it. Idempotent.
    ///
    /// Bounded by construction rather than by a deadline: the pump's only blocking call is a
    /// `recv_timeout(PUMP_POLL)`, so it observes the flag within `PUMP_POLL` no matter what the
    /// session is doing. It never touches a PTY handle and never calls into `spawn`, so unlike
    /// `SessionControl::release` there is nothing here that can fail to return.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(pump) = self.pump.take() {
            let _ = pump.join();
        }
    }
}

impl Drop for VtGrid {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A poisoned grid mutex means a previous reader panicked while holding it. The grid's state is
/// still structurally valid — nothing here leaves a half-applied event, because `apply` is a
/// single call — so recovering is better than propagating a panic into a session's teardown path.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core() -> GridCore {
        GridCore::new(TermSize::new(6, 20), 20)
    }

    #[test]
    fn a_fresh_grid_reports_a_read_zero_rather_than_no_report() {
        // Acceptance-parity discipline: the healthy path asserts the counter is READABLE and
        // zero. "Nothing reported a lag" and "the lag counter does not work" look identical.
        let c = core();
        assert_eq!(c.health(), GridHealth::Intact);
        assert_eq!(c.health().missed(), 0);
        assert_eq!(c.snapshot().health.missed(), 0);
    }

    #[test]
    fn a_lag_is_monotonic_and_never_healed_by_later_events() {
        let mut c = core();
        c.note_lagged(3);
        assert_eq!(c.health(), GridHealth::Lagged { missed: 3 });
        c.feed(b"plenty of perfectly good output\r\n");
        assert_eq!(
            c.health(),
            GridHealth::Lagged { missed: 3 },
            "healthy events after a hole must not make the grid claim to be intact again"
        );
        // And a stale smaller reading cannot walk it back.
        c.note_lagged(1);
        assert_eq!(c.health(), GridHealth::Lagged { missed: 3 });
        c.note_lagged(9);
        assert_eq!(c.health(), GridHealth::Lagged { missed: 9 });
    }

    #[test]
    fn the_resize_marker_moves_the_grid_and_records_its_epoch() {
        let mut c = core();
        assert_eq!(c.epoch(), 0);
        c.apply(&PtyEvent::Resized {
            epoch: 7,
            size: TermSize::new(10, 30),
        });
        assert_eq!(c.epoch(), 7);
        assert_eq!(c.size(), TermSize::new(10, 30));
        assert_eq!(c.snapshot().rows.len(), 10);
    }

    #[test]
    fn a_degenerate_size_is_clamped_rather_than_panicking() {
        // §7 G5 measured ConPTY accepting resize(0,0), so a zero can reach the stream.
        let mut c = core();
        c.apply(&PtyEvent::Resized {
            epoch: 1,
            size: TermSize { rows: 0, cols: 0 },
        });
        assert_eq!(c.size(), TermSize::new(1, 1));
    }

    #[test]
    fn the_grid_resizes_between_events_and_not_around_them() {
        // The direct assertion that a fixture cannot make: read the size BETWEEN events. This is
        // what rules out an "early" application, which no final-screen comparison can, because
        // reflow-on-resize is precisely the operation that makes early and on-time converge.
        let mut c = core();
        c.feed(b"before");
        assert_eq!(c.size(), TermSize::new(6, 20), "resized before the marker");
        c.apply(&PtyEvent::Resized {
            epoch: 1,
            size: TermSize::new(6, 12),
        });
        assert_eq!(c.size(), TermSize::new(6, 12), "did not resize at the marker");
    }

    #[test]
    fn output_that_was_in_flight_at_the_resize_is_tolerated() {
        // The documented pipe-buffer ordering boundary: bytes produced at the old size arrive
        // after the marker. They are laid out at the new size — wrong, unavoidably — but the grid
        // must not panic and must not produce a row wider than the terminal.
        let mut c = core();
        c.apply(&PtyEvent::Resized {
            epoch: 1,
            size: TermSize::new(6, 10),
        });
        c.feed(b"\x1b[1;18Hthis was composed for a much wider terminal\x1b[99;99H!");
        let snap = c.snapshot();
        assert_eq!(snap.size, TermSize::new(6, 10));
        for (i, row) in snap.rows.iter().enumerate() {
            assert!(
                row.chars().count() <= 10,
                "row {i} is {} cells wide in a 10-column grid: {row:?}",
                row.chars().count()
            );
        }
        assert!(snap.cursor.0 < 6 && snap.cursor.1 < 10, "{:?}", snap.cursor);
    }

    #[test]
    fn the_dsr_reply_is_the_real_cursor_and_is_one_based() {
        let mut c = core();
        assert_eq!(c.dsr_reply(), b"\x1b[1;1R".to_vec());
        c.feed(b"\x1b[3;5H");
        assert_eq!(c.cursor(), (2, 4));
        assert_eq!(c.dsr_reply(), b"\x1b[3;5R".to_vec());
        // And it differs from 2.4's stopgap, which is the entire point of the seam existing.
        assert_ne!(c.dsr_reply(), crate::spawn::pty::DSR_REPLY.to_vec());
    }

    #[test]
    fn damage_is_reported_once_and_reset() {
        let mut c = core();
        c.feed(b"\x1b[2J\x1b[H");
        let _ = c.take_damage();
        // Park the cursor on row 0 after writing row 3, so the two are distinguishable. Without
        // that they are not: the first version of this test wrote row 3 and left the cursor
        // there, and could not tell "damage was not reset" from "the cursor row is always
        // reported" — which is the actual behaviour, documented on `take_damage`.
        c.feed(b"\x1b[4;1Hrow three\x1b[1;1H");
        let d = c.take_damage();
        assert!(d.contains(&3), "the written row is not in {d:?}");
        let again = c.take_damage();
        assert!(
            !again.contains(&3),
            "row 3 was reported twice with no output in between: {again:?}"
        );
        // Pin the overshoot rather than merely noting it in prose: an idle read reports the
        // cursor's row and nothing else. If a crate upgrade ever makes this empty, that is a
        // change 2.7's delta protocol wants to hear about, not one that should pass silently.
        assert_eq!(
            again,
            vec![0],
            "idle damage is expected to be exactly the cursor row"
        );
    }

    #[test]
    fn a_csi_split_across_two_events_is_still_one_sequence() {
        let mut c = core();
        c.apply(&PtyEvent::Output(b"\x1b[3;".to_vec().into()));
        c.apply(&PtyEvent::Output(b"5Hmid".to_vec().into()));
        assert_eq!(c.snapshot().rows[2], "    mid");
        assert_eq!(c.cursor(), (2, 7));
    }
}
