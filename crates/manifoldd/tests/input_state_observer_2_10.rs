//! The `StateObserver` seam — task 2.10, and the three conditions the orchestrator attached to it.
//!
//! The hook lets task 2.10 emit an event on the **same pump turn** that applies the causing signal,
//! with no timed wait between the two. That is what makes `GetEvents` a notification rather than a
//! poll. It also puts arbitrary code on the thread whose liveness every verdict in
//! [`manifoldd::input_state`] depends on, and this file is where that cost is measured rather than
//! argued:
//!
//! 1. [`a_stalled_observer_surfaces_as_capture_stale`] — a slow observer degrades **loudly**.
//! 2. [`a_panicking_observer_surfaces_as_capture_stale`] — so does a panicking one.
//! 3. [`an_observer_may_read_the_report_it_was_notified_about`] — the no-lock-held invariant, pinned
//!    under a watchdog because its violation is a **hang**, not a failed assertion.
//!
//! The third one is the reason this file exists at all. "I checked the guard is released before the
//! arm ends" is exactly the kind of claim that is true when written and false after the next edit,
//! and its failure mode is a deadlocked daemon rather than a red test. `docs/agent-workflow.md` §6
//! names the shape: **a mutation whose failure mode is a HANG produces neither colour**, so the
//! bound has to be set deliberately and a timeout read as an aborted run.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use manifoldd::input_state::{
    EventSource, InputState, Liveness, StateObserver, Turn, HEARTBEAT_MAX_AGE, HEARTBEAT_POLL,
};
use manifoldd::spawn::pty::bridge::{Bridge, RawReader, RawWriter};
use manifoldd::spawn::pty::PtyEvent;
use manifoldd::vt_grid::VtGrid;
use protocol::daemon_msg::TermSize;

const SIZE: TermSize = TermSize {
    rows: 24,
    cols: 80,
};
const SCROLLBACK: usize = 64;
const SETTLE: Duration = Duration::from_secs(5);

// -------------------------------------------------------------------------------------------
// Fixture
// -------------------------------------------------------------------------------------------

/// Plays a script, then keeps the session alive with `Timeout` so the idle arm keeps turning.
struct Scripted {
    events: Mutex<VecDeque<PtyEvent>>,
    drained: Arc<AtomicBool>,
}

impl EventSource for Scripted {
    fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError> {
        match self.events.lock().expect("script lock").pop_front() {
            Some(event) => Ok(event),
            None => {
                self.drained.store(true, Ordering::SeqCst);
                std::thread::sleep(timeout);
                Err(RecvTimeoutError::Timeout)
            }
        }
    }

    fn lagged(&self) -> u64 {
        0
    }
}

struct ParkedReader {
    chunks: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
}

impl RawReader for ParkedReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(0);
            }
            match self.chunks.recv_timeout(Duration::from_millis(5)) {
                Ok(chunk) => {
                    assert!(chunk.len() <= buf.len(), "oversized chunk");
                    buf[..chunk.len()].copy_from_slice(&chunk);
                    return Ok(chunk.len());
                }
                Err(_) => continue,
            }
        }
    }
}

#[derive(Default)]
struct SinkWriter(Mutex<Vec<u8>>);

impl RawWriter for SinkWriter {
    fn write_all(&self, bytes: &[u8]) -> io::Result<()> {
        self.0.lock().expect("sink lock").extend_from_slice(bytes);
        Ok(())
    }
}

