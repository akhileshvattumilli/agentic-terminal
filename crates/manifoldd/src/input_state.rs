//! Per-session input state — task 2.9b, **rounds 1 and 2**.
//!
//! What is this session waiting for? Round 1 (orchestrator decision D6) built the live per-session
//! assembly, the instrument that says whether the assembly is actually observing anything, and the
//! measured shell-integration state — everything that has to be true *before* a verdict can be
//! believed. Round 2 adds the layer that produces verdicts: a computed quiescence band, the cursor
//! parking gate, and the named text recognizers in [`crate::wedge_detectors`].
//!
//! The gate between the two rounds was deliberate, and it is the reason this module reads the way
//! it does: **"the pipeline is alive" and "the pipeline's verdicts are right" are two claims that
//! must not blur.** The first is [`InputState::liveness`] and is proven by read numbers; the second
//! is [`classify`] and is a pure function of declared evidence.
//!
//! # What this module answers, and with what standing
//!
//! - `AtPrompt` / `Running` with [`Confidence::Osc133`], **where OSC 133 is authoritative** — the
//!   shell said so, and per 2.9a rec 11.1 (graded *measured and reproduced*: the spike's detector
//!   D4 was never wrong) that answer is primary and may not be overridden by anything below it.
//!   Available on **zero** of the shells a user arrives with: a bare `powershell.exe` and a bare
//!   `cmd.exe` both emit no marks at all, measured. That is why the layer below exists and why
//!   shipping the profile snippet is on the critical path rather than being polish (2.9a rec 11.3a,
//!   graded *measured once, and externally* — it rests on 2.7's arm, not on 2.9a's).
//! - `AwaitingInput { wedge }` / `AtPrompt` with [`Confidence::Heuristic`], from the text of the
//!   cursor's row, after every structural gate has passed. 2.9a's headline finding, reproduced by
//!   its gate, is that **nothing structural separates a password prompt from a busy silent program
//!   — only the text does**; the four wedge recognizers and the prompt-tail rule are that text
//!   layer, and their false-positive surface is a measured number rather than an argument.
//! - `Unknown` otherwise, with the reason in [`Basis`]. This is decision D1: `Unknown` is a
//!   first-class fourth state and the default, because under three states every unclassifiable
//!   observation has to be forced into an answer and both available answers fail unrecoverably — a
//!   false wake at a computing program, or a false calm at a wedged password prompt. **The
//!   recommendation this rests on (2.9a rec 11.2) is graded *argued*, not measured**: the
//!   indistinguishability that motivates it was measured, the *necessity* of a fourth state was
//!   not. It is a ruled design position and it is recorded here as one.
//!
//! # The four recommendations this module depends on that are ARGUED, not measured
//!
//! Reproduced from the 2.9a gate's triage table as graded; **no grade is upgraded here.** Anywhere
//! the code below rests on one of them, the comment says so.
//!
//! | rec | what it says | grade | where it lives here |
//! |---|---|---|---|
//! | 11.2 | `Unknown` as a fourth state and the default | *argued* | [`SessionActivity::Unknown`] |
//! | 11.3(b) | never treat "not quiet" as evidence of `Running` | *argued* — the gate's strongest argued item | [`Basis::RecentOutput`] |
//! | 11.3(c) | a fresh session is unknown until quiet once | *measured once, uncommitted* | [`Counters::settled`] |
//! | 11.5 | report a confidence, not a boolean | *argued* | [`Confidence`] |
//! | 11.6 | never write to the child to probe state | *argued* | the whole passive design; see below |
//!
//! Two of them — 11.3(b) and 11.3(c) — are **load-bearing safety resting on ungraded evidence**,
//! which is why decision D5's amendment gives each its own acceptance criterion and its own test
//! rather than letting either ship as design intent. See [`QUIET_BAND`].
//!
//! # The central hazard, and why this module holds its own subscription
//!
//! **"The session has been quiet for N ms" is produced by a waiting program, by a computing
//! program, and by a capture path that died twenty minutes ago.** The third one is the dangerous
//! one, because *"the user is being asked for a password"* and *"our reader is dead"* are the same
//! observation, and the second is silent by nature.
//!
//! A [`crate::vt_grid::Snapshot`] cannot separate them: it carries no applied-events counter and
//! no last-output timestamp, and [`crate::vt_grid::GridHealth`] counts only events that were
//! *missed*, so **a quiet grid and a dead pump produce a byte-identical snapshot**. What makes a
//! passive proof possible at all is that [`crate::spawn::Terminal::subscribe`] supports
//! independent subscribers: this module therefore takes **its own** event stream, maintains **its
//! own** counters on **its own** pump thread, and infers nothing about its liveness from the grid.
//! The grid's health is reported alongside ([`InputStateReport::grid`]) for the consumer's benefit
//! and is never consulted in reaching a verdict.
//!
//! The layers of the resulting proof, all passive — nothing is ever written into the child to probe
//! it. That prohibition is 2.9a rec 11.6, and it is graded **argued**: it is a safety position the
//! gate agreed with and no measurement establishes it. It is load-bearing here anyway, because it
//! is what makes the proof below have to be passive at all.
//!
//! 1. **The pump heartbeat.** The pump ticks once per turn round its loop, on the `recv_timeout`
//!    wakeup it already needs in order to be stoppable, **whether or not any event arrived**. A
//!    heartbeat older than [`HEARTBEAT_MAX_AGE`] means this module is not observing the session,
//!    whatever the session is doing.
//! 2. **Its own applied-events and output-bytes counters.** Read numbers, monotone upward, so
//!    "the pipeline is alive" is an observed value rather than an absence of complaint.
//! 3. **Its own lag counter**, mirrored from the subscription on both arms of the pump loop, so a
//!    hole in *our* view is a state and not a silence.
//! 4. **A child-alive probe** supplied by the registry, which reads [`crate::registry::Session`]
//!    state — written only by that session's wait thread, i.e. by `child.wait()` and by nothing
//!    else.
//! 5. **Stream disconnection**, which is the session's publisher closing.
//!
//! ## The residual gap, stated rather than carried quietly
//!
//! **Nothing here proves that the read syscall at the bottom of the capture path would have
//! delivered bytes had any arrived.** Every layer above is a proof that *this module* is running,
//! that its view has no counted holes, that the child is alive and that the stream is open. A
//! bridge reader or consumer thread that is alive but has stopped delivering — a read that never
//! returns (spike 2.2 §7 G1 measured exactly that shape), a consumer wedged on something else —
//! produces no events, ticks no counter of ours, and is **indistinguishable from a genuinely
//! quiet session** by any passive means. Proving otherwise requires writing into the child and
//! observing an echo, which rec 11.6 forbids in production and which is what 2.9a used.
//!
//! What a consumer should conclude: a [`Liveness::Live`] verdict means *we are observing, and the
//! session is alive*, **not** *bytes would reach us if the child emitted them*. Round 2's
//! detectors therefore never treat a long quiet window as sufficient evidence on its own — it is a
//! necessary gate, never sufficient (2.9a rec 11.3, *measured and reproduced*) — and the honest way
//! to close this gap is a positive signal from inside the session, which on a `Full` shell the
//! `C`/`D` marks already are.
//!
//! **Round 2 narrows the gap without closing it, in one specific way worth naming.** A verdict now
//! requires a *text match on a screen this module's own pump built*, not merely an interval of
//! silence. So the dangerous case is no longer "silence we cannot account for" but "silence we
//! cannot account for **plus** a screen whose last row happens to end in a prompt character" — and
//! the screen was necessarily built from bytes that did arrive. That is strictly more evidence than
//! round 1 had. It is not a proof, and it is not offered as one.
//!
//! ## What is tested, and where
//!
//! - `crates/manifoldd/tests/input_state_2_9b.rs` — round 1: the assembly, the liveness instrument,
//!   the instrumentation reading. The load-bearing one is the dead-reader arm: a **real**
//!   [`crate::spawn::pty::bridge::Bridge`] with a real reader thread and real traffic, with this
//!   module's own consumption starved through the [`EventSource`] seam, asserting that the module
//!   reports its own staleness and refuses the verdict it gives on the same fixture when the seam is
//!   not starved. That is the non-destructive replacement for 2.9a's byte-write probe, and it needed
//!   no new fault point in `faults.rs`.
//! - `crates/manifoldd/tests/input_state_detect_2_9b.rs` — round 2: the layered rule, the two
//!   argued-rule acceptances, the negative fixture, the bare-prompt case, the prompt-tail corpus
//!   scoring, the slow-start arm and the replay corpus.
//! - `crates/manifoldd/tests/quiet_band_derivation_2_9b.rs` — the band, and the check that the
//!   constant is still what its committed measurement implies.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use protocol::daemon_msg::{
    InstrumentationEvidence, InstrumentationReading, InstrumentationState,
};

use crate::osc133::{Anomaly, CommandEnvelope, Osc133Scanner, Phase};
use crate::spawn::pty::{EventStream, PtyEvent};
use crate::spawn::Terminal;
use crate::vt_grid::{GridCore, GridHealth, Snapshot, VtGrid};
use crate::wedge_detectors::{first_wedge, matches_prompt_tail, parking, row_text, Parking, Wedge};

/// How long the pump blocks in one `recv_timeout` before coming up for air.
///
/// Same reasoning as [`crate::vt_grid`]'s `PUMP_POLL` and the bridge consumer's `CONSUMER_POLL`:
/// `mpsc` cannot wake a parked `recv` from the receiver's side, so a thread that must be
/// stoppable has to poll. Here it does double duty as the heartbeat interval.
pub const HEARTBEAT_POLL: Duration = Duration::from_millis(100);

