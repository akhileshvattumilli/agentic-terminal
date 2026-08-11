//! Task 2.10 end to end: a live session's pump turns become published events.
//!
//! The bus's own semantics are unit-tested in `src/monitors/tests.rs`. This file is about the
//! **wiring**: that a real [`SessionMonitor`] on a real [`InputState`] pump publishes the right
//! events, on the right arm, once per transition, and that every degradation arrives as a named
//! variant rather than as silence.
//!
//! # Every negative assertion here is preceded by a positive one, from a different mechanism
//!
//! `docs/agent-workflow.md` §7. The positive signal is
//! [`SessionMonitor::turns_observed`] — a monotone counter the monitor advances for **every** pump
//! turn it consumed, whether or not that turn warranted an event. So "the monitor consumed the
//! input and chose not to emit" is distinguishable from "the monitor is dead", which are otherwise
//! the same observation. A test that asserted only "no event arrived" would also pass against a
//! monitor that was never attached.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use manifoldd::input_state::{EventSource, InputState};
use manifoldd::monitors::{EventBus, SessionMonitor};
use manifoldd::spawn::pty::bridge::{Bridge, RawReader, RawWriter};
use manifoldd::spawn::pty::PtyEvent;
use manifoldd::vt_grid::VtGrid;
use protocol::daemon_msg::{
    MonitorEvent, MonitorEventKind, MonitorKindTag, NotObservingReason, SessionId, TermSize,
    UndeterminedReason,
};

const SIZE: TermSize = TermSize { rows: 24, cols: 80 };
const SCROLLBACK: usize = 64;
const SETTLE: Duration = Duration::from_secs(10);
const SESSION: SessionId = SessionId(42);

// -------------------------------------------------------------------------------------------
// Fixture
// -------------------------------------------------------------------------------------------

struct Scripted {
    events: Mutex<VecDeque<PtyEvent>>,
    drained: Arc<AtomicBool>,
    keep_alive: bool,
}

