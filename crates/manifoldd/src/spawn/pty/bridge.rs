//! The I/O bridge: one blocking reader, one bounded channel, one consumer, one writer.
//!
//! Platform-neutral on purpose — it moves bytes between two objects that can block, and every
//! ConPTY-specific decision lives in `windows.rs`. What it encodes is the shape spike 2.2 §7
//! measured, and each part of that shape is load-bearing:
//!
//! - **The reader thread is dedicated and blocking, and its EOF means nothing about the child.**
//!   §7 G1: a blocking read stayed blocked 5s after the child exited and returned `Ok(0)` only
//!   once the *master* was dropped. So this file never reports a session end. Liveness is
//!   [`crate::spawn::ExitWaiter::wait`]'s job and nobody else's.
//! - **Exactly one reader exists, structurally.** §7 G3: cloned readers are independent consumers
//!   and a second clone *steals bytes* from the first. So the read side is owned by one thread and
//!   there is no API that hands out another; anything that wants output subscribes to the fan-out
//!   below, which copies rather than steals.
//! - **The writer is exclusive**, also §7 G3, so it lives behind a channel and one thread.
//! - **The write path carries synthesised bytes.** §7 G8 / §1: ConPTY asks for the cursor
//!   position before the shell will start, and the session hangs at 20 bytes forever if nothing
//!   answers. [`Consumer`] answers it. That is a stopgap, marked as one; 2.5's grid knows the real
//!   cursor position and takes it over.
//!
//! # The ordering point
//!
//! [`Sequencer`] is the single place events enter the stream, and the mutex around it is the one
//! [`super::Terminal::resize`] holds while it resizes the pseudoconsole. That is what makes "the
//! PTY and the grid resized together" a property of the type rather than a rule callers follow —
//! see the boundary statement on `Terminal::resize` for what it does and does not claim.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use protocol::daemon_msg::TermSize;

use crate::registry::lock;
use crate::spawn::WriteOrigin;

/// The DSR (device status report) cursor-position query ConPTY sends before the child will start.
pub const DSR_QUERY: &[u8] = b"\x1b[6n";

/// The stopgap CPR reply: row 1, column 1.
///
/// Hardcoded, and spike 2.2 §1 proves this exact byte string is sufficient to get `cmd` and
/// PowerShell to a prompt. It is *wrong* in general — the cursor is not always at 1;1 — and 2.5's
/// grid is where the true position comes from. Until then a wrong answer beats no answer by the
/// margin between a working session and one that emits 20 bytes and hangs forever.
pub const DSR_REPLY: &[u8] = b"\x1b[1;1R";

/// How many events the reader may run ahead of the consumer.
///
/// Bounded rather than unbounded so that a slow consumer throttles the child instead of growing
/// the daemon's heap without limit: a full channel blocks the reader, the OS pipe fills, and
/// conhost stops producing. That is the correct back-pressure path for a terminal. The cost is
/// stated on `Terminal::resize`: a resize waits behind a consumer that is behind.
const CHANNEL_DEPTH: usize = 256;

/// How often the consumer checks whether the stream has been closed.
///
/// **This poll is the price of a lock-free `Publisher::close`, and it is paid deliberately.**
/// Before that change, `close` dropped the events `SyncSender`, which disconnected the consumer's
/// `recv` and unwound the whole thread chain: consumer exits -> its clone of the write sender
/// drops -> writer exits -> `RawWriter::close` runs -> the input handle closes -> the child sees
/// EOF. Making `close` a lock-free atomic (necessary: it is on the teardown path and must not
/// queue behind a blocking send holding `seq`) left the sender alive in the `Sequencer` forever,
/// so the consumer parked in `recv()` for good and took the writer, two OS threads and the input
/// handle with it — **per torn-down session, permanently** — and silently killed cooperative stop
/// along the way, since the EOF at the end of that chain is what a child reading stdin waits for.
///
/// `mpsc` offers no way to wake a parked `recv` from the receiver's side, so the consumer polls.
/// 100 ms bounds how long teardown waits for the chain to unwind while staying far inside the
/// 750 ms grace window that cooperative stop has to fit in; the cost is ten wakeups a second per
/// live session, on a thread that is otherwise idle.
const CONSUMER_POLL: Duration = Duration::from_millis(100);

/// Read buffer size. One conhost repaint of a large viewport is a few KB (spike 2.2 §5 measured
/// 749 bytes for a 24x40 repaint), so this reads a whole one per call in the common case.
const READ_CHUNK: usize = 16 * 1024;

/// One thing that happened to the session, in the order it happened.
///
/// `Output` carries an `Arc<[u8]>` because every subscriber gets the same bytes and a terminal's
/// hot path is output: copying per subscriber would make the cost of watching a session
/// proportional to how many things are watching it.
#[derive(Debug, Clone)]
pub enum PtyEvent {
    Output(Arc<[u8]>),
    /// The pseudoconsole and the recorded size changed to `size`, at this exact point in the
    /// stream. A consumer holding a grid resizes it **here** — spike 2.2 §5 arm B is what
    /// happens to one that does not.
    Resized { epoch: u64, size: TermSize },
}

// ---------------------------------------------------------------------------------------------
// The platform's two blocking objects
// ---------------------------------------------------------------------------------------------

/// The read side of the PTY master. Exactly one exists per session and one thread owns it.
pub trait RawReader: Send {
    /// Blocks. `Ok(0)` means the master was closed — **not** that the child exited (§7 G1).
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;

    /// Release the underlying handle. **Called by the reader thread and only after its read loop
    /// has ended**, which is what makes the handle's lifetime single-threaded — see the
    /// handle-ownership note in `windows.rs`. Default no-op for readers with nothing to release.
    fn close(&mut self) {}
}

/// The write side of the PTY master. Shared, because the write channel's producers hand bytes to
/// it, but **only the writer thread ever calls it**.
pub trait RawWriter: Send + Sync {
    fn write_all(&self, bytes: &[u8]) -> io::Result<()>;

    /// Release the underlying handle. **Called by the writer thread and only after its loop has
    /// ended.** Same ownership rule as [`RawReader::close`].
    fn close(&self) {}
}

// ---------------------------------------------------------------------------------------------
// Publication: the one ordering point
// ---------------------------------------------------------------------------------------------

/// The sole entry point into the event stream, and the thing `resize` locks.
struct Sequencer {
    tx: SyncSender<PtyEvent>,
    epoch: u64,
    size: TermSize,
}