/// How stale the pump heartbeat may get before this module stops vouching for its own liveness.
///
/// **This is not a quiet band and must never be confused with one.** It bounds how long the
/// *observer* may go unheard from, not how long the *session* may be silent; the quiet band that
/// decides whether silence means anything is round 2's, is derived from a measured distribution
/// (decision D5), and will be at least an order of magnitude larger than this.
///
/// Three [`HEARTBEAT_POLL`] periods. **The direction each side constrains:**
///
/// - It is a **lower** bound on tolerance: it must be strictly greater than one `HEARTBEAT_POLL`,
///   or an ordinary scheduling hiccup on a loaded Windows box reads as a dead observer and every
///   verdict degrades to `Unknown`. One missed tick is a hiccup; three consecutive ones are not.
/// - It is an **upper** bound on blindness: a dead pump is reported within this window, so a
///   verdict can never be read off a silence that started before we stopped watching. It must
///   therefore stay far below round 2's quiet band, which is the interval a verdict *is* read off.
pub const HEARTBEAT_MAX_AGE: Duration = Duration::from_millis(300);

/// How long a session must be silent before that silence is allowed to mean anything.
///
/// **This constant is not chosen. It is the committed measurement in
/// `tests/fixtures/input-state-2.9b/quiet-band/measurement.json` put through the rule stated in
/// that file**, and `quiet_band_derivation_2_9b.rs` fails on every run if the two disagree — so
/// neither this number nor its derivation can be edited alone. Decision D5 and acceptance A5;
/// ruling R4 is *compute the band, do not pick a big number*, and 2.9b is forbidden from
/// inheriting either of 2.9a's two values (`observe_ms`, `QUIET_MS`), both of which that leg's own
/// §7a retracted.
///
/// **The direction each side of the band constrains:**
///
/// - It is a **lower** bound on silence: a gap shorter than this is not quiescence. That is the
///   side that protects against a **false wake** — a pause inside a startup burst read as a
///   settled session. The band is derived from the longest measured silence that was followed by
///   more output, times a stated margin, so this side rests on a distribution rather than on a
///   guess.
/// - It is an **upper** bound on notification latency: a real wedge cannot be reported until it
///   has been silent this long. That is the cost of the margin, and it is why the margin is 3 and
///   not 10.
///
/// **What makes it safe is not its size.** 2.9a's review gate established that the right tail of
/// startup latency is unbounded, so no constant is safe alone. The two rules that make an
/// under-sized band cost an `Unknown` rather than a wrong verdict are 2.9a rec 11.3(b) — never
/// treat "not quiet" as evidence of [`SessionActivity::Running`] — and rec 11.3(c) — a session is
/// [`SessionActivity::Unknown`] until it has been quiet once. **Both are graded *argued* /
/// *measured-once*, not measured**, and decision D5's amendment gives each its own acceptance
/// criterion and its own test rather than letting either ship as design intent. They are
/// implemented in [`classify`] and pinned by
/// `not_quiet_is_never_evidence_of_running` and `a_session_that_has_never_been_quiet_is_unknown`.
///
/// # What the measurement actually said, and the cost this number carries
///
/// The load arm is what produced this value, and the spread is the finding rather than an
/// inconvenience: the same PowerShell startup measured a longest intra-startup silence of **165–236
/// ms unloaded** and **1890–2489 ms with every core contended** — an order of magnitude, on one
/// machine, from load alone. A band sized on the unloaded numbers would have been wrong by 10x on a
/// busy box, which is the condition a developer's machine is usually in.
///
/// **The consequence, stated plainly because it is a real product cost:** at this band a genuine
/// wedge cannot be reported for seven and a half seconds. That is the price of the stated 3x margin
/// on a loaded worst case, and it is paid on the notification-latency side. The margin was declared
/// in the harness *before* the measurement ran, and it is left where it was declared — re-picking it
/// after seeing the number is precisely the "double it until the flakiness stops" move that 2.9a's
/// §7a exists to record. If seven and a half seconds is too slow, the thing to re-argue is the
/// **rule**, not the constant.
pub const QUIET_BAND: Duration = Duration::from_millis(7500);

// -------------------------------------------------------------------------------------------
// The event source seam
// -------------------------------------------------------------------------------------------

/// Where this module's own events come from.
///
/// In production this is exactly one thing — an [`EventStream`] from
/// [`crate::spawn::Terminal::subscribe`]. It is a trait for one reason, and it is the reason
/// decision D4 gave for preferring a starvable seam over a new fault point: **a test needs to
/// leave the capture path dead while the session stays alive**, and the existing `FaultPoint` set
/// fails thread *spawn*, not mid-run delivery. Interposing here starves this module's consumption
/// of a real, live, fanning-out bridge without touching `spawn/**` or `faults.rs`.
pub trait EventSource: Send {
    /// Block for at most `timeout` waiting for the next event. Implementations **must** honour
    /// the timeout; a source that blocks past it delays [`InputState::stop`] by that much, since
    /// the pump's only blocking call is this one.
    fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError>;

    /// Events dropped before they reached us, monotone. See [`EventStream::lagged`].
    fn lagged(&self) -> u64;
}

impl EventSource for EventStream {
    fn recv_timeout(&self, timeout: Duration) -> Result<PtyEvent, RecvTimeoutError> {
        EventStream::recv_timeout(self, timeout)
    }

    fn lagged(&self) -> u64 {
        EventStream::lagged(self)
    }
}

/// Whether the session's child is still running. Supplied by the registry; see
/// [`InputState::attach`].
pub type ChildProbe = Box<dyn Fn() -> bool + Send + Sync>;

// -------------------------------------------------------------------------------------------
// The observer seam — task 2.10
// -------------------------------------------------------------------------------------------

/// What the pump did on one turn round its loop.
///
/// One variant per arm of the pump's `match`, because a consumer's decision differs by arm: an
/// applied output event is the "changed" signal, and the **idle** arm is the only one that runs
/// during silence, which is when a quiet band expires and a wedge becomes reportable.
/// `Clone` rather than `Copy`: [`Turn::Applied`] carries the event, and a [`PtyEvent::Output`]'s
/// payload is an `Arc<[u8]>`, so cloning one is a refcount bump rather than a copy of the bytes.
/// That is the same reason the bridge publishes an `Arc` in the first place.
/// **No `PartialEq`**: [`PtyEvent`] does not implement it (it lives in `spawn::pty::bridge`, which
/// this task does not own), and adding a derive that cannot compile is not a reason to change a
/// merged subsystem. Nothing needs to compare two `Turn`s — consumers match on them.
#[derive(Debug, Clone)]
pub enum Turn {
    /// An event was applied to the scanner and the screen.
    ///
    /// **The event itself, not a byte count**, because task 2.10's "changed" path replays events
    /// through [`crate::diff::diff_since_mark`] and a count cannot be replayed. Cheap to carry: see
    /// the note above.
    Applied { event: PtyEvent },
    /// The pump came round with no event: the heartbeat. **The only arm that runs during silence.**
    Idle,
    /// The stream disconnected. The last turn this pump will ever take.
    Disconnected,
    /// **[`InputState::stop`] was asked for, and this is the pump's last turn.**
    ///
    /// Emitted after the loop so a monitor learns "we stopped watching this session" *deterministically*
    /// rather than only when a turn happens to be in flight as the flag is set. Task 2.10's
    /// teardown-parity diff is what found that: without this, the wire's
    /// `NotObservingReason::MonitorStopped` was reachable only by racing `stop()`, so no test could
    /// assert it and the variant was effectively decorative — the shape `agent-workflow.md` §6 warns
    /// about, where an unreachable branch sits beside a reachable one.
    Stopped,
}

/// Something that wants to be told, **on the pump's own thread turn**, that this session's state
/// may have changed.
///
/// # Why this exists rather than a second subscription
///
/// Task 2.10 has to emit an event on the same thread turn that applies the causing signal, with no
/// timed wait between the two. Both signals it cares about live *here*: an output event on the `Ok`
/// arm, and a quiet band expiring on the idle arm. A monitor with its own subscription and its own
/// thread would need a timer of its own to notice the second one — and it would hold a **separate**
/// lag count and a **separate** heartbeat, so it could be alive while this pump was dead and would
/// then read verdicts off an instrument it cannot vouch for. That is the
/// dead-thread-plus-live-pump shape this module's own docs exist to refuse. One pump, one
/// heartbeat, one lag count, one lock.
///
/// # The contract, and it is load-bearing rather than politeness
///
/// **An implementation must not block, must not do I/O, and must not call
/// [`InputState::stop`].** This runs on the thread whose liveness the whole module depends on:
/// [`HEARTBEAT_MAX_AGE`] is three [`HEARTBEAT_POLL`] periods, so an observer that takes longer than
/// that makes the session report [`Liveness::CaptureStale`] — every verdict degrades to `Unknown`
/// even though nothing is actually wrong with the capture path. The intended implementation locks a
/// mutex, pushes onto a queue, notifies a `Condvar`, and returns.
///
/// **Both hazards degrade LOUDLY, and that is by design rather than by luck.** A slow observer and
/// a panicking observer both stop the heartbeat, and a stopped heartbeat is
/// [`Liveness::CaptureStale`] — a named variant carrying read numbers, not a silence. Pinned by
/// `a_stalled_observer_surfaces_as_capture_stale` and
/// `a_panicking_observer_surfaces_as_capture_stale`; neither is argued only.
///
/// It is called **after** the turn's state has been applied and **with no lock held**, so an
/// implementation may read back through [`InputState::report`] without deadlocking. That invariant
/// is pinned by `an_observer_may_read_the_report_it_was_notified_about`, which would hang rather
/// than fail if it were ever violated — so it is asserted under a watchdog rather than trusted.
pub trait StateObserver: Send + Sync {
    fn on_turn(&self, turn: Turn);
}

/// Tell the observer, if there is one. Called with **no lock held**; see [`StateObserver`].
fn notify(cell: &OnceLock<Arc<dyn StateObserver>>, turn: Turn) {
    if let Some(observer) = cell.get() {
        observer.on_turn(turn);
    }
}

// -------------------------------------------------------------------------------------------
// Reported types
// -------------------------------------------------------------------------------------------

