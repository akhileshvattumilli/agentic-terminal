//! Task 2.9b **round 2** acceptances: the layered rule, the computed band, and the corpora.
//!
//! Round 1 proved the pipeline is alive. This file is about whether its verdicts are right, which
//! is a different claim and was gated separately for that reason (decision D6).
//!
//! Three kinds of test, and the split is deliberate:
//!
//! - **Pure-rule tests** drive [`classify`] against constructed [`Evidence`]. They can build
//!   disagreements a live session cannot be made to produce on demand — an OSC 133 phase that
//!   contradicts a text match, for instance — which is what acceptance A10 requires: *the test must
//!   construct the disagreement, not merely observe agreement.*
//! - **Live-pipeline tests** drive a real [`Bridge`] with a real reader thread and real traffic,
//!   through the real pump, and assert on [`InputState::report`]. They are what says the pure rule
//!   is actually wired to the screen and the clock.
//! - **Corpus tests** score the recognizers against committed artifacts: the non-prompt corpus
//!   decision D3 makes a hard acceptance, and the replay casts of decision D7.
//!
//! # Every quiescence assertion in this file answers the same question first
//!
//! *"The session was quiet" is produced by a waiting program, by a computing program, and by a
//! capture path that is dead.* So no test here reads a verdict off a wait. Each one asserts the
//! **read numbers** that say which of the three it is looking at: `pump_ticks` and `events_applied`
//! for "we are observing", `output_bytes` for "the session spoke at all", `quiescence.quiet_ms` for
//! how long ago, and `parking.parked` for "the gates the text layer sits behind actually passed".
//! A test that asserted only the final activity would pass identically if every gate above the text
//! layer had refused — which is the shape that let a dead cooperative-stop chain pass 416 green
//! tests on this project.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use manifoldd::input_state::{
    classify, Basis, ChildProbe, Confidence, Evidence, InputState, InputStateReport, Liveness,
    SessionActivity, HEARTBEAT_POLL, QUIET_BAND,
};
use manifoldd::osc133::Phase;
use manifoldd::spawn::pty::bridge::{Bridge, RawReader, RawWriter};
use manifoldd::spawn::pty::PtyEvent;
use manifoldd::vt_grid::{GridCore, VtGrid};
use manifoldd::wedge_detectors::{first_wedge, prompt_tail_verdict, PromptTail, Wedge};
use protocol::daemon_msg::TermSize;

const SCROLLBACK: usize = 64;
const SIZE: TermSize = TermSize { rows: 24, cols: 80 };

/// How long a test will wait for something the pump has to do.
///
/// **Direction: an upper bound on patience, and it must clear [`QUIET_BAND`] with room.** A bound
/// below the band would make every settle-dependent assertion a race that fails under load, and a
/// timeout here is reported with the observed counters rather than as a bare verdict.
const PATIENCE: Duration = Duration::from_millis(QUIET_BAND.as_millis() as u64 * 3 + 4000);

// -------------------------------------------------------------------------------------------
// A real capture path the test feeds by hand
// -------------------------------------------------------------------------------------------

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
                // Park rather than report EOF: spike 2.2 §7 G1's shape, and it keeps the session
                // "alive with nothing to say", which is the state every test here is about.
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
            "input-state-detect-2-9b",
            Box::new(FedReader {
                chunks,
                stop: Arc::clone(&stop),
            }),
            Arc::new(SinkWriter::default()) as Arc<dyn RawWriter>,
            SIZE,
            64 * 1024,
            false,
        )
        .expect("starting the bridge");
        Harness { bridge, feed, stop }
    }

    fn say(&self, bytes: &[u8]) {
        self.feed.send(bytes.to_vec()).expect("feeding the reader");
    }

    fn attach(&self) -> InputState {
        let grid =
            VtGrid::attach(self.bridge.subscribe(), SIZE, SCROLLBACK).expect("attaching the grid");
        InputState::from_parts(Box::new(self.bridge.subscribe()), grid, always_alive())
            .expect("attaching the assembly")
    }

    /// Attach with a source the test can park, so a queue overflow can be produced on demand
    /// instead of raced for. Same seam and same reasoning as round 1's dead-reader arm.
    fn attach_parkable(&self) -> (InputState, Park) {
        let grid =
            VtGrid::attach(self.bridge.subscribe(), SIZE, SCROLLBACK).expect("attaching the grid");
        let park = Park {
            flag: Arc::new(AtomicBool::new(false)),
            entered: Arc::new(AtomicU64::new(0)),
        };
        let source = Parkable {
            inner: self.bridge.subscribe(),
            parked: Arc::clone(&park.flag),
            entered: Arc::clone(&park.entered),
        };
        let monitor = InputState::from_parts(Box::new(source), grid, always_alive())
            .expect("attaching the assembly");
        (monitor, park)
    }

    /// Overflow this module's 256-deep subscriber queue **deterministically**: park the pump, publish
    /// far past the queue depth, then let it drain.
    ///
    /// Resize markers rather than output, because a resize carries no OSC 133 mark — so the hole is
    /// guaranteed not to re-anchor the phase by accident, which is the whole property under test.
    fn overflow(&self, park: &Park, monitor: &InputState) {
        park.engage(monitor);
        for i in 0..600u64 {
            self.bridge
                .publisher
                .resize_under_lock(TermSize::new(2 + (i % 20) as u16, 40), |_| Ok(()))
                .expect("publishing a resize marker");
        }
        park.release();
    }
}

/// This module's subscription, with a switch that parks the pump inside `recv_timeout`.
struct Parkable {
    inner: manifoldd::spawn::pty::EventStream,
    parked: Arc<AtomicBool>,
    entered: Arc<AtomicU64>,
}

/// How long one parked call may hold the pump. Bounded deliberately: `InputState::stop` joins its
/// pump, so with no cap an assertion that fails while parked would hang in `Drop` instead of
/// failing. Far above `HEARTBEAT_MAX_AGE`, far below any test-level timeout.
const MAX_PARK: Duration = Duration::from_secs(20);

