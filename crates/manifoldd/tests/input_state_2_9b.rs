//! Task 2.9b **round 1** acceptances: the per-session assembly, the liveness instrument, and the
//! measured three-valued instrumentation state.
//!
//! Round 1 has no detectors — no wedge recognizers, no prompt-tail heuristic, no quiet band — so
//! nothing here asserts a verdict about *what* a session is waiting for. What it asserts is the
//! thing that has to be true before any such verdict can be believed: that the pipeline is alive,
//! that it says so with read numbers, and that **it refuses to answer when it is not**.
//!
//! Two halves:
//!
//! - **Bridge tests** drive a real [`Bridge`] — a real reader thread, a real consumer, a real
//!   fan-out to independent subscribers — with bytes the test supplies on demand. They are
//!   platform-neutral, and they are where the dead-reader arm lives, because a wedge has to be
//!   applied while the session is demonstrably still producing.
//! - **Session tests** drive a real spawned child through [`Registry`], which is the only thing
//!   that proves ruling R1's wiring exists at all. Windows-only, like every other lifecycle
//!   acceptance in this crate.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use manifoldd::input_state::{
    Basis, ChildProbe, Confidence, EventSource, InputState, Liveness, Observed, SessionActivity,
    HEARTBEAT_MAX_AGE, HEARTBEAT_POLL,
};
use manifoldd::spawn::pty::bridge::{Bridge, RawReader, RawWriter};
use manifoldd::spawn::pty::{EventStream, PtyEvent};
use manifoldd::vt_grid::{GridCore, VtGrid};
use protocol::daemon_msg::{InstrumentationReading, InstrumentationState, TermSize};

/// Scrollback for the grids these tests attach. Small: nothing here reads scrollback.
const SCROLLBACK: usize = 64;

// -------------------------------------------------------------------------------------------
// The bridge harness — a real capture path the test feeds by hand
// -------------------------------------------------------------------------------------------

/// A reader the test pushes chunks into. Blocks between chunks exactly as a real read does, and
/// returns EOF only when told to stop, so no test leaves a thread spinning.
struct FedReader {
    chunks: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
}

impl RawReader for FedReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(0);
            }
            match self.chunks.recv_timeout(Duration::from_millis(5)) {
                Ok(chunk) => {
                    assert!(chunk.len() <= buf.len(), "the harness fed an oversized chunk");
                    buf[..chunk.len()].copy_from_slice(&chunk);
                    return Ok(chunk.len());
                }
                Err(RecvTimeoutError::Timeout) => continue,
                // The sender is gone; behave like a read with nothing more to say — park rather
                // than report EOF, which is spike 2.2 §7 G1's shape.
                Err(RecvTimeoutError::Disconnected) => continue,
            }
        }
    }
}

#[derive(Default)]
struct SinkWriter(Mutex<Vec<u8>>);

impl RawWriter for SinkWriter {
    fn write_all(&self, bytes: &[u8]) -> io::Result<()> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }
}

struct Harness {
    bridge: Bridge,
    feed: Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
}

impl Harness {
    fn new() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (feed, chunks) = mpsc::channel();
        let bridge = Bridge::start(
            "input-state-2-9b",
            Box::new(FedReader {
                chunks,
                stop: Arc::clone(&stop),
            }),
            Arc::new(SinkWriter::default()) as Arc<dyn RawWriter>,
            TermSize::new(24, 80),
            64 * 1024,
            false,
        )
        .expect("starting the bridge");
        Harness { bridge, feed, stop }
    }

    fn say(&self, bytes: &[u8]) {
        self.feed.send(bytes.to_vec()).expect("feeding the reader");
    }

    /// Bytes the *bridge's own tap* has seen. The instrument that separates "our reader is dead"
    /// from "the session went quiet": the tap is fed by the bridge consumer, upstream of every
    /// subscriber, so a growing tap during a wedge proves the capture path above us is delivering.
    fn tap_bytes(&self) -> usize {
        self.bridge.tap.snapshot().len()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.bridge.shutdown();
    }
}

/// This module's own subscription, with a switch that starves it.
///
/// While wedged, `recv_timeout` **does not return** — the pump is parked inside it, which is what
/// a reader that has stopped delivering actually looks like from above (spike 2.2 §7 G1 measured a
/// read staying blocked 5s after the child exited). It is bounded by the switch rather than by a
/// timer so the test controls exactly when the capture path comes back, and so the pump can always
/// be joined.
struct Wedgeable {
    inner: EventStream,
    wedged: Arc<AtomicBool>,
    /// Times the pump has entered the wedge, i.e. arrived at `recv_timeout` and found the switch on.
    ///
    /// **A positive instrument, and it replaces two "wait long enough" preconditions.** A test that
    /// wedges the source needs to know the pump is *parked inside* it before reading a baseline — and
    /// "the tick counter has not moved for 150 ms" does not establish that, because a descheduled
    /// pump also stops ticking. That inference failed in 1 of 25 loaded runs (`the pump kept ticking,
    /// left: 5, right: 4`) even after the picked sleep it replaced had already been fixed once. This
    /// counter is written by the pump thread itself, on the way in, so a non-zero read *is* the proof.
    /// Since the heartbeat ticks before the blocking call, ticks cannot advance after it.
    entered: Arc<AtomicU64>,
}

/// How long one wedged call may hold the pump.
///
/// **A deliberate bound, and the first bite-check run is why it exists.** `InputState::stop` joins
/// its pump, and a wedged pump is parked inside `recv_timeout` — so with no cap here, an assertion
/// that *fails* while the wedge is on hangs in `Drop` instead of failing. That is exactly what
/// happened: the run was killed at its timeout, the test process was orphaned still holding the test
/// binary, and **every subsequent bite row failed to link (LNK1104) rather than reporting a
/// verdict.** A mutation's failure mode can be a hang; this is the timeout set deliberately.
///
/// Two directions: far **above** [`HEARTBEAT_MAX_AGE`], so the staleness the test is about is
/// reached with three orders of margin; far **below** any test-level timeout, so a failure is a
/// failure and not an aborted run.
const MAX_WEDGE: Duration = Duration::from_secs(20);

/// How many `stop()` samples the timing assertion is taken over.
///
/// Nine, because the claim being asserted — *the two pump joins overlap, so the step costs one poll
/// and not two* — is a property of a distribution, and the statistic used is the **minimum** (see
/// [`STOP_BEST_BOUND`]). More samples make the minimum a better estimator of the construction bound
/// under load; one sample would have to be asserted loosely enough to be useless or tightly enough to
/// flake, which is the trap C2 was about.
const STOP_SAMPLES: usize = 9;

/// The largest `HEARTBEAT_POLL` the teardown budget in `registry.rs` is sized for.
///
/// **A coupling guard, not a tautology.** `GRACE`'s doc block claims the monitor stop adds ≈0.1 s to
/// every teardown and that `kill` therefore stays inside its under-2 s acceptance with 0.4 s of
/// margin — arithmetic sized directly off this constant. Raising the poll silently invalidates that
/// paragraph and eats the margin, and no timing assertion can catch it reliably (see
/// [`FLAG_ORDER_BOUND`] for the three that were tried and measured). Asserting the value is
/// deterministic, costs nothing, and fails exactly when the claim it protects stops being true.
const STOP_POLL_BUDGET: Duration = Duration::from_millis(150);

/// Bound on how long after `stop()` begins the stop flag becomes visible to another thread — the
/// assertion that the two pump joins **overlap** rather than serialise.
///
/// **Three elapsed-time statistics were tried here and all three were measured wrong. This is the
/// fourth attempt and the first one with the distributions actually measured rather than assumed.**
/// The history matters because it is the whole reason this assertion is on a different quantity:
///
/// | attempt | bound | how it failed |
/// |---|---|---|
/// | per-sample ceiling | `3 × poll` on every sample | false RED at 377 ms under 8× load |
/// | median | `1.5 × poll` | false RED at 152.6 ms under 8× load |
/// | minimum | `1.75 × poll` | **missed the regression** — bite N6 survived; I had five samples showing the distributions disjoint and argued from that, but at nine samples the serialised lower tail appears |
///
/// The cause is structural and it applies to *any* elapsed bound: `stop()` costs "whatever remains of
/// one poll", which is roughly uniform on `(0, poll]` — so the shipped distribution and every
/// regression's distribution overlap, and load only widens them. Measured, two runs of nine samples
/// per configuration, each with its rebuild positively proven: shipped medians **78 / 97 ms**,
/// serialised **184 / 213 ms**, poll-lengthened **357 / 395 ms**, with individual shipped samples
/// reaching 157 ms unloaded and 227 ms loaded. No cut separates them.
///
/// **So the ordering is asserted on the flag's own visibility latency, which is not uniform at all.**
/// `stop()` stores the flag, then joins the grid, then joins its own pump — so:
///
/// | ordering | flag visible after (median of 9, two runs) |
/// |---|---|
/// | shipped — flag stored first | **1.6 µs / 9.4 µs** |
/// | serialised — flag stored after the grid join | **102.9 ms / 112.0 ms** |
///
/// **Four orders of magnitude**, on the median rather than the minimum, because the minimum is what
/// let N6 through: one lucky sample where the grid pump happened to be at the end of its poll. At
/// `HEARTBEAT_POLL / 4` the shipped side has ~2,600× headroom and the regression is caught by ~4×.
///
/// What it still cannot catch, stated: a regression that serialises only *sometimes* — five good
/// samples in nine keep the median low.
const FLAG_ORDER_BOUND: Duration = Duration::from_millis(25);