/// What a session is doing, as far as this module can honestly say.
///
/// Four states, per decision D1. `Unknown` is the default and is not a failure: it is what an
/// honest answer looks like when the evidence does not reach a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionActivity {
    /// Nothing here reaches a verdict. Always accompanied by a [`Basis`] saying why.
    Unknown,
    /// A command is executing.
    Running,
    /// A shell is sitting at a prompt, with nothing running.
    AtPrompt,
    /// Something in the session is waiting for the user to type, and **which** thing is named.
    ///
    /// Named rather than boolean because the consumer's decision is about the wedge: 2.10 decides
    /// whether a notification is worth sending, and 2.12's `term_answer` would decide whether a
    /// reply is safe to send. Reached only through the whole gate chain — liveness proven, a full
    /// [`QUIET_BAND`] of silence observed, the session settled once, our view of it complete, the
    /// cursor parked — and always with [`Confidence::Heuristic`], because the only signal that
    /// separates this from a busy silent program is the text.
    AwaitingInput { wedge: Wedge },
}

/// How much weight to put on a verdict.
///
/// 2.9a rec 11.5 (graded **argued**, not measured — the gate found no measurement establishing
/// that a boolean is insufficient) asks for `Osc133` vs `Heuristic` rather than a bare answer.
/// `Insufficient` is the third case the recommendation does not name and this module needs: no
/// evidence reached a verdict at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// The shell said so through an OSC 133 mark.
    Osc133,
    /// A heuristic decided: the cursor's row said so, after every structural gate passed.
    ///
    /// The gap between this and [`Confidence::Osc133`] is not a matter of degree. `Osc133` is the
    /// shell reporting its own state and 2.9a's detector D4 was **never wrong** on it; `Heuristic`
    /// is a text match on program output whose false-positive rate is a measured number, committed
    /// in `tests/fixtures/input-state-2.9b/non-prompt-corpus/scores.md`. A consumer that would
    /// write bytes into the session on the strength of a verdict must distinguish them.
    Heuristic,
    /// Nothing decided; the activity is `Unknown`.
    Insufficient,
}

/// Why the reported activity is what it is.
///
/// Exists so that a consumer — and a test — can tell *the detector fired because of the signal*
/// from *the detector fired because everything returns the same default*.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// An OSC 133 mark put the session in this phase, and the capture path was proven live first.
    Osc133Phase(Phase),
    /// **Refused.** The capture path could not be vouched for, so no verdict was read off what
    /// was or was not observed. The accompanying [`Liveness`] says which layer failed.
    CapturePathNotProven,
    /// **Refused — rec 11.3(c).** This session has never been observed quiet, so nothing about its
    /// current silence is interpretable. Carries the quiet interval if there is one at all;
    /// `None` means no output has ever been observed, which is a different fact from a short one.
    NotSettledYet { quiet_ms: Option<u64> },
    /// **Refused.** Events were dropped before reaching this module, so the screen the detectors
    /// would read is missing bytes. `marks == 0` over a holed view is not evidence, and neither is
    /// a row that may be missing the characters that would have changed the verdict.
    ViewIncomplete { missed: u64 },
    /// **Refused — an OSC 133 phase was available and was declined.** Events were dropped since the
    /// last mark, so the phase may be latched at a state the shell has already left: a dropped `D`
    /// leaves the scanner in [`Phase::Executing`] for a command that finished. The phase we refused
    /// is carried, which is what separates this from [`Basis::ViewIncomplete`] — there *is* shell
    /// integration here, so the session will re-anchor on its next mark, and a consumer can expect
    /// recovery rather than treating the session as uninstrumented.
    ///
    /// A **dedicated variant rather than reusing `ViewIncomplete`**, for that reason: same cause,
    /// same counter, but a different expected recovery, and 2.10 decides whether to keep waiting
    /// on exactly that difference. Collapsing them would tell a consumer "your view has a hole"
    /// while hiding that the shell is instrumented and about to answer.
    PhaseUnanchored { missed: u64, phase: Phase },
    /// **Refused — rec 11.3(b), and this variant is the whole of that recommendation.** The
    /// session produced output within [`QUIET_BAND`]. That is *absence of evidence for
    /// [`SessionActivity::AwaitingInput`]*, and it is **not evidence of
    /// [`SessionActivity::Running`]** — a program can print a line and then block on a read on the
    /// next instruction. Reporting `Running` here is the false calm that hides a wedged password
    /// prompt, and it is what a three-state module would have had to do.
    RecentOutput { quiet_ms: u64 },
    /// **Refused.** The cursor is not parked at the end of its row's text, so there is no partial
    /// line for a prompt to be. Carries the signed gap so a consumer can see how far off it was;
    /// negative means the cursor is inside the text, i.e. a program repainting.
    CursorNotParked { gap: i64 },
    /// A named wedge recognizer claimed the cursor's row.
    WedgeText(Wedge),
    /// The cursor's row ends the way a shell prompt ends, and every structural gate passed. The
    /// weakest verdict this module produces and the only one whose false-positive rate is a
    /// measured number rather than an argument.
    PromptTail,
    /// The capture path is live, every gate passed, and **nothing claimed the row**. The honest
    /// end of the road — 2.9a's `busyquiet` and `ps-readhost` arms both land here, and the spike
    /// says plainly that no recognizer may claim the second without claiming every partial line in
    /// existence.
    NoAuthoritativeSignal,
}

/// Whether this module is observing the session at all.
///
/// Every variant carries read numbers rather than a bare verdict, because "nothing reported a
/// problem" is also what a broken instrument reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liveness {
    /// The pump ticked within [`HEARTBEAT_MAX_AGE`], the stream is open, and the child is alive.
    ///
    /// Read the module docs' residual-gap paragraph before treating this as *bytes would reach us
    /// if the child emitted them*. It does not say that.
    Live {
        events_applied: u64,
        pump_ticks: u64,
        tick_age_ms: u64,
    },
    /// [`InputState::stop`] was called: this module is deliberately no longer watching.
    MonitorStopped { events_applied: u64 },
    /// The event stream disconnected — the session's publisher is gone. No further event will
    /// ever arrive, so nothing later can be concluded from silence.
    CaptureClosed { events_applied: u64 },
    /// **The pump has not been heard from within [`HEARTBEAT_MAX_AGE`].** Includes the
    /// never-started case, which reports `pump_ticks: 0` and `tick_age_ms: u64::MAX`: before the
    /// pump's first tick nothing has been observed, and vouching for a liveness we have not yet
    /// seen is the startup blind spot this closes.
    CaptureStale { tick_age_ms: u64, pump_ticks: u64 },
    /// The child is gone (exited, terminated, or the session record itself dropped). Whatever the
    /// session was waiting for, it is not waiting now.
    SessionEnded { events_applied: u64 },
}

impl Liveness {
    /// Whether a verdict may be read from what this module has observed.
    ///
    /// The single gate. Every activity above `Unknown` passes through it, including the
    /// OSC 133-authoritative ones — a stale `Executing` phase served as `Running` is as much a
    /// lie as a stale quiet window served as `AwaitingInput`.
    pub fn permits_verdict(&self) -> bool {
        matches!(self, Liveness::Live { .. })
    }
}

/// The quiescence read a verdict was taken against.
///
/// Reported rather than kept internal because every refusal in [`Basis`] that mentions quiet is
/// only checkable against these three numbers, and because a consumer looking at a stuck
/// `Unknown` needs to see *which* of them is holding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quiescence {
    /// Silence since the last observed output byte. `None` means **no output has ever been
    /// observed** — see [`Counters::quiet_ms`] for why that is not rendered as a large number.
    pub quiet_ms: Option<u64>,
    /// `quiet_ms >= QUIET_BAND`.
    pub is_quiet: bool,
    /// This session has been observed quiet at least once, after producing output. Rec 11.3(c).
    pub settled: bool,
}

/// One consistent read of a session's input state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputStateReport {
    pub activity: SessionActivity,
    pub confidence: Confidence,
    pub basis: Basis,
    pub liveness: Liveness,
    pub quiescence: Quiescence,
    /// Cursor position and how far it is from the end of its row's text, or `None` when liveness
    /// refused before the screen was consulted. See [`crate::wedge_detectors::parking`].
    pub parking: Option<Parking>,
    pub instrumentation: InstrumentationReading,
    /// Every anomaly variant this session has produced. See [`AnomalyTally`].
    pub anomalies: AnomalyTally,
    /// The **grid's** health, reported for the consumer and never consulted here. A lagged grid
    /// cannot be trusted to render, which is a different question from whether this module is
    /// observing the session — and conflating them is what the module docs' independent-stream
    /// argument exists to prevent.
    pub grid: GridHealth,
}

// -------------------------------------------------------------------------------------------
// Counters
// -------------------------------------------------------------------------------------------

/// The module's own instrument. Written by the pump thread, read by anyone.
struct Counters {
    started: Instant,
    events_applied: AtomicU64,
    output_bytes: AtomicU64,
    pump_ticks: AtomicU64,
    /// Milliseconds since `started` at the pump's last turn round its loop, or
    /// [`Counters::NEVER`] if it has not had one.
    ///
    /// **The sentinel is what makes "the pump never started" the same case as "the pump stopped",
    /// rather than a second guard beside the age check.** Written as two conditions
    /// (`pump_ticks == 0 || age > MAX`) it was one branch that no test could reach — reachable only
    /// inside a scheduling window, because the pump ticks before its first blocking call — and an
    /// unreachable guard beside a reachable one is the mutually-masking shape `agent-workflow.md`
    /// §6 warns about. With the sentinel there is exactly one comparison, and the dead-reader test
    /// covers it.
    last_tick_ms: AtomicU64,
    /// Milliseconds since `started` at the last **output** event, or [`Counters::NEVER`] if none
    /// has arrived. Resize events deliberately do not touch it: a resize is the terminal talking,
    /// not the session, and treating it as output would let a client's window drag reset a wedge's
    /// quiet window.
    last_output_ms: AtomicU64,
    /// **Rec 11.3(c), as a latch: has this session ever been observed quiet?**
    ///
    /// Set by the pump, never cleared. Requires both an observed output byte *and* an observed
    /// [`QUIET_BAND`] of silence after it, which is what makes it different from simply computing
    /// the quiet interval at read time: a session that has produced nothing at all reads as "quiet
    /// since we started watching", and a freshly-spawned shell mid-boot is indistinguishable from
    /// one that is finished. Until this is set, the honest activity is
    /// [`SessionActivity::Unknown`] with [`Basis::NotSettledYet`].
    ///
    /// The recommendation this implements is graded **(ii) measured once, in an uncommitted pass**
    /// by the 2.9a gate. It is carried as that, not upgraded.
    settled: AtomicBool,
    lagged: AtomicU64,
    disconnected: AtomicBool,
    /// Set by the pump on its way out. A **positive** report that the thread finished, so
    /// "no thread was left behind" is an asserted value rather than an absence of evidence.
    pump_exited: AtomicBool,
}