impl manifoldd::input_state::EventSource for Parkable {
    fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError> {
        let at = Instant::now();
        if self.parked.load(Ordering::SeqCst) {
            self.entered.fetch_add(1, Ordering::SeqCst);
        }
        while self.parked.load(Ordering::SeqCst) && at.elapsed() < MAX_PARK {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.inner.recv_timeout(timeout)
    }

    fn lagged(&self) -> u64 {
        self.inner.lagged()
    }
}

struct Park {
    flag: Arc<AtomicBool>,
    /// Times the pump has arrived at `recv_timeout` and found the switch on. **A positive
    /// instrument**: written by the pump thread itself on the way in, so a non-zero read *is* the
    /// proof that it is parked. "The tick counter stopped moving" does not establish that, because a
    /// descheduled pump also stops ticking.
    entered: Arc<AtomicU64>,
}

impl Park {
    fn engage(&self, monitor: &InputState) {
        let before = self.entered.load(Ordering::SeqCst);
        self.flag.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if self.entered.load(Ordering::SeqCst) > before {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!(
            "the pump never parked, so nothing was starved: {:?}",
            monitor.observed()
        );
    }

    fn release(&self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.bridge.shutdown();
    }
}

fn always_alive() -> ChildProbe {
    Box::new(|| true)
}

/// Wait until `done`, or fail with everything observed. Never returns a verdict read off a bare
/// timeout: the caller asserts on numbers afterwards either way.
fn until<F>(monitor: &InputState, what: &str, done: F) -> InputStateReport
where
    F: Fn(&InputStateReport) -> bool,
{
    let deadline = Instant::now() + PATIENCE;
    let mut last = monitor.report();
    while Instant::now() < deadline {
        last = monitor.report();
        if done(&last) {
            return last;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "timed out after {PATIENCE:?} waiting for {what}\n  report: {last:?}\n  observed: {:?}",
        monitor.observed()
    );
}

/// Wait for the session to have spoken, gone quiet for a full band, and been latched settled — the
/// precondition every text-layer assertion needs.
///
/// **The instrument check is inside the helper**, so no caller can assert a verdict without it: it
/// requires `output_bytes > 0` and `pump_ticks > 0`, i.e. the session really spoke and this module
/// really ran, before it will report the session settled.
fn settle(monitor: &InputState, what: &str) -> InputStateReport {
    let report = until(monitor, &format!("{what} to settle"), |r| {
        r.quiescence.settled && r.quiescence.is_quiet
    });
    let observed = monitor.observed();
    assert!(
        observed.output_bytes > 0 && observed.pump_ticks > 0,
        "the session was reported settled without this module having observed output: {observed:?}"
    );
    assert!(
        report.liveness.permits_verdict(),
        "settled but not vouched for: {:?}",
        report.liveness
    );
    report
}

// -------------------------------------------------------------------------------------------
// A14 — the negative fixture and the bare prompt, through the whole live pipeline
// -------------------------------------------------------------------------------------------

/// The negative fixture, verbatim from `daemon/spikes/input-state-2.9a.md` §5: a program that
/// prints a partial line, parks its cursor one past the colon, and then does real work silently.
const BUSY_QUIET: &[u8] = b"Working: ";

/// **A14, first half. The single most important assertion in this file.**
///
/// A busy silent program must never read as `AwaitingInput`. The spike measured that `busyquiet` and
/// a `password` wedge are identical on six of nine signals — quiet interval, child alive, cursor
/// gap, parked-past-a-partial-line, damage rows and OSC 133 availability — so this arm passes
/// through **every** gate the wedge arms pass through and is separated only at the text layer.
///
/// That is why the assertions below are on `basis` and on the parking numbers rather than only on
/// the activity. `Unknown` is also what this module reports when the capture path is dead, when the
/// session has not settled, and when the cursor is not parked; a test that only checked the
/// activity would pass for any of those reasons and would still pass with every recognizer deleted.
/// [`Basis::NoAuthoritativeSignal`] is reachable *only* by getting all the way to the text layer and
/// having nothing claim the row.
#[test]
fn a_busy_silent_program_is_never_awaiting_input() {
    let h = Harness::new();
    let monitor = h.attach();
    h.say(BUSY_QUIET);
    let report = settle(&monitor, "the busy-quiet fixture");

    println!("busyquiet: {report:?}");
    // The gates above the text layer all passed — this is the "it reached the text layer" proof.
    let parking = report.parking.expect("a parking read on a live screen");
    assert!(
        parking.parked,
        "the fixture did not reproduce the shape it exists to reproduce: the cursor is not parked \
         past a partial line, so this arm never reached the text layer and its Unknown would be \
         the wrong Unknown: {parking:?}"
    );
    // `Working:` is eight written columns and the cursor is one past it. **The trailing space of
    // `Working: ` is not a written cell**: an erased cell and a cell holding a space are the same
    // thing to the grid, which is the ambiguity `screen()`'s trimming deliberately collapses and the
    // reason rec 11.7 accepts a signed gap in `{0, 1}` rather than requiring zero. The spike
    // measured `cursor_gap = 1` on this arm too.
    assert_eq!(parking.text_cols, 8, "{parking:?}");
    assert_eq!(parking.gap, 1, "cursor one past the colon: {parking:?}");
    assert!(
        report.quiescence.quiet_ms.expect("output was observed") >= QUIET_BAND.as_millis() as u64
    );

    // And the verdict, with the reason that proves which layer produced it.
    assert_eq!(report.activity, SessionActivity::Unknown, "{report:?}");
    assert_eq!(report.confidence, Confidence::Insufficient, "{report:?}");
    assert_eq!(
        report.basis,
        Basis::NoAuthoritativeSignal,
        "the negative fixture must be refused BY THE TEXT LAYER, not by a gate above it: {report:?}"
    );
}

/// **A14, second half, and the roadmap's explicit bare-prompt acceptance:** an idle shell at a
/// prompt is distinguishable from both running and awaiting.
///
/// Distinguishable in the strong sense — all three of the activity, the confidence and the basis
/// differ from the negative fixture above, on a screen that is identical in every structural
/// signal. This is the one thing the spike's D7 recognizer buys and the reason decision D3 ruled it
/// ships.
#[test]
fn an_idle_shell_at_a_prompt_is_at_prompt_and_not_running_or_awaiting() {
    let h = Harness::new();
    let monitor = h.attach();
    // A real `cmd.exe` prompt shape. The trailing `ESC[1C` is what ConPTY actually emits for a
    // prompt's trailing space, which is why the parked gap below is 1 rather than 0 — the cell is
    // genuinely unwritten. Rec 11.7.
    h.say(b"C:\\dev\\manifold>\x1b[1C");
    let report = settle(&monitor, "the idle prompt");

    println!("cmd-idle: {report:?}");
    let parking = report.parking.expect("a parking read");
    assert_eq!(
        parking.gap, 1,
        "ConPTY's cursor-forward leaves the trailing cell unwritten; a detector requiring gap == 0 \
         would miss almost every real prompt: {parking:?}"
    );
    assert!(parking.parked);

    assert_eq!(report.activity, SessionActivity::AtPrompt, "{report:?}");
    assert_eq!(
        report.confidence,
        Confidence::Heuristic,
        "an uninstrumented shell can only be heuristic; claiming Osc133 here would be a lie about \
         where the answer came from: {report:?}"
    );
    assert_eq!(report.basis, Basis::PromptTail, "{report:?}");
    assert_ne!(report.activity, SessionActivity::Running);
    assert!(!matches!(
        report.activity,
        SessionActivity::AwaitingInput { .. }
    ));
}

/// **A9, live.** Each wedge is recognised through the whole pipeline, on its own session.
///
/// One session per wedge rather than one session driven through all four: a shared screen would let
/// an earlier match satisfy a later assertion through leftover state, and **A9 requires one test per
/// recognizer rather than one test for the set** — two guards that each pass only because the other
/// catches every fixture are only found by mutating each alone.
fn a_wedge_reaches_awaiting_input(wedge: Wedge, bytes: &[u8]) {
    let h = Harness::new();
    let monitor = h.attach();
    h.say(bytes);
    let report = settle(&monitor, wedge.name());
    println!("{}: {report:?}", wedge.name());
    // The gates above the text layer passed, so the verdict below came from the text.
    let parking = report.parking.expect("a parking read");
    assert!(parking.parked, "{}: {parking:?}", wedge.name());
    assert_eq!(
        report.activity,
        SessionActivity::AwaitingInput { wedge },
        "{} did not reach AwaitingInput: {report:?}",
        wedge.name()
    );
    assert_eq!(report.confidence, Confidence::Heuristic);
    assert_eq!(report.basis, Basis::WedgeText(wedge));
}

#[test]
fn the_password_wedge_is_recognised_live() {
    a_wedge_reaches_awaiting_input(Wedge::Password, b"Password:");
}

#[test]
fn the_confirm_wedge_is_recognised_live() {
    a_wedge_reaches_awaiting_input(Wedge::ConfirmYesNo, b"Proceed? [y/N]");
}

#[test]
fn the_pager_wedge_is_recognised_live() {
    a_wedge_reaches_awaiting_input(Wedge::Pager, b"-- More (14%) --");
}

#[test]
fn the_press_any_key_wedge_is_recognised_live() {
    a_wedge_reaches_awaiting_input(Wedge::PressAnyKey, b"Press any key to continue . . .");
}

// -------------------------------------------------------------------------------------------
// A6 — the two argued rules, each with its own test
// -------------------------------------------------------------------------------------------

/// **A6, first half — rec 11.3(b), graded *argued* and called the gate's strongest argued item.**
///
/// *"Not quiet"* is absence of evidence for `AwaitingInput`. It is **not** evidence of `Running`: a
/// program can print a line and block on a read on its very next instruction. Reporting `Running`
/// there is the false calm that hides a wedged password prompt, and it is what a three-state module
/// would have been forced to do.
///
/// The arm: settle a session at a prompt — so the *only* thing standing between it and a verdict is
/// the quiet gate — then keep it talking for longer than a full band and sample throughout. Every
/// sample must be `Unknown` with [`Basis::RecentOutput`], and **never** `Running`.
///
/// Two instrument checks make the green mean something:
///
/// - `noisy_samples` is asserted as a **read number** with a lower bound, so an arm that sampled
///   zero times cannot pass. `agent-workflow.md` §6's floor rule: "at least something happened" is
///   replaced by an assertion on a number.
/// - The session is proven to have reached `AtPrompt` **before** the noise and again **after** it.
///   Without the "after", a rule that simply never produced a verdict would satisfy the middle.
#[test]
fn not_quiet_is_never_evidence_of_running() {
    let h = Harness::new();
    let monitor = h.attach();
    h.say(b"C:\\dev\\manifold>\x1b[1C");
    let before = settle(&monitor, "the prompt before the noise");
    assert_eq!(
        before.activity,
        SessionActivity::AtPrompt,
        "the arm must start from a session that DOES reach a verdict, or the refusals below prove \
         nothing: {before:?}"
    );

    // Talk for longer than a band, in bites well under it, so quiescence never completes.
    //
    // **The noise repaints the same prompt row rather than appending to it**, and that is the point
    // of the arm rather than a convenience: the screen stays in the state that *would* produce
    // `AtPrompt`, so the only thing standing between the module and a verdict is the quiet gate.
    // Appending dots would have moved the row's last character off `>` and the refusals below would
    // have been the text layer's, not rec 11.3(b)'s — which is exactly what the first run of this
    // test did, and it is why the assertion is on the basis and not only on the activity. A program
    // redrawing its prompt while it works is also the realistic shape.
    let noise_for = QUIET_BAND + QUIET_BAND / 2;
    let started = Instant::now();
    let mut noisy_samples = 0u32;
    let mut max_quiet_seen = 0u64;
    while started.elapsed() < noise_for {
        h.say(b"\rC:\\dev\\manifold>\x1b[1C");
        std::thread::sleep(QUIET_BAND / 8);
        let r = monitor.report();
        // Only samples where the module has actually seen the recent output count: a sample taken
        // before the pump applied the byte is a sample of the previous state, not a counter-example.
        if let Some(q) = r.quiescence.quiet_ms {
            if q < QUIET_BAND.as_millis() as u64 {
                noisy_samples += 1;
                max_quiet_seen = max_quiet_seen.max(q);
                assert_ne!(
                    r.activity,
                    SessionActivity::Running,
                    "a session that merely produced output recently was reported as RUNNING; that \
                     is rec 11.3(b)'s false calm: {r:?}"
                );
                assert_eq!(
                    r.activity,
                    SessionActivity::Unknown,
                    "not-quiet must be Unknown, and the prompt text is still on the screen so a \
                     rule that skipped the quiet gate would report AtPrompt: {r:?}"
                );
                assert!(
                    matches!(r.basis, Basis::RecentOutput { .. }),
                    "the refusal must name the quiet gate as its reason: {r:?}"
                );
            }
        }
    }
    // The instrument: this arm observed something.
    assert!(
        noisy_samples >= 8,
        "only {noisy_samples} non-quiet samples were taken over {noise_for:?}, so this arm barely \
         exercised the rule it exists to test"
    );
    println!("not-quiet samples: {noisy_samples}, longest quiet interval seen {max_quiet_seen} ms");

    // And it recovers, which is what says the refusal was the quiet gate and not a wedged rule.
    let after = until(&monitor, "the prompt to be re-reported once quiet", |r| {
        r.activity == SessionActivity::AtPrompt
    });
    assert_eq!(after.basis, Basis::PromptTail, "{after:?}");
}

/// **A6, second half — rec 11.3(c), graded *measured once, in an uncommitted pass*.**
///
/// A session that has never been observed quiet is `Unknown`, and the reason it gives is
/// [`Basis::NotSettledYet`] rather than "I looked and found nothing". The two are the difference
/// between absence of evidence and evidence of absence, and A16 requires the module to name which
/// one it is in.
///
/// The arm feeds **nothing at all** and waits more than two full bands. The load-bearing detail is
/// that `quiet_ms` is `None`: a session with no output has been silent for its whole life, so an
/// implementation that computed quiescence at read time would find this session *maximally* quiet
/// and proceed. Rec 11.3(c) is the rule that stops it, and this is the state that distinguishes it
/// from rec 11.3(b)'s.
///
/// **Both directions are asserted in one test on purpose** (`agent-workflow.md` §8: prove the
/// before-state): after the refusal, the same session is fed output and settles, and the basis
/// moves off `NotSettledYet`. A latch that was simply always false would satisfy the first half.
#[test]
fn a_session_that_has_never_been_quiet_is_unknown() {
    let h = Harness::new();
    let monitor = h.attach();

    // Long enough that a read-time quiescence computation would certainly have fired.
    std::thread::sleep(QUIET_BAND * 2);
    let report = monitor.report();
    let observed = monitor.observed();
    println!("never-spoken session: {report:?} / {observed:?}");

    // The instrument first: we really are watching, and the session really said nothing.
    assert!(
        matches!(report.liveness, Liveness::Live { .. }),
        "the refusal below has to come from the settle latch, not from a dead capture path: {:?}",
        report.liveness
    );
    assert_eq!(
        observed.output_bytes, 0,
        "the session spoke, so this is not the case under test: {observed:?}"
    );
    assert!(observed.pump_ticks > 0, "{observed:?}");

    assert_eq!(report.quiescence.quiet_ms, None, "{report:?}");
    assert!(!report.quiescence.settled, "{report:?}");
    assert_eq!(report.activity, SessionActivity::Unknown, "{report:?}");
    assert_eq!(
        report.basis,
        Basis::NotSettledYet { quiet_ms: None },
        "a session that has never spoken must say so, not report a large quiet interval: {report:?}"
    );

    // The other direction: the latch is reachable, so the refusal above was a decision.
    h.say(b"C:\\dev\\manifold>\x1b[1C");
    let after = settle(&monitor, "the same session after it speaks");
    assert!(after.quiescence.settled, "{after:?}");
    assert!(
        !matches!(after.basis, Basis::NotSettledYet { .. }),
        "the settle latch never cleared, so the first half of this test proved nothing: {after:?}"
    );
    assert_eq!(after.activity, SessionActivity::AtPrompt, "{after:?}");
}

// -------------------------------------------------------------------------------------------
// A7 — the slow-start arm, live and NOT replay-based
// -------------------------------------------------------------------------------------------

/// **A7 — ruling R5's slow-start arm. Live, synthetic, and deliberately outside the replay
/// corpus.**
///
/// A replay corpus can never exhibit this: replay reproduces the *recorded* inter-event timings, so
/// a cast recorded on an idle machine will never show the quiescence flip that a slow start
/// produces. That is why this arm exists and why it is not a cast.
///
/// The arm reproduces a startup burst with a long pause **inside** it: a prompt-shaped row is
/// written, then nothing arrives for a large fraction of a full band, then more output arrives. A
/// band that were too small would classify inside that pause. The assertions:
///
/// - **The gap really happened.** `max_quiet_inside` is a read number and is asserted to have
///   reached a stated fraction of the band. An arm that never reached the condition is a green that
///   proves nothing, and this is the assertion that says it did.
/// - **No verdict inside the gap**, over a counted number of samples.
/// - **A verdict afterwards.** So the arm demonstrates the *flip*, not merely a module that never
///   answers.
///
/// # What this arm does NOT prove, stated because the honest version is smaller than it looks
///
/// The pause is a fraction of the band by construction, so "no verdict inside it" follows from the
/// arithmetic. What the arm actually establishes is the other two things: that the module's
/// quiescence measurement tracks a real pause in a real event stream rather than a wall clock from
/// attach, and that the flip happens in the right direction at the right time. **The general
/// property — that no band is large enough — is unprovable and is not claimed here**: a program can
/// pause for a minute. That is exactly why recs 11.3(b) and 11.3(c) are the safety and the constant
/// is not.
#[test]
fn a_slow_start_with_a_long_pause_inside_it_produces_no_verdict_until_it_settles() {
    /// The pause, as a fraction of the band. Below 1 by construction — above it the pause *is*
    /// quiescence and the arm would be testing something else.
    const PAUSE: Duration = Duration::from_millis(QUIET_BAND.as_millis() as u64 * 4 / 5);

    let h = Harness::new();
    let monitor = h.attach();
    // The first half of a startup burst: a prompt-shaped row, complete enough that the text layer
    // WOULD claim it if it were consulted.
    h.say(b"C:\\dev\\manifold>\x1b[1C");
    // Wait for the pump to have applied it, so the pause below is a pause in the module's view and
    // not a pause before it started looking.
    until(&monitor, "the first burst to be applied", |r| {
        r.quiescence.quiet_ms.is_some()
    });

    let mut samples = 0u32;
    let mut max_quiet_inside = 0u64;
    let started = Instant::now();
    while started.elapsed() < PAUSE {
        let r = monitor.report();
        let q = r.quiescence.quiet_ms.expect("output was observed");
        max_quiet_inside = max_quiet_inside.max(q);
        samples += 1;
        assert_eq!(
            r.activity,
            SessionActivity::Unknown,
            "a verdict was read off a pause inside a startup burst: {r:?}"
        );
        std::thread::sleep(HEARTBEAT_POLL);
    }

    // The arm reached the condition it exists to reach — a read number, lower-bounded.
    let reached_fraction = max_quiet_inside as f64 / QUIET_BAND.as_millis() as f64;
    println!(
        "slow-start: {samples} samples inside a {PAUSE:?} pause, longest quiet interval \
         {max_quiet_inside} ms = {reached_fraction:.2} of the band"
    );
    assert!(samples >= 8, "only {samples} samples inside the pause");
    assert!(
        reached_fraction >= 0.6,
        "the pause never became a long silence in the module's own view ({max_quiet_inside} ms, \
         {reached_fraction:.2} of the band), so nothing above was tested against a real gap"
    );

    // The rest of the burst, then the flip.
    h.say(b"\r\nC:\\dev\\manifold>\x1b[1C");
    let after = settle(&monitor, "the burst to finish");
    assert_eq!(
        after.activity,
        SessionActivity::AtPrompt,
        "the arm never flipped, so its refusals above are indistinguishable from a module that \
         never answers: {after:?}"
    );
    assert_eq!(after.basis, Basis::PromptTail, "{after:?}");
}

// -------------------------------------------------------------------------------------------
// A10 — OSC 133 short-circuits, and the disagreement is CONSTRUCTED
// -------------------------------------------------------------------------------------------

/// **A10, pure.** A heuristic that *would* have produced a different verdict does not win.
///
/// The evidence is built by hand because a live session cannot be asked to disagree with itself on
/// demand, and A10 says explicitly that the test must construct the disagreement rather than
/// observe agreement. Two directions, so neither is a coincidence of the enum ordering:
///
/// - phase `Executing` over a row reading `Password:` — the wedge recognizer claims that row, and
///   `Running` must win anyway.
/// - phase `AtPrompt` over the same row — `AtPrompt` must win, with `Confidence::Osc133`.
///
/// And the control, which is the half that makes it a disagreement: with the phase removed and
/// nothing else changed, the heuristic **does** produce the other answer. Without that, both
/// assertions above would also pass for a recognizer that never matched anything.
#[test]
fn an_osc133_phase_is_never_overridden_by_a_heuristic_that_disagrees() {
    let row = row_of("Password:");
    let base = Evidence {
        phase: None,
        phase_anchored: true,
        settled: true,
        quiet_ms: Some(QUIET_BAND.as_millis() as u64 * 2),
        missed: 0,
        cursor_row: Some(row.clone()),
        cursor_col: 9,
    };

    // The control FIRST: the heuristic really would claim this row.
    let (activity, confidence, basis) = classify(&base);
    assert_eq!(
        activity,
        SessionActivity::AwaitingInput {
            wedge: Wedge::Password
        },
        "the control failed: this row is not claimed by any recognizer, so the two assertions \
         below would prove nothing"
    );
    assert_eq!(confidence, Confidence::Heuristic);
    assert_eq!(basis, Basis::WedgeText(Wedge::Password));

    let executing = Evidence {
        phase: Some(Phase::Executing),
        ..base.clone()
    };
    let (activity, confidence, basis) = classify(&executing);
    assert_eq!(
        activity,
        SessionActivity::Running,
        "a wedge recognizer overrode an authoritative OSC 133 phase"
    );
    assert_eq!(confidence, Confidence::Osc133);
    assert_eq!(basis, Basis::Osc133Phase(Phase::Executing));

    let at_prompt = Evidence {
        phase: Some(Phase::AtPrompt),
        ..base.clone()
    };
    let (activity, confidence, basis) = classify(&at_prompt);
    assert_eq!(activity, SessionActivity::AtPrompt);
    assert_eq!(confidence, Confidence::Osc133);
    assert_eq!(basis, Basis::Osc133Phase(Phase::AtPrompt));

    // `Editing` is the second protocol phase that means the same product state, and it must not
    // fall through to the heuristic either.
    let editing = Evidence {
        phase: Some(Phase::Editing),
        ..base
    };
    let (activity, _, basis) = classify(&editing);
    assert_eq!(activity, SessionActivity::AtPrompt);
    assert_eq!(basis, Basis::Osc133Phase(Phase::Editing));
}

/// Each gate in [`classify`], **disabled one at a time by removing only its triggering condition**,
/// with the row held constant at something the text layer would claim.
///
/// This is `agent-workflow.md` §8's third bullet applied to a chain rather than to a single guard:
/// it is not enough to show the final verdict happens, because a chain of five refusals all
/// returning `Unknown` is indistinguishable from one refusal doing all the work. Each row below
/// changes exactly one field of an otherwise-passing evidence set and asserts the specific basis
/// that field is responsible for.
#[test]
fn every_gate_refuses_for_its_own_reason_and_only_its_own() {
    let row = row_of("C:\\dev\\manifold>");
    let passing = Evidence {
        phase: None,
        phase_anchored: true,
        settled: true,
        quiet_ms: Some(QUIET_BAND.as_millis() as u64),
        missed: 0,
        cursor_row: Some(row.clone()),
        cursor_col: 16,
    };
    // The control: this evidence set reaches a verdict.
    assert_eq!(
        classify(&passing),
        (
            SessionActivity::AtPrompt,
            Confidence::Heuristic,
            Basis::PromptTail
        )
    );

    let cases: Vec<(&str, Evidence, Basis)> = vec![
        (
            "not settled",
            Evidence {
                settled: false,
                ..passing.clone()
            },
            Basis::NotSettledYet {
                quiet_ms: passing.quiet_ms,
            },
        ),
        (
            "a hole in our view",
            Evidence {
                missed: 3,
                ..passing.clone()
            },
            Basis::ViewIncomplete { missed: 3 },
        ),
        (
            "output too recently",
            Evidence {
                quiet_ms: Some(0),
                ..passing.clone()
            },
            Basis::RecentOutput { quiet_ms: 0 },
        ),
        (
            "cursor two past the text",
            Evidence {
                cursor_col: 18,
                ..passing.clone()
            },
            Basis::CursorNotParked { gap: 2 },
        ),
        (
            "cursor inside the text, i.e. a repaint",
            Evidence {
                cursor_col: 4,
                ..passing.clone()
            },
            Basis::CursorNotParked { gap: -12 },
        ),
        (
            "a blank row, i.e. mid-scroll",
            Evidence {
                cursor_row: Some(row_of("")),
                cursor_col: 0,
                ..passing.clone()
            },
            Basis::CursorNotParked { gap: 0 },
        ),
        (
            "no row at all",
            Evidence {
                cursor_row: None,
                cursor_col: 7,
                ..passing.clone()
            },
            Basis::CursorNotParked { gap: 7 },
        ),
        (
            "a row nothing claims",
            Evidence {
                cursor_row: Some(row_of("Name: ")),
                cursor_col: 6,
                ..passing.clone()
            },
            Basis::NoAuthoritativeSignal,
        ),
    ];

    for (what, evidence, expect) in cases {
        let (activity, confidence, basis) = classify(&evidence);
        assert_eq!(basis, expect, "wrong reason for {what}: {evidence:?}");
        assert_eq!(activity, SessionActivity::Unknown, "for {what}");
        assert_eq!(confidence, Confidence::Insufficient, "for {what}");
    }
}

// -------------------------------------------------------------------------------------------
// Round 3 — a dropped event unanchors the OSC 133 phase, transiently
// -------------------------------------------------------------------------------------------

/// **Round 3, pure.** A phase a dropped event may have invalidated is refused *before* it can
/// short-circuit, and it is refused with a reason that names both the hole and the phase.
///
/// The control comes first and it is the whole point: with `phase_anchored` flipped back and nothing
/// else changed, the same evidence produces `Running` with `Confidence::Osc133`. So the refusal is a
/// decision about the hole and not a rule that never serves a phase.
///
/// The row is deliberately one a wedge recognizer **would** claim, which pins two things at once:
/// that the refusal does not fall through to the heuristic layer, and that the resulting `Unknown` is
/// not the heuristic layer's `Unknown`.
#[test]
fn a_hole_since_the_last_mark_unanchors_the_phase() {
    let row = row_of("Password:");
    let anchored = Evidence {
        phase: Some(Phase::Executing),
        phase_anchored: true,
        settled: true,
        quiet_ms: Some(QUIET_BAND.as_millis() as u64 * 2),
        missed: 3,
        cursor_row: Some(row.clone()),
        cursor_col: 9,
    };

    // Control: an anchored phase IS served, even with a hole in the view. `missed > 0` alone must
    // not suppress it — that would be the round-1 gate's C5 defect one layer up.
    assert_eq!(
        classify(&anchored),
        (
            SessionActivity::Running,
            Confidence::Osc133,
            Basis::Osc133Phase(Phase::Executing)
        ),
        "a hole with a mark observed after it must not suppress the phase"
    );

    let unanchored = Evidence {
        phase_anchored: false,
        ..anchored.clone()
    };
    let (activity, confidence, basis) = classify(&unanchored);
    assert_eq!(
        activity,
        SessionActivity::Unknown,
        "a stale Executing phase was served as Running: that is the false calm"
    );
    assert_eq!(confidence, Confidence::Insufficient);
    assert_eq!(
        basis,
        Basis::PhaseUnanchored {
            missed: 3,
            phase: Phase::Executing
        },
        "the refusal must name the hole AND the phase it declined: {basis:?}"
    );
    assert!(
        !matches!(activity, SessionActivity::AwaitingInput { .. }),
        "the refusal fell through to the heuristic layer on a row it would claim"
    );

    // And the two hole refusals are distinct rather than one wearing two names: with no phase at
    // all, the same hole produces `ViewIncomplete`. A consumer reading `PhaseUnanchored` knows the
    // shell is instrumented and will re-anchor; reading `ViewIncomplete` it knows no such thing.
    let no_phase = Evidence {
        phase: None,
        phase_anchored: false,
        ..anchored
    };
    let (_, _, basis) = classify(&no_phase);
    assert_eq!(basis, Basis::ViewIncomplete { missed: 3 });
}

/// **Round 3, live, and the transience is the half that matters.**
///
/// `missed` is a `fetch_max` of a monotone publisher counter and never falls, so a gate written as
/// `missed > 0` would suppress the never-wrong layer for the rest of the session after one queue
/// overflow — the round-1 gate's C5 defect, one layer up. This drives a real 600-event overflow of
/// the real 256-deep subscriber queue and then asserts **both** directions:
///
/// 1. the phase verdict was being served before the hole (the control — without it the refusal
///    below is indistinguishable from a session that never had a phase);
/// 2. it is refused after the hole, with `PhaseUnanchored`;
/// 3. **it comes back** on the next mark, as an authoritative verdict again.
///
/// The overflow is produced with **resize** markers, which carry no OSC 133 mark, so the hole cannot
/// accidentally re-anchor the phase it is supposed to unanchor.
#[test]
fn a_phase_refused_after_a_hole_re_anchors_on_the_next_mark() {
    let h = Harness::new();
    let (monitor, park) = h.attach_parkable();

    // A shell that has said `A`, drawn a prompt, taken a command line and started executing it.
    h.say(b"\x1b]133;A\x1b\\");
    h.say(b"C:\\dev\\manifold>\x1b[1C");
    h.say(b"\x1b]133;B\x1b\\");
    h.say(b"\x1b]133;C\x1b\\");

    let before = until(&monitor, "the phase to be served as Running", |r| {
        r.activity == SessionActivity::Running
    });
    println!("before the hole: {before:?}");
    assert_eq!(before.confidence, Confidence::Osc133);
    assert_eq!(before.basis, Basis::Osc133Phase(Phase::Executing));
    assert_eq!(
        monitor.observed().missed,
        0,
        "there was already a hole before this test made one"
    );

    h.overflow(&park, &monitor);
    let holed = until(&monitor, "the hole to reach this module", |_| {
        monitor.observed().missed > 0
    });
    let observed = monitor.observed();
    println!("after the hole: {observed:?} -> {holed:?}");
    // The instrument check before the verdict: with nothing dropped this test demonstrates nothing.
    assert!(
        observed.missed > 0,
        "the queue never overflowed, so there is no hole: {observed:?}"
    );
    let holed = monitor.report();
    assert_eq!(
        holed.activity,
        SessionActivity::Unknown,
        "a phase latched across a {}-event hole was still served: {holed:?}",
        observed.missed
    );
    assert!(
        matches!(
            holed.basis,
            Basis::PhaseUnanchored {
                phase: Phase::Executing,
                ..
            }
        ),
        "the refusal does not name the phase it declined: {holed:?}"
    );

    // **The transience.** One mark, and the shell has restated where it is.
    h.say(b"\x1b]133;A\x1b\\");
    let after = until(&monitor, "the phase to re-anchor on a fresh mark", |r| {
        !matches!(r.basis, Basis::PhaseUnanchored { .. })
    });
    println!("after the fresh mark: {after:?}");
    assert_eq!(
        after.activity,
        SessionActivity::AtPrompt,
        "the phase did not come back after a fresh mark, so the gate is permanent — which is the \
         C5 defect this test exists to prevent: {after:?}"
    );
    assert_eq!(
        after.confidence,
        Confidence::Osc133,
        "it came back as a heuristic rather than as an authoritative verdict: {after:?}"
    );
    assert!(
        monitor.observed().missed > 0,
        "the hole vanished, so the re-anchor above proves nothing about holes"
    );
}

/// A row of the fixture width, padded with erased cells the way `row_untrimmed` reports them.
fn row_of(text: &str) -> Vec<char> {
    let mut row: Vec<char> = text.chars().collect();
    row.resize(SIZE.cols as usize, ' ');
    row
}

// -------------------------------------------------------------------------------------------
// The carried item: every anomaly variant is counted
// -------------------------------------------------------------------------------------------

/// **The round-1 gate's carried item.** The anomaly drain destroyed five of six variants with no
/// surviving count, so *"how many malformed payloads?"* answered zero indistinguishably from *"none
/// happened"*.
///
/// The test asserts on the **cross-check**, not on the tally alone: the sum over
/// `AnomalyTally`'s fields must equal `Osc133Scanner::stats().anomalies`, a counter kept by the
/// scanner on report and untouched by the drain. That comparison is what makes a variant added to
/// `Anomaly` later and forgotten here a **failure** rather than a silent return to the original
/// defect.
///
/// The bytes fed produce a deliberately mixed bag of anomalies rather than one, because a tally
/// checked against a single variant is the defect being fixed.
#[test]
fn the_anomaly_tally_accounts_for_every_anomaly_the_scanner_reported() {
    let h = Harness::new();
    let monitor = h.attach();
    // `D` with no `C` (FinishWithoutExecute + OrphanMark shapes), an empty kind
    // (MalformedPayload), an undefined kind (UnknownKind), and an OSC abandoned by CAN
    // (UnterminatedOsc). Which variants each produces is the scanner's business; this test asserts
    // the accounting, not the classification.
    // `D` with no envelope open at all (OrphanMark), an empty kind (MalformedPayload), an undefined
    // kind (UnknownKind), an OSC abandoned by CAN (UnterminatedOsc), `A` inside an open envelope
    // (NestedPromptStart), and then a complete `A B D` with no `C` — the Windows-native
    // FinishWithoutExecute, which is the one variant round 1 counted and the positive signal for
    // `PartialNoCommandMark`. Which variant each sequence produces is the scanner's business; this
    // test asserts the accounting, not the classification.
    h.say(b"\x1b]133;D;0\x1b\\");
    h.say(b"\x1b]133;\x1b\\");
    h.say(b"\x1b]133;Z\x1b\\");
    h.say(b"\x1b]133;A\x18");
    h.say(b"\x1b]133;A\x1b\\\x1b]133;A\x1b\\");
    h.say(b"\x1b]133;B\x1b\\\x1b]133;D;0\x1b\\");
    h.say(b"x");

    let report = until(&monitor, "the anomalies to be scanned", |r| {
        monitor.scanner_anomaly_total() >= 5 && r.anomalies.finish_without_execute >= 1
    });
    let tally = report.anomalies;
    let scanner_total = monitor.scanner_anomaly_total();
    println!("tally {tally:?} vs scanner total {scanner_total}");

    // The instrument: anomalies really were produced. Without this, `0 == 0` passes.
    assert!(
        scanner_total >= 5,
        "the scanner reported {scanner_total} anomalies, so the accounting below is checked against \
         nothing"
    );
    assert_eq!(
        tally.total(),
        scanner_total,
        "the per-variant tally does not account for every anomaly the scanner reported: {tally:?} \
         sums to {} against {scanner_total}. Either a variant was added to `Anomaly` without being \
         added to `AnomalyTally::note`, or the drain is destroying counts again",
        tally.total()
    );
    // And at least two distinct variants were seen, so the sum is not one variant's count.
    let distinct = [
        tally.unterminated_osc,
        tally.oversized_osc,
        tally.malformed_payload,
        tally.unknown_kind,
        tally.orphan_mark,
        tally.finish_without_execute,
        tally.nested_prompt_start,
        tally.out_of_order_mark,
    ]
    .iter()
    .filter(|n| **n > 0)
    .count();
    assert!(
        distinct >= 2,
        "only {distinct} variant(s) were exercised, so a tally that counted one variant into every \
         field would pass: {tally:?}"
    );
    assert!(
        tally.finish_without_execute >= 1,
        "the one variant round 1 did count must still be counted: {tally:?}"
    );
}

// -------------------------------------------------------------------------------------------
// A3-adjacent: the detector screen is the pump's own
// -------------------------------------------------------------------------------------------

/// The row the detectors read comes from the screen **this module's pump** builds, not from
/// [`VtGrid`].
///
/// Worth a test rather than only a doc comment because the two are byte-identical whenever both
/// pumps are healthy, which is every happy path — the difference only appears when one thread is
/// starved, and by then a verdict has already been produced. So the property is asserted
/// structurally instead: the detector row and the grid row agree on content, and the detector
/// screen carries **no scrollback**, which is what makes it a second viewport rather than a second
/// grid.
#[test]
fn the_detector_screen_is_fed_by_this_modules_own_pump() {
    let h = Harness::new();
    let monitor = h.attach();
    h.say(b"C:\\dev\\manifold>\x1b[1C");
    settle(&monitor, "the prompt");

    let (row, col) = monitor.detector_cursor_row();
    let row = row.expect("the cursor is inside the viewport");
    assert_eq!(
        row.len(),
        SIZE.cols as usize,
        "the detector row is column space: one entry per column, untrimmed"
    );
    // `C:\dev\manifold>` is sixteen columns, and ConPTY's `ESC[1C` puts the cursor at 17 — one past
    // the sixteen written columns, with the seventeenth cell unwritten.
    assert_eq!(col, 17, "the cursor is one past the `>`, via the cursor-forward");

    let snapshot = monitor.grid_snapshot();
    let grid_row: String = snapshot.rows[snapshot.cursor.0 as usize].clone();
    let detector_row: String = row.iter().collect::<String>().trim_end().to_string();
    assert_eq!(
        grid_row.trim_end(),
        detector_row,
        "the two screens disagree on the cursor's row, which means one of the two pumps is behind"
    );
}

// -------------------------------------------------------------------------------------------
// A3 / D3 — the non-prompt corpus, scored
// -------------------------------------------------------------------------------------------

/// Where the corpus lives.
const CORPUS: &str = "tests/fixtures/input-state-2.9b/non-prompt-corpus";

/// One file's score.
#[derive(Debug, Default, PartialEq, Eq)]
struct Score {
    lines: u64,
    /// Lines whose last non-blank character is a prompt terminator — the naive rule.
    naive: u64,
    /// Of those, refused by rejection 1 (markup).
    markup: u64,
    /// Of those, refused by rejection 2 (arrows and shifts).
    arrow: u64,
    /// Of those, refused by rejection 3 (percentages).
    percentage: u64,
    /// Of those, how many the shipped rule still claims. **These are the false positives.**
    claimed: u64,
    /// Lines any *wedge* recognizer claims.
    wedges: u64,
}

impl Score {
    fn refused(&self) -> u64 {
        self.markup + self.arrow + self.percentage
    }
}

/// **D3's hard acceptance: the prompt-tail recognizer's false-positive surface is measured.**
///
/// The scoring is deliberately the **worst case**: every line of every corpus file is offered to the
/// recognizer as if the cursor were parked at the end of it. In a real session only the final
/// partial line is ever the cursor's row, and a line terminated by a newline leaves the cursor on
/// the row below — so the numbers below overstate the real exposure by a wide margin, on purpose.
/// A recognizer that is safe under this scoring is safe.
///
/// The committed expectations are **exact equalities in both directions**, not upper bounds. An
/// upper bound would be satisfied by a recognizer that matched nothing at all, which is the shape
/// `agent-workflow.md` §6 calls a floor: `naive` is the instrument saying the scorer really found
/// terminator-shaped lines, and it fails if the corpus is ever replaced with something inert.
///
/// The per-file numbers and their derivation are committed beside the corpus in `scores.md`.
#[test]
fn the_prompt_tail_recognizer_is_scored_against_the_non_prompt_corpus() {
    let files = corpus_files();
    assert!(
        files.len() >= 8,
        "the corpus has {} files; D3 requires a real one (build output, XML, logs)",
        files.len()
    );

    let mut total = Score::default();
    let mut examples: Vec<String> = Vec::new();
    for (name, text) in &files {
        let score = score_text(text, &mut examples);
        println!(
            "{name}: {} lines | naive {} | markup {} arrow {} pct {} | CLAIMED {} | wedges {}",
            score.lines,
            score.naive,
            score.markup,
            score.arrow,
            score.percentage,
            score.claimed,
            score.wedges
        );
        total.lines += score.lines;
        total.naive += score.naive;
        total.markup += score.markup;
        total.arrow += score.arrow;
        total.percentage += score.percentage;
        total.claimed += score.claimed;
        total.wedges += score.wedges;
    }
    println!("TOTAL: {total:?}");
    for e in &examples {
        println!("  claimed: {e:?}");
    }

    // The instrument, first: the scorer looked at a real corpus and really found the shape the
    // rejections are about. Every assertion after this is meaningless without it.
    assert_eq!(
        total.lines, CORPUS_LINES,
        "the corpus changed size; re-run the scoring and update the committed numbers in scores.md"
    );
    assert_eq!(
        total.naive, CORPUS_NAIVE_MATCHES,
        "the naive rule's match count changed, so the rejections below are being measured against \
         a different corpus than the one scores.md describes"
    );
    // **Each rejection's own count, so each is pinned alone.** Deleting rejection 2 does not change
    // the total false-positive count on this corpus (it would move one line from `arrow` to
    // `claimed`, which the next assertion catches) — but deleting rejection 1 or 3 in a way that
    // another rejection happens to cover would be invisible without these three.
    assert_eq!(
        total.markup, CORPUS_REFUSED_MARKUP,
        "rejection 1 (markup) refuses a different number of lines than scores.md records"
    );
    assert_eq!(
        total.arrow, CORPUS_REFUSED_ARROW,
        "rejection 2 (arrows and shifts) refuses a different number of lines than scores.md records"
    );
    assert_eq!(
        total.percentage, CORPUS_REFUSED_PERCENTAGE,
        "rejection 3 (percentages) refuses a different number of lines than scores.md records"
    );
    assert_eq!(
        total.claimed, CORPUS_FALSE_POSITIVES,
        "the prompt-tail recognizer's false-positive count against the corpus changed: {examples:?}"
    );
    assert_eq!(
        total.naive,
        total.refused() + total.claimed,
        "the score does not partition; the scorer is broken"
    );
    // And the wedge recognizers, over the same corpus. Zero here is asserted as an equality
    // alongside `naive` above, which is what keeps it from being an absence claim.
    assert_eq!(
        total.wedges, CORPUS_WEDGE_FALSE_POSITIVES,
        "a wedge recognizer claimed a line of ordinary program output"
    );
}

/// **No two recognizers may claim the same line**, which is what makes [`first_wedge`]'s order not
/// a precedence decision.
///
/// Asserted over the corpus and over the measured arms rather than by inspection, because a fifth
/// recognizer added later would silently acquire a precedence relationship with an existing one.
#[test]
fn no_two_wedge_recognizers_claim_the_same_line() {
    let mut checked = 0u64;
    for (_, text) in corpus_files() {
        // `split('\n')`, matching the scorer: `lines()` drops a trailing empty line, so the two
        // would disagree on the corpus size by one per file that ends in a newline — and the
        // instrument assertion at the bottom compares against the scorer's count.
        for line in text.split('\n') {
            let claims: Vec<Wedge> = Wedge::ALL
                .into_iter()
                .filter(|w| w.matches(line))
                .collect();
            assert!(
                claims.len() <= 1,
                "two recognizers claim the same line: {claims:?} on {line:?}"
            );
            checked += 1;
        }
    }
    // The measured arms too, which is where an overlap is actually plausible.
    for line in [
        "Password:",
        "Proceed? [y/N]",
        "-- More (14%) --",
        "Press any key to continue . . .",
        "Enter passphrase: ",
    ] {
        let claims: Vec<Wedge> = Wedge::ALL.into_iter().filter(|w| w.matches(line)).collect();
        assert_eq!(claims.len(), 1, "on {line:?}: {claims:?}");
        checked += 1;
    }
    assert!(checked >= CORPUS_LINES, "only {checked} lines were checked");
}

/// Total lines across the corpus. **The instrument check for every score below it** — a corpus
/// replaced by something inert would satisfy every other number here.
const CORPUS_LINES: u64 = 12093;
/// Lines whose last non-blank character is `>`, `$`, `#` or `%` — the naive rule's match count, and
/// the **before** state the three rejections are measured against. 2.7% of the corpus.
const CORPUS_NAIVE_MATCHES: u64 = 327;
/// Refused by rejection 1, markup. **324 of the 327 — this rejection is the whole result**, and the
/// other two are each bought by a handful of lines. See `scores.md`.
const CORPUS_REFUSED_MARKUP: u64 = 324;
/// Refused by rejection 2, arrows and shifts. One line.
const CORPUS_REFUSED_ARROW: u64 = 1;
/// Refused by rejection 3, percentages. Two lines.
const CORPUS_REFUSED_PERCENTAGE: u64 = 2;
/// Lines the shipped rule still claims. **The measured false-positive count.**
const CORPUS_FALSE_POSITIVES: u64 = 0;
/// Lines any of the four wedge recognizers claims.
///
/// **One, and it is a genuine false positive worth keeping rather than deleting**: a line of
/// `repo-markdown-catted.txt` that quotes `[y/N]` while discussing a confirm prompt. Someone paging
/// a document that talks about prompts is a real scenario, the confirm recognizer really does claim
/// that line, and removing the file to reach zero would be tuning the corpus to the rule. It costs
/// an `AwaitingInput` on a paged document, at `Confidence::Heuristic`.
const CORPUS_WEDGE_FALSE_POSITIVES: u64 = 1;

fn corpus_files() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(CORPUS);
    let mut out: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("the corpus directory is missing ({}): {e}", dir.display()))
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "txt"))
        .map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            // Lossy on purpose: these are captured byte streams, and a Windows log is not
            // guaranteed to be UTF-8. A parse failure here would be a corpus that cannot be
            // scored, which is worse than a replacement character.
            let bytes = std::fs::read(e.path()).expect("reading a corpus file");
            (name, String::from_utf8_lossy(&bytes).into_owned())
        })
        .collect();
    out.sort();
    out
}