impl EventSource for Wedgeable {
    fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError> {
        let at = Instant::now();
        if self.wedged.load(Ordering::SeqCst) {
            self.entered.fetch_add(1, Ordering::SeqCst);
        }
        while self.wedged.load(Ordering::SeqCst) && at.elapsed() < MAX_WEDGE {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.inner.recv_timeout(timeout)
    }

    fn lagged(&self) -> u64 {
        self.inner.lagged()
    }
}

fn always_alive() -> ChildProbe {
    Box::new(|| true)
}

/// The starve switch, plus the instrument that says the pump really is parked in it.
struct Wedge {
    flag: Arc<AtomicBool>,
    entered: Arc<AtomicU64>,
}

impl Wedge {
    /// Starve the source and **wait for the pump to be observed inside it**, then return the settled
    /// counters. Nothing here infers the park from elapsed time.
    fn engage(&self, monitor: &InputState) -> Observed {
        let before = self.entered.load(Ordering::SeqCst);
        self.flag.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if self.entered.load(Ordering::SeqCst) > before {
                // The pump wrote this on its way into the wedge, and its heartbeat ticks *before*
                // the blocking call, so no further tick can land while it is in there.
                return monitor.observed();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!(
            "the pump never entered the wedge, so nothing was starved: {:?}",
            monitor.observed()
        );
    }

    fn release(&self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

/// Attach an assembly to `h`: its own grid subscription, its own event subscription, and a switch
/// that can starve the second one.
fn attach(h: &Harness, alive: ChildProbe) -> (InputState, Wedge) {
    attach_to(h, alive, h.bridge.subscribe())
}

fn attach_to(h: &Harness, alive: ChildProbe, own: EventStream) -> (InputState, Wedge) {
    let grid = VtGrid::attach(h.bridge.subscribe(), TermSize::new(24, 80), SCROLLBACK)
        .expect("attaching the grid");
    let wedge = Wedge {
        flag: Arc::new(AtomicBool::new(false)),
        entered: Arc::new(AtomicU64::new(0)),
    };
    let source = Wedgeable {
        inner: own,
        wedged: Arc::clone(&wedge.flag),
        entered: Arc::clone(&wedge.entered),
    };
    let monitor = InputState::from_parts(Box::new(source), grid, alive).expect("attaching");
    (monitor, wedge)
}

/// Wait until `done` holds, or fail with what was actually observed. Never returns a verdict read
/// through a bare timeout: the caller asserts on the numbers afterwards either way.
fn until<F>(monitor: &InputState, timeout: Duration, what: &str, done: F)
where
    F: Fn(&InputState) -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if done(monitor) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "timed out waiting for {what}: observed {:?}, liveness {:?}, instrumentation {:?}",
        monitor.observed(),
        monitor.liveness(),
        monitor.instrumentation()
    );
}

/// The sequences a shell with OSC 133 integration emits, spelled out so each test says which
/// marks it is claiming to send.
const OSC_A: &[u8] = b"\x1b]133;A\x1b\\";
const OSC_B: &[u8] = b"\x1b]133;B\x1b\\";
const OSC_C: &[u8] = b"\x1b]133;C\x1b\\";
const OSC_D0: &[u8] = b"\x1b]133;D;0\x1b\\";

// -------------------------------------------------------------------------------------------
// A1 / A2 — the assembly exists, and it is proven live by a read number
// -------------------------------------------------------------------------------------------

#[test]
fn the_assembly_observes_the_session_and_reports_it_as_a_read_number() {
    // A2's direction: **a lower bound**. A dead pipeline leaves every counter at zero, and
    // "nothing complained" is what a dead one also reports, so the assertion is on values that
    // rose — and on the grid having actually rendered the bytes, which is the second subscriber
    // proving it is independently fed.
    let h = Harness::new();
    let (monitor, _wedge) = attach(&h, always_alive());

    assert_eq!(
        monitor.instrumentation(),
        InstrumentationReading::NoOutputYet,
        "before any output there is nothing measured, and that is not `Uninstrumented`"
    );

    h.say(b"hello from a session\r\n");
    // **The third instance of the same cross-pump shape, found by the sibling sweep rather than by a
    // flake.** The gate measured two sites; this one waits on the input-state pump and then asserts
    // the grid's row 0 further down, which is the identical race even though it has not been observed
    // failing. Waiting on both pumps' progress removes it here too.
    until(
        &monitor,
        Duration::from_secs(10),
        "the first event and the grid to render",
        |m| {
            m.observed().events_applied > 0
                && m.grid_snapshot().rows[0] == "hello from a session"
        },
    );

    let observed = monitor.observed();
    println!("observed after one chunk: {observed:?}");
    assert!(
        observed.events_applied >= 1,
        "no event was applied: {observed:?}"
    );
    assert!(
        observed.output_bytes >= 22,
        "the 22 bytes fed were not all counted: {observed:?}"
    );
    assert!(
        observed.pump_ticks >= 1,
        "the pump never reported a turn: {observed:?}"
    );
    assert_eq!(observed.missed, 0, "the view has a hole: {observed:?}");
    assert!(!observed.pump_exited, "the pump has already stopped");

    let report = monitor.report();
    println!("report: {report:?}");
    assert!(
        matches!(report.liveness, Liveness::Live { events_applied, pump_ticks, .. }
            if events_applied >= 1 && pump_ticks >= 1),
        "liveness carries no read numbers: {:?}",
        report.liveness
    );
    // No OSC 133 anywhere in that output: the honest answer is `Unknown` with the reason, never a
    // plausible default.
    //
    // **The reason changed in round 2, and the change is the point.** Round 1 read
    // `NoAuthoritativeSignal` here because there was no layer below OSC 133 to consult. Round 2 has
    // one, and it sits behind rec 11.3(c)'s settle latch — so a session read microseconds after its
    // first output byte is refused *earlier in the chain*, for a reason that names the gate rather
    // than the missing signal. `Unknown` is unchanged; which `Unknown` is not.
    assert_eq!(report.activity, SessionActivity::Unknown);
    assert!(
        matches!(report.basis, Basis::NotSettledYet { .. }),
        "a session one chunk old has not been quiet once yet: {report:?}"
    );
    assert_eq!(report.confidence, Confidence::Insufficient);

    // The grid — the assembly's other subscriber — really did render the same bytes.
    let snapshot = monitor.grid_snapshot();
    assert_eq!(
        snapshot.rows[0], "hello from a session",
        "the grid this assembly owns did not receive the output: {snapshot:?}"
    );
    assert_eq!(snapshot.health.missed(), 0);
}

// -------------------------------------------------------------------------------------------
// A3 — the dead-reader arm. The load-bearing test of this round.
// -------------------------------------------------------------------------------------------

#[test]
fn the_module_refuses_a_verdict_when_its_own_reader_is_dead() {
    // **The whole of decision D4 in one test.** A quiet grid and a dead pump are byte-identical
    // in a `Snapshot`, so this asserts on the thing that is not: this module's own heartbeat.
    //
    // The shape, and every step is load-bearing:
    //   1. Establish the verdict this fixture produces when the reader is alive — `AtPrompt`, from
    //      an OSC 133 mark, which is the *authoritative* layer and therefore the hardest case for
    //      a gate to be applied to. A gate that only refused heuristics would look identical here
    //      in round 1, where there are no heuristics.
    //   2. Kill our consumption, and keep the session producing.
    //   3. Prove the kill landed: our pump's tick counter is frozen while the bridge's own tap is
    //      still growing. Without that, a wedge that silently failed to wedge would read as a pass
    //      of the wrong test — the dead-path-test-that-killed-nothing failure.
    //   4. Assert the refusal: `Unknown` / `CapturePathNotProven`, not the stale `AtPrompt`.
    //   5. Un-wedge and show the verdict returns. This is the before-state proof from the other
    //      side: the refusal came from the wedge, not from the fixture.
    let h = Harness::new();
    let (monitor, wedge) = attach(&h, always_alive());

    // 1. The verdict with a live reader.
    h.say(OSC_A);
    h.say(b"PS C:\\> ");
    h.say(OSC_B);
    until(&monitor, Duration::from_secs(10), "the prompt marks", |m| {
        m.report().activity == SessionActivity::AtPrompt
    });
    let alive_report = monitor.report();
    println!("with a live reader: {alive_report:?}");
    assert_eq!(alive_report.activity, SessionActivity::AtPrompt);
    assert_eq!(alive_report.confidence, Confidence::Osc133);
    assert!(alive_report.liveness.permits_verdict());

    // 2. Kill our consumption; the session keeps producing.
    let tap_before = h.tap_bytes();
    // **An instrument, not an interval.** The baseline is taken only after the pump has been
    // *observed* inside the wedge — see `Wedge::engage`. The 150 ms sleep this replaces failed 1 in
    // 45 full-suite runs, and the "wait until the ticks stop moving" version that replaced it failed
    // 1 in 25 loaded runs, because a descheduled pump also stops ticking.
    let at_wedge = wedge.engage(&monitor);
    let ticks_at_wedge = at_wedge.pump_ticks;
    let events_at_wedge = at_wedge.events_applied;
    h.say(b"...the child is still talking...\r\n");
    // **Wait for the TAP, because the tap is one of the things asserted below.** The seventh
    // instance of this file's recurring shape, found by the calibrated sweep rather than by a run:
    // "the session kept producing" is a claim about the *bridge consumer*, and the only thing that
    // had established it was the sleep on the next line — a 400 ms interval standing in for a wait
    // on a component nothing else here waits for. The staleness sleep stays, because that one is the
    // property under test rather than a precondition.
    let tap_deadline = Instant::now() + Duration::from_secs(10);
    while h.tap_bytes() <= tap_before && Instant::now() < tap_deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(HEARTBEAT_MAX_AGE + Duration::from_millis(300));

    // 3. Prove the kill landed, and that what died is OURS.
    let during = monitor.observed();
    let tap_during = h.tap_bytes();
    println!(
        "wedged: pump_ticks {} -> {}, events {} -> {}, bridge tap {tap_before} -> {tap_during} bytes",
        ticks_at_wedge, during.pump_ticks, events_at_wedge, during.events_applied
    );
    assert_eq!(
        during.pump_ticks, ticks_at_wedge,
        "the pump kept ticking, so nothing was starved and this test proves nothing"
    );
    assert_eq!(
        during.events_applied, events_at_wedge,
        "events kept arriving through a wedged source"
    );
    assert!(
        tap_during > tap_before,
        "the session stopped producing, so this is a quiet session and not a dead reader \
         ({tap_before} -> {tap_during} bytes)"
    );

    // 4. The refusal.
    let wedged_report = monitor.report();
    println!("with a dead reader: {wedged_report:?}");
    assert!(
        matches!(wedged_report.liveness, Liveness::CaptureStale { tick_age_ms, pump_ticks }
            if tick_age_ms > HEARTBEAT_MAX_AGE.as_millis() as u64 && pump_ticks == ticks_at_wedge),
        "a dead reader was not reported as stale: {:?}",
        wedged_report.liveness
    );
    assert!(!wedged_report.liveness.permits_verdict());
    assert_eq!(
        wedged_report.activity,
        SessionActivity::Unknown,
        "a stale capture path still produced a verdict"
    );
    // Round 2 gave `AwaitingInput` a payload, so this is a `matches!` rather than an inequality —
    // and it is now a stronger assertion than it was, because round 2 has recognizers that can
    // actually produce the variant.
    assert!(
        !matches!(
            wedged_report.activity,
            SessionActivity::AwaitingInput { .. }
        ),
        "the module reported an awaiting-input state with its reader dead: {:?}",
        wedged_report.activity
    );
    assert_eq!(wedged_report.basis, Basis::CapturePathNotProven);
    assert_eq!(wedged_report.confidence, Confidence::Insufficient);

    // 5. The verdict returns when the reader does.
    wedge.release();
    until(&monitor, Duration::from_secs(10), "recovery", |m| {
        m.liveness().permits_verdict()
    });
    let recovered = monitor.report();
    println!("after un-wedging: {recovered:?}");
    assert_eq!(
        recovered.activity,
        SessionActivity::AtPrompt,
        "the refusal was not caused by the wedge: {recovered:?}"
    );
    assert!(
        monitor.observed().events_applied > events_at_wedge,
        "the backlog never drained, so recovery was not observed: {:?}",
        monitor.observed()
    );
}

#[test]
fn a_quiet_session_keeps_its_verdict_because_the_heartbeat_does_not_need_traffic() {
    // **The idle heartbeat, pinned. C1 from the round-1 gate**, which ran the mutation this leg did
    // not: moving `counters.tick()` out of the top of the pump loop and into the `Ok(event)` arm, so
    // the pump only ticks when an event arrives. That **survived a green suite**, because every other
    // test in this file reads liveness within milliseconds of feeding bytes.
    //
    // It is the highest-consequence property in the module and the cheapest to lose. With the tick
    // moved, *every* session that goes quiet reports `CaptureStale` after `HEARTBEAT_MAX_AGE`, so
    // `permits_verdict()` returns false and every verdict degrades to `Unknown`. Round 2's detectors
    // sit entirely behind that gate, and the sessions they exist to classify — a shell wedged at a
    // password prompt, an idle prompt on the default uninstrumented box — are **by definition quiet**.
    // A regression here would make round 2's awaiting-input detection structurally unreachable while
    // the suite stayed green: the "module that never fires, indistinguishable from a dead module"
    // outcome D4 option (b) was rejected for.
    //
    // **The assertion is on the goal, not only on the proxy.** The proxy is the tick counter; the goal
    // is that a verdict established before the silence is still served after it.
    let h = Harness::new();
    let (monitor, _wedge) = attach(&h, always_alive());
    h.say(OSC_A);
    h.say(b"PS C:\\> ");
    h.say(OSC_B);
    // **Wait for every chunk this test fed, by COUNT, before starting the clock.** Waiting only for
    // the verdict returns as soon as the *first* mark is applied, leaving the other two chunks in
    // flight — and they then land inside the window that has to be silent, which is exactly how this
    // test failed under load (`an event arrived, so this window was not silent`: 3 events, not 1).
    //
    // Three chunks were fed and `FedReader` returns one chunk per `read`, so three events is a
    // positive count rather than an inference from a quiet interval. A stability check would have been
    // wrong here twice over: the pump ticks *forever* by design, so "the counters stopped moving" is
    // never true for the very property this test exists to pin.
    const CHUNKS: u64 = 3;
    until(
        &monitor,
        Duration::from_secs(10),
        "the prompt marks and all three chunks",
        |m| {
            m.observed().events_applied >= CHUNKS
                && m.report().activity == SessionActivity::AtPrompt
        },
    );
    let before = monitor.observed();

    // Total silence: nothing is fed, nothing is published. Four times the staleness window, so a
    // heartbeat that needed traffic has gone stale many times over rather than marginally.
    let silence = HEARTBEAT_MAX_AGE * 4;
    std::thread::sleep(silence);

    let after = monitor.observed();
    let report = monitor.report();
    println!(
        "after {silence:?} of silence: pump_ticks {} -> {}, events {} -> {} (unchanged), report {report:?}",
        before.pump_ticks, after.pump_ticks, before.events_applied, after.events_applied
    );

    // The goal, first: the session is quiet and the verdict survives.
    assert!(
        report.liveness.permits_verdict(),
        "a live-but-quiet session stopped vouching for itself: {:?}",
        report.liveness
    );
    assert_eq!(
        report.activity,
        SessionActivity::AtPrompt,
        "a quiet session lost the verdict it had before the silence: {report:?}"
    );

    // Then the mechanism, as a read number with a computed floor. `silence / HEARTBEAT_POLL` ticks
    // are expected (12 here); the bound is a quarter of that, which is generous against scheduling
    // and still infinitely far from the **zero** additional ticks the C1 mutation produces.
    let expected = (silence.as_millis() / HEARTBEAT_POLL.as_millis()) as u64;
    let floor = expected / 4;
    assert!(
        after.pump_ticks >= before.pump_ticks + floor,
        "the pump ticked {} times during {silence:?} of silence; at one tick per {HEARTBEAT_POLL:?} \
         at least {floor} were expected (nominal {expected}). The heartbeat is only ticking when \
         events arrive, which makes every quiet session unreadable",
        after.pump_ticks - before.pump_ticks
    );
    // And the ticks are not disguised traffic: no event arrived during the window.
    assert_eq!(
        after.events_applied, before.events_applied,
        "an event arrived, so this window was not silent and proves nothing about an idle heartbeat"
    );
    assert_eq!(after.missed, 0, "{after:?}");
}

#[test]
fn a_closed_stream_is_reported_as_closed_rather_than_as_a_quiet_session() {
    // The other way a capture path ends, and it must not be reported as staleness: the publisher
    // closing is an *explanation*, and a consumer told "stale" would go looking for a bug.
    let h = Harness::new();
    let (monitor, _wedge) = attach(&h, always_alive());
    h.say(b"before the end\r\n");
    until(&monitor, Duration::from_secs(10), "the first event", |m| {
        m.observed().events_applied > 0
    });

    // Dropping the harness shuts the bridge down, which drops the subscriber senders.
    drop(h);
    until(&monitor, Duration::from_secs(10), "disconnection", |m| {
        matches!(m.liveness(), Liveness::CaptureClosed { .. })
    });

    let report = monitor.report();
    println!("after the publisher closed: {report:?}");
    assert!(matches!(
        report.liveness,
        Liveness::CaptureClosed { events_applied } if events_applied > 0
    ));
    assert_eq!(report.activity, SessionActivity::Unknown);
    assert_eq!(report.basis, Basis::CapturePathNotProven);
}

#[test]
fn a_child_that_has_gone_is_not_a_session_waiting_for_input() {
    let h = Harness::new();
    let alive = Arc::new(AtomicBool::new(true));
    let probe = {
        let alive = Arc::clone(&alive);
        Box::new(move || alive.load(Ordering::SeqCst)) as ChildProbe
    };
    let (monitor, _wedge) = attach(&h, probe);

    h.say(OSC_A);
    h.say(OSC_B);
    until(&monitor, Duration::from_secs(10), "the prompt marks", |m| {
        m.report().activity == SessionActivity::AtPrompt
    });

    alive.store(false, Ordering::SeqCst);
    let report = monitor.report();
    println!("child gone: {report:?}");
    // Precedence: the pump is perfectly healthy here, so this must be `SessionEnded` and not
    // `CaptureStale` — the report has to name the layer that actually failed.
    assert!(
        matches!(report.liveness, Liveness::SessionEnded { .. }),
        "{:?}",
        report.liveness
    );
    assert_eq!(report.activity, SessionActivity::Unknown);
    assert_eq!(report.basis, Basis::CapturePathNotProven);
}

// -------------------------------------------------------------------------------------------
// A12 — instrumentation state, from positive signals, decided by the output span
// -------------------------------------------------------------------------------------------

#[test]
fn an_uninstrumented_shell_is_measured_and_not_inferred_from_silence() {
    let h = Harness::new();
    let (monitor, _wedge) = attach(&h, always_alive());

    // `OSC 0;title` is ordinary terminal traffic and is NOT shell integration. It is fed here so
    // that the reading cannot be passing merely because no OSC was ever parsed: `osc_strings`
    // rises and `marks` stays at zero, which is the documented signature of a shell with no
    // OSC 133 integration installed.
    h.say(b"\x1b]0;a title\x07C:\\> dir\r\n");
    until(&monitor, Duration::from_secs(10), "an output reading", |m| {
        !matches!(m.instrumentation(), InstrumentationReading::NoOutputYet)
    });

    let reading = monitor.instrumentation();
    println!("uninstrumented reading: {reading:?}");
    let InstrumentationReading::Measured { state, evidence } = reading else {
        panic!("no state was measured: {reading:?}");
    };
    assert_eq!(state, InstrumentationState::Uninstrumented);
    assert!(
        evidence.output_bytes > 0,
        "a zero-byte reading means the scanner never ran: {evidence:?}"
    );
    assert_eq!(evidence.marks, 0, "{evidence:?}");
    assert!(
        evidence.osc_strings >= 1,
        "the title sequence was not parsed, so `marks == 0` proves nothing: {evidence:?}"
    );
}

#[test]
fn a_shell_with_marks_but_no_command_mark_reads_partial_even_with_more_marks_than_a_full_one() {
    // **A12's decisive point, asserted as a comparison rather than as a claim.** The ruling's own
    // measurement table has an arm with eleven marks and no output span; the mark count is
    // therefore not the signal. This runs both shapes and shows the one with MORE marks reads
    // lower.
    let partial = Harness::new();
    let (partial_monitor, _p) = attach(&partial, always_alive());
    // The documented Windows Terminal PowerShell profile's shape: D, A, prompt, B — never a C.
    for _ in 0..3 {
        partial.say(OSC_D0);
        partial.say(OSC_A);
        partial.say(b"PS C:\\> ");
        partial.say(OSC_B);
        partial.say(b"Get-ChildItem\r\noutput that nothing marked\r\n");
    }
    // **Wait for every chunk, not just for the state.** The comparison at the end of this test is on
    // the *mark counts*, and the state alone is reached after the first `D` — with two thirds of the
    // fixture still in flight, `partial_evidence.marks` can be as low as the full arm's and the
    // comparison then fails for a reason that has nothing to do with the property. Same shape as the
    // one that failed under load two tests down; found by sweeping for it rather than by another run.
    const PARTIAL_CHUNKS: u64 = 15; // 3 iterations × 5 chunks
    until(
        &partial_monitor,
        Duration::from_secs(10),
        "a partial reading with the whole fixture applied",
        |m| {
            m.observed().events_applied >= PARTIAL_CHUNKS
                && matches!(
                    m.instrumentation(),
                    InstrumentationReading::Measured {
                        state: InstrumentationState::PartialNoCommandMark,
                        ..
                    }
                )
        },
    );
    let partial_reading = partial_monitor.instrumentation();
    println!("partial reading: {partial_reading:?}");
    let InstrumentationReading::Measured {
        state: partial_state,
        evidence: partial_evidence,
    } = partial_reading
    else {
        panic!("no state measured: {partial_reading:?}");
    };
    assert_eq!(partial_state, InstrumentationState::PartialNoCommandMark);
    assert!(
        partial_evidence.finish_without_execute >= 1,
        "the positive signal for this state is missing: {partial_evidence:?}"
    );
    assert_eq!(
        partial_evidence.envelopes_with_output_span, 0,
        "{partial_evidence:?}"
    );
    assert_eq!(partial_evidence.command_marks_seen, 0, "{partial_evidence:?}");

    let full = Harness::new();
    let (full_monitor, _f) = attach(&full, always_alive());
    full.say(OSC_A);
    full.say(b"PS C:\\> ");
    full.say(OSC_B);
    full.say(b"Get-ChildItem");
    full.say(OSC_C);
    full.say(b"\r\nmarked output\r\n");
    // **Read the activity before the command finishes.** Nothing else in this file covers the
    // executing phase — the first version of this test only looked at the instrumentation reading,
    // so a mutation mapping `Executing` to `AtPrompt` survived it. The window between `C` and `D`
    // is the only place that mapping is observable.
    // Six chunks are fed above; the mid-command evidence read below asserts `command_marks_seen == 1`
    // and `envelopes_with_output_span == 0`, both of which need the `C` applied and the `D` not yet
    // fed — so wait for the whole prefix by count as well as for the phase.
    const FULL_PREFIX_CHUNKS: u64 = 6;
    until(&full_monitor, Duration::from_secs(10), "the command", |m| {
        m.observed().events_applied >= FULL_PREFIX_CHUNKS
            && m.report().activity == SessionActivity::Running
    });
    let running = full_monitor.report();
    println!("mid-command: {running:?}");
    assert_eq!(running.activity, SessionActivity::Running);
    assert_eq!(running.confidence, Confidence::Osc133);
    assert_eq!(
        running.basis,
        Basis::Osc133Phase(manifoldd::osc133::Phase::Executing),
        "the basis must name the phase that decided, not just the verdict"
    );
    // **`Full` has two producers and they are asserted separately.** In flight, the `C` mark
    // itself is the signal (`command_marks_seen`); once `D` closes the envelope, the output span
    // is. Two mechanisms reaching the same state is exactly the pair a single end-state assertion
    // cannot tell apart, and the weaker one could then rot unnoticed — so each is pinned with the
    // other's counter still at zero.
    let mid = full_monitor.instrumentation();
    let InstrumentationReading::Measured {
        state: mid_state,
        evidence: mid_evidence,
    } = mid
    else {
        panic!("no state measured mid-command: {mid:?}");
    };
    assert_eq!(mid_state, InstrumentationState::Full);
    assert_eq!(mid_evidence.command_marks_seen, 1, "{mid_evidence:?}");
    assert_eq!(
        mid_evidence.envelopes_with_output_span, 0,
        "no envelope has closed yet, so this cannot be what decided: {mid_evidence:?}"
    );

    full.say(OSC_D0);
    until(&full_monitor, Duration::from_secs(10), "a full reading", |m| {
        matches!(
            m.instrumentation(),
            InstrumentationReading::Measured {
                state: InstrumentationState::Full,
                evidence,
            } if evidence.envelopes_with_output_span >= 1
        )
    });
    let full_reading = full_monitor.instrumentation();
    println!("full reading: {full_reading:?}");
    let InstrumentationReading::Measured {
        state: full_state,
        evidence: full_evidence,
    } = full_reading
    else {
        panic!("no state measured: {full_reading:?}");
    };
    assert_eq!(full_state, InstrumentationState::Full);
    assert!(
        full_evidence.envelopes_with_output_span >= 1,
        "`Full` was reported without an output span: {full_evidence:?}"
    );

    // The comparison. If either side of this stops holding, the reading has started depending on
    // the mark count and A12 is violated.
    assert!(
        partial_evidence.marks > full_evidence.marks,
        "the arms are not arranged as the point requires: partial {} marks, full {} marks",
        partial_evidence.marks,
        full_evidence.marks
    );
    println!(
        "partial: {} marks / {} output spans -> {partial_state:?};  full: {} marks / {} output spans -> {full_state:?}",
        partial_evidence.marks,
        partial_evidence.envelopes_with_output_span,
        full_evidence.marks,
        full_evidence.envelopes_with_output_span
    );
}

#[test]
fn both_halves_of_the_at_prompt_group_are_reached_separately() {
    // **C6 from the round-1 gate.** `report()` maps `Phase::AtPrompt | Phase::Editing` to one product
    // state, which is the right shape — but every fixture in this file sent `A` *and* `B`, so only the
    // `Editing` half was ever reached and a mutation could have re-pointed the `AtPrompt` half
    // unnoticed. `agent-workflow.md` §6: if you add two guards, prove each one alone.
    //
    // A shell emits `A`, then draws its prompt, then emits `B` when the prompt is finished — so `A`
    // with no `B` is not a synthetic state, it is every session for the duration of drawing a prompt.
    let h = Harness::new();
    let (monitor, _wedge) = attach(&h, always_alive());

    h.say(OSC_A);
    h.say(b"PS C:\\> ");
    until(&monitor, Duration::from_secs(10), "the A mark", |m| {
        m.report().basis == Basis::Osc133Phase(manifoldd::osc133::Phase::AtPrompt)
    });
    let drawing = monitor.report();
    println!("A with no B: {drawing:?}");
    assert_eq!(
        drawing.basis,
        Basis::Osc133Phase(manifoldd::osc133::Phase::AtPrompt),
        "the AtPrompt half of the group was not reached, so this test proves nothing"
    );
    assert_eq!(drawing.activity, SessionActivity::AtPrompt);
    assert_eq!(drawing.confidence, Confidence::Osc133);

    // Then the other half, on the same monitor, so the two are known to be distinct phases mapping to
    // the same product state rather than one phase reached twice.
    h.say(OSC_B);
    until(&monitor, Duration::from_secs(10), "the B mark", |m| {
        m.report().basis == Basis::Osc133Phase(manifoldd::osc133::Phase::Editing)
    });
    let editing = monitor.report();
    println!("A then B: {editing:?}");
    assert_eq!(
        editing.basis,
        Basis::Osc133Phase(manifoldd::osc133::Phase::Editing)
    );
    assert_eq!(
        editing.activity,
        SessionActivity::AtPrompt,
        "both phases are one product state; that is the grouping's whole claim"
    );
    assert_ne!(
        drawing.basis, editing.basis,
        "the two halves must be distinguishable on the basis, which is what stops the grouping from \
         losing the protocol distinction"
    );
}

#[test]
fn an_instrumented_shell_at_its_first_prompt_is_pending_rather_than_partial() {
    // The in-flight case the ruling's per-arm table does not cover: marks are arriving but no
    // command has run, so `Full` and `PartialNoCommandMark` are not yet distinguishable. Guessing
    // either would be a silent degradation in the more damaging direction — a client would read
    // "this shell cannot give you output spans" about a shell that can.
    let h = Harness::new();
    let (monitor, _wedge) = attach(&h, always_alive());
    h.say(OSC_A);
    h.say(b"PS C:\\> ");
    h.say(OSC_B);
    // **The wait carries the same strength as the assertion below it.** Waiting only for
    // `PendingFirstCommand` is satisfied by the `A` mark alone — `marks == 1`, with `B` still in
    // flight — and the assertion then demands `marks >= 2`. That is a **false RED, measured**: it
    // failed one full-workspace run under 8× load. A wait weaker than the assertion it guards is a
    // race whatever the two are about, and this file had three of them.
    until(
        &monitor,
        Duration::from_secs(10),
        "a pending reading carrying both marks",
        |m| {
            matches!(
                m.instrumentation(),
                InstrumentationReading::PendingFirstCommand { marks, output_bytes }
                    if marks >= 2 && output_bytes > 0
            )
        },
    );
    let reading = monitor.instrumentation();
    println!("first prompt: {reading:?}");
    assert!(matches!(
        reading,
        InstrumentationReading::PendingFirstCommand { marks, output_bytes }
            if marks >= 2 && output_bytes > 0
    ));
    // And the activity is still answerable: the phase mark is authoritative regardless of whether
    // the capability question has been settled.
    assert_eq!(monitor.report().activity, SessionActivity::AtPrompt);
}

#[test]
fn a_hole_cannot_retract_an_observed_command_mark() {
    // **C5 from the round-1 gate, ruled to be fixed in round 1 rather than deferred.** `missed` is a
    // monotone counter that never resets, so with the hole checked first, ONE queue overflow made
    // `instrumentation()` report `ViewIncomplete` for the rest of the session — permanently blinding
    // 2.10 and 2.12 to shell integration that had already been positively observed. `Full` rests on a
    // `C` mark that **was seen**, and a later hole cannot retract an observation.
    //
    // The hole is created deterministically through the wedge seam rather than by racing the pump:
    // park the pump inside the source, publish past the 256-deep subscriber queue, then let it drain.
    let h = Harness::new();
    let (monitor, wedge) = attach(&h, always_alive());
    h.say(OSC_A);
    h.say(b"PS C:\\> ");
    h.say(OSC_B);
    h.say(b"Get-ChildItem");
    h.say(OSC_C);
    h.say(b"\r\nmarked output\r\n");
    h.say(OSC_D0);
    until(&monitor, Duration::from_secs(10), "a full reading", |m| {
        matches!(
            m.instrumentation(),
            InstrumentationReading::Measured {
                state: InstrumentationState::Full,
                ..
            }
        )
    });
    let before = monitor.instrumentation();
    println!("before the hole: {before:?}");
    assert_eq!(before.state(), Some(InstrumentationState::Full));

    wedge.engage(&monitor);
    for i in 0..600u64 {
        h.bridge
            .publisher
            .resize_under_lock(TermSize::new(2 + (i % 20) as u16, 40), |_| Ok(()))
            .expect("publishing a resize marker");
    }
    wedge.release();
    until(&monitor, Duration::from_secs(20), "the hole", |m| {
        m.observed().missed > 0
    });

    // **Reading first, counters after, and the comparison is monotone rather than exact.** The pump
    // is still draining the backlog and mirroring the drop count while this test reads, so an exact
    // equality between two separate reads is a race the pump wins occasionally: the count can rise
    // between them. `missed` only ever rises, so `0 < reading ≤ later` is the strongest claim that is
    // actually true here — and it still says the thing that matters, that the hole reached the
    // consumer instead of being swallowed by the latch.
    let reading = monitor.instrumentation();
    let observed = monitor.observed();
    println!("after the hole: {observed:?} -> {reading:?}");
    // The instrument check before the verdict: with nothing dropped this test demonstrates nothing.
    assert!(
        observed.missed > 0,
        "the queue never overflowed, so there is no hole to survive: {observed:?}"
    );
    let InstrumentationReading::Measured { state, evidence } = reading else {
        panic!("a hole retracted a positively observed command mark: {reading:?}");
    };
    assert_eq!(state, InstrumentationState::Full);
    assert!(
        evidence.missed > 0 && evidence.missed <= observed.missed,
        "the reading does not carry the hole it survived: evidence {evidence:?} against {observed:?}"
    );
    assert!(evidence.command_marks_seen >= 1, "{evidence:?}");
    println!(
        "Full survived a {}-event hole; evidence carries missed={}",
        observed.missed, evidence.missed
    );
}

#[test]
fn a_hole_in_our_own_view_blocks_an_instrumentation_reading() {
    // `marks == 0` over a view with a hole in it is not evidence of anything: the marks may have
    // been inside the hole. This is the one place the module reports about its own fidelity rather
    // than the session's, and it must outrank a reading that would otherwise have been measurable.
    const PUBLISHED: u64 = 600;
    let h = Harness::new();

    // Subscribe, then overflow the queue before anything drains it.
    let own = h.bridge.subscribe();
    for i in 0..PUBLISHED {
        h.bridge
            .publisher
            .resize_under_lock(TermSize::new(2 + (i % 20) as u16, 40), |_| Ok(()))
            .expect("publishing a resize marker");
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while own.lagged() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    // Instrument check before the verdict: with nothing dropped, this test demonstrates nothing.
    assert!(
        own.lagged() > 0,
        "the subscriber queue never overflowed, so there is no hole to report"
    );
    println!("dropped {} events before attaching", own.lagged());

    let (monitor, _wedge) = attach_to(&h, always_alive(), own);
    until(&monitor, Duration::from_secs(20), "the hole", |m| {
        m.observed().missed > 0
    });
    // **Drain first, then feed** — otherwise the output event is itself dropped into the backlog and
    // the reading is never exercised, which is how the first version of this test failed.
    //
    // **Waited on a conservation law, not on the counters going quiet.** The eighth instance of this
    // file's shape: "`events_applied` stopped changing for 150 ms" is the same descheduled-pump
    // inference that `Wedge::engage` was built to replace, and if it exits early the fed chunk lands
    // in a still-full queue and the *next* wait times out. Every published event either reached us or
    // was counted as missing, so `applied + missed == PUBLISHED` is exact and positive — the same law
    // `vt_grid_2_5.rs` asserts on the same mechanism.
    until(&monitor, Duration::from_secs(20), "the backlog to drain", |m| {
        let o = m.observed();
        o.events_applied + o.missed >= PUBLISHED
    });
    h.say(b"plenty of perfectly good output\r\n");
    until(&monitor, Duration::from_secs(20), "the output", |m| {
        m.observed().output_bytes > 0
    });

    let observed = monitor.observed();
    let reading = monitor.instrumentation();
    println!("holed view: {observed:?} -> {reading:?}");
    assert!(
        matches!(reading, InstrumentationReading::ViewIncomplete { missed, output_bytes }
            if missed == observed.missed && output_bytes > 0),
        "a holed view produced a reading anyway: {reading:?}"
    );
    // The liveness instrument is a separate question and must still be answerable: a hole is a
    // fidelity problem, not evidence that we stopped watching.
    assert!(
        monitor.liveness().permits_verdict(),
        "a lagged view was reported as a dead capture path: {:?}",
        monitor.liveness()
    );
}

// -------------------------------------------------------------------------------------------
// A17 — teardown parity
// -------------------------------------------------------------------------------------------

#[test]
fn stopping_the_assembly_is_bounded_idempotent_and_positively_reported() {
    let h = Harness::new();

    // **The timing claim is a distribution, so it is measured as one.** `stop()` sets its own flag
    // before joining the grid, so the two pump joins overlap and the step costs ONE poll instead of a
    // sum of two. Five fresh assemblies, because a single sample cannot separate "one poll" from "two
    // polls" robustly enough to assert either — and because the median of five survives one
    // scheduling hiccup, which is exactly what the picked margins fixed elsewhere in this file did
    // not.
    let mut samples = Vec::with_capacity(STOP_SAMPLES);
    let mut flag_latencies = Vec::with_capacity(STOP_SAMPLES);
    let mut last: Option<Arc<InputState>> = None;
    for i in 0..STOP_SAMPLES {
        let (monitor, _wedge) = attach(&h, always_alive());
        let monitor = Arc::new(monitor);
        let payload = format!("sample {i}\r\n");
        h.say(payload.as_bytes());
        // **Wait on the GRID's own progress, because the grid is what this test also asserts.**
        // Waiting on `events_applied` waits on the *input-state* pump, and the two subscribers have
        // independent queues and independent pumps: `VtGrid::stop()` checks its flag at the top of its
        // loop and can exit with the event still sitting in the grid's queue. That is a real
        // cross-pump race, not a tight sleep — the round-1 gate measured it failing
        // `left: "", right: "some output"` in 2 of 45 full-suite runs. `wait_for_observing_and_rendered`
        // in the session half of this file exists for the same reason — though it had to be fixed for
        // the mirror-image defect afterwards, so do not read it as the authority on its own lesson.
        let expected = payload.trim_end().to_string();
        until(&monitor, Duration::from_secs(10), "the grid to render", |m| {
            m.observed().events_applied > 0 && m.grid_snapshot().rows[0] == expected
        });

        // A watcher that records **when the stop flag becomes visible**, which is the tight quantity
        // that tells the overlapped ordering from the serialised one — see `FLAG_ORDER_BOUND`. It is
        // confirmed to be spinning before `stop()` is called, so the latency it reports is the flag's
        // and not the thread's start-up.
        let ready = Arc::new(AtomicBool::new(false));
        let watcher = {
            let monitor = Arc::clone(&monitor);
            let ready = Arc::clone(&ready);
            std::thread::spawn(move || {
                ready.store(true, Ordering::SeqCst);
                while !monitor.stop_requested() {
                    std::hint::spin_loop();
                }
                Instant::now()
            })
        };
        while !ready.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }

        let started = Instant::now();
        monitor.stop();
        monitor.stop(); // idempotent
        samples.push(started.elapsed());
        let flag_at = watcher.join().expect("the flag watcher panicked");
        flag_latencies.push(flag_at.saturating_duration_since(started));
        last = Some(monitor);
    }
    let monitor = last.expect("at least one sample");

    let mut sorted_latencies = flag_latencies.clone();
    sorted_latencies.sort();
    let median_latency = sorted_latencies[STOP_SAMPLES / 2];
    println!(
        "stop() over {STOP_SAMPLES} assemblies: {samples:?}  (reported, NOT asserted — see \
         FLAG_ORDER_BOUND)\nflag visible after: {flag_latencies:?}; median {median_latency:?} (bound \
         {FLAG_ORDER_BOUND:?}, one poll is {HEARTBEAT_POLL:?})"
    );

    // **The overlap, on the quantity that discriminates.** `stop()` stores its flag before joining the
    // grid so the two pump joins overlap and the step costs one poll instead of two. The elapsed time
    // cannot carry that claim — it is roughly uniform on `(0, poll]` for every ordering, and three
    // different elapsed statistics were measured either false-failing under load or missing the
    // regression outright. The flag's visibility latency is microseconds when it is stored first and
    // ~100 ms when it is stored after the join: four orders apart. See `FLAG_ORDER_BOUND` for the
    // measured distributions and the two attempts that were wrong.
    assert!(
        median_latency < FLAG_ORDER_BOUND,
        "the stop flag took {median_latency:?} at the median to become visible, past \
         {FLAG_ORDER_BOUND:?}: it is supposed to be stored BEFORE the grid join so the two pump joins \
         overlap. A latency near a full {HEARTBEAT_POLL:?} poll means it is now stored after it, which \
         costs every teardown an extra poll. Latencies: {flag_latencies:?}"
    );

    // **And the arithmetic in `registry.rs`'s `GRACE` doc is sized off the poll itself**, so the poll
    // is what gets asserted — deterministically, where no timing bound could be.
    assert!(
        HEARTBEAT_POLL <= STOP_POLL_BUDGET,
        "HEARTBEAT_POLL is {HEARTBEAT_POLL:?}, past the {STOP_POLL_BUDGET:?} the teardown budget in \
         registry.rs is sized for: that doc's ≈0.1s claim and the 0.4s of margin under the under-2s \
         kill acceptance both move with this constant"
    );

    // **A positive report, not an absence.** `pump_exited` is set by the pump thread itself on its
    // way out, so this asserts the thread finished rather than asserting that nothing complained.
    let observed = monitor.observed();
    assert!(
        observed.pump_exited,
        "the pump thread did not report that it finished: {observed:?}"
    );
    assert!(matches!(
        monitor.liveness(),
        Liveness::MonitorStopped { .. }
    ));
    // A stopped assembly is a frozen model, not a poisoned one: the screen is still readable, and it
    // still holds what the last sample's own subscription rendered.
    assert_eq!(
        monitor.grid_snapshot().rows[0],
        format!("sample {}", STOP_SAMPLES - 1)
    );
    assert_eq!(monitor.report().activity, SessionActivity::Unknown);
}

// -------------------------------------------------------------------------------------------
// D9(ii) — the granted untrimmed-row accessor, and the measurement that justified it
// -------------------------------------------------------------------------------------------

#[test]
fn the_untrimmed_row_is_column_space_where_screen_is_character_space() {
    // The finding this accessor exists for, made **measured** rather than argued: `screen()` trims
    // trailing spaces and skips the spacer cell of a wide character, so its length is a character
    // count. Round 2's cursor-versus-end-of-text gap is a column comparison, and deriving it from
    // the trimmed row is off by one per wide character plus the whole run of trailing blanks — on
    // a row of ASCII with no padding the two agree, which is why every happy-path fixture misses
    // it.
    let mut core = GridCore::new(TermSize::new(3, 20), 8);
    core.feed("漢字ab".as_bytes());

    let trimmed = core.screen()[0].clone();
    let untrimmed = core.row_untrimmed(0).expect("row 0 exists");
    let trimmed_chars = trimmed.chars().count();
    println!(
        "row 0: screen() = {trimmed:?} ({trimmed_chars} chars); row_untrimmed() = {} columns",
        untrimmed.len()
    );

    assert_eq!(
        untrimmed.len(),
        20,
        "the untrimmed row must have one entry per column"
    );
    assert_eq!(
        trimmed_chars, 4,
        "screen() should hold four characters: 漢 字 a b"
    );
    // The cursor is a COLUMN. Two wide characters plus two narrow ones occupy six columns, and
    // that is the number a gap must be computed against.
    assert_eq!(
        core.cursor().1,
        6,
        "the cursor should be at column 6 after two wide and two narrow characters"
    );
    assert_ne!(
        trimmed_chars as u16,
        core.cursor().1,
        "if these agreed, this test would not be demonstrating anything"
    );
    let occupied = 1 + untrimmed
        .iter()
        .rposition(|c| *c != ' ' && *c != '\0')
        .expect("the row has content");
    assert_eq!(
        occupied, 6,
        "the untrimmed row must locate the last occupied COLUMN: {untrimmed:?}"
    );
}

// -------------------------------------------------------------------------------------------
// A1 / A13 — a real registry session, a real child
// -------------------------------------------------------------------------------------------

#[cfg(windows)]
mod session {
    use super::*;