/// Shared publication state. Cloned into the reader thread and held by the terminal.
pub struct Publisher {
    seq: Mutex<Sequencer>,
    /// Set by [`Publisher::close`] **without taking [`Publisher::seq`]**, and that is the whole
    /// point of it being an atomic rather than a `None` in the `Sequencer`.
    ///
    /// Publishing into this channel is a *blocking* send held under `seq` — it has to be, because
    /// the lock is what orders a resize marker against output (see `resize_under_lock`). So a
    /// `close()` that needed the same lock would block behind whatever is parked in that send,
    /// and `close()` is on the teardown path: it is reached from `Bridge::shutdown`, which is
    /// reached from `SessionControl::request_stop`, which `registry::teardown` calls before
    /// `force_kill`. A teardown that blocks there never reaches the kill that would rescue it.
    ///
    /// `Arc`, not a bare field: the consumer thread reads it too — see [`CONSUMER_POLL`].
    closed: Arc<AtomicBool>,
}

impl Publisher {
    /// Publish an output chunk. Called only by the reader thread.
    fn publish_output(&self, bytes: Arc<[u8]>) -> Result<(), ()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(());
        }
        // The lock is taken *after* the blocking read has already returned, and released as soon
        // as the event is handed over. Holding it across the read would make `resize` wait for
        // the child to say something, which §7 G1 shows may be never.
        let guard = lock(&self.seq);
        guard.tx.send(PtyEvent::Output(bytes)).map_err(|_| ())
    }

    /// Record a resize and publish its marker, with `apply` — the `ResizePseudoConsole` call —
    /// run under the same lock. Returns the new epoch.
    ///
    /// `apply` runs *before* the recorded size changes and before the marker is published, so a
    /// failing `ResizePseudoConsole` leaves both sides untouched rather than leaving the record
    /// claiming a size the pseudoconsole never took.
    pub fn resize_under_lock<F>(&self, size: TermSize, apply: F) -> io::Result<u64>
    where
        F: FnOnce(TermSize) -> io::Result<()>,
    {
        let size = size.clamped();
        let mut guard = lock(&self.seq);
        apply(size)?;
        guard.size = size;
        guard.epoch += 1;
        let epoch = guard.epoch;
        if !self.closed.load(Ordering::SeqCst) {
            // A send error means the consumer is gone, i.e. the session is being torn down. The
            // resize itself did happen, so it is not reported as a failure.
            let _ = guard.tx.send(PtyEvent::Resized { epoch, size });
        }
        Ok(epoch)
    }

    pub fn size(&self) -> TermSize {
        lock(&self.seq).size
    }

    pub fn epoch(&self) -> u64 {
        lock(&self.seq).epoch
    }

    /// Close the stream. After this nothing can be published, so a reader that outlives teardown
    /// cannot resurrect a session's event stream.
    ///
    /// **Takes no lock, by design** — see [`Publisher::closed`]. It is safe to call while another
    /// thread is parked inside a send holding `seq`; that send completes or fails on its own and
    /// this does not wait for it.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------------------------
// The tap: 2.4's always-on consumer
// ---------------------------------------------------------------------------------------------

struct TapState {
    buf: VecDeque<u8>,
    capacity: usize,
    dropped: u64,
    resizes: u64,
    dsr_answered: u64,
    dsr_dropped: u64,
    closed: bool,
}

/// A bounded log of everything the session has said, plus the counters that make its own limits
/// visible.
///
/// **`dropped_bytes` is not decoration.** A bounded buffer that silently discards is an
/// instrument that reads the same whether the session said nothing or said too much — the exact
/// shape `docs/agent-workflow.md` §7 is about. Every reader of `snapshot` should check it.
pub struct OutputTap {
    state: Mutex<TapState>,
    signal: Condvar,
}