fn score_text(text: &str, examples: &mut Vec<String>) -> Score {
    let mut s = Score::default();
    for raw in text.split('\n') {
        s.lines += 1;
        let line = raw.trim_end_matches(['\r', ' ', '\0']);
        if let Some(wedge) = first_wedge(line) {
            s.wedges += 1;
            if examples.len() < 12 {
                examples.push(format!("WEDGE {} on {line}", wedge.name()));
            }
        }
        // The naive rule, spelled out here rather than borrowed from the module: it is the BEFORE
        // state, and taking it from the shipped function would make the comparison circular.
        match line.chars().next_back() {
            Some(last) if ['>', '$', '#', '%'].contains(&last) => s.naive += 1,
            _ => continue,
        }
        match prompt_tail_verdict(line) {
            PromptTail::RefusedMarkup => s.markup += 1,
            PromptTail::RefusedArrow => s.arrow += 1,
            PromptTail::RefusedPercentage => s.percentage += 1,
            PromptTail::Match => {
                s.claimed += 1;
                if examples.len() < 12 {
                    examples.push(line.to_string());
                }
            }
            // The naive rule and the shipped rule agree on what a terminator is, so this arm is
            // unreachable — and it is an assertion rather than a `continue` because if the two ever
            // diverge the score stops partitioning and every number above becomes wrong quietly.
            PromptTail::NotATerminator => panic!(
                "the naive rule and the shipped rule disagree on what a terminator is, on {line:?}"
            ),
        }
    }
    s
}