    use manifoldd::registry::{teardown, Registry, Session};
    use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
    use manifoldd::spawn::{ProcessSpawner, SessionSpawner, SpawnSpec};
    use protocol::daemon_msg::TeardownOutcome;

    /// Everything a test spawns is torn down here, whatever the assertions did. Same shape as
    /// `daemon_2_4.rs`'s `Live`.
    struct LiveSession {
        registry: Registry,
        id: protocol::daemon_msg::SessionId,
    }

    impl LiveSession {
        fn start(spawner: &dyn SessionSpawner, program: &str) -> Self {
            let registry = Registry::new();
            let info = registry
                .create(
                    spawner,
                    &SpawnSpec {
                        program: program.into(),
                        args: vec![],
                        cwd: None,
                        size: TermSize::new(24, 80),
                    },
                )
                .expect("spawning the session");
            LiveSession {
                registry,
                id: info.id,
            }
        }

        fn session(&self) -> Arc<Session> {
            self.registry.get(self.id).expect("the session")
        }
    }

    impl Drop for LiveSession {
        fn drop(&mut self) {
            if let Some(session) = self.registry.get(self.id) {
                teardown(&session, None);
            }
        }
    }

    /// Wait until **both** of the assembly's pumps have made progress: the input-state pump has
    /// applied output bytes, and the grid has rendered something visible.
    ///
    /// **This helper was itself the sixth flake, and the irony is the point.** Its doc explained one
    /// half of the lesson — *not* `output_bytes > 0`, because the first version of it returned after
    /// 16 bytes of cursor-mode escapes with the grid legitimately still blank — and I then copied it
    /// as the *model* for fixing the bridge half's cross-pump races without noticing it fails the
    /// other half of its own lesson. It waited on the **grid** while every caller went on to assert
    /// the **input-state pump's** counters. Two subscribers, two pumps, two independent thread
    /// schedules.
    ///
    /// Reproduced by the orchestrator on a first unloaded `cargo test --workspace`:
    /// `Observed { events_applied: 0, output_bytes: 0, pump_ticks: 0, … }`. **`pump_ticks: 0` is the
    /// tell** — not a counter running behind, but a pump thread that had not been scheduled once,
    /// while the grid's thread had already rendered the shell banner.
    ///
    /// So it now waits for progress in **each** component a caller is about to read, which is the
    /// rule the whole sweep was supposed to enforce:
    /// - `output_bytes >= 1` and `pump_ticks >= 1` — the input-state pump ran *and* applied;
    /// - a non-whitespace row — the grid pump ran and rendered.
    fn wait_for_observing_and_rendered(session: &Arc<Session>) {
        let monitor = session.input_state().expect("the assembly");
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let observed = monitor.observed();
            let rendered = monitor
                .grid_snapshot()
                .rows
                .iter()
                .any(|r| r.chars().any(|c| !c.is_whitespace()));
            if observed.output_bytes >= 1 && observed.pump_ticks >= 1 && rendered {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "in 30s the assembly did not both observe and render: {:?}, liveness {:?}, grid {:?}",
            monitor.observed(),
            monitor.liveness(),
            monitor.grid_snapshot()
        );
    }