struct Fixture {
    bridge: Bridge,
    stop: Arc<AtomicBool>,
    _feed: mpsc::Sender<Vec<u8>>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (feed, chunks) = mpsc::channel();
        let bridge = Bridge::start(
            name,
            Box::new(ParkedReader {
                chunks,
                stop: Arc::clone(&stop),
            }),
            Arc::new(SinkWriter::default()) as Arc<dyn RawWriter>,
            SIZE,
            64 * 1024,
            false,
        )
        .expect("starting the bridge");
        Fixture {
            bridge,
            stop,
            _feed: feed,
        }
    }

    fn attach(&self, script: Vec<PtyEvent>) -> (Arc<InputState>, Arc<AtomicBool>) {
        let grid = VtGrid::attach(self.bridge.subscribe(), SIZE, SCROLLBACK).expect("grid");
        let drained = Arc::new(AtomicBool::new(false));
        let source = Scripted {
            events: Mutex::new(script.into()),
            drained: Arc::clone(&drained),
        };
        let monitor = InputState::from_parts(Box::new(source), grid, Box::new(|| true))
            .expect("attaching the assembly");
        (Arc::new(monitor), drained)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while started.elapsed() < SETTLE {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out after {SETTLE:?} waiting for: {what}");
}

fn output(bytes: &[u8]) -> PtyEvent {
    PtyEvent::Output(bytes.into())
}

// -------------------------------------------------------------------------------------------
// 0. The hook works at all — the positive control the three below need
// -------------------------------------------------------------------------------------------

/// A counting observer, so every test below can assert a **read number** rather than an absence.
#[derive(Default)]
struct Counting {
    applied: AtomicU64,
    idle: AtomicU64,
    output_bytes: AtomicU64,
}

impl StateObserver for Counting {
    fn on_turn(&self, turn: Turn) {
        match turn {
            Turn::Applied { event } => {
                self.applied.fetch_add(1, Ordering::SeqCst);
                // A resize carries no payload, so it contributes nothing — the terminal talking is
                // not the session talking.
                let bytes = match &event {
                    PtyEvent::Output(payload) => payload.len(),
                    PtyEvent::Resized { .. } => 0,
                };
                self.output_bytes.fetch_add(bytes as u64, Ordering::SeqCst);
            }
            Turn::Idle => {
                self.idle.fetch_add(1, Ordering::SeqCst);
            }
            Turn::Disconnected | Turn::Stopped => {}
        }
    }
}

/// The observer is called on both arms, with the right payload.
///
/// Without this, all three hazard tests below would be satisfied by a hook that is never called at
/// all — a dead hook also produces a stale heartbeat of exactly zero observers.
#[test]
fn the_observer_is_told_about_applied_events_and_idle_turns() {
    let fixture = Fixture::new("observer-2-10-basic");
    let (monitor, drained) = fixture.attach(vec![output(b"hello"), output(b"worldly")]);
    let seen = Arc::new(Counting::default());
    assert!(
        monitor.set_observer(Arc::clone(&seen) as Arc<dyn StateObserver>),
        "the first set_observer must succeed"
    );

    wait_until("both applied events", || {
        seen.applied.load(Ordering::SeqCst) >= 2
    });
    wait_until("the script to run out", || drained.load(Ordering::SeqCst));
    wait_until("at least two idle turns", || {
        seen.idle.load(Ordering::SeqCst) >= 2
    });

    assert_eq!(
        seen.output_bytes.load(Ordering::SeqCst),
        12,
        "the applied-turn payload size is wrong (5 + 7 bytes)"
    );
    // One observer only: a second must be refused rather than silently replacing the first.
    assert!(
        !monitor.set_observer(Arc::new(Counting::default()) as Arc<dyn StateObserver>),
        "a second observer was accepted, so events would be double-counted"
    );
}

// -------------------------------------------------------------------------------------------
// 1 and 2. Both hazards degrade LOUDLY
// -------------------------------------------------------------------------------------------

/// An observer that blocks the pump longer than [`HEARTBEAT_MAX_AGE`].
struct Stalling {
    entered: Arc<AtomicU64>,
    release: Arc<AtomicBool>,
}

impl StateObserver for Stalling {
    fn on_turn(&self, _turn: Turn) {
        self.entered.fetch_add(1, Ordering::SeqCst);
        // Deliberately violates the contract, which is the point: the cost of violating it must be
        // an observable, named state rather than a silent wrong answer.
        while !self.release.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// **Hazard 1, measured rather than argued: a stalled observer reports
/// [`Liveness::CaptureStale`].**
///
/// This is the cost of the hook, stated honestly. An observer that ignores its non-blocking
/// contract stops the heartbeat, and the module then refuses every verdict — which is the *correct*
/// degradation: the pump genuinely is not observing the session while it is stuck in the observer.
/// What matters is that it is a **named variant carrying read numbers**, not a silence, so a client
/// can tell it from a quiet session.
///
/// The liveness assertion is preceded by a positive one from a different mechanism — `entered`,
/// incremented by the *observer*, proving the pump really did reach it — so a `CaptureStale` here
/// cannot be a pump that died before ever calling the hook.
#[test]
fn a_stalled_observer_surfaces_as_capture_stale() {
    let fixture = Fixture::new("observer-2-10-stall");
    let (monitor, _) = fixture.attach(vec![output(b"x")]);
    let entered = Arc::new(AtomicU64::new(0));
    let release = Arc::new(AtomicBool::new(false));
    monitor.set_observer(Arc::new(Stalling {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    }) as Arc<dyn StateObserver>);

    // Positive first: the pump reached the observer.
    wait_until("the pump to enter the stalling observer", || {
        entered.load(Ordering::SeqCst) >= 1
    });
    // Now let the heartbeat go stale. HEARTBEAT_MAX_AGE is three polls; wait comfortably past it.
    std::thread::sleep(HEARTBEAT_MAX_AGE + 2 * HEARTBEAT_POLL);

    let liveness = monitor.liveness();
    assert!(
        matches!(liveness, Liveness::CaptureStale { .. }),
        "a stalled observer must surface as CaptureStale, not as a quiet session; got {liveness:?}"
    );
    assert!(
        !monitor.liveness().permits_verdict(),
        "a stale capture path must refuse to license a verdict"
    );

    // Release it so the fixture tears down without wedging the pump join.
    release.store(true, Ordering::SeqCst);
    wait_until("the pump to recover once released", || {
        monitor.liveness().permits_verdict()
    });
}

/// An observer that panics on its first call.
struct Panicking {
    entered: Arc<AtomicU64>,
}

impl StateObserver for Panicking {
    fn on_turn(&self, _turn: Turn) {
        self.entered.fetch_add(1, Ordering::SeqCst);
        panic!("deliberate observer panic — this test asserts it degrades loudly");
    }
}

/// **Hazard 2: a panicking observer also reports [`Liveness::CaptureStale`], not silence.**
///
/// The panic unwinds the pump thread, so no further heartbeat is written. The important half is
/// that this is **indistinguishable to the client from any other dead pump, and therefore
/// reported** — an observer that could kill the pump *quietly* would be the silent degradation this
/// whole layer refuses.
///
/// Note the expected stderr noise: the panic message is printed by the panic handler on the pump
/// thread. That is expected output, not a failing test.
#[test]
fn a_panicking_observer_surfaces_as_capture_stale() {
    let fixture = Fixture::new("observer-2-10-panic");
    let (monitor, _) = fixture.attach(vec![output(b"x")]);
    let entered = Arc::new(AtomicU64::new(0));
    monitor.set_observer(Arc::new(Panicking {
        entered: Arc::clone(&entered),
    }) as Arc<dyn StateObserver>);

    wait_until("the pump to enter the panicking observer", || {
        entered.load(Ordering::SeqCst) >= 1
    });
    std::thread::sleep(HEARTBEAT_MAX_AGE + 2 * HEARTBEAT_POLL);

    let liveness = monitor.liveness();
    assert!(
        matches!(liveness, Liveness::CaptureStale { .. }),
        "a panicking observer must surface as CaptureStale; got {liveness:?}"
    );
    // And the module must not claim the pump exited cleanly: `pump_exited` is set on the pump's
    // normal way out, which an unwind skips. So "the thread finished" stays FALSE, correctly.
    assert!(
        !monitor.observed().pump_exited,
        "a panicked pump must not report a clean exit — that is the positive no-leak signal and it \
         would be a lie here"
    );
    // The report must degrade rather than serve a verdict off a dead instrument.
    //
    // **Asserted on the BASIS, not on the confidence, and a bite-check is why.** Mutation o6
    // disabled `report()`'s liveness gate outright (`if !liveness.permits_verdict()` -> `if false`)
    // and an earlier version of this test — which asserted only
    // `confidence == Insufficient` — stayed GREEN. It passed for the wrong reason: with the gate
    // gone, `classify` still ran and still returned `Insufficient`, because the evidence had not
    // settled either. Two different mechanisms, one observable, which is exactly the
    // `agent-workflow.md` §7 sibling shape.
    //
    // `Basis::CapturePathNotProven` is produced by the liveness gate and by nothing else, so it
    // distinguishes them. `parking: None` is the second half: the gate deliberately refuses to
    // report a parking read taken from a screen it has just declined to vouch for.
    let report = monitor.report();
    assert_eq!(
        report.basis,
        manifoldd::input_state::Basis::CapturePathNotProven,
        "a dead pump did not refuse at the liveness gate — it read a verdict off the screen \
         instead: {report:?}"
    );
    assert_eq!(
        report.confidence,
        manifoldd::input_state::Confidence::Insufficient,
        "a dead pump served a verdict with real confidence: {report:?}"
    );
    assert!(
        report.parking.is_none(),
        "a refused report carried a parking read taken from a screen it would not vouch for: \
         {report:?}"
    );
}

// -------------------------------------------------------------------------------------------
// 3. The no-lock-held invariant, pinned under a watchdog
// -------------------------------------------------------------------------------------------

/// Calls straight back into [`InputState::report`] from inside `on_turn`.
///
/// `report()` takes both of the locks the pump uses. Rust's `Mutex` is **not** reentrant, so if the
/// pump ever calls the observer while holding either one, this deadlocks — the pump thread blocks
/// forever on a lock it already owns.
struct Reentrant {
    /// `Weak`, so the observer cannot keep the `InputState` — and its pump thread — alive. Same
    /// reasoning as the registry's `ChildProbe`, which is a `Weak<Session>` for the same reason.
    monitor: Mutex<Weak<InputState>>,
    completed: Arc<AtomicU64>,
}

impl StateObserver for Reentrant {
    fn on_turn(&self, _turn: Turn) {
        let weak = self.monitor.lock().expect("weak lock").clone();
        if let Some(monitor) = weak.upgrade() {
            // The whole point: read back through the public surface, from inside the notification,
            // on the pump's thread. If a lock were held this never returns.
            let _ = monitor.report();
            let _ = monitor.observed();
            self.completed.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// **The invariant: the observer is called with NO lock held, so it may read back.**
///
/// This test's failure mode is a **hang**, not a red assertion — `docs/agent-workflow.md` §6's
/// "neither colour" case. So the bound is set deliberately and a timeout is read as a failure
/// rather than waited out: `wait_until` panics after [`SETTLE`], which turns the hang into a named
/// test failure.
///
/// It asserts a **read number** (`completed`), incremented only after `report()` actually returned.
/// A deadlock leaves it at zero, and zero is what `wait_until` reports on.
#[test]
fn an_observer_may_read_the_report_it_was_notified_about() {
    let fixture = Fixture::new("observer-2-10-reentrant");
    let (monitor, drained) = fixture.attach(vec![output(b"one"), output(b"two")]);
    let completed = Arc::new(AtomicU64::new(0));
    monitor.set_observer(Arc::new(Reentrant {
        monitor: Mutex::new(Arc::downgrade(&monitor)),
        completed: Arc::clone(&completed),
    }) as Arc<dyn StateObserver>);

    // Both applied turns AND idle turns must complete a reentrant read: the guard is released on
    // every arm, or on none of them, and checking only one arm is how the other rots.
    wait_until(
        "reentrant reads to complete from inside on_turn (a hang here IS the failure)",
        || completed.load(Ordering::SeqCst) >= 2,
    );
    wait_until("the script to run out so idle turns begin", || {
        drained.load(Ordering::SeqCst)
    });
    let after_script = completed.load(Ordering::SeqCst);
    wait_until("reentrant reads to keep completing on the IDLE arm", || {
        completed.load(Ordering::SeqCst) >= after_script + 2
    });

    // The pump is still alive and still ticking, which is what proves the reads did not wedge it.
    assert!(
        monitor.liveness().permits_verdict(),
        "the pump stopped vouching for itself after reentrant reads: {:?}",
        monitor.liveness()
    );
}