// -------------------------------------------------------------------------------------------
// A helper the replay corpus uses: apply bytes to a viewport and read the cursor's row
// -------------------------------------------------------------------------------------------

/// The evidence a recorded trajectory yields at a point, with quiescence **declared by the test**
/// rather than replayed.
///
/// This is the honest shape for a cast: a replay reproduces the recorded inter-event timings, not
/// the machine's, so its timings cannot establish anything about quiescence. What it *can*
/// establish is the sequence of screens, which is 2.9a §11's rule — *assert on the set and order of
/// marks and on the grid state after applying all events up to a point, never on strict
/// marker-versus-byte adjacency.*
fn evidence_from_screen(screen: &GridCore, settled: bool, quiet_ms: Option<u64>) -> Evidence {
    let (row, col) = screen.cursor();
    Evidence {
        phase: None,
        // A replay applies every recorded event in order, so there is no hole by construction — and
        // `missed: 0` above says the same thing. Both are declared rather than derived, because a
        // cast carries no drop count of its own.
        phase_anchored: true,
        settled,
        quiet_ms,
        missed: 0,
        cursor_row: screen.row_untrimmed(row),
        cursor_col: col,
    }
}

// -------------------------------------------------------------------------------------------
// A8 / D7 — the replay corpus
// -------------------------------------------------------------------------------------------