    /// **Ruling R1's acceptance.** Nothing on trunk constructed a grid or a scanner for a live
    /// registry session; this is the test that fails if that wiring is removed.
    #[test]
    fn a_live_registry_session_owns_the_assembly_and_observes_its_real_child() {
        let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning");
        println!("pinned host: {pinned}");
        let live = LiveSession::start(&spawner, "cmd.exe");
        let session = live.session();
        // The instrument check before any verdict. Liveness in this daemon comes from the wait
        // thread and from nothing else (`spawn/mod.rs` constraint 4), so that is what is read here
        // rather than a handle probe — and the output assertion below is the stronger evidence
        // anyway: a session that produced bytes exists.
        assert!(
            session.is_running(),
            "the child is not running, so nothing below measures anything"
        );

        let monitor = session
            .input_state()
            .expect("a PTY-backed session must own an input-state assembly");
        wait_for_observing_and_rendered(&session);

        let observed = monitor.observed();
        println!("live cmd.exe session: {observed:?}");
        assert!(observed.events_applied >= 1, "{observed:?}");
        assert!(observed.output_bytes >= 1, "{observed:?}");
        assert!(observed.pump_ticks >= 1, "{observed:?}");
        assert_eq!(observed.missed, 0, "{observed:?}");

        let report = monitor.report();
        println!("live report: {report:?}");
        assert!(
            report.liveness.permits_verdict(),
            "a live child with output flowing was not vouched for: {:?}",
            report.liveness
        );
        // The grid was fed from the same session, through its own subscription.
        let snapshot = monitor.grid_snapshot();
        let rendered: String = snapshot.rows.join("\n");
        println!("grid:\n{rendered}");
        assert!(
            rendered.chars().any(|c| !c.is_whitespace()),
            "the grid rendered nothing from a session that produced {} bytes",
            observed.output_bytes
        );

        // A13's default box: `cmd.exe` has no shell integration, and the honest reading is a
        // measured `Uninstrumented` rather than a silence.
        let reading = monitor.instrumentation();
        println!("cmd.exe instrumentation: {reading:?}");
        assert_eq!(
            reading.state(),
            Some(InstrumentationState::Uninstrumented),
            "{reading:?}"
        );
        // **Round 2 changed which refusal this is, and left the activity alone.** Round 1 had
        // nothing that could classify an uninstrumented shell at all. Round 2 does — see
        // `input_state_detect_2_9b.rs`, where a real `cmd.exe` prompt reaches `AtPrompt` once it has
        // settled — but this read happens as soon as bytes arrive, so rec 11.3(c)'s latch refuses
        // first. That the *earliest* honest answer about a real shell is still `Unknown` is the
        // assertion worth keeping here; the settled verdict is the other file's.
        assert_eq!(
            report.activity,
            SessionActivity::Unknown,
            "a session read at its first output byte cannot have settled: {report:?}"
        );
        assert!(
            matches!(report.basis, Basis::NotSettledYet { .. }),
            "{report:?}"
        );
    }

