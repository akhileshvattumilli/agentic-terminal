//! Background monitors — task 2.10. **Notify, don't poll.**
//!
//! Two signals already exist and neither one reaches a client without being asked for: the diff
//! engine knows when a session produced new output ([`crate::diff`]), and the input-state module
//! knows when a session started waiting for input ([`crate::input_state`]). This module turns both
//! into events a client is *told* about, and gives it one call to be told on.
//!
//! # The whole point is the blocking wait, and it is an acceptance criterion rather than a feature
//!
//! [`EventBus::get_events`] takes a cursor **and a `wait_ms`**, and when there is nothing to return
//! it **parks on a [`Condvar`] until an event is published or the full timeout elapses.** It does
//! not return an empty list early.
//!
//! That is not an optimisation. A cursor-addressed pull that can answer "nothing yet" is a poll
//! wearing a cursor: an agent calling it in a loop spends exactly the tokens the documented
//! background-polling failure class spends, and the cursor buys nothing. The product claim in
//! `docs/spec.md` §1 and §7 is about the agent's token spend, so **one call that returns when
//! something actually changed satisfies it and N calls returning "nothing yet" does not** — which
//! is only true of a call that blocks. Hence the loop in `get_events` breaks on exactly three
//! things: an event after the cursor, the bus closing, or the deadline. A spurious wakeup
//! re-parks.
//!
//! # This module concludes from silence, so read `docs/agent-workflow.md` §7 first
//!
//! A feature whose entire value is an absence has to be built with the instrument first.
//! **"No event arrived" is produced by a correctly-quiet session, by a monitor that never started,
//! and by a monitor whose thread died.** Three mechanisms, one observation. So:
//!
//! - Every fetch carries [`MonitorEvents::published_total`] — a monotone read number a client (and
//!   a test) can assert **moved**, rather than inferring liveness from having received something.
//! - Every fetch carries [`MonitorEvents::waited_ms`], so a client that asked to wait and got
//!   nothing can check that the wait actually happened. An empty answer that took 0 ms and an empty
//!   answer that took the full timeout mean different things.
//! - Losing sight of a session is an **event** ([`MonitorEventKind::NotObserving`]), not a silence.
//!   On an uninstrumented shell — which is the default box, measured — a monitor that simply went
//!   quiet when it could not reach a verdict would be indistinguishable from a dead one.
//! - A refused verdict is an event too ([`MonitorEventKind::Undetermined`], carrying which gate
//!   held). Silent degradation is forbidden by `docs/p2-open-decisions.md` §1 ruling 3.
//!
//! # Retention is bounded, and the hole is disclosed rather than smoothed over
//!
//! The ring holds [`RETAINED_EVENTS`] events and drops the oldest. A client whose cursor has fallen
//! below the oldest retained `seq` is told so with [`MonitorEventKind::Lagged`], carrying the count
//! — modeled on [`crate::vt_grid::GridHealth::Lagged`], whose doc states the reason this matters: a
//! hole must be reported, never rendered as if it were correct. A durable, replayable log is task
//! 2.12's, deliberately not built here.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use protocol::daemon_msg::{
    DiffUnavailable, MonitorConfidence, MonitorEvent, MonitorEventKind, MonitorEvents,
    MonitorWedge, NotObservingReason, SessionId, UndeterminedReason, MAX_WAIT_MS,
};

use crate::diff::{diff_since_mark_from, DiffOutcome};
use crate::input_state::{
    Basis, Confidence, InputState, Liveness, SessionActivity, StateObserver, Turn,
};
use crate::osc133::{CommandEnvelope, ExitStatus, Outcome, Phase, Span};
use crate::spawn::pty::PtyEvent;
use crate::wedge_detectors::Wedge;

/// How many events the bus retains for a reconnecting cursor.
///
/// The same 256 [`crate::osc133`] retains envelopes and anomalies at, for the same reason and with
/// the same consequence: bounded memory per daemon, and an overflow that is **disclosed**
/// ([`MonitorEventKind::Lagged`]) rather than silently changing what a long-lived client sees.
pub const RETAINED_EVENTS: usize = 256;