/// Where the casts live. Governed by this leg's own `.gitattributes`, not by
/// `tests/fixtures/casts/.gitattributes`, which covers only its own subtree — checked with
/// `git check-attr` rather than inferred, per decision D7's note.
const CASTS: &str = "tests/fixtures/input-state-2.9b/casts";

/// The two committed draws, and **what property each one asserts**.
///
/// Decision D7 requires this to be stated rather than implied: a cast is a sample of size one that
/// runs forever, and whichever draw was recorded silently becomes the specification. So each cast
/// is here with the transition sequence it exists to pin, and the sequence is the assertion.
///
/// Both are `cmd.exe` — the shell that emits **zero** OSC 133 marks, measured — so every verdict in
/// them is produced by the heuristic layer. That is deliberate: a cast of an instrumented shell
/// would exercise the short-circuit and tell us nothing about the layer whose false-positive rate is
/// the open question.
const REPLAY_ARMS: &[ReplayArm] = &[
    ReplayArm {
        cast: "cmd-prompt-pause-prompt.cast",
        asserts: "a real cmd.exe session transitions at-prompt -> awaiting-input (press any key) \
                  -> at-prompt, and the middle state is reached from a program's own output rather \
                  than from a fixture",
        expect: &[
            ("at-prompt-idle", SessionActivity::AtPrompt, Basis::PromptTail),
            (
                "awaiting-press-any-key",
                SessionActivity::AwaitingInput {
                    wedge: Wedge::PressAnyKey,
                },
                Basis::WedgeText(Wedge::PressAnyKey),
            ),
            (
                "back-at-prompt",
                SessionActivity::AtPrompt,
                Basis::PromptTail,
            ),
        ],
    },
    ReplayArm {
        cast: "cmd-prompt-setp-prompt.cast",
        asserts: "the password recognizer fires on a prompt a real cmd.exe wrote (`set /p`), not \
                  only on a hand-written row, and the session returns to at-prompt afterwards",
        expect: &[
            ("at-prompt-idle", SessionActivity::AtPrompt, Basis::PromptTail),
            (
                "awaiting-password",
                SessionActivity::AwaitingInput {
                    wedge: Wedge::Password,
                },
                Basis::WedgeText(Wedge::Password),
            ),
            (
                "back-at-prompt",
                SessionActivity::AtPrompt,
                Basis::PromptTail,
            ),
        ],
    },
];

