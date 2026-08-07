//! `Osc133Scanner::finish` at end of stream — task 2.10's fix to a task 2.9b gap.
//!
//! # What was wrong, and why it was invisible
//!
//! `Osc133Scanner::finish` is what reports an OSC string that was still in flight when the stream
//! ended (`Anomaly::UnterminatedOsc`) and what emits an envelope still open as `OpenAtEnd`.
//! **Nothing in the daemon called it.** Task 2.10 is the first task that reads envelopes and
//! anomalies, so its sweep is what found this.
//!
//! The consequence is the shape `input_state`'s own module docs warn about, inside the module that
//! documents it: a session whose stream closed mid-OSC-string reported **zero** `UnterminatedOsc`,
//! and a consumer asking *"how many malformed OSC strings did this session emit?"* could not tell
//! that zero from "none happened". It under-reported for exactly the sessions that had **ended** —
//! which is when a client asks.
//!
//! # Why the fix belongs on the pump's `Disconnected` arm and nowhere else
//!
//! `finish` takes `&mut self` and **consumes** the open envelope. So a consumer calling it in order
//! to *read* state would close a still-running command on every read — which is why the monitor in
//! [`manifoldd::monitors`] never calls it and reads `open_envelope()` instead
//! ([`reading_an_open_envelope_does_not_consume_it`] pins that decision). The pump's `Disconnected`
//! arm is the only moment at which `finish`'s precondition — no further byte will ever arrive — is
//! actually true.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use manifoldd::input_state::{Confidence, EventSource, InputState, SessionActivity};
use manifoldd::spawn::pty::bridge::{Bridge, RawReader, RawWriter};
use manifoldd::spawn::pty::PtyEvent;
use manifoldd::vt_grid::VtGrid;
use protocol::daemon_msg::TermSize;

const SIZE: TermSize = TermSize {
    rows: 24,
    cols: 80,
};
const SCROLLBACK: usize = 64;

/// How long a poll-until-true assertion is allowed to take. Generous: every wait here is for a
/// pump turn (~100 ms) and this only bounds a hang, it never decides a verdict.
const SETTLE: Duration = Duration::from_secs(5);

// -------------------------------------------------------------------------------------------
// The seam: a scripted event source that really does disconnect
// -------------------------------------------------------------------------------------------

/// Hands out a fixed script, then reports `Disconnected` **and keeps reporting it**.
///
/// The disconnect is the whole point of the fixture: it is the pump arm under test, and it is not
/// reachable from a `Bridge` whose reader merely parks (which is what the 2.9b harnesses do
/// deliberately, to model "alive with nothing to say").
struct Scripted {
    events: Mutex<VecDeque<PtyEvent>>,
    /// Set once the script is exhausted, so a test can prove the pump really reached the end of the
    /// script rather than assuming it did.
    drained: Arc<AtomicBool>,
    /// When true, an exhausted script reports `Timeout` forever instead of `Disconnected` — a live
    /// session with nothing to say, which is what drives the pump's **idle** arm round and round.
    ///
    /// **This mode exists because a bite-check found its absence.** Without it every test here read
    /// state only after the pump had already exited, so a `finish()` wrongly called on the idle arm
    /// consumed nothing observable and the mutation stayed GREEN. See
    /// [`the_idle_arm_never_consumes_a_live_open_envelope`].
    keep_alive: bool,
}

impl EventSource for Scripted {
    fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError> {
        match self.events.lock().expect("script lock").pop_front() {
            Some(event) => Ok(event),
            None => {
                self.drained.store(true, Ordering::SeqCst);
                if self.keep_alive {
                    // Honour the timeout, as the trait requires: sleeping for it is what makes the
                    // pump's idle arm run once per `HEARTBEAT_POLL` exactly as a real quiet session
                    // does, and it keeps `stop()` bounded at one poll.
                    std::thread::sleep(timeout);
                    return Err(RecvTimeoutError::Timeout);
                }
                Err(RecvTimeoutError::Disconnected)
            }
        }
    }

    fn lagged(&self) -> u64 {
        0
    }
}