impl EventSource for Scripted {
    fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError> {
        match self.events.lock().expect("script lock").pop_front() {
            Some(event) => Ok(event),
            None => {
                self.drained.store(true, Ordering::SeqCst);
                if self.keep_alive {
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

struct Wired {
    input: Arc<InputState>,
    monitor: Arc<SessionMonitor>,
    bus: Arc<EventBus>,
    drained: Arc<AtomicBool>,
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

    fn wire(&self, script: Vec<PtyEvent>, keep_alive: bool) -> Wired {
        let grid = VtGrid::attach(self.bridge.subscribe(), SIZE, SCROLLBACK).expect("grid");
        let drained = Arc::new(AtomicBool::new(false));
        let source = Scripted {
            events: Mutex::new(script.into()),
            drained: Arc::clone(&drained),
            keep_alive,
        };
        let input = Arc::new(
            InputState::from_parts(Box::new(source), grid, Box::new(|| true))
                .expect("attaching the assembly"),
        );
        let bus = Arc::new(EventBus::new());
        let monitor = SessionMonitor::attach(SESSION, Arc::clone(&bus), &input)
            .expect("attaching the monitor");
        Wired {
            input,
            monitor,
            bus,
            drained,
        }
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

/// Everything the bus is holding, without blocking.
fn drain(bus: &EventBus) -> Vec<MonitorEvent> {
    bus.get_events(0, 0).events
}

fn tags(events: &[MonitorEvent]) -> Vec<MonitorKindTag> {
    events.iter().map(|e| e.kind.tag()).collect()
}

// -------------------------------------------------------------------------------------------
// The "changed" path
// -------------------------------------------------------------------------------------------

/// **Output on an uninstrumented shell still produces a `Changed` event.**
///
/// This is decision D7's hazard applied to the changed path, and it is the case that matters most
/// in practice: a bare `powershell.exe` and a bare `cmd.exe` emit **no** `C` mark at all, measured,
/// so there are no closed envelopes with an output span. A monitor that only walked envelopes would
/// be permanently and silently quiet on the shell most users arrive with — indistinguishable from a
/// dead monitor.
///
/// The event carries **offsets, not text** (decision D6), so this asserts the offsets and the row
/// count and deliberately never looks for the bytes.
#[test]
fn output_on_an_uninstrumented_shell_publishes_changed_with_offsets_only() {
    let fixture = Fixture::new("monitors-2-10-uninstrumented");
    let w = fixture.wire(vec![output(b"no marks here, just text\r\n")], true);

    wait_until("a changed event", || {
        drain(&w.bus)
            .iter()
            .any(|e| e.kind.tag() == MonitorKindTag::Changed)
    });

    let events = drain(&w.bus);
    let changed = events
        .iter()
        .find(|e| e.kind.tag() == MonitorKindTag::Changed)
        .expect("a Changed event");
    assert_eq!(changed.session, SESSION, "the event names the wrong session");
    match changed.kind {
        MonitorEventKind::Changed {
            since,
            until,
            changed_rows,
            region_bytes,
            ..
        } => {
            assert_eq!(since, 0, "the first changed span must start at offset 0");
            assert_eq!(until, 26, "the span must end at the stream position");
            assert!(
                changed_rows >= 1,
                "text was printed but no row is reported changed"
            );
            // The read number that proves a diff actually ran, rather than an empty result that
            // happens to look like one.
            assert_eq!(
                region_bytes, 26,
                "region_bytes must be measured from the replay's own position"
            );
        }
        ref other => panic!("expected Changed, got {other:?}"),
    }
}

/// A command that completes on an **instrumented** shell reports its output as changed, and a
/// cleanly-diffed envelope adds **no redundant second event**.
///
/// # Why the second half is the interesting half
///
/// The first version of the monitor published a `Changed` from the envelope walk *and* one from the
/// raw-offset walk. Both use the same `(session, Changed)` coalescing key, so they merged — and
/// because the offset walk runs second, its payload overwrote the envelope's. The client got one
/// event carrying the other path's numbers. This test is what caught it.
///
/// The fix drops the redundant publish rather than splitting the key: a cleanly-diffed envelope
/// reports the same bytes and rows the offset-based `Changed` already did. Command *completion* is
/// not lost — it arrives as the `Busy` → `Idle` transition from the phase layer.
#[test]
fn a_completed_command_reports_its_output_once_with_no_redundant_event() {
    let fixture = Fixture::new("monitors-2-10-instrumented");
    let w = fixture.wire(
        vec![
            output(b"\x1b]133;A\x07$ "),
            output(b"\x1b]133;B\x07dir"),
            output(b"\x1b]133;C\x07file-one\r\nfile-two\r\n"),
            output(b"\x1b]133;D;0\x07"),
        ],
        true,
    );

    wait_until("the whole script to be applied", || {
        w.input.observed().events_applied >= 4
    });
    wait_until("a changed event reporting a replayed region", || {
        drain(&w.bus).iter().any(|e| {
            matches!(e.kind, MonitorEventKind::Changed { region_bytes, .. }
                              if region_bytes > 0)
        })
    });
    std::thread::sleep(Duration::from_millis(200));

    let events = drain(&w.bus);
    let changed: Vec<&MonitorEvent> = events
        .iter()
        .filter(|e| e.kind.tag() == MonitorKindTag::Changed)
        .collect();
    assert_eq!(
        changed.len(),
        1,
        "expected exactly one coalesced Changed event, got {}: {:?}",
        changed.len(),
        tags(&events)
    );
    match changed[0].kind {
        MonitorEventKind::Changed {
            since,
            until,
            region_bytes,
            ..
        } => {
            // The read number that proves a diff ran, rather than an empty result shaped like one.
            assert!(
                region_bytes > 0,
                "the Changed event reports a zero-byte replay for a command that printed output"
            );
            assert!(until > since, "the reported span is empty or inverted");
            // The offset walk anchors from 0 on a first report, so the span must reach the position
            // the scanner has actually consumed to — otherwise some output went unreported.
            assert_eq!(
                until,
                w.input.stream_position(),
                "the span does not reach the scanner's position, so output went unreported"
            );
        }
        ref other => panic!("expected Changed, got {other:?}"),
    }
    // A cleanly-diffed envelope must NOT also produce an "unavailable" report — that would mean the
    // envelope replay failed.
    assert!(
        !events
            .iter()
            .any(|e| e.kind.tag() == MonitorKindTag::ChangedUnavailable),
        "a cleanly-diffed envelope produced an unavailable report: {:?}",
        tags(&events)
    );
    // And the state path reported the command's phase, from OSC 133 rather than from a heuristic.
    assert!(
        events
            .iter()
            .any(|e| matches!(e.kind.tag(), MonitorKindTag::Idle | MonitorKindTag::Busy)),
        "no state transition was reported for a command that ran and completed: {:?}",
        tags(&events)
    );
}

/// **A shell whose envelope has no output span produces a NAMED variant, not an empty diff.**
///
/// The documented Windows Terminal PowerShell profile emits `A`/`B`/`D` but never `C`, so its
/// envelopes close with `output: None`. Acceptance item 5: that must surface as
/// `ChangedUnavailable { NoOutputSpan }` rather than a `Changed` with zero rows, because "the
/// command printed nothing" and "there was nothing to anchor a diff on" are different facts.
#[test]
fn an_envelope_with_no_output_span_publishes_a_named_unavailable_variant() {
    let fixture = Fixture::new("monitors-2-10-no-output-span");
    // A, then B, then a new prompt A closes the first envelope with no `C` ever seen.
    let w = fixture.wire(
        vec![
            output(b"\x1b]133;A\x07PS> "),
            output(b"\x1b]133;B\x07Get-ChildItem"),
            output(b"\r\n\x1b]133;A\x07PS> "),
        ],
        true,
    );

    wait_until("a ChangedUnavailable event", || {
        drain(&w.bus)
            .iter()
            .any(|e| e.kind.tag() == MonitorKindTag::ChangedUnavailable)
    });

    let events = drain(&w.bus);
    let unavailable = events
        .iter()
        .find(|e| e.kind.tag() == MonitorKindTag::ChangedUnavailable)
        .expect("a ChangedUnavailable event");
    match &unavailable.kind {
        MonitorEventKind::ChangedUnavailable { reason, .. } => {
            assert_eq!(
                *reason,
                protocol::daemon_msg::DiffUnavailable::NoOutputSpan,
                "the wrong unavailable reason was reported"
            );
        }
        other => panic!("expected ChangedUnavailable, got {other:?}"),
    }
}

/// Retained history keeps absolute offsets: later raw output and a retained command still replay.
#[test]
fn output_and_retained_envelopes_continue_after_replay_window_rollover() {
    let fixture = Fixture::new("monitors-2-10-rollover");
    let mut script = Vec::new();
    for i in 0..(manifoldd::monitors::RETAINED_REPLAY_EVENTS + 40) {
        script.push(output(
            format!("filler {i} {}\r\n", "x".repeat(i % 13)).as_bytes(),
        ));
        if i % 7 == 0 {
            script.push(PtyEvent::Resized {
                epoch: i as u64 + 1,
                size: TermSize::new(24, 80),
            });
        }
    }
    script.extend([
        output(b"\x1b]133;A\x07$ "),
        output(b"\x1b]133;B\x07echo result"),
        output(b"\x1b]133;C\x07result\r\n"),
        output(b"\x1b]133;D;0\x07"),
    ]);
    let final_bytes = b"\r\nAFTER ROLLOVER";
    script.push(output(final_bytes));
    let expected_end: u64 = script
        .iter()
        .map(|event| match event {
            PtyEvent::Output(bytes) => bytes.len() as u64,
            PtyEvent::Resized { .. } => 0,
        })
        .sum();
    let total = script.len();
    let w = fixture.wire(script, true);

    // The source is asked for the next event only after the preceding observer turn finishes.
    // This independent precondition proves the final publication was attempted before inspecting it.
    wait_until("the script and its observer turns to complete", || {
        w.drained.load(Ordering::SeqCst) && w.monitor.turns_observed() >= total as u64
    });
    assert_eq!(w.input.stream_position(), expected_end);
    let envelopes = w.input.closed_envelopes_since(0);
    assert_eq!(envelopes.len(), 1, "the retained command did not complete");
    assert!(
        envelopes[0].output.is_some(),
        "the command has no output anchor"
    );
    let events = drain(&w.bus);
    let final_change = events
        .iter()
        .find(|event| {
            matches!(event.kind,
        MonitorEventKind::Changed { until, .. } if until == expected_end)
        })
        .expect("no Changed publication reached the final offset after replay rollover");
    match final_change.kind {
        MonitorEventKind::Changed {
            since,
            until,
            region_bytes,
            changed_rows,
            ..
        } => {
            assert_eq!(since, expected_end - final_bytes.len() as u64);
            assert_eq!(until, expected_end);
            assert_eq!(region_bytes, final_bytes.len() as u64);
            assert!(
                changed_rows > 0,
                "the final visible output did not change a row"
            );
        }
        ref other => panic!("expected Changed, got {other:?}"),
    }
    assert!(
        !events
            .iter()
            .any(|event| matches!(event.kind, MonitorEventKind::ChangedUnavailable { .. })),
        "retained marks must replay on both monitor paths: {events:?}"
    );
}

/// An envelope older than retained history is disclosed as evicted, while new raw output continues.
#[test]
fn a_command_spanning_replay_eviction_reports_its_evicted_mark() {
    let fixture = Fixture::new("monitors-2-10-evicted-command");
    let mut script = vec![
        output(b"\x1b]133;A\x07$ "),
        output(b"\x1b]133;B\x07long-command"),
        output(b"\x1b]133;C\x07"),
    ];
    let mark: u64 = script
        .iter()
        .map(|event| match event {
            PtyEvent::Output(bytes) => bytes.len() as u64,
            PtyEvent::Resized { .. } => 0,
        })
        .sum();
    for i in 0..(manifoldd::monitors::RETAINED_REPLAY_EVENTS + 40) {
        script.push(output(
            format!("command {i} {}\r\n", "x".repeat(i % 11)).as_bytes(),
        ));
        if i % 9 == 0 {
            script.push(PtyEvent::Resized {
                epoch: i as u64 + 1,
                size: SIZE,
            });
        }
    }
    script.push(output(b"\x1b]133;D;0\x07"));
    let bytes = |event: &PtyEvent| match event {
        PtyEvent::Output(bytes) => bytes.len() as u64,
        PtyEvent::Resized { .. } => 0,
    };
    let expected_end: u64 = script.iter().map(bytes).sum();
    let window_start: u64 = script
        .iter()
        .take(script.len() - manifoldd::monitors::RETAINED_REPLAY_EVENTS)
        .map(bytes)
        .sum();
    let total = script.len();
    let w = fixture.wire(script, true);
    wait_until("the long command and observer to finish", || {
        w.drained.load(Ordering::SeqCst) && w.monitor.turns_observed() >= total as u64
    });
    let envelopes = w.input.closed_envelopes_since(0);
    assert_eq!(
        envelopes.len(),
        1,
        "the command completion was not observed"
    );
    assert_eq!(envelopes[0].output.expect("output span").start, mark);
    assert!(
        window_start > mark,
        "fixture did not evict the command mark"
    );
    let events = drain(&w.bus);
    assert!(events.iter().any(|event| matches!(event.kind,
        MonitorEventKind::ChangedUnavailable {
            envelope: Some(id),
            reason: protocol::daemon_msg::DiffUnavailable::MarkEvicted { mark: actual, window_start: start },
        } if id == envelopes[0].id && actual == mark && start == window_start)),
        "the evicted envelope was not positively disclosed: {events:?}");
    assert!(
        events.iter().any(|event| matches!(event.kind,
        MonitorEventKind::Changed { until, region_bytes, .. }
            if until == expected_end && region_bytes == b"\x1b]133;D;0\x07".len() as u64)),
        "raw output did not continue after the envelope was evicted: {events:?}"
    );
}

// -------------------------------------------------------------------------------------------
// The state path: transitions only, and never silence
// -------------------------------------------------------------------------------------------

/// **A session that reaches no verdict says so.** Decision D7: on an uninstrumented shell the
/// honest answer is `Undetermined`, and it is *published* rather than swallowed — otherwise a
/// monitor that cannot reach a verdict is indistinguishable from one that is dead.
///
/// The positive liveness assertion comes first, from `turns_observed`, which is not the event
/// stream.
#[test]
fn a_session_that_reaches_no_verdict_publishes_undetermined_rather_than_going_quiet() {
    let fixture = Fixture::new("monitors-2-10-undetermined");
    let w = fixture.wire(vec![output(b"some output\r\n")], true);

    // POSITIVE FIRST: the monitor consumed turns. Without this, everything below could be true of a
    // monitor that was never attached to anything.
    wait_until("the monitor to consume at least 3 pump turns", || {
        w.monitor.turns_observed() >= 3
    });
    assert!(
        w.monitor.turns_observed() > 0,
        "the liveness instrument never moved, so nothing below means anything"
    );

    wait_until("an Undetermined event", || {
        drain(&w.bus)
            .iter()
            .any(|e| e.kind.tag() == MonitorKindTag::Undetermined)
    });

    let events = drain(&w.bus);
    let undetermined = events
        .iter()
        .find(|e| e.kind.tag() == MonitorKindTag::Undetermined)
        .expect("an Undetermined event");
    match &undetermined.kind {
        MonitorEventKind::Undetermined { reason, .. } => {
            // The reason must be a real gate, not a default. A fresh session that has just spoken
            // has not settled yet, so this is the honest one.
            assert!(
                matches!(
                    reason,
                    UndeterminedReason::NotSettledYet { .. } | UndeterminedReason::RecentOutput { .. }
                ),
                "the refusal reason is not one of the gates that should be holding here: {reason:?}"
            );
        }
        other => panic!("expected Undetermined, got {other:?}"),
    }
}

/// **State events are published on TRANSITION, not per pump turn.**
///
/// The idle arm runs ten times a second forever. Without transition-keying, a quiet session would
/// publish ten events a second and coalescing would merely hide the flood behind a large count.
///
/// Asserted as a **bound on growth while the state is unchanged**, with the positive liveness
/// assertion first: turns keep advancing, and the state-event count does not.
#[test]
fn a_steady_state_publishes_no_further_events_while_turns_keep_advancing() {
    let fixture = Fixture::new("monitors-2-10-transitions");
    let w = fixture.wire(vec![output(b"settling\r\n")], true);

    wait_until("the first state event", || {
        !drain(&w.bus).is_empty() && w.monitor.turns_observed() >= 3
    });
    // Let it reach a stable state.
    std::thread::sleep(Duration::from_millis(400));
    let events_before = drain(&w.bus).len();
    let turns_before = w.monitor.turns_observed();

    // Now wait for many more pump turns with no new input at all.
    wait_until("at least 8 more pump turns", || {
        w.monitor.turns_observed() >= turns_before + 8
    });

    let events_after = drain(&w.bus).len();
    let turns_after = w.monitor.turns_observed();

    // POSITIVE: the pump really did turn many more times. This is what makes the negative below a
    // statement about transition-keying rather than about a dead pump.
    assert!(
        turns_after >= turns_before + 8,
        "the pump did not turn enough times for this test to prove anything"
    );
    // NEGATIVE, now meaningful: no flood.
    assert!(
        events_after <= events_before + 1,
        "a steady state published {} new events across {} pump turns — state events are not \
         transition-keyed",
        events_after - events_before,
        turns_after - turns_before
    );
}

/// **The stream closing is an EVENT, not events stopping.**
///
/// "The session ended" and "the session went quiet" are the same observation unless the end is
/// reported. This asserts the `NotObserving { CaptureClosed }` event arrives.
#[test]
fn a_disconnecting_stream_publishes_not_observing() {
    let fixture = Fixture::new("monitors-2-10-disconnect");
    // keep_alive: false — the source disconnects once the script runs out.
    let w = fixture.wire(vec![output(b"last words\r\n")], false);

    wait_until("the source to disconnect", || {
        w.drained.load(Ordering::SeqCst)
    });
    wait_until("a NotObserving event", || {
        drain(&w.bus)
            .iter()
            .any(|e| e.kind.tag() == MonitorKindTag::NotObserving)
    });

    let events = drain(&w.bus);
    let lost = events
        .iter()
        .find(|e| e.kind.tag() == MonitorKindTag::NotObserving)
        .expect("a NotObserving event");
    match &lost.kind {
        MonitorEventKind::NotObserving { reason } => {
            assert_eq!(
                *reason,
                NotObservingReason::CaptureClosed,
                "a closed stream must be reported as CaptureClosed, not as another cause"
            );
        }
        other => panic!("expected NotObserving, got {other:?}"),
    }
    // Reported ONCE, not once per turn.
    let count = events
        .iter()
        .filter(|e| e.kind.tag() == MonitorKindTag::NotObserving)
        .count();
    assert_eq!(count, 1, "the loss of liveness was reported {count} times");
}

/// Coalescing, observed through the live monitor rather than the bus in isolation: a burst of output
/// while nothing has been delivered produces one `Changed` carrying a count above 1.
///
/// The count is asserted as **exactly** the number of published changed signals the monitor
/// reports, not as "at least one" — so a coalescer that dropped signals instead of counting them
/// fails.
#[test]
fn a_burst_of_output_coalesces_into_one_counted_changed_event() {
    let fixture = Fixture::new("monitors-2-10-coalesce");
    let script: Vec<PtyEvent> = (0..6).map(|i| output(format!("line {i}\r\n").as_bytes())).collect();
    let w = fixture.wire(script, true);

    wait_until("all six events to be applied", || {
        w.input.observed().events_applied >= 6
    });
    // Give the monitor a moment past the last apply so every changed signal has been published.
    std::thread::sleep(Duration::from_millis(200));

    let events = drain(&w.bus);
    let changed: Vec<&MonitorEvent> = events
        .iter()
        .filter(|e| e.kind.tag() == MonitorKindTag::Changed)
        .collect();
    assert_eq!(
        changed.len(),
        1,
        "six rapid output events produced {} Changed events instead of one coalesced one",
        changed.len()
    );
    assert!(
        changed[0].count > 1,
        "the coalesced Changed event carries count {} — the burst was not counted",
        changed[0].count
    );
    // Nothing was lost: every signal the monitor published is accounted for by the bus.
    assert_eq!(
        w.monitor.published(),
        w.bus.published_total(),
        "the monitor and the bus disagree about how many events were published"
    );
    assert_eq!(
        w.monitor.refused(),
        0,
        "the bus refused publishes on a healthy path, asserted as a read zero"
    );
}

// -------------------------------------------------------------------------------------------
// Teardown
// -------------------------------------------------------------------------------------------

/// **Teardown parity: stopping the assembly leaks no thread, and the monitor does not keep the
/// assembly itself alive.**
///
/// The teardown-parity diff against `daemon_2_3.rs` / `daemon_2_4.rs` is in the report; what applies
/// *here* is the no-leak half. `pump_exited` is a **positive** signal — set by the pump on its way
/// out — so "no thread was left behind" is an asserted value rather than an absence of evidence,
/// which is the distinction `docs/agent-workflow.md` §7's sibling shape is about.
///
/// # What the `Weak` back-reference actually buys, corrected
///
/// An earlier version of this test claimed an `Arc` from the monitor back to the `InputState` would
/// mean "the pump would never be joined", and asserted `Arc::strong_count(&input) >= 1` — which is
/// a **tautology on a live `Arc` and cannot fail**. A review gate caught both halves.
///
/// The stated mechanism was also wrong for this daemon: the registry calls `stop_input_state()`
/// explicitly at both teardown sites, so the pump *is* joined either way. The real cost of a
/// reference cycle is a **leak**: the `InputState`, its `VtGrid`, and the monitor's replay window of
/// up to [`manifoldd::monitors::RETAINED_REPLAY_EVENTS`] events would stay allocated for the life of
/// the daemon, per session, with the threads stopped and nobody able to free them.
///
/// So the assertion is the one that can actually fail: hold a `Weak`, drop every `Arc`, and require
/// that the `Weak` no longer upgrades. A cycle makes `upgrade()` keep returning `Some`.
#[test]
fn stopping_the_assembly_joins_the_pump_and_the_monitor_does_not_keep_it_alive() {
    let fixture = Fixture::new("monitors-2-10-teardown");
    let w = fixture.wire(vec![output(b"work\r\n")], true);
    wait_until("the monitor to be live", || w.monitor.turns_observed() >= 2);

    let stopped_at = Instant::now();
    w.input.stop();
    let elapsed = stopped_at.elapsed();

    // Positive no-leak signal, not an absence.
    assert!(
        w.input.observed().pump_exited,
        "the pump thread did not run to completion, so a thread may have been left behind"
    );
    // Bounded by construction at one poll, the same property `InputState::stop` documents. The
    // bound here is loose on purpose: it catches a wedge, and it is not a latency claim.
    assert!(
        elapsed < Duration::from_secs(2),
        "stop() took {elapsed:?}, which is not bounded-by-construction behaviour"
    );

    // The monitor still answers after the stop — it is a plain object, not a thread — and its
    // counters are the record of what it saw.
    assert!(
        w.monitor.turns_observed() > 0,
        "the monitor's own instrument is empty after a clean run"
    );

    // **The real no-leak assertion, and it can fail.** Take a `Weak`, then drop every strong
    // reference this test holds — the `InputState` and the monitor that observes it. If the monitor
    // held an `Arc` back to the `InputState` the two would keep each other alive and `upgrade()`
    // would still return `Some`, leaking the assembly, its grid and its replay window per session.
    let Wired {
        input,
        monitor,
        bus,
        drained,
    } = w;
    let watch = Arc::downgrade(&input);
    assert!(
        watch.upgrade().is_some(),
        "the Weak does not resolve while a strong reference is still held, so the check below \
         would pass for the wrong reason"
    );
    drop(input);
    drop(monitor);
    drop(bus);
    drop(drained);
    assert!(
        watch.upgrade().is_none(),
        "the InputState outlived every strong reference to it — the monitor is holding a cycle, so \
         the assembly, its grid and its replay window leak for the life of the daemon"
    );
}

/// **Stopping the assembly publishes `NotObserving { MonitorStopped }`, deterministically.**
///
/// # This test exists because the teardown-parity diff found the variant was decorative
///
/// Acceptance item 10 asks for a diff of which teardown assertions the existing suites carry against
/// which apply to monitors. Doing that diff surfaced a defect rather than a gap in coverage:
/// `stop()` sets its flag, the pump's loop condition then fails, and the pump exited **without
/// taking another turn** — so the monitor was never told, and `NotObservingReason::MonitorStopped`
/// was reachable only when a turn happened to be in flight as the flag was set. Racy, so no test
/// could assert it, so the variant was an unreachable branch sitting beside reachable ones — the
/// shape `docs/agent-workflow.md` §6 warns about.
///
/// The fix is `Turn::Stopped`, emitted after the pump's loop. A client watching a session now learns
/// that the daemon stopped watching it, instead of inferring it from events ceasing — which is the
/// same "silence means two different things" problem this whole task is about, at teardown.
#[test]
fn stopping_the_assembly_publishes_monitor_stopped() {
    let fixture = Fixture::new("monitors-2-10-stopped-event");
    let w = fixture.wire(vec![output(b"working\r\n")], true);
    wait_until("the monitor to be live", || w.monitor.turns_observed() >= 2);

    // POSITIVE FIRST: no MonitorStopped before we ask for one, on a monitor that is demonstrably
    // publishing other things. Without the second half this would pass on a dead monitor.
    assert!(
        w.monitor.published() >= 1,
        "the monitor published nothing, so the absence below proves nothing"
    );
    assert!(
        !drain(&w.bus).iter().any(|e| matches!(
            e.kind,
            MonitorEventKind::NotObserving {
                reason: NotObservingReason::MonitorStopped
            }
        )),
        "MonitorStopped was published before stop() was ever called"
    );

    w.input.stop();

    let events = drain(&w.bus);
    assert!(
        events.iter().any(|e| matches!(
            e.kind,
            MonitorEventKind::NotObserving {
                reason: NotObservingReason::MonitorStopped
            }
        )),
        "stop() did not publish MonitorStopped, so a client cannot tell 'we stopped watching' from \
         'the session went quiet': {:?}",
        tags(&events)
    );
    // The positive no-leak signal still holds: the final turn runs before the pump records its exit.
    assert!(
        w.input.observed().pump_exited,
        "the pump did not run to completion after publishing its final turn"
    );
}

/// Closing the bus stops publication **visibly**: the monitor counts the refusals rather than
/// discarding them silently.
#[test]
fn publishes_after_the_bus_closes_are_counted_as_refusals() {
    let fixture = Fixture::new("monitors-2-10-closed-bus");
    let w = fixture.wire(vec![output(b"before close\r\n")], true);
    wait_until("the monitor to publish something", || {
        w.monitor.published() >= 1
    });

    w.bus.close();
    let refused_before = w.monitor.refused();
    // The pump keeps turning, so the monitor keeps trying to publish state transitions. Wait for a
    // refusal to be counted.
    wait_until("a refused publish to be counted", || {
        w.monitor.refused() > refused_before
    });

    assert!(
        w.monitor.refused() > 0,
        "publishes after close were discarded without being counted"
    );
    // And a fetch tells the client the bus is closed rather than looking like a quiet stream.
    assert!(
        w.bus.get_events(0, 0).closed,
        "a closed bus does not disclose that it is closed"
    );
}

// -------------------------------------------------------------------------------------------
// Acceptance item 2: end-to-end latency, measured on the live pump
// -------------------------------------------------------------------------------------------

/// A source the test feeds one event at a time, so a signal's arrival is an instant the test knows.
struct Fed {
    chunks: Receiver<PtyEvent>,
}

impl EventSource for Fed {
    fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError> {
        self.chunks.recv_timeout(timeout)
    }

    fn lagged(&self) -> u64 {
        0
    }
}

/// **Acceptance item 2, end to end and on the real pump.** MAX latency from "the signal reaches the
/// session's event source" to "a blocking `GetEvents` hands the event to a client", over 120
/// transitions, reported as the max and not the mean.
///
/// # Why this is a different measurement from the bus unit test's
///
/// `src/monitors/tests.rs` measures publish -> delivery: the bus half. This measures the **whole**
/// path — the pump waking on the event, applying it to the scanner and screen, the monitor running
/// the diff and publishing, and the parked client waking. That is the number acceptance item 2 asks
/// for, and it is the one that would expose a timer anywhere in the chain.
///
/// The discriminator §2.2 specifies: the bound is far below the smallest interval constant in this
/// daemon (100 ms — `PUMP_POLL`, `CONSUMER_POLL`, `HEARTBEAT_POLL`). An implementation that noticed
/// the signal on the pump's *idle* arm instead of its event arm would show a max in the tens of
/// milliseconds and average about half a poll; one that piggybacked on the poll boundary could not
/// come near single digits. Each signal is fed at a moment uncorrelated with any interval, because
/// the previous iteration's completion time is what schedules it.
#[test]
fn max_end_to_end_signal_to_event_latency_on_a_live_pump() {
    let fixture = Fixture::new("monitors-2-10-latency");
    let (feed, chunks) = mpsc::channel::<PtyEvent>();
    let grid = VtGrid::attach(fixture.bridge.subscribe(), SIZE, SCROLLBACK).expect("grid");
    let input = Arc::new(
        InputState::from_parts(Box::new(Fed { chunks }), grid, Box::new(|| true))
            .expect("attaching the assembly"),
    );
    let bus = Arc::new(EventBus::new());
    let monitor =
        SessionMonitor::attach(SESSION, Arc::clone(&bus), &input).expect("attaching the monitor");

    let transitions = 120usize;
    let mut cursor = 0u64;
    let mut samples: Vec<Duration> = Vec::with_capacity(transitions);

    for i in 0..transitions {
        let payload = format!("row {i} of the latency sweep\r\n");
        // t0: the instant the signal becomes available to the session's event source.
        let t0 = Instant::now();
        feed.send(output(payload.as_bytes())).expect("feeding");
        // A blocking fetch. It returns when the monitor publishes, which is the whole point: if this
        // ever times out, the notify path is broken rather than slow.
        let fetched = bus.get_events(cursor, 5_000);
        let t1 = Instant::now();
        assert!(
            !fetched.events.is_empty(),
            "iteration {i}: the blocking fetch returned nothing, so the notify path is broken"
        );
        cursor = fetched.cursor;
        samples.push(t1.duration_since(t0));
    }

    samples.sort_unstable();
    let max = *samples.last().expect("samples");
    let median = samples[samples.len() / 2];
    let p99 = samples[(samples.len() * 99) / 100];
    println!(
        "2.10 END-TO-END signal->event over {transitions} transitions: MAX {:.3} ms \
         (p99 {:.3} ms, median {:.3} ms)",
        max.as_secs_f64() * 1000.0,
        p99.as_secs_f64() * 1000.0,
        median.as_secs_f64() * 1000.0,
    );

    // Positive liveness: the monitor really did consume this many turns, so the numbers above are
    // measurements of work rather than of an idle loop.
    assert!(
        monitor.turns_observed() >= transitions as u64,
        "the monitor consumed only {} turns for {transitions} signals",
        monitor.turns_observed()
    );
    assert_eq!(
        bus.dropped_total(),
        0,
        "the sweep dropped events, so the latencies are not of a complete stream"
    );
    // The bound. 20 ms is a fifth of the smallest interval constant in this daemon: a path that
    // waited on any of them could not fit under it, and a path that waited on the pump's idle arm
    // would average ~50 ms.
    assert!(
        max < Duration::from_millis(20),
        "MAX end-to-end latency was {:.3} ms; anything approaching the 100 ms interval constants \
         means a timer is on the notify path",
        max.as_secs_f64() * 1000.0
    );
}

// -------------------------------------------------------------------------------------------
// The live PowerShell arm — acceptance item 11
// -------------------------------------------------------------------------------------------

/// Windows/ConPTY is the primary platform, and **PowerShell under its default profile is the shell
/// where a dead monitor is hardest to tell from a quiet one**: it emits no OSC 133 `C` mark at all
/// (measured, `daemon/spikes/osc133-powershell.md`), so every verdict is heuristic or refused and
/// there are no closed envelopes with an output span. Everything above runs against a scripted
/// source; this runs against a real child under a real pseudoconsole, through the registry's own
/// wiring.
#[cfg(windows)]
mod live_powershell {
    use super::*;
    use manifoldd::registry::Registry;
    use manifoldd::spawn::pty::{ConPtyHost, PtySpawner};
    use manifoldd::spawn::SpawnSpec;

    /// **The acceptance-11 arm, and the D7 hazard measured on the default box.**
    ///
    /// A real `powershell.exe` session must produce *events*, not silence. The specific failure this
    /// rules out: a monitor that only emitted on OSC 133-authoritative verdicts would be
    /// permanently quiet here — and permanently quiet is exactly what a monitor that never started
    /// looks like.
    ///
    /// Three things are asserted, in this order, and the order is the point:
    /// 1. **Positive liveness from a mechanism that is not the event stream** — the assembly's own
    ///    `observed()` counters, proving bytes really flowed from a real child.
    /// 2. **A blocking `GetEvents` returns because an event exists**, not because it timed out.
    /// 3. Every event's session id is this session's, and the degradations are *named*.
    #[test]
    fn a_live_powershell_session_publishes_events_rather_than_going_quiet() {
        let (spawner, pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning the ConPTY host");
        println!("pinned ConPTY host: {pinned}");
        let registry = Registry::new();
        let spec = SpawnSpec {
            program: "powershell.exe".into(),
            args: vec!["-NoLogo".into(), "-NoProfile".into()],
            cwd: None,
            size: SIZE,
        };
        let info = registry.create(&spawner, &spec).expect("spawning powershell");
        let session = registry.get(info.id).expect("the session");
        let input = session
            .input_state()
            .expect("a PTY-backed session must own an input-state assembly")
            .clone();

        // 1. POSITIVE LIVENESS FIRST, and not from the event stream: real bytes from a real child.
        wait_until(
            "the assembly to observe real output from powershell",
            || {
                let o = input.observed();
                o.output_bytes >= 1 && o.pump_ticks >= 1
            },
        );
        let observed = input.observed();
        println!("live powershell assembly: {observed:?}");
        assert!(
            observed.events_applied >= 1,
            "no event was applied from a live child: {observed:?}"
        );

        // 2. A BLOCKING fetch that returns because something happened. The wait is generous; what
        //    matters is that it comes back with events well inside it rather than timing out empty.
        let started = Instant::now();
        let fetched = registry.events().get_events(0, 5_000);
        let elapsed = started.elapsed();
        println!(
            "powershell events after {elapsed:?}: published_total={} tags={:?}",
            fetched.published_total,
            tags(&fetched.events)
        );
        assert!(
            !fetched.events.is_empty(),
            "a live powershell session published NOTHING in {elapsed:?} — on the default box that \
             is indistinguishable from a dead monitor, which is the one thing this task must not \
             ship. published_total={}",
            fetched.published_total
        );
        assert!(
            fetched.published_total > 0,
            "the bus's own monotone counter never moved"
        );
        assert_eq!(
            fetched.dropped_total, 0,
            "the healthy path must report a read zero for drops"
        );

        // 3. Every event belongs to this session, and nothing is an unnamed silence.
        for event in &fetched.events {
            assert_eq!(
                event.session, info.id,
                "an event names a session this test did not create: {event:?}"
            );
            assert!(
                event.count >= 1,
                "an event carries a zero count: {event:?}"
            );
        }
        // On an uninstrumented shell the honest report is a refusal, and it must be PRESENT and
        // named rather than absent. Either a state event or a changed event is acceptable; what is
        // not acceptable is neither.
        assert!(
            fetched.events.iter().any(|e| matches!(
                e.kind.tag(),
                MonitorKindTag::Changed
                    | MonitorKindTag::ChangedUnavailable
                    | MonitorKindTag::Undetermined
                    | MonitorKindTag::Idle
                    | MonitorKindTag::Busy
                    | MonitorKindTag::Waiting
            )),
            "nothing but bookkeeping was published: {:?}",
            tags(&fetched.events)
        );

        // Teardown through the daemon's own path, and leave no process behind.
        let outcome = manifoldd::registry::teardown(&session, None);
        println!("teardown: {outcome:?}");
        assert!(
            !session.is_running(),
            "the test left a real powershell process running"
        );
        assert!(
            input.observed().pump_exited,
            "the input-state pump did not run to completion after teardown — a thread may be leaked"
        );
    }

    /// **A second blocking fetch on a genuinely quiet real session parks for its whole timeout.**
    ///
    /// The unit test proves this against a synthetic bus. This proves it against the real daemon
    /// wiring, where a live PowerShell child is sitting at its prompt: once the cursor is caught up,
    /// asking again must block rather than spin. That is the difference between a notification and a
    /// poll, measured on the shipping path.
    #[test]
    fn a_caught_up_cursor_on_a_live_powershell_session_blocks_instead_of_spinning() {
        let (spawner, _pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning");
        let registry = Registry::new();
        let spec = SpawnSpec {
            program: "powershell.exe".into(),
            args: vec!["-NoLogo".into(), "-NoProfile".into()],
            cwd: None,
            size: SIZE,
        };
        let info = registry.create(&spawner, &spec).expect("spawning powershell");
        let session = registry.get(info.id).expect("the session");
        let input = session.input_state().expect("assembly").clone();

        wait_until("real output to arrive", || {
            input.observed().output_bytes >= 1
        });

        // Catch the cursor up on everything, repeatedly, until a non-blocking fetch is empty. The
        // startup burst is still arriving, so this may take a few rounds.
        let mut cursor = 0u64;
        let deadline = Instant::now();
        loop {
            let fetched = registry.events().get_events(cursor, 0);
            cursor = fetched.cursor;
            if fetched.events.is_empty() {
                break;
            }
            assert!(
                deadline.elapsed() < SETTLE,
                "the session never stopped producing events, so this test cannot run"
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        // POSITIVE: the bus is demonstrably functional — it has published things already.
        let before = registry.events().published_total();
        assert!(
            before > 0,
            "nothing was ever published, so a subsequent empty answer proves nothing"
        );

        // Now the measurement. A short, deliberate window: long enough to be unambiguous, short
        // enough that a live shell is unlikely to speak inside it.
        let wait_ms = 250;
        let started = Instant::now();
        let fetched = registry.events().get_events(cursor, wait_ms);
        let elapsed = started.elapsed();
        println!(
            "quiet live fetch: {elapsed:?}, {} events, waited_ms={}",
            fetched.events.len(),
            fetched.waited_ms
        );

        if fetched.events.is_empty() {
            // The case under test: nothing to say, so it must have PARKED for the full window.
            assert!(
                elapsed >= Duration::from_millis(wait_ms),
                "an empty fetch on a live session returned after {elapsed:?}, short of its \
                 {wait_ms}ms window — that is a poll, not a notification"
            );
        } else {
            // The shell spoke inside the window, which is a legitimate outcome rather than a
            // failure — but then the fetch must have been WOKEN, so it must not have run the full
            // window. Asserting this rather than skipping keeps the test meaningful either way.
            assert!(
                elapsed < Duration::from_millis(wait_ms),
                "the fetch returned events but still burned its whole {wait_ms}ms window, so it was \
                 not woken by them"
            );
        }

        manifoldd::registry::teardown(&session, None);
        assert!(!session.is_running(), "left a powershell process running");
    }
}