struct ReplayArm {
    cast: &'static str,
    asserts: &'static str,
    expect: &'static [(&'static str, SessionActivity, Basis)],
}

/// **A8. The replay corpus, asserted the way 2.9a §11 says a cast may be asserted.**
///
/// Two rules from that section, and both shape this test:
///
/// - *"Assert on the set and order of marks and on the grid state after applying all events up to a
///   point, never on strict marker-versus-byte adjacency."* A marker event can precede the output
///   that triggered it when a chunk ends mid-character — sub-millisecond and correct in aggregate,
///   but enough to flip an adjacency assertion. So the marker labels are asserted as an ordered
///   sequence, and each verdict is taken from the screen built by **every** output event up to that
///   marker.
/// - *"Replay reproduces the recorded timings, not the machine's."* A cast therefore cannot
///   establish anything about quiescence, and this test does not pretend otherwise: **quiescence is
///   declared by the test**, settled and well past the band. What the cast establishes is the
///   sequence of screens, which is the part that is genuinely frozen in it.
///
/// The quiescence layer's own regression is the live slow-start arm above, per ruling R5 — a replay
/// corpus can never exhibit the startup-latency flip, and that is why it is not the only instrument.
#[test]
fn the_replay_corpus_reproduces_the_recorded_transitions() {
    for arm in REPLAY_ARMS {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(CASTS)
            .join(arm.cast);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "the committed cast is missing ({}): {e} — regenerate with `cargo test -p \
                 manifoldd --test input_state_detect_2_9b -- --ignored regenerate`",
                path.display()
            )
        });
        println!("\n== {} — {}", arm.cast, arm.asserts);

        let mut screen = GridCore::new(SIZE, 0);
        let mut applied_output = 0u64;
        let mut seen: Vec<(String, SessionActivity, Basis)> = Vec::new();
        for (n, line) in text.lines().enumerate() {
            if n == 0 {
                // The header. Its `term` block is the size the cast was recorded at; a cast whose
                // geometry differs from `SIZE` would replay into the wrong viewport and every
                // cursor comparison below would be off, so it is checked rather than assumed.
                let header: serde_json::Value =
                    serde_json::from_str(line).expect("the cast header is not JSON");
                let cols = header["term"]["cols"].as_u64().expect("term.cols");
                let rows = header["term"]["rows"].as_u64().expect("term.rows");
                assert_eq!(
                    (cols, rows),
                    (u64::from(SIZE.cols), u64::from(SIZE.rows)),
                    "{} was recorded at {cols}x{rows}; replaying it into {}x{} would move every \
                     cursor comparison",
                    arm.cast,
                    SIZE.cols,
                    SIZE.rows
                );
                continue;
            }
            if line.trim().is_empty() {
                continue;
            }
            let event: Vec<serde_json::Value> =
                serde_json::from_str(line).expect("a cast event is not a JSON array");
            let kind = event[1].as_str().expect("an event kind");
            let payload = event[2].as_str().expect("an event payload");
            match kind {
                "o" => {
                    screen.apply(&PtyEvent::Output(payload.as_bytes().to_vec().into()));
                    applied_output += 1;
                }
                "r" => {
                    // A resize inside a 2.9b cast would change the viewport mid-replay. None of the
                    // committed casts contains one, and this is a refusal rather than a silent
                    // `screen.resize` so that adding one is a decision someone makes on purpose.
                    panic!("{} contains a resize event, which this replay does not model", arm.cast);
                }
                "m" => {
                    let (activity, _, basis) = classify(&evidence_from_screen(
                        &screen,
                        true,
                        Some(QUIET_BAND.as_millis() as u64 * 2),
                    ));
                    println!("  {payload}: {activity:?} / {basis:?}");
                    seen.push((payload.to_string(), activity, basis));
                }
                other => panic!("unexpected cast event kind {other:?} in {}", arm.cast),
            }
        }

        // The instrument, before any comparison: the cast really replayed.
        assert!(
            applied_output >= 4,
            "{} replayed only {applied_output} output events, so the screens below were built from \
             nothing",
            arm.cast
        );

        // The set and order of marks.
        let labels: Vec<&str> = seen.iter().map(|(l, _, _)| l.as_str()).collect();
        let expect_labels: Vec<&str> = arm.expect.iter().map(|(l, _, _)| *l).collect();
        assert_eq!(
            labels, expect_labels,
            "{}'s marker sequence changed; the cast was re-recorded with a different script",
            arm.cast
        );

        for ((label, activity, basis), (_, want_activity, want_basis)) in
            seen.iter().zip(arm.expect)
        {
            assert_eq!(
                activity, want_activity,
                "{} at marker {label:?}: wrong activity",
                arm.cast
            );
            assert_eq!(
                basis, want_basis,
                "{} at marker {label:?}: right activity, wrong reason — a verdict reached through a \
                 different layer than the one this draw exists to pin",
                arm.cast
            );
        }
    }
}