impl OutputTap {
    fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(TapState {
                buf: VecDeque::new(),
                capacity,
                dropped: 0,
                resizes: 0,
                dsr_answered: 0,
                dsr_dropped: 0,
                closed: false,
            }),
            signal: Condvar::new(),
        }
    }

    fn append(&self, bytes: &[u8]) {
        let mut state = lock(&self.state);
        state.buf.extend(bytes.iter().copied());
        while state.buf.len() > state.capacity {
            let over = state.buf.len() - state.capacity;
            state.buf.drain(..over);
            state.dropped += over as u64;
        }
        drop(state);
        self.signal.notify_all();
    }

    fn note_resize(&self) {
        lock(&self.state).resizes += 1;
        self.signal.notify_all();
    }

    fn note_dsr(&self) {
        lock(&self.state).dsr_answered += 1;
        self.signal.notify_all();
    }

    fn note_dsr_dropped(&self) {
        lock(&self.state).dsr_dropped += 1;
        self.signal.notify_all();
    }

    fn close(&self) {
        lock(&self.state).closed = true;
        self.signal.notify_all();
    }

    /// Everything currently buffered.
    pub fn snapshot(&self) -> Vec<u8> {
        lock(&self.state).buf.iter().copied().collect()
    }

    /// Bytes discarded because the buffer was full. Non-zero means [`OutputTap::snapshot`] has a
    /// hole in it and any conclusion drawn from its *absence* of something is worthless.
    pub fn dropped_bytes(&self) -> u64 {
        lock(&self.state).dropped
    }

    /// How many [`PtyEvent::Resized`] markers the consumer has seen.
    pub fn resizes_seen(&self) -> u64 {
        lock(&self.state).resizes
    }

    /// How many `ESC[6n` queries the bridge has answered. Zero on a session that reached a
    /// prompt is a contradiction worth noticing.
    pub fn dsr_answered(&self) -> u64 {
        lock(&self.state).dsr_answered
    }

    /// How many `ESC[6n` queries went unanswered because the write queue was full.
    ///
    /// Non-zero means a program inside the session may be sitting waiting for a reply that was
    /// dropped to keep the consumer from blocking. Counted rather than silent for the same
    /// reason as [`OutputTap::dropped_bytes`]: the alternative is a hang with no explanation.
    pub fn dsr_dropped(&self) -> u64 {
        lock(&self.state).dsr_dropped
    }

    /// Block until `needle` appears in the buffered output, or `timeout` elapses.
    ///
    /// Returns whether it was found. A `false` from a session with `dropped_bytes() > 0` means
    /// "not found in what survived", which is a different claim; callers that care assert the
    /// drop count is zero.
    pub fn wait_for(&self, needle: &[u8], timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        loop {
            if contains(&state.buf, needle) {
                return true;
            }
            let remaining = match deadline.checked_duration_since(Instant::now()) {
                Some(r) if !r.is_zero() => r,
                _ => return false,
            };
            let (next, _) = self
                .signal
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
    }

    /// Block until at least `n` resize markers have been consumed, or `timeout` elapses.
    pub fn wait_for_resizes(&self, n: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        loop {
            if state.resizes >= n {
                return true;
            }
            let remaining = match deadline.checked_duration_since(Instant::now()) {
                Some(r) if !r.is_zero() => r,
                _ => return false,
            };
            let (next, _) = self
                .signal
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
    }

    /// Whether the consumer has finished, i.e. the event stream ended.
    pub fn is_closed(&self) -> bool {
        lock(&self.state).closed
    }
}

fn contains(haystack: &VecDeque<u8>, needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    let (front, back) = haystack.as_slices();
    if front.len() + back.len() < needle.len() {
        return false;
    }
    // `VecDeque` is two slices and a match can straddle them, so the joined form is what has to
    // be searched. Cheap enough at tap sizes, and correctness here is not negotiable: a search
    // that missed straddling matches would fail only under specific chunk boundaries, which is
    // the worst kind of intermittent.
    let mut joined = Vec::with_capacity(front.len() + back.len());
    joined.extend_from_slice(front);
    joined.extend_from_slice(back);
    joined.windows(needle.len()).any(|w| w == needle)
}

// ---------------------------------------------------------------------------------------------
// Fan-out
// ---------------------------------------------------------------------------------------------

struct Subscriber {
    tx: SyncSender<PtyEvent>,
    lagged: Arc<AtomicU64>,
}

/// One consumer's view of the event stream, from the moment it subscribed.
pub struct EventStream {
    rx: Receiver<PtyEvent>,
    lagged: Arc<AtomicU64>,
}

impl EventStream {
    pub fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }

    /// Events dropped because this subscriber was behind. **Non-zero means this view has a hole
    /// in it** — a grid fed from it is no longer a faithful model of the session and should be
    /// resynchronised rather than trusted.
    pub fn lagged(&self) -> u64 {
        self.lagged.load(Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------------------------------------
// Assembly
// ---------------------------------------------------------------------------------------------

/// A reader waits here before taking any publisher lock or consuming startup bytes.
/// Keeping the consumer running avoids a full events queue holding the sequencer during attach.
struct ReadStart {
    state: Mutex<ReadStartState>,
    changed: Condvar,
    #[cfg(test)]
    entered: AtomicBool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadStartState {
    Pending,
    Active,
    Cancelled,
}

impl ReadStart {
    fn wait(&self) -> bool {
        let mut state = lock(&self.state);
        #[cfg(test)]
        self.entered.store(true, Ordering::SeqCst);
        while *state == ReadStartState::Pending {
            state = self.changed.wait(state).unwrap_or_else(|p| p.into_inner());
        }
        *state == ReadStartState::Active
    }

    fn activate(&self) {
        let mut state = lock(&self.state);
        if *state == ReadStartState::Pending {
            *state = ReadStartState::Active;
            self.changed.notify_all();
        }
    }

    fn cancel(&self) {
        *lock(&self.state) = ReadStartState::Cancelled;
        self.changed.notify_all();
    }
}

/// Everything the terminal side of a session needs, once the threads are running.
pub struct Bridge {
    pub publisher: Arc<Publisher>,
    pub tap: Arc<OutputTap>,
    subscribers: Arc<Mutex<Vec<Subscriber>>>,
    writes: Mutex<Option<SyncSender<Vec<u8>>>>,
    read_start: Arc<ReadStart>,
}

impl Bridge {
    /// Start the three threads and return the handle the session holds.
    ///
    /// `answer_dsr` is a knob for exactly one reason: brief §3 requires proving the reply is
    /// *necessary*, and the only way to do that is to suppress it and show the wedge is detected,
    /// bounded and reported. It is never false in product code.
    pub fn start(
        name: &str,
        reader: Box<dyn RawReader>,
        writer: Arc<dyn RawWriter>,
        size: TermSize,
        capacity: usize,
        answer_dsr: bool,
    ) -> io::Result<Self> {
        Self::start_with_mode(name, reader, writer, size, capacity, answer_dsr, false)
    }

    /// Start the writer/consumer immediately, but hold the reader until capture is attached.
    pub fn start_deferred(
        name: &str,
        reader: Box<dyn RawReader>,
        writer: Arc<dyn RawWriter>,
        size: TermSize,
        capacity: usize,
        answer_dsr: bool,
    ) -> io::Result<Self> {
        Self::start_with_mode(name, reader, writer, size, capacity, answer_dsr, true)
    }

    fn start_with_mode(
        name: &str,
        reader: Box<dyn RawReader>,
        writer: Arc<dyn RawWriter>,
        size: TermSize,
        capacity: usize,
        answer_dsr: bool,
        deferred: bool,
    ) -> io::Result<Self> {
        let read_start = Arc::new(ReadStart {
            state: Mutex::new(if deferred {
                ReadStartState::Pending
            } else {
                ReadStartState::Active
            }),
            changed: Condvar::new(),
            #[cfg(test)]
            entered: AtomicBool::new(false),
        });
        let closed = Arc::new(AtomicBool::new(false));
        let (events_tx, events_rx) = mpsc::sync_channel(CHANNEL_DEPTH);
        let (write_tx, write_rx) = mpsc::sync_channel::<Vec<u8>>(CHANNEL_DEPTH);

        let publisher = Arc::new(Publisher {
            seq: Mutex::new(Sequencer {
                tx: events_tx,
                epoch: 0,
                size: size.clamped(),
            }),
            closed: Arc::clone(&closed),
        });
        let tap = Arc::new(OutputTap::new(capacity));
        let subscribers = Arc::new(Mutex::new(Vec::<Subscriber>::new()));

        // Writer first: the consumer's DSR reply needs somewhere to go the instant it starts.
        let writer_for_thread = Arc::clone(&writer);
        spawn_named(&format!("manifoldd-pty-write-{name}"), move || {
            while let Ok(bytes) = write_rx.recv() {
                if let Err(e) = writer_for_thread.write_all(&bytes) {
                    // Nothing to escalate to: §7 G4 established that write success and session
                    // liveness are unrelated, so a failed write is not evidence of anything the
                    // registry does not already know from `wait()`. It is recorded and dropped.
                    eprintln!("manifoldd: pty write failed: {e}");
                    break;
                }
            }
            // This thread is the only one that ever touched the handle, so it is the one that
            // closes it. See the handle-ownership note in `windows.rs`.
            writer_for_thread.close();
        })?;

        let consumer = Consumer {
            closed: Arc::clone(&closed),
            tap: Arc::clone(&tap),
            subscribers: Arc::clone(&subscribers),
            writes: write_tx.clone(),
            answer_dsr,
            carry: Vec::new(),
        };
        spawn_named(&format!("manifoldd-pty-consume-{name}"), move || {
            consumer.run(events_rx)
        })?;

        let reader_start = Arc::clone(&read_start);
        let reader_publisher = Arc::clone(&publisher);
        let mut reader = reader;
        spawn_named(&format!("manifoldd-pty-read-{name}"), move || {
            let mut buf = vec![0u8; READ_CHUNK];
            if reader_start.wait() {
                loop {
                    match reader.read(&mut buf) {
                        // §7 G1: this is "the master was dropped", not "the child exited". The only
                        // thing it justifies is ending this thread.
                        Ok(0) => break,
                        Ok(n) => {
                            if reader_publisher
                                .publish_output(Arc::from(&buf[..n]))
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        // Teardown closes this handle under the read; the error that produces is
                        // expected and is not a session-level event either.
                        Err(_) => break,
                    }
                }
            }
            // Same ownership rule as the writer: the thread that read from the handle is the
            // thread that closes it, so no other thread can close it out from under a read.
            reader.close();
        })?;

        Ok(Bridge {
            publisher,
            tap,
            subscribers,
            writes: Mutex::new(Some(write_tx)),
            read_start,
        })
    }

    /// Idempotently release a deferred reader after all capture consumers are ready.
    pub fn activate_output(&self) {
        self.read_start.activate();
    }

    /// Queue bytes for the writer thread. **Never blocks, and never holds a lock across a send.**
    ///
    /// Both halves of that were defects. The lock was held across a *blocking* `send`, so once
    /// the writer thread was stuck in `WriteFile` — a wedged console host, or a child that never
    /// reads its input while a client keeps typing — the 256-deep channel filled, the next call
    /// parked inside the mutex, and [`Bridge::shutdown`] blocked on that mutex forever. Since
    /// `registry::teardown` calls `request_stop` before `force_kill`, the rescue was never
    /// reached: `stop` hung that client's thread and `drain_all` hung daemon shutdown.
    ///
    /// So the sender is cloned out and the guard dropped before anything is sent, and the send is
    /// a `try_send`. A full queue is reported to the caller instead of parking it: 256 pending
    /// writes means the child is not reading its input, and a client that is told so can decide
    /// what to do, while a client that is blocked cannot.
    ///
    /// `origin` is not consulted yet — nothing downstream distinguishes user keystrokes from the
    /// daemon's synthesised replies. It is threaded through now because 2.5+ will need it (input
    /// logging and replay must not attribute a generated CPR reply to a user), and a parameter
    /// added later would have to be added at every call site at once.
    pub fn write(&self, origin: WriteOrigin, bytes: &[u8]) -> io::Result<()> {
        let _ = origin;
        // Cloned out, guard dropped, and only then sent. Holding `writes` across the send is the
        // deadlock above; a `SyncSender` clone is cheap and is the whole fix.
        let tx = {
            let guard = lock(&self.writes);
            match guard.as_ref() {
                Some(tx) => tx.clone(),
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "the session's writer has been released",
                    ))
                }
            }
        };
        tx.try_send(bytes.to_vec()).map_err(|e| match e {
            TrySendError::Full(_) => io::Error::new(
                io::ErrorKind::WouldBlock,
                format!(
                    "the session has {CHANNEL_DEPTH} writes queued and is not draining them; \
                     the child is not reading its input"
                ),
            ),
            TrySendError::Disconnected(_) => {
                io::Error::new(io::ErrorKind::BrokenPipe, "the session's writer is gone")
            }
        })
    }

    pub fn subscribe(&self) -> EventStream {
        let (tx, rx) = mpsc::sync_channel(CHANNEL_DEPTH);
        let lagged = Arc::new(AtomicU64::new(0));
        lock(&self.subscribers).push(Subscriber {
            tx,
            lagged: Arc::clone(&lagged),
        });
        EventStream { rx, lagged }
    }

    /// Drop the write channel. Called from `release`, before the handles close, so a write racing
    /// teardown fails cleanly rather than reaching a closed handle.
    pub fn shutdown(&self) {
        lock(&self.writes).take();
        self.publisher.close();
        self.read_start.cancel();
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Consumer {
    /// Shared with [`Publisher::closed`]; the consumer's only exit signal once the sender no
    /// longer disappears on close.
    closed: Arc<AtomicBool>,
    tap: Arc<OutputTap>,
    subscribers: Arc<Mutex<Vec<Subscriber>>>,
    writes: SyncSender<Vec<u8>>,
    answer_dsr: bool,
    /// Trailing bytes of the previous chunk, so a `ESC[6n` split across two reads is still seen.
    /// Without it the query is missed exactly when it lands on a chunk boundary — an
    /// intermittent hang, which is worse than a reliable one.
    carry: Vec<u8>,
}

impl Consumer {
    fn run(mut self, events: Receiver<PtyEvent>) {
        loop {
            let event = match events.recv_timeout(CONSUMER_POLL) {
                Ok(event) => event,
                // A timeout means the channel is *empty*, so checking the flag here drains
                // everything already queued before exiting rather than discarding it.
                Err(RecvTimeoutError::Timeout) => {
                    if self.closed.load(Ordering::SeqCst) {
                        break;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            match &event {
                PtyEvent::Output(bytes) => {
                    if self.answer_dsr {
                        self.answer_queries(bytes);
                    }
                    self.tap.append(bytes);
                }
                PtyEvent::Resized { .. } => self.tap.note_resize(),
            }
            self.fan_out(event);
        }
        self.tap.close();
    }

    fn answer_queries(&mut self, bytes: &[u8]) {
        let mut window = std::mem::take(&mut self.carry);
        window.extend_from_slice(bytes);
        let queries = window
            .windows(DSR_QUERY.len())
            .filter(|w| *w == DSR_QUERY)
            .count();
        for _ in 0..queries {
            // Synthesised, not user input: §7 G8. It goes down the same single writer as
            // everything else, which is why the writer is a channel rather than a borrow.
            //
            // **`try_send`, never `send`, and this is load-bearing.** A blocking send here is
            // what turns a stuck writer thread into a stuck *daemon*: the consumer would park,
            // stop draining the events channel, the reader would then block in `publish_output`
            // while holding the publisher lock, and every `resize` and `Terminal::info` on the
            // session would block behind it. The consumer must never block on anything, because
            // it is the only thing keeping that lock short-lived. A hostile or broken child that
            // spams `ESC[6n` faster than its own input is read reaches exactly this state.
            match self.writes.try_send(DSR_REPLY.to_vec()) {
                Ok(()) => self.tap.note_dsr(),
                // Counted, not silent: a dropped reply may be the reason a program inside the
                // session is sitting waiting for one.
                Err(TrySendError::Full(_)) => self.tap.note_dsr_dropped(),
                Err(TrySendError::Disconnected(_)) => return,
            }
        }
        let keep = DSR_QUERY.len() - 1;
        let start = window.len().saturating_sub(keep);
        self.carry = window[start..].to_vec();
    }

    fn fan_out(&self, event: PtyEvent) {
        let mut subscribers = lock(&self.subscribers);
        subscribers.retain(|s| match s.tx.try_send(event.clone()) {
            Ok(()) => true,
            // Behind, not gone. The PTY is not stalled for it; the hole is counted so the
            // subscriber can find out its view is incomplete.
            Err(TrySendError::Full(_)) => {
                s.lagged.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        });
    }
}

fn spawn_named<F>(name: &str, f: F) -> io::Result<()>
where
    F: FnOnce() + Send + 'static,
{
    // Task 2.13's seam. A real `thread::Builder::spawn` failure is an out-of-memory condition
    // nothing in a test can provoke, and it is the only way to reach `Binding::spawn`'s
    // post-`CreateProcessW` cleanup arm — the one that closes the child's process handle
    // explicitly and then terminates the job.
    fail_if_armed!(
        crate::faults::FaultPoint::BridgeThreadSpawn,
        io::Error::new(
            io::ErrorKind::OutOfMemory,
            format!("starting {name}: a fault-injection test armed BridgeThreadSpawn"),
        )
    );
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(f)
        .map(|_| ())
        .map_err(|e| io::Error::new(e.kind(), format!("starting {name}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reader that hands back scripted chunks and then blocks forever — the §7 G1 shape, where
    /// the read does not end just because there is nothing more to say.
    struct ScriptedReader {
        chunks: Vec<Vec<u8>>,
        at: usize,
        stop: Arc<AtomicBool>,
    }

    impl RawReader for ScriptedReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.at < self.chunks.len() {
                let chunk = &self.chunks[self.at];
                self.at += 1;
                buf[..chunk.len()].copy_from_slice(chunk);
                return Ok(chunk.len());
            }
            while !self.stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(0)
        }
    }

    #[derive(Default)]
    struct RecordingWriter(Mutex<Vec<u8>>);

    impl RawWriter for RecordingWriter {
        fn write_all(&self, bytes: &[u8]) -> io::Result<()> {
            lock(&self.0).extend_from_slice(bytes);
            Ok(())
        }
    }

    struct Harness {
        bridge: Bridge,
        writer: Arc<RecordingWriter>,
        stop: Arc<AtomicBool>,
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn harness(chunks: Vec<Vec<u8>>, answer_dsr: bool) -> Harness {
        let stop = Arc::new(AtomicBool::new(false));
        let writer = Arc::new(RecordingWriter::default());
        let reader = ScriptedReader {
            chunks,
            at: 0,
            stop: Arc::clone(&stop),
        };
        let bridge = Bridge::start(
            "test",
            Box::new(reader),
            Arc::clone(&writer) as Arc<dyn RawWriter>,
            TermSize::new(24, 80),
            64 * 1024,
            answer_dsr,
        )
        .unwrap();
        Harness {
            bridge,
            writer,
            stop,
        }
    }

    #[test]
    fn the_dsr_query_is_answered_from_the_daemons_own_write_path() {
        let h = harness(vec![DSR_QUERY.to_vec()], true);
        assert!(
            h.bridge.tap.wait_for(DSR_QUERY, Duration::from_secs(5)),
            "the query never reached the tap"
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while lock(&h.writer.0).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            *lock(&h.writer.0),
            DSR_REPLY.to_vec(),
            "spike 2.2 §1: without this exact reply the shell emits 20 bytes and hangs forever"
        );
        assert_eq!(h.bridge.tap.dsr_answered(), 1);
        // The discrimination has to come from the HEALTHY path. `dsr_dropped() > 0` in the wedged
        // test cannot tell "counted the drops" from "counted everything": there, every reply is
        // dropped, so drop-count and query-count coincide and an over-counting mutation passes.
        // Here nothing is dropped, so a counter that fires on the success path shows up as 1.
        assert_eq!(
            h.bridge.tap.dsr_dropped(),
            0,
            "a successfully queued reply was counted as dropped"
        );
    }

    #[test]
    fn a_query_split_across_two_reads_is_still_answered() {
        // The intermittent-hang case: `ESC[6n` straddling a chunk boundary. A scanner without
        // the carry buffer passes every single-chunk test and fails only under real chunking.
        let h = harness(vec![b"\x1b[".to_vec(), b"6n".to_vec()], true);
        let deadline = Instant::now() + Duration::from_secs(5);
        while lock(&h.writer.0).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*lock(&h.writer.0), DSR_REPLY.to_vec());
    }

    #[test]
    fn suppressing_the_reply_leaves_the_query_unanswered() {
        // The control for the two tests above: with the knob off, nothing is written. Without
        // this, a reply produced by something *other* than the responder would go unnoticed.
        let h = harness(vec![DSR_QUERY.to_vec()], false);
        assert!(h.bridge.tap.wait_for(DSR_QUERY, Duration::from_secs(5)));
        std::thread::sleep(Duration::from_millis(200));
        assert!(lock(&h.writer.0).is_empty(), "something answered anyway");
        assert_eq!(h.bridge.tap.dsr_answered(), 0);
    }

    #[test]
    fn a_resize_marker_lands_in_the_stream_in_order() {
        let h = harness(vec![b"before".to_vec()], false);
        let events = h.bridge.subscribe();
        assert!(h.bridge.tap.wait_for(b"before", Duration::from_secs(5)));

        let applied = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&applied);
        let epoch = h
            .bridge
            .publisher
            .resize_under_lock(TermSize::new(30, 100), move |size| {
                assert_eq!(size, TermSize::new(30, 100));
                flag.store(true, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        assert_eq!(epoch, 1);
        assert!(applied.load(Ordering::SeqCst), "the PTY side never ran");
        assert_eq!(h.bridge.publisher.size(), TermSize::new(30, 100));

        // The marker is in the stream, after any output that was published before the resize and
        // before any published after it. Asserting it is *first* would be asserting something
        // else: the subscriber above was attached before "before" had been fanned out.
        let mut seen_after_marker = Vec::new();
        let mut marker = None;
        while let Ok(event) = events.recv_timeout(Duration::from_millis(250)) {
            match event {
                PtyEvent::Resized { epoch, size } => marker = Some((epoch, size)),
                PtyEvent::Output(bytes) if marker.is_some() => seen_after_marker.push(bytes),
                PtyEvent::Output(_) => {}
            }
        }
        assert_eq!(marker, Some((1, TermSize::new(30, 100))));
        assert!(
            seen_after_marker.is_empty(),
            "output published before the resize was delivered after its marker"
        );
    }

    #[test]
    fn a_failing_pty_resize_moves_neither_side() {
        let h = harness(vec![], false);
        let before = h.bridge.publisher.size();
        let err = h
            .bridge
            .publisher
            .resize_under_lock(TermSize::new(30, 100), |_| {
                Err(io::Error::other("ResizePseudoConsole said no"))
            })
            .unwrap_err();
        assert!(err.to_string().contains("said no"));
        assert_eq!(
            h.bridge.publisher.size(),
            before,
            "the record moved without the pseudoconsole — the exact split the seam forbids"
        );
        assert_eq!(h.bridge.publisher.epoch(), 0);
    }

    #[test]
    fn degenerate_sizes_are_clamped_before_they_reach_the_pty() {
        let h = harness(vec![], false);
        let seen = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&seen);
        h.bridge
            .publisher
            .resize_under_lock(TermSize { rows: 0, cols: 0 }, move |size| {
                *lock(&sink) = Some(size);
                Ok(())
            })
            .unwrap();
        // §7 G5: ConPTY returns Ok(()) for 0x0, so this is the only place it can be caught.
        assert_eq!(*lock(&seen), Some(TermSize::new(1, 1)));
        assert_eq!(h.bridge.publisher.size(), TermSize::new(1, 1));
    }

    #[test]
    fn subscribers_copy_the_stream_rather_than_stealing_from_it() {
        // §7 G3: a second *PTY* reader steals bytes. The fan-out must not have that shape, or
        // watching a session would corrupt it.
        let h = harness(vec![b"shared".to_vec()], false);
        let a = h.bridge.subscribe();
        let b = h.bridge.subscribe();
        h.bridge
            .publisher
            .resize_under_lock(TermSize::new(10, 10), |_| Ok(()))
            .unwrap();
        for stream in [&a, &b] {
            match stream.recv_timeout(Duration::from_secs(5)).unwrap() {
                PtyEvent::Resized { epoch, .. } => assert_eq!(epoch, 1),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(a.lagged(), 0);
        assert_eq!(b.lagged(), 0);
    }

    #[test]
    fn a_subscriber_that_never_reads_is_dropped_from_with_a_count_not_stalled_over() {
        let h = harness(vec![], false);
        let slow = h.bridge.subscribe();
        for _ in 0..(CHANNEL_DEPTH + 20) {
            h.bridge
                .publisher
                .resize_under_lock(TermSize::new(10, 10), |_| Ok(()))
                .unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while slow.lagged() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            slow.lagged() > 0,
            "a subscriber that fell behind must learn its view has a hole in it"
        );
    }

    #[test]
    fn the_tap_counts_what_it_drops() {
        let stop = Arc::new(AtomicBool::new(false));
        let writer = Arc::new(RecordingWriter::default());
        let reader = ScriptedReader {
            chunks: vec![vec![b'a'; 100], vec![b'b'; 100]],
            at: 0,
            stop: Arc::clone(&stop),
        };
        let bridge = Bridge::start(
            "drop",
            Box::new(reader),
            Arc::clone(&writer) as Arc<dyn RawWriter>,
            TermSize::new(24, 80),
            150,
            false,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while bridge.tap.dropped_bytes() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        stop.store(true, Ordering::Relaxed);
        assert_eq!(bridge.tap.dropped_bytes(), 50);
        assert_eq!(bridge.tap.snapshot().len(), 150);
    }

    #[test]
    fn a_needle_straddling_the_taps_internal_slices_is_found() {
        // `VecDeque` wraps once it has dropped from the front, so the search has to join. This
        // arranges a match that spans the wrap point.
        let tap = OutputTap::new(8);
        tap.append(b"xxxxxxxx");
        tap.append(b"HELLO");
        assert!(tap.wait_for(b"xxxHELLO", Duration::from_millis(50)));
        assert_eq!(tap.dropped_bytes(), 5);
    }

    /// A writer that blocks forever, exactly like `WriteFile` into the input pipe of a console
    /// host that has stopped draining it — a wedged host, or a child that never reads its input
    /// while a client keeps typing.
    struct WedgedWriter(Arc<AtomicBool>);

    impl RawWriter for WedgedWriter {
        fn write_all(&self, _bytes: &[u8]) -> io::Result<()> {
            while !self.0.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        }
    }

    /// **Regression test for the teardown deadlock.** Shape taken from the audit's reproduction.
    ///
    /// The chain it guards, which was real and measured: the writer thread parks in `WriteFile`;
    /// the 256-deep write channel fills; the next `Bridge::write` parks in `send` *while holding
    /// the `writes` mutex*; `Bridge::shutdown` blocks on that mutex; and because
    /// `registry::teardown` calls `request_stop` before `force_kill`, the kill that would have
    /// rescued the session is never reached — `stop` hangs the client's thread and `drain_all`
    /// hangs daemon shutdown.
    ///
    /// Deterministic, and does not touch a real PTY: the writer is a fake that blocks until the
    /// test releases it, and the channel depth is a constant.
    #[test]
    fn shutdown_returns_while_the_writer_is_wedged_and_the_write_queue_is_full() {
        let unwedge = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let reader = ScriptedReader {
            chunks: vec![],
            at: 0,
            stop: Arc::clone(&stop),
        };
        let bridge = Arc::new(
            Bridge::start(
                "wedged",
                Box::new(reader),
                Arc::new(WedgedWriter(Arc::clone(&unwedge))) as Arc<dyn RawWriter>,
                TermSize::new(24, 80),
                64 * 1024,
                false,
            )
            .unwrap(),
        );

        // Fill the queue until a write is refused. Two things about the shape of this:
        //
        // Writing exactly `1 + CHANNEL_DEPTH` would be racy — whether the wedged writer thread has
        // taken its one item off the queue yet decides between 256 and 257 accepted, and an
        // earlier version failed its own control on exactly that. Looping to the refusal is the
        // deterministic form.
        //
        // And the loop runs **on its own thread against a deadline**, because the iteration count
        // is not a bound on anything that matters here. Under a genuine F1 regression
        // `bridge.write` blocks *inside a single call*, so a loop capped at 258 iterations still
        // never returns — the test would detect the regression by hanging the suite rather than
        // by failing, which is how this leg already lost two runs and leaked a `cmd.exe`. A
        // deadline turns that back into an assertion.
        let filler = Arc::clone(&bridge);
        let (filled_tx, filled_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut accepted = 0usize;
            for _ in 0..(2 + CHANNEL_DEPTH) {
                match filler.write(WriteOrigin::User, b"x") {
                    Ok(()) => accepted += 1,
                    Err(e) => {
                        let _ = filled_tx.send((accepted, Some(e.kind())));
                        return;
                    }
                }
            }
            let _ = filled_tx.send((accepted, None));
        });
        let filled = filled_rx.recv_timeout(Duration::from_secs(5));

        // Release the fakes before asserting, so a failure cannot leave the binary with threads
        // parked in a writer that never returns.
        if filled.is_err() {
            unwedge.store(true, Ordering::Relaxed);
            stop.store(true, Ordering::Relaxed);
        }
        let (accepted, refused) = filled.expect(
            "the fill loop never came back: `Bridge::write` is parking inside a single call \
             instead of refusing, which is the F1 deadlock. Failing here rather than hanging is \
             the point of the deadline",
        );

        // POSITIVE CONTROL: the queue really did fill, and at the depth claimed — otherwise
        // everything below would pass without the state under test ever existing.
        let refused = refused.expect("no write was ever refused, so the queue never filled");
        assert!(
            accepted >= CHANNEL_DEPTH,
            "only {accepted} writes were accepted before a refusal; the queue is not \
             {CHANNEL_DEPTH} deep and this test is not in the state it claims"
        );
        // Refused rather than parked. A blocking send here is the defect.
        assert_eq!(refused, io::ErrorKind::WouldBlock, "{refused:?}");

        // And a concurrent writer that races teardown must not be able to wedge it either.
        let racer = Arc::clone(&bridge);
        std::thread::spawn(move || {
            let _ = racer.write(WriteOrigin::User, b"z");
        });
        std::thread::sleep(Duration::from_millis(100));

        // The teardown path: `PtyControl::request_stop` -> `terminal.shutdown()`.
        let tearing = Arc::clone(&bridge);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            tearing.shutdown();
            let _ = tx.send(());
        });
        let returned = rx.recv_timeout(Duration::from_secs(3)).is_ok();

        // Release the fakes first, whatever the assertion does, so a failure cannot leave the
        // test binary with threads parked in a fake that never returns.
        unwedge.store(true, Ordering::Relaxed);
        stop.store(true, Ordering::Relaxed);

        assert!(
            returned,
            "Bridge::shutdown blocked behind a write parked on a full channel. teardown calls \
             request_stop BEFORE force_kill, so this hangs `stop` and `drain_all` outright"
        );
    }

    /// The consumer must never block either — it is the only thing keeping the publisher lock
    /// short-lived, and a blocking DSR reply into a full write queue is the way it stops being.
    #[test]
    fn a_dsr_reply_that_cannot_be_queued_is_dropped_and_counted_not_waited_on() {
        let unwedge = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        // The reader hands over one `ESC[6n` per chunk; the writer is wedged, so the write queue
        // fills and the replies cannot be queued.
        let reader = ScriptedReader {
            chunks: vec![DSR_QUERY.to_vec(); 8],
            at: 0,
            stop: Arc::clone(&stop),
        };
        let bridge = Bridge::start(
            "dsrfull",
            Box::new(reader),
            Arc::new(WedgedWriter(Arc::clone(&unwedge))) as Arc<dyn RawWriter>,
            TermSize::new(24, 80),
            64 * 1024,
            true,
        )
        .unwrap();
        for _ in 0..(1 + CHANNEL_DEPTH) {
            let _ = bridge.write(WriteOrigin::User, b"x");
        }

        // The consumer keeps draining the event stream even though it cannot send its replies —
        // which is the property under test. If it blocked, the tap would stall short of 8.
        let deadline = Instant::now() + Duration::from_secs(5);
        while bridge.tap.snapshot().len() < DSR_QUERY.len() * 8 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let drained = bridge.tap.snapshot().len();
        let dropped = bridge.tap.dsr_dropped();

        // A resize must still be able to take the publisher lock, because the reader is not
        // parked in `publish_output` holding it.
        let resized = bridge
            .publisher
            .resize_under_lock(TermSize::new(30, 100), |_| Ok(()))
            .is_ok();

        unwedge.store(true, Ordering::Relaxed);
        stop.store(true, Ordering::Relaxed);

        assert_eq!(
            drained,
            DSR_QUERY.len() * 8,
            "the consumer stopped draining, so it blocked on a reply it could not send"
        );
        assert!(dropped > 0, "no reply was dropped, so the queue never filled");
        assert!(resized, "resize could not take the publisher lock");
    }

    /// The second lock, tested on its own.
    ///
    /// Fixing the `writes` mutex is not enough: a send into a full events channel blocks *while
    /// holding the publisher lock*, and a `close()` that needed that lock would queue behind it —
    /// on the same teardown path, with the same consequence. `close()` therefore takes no lock at
    /// all, and this holds the lock artificially to prove it.
    #[test]
    fn closing_the_publisher_does_not_wait_for_a_thread_holding_the_sequencer() {
        let h = harness(vec![], false);
        let publisher = Arc::clone(&h.bridge.publisher);

        // Park a thread inside `resize_under_lock`, holding `seq`, until released.
        let release = Arc::new(AtomicBool::new(false));
        let held = Arc::new(AtomicBool::new(false));
        let (holder, flag, entered) = (
            Arc::clone(&publisher),
            Arc::clone(&release),
            Arc::clone(&held),
        );
        std::thread::spawn(move || {
            let _ = holder.resize_under_lock(TermSize::new(10, 10), move |_| {
                entered.store(true, Ordering::SeqCst);
                while !flag.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            });
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !held.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        // POSITIVE CONTROL: the lock really is held, so a `close` that took it would block.
        assert!(held.load(Ordering::SeqCst), "the holder never entered the lock");
        assert!(
            publisher.seq.try_lock().is_err(),
            "the sequencer is not actually locked, so this proves nothing"
        );

        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            publisher.close();
            let _ = tx.send(());
        });
        let returned = rx.recv_timeout(Duration::from_secs(3)).is_ok();
        release.store(true, Ordering::SeqCst);

        assert!(
            returned,
            "Publisher::close blocked behind the sequencer lock; teardown reaches it through \
             Bridge::shutdown before force_kill, so this hangs the same way the writes mutex did"
        );
    }

    /// **The consumer must actually exit after shutdown, or every torn-down session leaks.**
    ///
    /// Adopted from the audit's counterfactual, which is the shape that catches this: it fails at
    /// the commit that made `Publisher::close` a lock-free atomic and passes either side of it.
    /// Making `close` lock-free was necessary (it is on the teardown path and must not queue
    /// behind a blocking send), but it left the events sender alive in the `Sequencer` forever, so
    /// the consumer parked in `recv()` and never came back — taking the writer thread, the input
    /// pipe handle and cooperative stop with it, permanently, per session.
    ///
    /// `tap.is_closed()` is the observable because the consumer is the only thing that sets it,
    /// and it sets it only when its loop has ended. A leaked consumer cannot fake this.
    #[test]
    fn the_consumer_exits_after_shutdown_so_a_torn_down_session_leaks_no_threads() {
        struct EofReader;
        impl RawReader for EofReader {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Ok(0)
            }
        }
        #[derive(Default)]
        struct SinkWriter;
        impl RawWriter for SinkWriter {
            fn write_all(&self, _bytes: &[u8]) -> io::Result<()> {
                Ok(())
            }
        }

        let bridge = Bridge::start(
            "leakcheck",
            Box::new(EofReader),
            Arc::new(SinkWriter) as Arc<dyn RawWriter>,
            TermSize::new(24, 80),
            1024,
            false,
        )
        .unwrap();
        // POSITIVE CONTROL: the consumer is running, so the `is_closed` below is reporting an
        // exit rather than a consumer that never started.
        assert!(!bridge.tap.is_closed(), "the consumer never started");

        bridge.shutdown();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !bridge.tap.is_closed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            bridge.tap.is_closed(),
            "the consumer never exited after shutdown; it is parked in recv() forever, and the \
             writer thread and input handle are parked behind it"
        );
    }

    #[test]
    fn writing_after_shutdown_is_an_error_not_a_silent_success() {
        let h = harness(vec![], false);
        h.bridge.write(WriteOrigin::User, b"a").unwrap();
        h.bridge.shutdown();
        let err = h.bridge.write(WriteOrigin::User, b"b").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }
    struct StartupReader {
        remaining: usize,
        reads: Arc<AtomicU64>,
        closed: Arc<AtomicBool>,
    }

    impl RawReader for StartupReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if self.remaining == 0 {
                return Ok(0);
            }
            self.remaining -= 1;
            buffer[..8].copy_from_slice(b"startup\n");
            Ok(8)
        }
        fn close(&mut self) {
            self.closed.store(true, Ordering::SeqCst);
        }
    }

    fn deferred_startup(chunks: usize) -> (Bridge, Arc<AtomicU64>, Arc<AtomicBool>) {
        let reads = Arc::new(AtomicU64::new(0));
        let closed = Arc::new(AtomicBool::new(false));
        let bridge = Bridge::start_deferred(
            "startup",
            Box::new(StartupReader {
                remaining: chunks,
                reads: Arc::clone(&reads),
                closed: Arc::clone(&closed),
            }),
            Arc::new(RecordingWriter::default()),
            TermSize::new(24, 80),
            (CHANNEL_DEPTH + 20) * 8,
            false,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !bridge.read_start.entered.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            bridge.read_start.entered.load(Ordering::SeqCst),
            "reader never entered the startup gate"
        );
        (bridge, reads, closed)
    }

    #[test]
    fn deferred_startup_keeps_size_and_subscribe_responsive_before_a_large_burst() {
        let chunks = CHANNEL_DEPTH + 20;
        let (bridge, reads, closed) = deferred_startup(chunks);
        let bridge = Arc::new(bridge);
        let attach = Arc::clone(&bridge);
        let (ready_tx, ready_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let stream = attach.subscribe();
            let size = attach.publisher.size();
            ready_tx.send(size).unwrap();
            let mut output = Vec::new();
            while output.len() < chunks * 8 {
                if let PtyEvent::Output(bytes) =
                    stream.recv_timeout(Duration::from_secs(2)).unwrap()
                {
                    output.extend_from_slice(&bytes);
                }
            }
            output
        });
        let responsive = ready_rx.recv_timeout(Duration::from_millis(250));
        let before = reads.load(Ordering::SeqCst);
        bridge.activate_output();
        bridge.activate_output();
        let output = worker.join();
        bridge.shutdown();
        assert_eq!(
            before, 0,
            "deferred reader consumed startup before subscriptions attached"
        );
        assert_eq!(
            responsive.unwrap(),
            TermSize::new(24, 80),
            "size query blocked before activation"
        );
        let output = output.unwrap();
        assert_eq!(
            output,
            b"startup\n".repeat(chunks),
            "startup was duplicated, dropped or reordered"
        );
        assert_eq!(reads.load(Ordering::SeqCst), chunks as u64 + 1);
        assert!(closed.load(Ordering::SeqCst));
        assert_eq!(bridge.tap.dropped_bytes(), 0);
    }

    #[test]
    fn shutdown_cancels_a_deferred_reader_while_the_sequencer_is_locked() {
        let (bridge, reads, closed) = deferred_startup(CHANNEL_DEPTH + 20);
        let publisher = Arc::clone(&bridge.publisher);
        let (held_tx, held_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let holder = std::thread::spawn(move || {
            let _guard = lock(&publisher.seq);
            held_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        held_rx.recv().unwrap();
        assert!(bridge.publisher.seq.try_lock().is_err());
        bridge.shutdown();
        let deadline = Instant::now() + Duration::from_millis(250);
        while !closed.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        let cancelled = closed.load(Ordering::SeqCst);
        release_tx.send(()).unwrap();
        holder.join().unwrap();
        // Rescue a broken cancellation mutant before asserting, so its reader cannot leak.
        bridge.activate_output();
        assert!(
            cancelled,
            "shutdown did not wake and close the deferred reader"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn dropping_a_deferred_bridge_closes_its_reader_without_activation() {
        let (bridge, reads, closed) = deferred_startup(1);
        let tap = Arc::clone(&bridge.tap);
        let gate = Arc::clone(&bridge.read_start);
        let publisher = Arc::clone(&bridge.publisher);
        drop(bridge);
        let deadline = Instant::now() + Duration::from_millis(250);
        while (!closed.load(Ordering::SeqCst) || !tap.is_closed()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        let cancelled = closed.load(Ordering::SeqCst) && tap.is_closed();
        // A mutation deleting Drop is rescued explicitly after the observation.
        publisher.close();
        gate.cancel();
        assert!(
            cancelled,
            "dropping a deferred bridge left startup threads alive"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 0);
    }
}