/// The in-process event bus: a bounded ring, a cursor, and the [`Condvar`] that makes a fetch a
/// notification instead of a poll.
///
/// One per daemon, shared by every session's monitor. Every method takes `&self` — the daemon holds
/// this behind an `Arc` and teardown has to be able to close it without owning it.
pub struct EventBus {
    state: Mutex<BusState>,
    /// Notified on every publish and on close. **The only thing that wakes a parked fetch**, which
    /// is what makes the notify path free of any timed wait.
    published: Condvar,
}

struct BusState {
    /// Retained events, ascending by `seq`. Bounded by [`RETAINED_EVENTS`].
    ring: VecDeque<MonitorEvent>,
    /// Next `seq` to assign. Starts at 1, so a client's initial cursor of `0` is below every real
    /// event and means "everything you still have".
    next_seq: u64,
    published_total: u64,
    dropped_total: u64,
    /// Highest `seq` ever handed to a client.
    ///
    /// **This is what "while undelivered" means for coalescing.** An event at or below this has
    /// been seen by somebody, so merging a later signal into it would rewrite history a client has
    /// already read. Above it, merging is invisible and is exactly the point.
    delivered_through: u64,
    closed: bool,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        EventBus {
            state: Mutex::new(BusState {
                ring: VecDeque::new(),
                next_seq: 1,
                published_total: 0,
                dropped_total: 0,
                delivered_through: 0,
                closed: false,
            }),
            published: Condvar::new(),
        }
    }

    /// Publish one event, coalescing it into an undelivered event of the same `(session, kind)` if
    /// there is one.
    ///
    /// Returns the `seq` the signal ended up under — a fresh one, or the one it merged into — or
    /// `None` if the bus is closed. **`None` is returned rather than swallowed** so a caller can
    /// count it; a monitor that silently discarded events after close would be the silent
    /// degradation this module exists to refuse.
    ///
    /// **No timed wait anywhere in here.** This is a lock, a push, and a `notify_all`, called on the
    /// thread that applied the causing signal. That is the whole notify path.
    pub fn publish(&self, session: SessionId, kind: MonitorEventKind) -> Option<u64> {
        let mut state = lock(&self.state);
        if state.closed {
            return None;
        }
        state.published_total += 1;

        // Coalesce per `(session, kind)` while undelivered, carrying a real count. Searched newest
        // first so a burst folds into the most recent event rather than the oldest, and stopped at
        // `delivered_through` because anything below it has already been read.
        // **`(session, tag, subject)`, not `(session, tag)`.** The subject is what a review gate
        // found missing: two `ChangedUnavailable` disclosures about different envelopes are about
        // different things, and merging them destroys the earlier one's payload while reporting a
        // count that suggests nothing was lost. See `MonitorEventKind::coalesce_subject`.
        let tag = kind.tag();
        let subject = kind.coalesce_subject();
        let floor = state.delivered_through;
        if let Some(existing) = state
            .ring
            .iter_mut()
            .rev()
            .take_while(|e| e.seq > floor)
            .find(|e| {
                e.session == session
                    && e.kind.tag() == tag
                    && e.kind.coalesce_subject() == subject
            })
        {
            existing.count += 1;
            // The payload becomes the newest one: the event says "N of these happened, and here is
            // the latest". `seq` deliberately does NOT move — the ring stays sorted, which the
            // cursor scan depends on, and no client has seen this event to be confused by it.
            existing.kind = kind;
            let seq = existing.seq;
            drop(state);
            // Notified even though no new `seq` appeared: a client parked on a cursor below this
            // event is waiting for *this* event, and it has changed.
            self.published.notify_all();
            return Some(seq);
        }

        let seq = state.next_seq;
        state.next_seq += 1;
        state.ring.push_back(MonitorEvent {
            session,
            seq,
            count: 1,
            kind,
        });
        while state.ring.len() > RETAINED_EVENTS {
            state.ring.pop_front();
            state.dropped_total += 1;
        }
        drop(state);
        self.published.notify_all();
        Some(seq)
    }

    /// Events after `since`, **blocking up to `wait_ms`** for one to arrive.
    ///
    /// `since` is a previous [`MonitorEvents::cursor`]; `0` means "everything still retained".
    /// `wait_ms` is clamped to [`MAX_WAIT_MS`]; `0` is an explicit non-blocking snapshot and is the
    /// only way to get an immediate empty answer.
    ///
    /// # The loop is the acceptance criterion
    ///
    /// It breaks on exactly three conditions — an event after the cursor, the bus closed, or the
    /// deadline reached — and **re-parks on anything else**, which is what makes a spurious wakeup
    /// unable to produce an early empty answer. The deadline is checked against a single
    /// [`Instant`] taken before the first park, so repeated wakeups cannot extend the wait past
    /// `wait_ms` either.
    pub fn get_events(&self, since: u64, wait_ms: u64) -> MonitorEvents {
        let started = Instant::now();
        let budget = Duration::from_millis(wait_ms.min(MAX_WAIT_MS));
        let mut state = lock(&self.state);
        loop {
            if state.has_after(since) || state.closed {
                break;
            }
            let elapsed = started.elapsed();
            let Some(remaining) = budget.checked_sub(elapsed) else {
                break;
            };
            if remaining.is_zero() {
                break;
            }
            let (next, _) = self
                .published
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
        }
        state.take(since, started.elapsed())
    }

    /// Close the bus: wake every parked fetch and publish nothing further.
    ///
    /// **Waking the parked clients is the point**, and it is why teardown does not wait
    /// [`MAX_WAIT_MS`] on an abandoned wait. Idempotent.
    pub fn close(&self) {
        lock(&self.state).closed = true;
        self.published.notify_all();
    }

    /// Events published, ever. A monotone read number, for asserting the mechanism is alive without
    /// asserting on what it delivered.
    pub fn published_total(&self) -> u64 {
        lock(&self.state).published_total
    }

    /// Events evicted from the ring, ever.
    pub fn dropped_total(&self) -> u64 {
        lock(&self.state).dropped_total
    }
}