/// Records the two committed casts. Ignored: it spawns real console hosts and rewrites artifacts.
///
/// `cargo test -p manifoldd --test input_state_detect_2_9b -- --ignored regenerate --nocapture`
#[cfg(windows)]
#[test]
#[ignore = "spawns real ConPTY sessions and rewrites committed casts"]
fn regenerate_the_replay_casts() {
    use std::io::BufWriter;
    use std::time::SystemTime;

    use manifoldd::recorder::{Header, Recorder};
    use manifoldd::registry::{teardown, Registry};
    use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
    use manifoldd::spawn::SpawnSpec;

    // One step of a recording script: the input to write, and the marker to drop AFTER the session
    // has been given time to respond to it. An empty input means "just mark the current state".
    type Step = (&'static str, &'static [u8]);
    let scripts: &[(&str, &[Step])] = &[
        (
            "cmd-prompt-pause-prompt.cast",
            &[
                ("at-prompt-idle", b""),
                ("awaiting-press-any-key", b"pause\r\n"),
                ("back-at-prompt", b" "),
            ],
        ),
        (
            "cmd-prompt-setp-prompt.cast",
            &[
                ("at-prompt-idle", b""),
                ("awaiting-password", b"set /p pw=Password:\r\n"),
                ("back-at-prompt", b"hunter2\r\n"),
            ],
        ),
    ];

    let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning the OS host");
    println!("pinned host: {pinned}");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(CASTS);
    std::fs::create_dir_all(&dir).expect("the cast directory");
    let mut provenance = String::from(
        "# 2.9b round-2 replay casts — provenance\n\n\
         Regenerate with `cargo test -p manifoldd --test input_state_detect_2_9b -- --ignored \
         regenerate --nocapture`.\n\n\
         **Which draw, and why.** Decision D7: a cast is a sample of size one that runs forever, \
         so whichever draw is recorded silently becomes the specification. Each cast below is \
         recorded deliberately and the property it asserts is named — in this file and, as the \
         assertion itself, in `REPLAY_ARMS` in `tests/input_state_detect_2_9b.rs`.\n\n\
         **What a cast here CANNOT assert.** Replay reproduces the recorded inter-event timings, \
         not the machine's, so no cast can exhibit the startup-latency quiescence flip. The replay \
         test therefore declares quiescence and asserts only the sequence of screens; the \
         quiescence layer's regression is the live slow-start arm \
         (`a_slow_start_with_a_long_pause_inside_it_produces_no_verdict_until_it_settles`), per \
         ruling R5.\n\n\
         Both casts are `cmd.exe`, which emits **zero** OSC 133 marks (measured, \
         `daemon/spikes/osc133-powershell.md` and 2.9a §4a), so every verdict in them comes from \
         the heuristic layer rather than from the authoritative short-circuit.\n\n",
    );

    for (name, script) in scripts {
        let registry = Registry::new();
        let info = registry
            .create(
                &spawner,
                &SpawnSpec {
                    program: "cmd.exe".into(),
                    args: Vec::new(),
                    cwd: None,
                    size: SIZE,
                },
            )
            .expect("spawning the session");
        let session = registry.get(info.id).expect("the session");
        let terminal = session.terminal().expect("a terminal").clone();
        let term_info = terminal.info();
        let stream = terminal.subscribe();

        let mut header = Header::new(SIZE);
        header.timestamp = Some(
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or_default(),
        );
        header.command = Some("cmd.exe".into());
        header.title = Some(format!("manifoldd 2.9b replay arm — {name}"));

        let path = dir.join(name);
        let file = BufWriter::new(std::fs::File::create(&path).expect("creating the cast"));
        let start = Instant::now();
        let recorder = Arc::new(Mutex::new(Some(
            Recorder::new(file, move || start.elapsed(), &header).expect("header"),
        )));
        let stop = Arc::new(AtomicBool::new(false));
        let pump = {
            let recorder = Arc::clone(&recorder);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || loop {
                match stream.recv_timeout(Duration::from_millis(50)) {
                    Ok(event) => {
                        if let Some(r) = recorder.lock().unwrap().as_mut() {
                            r.record(&event).expect("recording");
                        }
                    }
                    Err(_) if stop.load(Ordering::SeqCst) => break,
                    Err(_) => {}
                }
                assert_eq!(
                    stream.lagged(),
                    0,
                    "the recorder fell behind; the cast would have a hole"
                );
            })
        };

        // Generous: the marker has to land after the response it names, and a slow box is the
        // condition the band derivation measured at 5 s of settle time.
        let settle_for = Duration::from_millis(2500);
        std::thread::sleep(settle_for);
        for (marker, input) in *script {
            if !input.is_empty() {
                session.write_input(input).expect("writing input");
                std::thread::sleep(settle_for);
            }
            if let Some(r) = recorder.lock().unwrap().as_mut() {
                r.note_marker(marker).expect("marker");
            }
        }
        std::thread::sleep(Duration::from_millis(300));

        stop.store(true, Ordering::SeqCst);
        pump.join().expect("the recording pump");
        let recorder = recorder.lock().unwrap().take().expect("the recorder");
        assert_eq!(recorder.clock_regressions(), 0, "the clock went backwards");
        drop(recorder.finish().expect("finishing"));
        let outcome = teardown(&session, None);
        println!("{name}: recorded, teardown {outcome:?}");

        let arm = REPLAY_ARMS
            .iter()
            .find(|a| a.cast == *name)
            .expect("every recorded cast must be a declared arm");
        provenance.push_str(&format!(
            "## `{name}`\n\n\
             - **Asserts:** {}\n\
             - **ConPTY host (the pin, spike 2.2 §2):** `{}` at `{}`\n\
             - **Console host pid at capture:** {:?}\n\
             - **Program:** `cmd.exe`, no arguments, no cwd override.\n\
             - **Size:** {}x{} (cols x rows), no resize.\n\
             - **Driven input:** {}\n\
             - **Markers, in order:** {}\n\
             - Recorded at unix timestamp {}.\n\n",
            arm.asserts,
            term_info.host,
            term_info.host_path,
            term_info.console_host_pid,
            SIZE.cols,
            SIZE.rows,
            script
                .iter()
                .filter(|(_, i)| !i.is_empty())
                .map(|(_, i)| format!("`{}`", String::from_utf8_lossy(i).escape_debug()))
                .collect::<Vec<_>>()
                .join(", "),
            script
                .iter()
                .map(|(m, _)| format!("`{m}`"))
                .collect::<Vec<_>>()
                .join(" -> "),
            header.timestamp.unwrap_or_default(),
        ));
    }

    provenance.push_str(
        "The recording starts at `Terminal::subscribe()`, which is a moment after the spawn, so \
         the first bytes ConPTY emitted may not be in the file. That is a property of the seam, \
         not of the recorder.\n",
    );
    std::fs::write(dir.join("provenance.md"), provenance).expect("writing provenance");
    println!("wrote {}", dir.join("provenance.md").display());
}