impl Counters {
    /// "The pump has never been heard from." Reported as the tick age, so a consumer that prints
    /// the number sees an unmistakable one rather than a plausible small one.
    const NEVER: u64 = u64::MAX;

    fn new() -> Self {
        Counters {
            started: Instant::now(),
            events_applied: AtomicU64::new(0),
            output_bytes: AtomicU64::new(0),
            pump_ticks: AtomicU64::new(0),
            last_tick_ms: AtomicU64::new(Self::NEVER),
            last_output_ms: AtomicU64::new(Self::NEVER),
            settled: AtomicBool::new(false),
            lagged: AtomicU64::new(0),
            disconnected: AtomicBool::new(false),
            pump_exited: AtomicBool::new(false),
        }
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// One turn round the pump loop, traffic or not.
    fn tick(&self) {
        self.last_tick_ms.store(self.now_ms(), Ordering::SeqCst);
        self.pump_ticks.fetch_add(1, Ordering::SeqCst);
    }

    fn note_applied(&self, event: &PtyEvent) {
        self.events_applied.fetch_add(1, Ordering::SeqCst);
        if let PtyEvent::Output(bytes) = event {
            self.output_bytes
                .fetch_add(bytes.len() as u64, Ordering::SeqCst);
            self.last_output_ms.store(self.now_ms(), Ordering::SeqCst);
        }
    }

    /// How long the session has been silent, or `None` if it has never spoken.
    ///
    /// `None` rather than "quiet since we attached" **on purpose, and it is rec 11.3(c)'s whole
    /// content**: those two readings are the same duration and completely different facts. A
    /// session that has produced nothing may be booting, may be a shell whose banner is still in
    /// flight, or may have produced everything before this module subscribed. None of them
    /// licenses a verdict, and rendering the case as a large quiet interval is what would let one
    /// through.
    fn quiet_ms(&self) -> Option<u64> {
        let last = self.last_output_ms.load(Ordering::SeqCst);
        if last == Self::NEVER {
            return None;
        }
        Some(self.now_ms().saturating_sub(last))
    }

    /// Latch [`Counters::settled`] if the session has now been quiet for a full band.
    ///
    /// Called from the pump's idle arm — the only place that runs during silence, which is exactly
    /// when this becomes true.
    fn note_maybe_settled(&self) {
        if let Some(quiet) = self.quiet_ms() {
            if quiet >= QUIET_BAND.as_millis() as u64 {
                self.settled.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Mirror the subscription's drop count. `fetch_max` because a hole cannot be filled in later.
    fn note_lagged(&self, total: u64) {
        self.lagged.fetch_max(total, Ordering::SeqCst);
    }

    /// How long since the pump was last heard from, or [`Counters::NEVER`] if it never has been.
    /// Saturating: the clock and the stored reading are taken at different moments and a negative
    /// age is not a thing to report.
    fn tick_age_ms(&self) -> u64 {
        let last = self.last_tick_ms.load(Ordering::SeqCst);
        if last == Self::NEVER {
            return Self::NEVER;
        }
        self.now_ms().saturating_sub(last)
    }
}

// -------------------------------------------------------------------------------------------
// The OSC 133 side
// -------------------------------------------------------------------------------------------

/// Every [`Anomaly`] variant this session has produced, counted **before** the drain destroys it.
///
/// # Why this exists — the round-1 gate's carried item, and it is absence-shaped
///
/// [`Scan::tally`] drains the scanner's anomaly queue, and draining is *necessary*: the queue is
/// capped and drops the oldest, so a long session's early `FinishWithoutExecute` — the sole
/// positive signal for [`InstrumentationState::PartialNoCommandMark`] — would scroll away and the
/// instrumentation reading would silently change with session length. Round 1 drained and counted
/// **one** variant. The others were destroyed with no surviving count, so a consumer asking *"how
/// many malformed payloads has this session emitted?"* got zero and **could not tell that from
/// "none happened"** — this module's own documented failure shape, inside the module that documents
/// it. The round-1 gate flagged it; decision was to fix it here.
///
/// Two things make the fix a real one rather than a wider drain:
///
/// - **Every variant is counted, not the ones that looked interesting.** The gate's write-up said
///   `Anomaly` has six variants. It has **eight** — `NestedPromptStart` and `OutOfOrderMark` are in
///   `osc133.rs` and were not in that list. A tally built from the list would have reproduced the
///   original defect for two variants while reporting the item closed, so the count is taken from
///   the type rather than from the prose about the type.
/// - **The total is cross-checked against a number this module did not compute.**
///   [`AnomalyTally::total`] must equal `Osc133Scanner::stats().anomalies`, which the scanner
///   increments on report and which the drain cannot touch. So a variant added to `Anomaly` later
///   and not added to the `match` here makes the two disagree, and
///   `the_anomaly_tally_accounts_for_every_anomaly_the_scanner_reported` fails — rather than the
///   new variant silently joining the five that used to vanish.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnomalyTally {
    pub unterminated_osc: u64,
    pub oversized_osc: u64,
    pub malformed_payload: u64,
    pub unknown_kind: u64,
    pub orphan_mark: u64,
    /// `D` with no `C`. **Expected shape once per session on Windows**, not a defect — see
    /// [`Anomaly::FinishWithoutExecute`] — and the positive signal for
    /// [`InstrumentationState::PartialNoCommandMark`].
    pub finish_without_execute: u64,
    pub nested_prompt_start: u64,
    pub out_of_order_mark: u64,
}

impl AnomalyTally {
    fn note(&mut self, anomaly: &Anomaly) {
        let slot = match anomaly {
            Anomaly::UnterminatedOsc { .. } => &mut self.unterminated_osc,
            Anomaly::OversizedOsc { .. } => &mut self.oversized_osc,
            Anomaly::MalformedPayload { .. } => &mut self.malformed_payload,
            Anomaly::UnknownKind { .. } => &mut self.unknown_kind,
            Anomaly::OrphanMark { .. } => &mut self.orphan_mark,
            Anomaly::FinishWithoutExecute { .. } => &mut self.finish_without_execute,
            Anomaly::NestedPromptStart { .. } => &mut self.nested_prompt_start,
            Anomaly::OutOfOrderMark { .. } => &mut self.out_of_order_mark,
        };
        *slot += 1;
    }

    /// Every anomaly counted here. Compared against the scanner's own independent total by
    /// `the_anomaly_tally_accounts_for_every_anomaly_the_scanner_reported`.
    pub fn total(&self) -> u64 {
        self.unterminated_osc
            + self.oversized_osc
            + self.malformed_payload
            + self.unknown_kind
            + self.orphan_mark
            + self.finish_without_execute
            + self.nested_prompt_start
            + self.out_of_order_mark
    }
}

/// The scanner plus the tallies that outlive its bounded queues.
///
/// [`Osc133Scanner`] retains a capped number of envelopes and anomalies and **drops the oldest**,
/// so a reading computed by walking those queues would silently change as a session got longer.
/// These counters are taken as the events go past instead.
struct Scan {
    scanner: Osc133Scanner,
    /// Highest closed-envelope id already counted below.
    watermark: u64,
    command_marks_seen: u64,
    finish_without_execute: u64,
    envelopes_with_output_span: u64,
    /// Every [`Anomaly`] variant, counted as it goes past. See [`AnomalyTally`].
    anomalies: AnomalyTally,
    /// Whether the previous tally saw the scanner mid-execution, so a `C` is counted once rather
    /// than once per event that arrives while it is in force.
    was_executing: bool,
    /// Highest lag total already folded into [`Scan::marks_at_hole`]. Only a **rise** is a new
    /// hole; the counter itself is monotone and is read on every pump turn.
    lagged_watermark: u64,
    /// The scanner's mark count at the moment of the most recent hole, or `None` if the phase is
    /// anchored. See [`Scan::phase_anchored`].
    marks_at_hole: Option<u64>,
}

impl Scan {
    fn new() -> Self {
        Scan {
            scanner: Osc133Scanner::new(),
            watermark: 0,
            command_marks_seen: 0,
            finish_without_execute: 0,
            envelopes_with_output_span: 0,
            anomalies: AnomalyTally::default(),
            was_executing: false,
            lagged_watermark: 0,
            marks_at_hole: None,
        }
    }

    fn apply(&mut self, event: &PtyEvent) {
        self.scanner.apply(event);
        self.tally();
    }

    /// End of stream: let the scanner emit what it was still holding, then fold it into the
    /// tallies.
    ///
    /// **Task 2.10 found this missing, and it was absence-shaped.** `Osc133Scanner::finish` is what
    /// reports an OSC string that was still in flight ([`Anomaly::UnterminatedOsc`]) and what emits
    /// an envelope still open as [`crate::osc133::Outcome::OpenAtEnd`]. Nothing called it, so a
    /// session whose stream closed mid-OSC-string reported **no** `UnterminatedOsc` at all — the
    /// tally under-reported for exactly the sessions that had ended, which is when a client asks.
    /// "Zero malformed payloads" and "we destroyed the evidence" were the same reading.
    ///
    /// The `tally()` call after it is the load-bearing half: `finish` pushes onto the scanner's
    /// bounded queues, and it is `tally` that drains them into [`AnomalyTally`]. Calling `finish`
    /// without it would move the defect rather than fix it.
    fn finish(&mut self) {
        self.scanner.finish();
        self.tally();
    }

    /// Note this module's current lag total, and unanchor the phase if it has **risen**.
    ///
    /// Called from every arm of the pump loop, because a hole can appear on any of them and the
    /// last hole of a session may only be visible on the idle or disconnect arm.
    fn note_hole(&mut self, total_lagged: u64) {
        if total_lagged > self.lagged_watermark {
            self.lagged_watermark = total_lagged;
            self.marks_at_hole = Some(self.scanner.stats().marks);
        }
    }

    /// Whether the OSC 133 phase may still be served as authoritative.
    ///
    /// # Why the phase needs its own gate, and why it must be TRANSIENT
    ///
    /// The phase is a latched state built from marks. A dropped event can have carried the `D` that
    /// closed an envelope, so after a hole the scanner can sit in [`Phase::Executing`] for a command
    /// that finished — and serving that as [`SessionActivity::Running`] is a **false calm**: the
    /// product reports "still working" about a session that may be sitting at a wedged prompt. Round
    /// 1 shipped the phase layer ungated on holes and round 2 gated only the heuristic layer below
    /// it; that asymmetry had no principled defense and the orchestrator ruled it closed here.
    ///
    /// **It is transient, and that is the load-bearing half.** `missed` is a `fetch_max` of a
    /// monotone publisher counter, so it never falls: a gate written as `missed > 0` would suppress
    /// the phase for the **rest of the session's life** after one queue overflow. That is exactly the
    /// defect the round-1 gate found as C5 in the instrumentation reading, and reintroducing it one
    /// layer over would be worse there than it was here, because the phase is the only never-wrong
    /// signal this module has.
    ///
    /// So the phase re-anchors on evidence rather than on time: **one mark observed after the hole**
    /// is a fresh, positively-observed statement by the shell about where it is, and whatever the
    /// hole swallowed is superseded by it. Until then the phase is refused with
    /// [`Basis::PhaseUnanchored`], which names both the hole and the phase it declined to serve.
    fn phase_anchored(&self) -> bool {
        match self.marks_at_hole {
            None => true,
            Some(marks) => self.scanner.stats().marks > marks,
        }
    }

    /// Fold everything new since the last call into the running counters.
    ///
    /// **Anomalies are drained.** This scanner belongs to this module and to no one else, so
    /// draining is safe; the tallies below are the surface a consumer reads instead, and leaving
    /// them in a capped queue would mean a long session's early `FinishWithoutExecute` — the one
    /// positive signal for `PartialNoCommandMark` — scrolling away.
    ///
    /// Envelopes are **not** drained: 2.10 and round 2 read them. They are walked by id
    /// watermark, which can undercount if more than `MAX_RETAINED_ENVELOPES` close between two
    /// events. That direction is deliberate and stated: undercounting output spans can only ever
    /// report **less** capability than the shell has (`Full` degrading to `PendingFirstCommand`),
    /// never more.
    fn tally(&mut self) {
        for anomaly in self.scanner.drain_anomalies() {
            self.anomalies.note(&anomaly);
        }
        // Kept as its own field rather than read off the tally, because `reading()` treats it as
        // the positive signal for one specific state and the tally is a report surface. They are
        // the same number and `the_anomaly_tally_accounts_for_every_anomaly_the_scanner_reported`
        // asserts that they are.
        self.finish_without_execute = self.anomalies.finish_without_execute;
        let executing = matches!(self.scanner.phase(), Some(Phase::Executing));
        if executing && !self.was_executing {
            self.command_marks_seen += 1;
        }
        self.was_executing = executing;
        let mut newest = self.watermark;
        for env in self.scanner.envelopes().iter().filter(|e| e.id > self.watermark) {
            if env.output.is_some() {
                self.envelopes_with_output_span += 1;
            }
            newest = newest.max(env.id);
        }
        self.watermark = newest;
    }

    fn evidence(&self, missed: u64) -> InstrumentationEvidence {
        let stats = self.scanner.stats();
        InstrumentationEvidence {
            output_bytes: stats.bytes,
            osc_strings: stats.osc_strings,
            marks: stats.marks,
            command_marks_seen: self.command_marks_seen,
            finish_without_execute: self.finish_without_execute,
            envelopes_with_output_span: self.envelopes_with_output_span,
            missed,
        }
    }

    /// The three-valued state, derived from **positive signals only**.
    ///
    /// `missed` is this module's own lag count, not the grid's: marks that were inside dropped
    /// events were never scanned, and `marks == 0` over a holed view is not evidence of anything.
    ///
    /// **One deliberate divergence from the wording of `docs/p2-open-decisions.md` §1 ruling 2**,
    /// which defines `Full` as *zero anomalies and output spans present*. Zero anomalies is not a
    /// usable condition on Windows: `cmd`'s `PROMPT` emits `OSC 133;D` unconditionally, so the
    /// first prompt of **every** `cmd` session reports the end of a command that never began —
    /// one `OrphanMark`, by design, on a perfectly healthy fully-instrumented session (see
    /// [`Anomaly`]'s own docs, which say to match on the variant and never on the count). The
    /// decisive measurement is the one the ruling's table actually turns on: **the output span**,
    /// and the `C` mark that opens it.
    ///
    /// # Why `Full` is checked BEFORE the hole, and nothing else is
    ///
    /// `missed` never resets — it is a `fetch_max` of a monotone publisher counter — so a hole
    /// suppresses every reading that comes after it for the rest of the session's life. Round 1
    /// shipped with the hole checked first, which meant **one** queue overflow permanently blinded
    /// the consumer to shell integration it had already positively observed. The round-1 gate found
    /// it (C5) and the orchestrator ruled it fixed here rather than deferred.
    ///
    /// The distinction that makes this safe is **what kind of claim rests on what kind of
    /// evidence**:
    ///
    /// - [`InstrumentationState::Full`] rests on a `C` mark that **was observed**. A hole that
    ///   appears later cannot retract an observation, so suppressing it loses a proven positive.
    /// - [`InstrumentationState::Uninstrumented`] rests on `marks == 0`, which is an **absence** —
    ///   the marks may have been inside the hole. It must stay suppressed, and it does.
    /// - [`InstrumentationState::PartialNoCommandMark`] is a *mixture*: the `D`-without-`C` anomaly
    ///   was observed, but the claim it supports — "this shell never emits `C`" — is still
    ///   absence-derived, and a dropped event could have carried the `C` that refutes it. So it
    ///   stays behind the hole with `Uninstrumented`, deliberately.
    ///
    /// The hole is not hidden by the latch: [`InstrumentationEvidence::missed`] carries it on the
    /// `Measured` reading, so a consumer sees both *"integration is `Full`"* and *"your view of this
    /// session has a hole in it"* rather than having one silently replace the other.
    fn reading(&self, missed: u64) -> InstrumentationReading {
        let evidence = self.evidence(missed);
        if evidence.envelopes_with_output_span > 0 || evidence.command_marks_seen > 0 {
            return InstrumentationReading::Measured {
                state: InstrumentationState::Full,
                evidence,
            };
        }
        if missed > 0 {
            return InstrumentationReading::ViewIncomplete {
                missed,
                output_bytes: evidence.output_bytes,
            };
        }
        if evidence.output_bytes == 0 {
            return InstrumentationReading::NoOutputYet;
        }
        let state = if evidence.finish_without_execute > 0 {
            InstrumentationState::PartialNoCommandMark
        } else if evidence.marks == 0 {
            InstrumentationState::Uninstrumented
        } else {
            return InstrumentationReading::PendingFirstCommand {
                marks: evidence.marks,
                output_bytes: evidence.output_bytes,
            };
        };
        InstrumentationReading::Measured { state, evidence }
    }
}

// -------------------------------------------------------------------------------------------
// The layered evaluator, as a pure function
// -------------------------------------------------------------------------------------------

/// Everything [`classify`] is allowed to look at.
///
/// A struct, and [`classify`] a free function, for one reason that is worth more than the
/// tidiness: **the evaluator can then be driven from a recorded trajectory** rather than only
/// observed agreeing with a live session. The replay corpus builds these from cast-derived grid
/// states, which is what 2.9a §11 says a cast may be asserted on — *the grid state after applying
/// all events up to a point* — as opposed to strict marker-vs-byte adjacency, which the recorder's
/// own disclosed behaviour can reorder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// The OSC 133 phase, if the shell emits marks at all. Primary and authoritative — **when
    /// [`Evidence::phase_anchored`]**.
    pub phase: Option<Phase>,
    /// Whether a mark has been observed since the last dropped event, so the phase still describes
    /// where the shell is. See `Scan::phase_anchored`. `true` when there has been no hole at all.
    pub phase_anchored: bool,
    /// Rec 11.3(c)'s latch.
    pub settled: bool,
    /// Silence since the last output byte, `None` if there has never been one.
    pub quiet_ms: Option<u64>,
    /// Events dropped before this module saw them. Non-zero means the screen below is missing
    /// bytes.
    pub missed: u64,
    /// The cursor's row **in column space, untrimmed** — one entry per column. `None` when the
    /// cursor is outside the viewport, which a resize can transiently produce.
    pub cursor_row: Option<Vec<char>>,
    pub cursor_col: u16,
}

impl Evidence {
    fn is_quiet(&self) -> bool {
        self.quiet_ms
            .is_some_and(|q| q >= QUIET_BAND.as_millis() as u64)
    }
}

/// The layered rule, in the shape 2.9a §11 recommends and decision D5's amendment constrains.
///
/// **Liveness is not checked here.** It is checked by [`InputState::report`] *before* this is
/// called, and nothing in this function can be reached without it — that ordering is the D4
/// requirement that no verdict is read off silence until liveness is proven by a mechanism that is
/// not the one under test. Keeping the two apart is what lets this function be exercised
/// exhaustively without a live session while the liveness gate stays pinned by a test with a real
/// bridge and a real starved reader.
///
/// The layers, most authoritative first, and **each refusal is a distinct [`Basis`]** so that "the
/// detector fired because of the signal" is distinguishable from "every path returns the same
/// default":
///
/// 0. **A phase a dropped event may have invalidated is refused before it can short-circuit.**
///    [`Basis::PhaseUnanchored`], and see `Scan::phase_anchored` for why the refusal is transient.
/// 1. **OSC 133 phase short-circuits and is never overridden.** Rec 11.1, graded *measured and
///    reproduced*: the spike's detector D4 was never wrong on any arm. If a heuristic below would
///    have produced a different answer, it does not get to.
/// 2. **Not settled** → `Unknown`. Rec 11.3(c).
/// 3. **View has a hole** → `Unknown`. Our screen is missing bytes.
/// 4. **Not quiet** → `Unknown`, *never* `Running`. Rec 11.3(b).
/// 5. **Cursor not parked** → `Unknown`. Rec 11.3: a necessary gate, never sufficient. This is
///    what eliminates the `running-noisy` and `exited` shapes, and the spike measured that it buys
///    nothing at all in the other direction — every quiet arm had a parked cursor, including the
///    negative fixture.
/// 6. **A named wedge recognizer claims the row** → `AwaitingInput`, `Heuristic`.
/// 7. **The row ends like a shell prompt** → `AtPrompt`, `Heuristic`.
/// 8. Otherwise `Unknown`. Not a failure: on `busyquiet` there is no correct answer available from
///    passive signals, and both alternatives to `Unknown` fail unrecoverably.
///
/// # Both layers are gated on holes, and the two gates are NOT the same gate
///
/// Round 1 shipped the phase layer ungated on dropped events and round 2 gated only the heuristic
/// layer; the asymmetry was reported rather than silently changed, and the orchestrator ruled it
/// closed. The two gates differ in the one way that matters to a consumer:
///
/// - **The heuristic gate (step 3) is permanent for the session.** It rests on the *screen*, and a
///   screen that lost bytes has no positive signal that says it is whole again. `missed` never
///   falls, so [`Basis::ViewIncomplete`] persists. That is deliberate, and it is **explicit**
///   degradation rather than silent — the variant carries the count, so a client can tell "your view
///   of this session has a hole" from "we looked and found nothing". See the report's note: whether
///   a screen should be allowed to re-anchor on some future full repaint is an open question, not a
///   thing this round guessed at.
/// - **The phase gate (step 0) is transient.** It rests on *marks*, and a mark observed after the
///   hole is a fresh positive statement by the shell that supersedes whatever was lost. Written as
///   `missed > 0` it would have suppressed the never-wrong layer for the rest of the session after
///   one queue overflow — the round-1 gate's C5 defect, one layer up.
pub fn classify(e: &Evidence) -> (SessionActivity, Confidence, Basis) {
    // 0. A phase that a dropped event may have invalidated is refused BEFORE it can short-circuit.
    // This runs above every other layer for the same reason the phase itself does: it is about the
    // most authoritative signal, and a stale `Executing` served as `Running` is a false calm rather
    // than a missed verdict. It returns immediately rather than falling through to the heuristic
    // layer, because step 3 would refuse that too and `PhaseUnanchored` is the more specific reason.
    if let Some(phase) = e.phase {
        if !e.phase_anchored {
            return (
                SessionActivity::Unknown,
                Confidence::Insufficient,
                Basis::PhaseUnanchored {
                    missed: e.missed,
                    phase,
                },
            );
        }
    }

    // 1. OSC 133, authoritative.
    match e.phase {
        // `AtPrompt` and `Editing` are both "a shell, waiting for a command line, with nothing
        // running". One product state, two protocol phases; the phase rides on the basis so the
        // distinction is not lost.
        Some(phase @ (Phase::AtPrompt | Phase::Editing)) => {
            return (
                SessionActivity::AtPrompt,
                Confidence::Osc133,
                Basis::Osc133Phase(phase),
            )
        }
        Some(phase @ Phase::Executing) => {
            return (
                SessionActivity::Running,
                Confidence::Osc133,
                Basis::Osc133Phase(phase),
            )
        }
        None => {}
    }

    let unknown = |basis| (SessionActivity::Unknown, Confidence::Insufficient, basis);

    // 2. Rec 11.3(c).
    if !e.settled {
        return unknown(Basis::NotSettledYet {
            quiet_ms: e.quiet_ms,
        });
    }
    // 3. A hole in our own view.
    if e.missed > 0 {
        return unknown(Basis::ViewIncomplete { missed: e.missed });
    }
    // 4. Rec 11.3(b). `quiet_ms` is `Some` here: `settled` cannot be set without an output byte.
    if !e.is_quiet() {
        return unknown(Basis::RecentOutput {
            quiet_ms: e.quiet_ms.unwrap_or(0),
        });
    }
    // 5. Parking. A cursor outside the viewport is treated as not parked, with the gap reported as
    // the raw column: there is no row to be at the end of.
    let Some(row) = e.cursor_row.as_deref() else {
        return unknown(Basis::CursorNotParked {
            gap: i64::from(e.cursor_col),
        });
    };
    let park = parking(row, e.cursor_col);
    if !park.parked {
        return unknown(Basis::CursorNotParked { gap: park.gap });
    }

    // 6 and 7. The text, which 2.9a measured to be the only discriminator that exists.
    let text = row_text(row);
    if let Some(wedge) = first_wedge(&text) {
        return (
            SessionActivity::AwaitingInput { wedge },
            Confidence::Heuristic,
            Basis::WedgeText(wedge),
        );
    }
    if matches_prompt_tail(&text) {
        return (
            SessionActivity::AtPrompt,
            Confidence::Heuristic,
            Basis::PromptTail,
        );
    }
    unknown(Basis::NoAuthoritativeSignal)
}

// -------------------------------------------------------------------------------------------
// The assembly
// -------------------------------------------------------------------------------------------

/// Everything the pump thread owns and the evaluator reads, under one lock.
///
/// One lock rather than two because the two halves are read together and must describe the same
/// instant: a phase from after an event and a screen from before it would let the OSC 133 layer
/// short-circuit on a mark whose output the detector cannot see.
struct Watched {
    scan: Scan,
    /// **The screen the detectors read, and the reason it is not [`VtGrid`].**
    ///
    /// Round 2 makes a verdict depend on screen *content*, which turns the screen into an
    /// instrument. `VtGrid` has its own subscription and its own pump thread, and nothing in it is
    /// a heartbeat — so a `VtGrid` whose thread died while this module's pump kept running would
    /// hand back a stale row, and a stale row plus a live heartbeat is exactly the
    /// "quiet-looking-because-the-instrument-is-dead" shape this module exists to refuse. Reading
    /// the text off a [`GridCore`] fed **on this module's own pump thread** collapses that: the
    /// same heartbeat that vouches for liveness vouches for the screen, because they are the same
    /// thread, and [`InputStateReport::parking`] is derived from the same lock as the phase.
    ///
    /// Built with **zero scrollback**: the detectors read one row, the cursor's. That is also the
    /// answer to the memory cost of a second screen model per session — this one is a viewport and
    /// nothing else, where `VtGrid`'s carries `DEFAULT_SCROLLBACK` rows for the consumer.
    screen: GridCore,
}

impl Watched {
    fn apply(&mut self, event: &PtyEvent) {
        self.scan.apply(event);
        self.screen.apply(event);
    }

    /// The cursor's untrimmed row and column, from the same lock as everything else.
    fn cursor_view(&self) -> (Option<Vec<char>>, u16) {
        let (row, col) = self.screen.cursor();
        (self.screen.row_untrimmed(row), col)
    }
}

/// A live session's [`VtGrid`], [`Osc133Scanner`] and input-state evaluator, with the pump that
/// keeps the second one fed and the instrument that says whether it is being fed.
///
/// Ruling R1's per-session assembly. Every method takes `&self`: the registry holds this behind
/// an `Arc` and teardown has to be able to stop it without owning it.
pub struct InputState {
    /// Fed by its own subscription and its own thread, inside [`VtGrid`]. Behind a mutex only so
    /// that [`InputState::stop`] can reach `VtGrid::stop`, which needs `&mut`.
    ///
    /// **The consumer's render, and never consulted for a verdict** — see [`Watched::screen`] for
    /// the screen that is.
    grid: Mutex<VtGrid>,
    watched: Arc<Mutex<Watched>>,
    counters: Arc<Counters>,
    stop: Arc<AtomicBool>,
    pump: Mutex<Option<JoinHandle<()>>>,
    child_alive: ChildProbe,
    /// Task 2.10's monitor, if one has attached. Shared with the pump thread, which is why it is an
    /// `Arc<OnceLock<..>>` rather than a plain `OnceLock`: the pump is spawned by
    /// [`InputState::from_parts`] *before* any monitor can exist, so the cell has to be handed to
    /// the thread empty and filled later.
    observer: Arc<OnceLock<Arc<dyn StateObserver>>>,
}

impl InputState {
    /// Attach to a live PTY-backed session.
    ///
    /// **Subscribes twice, and the order matters twice.** Two subscriptions because the grid must
    /// have its own (2.5's design) and this module must have its own (the module docs' liveness
    /// argument) — each subscriber gets its own bounded queue and its own copy of every event, so
    /// neither steals from the other or from 2.4's tap.
    ///
    /// The size is read **after** subscribing, deliberately. A resize landing in between is then
    /// published to the new subscriber *and* included in the size we start at, so the grid applies
    /// one redundant resize to the size it is already at, which is a no-op. Reading the size first
    /// would leave the grid one epoch behind with no marker ever to correct it.
    pub fn attach(
        terminal: &Arc<dyn Terminal>,
        child_alive: ChildProbe,
        scrollback: usize,
    ) -> io::Result<Self> {
        let own = terminal.subscribe();
        let grid_stream = terminal.subscribe();
        let size = terminal.info().size;
        let grid = VtGrid::attach(grid_stream, size, scrollback)?;
        Self::from_parts(Box::new(own), grid, child_alive)
    }

    /// The seam: any [`EventSource`] and an already-attached grid.
    ///
    /// This is what makes the dead-reader arm testable without a new fault point — see
    /// [`EventSource`]. It is `pub` for the integration test and for round 2; production has
    /// exactly one caller, [`InputState::attach`].
    pub fn from_parts(
        source: Box<dyn EventSource>,
        grid: VtGrid,
        child_alive: ChildProbe,
    ) -> io::Result<Self> {
        // The detector screen starts at the same size the grid did, read from the grid rather than
        // from a second `terminal.info()` call: two reads either side of a resize would start the
        // two screens at different sizes with no marker to reconcile them.
        let size = grid.snapshot().size;
        let watched = Arc::new(Mutex::new(Watched {
            scan: Scan::new(),
            screen: GridCore::new(size, 0),
        }));
        let counters = Arc::new(Counters::new());
        let stop = Arc::new(AtomicBool::new(false));
        let observer: Arc<OnceLock<Arc<dyn StateObserver>>> = Arc::new(OnceLock::new());

        let pump = {
            let watched = Arc::clone(&watched);
            let counters = Arc::clone(&counters);
            let stop = Arc::clone(&stop);
            let observer = Arc::clone(&observer);
            std::thread::Builder::new()
                .name("manifoldd-input-state".to_string())
                .spawn(move || pump(source, watched, counters, stop, observer))
                .map_err(|e| {
                    io::Error::new(e.kind(), format!("starting the input-state pump thread: {e}"))
                })?
        };

        Ok(InputState {
            grid: Mutex::new(grid),
            watched,
            counters,
            stop,
            pump: Mutex::new(Some(pump)),
            child_alive,
            observer,
        })
    }

    /// Whether this module is observing the session, and on what numbers.
    ///
    /// **Precedence is deliberate and each step is a different fact**, checked most-disqualifying
    /// first:
    ///
    /// 1. `MonitorStopped` — we stopped watching, so every counter below is frozen by us and a
    ///    staleness report would name the wrong cause.
    /// 2. `CaptureClosed` — the stream disconnected; that is *why* the pump stopped ticking, and
    ///    reporting the symptom instead of the cause would send a consumer looking for a bug.
    /// 3. `CaptureStale` — the pump is not running and nothing explains it. **This is the
    ///    dangerous case and it must outrank the ones below**: if we are not observing, nothing we
    ///    could say about the child is current.
    /// 4. `SessionEnded` — the child is gone.
    /// 5. `Live`.
    pub fn liveness(&self) -> Liveness {
        let events_applied = self.counters.events_applied.load(Ordering::SeqCst);
        if self.stop.load(Ordering::SeqCst) {
            return Liveness::MonitorStopped { events_applied };
        }
        if self.counters.disconnected.load(Ordering::SeqCst) {
            return Liveness::CaptureClosed { events_applied };
        }
        let tick_age_ms = self.counters.tick_age_ms();
        let pump_ticks = self.counters.pump_ticks.load(Ordering::SeqCst);
        if tick_age_ms > HEARTBEAT_MAX_AGE.as_millis() as u64 {
            return Liveness::CaptureStale {
                tick_age_ms,
                pump_ticks,
            };
        }
        if !(self.child_alive)() {
            return Liveness::SessionEnded { events_applied };
        }
        Liveness::Live {
            events_applied,
            pump_ticks,
            tick_age_ms,
        }
    }

    /// The measured shell-integration state, or the honest reason there is not one yet.
    pub fn instrumentation(&self) -> InstrumentationReading {
        let missed = self.counters.lagged.load(Ordering::SeqCst);
        lock(&self.watched).scan.reading(missed)
    }

    /// Every anomaly variant this session has produced. See [`AnomalyTally`].
    pub fn anomalies(&self) -> AnomalyTally {
        lock(&self.watched).scan.anomalies
    }

    /// The scanner's own independent anomaly total, for the cross-check in
    /// `the_anomaly_tally_accounts_for_every_anomaly_the_scanner_reported`.
    ///
    /// Exposed rather than asserted internally because the point of the comparison is that the two
    /// numbers come from **different bookkeeping**: this one is incremented by the scanner when it
    /// reports an anomaly and is untouched by the drain, [`AnomalyTally`] is accumulated by this
    /// module as the drain goes past. A `debug_assert!` inside the module would compile out of
    /// release and would compare the two under the same lock at the same instant, which is not the
    /// property at issue.
    pub fn scanner_anomaly_total(&self) -> u64 {
        lock(&self.watched).scan.scanner.stats().anomalies
    }

    /// The quiescence read, exactly as [`InputState::report`] will use it.
    pub fn quiescence(&self) -> Quiescence {
        let quiet_ms = self.counters.quiet_ms();
        Quiescence {
            quiet_ms,
            is_quiet: quiet_ms.is_some_and(|q| q >= QUIET_BAND.as_millis() as u64),
            settled: self.counters.settled.load(Ordering::SeqCst),
        }
    }

    /// The evaluator.
    ///
    /// **The liveness gate is the first thing in it, and the only thing outside [`classify`]**: no
    /// verdict is read off anything until liveness is independently proven, by a mechanism that is
    /// not the one under test. Everything after the gate is the pure rule, so that the rule can be
    /// driven exhaustively from recorded evidence and the gate can be pinned by a test with a real
    /// bridge and a real starved reader.
    ///
    /// The whole evaluation is taken **under one lock**, so the phase, the screen and the
    /// instrumentation describe the same instant. The counters are read outside it, which is
    /// harmless in the direction that matters: a byte arriving between the counter read and the
    /// lock makes the quiet interval look *longer* than it is by at most one pump turn
    /// ([`HEARTBEAT_POLL`]), which is three orders below [`QUIET_BAND`].
    pub fn report(&self) -> InputStateReport {
        let liveness = self.liveness();
        let quiescence = self.quiescence();
        let missed = self.counters.lagged.load(Ordering::SeqCst);
        let grid = lock(&self.grid).health();

        let watched = lock(&self.watched);
        let instrumentation = watched.scan.reading(missed);
        let anomalies = watched.scan.anomalies;
        if !liveness.permits_verdict() {
            drop(watched);
            return InputStateReport {
                activity: SessionActivity::Unknown,
                confidence: Confidence::Insufficient,
                basis: Basis::CapturePathNotProven,
                liveness,
                quiescence,
                // Deliberately `None`: the screen is not consulted, and reporting a parking read
                // taken from a screen we have just refused to vouch for would be the one thing
                // this module must not do.
                parking: None,
                instrumentation,
                anomalies,
                grid,
            };
        }

        let (cursor_row, cursor_col) = watched.cursor_view();
        let evidence = Evidence {
            phase: watched.scan.scanner.phase(),
            phase_anchored: watched.scan.phase_anchored(),
            settled: quiescence.settled,
            quiet_ms: quiescence.quiet_ms,
            missed,
            cursor_row,
            cursor_col,
        };
        drop(watched);

        let parking = evidence
            .cursor_row
            .as_deref()
            .map(|row| parking(row, evidence.cursor_col));
        let (activity, confidence, basis) = classify(&evidence);

        InputStateReport {
            activity,
            confidence,
            basis,
            liveness,
            quiescence,
            parking,
            instrumentation,
            anomalies,
            grid,
        }
    }

    /// Closed envelopes with `id > watermark`, oldest first — task 2.10's "changed" anchors.
    ///
    /// **Cloned rather than handed out by reference**, because the caller must not hold this
    /// module's lock while it replays a diff. Bounded by the scanner's own retention
    /// ([`crate::osc133::MAX_RETAINED_ENVELOPES`]), so a monitor that falls far behind sees the
    /// newest ones and misses the oldest — the same direction the scanner's own watermark walk
    /// undercounts in, and the miss surfaces as a named diff outcome rather than a wrong diff.
    ///
    /// **Deliberately does NOT call `Osc133Scanner::finish`.** `finish` takes `&mut self` and
    /// consumes the open envelope, so calling it from a read would close a still-running command on
    /// every read. The open envelope is available separately through
    /// [`InputState::open_envelope`]; `finish` is called only on the pump's `Disconnected` arm,
    /// where "no further byte will ever arrive" is actually true.
    pub fn closed_envelopes_since(&self, watermark: u64) -> Vec<CommandEnvelope> {
        lock(&self.watched)
            .scan
            .scanner
            .envelopes()
            .iter()
            .filter(|e| e.id > watermark)
            .cloned()
            .collect()
    }

    /// The envelope currently open, if a command is running. **A read, not a consume** — see
    /// [`InputState::closed_envelopes_since`].
    pub fn open_envelope(&self) -> Option<CommandEnvelope> {
        lock(&self.watched).scan.scanner.open_envelope()
    }

    /// How many bytes the scanner has consumed. The offset space every [`crate::osc133::Span`] in
    /// this session is measured in, so a monitor can name "everything since we last told you".
    pub fn stream_position(&self) -> u64 {
        lock(&self.watched).scan.scanner.position()
    }

    /// The cursor's untrimmed row and column, from the detector screen.
    ///
    /// Exposed for tests and for 2.10; the row is the one [`classify`] reads, not [`VtGrid`]'s.
    pub fn detector_cursor_row(&self) -> (Option<Vec<char>>, u16) {
        lock(&self.watched).cursor_view()
    }

    /// This session's screen, from the grid this assembly owns.
    pub fn grid_snapshot(&self) -> Snapshot {
        lock(&self.grid).snapshot()
    }

    /// One viewport row in **column space** — see [`crate::vt_grid::GridCore::row_untrimmed`].
    /// Round 2's cursor-gap comparison needs this; nothing in round 1 consults it.
    pub fn row_untrimmed(&self, row: u16) -> Option<Vec<char>> {
        lock(&self.grid).row_untrimmed(row)
    }

    /// Whether [`InputState::stop`] has been asked for yet.
    ///
    /// **An ordering instrument, and it is worth saying why or it reads as a getter nobody needs.**
    /// `stop()` stores its flag *before* joining the grid so the two pump joins overlap, and that
    /// ordering is worth one poll of every session's teardown budget. Timing the whole call cannot
    /// check it: overlapped and serialised both cost about one poll, their distributions overlap under
    /// load, and a bound tight enough to separate them flakes — all three of which are measured in the
    /// stopping test's constants. **The flag's own visibility latency is the tight quantity**: near
    /// zero when it is stored first, near a full poll when it is stored after the grid join, because
    /// the grid pump is freshly parked at that moment. A watcher thread reading this tells those apart
    /// with roughly 20× margin, which is what makes the ordering testable at all.
    pub fn stop_requested(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Read the raw counters. Exposed so a test — and 2.10 — can assert a *read number* rather
    /// than the absence of a complaint.
    pub fn observed(&self) -> Observed {
        Observed {
            events_applied: self.counters.events_applied.load(Ordering::SeqCst),
            output_bytes: self.counters.output_bytes.load(Ordering::SeqCst),
            pump_ticks: self.counters.pump_ticks.load(Ordering::SeqCst),
            missed: self.counters.lagged.load(Ordering::SeqCst),
            pump_exited: self.counters.pump_exited.load(Ordering::SeqCst),
        }
    }

    /// Attach the task 2.10 monitor that wants to hear about every pump turn.
    ///
    /// Returns `false` if one is already attached, rather than replacing it: two observers on one
    /// pump would double every event and there is no case for it. One monitor per session (decision
    /// D4). Read [`StateObserver`]'s contract before implementing one — it runs on the thread whose
    /// liveness every verdict in this module depends on.
    pub fn set_observer(&self, observer: Arc<dyn StateObserver>) -> bool {
        self.observer.set(observer).is_ok()
    }

    #[cfg(test)]
    pub(crate) fn observer_attached(&self) -> bool {
        self.observer.get().is_some()
    }

    /// Stop watching, and leave nothing running. Idempotent.
    ///
    /// **Bounded by construction rather than by a deadline**, exactly as `VtGrid::stop` is: the
    /// pump's only blocking call is [`EventSource::recv_timeout`], so it observes the flag within
    /// one [`HEARTBEAT_POLL`] for any source that honours its timeout — which the production
    /// source, an `mpsc` receiver, does. Nothing here touches a PTY handle or calls into `spawn`,
    /// so unlike `SessionControl::release` there is no step that can fail to return.
    ///
    /// The flag is set **before** the grid is joined so the two waits overlap rather than adding
    /// up; teardown pays one poll, not two.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        lock(&self.grid).stop();
        if let Some(pump) = lock(&self.pump).take() {
            let _ = pump.join();
        }
    }
}

impl Drop for InputState {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A read of the module's own instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observed {
    /// Events this module applied to its scanner. **A lower bound to assert on**: it rises, and a
    /// dead pipeline leaves it at zero.
    pub events_applied: u64,
    pub output_bytes: u64,
    /// Turns round the pump loop, traffic or not.
    pub pump_ticks: u64,
    /// Events dropped before reaching us.
    pub missed: u64,
    /// The pump thread ran to completion. A positive no-leak signal.
    pub pump_exited: bool,
}

/// The pump. One turn = one heartbeat, whether or not an event arrived.
fn pump(
    source: Box<dyn EventSource>,
    watched: Arc<Mutex<Watched>>,
    counters: Arc<Counters>,
    stop: Arc<AtomicBool>,
    observer: Arc<OnceLock<Arc<dyn StateObserver>>>,
) {
    while !stop.load(Ordering::SeqCst) {
        // Before the blocking call, so the heartbeat is a claim about *this* turn having started
        // rather than about the last one having finished.
        counters.tick();
        match source.recv_timeout(HEARTBEAT_POLL) {
            Ok(event) => {
                // **Applying the event and noting the hole are ONE critical section.** Two
                // acquisitions would let a `report()` land between them and see the event applied
                // with the hole not yet noted — so a phase would be served as authoritative and
                // refused microseconds later, which is the one thing the gate exists to prevent
                // happening at all. `source.lagged()` is an atomic load, so holding the lock across
                // it costs nothing worth measuring.
                //
                // Round 3's revert split this into two acquisitions while arguing only about the
                // *order*; the split was an unargued second change and the 2.9b gate caught it.
                let lagged = {
                    let mut w = lock(&watched);
                    w.apply(&event);
                    // Read the drop counter on the SAME turn the event was applied — the publisher
                    // increments it, so it can rise at any moment.
                    let lagged = source.lagged();
                    w.scan.note_hole(lagged);
                    lagged
                };
                counters.note_applied(&event);
                counters.note_lagged(lagged);
                // **Task 2.10's notify, on the same thread turn that applied the event, with the
                // lock already released** (the block above scopes the guard). This is the whole
                // notify path: no timer, no channel, no second thread — a function call.
                notify(&observer, Turn::Applied { event });
                // **Why the read is AFTER the apply, corrected. Round 3 first moved it before, then
                // moved it back claiming there was no reachable difference. That claim was WRONG,
                // and the 2.9b gate constructed the counter-example:**
                //
                // no prior hole, scanner at M marks; the publisher drops an event (`lagged` 0 -> 1)
                // and then delivers event E, which carries a mark.
                //
                // - **Read-after (this code):** `apply(E)` takes the scanner to M+1, *then*
                //   `note_hole` records `marks_at_hole = Some(M+1)`. `phase_anchored` wants
                //   `marks > M+1`, so the phase is refused until a *further* mark arrives.
                // - **Read-before:** `marks_at_hole = Some(M)`, then `apply(E)` takes marks to M+1,
                //   which is already `> M` — so the phase is served immediately.
                //
                // Both are reachable. The difference is one mark's worth of patience, and the
                // direction is what settles it: read-after costs an extra `Unknown` that clears on
                // the next mark, read-before serves a phase whose supporting mark the hole might
                // have preceded by microseconds. **An extra `Unknown` is the cheap failure and a
                // false calm is the expensive one**, so the conservative order ships, deliberately
                // rather than by inheritance.
                //
                // **And the honest reading of the surviving bite row, which is the part I got
                // wrong:** row b16 mutated this order and passed. That is not evidence the orders
                // are equivalent — it is evidence that **no test in this suite reaches the
                // interleaving above.** `Harness::overflow` publishes 600 deliberately *mark-free*
                // resize events precisely so the storm cannot re-anchor the phase it is unanchoring,
                // which also means no mark is ever delivered on the same turn a drop first becomes
                // visible. "Genuinely unreachable" and "not reached by my fixtures" produce an
                // identical green, and I reported the first when only the second was true. The path
                // is uncovered and named as uncovered; see the report for why a real overflow cannot
                // construct it (a surviving mark-free event is always delivered first).
            }
            // **The same read on the idle arm, and it is not redundant.** `crate::vt_grid`'s pump
            // carries this pair for a measured reason: events are only dropped when the queue is
            // full, so the busy arm sees almost every hole — but the *last* drop of a session may
            // not be visible to this thread before no further event arrives to prompt another
            // read. Without this, a quiet session with a hole in its view reports a complete one,
            // and a hole is exactly what makes `marks == 0` meaningless.
            Err(RecvTimeoutError::Timeout) => {
                let lagged = source.lagged();
                lock(&watched).scan.note_hole(lagged);
                counters.note_lagged(lagged);
                // **Rec 11.3(c)'s latch, and the idle arm is the only place it can be set.**
                // Quiescence becomes true during silence, and this is the only code that runs
                // then. Setting it here rather than computing it at read time is the difference
                // between "we watched this session go quiet" and "the arithmetic says it is
                // quiet now" — the second is also what a session that produced everything before
                // we subscribed looks like.
                counters.note_maybe_settled();
                // The idle arm's notify. **This is the one that makes a wedge reportable**: a quiet
                // band expires during silence, and this is the only code that runs then. Called
                // after `note_maybe_settled` so the observer sees the latch it depends on already
                // set rather than one turn stale.
                notify(&observer, Turn::Idle);
            }
            Err(RecvTimeoutError::Disconnected) => {
                // **End of stream, so this is the one place `Osc133Scanner::finish` may be called**
                // — and task 2.10's sweep found nothing called it at all. It is called *here*
                // rather than from a reader, because `finish` takes `&mut` and consumes the open
                // envelope: a consumer calling it to read state would close a still-running
                // command on every read. This arm is the only moment at which "no further byte will
                // ever arrive" is true, which is exactly `finish`'s precondition.
                lock(&watched).scan.finish();
                // **And the third arm, found by sweeping the `match` rather than by a test.** The
                // drop counter lives in an `Arc` the publisher shares with us, so it outlives the
                // sender and is still readable here — and the last thing a closing publisher may
                // have done is drop an event. Without this read, the final hole of a session is
                // invisible for exactly the sessions that ended, which is when a client asks.
                let lagged = source.lagged();
                lock(&watched).scan.note_hole(lagged);
                counters.note_lagged(lagged);
                counters.disconnected.store(true, Ordering::SeqCst);
                // Told before the pump leaves, so a monitor learns the stream closed from an event
                // rather than from events stopping. "The session ended" and "the session went
                // quiet" must not be the same observation.
                notify(&observer, Turn::Disconnected);
                break;
            }
        }
    }
    // The pump is leaving because it was asked to. Told *before* `pump_exited`, so an observer that
    // reads the module's liveness on this turn sees `MonitorStopped` rather than a half-torn-down
    // state. Skipped on the disconnect path, which already had its own turn above.
    if stop.load(Ordering::SeqCst) {
        notify(&observer, Turn::Stopped);
    }
    counters.pump_exited.store(true, Ordering::SeqCst);
}

/// A poisoned lock here means a previous reader panicked while holding it. The state is still
/// structurally valid — `apply` is a single call and leaves no half-applied event — and refusing
/// to report a session's state because an unrelated thread died is worse than proceeding.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