impl BusState {
    fn has_after(&self, since: u64) -> bool {
        self.ring.back().is_some_and(|e| e.seq > since)
    }

    /// Collect everything after `since`, advance `delivered_through`, and disclose a hole.
    fn take(&mut self, since: u64, waited: Duration) -> MonitorEvents {
        let mut events: Vec<MonitorEvent> = self
            .ring
            .iter()
            .filter(|e| e.seq > since)
            .cloned()
            .collect();

        // A hole is relative to the cursor that is asking. `since == 0` is a fresh client asking for
        // whatever is retained, which is not a hole — it never held the evicted events. A cursor
        // that is genuinely below the oldest retained event has missed some, and is told so.
        if since > 0 {
            if let Some(oldest) = self.ring.front() {
                if since + 1 < oldest.seq {
                    events.insert(
                        0,
                        MonitorEvent {
                            // Attributed to the session of the oldest event we still hold; the hole
                            // itself is a property of the bus, and `dropped` is the number that
                            // matters.
                            session: oldest.session,
                            seq: since,
                            count: 1,
                            kind: MonitorEventKind::Lagged {
                                dropped: self.dropped_total,
                                oldest_retained_seq: oldest.seq,
                            },
                        },
                    );
                }
            }
        }

        // The cursor advances past what was returned, and **stays put when nothing was** — an empty
        // answer must not skip a client past events published a microsecond later.
        let cursor = events
            .iter()
            .map(|e| e.seq)
            .max()
            .map_or(since, |max| max.max(since));
        self.delivered_through = self.delivered_through.max(cursor);

        MonitorEvents {
            events,
            cursor,
            published_total: self.published_total,
            dropped_total: self.dropped_total,
            waited_ms: waited.as_millis() as u64,
            closed: self.closed,
        }
    }
}

/// A poisoned lock here means a previous holder panicked. The ring is structurally valid — every
/// mutation is a single push or pop — and refusing to deliver a session's events because an
/// unrelated thread died is worse than proceeding. Same reasoning as `input_state`'s.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// -------------------------------------------------------------------------------------------
// The per-session monitor
// -------------------------------------------------------------------------------------------