// -------------------------------------------------------------------------------------------
// A13 — the default box: a real, uninstrumented PowerShell, through the heuristic layer
// -------------------------------------------------------------------------------------------

/// **A13, and the acceptance this whole layer exists for.**
///
/// Round 1 already proved a bare `powershell.exe` is *measured* `Uninstrumented` rather than left
/// unmeasured. What round 2 has to add is the half that matters to a user: on that shell — no
/// profile snippet, no OSC 133, the thing that happens the first time anyone runs Manifold — the
/// module still reaches a verdict instead of being indistinguishable from a dead module.
///
/// This is the one test in the file driven by a **real spawned child** rather than by a bridge the
/// test feeds. Everything else can be exercised with fabricated bytes; *"the real PowerShell prompt
/// on this real machine ends in a character the recognizer accepts"* cannot.
#[cfg(windows)]
mod session {
    use super::*;

    use manifoldd::registry::{teardown, Registry, Session};
    use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
    use manifoldd::spawn::{SessionSpawner, SpawnSpec};
    use protocol::daemon_msg::InstrumentationState;

    /// Torn down whatever the assertions did. Same shape as `daemon_2_4.rs`'s `Live`.
    struct LiveSession {
        registry: Registry,
        id: protocol::daemon_msg::SessionId,
    }

    impl LiveSession {
        fn start(spawner: &dyn SessionSpawner, program: &str, args: &[&str]) -> Self {
            let registry = Registry::new();
            let info = registry
                .create(
                    spawner,
                    &SpawnSpec {
                        program: program.into(),
                        args: args.iter().map(|s| (*s).to_string()).collect(),
                        cwd: None,
                        size: SIZE,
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

    fn settle_live(monitor: &InputState, what: &str) -> InputStateReport {
        let deadline = Instant::now() + PATIENCE;
        let mut last = monitor.report();
        while Instant::now() < deadline {
            last = monitor.report();
            if last.quiescence.settled && last.quiescence.is_quiet {
                let observed = monitor.observed();
                assert!(
                    observed.output_bytes > 0 && observed.pump_ticks > 0,
                    "settled without observing output: {observed:?}"
                );
                return last;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "timed out waiting for {what}: {last:?} / {:?}",
            monitor.observed()
        );
    }

    /// The default Windows box, end to end.
    #[test]
    fn an_uninstrumented_powershell_reaches_at_prompt_through_the_heuristic_layer() {
        let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning");
        println!("pinned host: {pinned}");
        let live = LiveSession::start(&spawner, "powershell.exe", &["-NoLogo"]);
        let session = live.session();
        assert!(
            session.is_running(),
            "the child is not running, so nothing below measures anything"
        );
        let monitor = session.input_state().expect("the assembly");
        let report = settle_live(monitor, "a real PowerShell prompt");

        let (row, col) = monitor.detector_cursor_row();
        let text: String = row.as_deref().map(|r| r.iter().collect()).unwrap_or_default();
        println!(
            "powershell: {report:?}\n  cursor row {:?} at col {col}",
            text.trim_end()
        );

        // The instrument first: no OSC 133 at all, measured. That is what makes the verdict below a
        // heuristic verdict rather than an authoritative one, and it is 2.9a §4a's row.
        assert_eq!(
            report.instrumentation.state(),
            Some(InstrumentationState::Uninstrumented),
            "this arm is only about the default box if the default box is what spawned: {report:?}"
        );
        let parking = report.parking.expect("a parking read");
        assert!(
            parking.parked,
            "a real PowerShell prompt did not leave the cursor parked at the end of its own row, \
             so the text layer was never consulted: {parking:?}, row {:?}",
            text.trim_end()
        );

        assert_eq!(
            report.activity,
            SessionActivity::AtPrompt,
            "an idle uninstrumented PowerShell must reach a verdict, not sit indistinguishable from \
             a dead module: {report:?}, row {:?}",
            text.trim_end()
        );
        assert_eq!(
            report.confidence,
            Confidence::Heuristic,
            "there are no marks on this shell, so nothing here may claim Osc133: {report:?}"
        );
        assert_eq!(report.basis, Basis::PromptTail, "{report:?}");
    }
}