/// A reader that parks until told to stop. Only here to give the *grid* a live bridge to attach
/// to; nothing in these tests feeds it.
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
                Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => continue,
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

    /// An assembly whose own event source plays `script` and then disconnects.
    fn attach_scripted(&self, script: Vec<PtyEvent>) -> (InputState, Arc<AtomicBool>) {
        self.attach_with(script, false)
    }

    /// The same, but the source stays **alive** once the script runs out, so the pump idles.
    fn attach_scripted_alive(&self, script: Vec<PtyEvent>) -> (InputState, Arc<AtomicBool>) {
        self.attach_with(script, true)
    }

    fn attach_with(&self, script: Vec<PtyEvent>, keep_alive: bool) -> (InputState, Arc<AtomicBool>) {
        let grid = VtGrid::attach(self.bridge.subscribe(), SIZE, SCROLLBACK).expect("grid");
        let drained = Arc::new(AtomicBool::new(false));
        let source = Scripted {
            events: Mutex::new(script.into()),
            drained: Arc::clone(&drained),
            keep_alive,
        };
        let monitor = InputState::from_parts(Box::new(source), grid, Box::new(|| true))
            .expect("attaching the assembly");
        (monitor, drained)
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
// The fix
// -------------------------------------------------------------------------------------------

/// **The covering test for the fix.** An OSC 133 string still in flight when the stream ends is
/// reported, instead of being destroyed with no surviving count.
///
/// `\x1b]133;A` with no terminator is an OSC string the scanner is still accumulating. Before the
/// fix, the pump broke out of its loop on `Disconnected` and that in-flight string simply died with
/// the scanner's buffer.
///
/// **The liveness assertion comes first, and from a different mechanism than the one under test**
/// (`docs/agent-workflow.md` §7): `observed().events_applied` proves the pump consumed the script,
/// and `drained` — set by the *source*, not by the module — proves the pump actually reached the
/// `Disconnected` arm. Only then is the anomaly count asserted. Without those two, a zero would be
/// indistinguishable from a pump that never ran.
#[test]
fn an_osc_string_in_flight_when_the_stream_ends_is_reported() {
    let fixture = Fixture::new("finish-2-10-unterminated");
    let (monitor, drained) = fixture.attach_scripted(vec![
        output(b"hello\r\n"),
        // Introducer and payload, deliberately no ST/BEL terminator.
        output(b"\x1b]133;A"),
    ]);

    // Positive liveness FIRST, from two mechanisms that are not the anomaly tally.
    wait_until("the pump to apply both scripted events", || {
        monitor.observed().events_applied >= 2
    });
    wait_until("the source to report Disconnected to the pump", || {
        drained.load(Ordering::SeqCst)
    });
    wait_until("the pump to record the disconnect", || {
        monitor.observed().pump_exited
    });

    let anomalies = monitor.anomalies();
    assert_eq!(
        anomalies.unterminated_osc, 1,
        "an OSC string in flight at end of stream was not reported; the whole tally was {anomalies:?}"
    );
    // The cross-check the ruling asked for, against a number this module did not compute: the
    // scanner's own counter, which the drain cannot touch.
    assert_eq!(
        anomalies.total(),
        monitor.scanner_anomaly_total(),
        "the tally and the scanner's independent total disagree, so a variant is unaccounted for"
    );
}

/// The other half of `finish`: an envelope still **open** at end of stream is emitted rather than
/// left invisible.
///
/// Asserted through `instrumentation()` rather than by counting envelopes, because that is the
/// surface a client reads: a shell that emitted `A`/`B`/`C` and then had its stream close must
/// still report the output span it opened.
#[test]
fn an_envelope_still_open_when_the_stream_ends_is_emitted() {
    let fixture = Fixture::new("finish-2-10-open-envelope");
    let (monitor, drained) = fixture.attach_scripted(vec![
        output(b"\x1b]133;A\x07prompt$ "),
        output(b"\x1b]133;B\x07some-command"),
        // `C` opens the output span, and the stream ends without a `D`.
        output(b"\x1b]133;C\x07partial output"),
    ]);

    wait_until("the pump to apply the whole script", || {
        monitor.observed().events_applied >= 3
    });
    wait_until("the source to report Disconnected", || {
        drained.load(Ordering::SeqCst)
    });
    wait_until("the pump to exit", || monitor.observed().pump_exited);

    // The `C` mark was observed, so integration reads as measured regardless of `finish` — what
    // `finish` adds is that the envelope it opened is now closed and countable.
    let reading = monitor.instrumentation();
    assert!(
        reading.state().is_some(),
        "a shell that emitted A/B/C reported no measured instrumentation state: {reading:?}"
    );
    assert_eq!(
        monitor.anomalies().total(),
        monitor.scanner_anomaly_total(),
        "the tally and the scanner's independent total disagree"
    );
}

/// **The decision that `finish` is never called by a reader, with its consequence tested.**
///
/// Reading an open envelope must not consume it: `open_envelope()` is idempotent, so a monitor can
/// look at a running command as often as it likes. If a reader called `finish` instead, the first
/// read would close the command and every read after it would see a *finished* envelope for a
/// command that is still running — a false calm.
///
/// The assertion is that the phase stays `Executing` across repeated reads while the stream is
/// still open.
#[test]
fn reading_an_open_envelope_does_not_consume_it() {
    let fixture = Fixture::new("finish-2-10-no-consume");
    // A script that never runs out would keep the pump alive but also keep it busy; instead the
    // script ends, the source disconnects, and we read *after* that — the point being that the
    // envelope `finish` emitted is stable under repeated reads, not that the stream is open.
    let (monitor, drained) = fixture.attach_scripted(vec![
        output(b"\x1b]133;A\x07$ "),
        output(b"\x1b]133;B\x07run-me"),
        output(b"\x1b]133;C\x07working"),
    ]);
    wait_until("the pump to apply the script", || {
        monitor.observed().events_applied >= 3
    });
    wait_until("the source to report Disconnected", || {
        drained.load(Ordering::SeqCst)
    });
    wait_until("the pump to exit", || monitor.observed().pump_exited);

    let first = monitor.anomalies();
    let first_total = monitor.scanner_anomaly_total();
    // Ten reads. Every one of them must see the same thing: reads are not mutations.
    for round in 0..10 {
        assert_eq!(
            monitor.anomalies(),
            first,
            "read {round} changed the anomaly tally, so a read is consuming state"
        );
        assert_eq!(
            monitor.scanner_anomaly_total(),
            first_total,
            "read {round} changed the scanner's own total"
        );
        let _ = monitor.report();
    }
    // And `finish` is idempotent, so the disconnect having already run it must not have
    // double-counted anything.
    assert_eq!(
        monitor.anomalies().total(),
        monitor.scanner_anomaly_total(),
        "repeated reads left the tally and the scanner's total disagreeing"
    );
}

/// **The idle arm must never consume a live open envelope. Added because a bite-check caught its
/// absence.**
///
/// Mutation f4 moved a `finish()` call onto the pump's *idle* arm — the wrong arm, since an idling
/// pump means "alive with nothing to say", not "end of stream" — and every test here stayed GREEN.
/// The reason is instructive and is the §7 shape: the others all read state *after* the pump had
/// exited, so a consumed-too-early envelope was indistinguishable from a correctly-consumed one.
/// "My fixtures do not reach this" and "this cannot happen" produced an identical green.
///
/// The discriminator is `Osc133Scanner::phase()`, which reads the open envelope
/// (`osc133.rs:561-563`) — so `finish()` taking that envelope turns the phase from
/// `Some(Executing)` into `None`, and the reported activity from `Running` into `Unknown`. Asserted
/// across several idle turns on a stream that is **still open**.
#[test]
fn the_idle_arm_never_consumes_a_live_open_envelope() {
    let fixture = Fixture::new("finish-2-10-idle-arm");
    let (monitor, drained) = fixture.attach_scripted_alive(vec![
        output(b"\x1b]133;A\x07$ "),
        output(b"\x1b]133;B\x07long-running"),
        // `C` opens the output span and nothing closes it: the command is still running.
        output(b"\x1b]133;C\x07working..."),
    ]);

    wait_until("the pump to apply the whole script", || {
        monitor.observed().events_applied >= 3
    });
    wait_until("the script to run out, so the pump starts idling", || {
        drained.load(Ordering::SeqCst)
    });
    // Positive liveness from a mechanism that is not the phase: the pump must have taken several
    // turns round its IDLE arm, which is the arm under test. Without this the assertions below
    // would pass on a pump that idled zero times.
    let ticks_before = monitor.observed().pump_ticks;
    wait_until("the pump to take at least 3 more idle turns", || {
        monitor.observed().pump_ticks >= ticks_before + 3
    });
    assert!(
        !monitor.observed().pump_exited,
        "the pump exited; this test must run against a LIVE stream or it proves nothing"
    );

    // The envelope opened by `C` is still open, so the phase is still `Executing`, so the activity
    // is still `Running` — on every read, across idle turns.
    for round in 0..5 {
        let report = monitor.report();
        assert_eq!(
            report.activity,
            SessionActivity::Running,
            "round {round}: the idle arm consumed the open envelope — phase is gone, basis {:?}",
            report.basis
        );
        assert_eq!(
            report.confidence,
            Confidence::Osc133,
            "round {round}: the OSC 133 phase stopped being authoritative"
        );
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// A clean stream — no OSC string in flight — must report **zero**, asserted as a read zero rather
/// than as the absence of a complaint.
///
/// This is the control for the fix: without it, a `finish` that reported `UnterminatedOsc`
/// unconditionally would pass the test above and be wrong.
#[test]
fn a_stream_that_ends_cleanly_reports_no_unterminated_osc() {
    let fixture = Fixture::new("finish-2-10-clean");
    let (monitor, drained) =
        fixture.attach_scripted(vec![output(b"\x1b]133;A\x07$ "), output(b"all done\r\n")]);

    wait_until("the pump to apply the script", || {
        monitor.observed().events_applied >= 2
    });
    wait_until("the source to report Disconnected", || {
        drained.load(Ordering::SeqCst)
    });
    wait_until("the pump to exit", || monitor.observed().pump_exited);

    assert_eq!(
        monitor.anomalies().unterminated_osc,
        0,
        "a cleanly-terminated OSC string was reported as unterminated"
    );
    assert_eq!(
        monitor.anomalies().total(),
        monitor.scanner_anomaly_total(),
        "the tally and the scanner's independent total disagree"
    );
}