/// How many raw events the monitor keeps so it can replay a diff.
///
/// **The bound's failure mode is already a named variant, which is why a bound is safe here.**
/// [`crate::diff::diff_since_mark`] replays the byte stream, so answering "what changed since this
/// mark" needs the events that carried those bytes. Retaining them without limit would make a
/// long-lived session's memory grow with its whole history. When the window no longer reaches back
/// to a mark, the replay returns `MarkEvicted`, forwarded as [`DiffUnavailable`], so a client is
/// *told* its diff was not computed rather than handed an
/// empty one. A silent truncation would have been the failure; a disclosed one is a report.
pub const RETAINED_REPLAY_EVENTS: usize = 512;

/// One session's monitor: turns [`Turn`] notifications into published events.
///
/// # It owns no thread, and that is the design
///
/// Everything here runs on [`crate::input_state`]'s pump thread, inside [`StateObserver::on_turn`].
/// There is no timer, no channel and no second subscription between the causing signal and the
/// published event — which is what acceptance item 1 requires and what makes the measured
/// signal→event latency sub-millisecond rather than bounded by a 100 ms poll.
///
/// The consequence is [`StateObserver`]'s contract: every method reachable from `on_turn` locks a
/// mutex, does a bounded amount of work, and returns. Nothing here blocks or does I/O.
pub struct SessionMonitor {
    session: SessionId,
    bus: Arc<EventBus>,
    /// **`Weak`, so the monitor cannot keep the session's `InputState` — and its pump thread —
    /// alive.** Mirrors the registry's `ChildProbe`, which is a `Weak<Session>` for the same
    /// reason. An `Arc` here would be a cycle: `InputState` holds the observer, the observer holds
    /// the `InputState`, and neither is ever dropped.
    input: Weak<InputState>,
    state: Mutex<MonitorState>,
    /// **Turns consumed, whether or not one warranted an event.** The liveness instrument every
    /// negative assertion in this module's tests reads *before* asserting that no event fired —
    /// `docs/agent-workflow.md` §7's requirement that the proof be a different mechanism from the
    /// thing under test. A monitor that can never emit still advances this.
    turns: AtomicU64,
    /// Events this monitor handed to the bus, and refusals it got back.
    published: AtomicU64,
    refused: AtomicU64,
}

struct MonitorState {
    /// Highest envelope id already diffed, so a command is reported once.
    envelope_watermark: u64,
    /// Stream offset up to which a "changed" has already been published.
    reported_through: u64,
    /// The replay window. Bounded by [`RETAINED_REPLAY_EVENTS`].
    replay: VecDeque<PtyEvent>,
    /// Absolute payload-byte offset of the retained window; resize events consume zero bytes.
    replay_start: u64,
    /// The last state event published, so only **transitions** are emitted rather than one event
    /// per pump turn. Without this the idle arm would publish ten events a second forever.
    last_state: Option<StateKey>,
    /// Whether a [`MonitorEventKind::NotObserving`] has already been published for the current loss
    /// of liveness, so a dead pump is reported once rather than on every turn.
    not_observing: Option<NotObservingReason>,
}

/// The comparable identity of a state event — what counts as a *transition*.
///
/// Deliberately includes the reason and the confidence, not just the activity: a session moving from
/// `Undetermined{RecentOutput}` to `Undetermined{NoAuthoritativeSignal}` has genuinely changed what
/// it is telling the client, and a client waiting for a wedge needs to see a heuristic verdict
/// become an OSC 133 one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StateKey {
    Waiting(MonitorWedge, MonitorConfidence),
    Idle(MonitorConfidence),
    Busy(MonitorConfidence),
    Undetermined(UndeterminedKey),
}

/// [`UndeterminedReason`] with its payload numbers dropped.
///
/// **The numbers are dropped on purpose.** `RecentOutput { quiet_ms }` changes on every single pump
/// turn while a session is settling, so keying the transition on the number would publish an event
/// ten times a second and coalescing would merely hide it behind a large count. The *reason* is what
/// a client acts on; the current numbers are always available from the newest event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UndeterminedKey {
    CapturePathNotProven,
    NotSettledYet,
    ViewIncomplete,
    PhaseUnanchored,
    RecentOutput,
    CursorNotParked,
    NoAuthoritativeSignal,
}