    /// A13, on the shell the ruling is actually about.
    #[test]
    fn an_uninstrumented_powershell_session_reads_uninstrumented_not_unknown() {
        let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning");
        println!("pinned host: {pinned}");
        let live = LiveSession::start(&spawner, "powershell.exe");
        let session = live.session();
        let monitor = session.input_state().expect("the assembly");
        wait_for_observing_and_rendered(&session);

        // PowerShell takes a moment to draw a prompt; wait for the *capability* question to be
        // answerable rather than reading it at an arbitrary instant.
        let deadline = Instant::now() + Duration::from_secs(30);
        while monitor.instrumentation().state().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let reading = monitor.instrumentation();
        println!("powershell instrumentation: {reading:?}, {:?}", monitor.observed());
        assert_eq!(
            reading.state(),
            Some(InstrumentationState::Uninstrumented),
            "a bare PowerShell must be measured as uninstrumented, not left unmeasured: {reading:?}"
        );
    }

    /// Teardown parity, A17: the assembly's threads are stopped and **say** they stopped, and the
    /// session's model stays readable afterwards.
    #[test]
    fn teardown_stops_the_assembly_and_the_pump_reports_that_it_exited() {
        let (spawner, _pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning");
        let live = LiveSession::start(&spawner, "cmd.exe");
        let session = live.session();
        let monitor = Arc::clone(session.input_state().expect("the assembly"));
        wait_for_observing_and_rendered(&session);
        assert!(!monitor.observed().pump_exited, "the pump stopped early");

        let started = Instant::now();
        let t = teardown(&session, None);
        let elapsed = started.elapsed();
        println!("teardown: {t:?} in {elapsed:?}");
        assert!(
            elapsed < Duration::from_secs(2),
            "teardown took {elapsed:?}; the under-2s kill acceptance still has to hold with the \
             assembly wired in"
        );
        // **Assert what this suite changed.** Inserting a step at the top of `teardown` could have
        // flattened every outcome into the pessimistic one, and none of the assertions below would
        // notice — which is precisely the 2.4 shape, where a suite that did not assert what it
        // changed let a dead cooperative-stop chain pass 416 green tests. `kill` is force-only by
        // definition, so `Forced` is the outcome this call must produce.
        assert_eq!(
            t.outcome,
            TeardownOutcome::Forced,
            "the new stop step changed the outcome shape: {t:?}"
        );
        let observed = monitor.observed();
        assert!(
            observed.pump_exited,
            "teardown left the input-state pump running: {observed:?}"
        );
        assert!(matches!(
            monitor.liveness(),
            Liveness::MonitorStopped { .. }
        ));
        assert_eq!(monitor.report().activity, SessionActivity::Unknown);
        // The child is gone, read from the one writer of session state. **Process-tree reaping is
        // NOT re-earned here** — it is 2.3's and 2.4's acceptance, unchanged by this task, and
        // `daemon_2_4.rs` owns the orphan sweep. What is new here is the thread claim above.
        assert!(!session.is_running(), "the child outlived teardown: {t:?}");
        assert!(matches!(
            session.info().state,
            protocol::daemon_msg::SessionState::Terminated { .. }
        ));
    }

    /// **C7: a PTY session is never reachable in the registry without its assembly.**
    ///
    /// The invariant `Session::input_state`'s doc states, checked by a **concurrent observer** rather
    /// than by the creating thread, because the creating thread cannot see its own window. A watcher
    /// polls `Registry::get` in a tight loop while five real sessions are created, and counts any
    /// session it can reach that has a terminal but no assembly.
    ///
    /// **Why a sampling observer is a legitimate instrument here**, given this file's own history
    /// with races: the direction of its error is safe. A missed window makes it pass when it should
    /// fail — so a green result is weak evidence — but it cannot invent a violation. So the test is
    /// paired with a measured hit rate under the old ordering, and that measurement is the real proof:
    /// with the insert before the attach it reports **hundreds** of violations per run (see the
    /// report's bite row N8), because `InputState::attach` spawns two threads inside the window while
    /// the watcher samples every few microseconds. A window that wide cannot be missed.
    ///
    /// The instrument check comes first: a watcher that reached zero sessions proves nothing.
    #[test]
    fn a_pty_session_is_never_reachable_before_its_assembly_is_attached() {
        const CREATES: u64 = 5;
        let (spawner, _pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning");
        let registry = Arc::new(Registry::new());
        let stop = Arc::new(AtomicBool::new(false));
        let samples = Arc::new(AtomicU64::new(0));
        let violations = Arc::new(AtomicU64::new(0));

        let watcher = {
            let registry = Arc::clone(&registry);
            let stop = Arc::clone(&stop);
            let samples = Arc::clone(&samples);
            let violations = Arc::clone(&violations);
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    for raw in 1..=CREATES {
                        if let Some(session) = registry.get(protocol::daemon_msg::SessionId(raw)) {
                            samples.fetch_add(1, Ordering::Relaxed);
                            if session.terminal().is_some() && session.input_state().is_none() {
                                violations.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                }
            })
        };

        let mut ids = Vec::new();
        for _ in 0..CREATES {
            let info = registry
                .create(
                    &spawner,
                    &SpawnSpec {
                        program: "cmd.exe".into(),
                        args: vec![],
                        cwd: None,
                        size: TermSize::new(24, 80),
                    },
                )
                .expect("spawning the session");
            ids.push(info.id);
        }
        stop.store(true, Ordering::Relaxed);
        watcher.join().expect("the watcher panicked");

        // **Tear down before asserting**, so a failure cannot leave five `cmd.exe` children behind
        // for the rest of the suite.
        for id in &ids {
            if let Some(session) = registry.get(*id) {
                teardown(&session, None);
            }
        }

        let samples = samples.load(Ordering::Relaxed);
        let violations = violations.load(Ordering::Relaxed);
        println!(
            "watcher took {samples} samples across {CREATES} creates, {violations} violations"
        );
        assert!(
            samples > 0,
            "the watcher never reached a single session, so it observed nothing and this test \
             proves nothing"
        );
        assert_eq!(
            violations, 0,
            "a session was reachable through the registry with a terminal and no assembly, in \
             {violations} of {samples} samples: a client that lost that race would read \"no \
             terminal to monitor\" about a PTY session"
        );
    }

    /// `Name|CreationDate` for a pid, or the empty string if nothing is there.
    ///
    /// An **external** check, deliberately: it reads the OS process table rather than any handle
    /// this program holds, which is spike 2.2 §1's lesson — that orphan outlived every handle
    /// involved. The creation time is what makes it an *identity* rather than a pid, because Windows
    /// reuses pids. Same instrument `daemon_2_4.rs` uses for the same reason.
    fn process_identity(pid: u32) -> String {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}' -ErrorAction \
                     SilentlyContinue; if ($p) {{ \"$($p.Name)|$($p.CreationDate.Ticks)\" }} \
                     else {{ '' }}"
                ),
            ])
            .output()
            .expect("running the process query");
        assert!(
            out.status.success(),
            "the query itself failed, so its answer means nothing: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn await_gone(pid: u32, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let now = process_identity(pid);
            if now.is_empty() || Instant::now() >= deadline {
                return now;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// **The measurement C7's shape turns on: is orphan safety independent of when the session is
    /// inserted into the registry map?**
    ///
    /// This reproduces exactly the state a panic between the spawn and the insert leaves behind —
    /// a spawned child, every handle owned by locals that unwinding will drop, and **nothing in the
    /// map that `drain_all` could reach**. If the child survives that, then moving the insert after
    /// the assembly attach would introduce an orphan path, and no-orphan is a merged hard acceptance
    /// from 2.3/2.4. If it does not survive, orphan safety never depended on the insert order.
    ///
    /// The mechanism, from `spawn/windows.rs:189` and `spawn/pty/windows.rs:1302`: every session's
    /// job object is created with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and the job handle lives
    /// inside the `SessionControl` that `Spawned` owns — so dropping it closes the last handle and
    /// the OS takes the tree. **`KILL_ON_JOB_CLOSE` only *initiates* termination** (see that file's
    /// own note), which is why this waits rather than sampling once.
    #[test]
    fn dropping_a_spawned_session_before_it_is_registered_leaves_no_process() {
        let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning");
        println!("pinned host: {pinned}");
        let spawned = spawner
            .spawn(&SpawnSpec {
                program: "cmd.exe".into(),
                args: vec![],
                cwd: None,
                size: TermSize::new(24, 80),
            })
            .expect("spawning");
        let pid = spawned.pid;
        let host = spawned
            .terminal
            .as_ref()
            .and_then(|t| t.info().console_host_pid);

        // The positive control. Without it, "the child is gone" is also what a spawner that produced
        // nothing reports, and this test would pass for the wrong reason.
        let child_before = process_identity(pid);
        assert!(
            !child_before.is_empty(),
            "the child was never running, so its absence below proves nothing"
        );
        let host_before = host.map(process_identity);
        println!("before the drop: child {pid} = {child_before:?}, host {host:?} = {host_before:?}");

        // Exactly what unwinding `Registry::create` does to its locals at that point: the control
        // Arc, the exit waiter and the terminal Arc all go, with no registry entry anywhere.
        drop(spawned);

        let child_after = await_gone(pid, Duration::from_secs(10));
        assert!(
            child_after.is_empty(),
            "child {pid} outlived a session that was never registered: {child_after:?} — orphan \
             safety therefore DOES depend on the insert happening before anything that can fail"
        );
        if let Some(host) = host {
            let host_after = await_gone(host, Duration::from_secs(10));
            assert!(
                host_after.is_empty(),
                "console host {host} outlived an unregistered session: {host_after:?}"
            );
            println!("after the drop: child gone, console host {host} gone");
        } else {
            // Disclosed rather than silently skipped: a session whose console host was never
            // identified was never adopted into the job, so this arm proves less.
            println!("after the drop: child gone; no console host was identified for this session");
        }
    }

    /// A session with no terminal has no assembly, and that `None` means exactly one thing — see
    /// the field's docs. An attach failure fails the create instead.
    #[test]
    fn a_pipe_exec_session_has_no_assembly_and_that_is_not_a_degradation() {
        let live = LiveSession::start(&ProcessSpawner, env!("CARGO_BIN_EXE_manifoldd-test-child"));
        let session = live.session();
        assert!(session.terminal().is_none());
        assert!(
            session.input_state().is_none(),
            "a pipe-exec session cannot have an assembly: there is no event stream to attach to"
        );
        // And stopping it is a no-op rather than a panic, because teardown calls it unconditionally.
        session.stop_input_state();
    }
}