impl SessionMonitor {
    /// Build a monitor and attach it to `input`'s pump.
    ///
    /// Returns `None` if the pump already has an observer — one monitor per session (decision D4),
    /// and a second would double every event.
    pub fn attach(
        session: SessionId,
        bus: Arc<EventBus>,
        input: &Arc<InputState>,
    ) -> Option<Arc<SessionMonitor>> {
        let monitor = Arc::new(SessionMonitor {
            session,
            bus,
            input: Arc::downgrade(input),
            state: Mutex::new(MonitorState {
                envelope_watermark: 0,
                reported_through: 0,
                replay: VecDeque::new(),
                replay_start: 0,
                last_state: None,
                not_observing: None,
            }),
            turns: AtomicU64::new(0),
            published: AtomicU64::new(0),
            refused: AtomicU64::new(0),
        });
        if input.set_observer(Arc::clone(&monitor) as Arc<dyn StateObserver>) {
            Some(monitor)
        } else {
            None
        }
    }

    /// Turns this monitor has consumed, regardless of whether any produced an event.
    ///
    /// **Read this before asserting that no event fired.** It is the positive liveness signal that
    /// makes a negative assertion mean something, and it is not the mechanism under test.
    pub fn turns_observed(&self) -> u64 {
        self.turns.load(Ordering::SeqCst)
    }

    /// Events this monitor handed to the bus.
    pub fn published(&self) -> u64 {
        self.published.load(Ordering::SeqCst)
    }

    /// Publishes the bus refused, because it was closed. **Counted rather than discarded** — a
    /// monitor that silently dropped events after shutdown would be exactly the silent degradation
    /// this layer refuses.
    pub fn refused(&self) -> u64 {
        self.refused.load(Ordering::SeqCst)
    }

    fn publish(&self, kind: MonitorEventKind) {
        match self.bus.publish(self.session, kind) {
            Some(_) => {
                self.published.fetch_add(1, Ordering::SeqCst);
            }
            None => {
                self.refused.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    /// The "changed" path: replay whatever is new and publish offsets, never text.
    fn note_changed(&self, input: &InputState, state: &mut MonitorState) {
        let size = input.grid_snapshot().size;
        let position = input.stream_position();

        // 1. Every envelope that closed since last time, diffed against its own declared span.
        // This is the command-completion signal, and it is where 2.8's non-`Applied` outcomes
        // surface as named variants.
        for envelope in input.closed_envelopes_since(state.envelope_watermark) {
            state.envelope_watermark = state.envelope_watermark.max(envelope.id);
            let outcome =
                diff_since_mark_from(state.replay.iter(), size, 0, &envelope, state.replay_start);
            // **Only the non-`Applied` outcomes are published here, and that is a correction rather
            // than an omission.** The first version published a `Changed` for a cleanly-applied
            // envelope diff too, and an integration test caught the consequence: both paths publish
            // under the same `(session, Changed)` coalescing key, so the raw-offset diff below —
            // which runs second — overwrote the envelope's payload while merging into its event. The
            // client saw one event carrying the *other* path's numbers.
            //
            // Dropping the redundant publish is the right fix rather than splitting the coalescing
            // key, because a cleanly-diffed envelope tells a client nothing the offset-based
            // `Changed` has not already said: the same bytes, the same rows. What is unique to the
            // envelope walk is the *named non-diff outcomes* — above all `NoOutputSpan`, which is
            // the documented Windows PowerShell profile's normal shape. And "a command finished" is
            // not lost either: it arrives as the `Busy` -> `Idle` state transition, from the phase
            // layer, which is where it belongs.
            //
            // The diff is still **computed** for the `Applied` case, deliberately: it advances the
            // watermark and it is what proves the replay reached the mark. Only the publish is
            // dropped.
            let unavailable = match outcome {
                DiffOutcome::Applied(_) => None,
                DiffOutcome::NoOutputSpan => Some(MonitorEventKind::ChangedUnavailable {
                    envelope: Some(envelope.id),
                    reason: DiffUnavailable::NoOutputSpan,
                }),
                DiffOutcome::InvertedSpan { start, end } => {
                    Some(MonitorEventKind::ChangedUnavailable {
                        envelope: Some(envelope.id),
                        reason: DiffUnavailable::InvertedSpan { start, end },
                    })
                }
                DiffOutcome::MarkEvicted { mark, window_start } => {
                    Some(MonitorEventKind::ChangedUnavailable {
                        envelope: Some(envelope.id),
                        reason: DiffUnavailable::MarkEvicted { mark, window_start },
                    })
                }
                DiffOutcome::MarkNotReached { mark, stream_len } => {
                    Some(MonitorEventKind::ChangedUnavailable {
                        envelope: Some(envelope.id),
                        reason: DiffUnavailable::MarkNotReached { mark, stream_len },
                    })
                }
                DiffOutcome::Partial {
                    partial,
                    end,
                    stream_len,
                } => Some(MonitorEventKind::ChangedUnavailable {
                    envelope: Some(envelope.id),
                    reason: DiffUnavailable::Partial {
                        end,
                        stream_len,
                        changed_rows: partial.changed_rows.len() as u64,
                    },
                }),
            };
            if let Some(event) = unavailable {
                self.publish(event);
            }
        }

        // 2. Raw output since the last "changed", anchored on a synthetic span.
        //
        // **Why this exists as well as the envelope walk, and it is the D7 hazard applied to the
        // changed path.** A bare `powershell.exe` and a bare `cmd.exe` emit no `C` mark at all,
        // measured — so on the DEFAULT box there are no closed envelopes with an output span, and a
        // monitor that only walked envelopes would be permanently, silently quiet on the shell most
        // users arrive with. That is indistinguishable from a dead monitor, which is the one thing
        // this task must not ship.
        //
        // The span is built the same way task 2.12's `term_output(since)` will build one: from
        // offsets, not from a mark. That is deliberate rather than a shortcut — it means this path
        // exercises the same untrusted-offset surface an external client will, including
        // `InvertedSpan`, and `Span`'s fields are `pub` precisely because a span can be assembled
        // without passing through the scanner's private clamp.
        if position > state.reported_through {
            let synthetic = CommandEnvelope {
                id: 0,
                prompt: None,
                command: None,
                output: Some(Span {
                    start: state.reported_through,
                    end: position,
                }),
                exit: ExitStatus::Unknown,
                outcome: Outcome::OpenAtEnd(Phase::Executing),
                continuation_prompts: 0,
                spans_resize: false,
            };
            let outcome =
                diff_since_mark_from(state.replay.iter(), size, 0, &synthetic, state.replay_start);
            let event = match outcome {
                DiffOutcome::Applied(diff) => Some(MonitorEventKind::Changed {
                    since: state.reported_through,
                    until: position,
                    changed_rows: diff.changed_rows.len() as u64,
                    region_bytes: diff.region_bytes,
                    contains_repaint: diff.contains_repaint,
                }),
                DiffOutcome::Partial {
                    partial,
                    end,
                    stream_len,
                } => Some(MonitorEventKind::ChangedUnavailable {
                    envelope: None,
                    reason: DiffUnavailable::Partial {
                        end,
                        stream_len,
                        changed_rows: partial.changed_rows.len() as u64,
                    },
                }),
                DiffOutcome::MarkEvicted { mark, window_start } => {
                    Some(MonitorEventKind::ChangedUnavailable {
                        envelope: None,
                        reason: DiffUnavailable::MarkEvicted { mark, window_start },
                    })
                }
                DiffOutcome::MarkNotReached { mark, stream_len } => {
                    Some(MonitorEventKind::ChangedUnavailable {
                        envelope: None,
                        reason: DiffUnavailable::MarkNotReached { mark, stream_len },
                    })
                }
                // Unreachable for a synthetic span: `output` is always `Some` and `position` is
                // `> reported_through` on this branch, so it can be neither absent nor inverted.
                // Forwarded anyway rather than `unreachable!()` — this is the surface an external
                // offset reaches in 2.12, and a panic in the daemon is not a way to report input.
                DiffOutcome::NoOutputSpan => Some(MonitorEventKind::ChangedUnavailable {
                    envelope: None,
                    reason: DiffUnavailable::NoOutputSpan,
                }),
                DiffOutcome::InvertedSpan { start, end } => {
                    Some(MonitorEventKind::ChangedUnavailable {
                        envelope: None,
                        reason: DiffUnavailable::InvertedSpan { start, end },
                    })
                }
            };
            state.reported_through = position;
            if let Some(event) = event {
                self.publish(event);
            }
        }
    }

    /// The "waiting" path: publish a state event **only on a transition**.
    fn note_state(&self, input: &InputState, state: &mut MonitorState) {
        let report = input.report();

        // Losing sight of the session is its own event, published once per loss rather than per
        // turn. A client learns the instrument died instead of watching the events stop.
        let observing = match report.liveness {
            Liveness::Live { .. } => None,
            Liveness::MonitorStopped { .. } => Some(NotObservingReason::MonitorStopped),
            Liveness::CaptureClosed { .. } => Some(NotObservingReason::CaptureClosed),
            Liveness::SessionEnded { .. } => Some(NotObservingReason::SessionEnded),
            Liveness::CaptureStale {
                tick_age_ms,
                pump_ticks,
            } => Some(NotObservingReason::CaptureStale {
                tick_age_ms,
                pump_ticks,
            }),
        };
        if observing != state.not_observing {
            state.not_observing = observing;
            if let Some(reason) = observing {
                self.publish(MonitorEventKind::NotObserving { reason });
            }
        }

        let confidence = project_confidence(report.confidence);
        let instrumentation = report.instrumentation;
        let (key, kind) = match report.activity {
            SessionActivity::AwaitingInput { wedge } => {
                let wedge = project_wedge(wedge);
                (
                    StateKey::Waiting(wedge, confidence),
                    MonitorEventKind::Waiting {
                        wedge,
                        confidence,
                        instrumentation,
                    },
                )
            }
            SessionActivity::AtPrompt => (
                StateKey::Idle(confidence),
                MonitorEventKind::Idle {
                    confidence,
                    instrumentation,
                },
            ),
            SessionActivity::Running => (
                StateKey::Busy(confidence),
                MonitorEventKind::Busy {
                    confidence,
                    instrumentation,
                },
            ),
            SessionActivity::Unknown => {
                let reason = project_reason(report.basis);
                (
                    StateKey::Undetermined(undetermined_key(reason)),
                    MonitorEventKind::Undetermined {
                        reason,
                        instrumentation,
                    },
                )
            }
        };
        if state.last_state != Some(key) {
            state.last_state = Some(key);
            self.publish(kind);
        }
    }
}

impl StateObserver for SessionMonitor {
    /// One pump turn. **Counts the turn first, unconditionally**, so the liveness instrument
    /// advances even on a turn that warrants no event — which is what makes "no event fired" a
    /// checkable claim rather than an ambiguous one.
    fn on_turn(&self, turn: Turn) {
        self.turns.fetch_add(1, Ordering::SeqCst);
        let Some(input) = self.input.upgrade() else {
            // The session is gone. Nothing to report it to, and nothing to report about.
            return;
        };
        let mut state = lock(&self.state);
        if let Turn::Applied { event } = &turn {
            state.replay.push_back(event.clone());
            while state.replay.len() > RETAINED_REPLAY_EVENTS {
                if let Some(PtyEvent::Output(bytes)) = state.replay.pop_front() {
                    state.replay_start += bytes.len() as u64;
                }
            }
        }
        match turn {
            // Output arrived: both paths can have something to say, and the changed path runs first
            // so a client that reacts to `Changed` by fetching output sees offsets that already
            // exist.
            Turn::Applied { .. } => {
                self.note_changed(&input, &mut state);
                self.note_state(&input, &mut state);
            }
            // **The arm that makes a wedge reportable.** A quiet band expires during silence and
            // this is the only arm that runs then, so the waiting verdict can only ever be noticed
            // here.
            Turn::Idle => self.note_state(&input, &mut state),
            // Report the loss before the pump leaves. `note_state` reads `Liveness::CaptureClosed`
            // and publishes `NotObserving`, so "the session ended" arrives as an event rather than
            // as events stopping.
            Turn::Disconnected => self.note_state(&input, &mut state),
            // Same, for a deliberate stop. Without this turn the wire's
            // `NotObservingReason::MonitorStopped` was reachable only by racing `stop()`.
            Turn::Stopped => self.note_state(&input, &mut state),
        }
    }
}

fn project_confidence(c: Confidence) -> MonitorConfidence {
    match c {
        Confidence::Osc133 => MonitorConfidence::Osc133,
        Confidence::Heuristic => MonitorConfidence::Heuristic,
        Confidence::Insufficient => MonitorConfidence::Insufficient,
    }
}

fn project_wedge(w: Wedge) -> MonitorWedge {
    match w {
        Wedge::Password => MonitorWedge::Password,
        Wedge::ConfirmYesNo => MonitorWedge::ConfirmYesNo,
        Wedge::Pager => MonitorWedge::Pager,
        Wedge::PressAnyKey => MonitorWedge::PressAnyKey,
    }
}

/// Project a [`Basis`] onto the wire.
///
/// **`PhaseUnanchored` keeps its own variant and must not be folded into `ViewIncomplete`.** They
/// share a cause and a counter but differ in what a client should do: an unanchored phase means the
/// shell *is* instrumented and will re-anchor on its next mark, so waiting is right; a holed view
/// has no such promise. Neither means "this shell has no phase". The 2.9b round-3 layer refuses
/// transiently across a dropped-event hole for exactly this reason, and a reader that collapsed the
/// two would inherit a false story about recovery.
fn project_reason(basis: Basis) -> UndeterminedReason {
    match basis {
        Basis::CapturePathNotProven => UndeterminedReason::CapturePathNotProven,
        Basis::NotSettledYet { quiet_ms } => UndeterminedReason::NotSettledYet { quiet_ms },
        Basis::ViewIncomplete { missed } => UndeterminedReason::ViewIncomplete { missed },
        Basis::PhaseUnanchored { missed, .. } => UndeterminedReason::PhaseUnanchored { missed },
        Basis::RecentOutput { quiet_ms } => UndeterminedReason::RecentOutput { quiet_ms },
        Basis::CursorNotParked { gap } => UndeterminedReason::CursorNotParked { gap },
        Basis::NoAuthoritativeSignal => UndeterminedReason::NoAuthoritativeSignal,
        // These three are never accompanied by `SessionActivity::Unknown`, so they are not reachable
        // from `note_state`'s `Unknown` arm. Mapped rather than `unreachable!()`: a panic in a
        // daemon thread is not a way to report a state-machine surprise, and this keeps the match
        // total so a ninth `Basis` variant is a compile error here.
        Basis::Osc133Phase(_) | Basis::WedgeText(_) | Basis::PromptTail => {
            UndeterminedReason::NoAuthoritativeSignal
        }
    }
}

fn undetermined_key(reason: UndeterminedReason) -> UndeterminedKey {
    match reason {
        UndeterminedReason::CapturePathNotProven => UndeterminedKey::CapturePathNotProven,
        UndeterminedReason::NotSettledYet { .. } => UndeterminedKey::NotSettledYet,
        UndeterminedReason::ViewIncomplete { .. } => UndeterminedKey::ViewIncomplete,
        UndeterminedReason::PhaseUnanchored { .. } => UndeterminedKey::PhaseUnanchored,
        UndeterminedReason::RecentOutput { .. } => UndeterminedKey::RecentOutput,
        UndeterminedReason::CursorNotParked { .. } => UndeterminedKey::CursorNotParked,
        UndeterminedReason::NoAuthoritativeSignal => UndeterminedKey::NoAuthoritativeSignal,
    }
}

#[cfg(test)]
mod tests;
