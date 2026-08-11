//! Bus-level tests for task 2.10.
//!
//! **These are the tests for the half of this task whose failure mode is silence**, so most of them
//! are built the way `docs/agent-workflow.md` §7 requires: a positive read number asserted *before*
//! any assertion about an absence, and a discriminator that tells "the mechanism did not fire" from
//! "the mechanism cannot fire".
//!
//! The two load-bearing ones are [`a_wait_on_a_quiet_bus_parks_for_the_whole_timeout`] and
//! [`a_publish_wakes_a_parked_fetch_and_delivers_the_event_that_caused_it`]. A blocking wait that
//! returns empty is **absence-shaped by construction** — an implementation that ignored `wait_ms`
//! entirely and returned immediately would satisfy every other test in this file — so the first one
//! asserts an elapsed-time *lower bound*, which is the only thing that separates a park from a
//! non-park, and the second asserts that the wake carried the event that caused it rather than
//! merely happening.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;

use protocol::daemon_msg::{
    DiffUnavailable, InstrumentationReading, MonitorConfidence, MonitorEventKind, MonitorKindTag,
    MonitorWedge, NotObservingReason, UndeterminedReason,
};

use super::*;

fn sid(n: u64) -> SessionId {
    SessionId(n)
}

/// A `Changed` whose offsets identify it, so a coalesced event's payload can be checked for being
/// the *newest* rather than merely present.
fn changed(since: u64) -> MonitorEventKind {
    MonitorEventKind::Changed {
        since,
        until: since + 10,
        changed_rows: 1,
        region_bytes: 10,
        contains_repaint: false,
    }
}

fn waiting() -> MonitorEventKind {
    MonitorEventKind::Waiting {
        wedge: MonitorWedge::Password,
        confidence: MonitorConfidence::Heuristic,
        instrumentation: InstrumentationReading::NoOutputYet,
    }
}

// -------------------------------------------------------------------------------------------
// The blocking wait — D1's amendment, and the reason this module exists
// -------------------------------------------------------------------------------------------

/// **The gate. A `wait_ms` that returns empty early is a poll wearing a cursor.**
///
/// The only observation that distinguishes a real park from an implementation that ignores
/// `wait_ms` is the *elapsed time on a quiet bus*, because both produce an empty list. So this
/// asserts a lower bound, and it asserts it on a bus that is provably functional: `published_total`
/// is checked to be 0 here, and [`a_publish_wakes_a_parked_fetch_and_delivers_the_event_that_caused_it`]
/// proves the same bus does deliver when there is something to deliver. Without that pair, "it
/// waited and found nothing" would be indistinguishable from "it can never find anything".
#[test]
fn a_wait_on_a_quiet_bus_parks_for_the_whole_timeout() {
    let bus = EventBus::new();
    let wait_ms = 250;

    let started = Instant::now();
    let fetched = bus.get_events(0, wait_ms);
    let elapsed = started.elapsed();

    assert!(
        fetched.events.is_empty(),
        "a quiet bus returned events: {:?}",
        fetched.events
    );
    // The lower bound is the whole test. `>=` is safe rather than flaky: `get_events`'s loop only
    // breaks on the deadline once `started.elapsed() >= budget`, so this is guaranteed by the
    // loop's construction and not by the OS timer's resolution.
    assert!(
        elapsed >= Duration::from_millis(wait_ms),
        "get_events returned after {elapsed:?}, before its {wait_ms}ms timeout — it did not park, \
         which makes it a poll"
    );
    assert!(
        fetched.waited_ms >= wait_ms,
        "the reported wait ({}ms) is below the requested {wait_ms}ms",
        fetched.waited_ms
    );
    // The cursor must not skip ahead on an empty answer, or the client silently loses the next
    // event published.
    assert_eq!(fetched.cursor, 0, "an empty answer moved the cursor");
    assert_eq!(
        fetched.published_total, 0,
        "nothing was published, so this must read 0"
    );
}

/// The other half of the pair: the park is real **and it ends for the right reason**.
///
/// Asserts three things a timer-driven implementation could not all satisfy at once: the fetch
/// returned *before* its generous timeout (so it was woken, not timed out), it returned *after* the
/// publish (so the publish is what woke it), and it carried **that** event.
#[test]
fn a_publish_wakes_a_parked_fetch_and_delivers_the_event_that_caused_it() {
    let bus = Arc::new(EventBus::new());
    let delay = Duration::from_millis(120);
    let timeout_ms = 10_000;

    let publisher = {
        let bus = Arc::clone(&bus);
        thread::spawn(move || {
            thread::sleep(delay);
            bus.publish(sid(7), changed(4242)).expect("bus was closed")
        })
    };

    let started = Instant::now();
    let fetched = bus.get_events(0, timeout_ms);
    let elapsed = started.elapsed();
    let published_seq = publisher.join().expect("publisher thread panicked");

    assert!(
        elapsed >= delay,
        "the fetch returned in {elapsed:?}, before the publish at {delay:?} — it cannot have been \
         woken by it"
    );
    assert!(
        elapsed < Duration::from_millis(timeout_ms),
        "the fetch ran its full {timeout_ms}ms timeout instead of being woken by the publish"
    );
    assert_eq!(fetched.events.len(), 1, "expected exactly the woken event");
    let event = &fetched.events[0];
    assert_eq!(event.seq, published_seq, "a different event was delivered");
    assert_eq!(event.session, sid(7));
    assert_eq!(
        event.kind,
        changed(4242),
        "the delivered event is not the one that caused the wake"
    );
    assert_eq!(fetched.cursor, published_seq);
    assert_eq!(fetched.published_total, 1);
    assert_eq!(
        fetched.dropped_total, 0,
        "the healthy path must assert a read zero, not the absence of a complaint"
    );
}

/// `wait_ms: 0` is the documented opt-out, and it must NOT park.
///
/// Here so that the lower bound above is proven to be a property of `wait_ms` rather than of
/// `get_events` always being slow.
#[test]
fn a_zero_wait_is_an_immediate_snapshot() {
    let bus = EventBus::new();
    let started = Instant::now();
    let fetched = bus.get_events(0, 0);
    let elapsed = started.elapsed();

    assert!(fetched.events.is_empty());
    assert!(
        elapsed < Duration::from_millis(100),
        "wait_ms: 0 blocked for {elapsed:?}"
    );
}

/// Closing wakes a parked fetch instead of leaving it to time out — teardown must not wait
/// [`MAX_WAIT_MS`] on an abandoned client.
#[test]
fn closing_the_bus_wakes_a_parked_fetch() {
    let bus = Arc::new(EventBus::new());
    let timeout_ms = 10_000;
    let closer = {
        let bus = Arc::clone(&bus);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            bus.close();
        })
    };

    let started = Instant::now();
    let fetched = bus.get_events(0, timeout_ms);
    let elapsed = started.elapsed();
    closer.join().expect("closer thread panicked");

    assert!(
        elapsed < Duration::from_millis(timeout_ms),
        "close did not wake the parked fetch; it waited {elapsed:?}"
    );
    assert!(
        fetched.closed,
        "the fetch does not disclose that the bus closed, so an empty answer looks like a timeout"
    );
}

/// A spurious wakeup must not produce an early empty answer.
///
/// Provoked by publishing to a session the fetch is not asking about — which notifies the `Condvar`
/// without satisfying a cursor already above it. That is the real shape of the hazard: the loop has
/// to re-park rather than fall out having been woken.
#[test]
fn a_wakeup_that_satisfies_nothing_re_parks_for_the_rest_of_the_timeout() {
    let bus = Arc::new(EventBus::new());
    let wait_ms = 300;
    // Publish one event and take it, so the cursor sits above everything retained.
    let first = bus.publish(sid(1), changed(0)).expect("bus was closed");
    let cursor = bus.get_events(0, 0).cursor;
    assert_eq!(cursor, first);

    let noisy = {
        let bus = Arc::clone(&bus);
        thread::spawn(move || {
            // Three bare notifies with nothing published behind them — the exact shape of a
            // spurious wakeup, reached directly rather than hoped for.
            for _ in 0..3 {
                thread::sleep(Duration::from_millis(40));
                bus.published.notify_all();
            }
        })
    };

    let started = Instant::now();
    let fetched = bus.get_events(cursor, wait_ms);
    let elapsed = started.elapsed();
    noisy.join().expect("noisy thread panicked");

    assert!(
        fetched.events.is_empty(),
        "nothing new was published, yet events came back: {:?}",
        fetched.events
    );
    assert!(
        elapsed >= Duration::from_millis(wait_ms),
        "three spurious wakeups let get_events return after {elapsed:?}, short of {wait_ms}ms"
    );
}

// -------------------------------------------------------------------------------------------
// Coalescing — acceptance item 9, and the count is asserted exactly
// -------------------------------------------------------------------------------------------

/// N rapid signals while undelivered produce **one** event carrying **N**, and `N` is asserted
/// exactly rather than as "at least one".
#[test]
fn rapid_signals_coalesce_into_one_event_carrying_the_exact_count() {
    let bus = EventBus::new();
    let n = 5;
    for i in 0..n {
        bus.publish(sid(3), changed(i * 100)).expect("bus was closed");
    }

    let fetched = bus.get_events(0, 0);
    assert_eq!(
        fetched.events.len(),
        1,
        "{n} signals of one kind produced {} events",
        fetched.events.len()
    );
    assert_eq!(fetched.events[0].count, n, "the coalesced count is wrong");
    // Every signal is still accounted for in the monotone total, so coalescing is not loss.
    assert_eq!(
        fetched.published_total, n,
        "coalescing must not hide signals from the published total"
    );
    // The payload is the newest, not the first.
    assert_eq!(
        fetched.events[0].kind,
        changed((n - 1) * 100),
        "the coalesced event carries a stale payload"
    );
}

/// Coalescing is per `(session, kind)`: two different kinds never merge, and two sessions never
/// merge. Both halves in one test because the failure mode is the same — a key that is too coarse.
#[test]
fn coalescing_never_crosses_a_kind_or_a_session() {
    let bus = EventBus::new();
    bus.publish(sid(1), changed(0)).expect("closed");
    bus.publish(sid(1), waiting()).expect("closed");
    bus.publish(sid(2), changed(0)).expect("closed");

    let fetched = bus.get_events(0, 0);
    assert_eq!(
        fetched.events.len(),
        3,
        "distinct (session, kind) pairs were merged: {:?}",
        fetched.events
    );
    for event in &fetched.events {
        assert_eq!(event.count, 1, "nothing here should have coalesced");
    }
    assert_eq!(
        fetched.events[0].kind.tag(),
        MonitorKindTag::Changed,
        "ring order is not publish order"
    );
    assert_eq!(fetched.events[1].kind.tag(), MonitorKindTag::Waiting);
}

/// Envelope and raw-range disclosures retain separate subjects, even on one turn.
#[test]
fn changed_unavailable_coalescing_preserves_envelope_and_raw_subjects() {
    let bus = EventBus::new();
    let envelope = MonitorEventKind::ChangedUnavailable {
        envelope: Some(7),
        reason: DiffUnavailable::NoOutputSpan,
    };
    let raw = MonitorEventKind::ChangedUnavailable {
        envelope: None,
        reason: DiffUnavailable::MarkNotReached {
            mark: 100,
            stream_len: 50,
        },
    };
    let envelope_seq = bus.publish(sid(1), envelope.clone()).expect("closed");
    let raw_seq = bus.publish(sid(1), raw.clone()).expect("closed");
    let fetched = bus.get_events(0, 0);
    assert_eq!(fetched.published_total, 2);
    assert_eq!(fetched.events.len(), 2, "different subjects were coalesced");
    assert_ne!(envelope_seq, raw_seq);
    assert_eq!(fetched.events[0].kind, envelope);
    assert_eq!(fetched.events[1].kind, raw);
    assert_eq!(fetched.events[0].count, 1);
    assert_eq!(fetched.events[1].count, 1);
}

/// An event a client has already read must never be retroactively rewritten.
///
/// This is the `delivered_through` floor. Without it a burst spanning a fetch would merge into the
/// event the client already holds, and the client would never learn about the later signals at all.
#[test]
fn a_delivered_event_is_never_coalesced_into() {
    let bus = EventBus::new();
    bus.publish(sid(1), changed(0)).expect("closed");
    let first = bus.get_events(0, 0);
    assert_eq!(first.events.len(), 1);
    assert_eq!(first.events[0].count, 1);

    bus.publish(sid(1), changed(500)).expect("closed");
    let second = bus.get_events(first.cursor, 0);
    assert_eq!(
        second.events.len(),
        1,
        "the signal after a delivery was merged into the delivered event and lost"
    );
    assert!(
        second.events[0].seq > first.events[0].seq,
        "the second signal reused a delivered seq"
    );
    assert_eq!(second.events[0].kind, changed(500));
}

// -------------------------------------------------------------------------------------------
// Retention and the disclosed hole — acceptance item 8
// -------------------------------------------------------------------------------------------

/// Overflow evicts, counts, and **tells the client whose cursor fell off the back**.
#[test]
fn an_overflowing_ring_discloses_the_hole_to_a_lagging_cursor() {
    let bus = EventBus::new();
    // Distinct sessions so nothing coalesces and the ring really fills.
    for i in 0..(RETAINED_EVENTS as u64 + 50) {
        bus.publish(sid(i), changed(i)).expect("closed");
    }

    assert_eq!(
        bus.dropped_total(),
        50,
        "eviction count is wrong; retention is not bounded where it says it is"
    );

    // A cursor from before the eviction.
    let fetched = bus.get_events(1, 0);
    let lagged = fetched
        .events
        .iter()
        .find(|e| matches!(e.kind, MonitorEventKind::Lagged { .. }))
        .expect("a cursor below the oldest retained event was not told it had missed events");
    match lagged.kind {
        MonitorEventKind::Lagged {
            dropped,
            oldest_retained_seq,
        } => {
            assert_eq!(dropped, 50, "the disclosed drop count is wrong");
            assert_eq!(oldest_retained_seq, 51);
        }
        ref other => panic!("expected Lagged, got {other:?}"),
    }
    assert_eq!(fetched.dropped_total, 50);
}

/// The healthy path asserts a **read zero**, not the absence of a complaint — and no `Lagged` is
/// invented for a fresh client, whose cursor of 0 never held the evicted events.
#[test]
fn the_healthy_path_reports_zero_drops_and_a_fresh_cursor_is_not_lagged() {
    let bus = EventBus::new();
    for i in 0..(RETAINED_EVENTS as u64 + 10) {
        bus.publish(sid(i), changed(i)).expect("closed");
    }
    let fresh = bus.get_events(0, 0);
    assert!(
        !fresh
            .events
            .iter()
            .any(|e| matches!(e.kind, MonitorEventKind::Lagged { .. })),
        "a fresh cursor was told it lagged"
    );

    let quiet = EventBus::new();
    quiet.publish(sid(1), changed(0)).expect("closed");
    let fetched = quiet.get_events(0, 0);
    assert_eq!(
        fetched.dropped_total, 0,
        "a bus that never overflowed must report a zero, asserted"
    );
    assert_eq!(fetched.published_total, 1);
}

/// A cursor never re-delivers and never skips across a sequence of fetches.
#[test]
fn a_cursor_walks_the_stream_without_gaps_or_repeats() {
    let bus = EventBus::new();
    let mut cursor = 0;
    let mut seen = Vec::new();
    for round in 0..10u64 {
        bus.publish(sid(round), changed(round)).expect("closed");
        let fetched = bus.get_events(cursor, 0);
        assert_eq!(fetched.events.len(), 1, "round {round} delivered wrongly");
        seen.push(fetched.events[0].seq);
        cursor = fetched.cursor;
    }
    let expected: Vec<u64> = (1..=10).collect();
    assert_eq!(seen, expected, "the cursor skipped or repeated");
}

/// Publishing after close is refused **explicitly**, so a caller can count it rather than have it
/// vanish.
#[test]
fn publishing_after_close_is_refused_visibly() {
    let bus = EventBus::new();
    bus.close();
    assert!(
        bus.publish(sid(1), changed(0)).is_none(),
        "a publish after close reported success"
    );
    assert_eq!(
        bus.published_total(),
        0,
        "a refused publish was counted as published"
    );
}

/// Every degradation variant survives a serde round trip, because 2.12 puts an external MCP client
/// on the other end of this type and a variant that cannot be encoded is not reachable by one.
///
/// Built from a list that is checked against the `tag()` match by
/// [`every_kind_tag_is_produced_by_some_variant`], so a ninth variant added later cannot quietly
/// skip this.
#[test]
fn every_event_kind_round_trips_through_json() {
    for kind in all_kinds() {
        let event = MonitorEvent {
            session: sid(1),
            seq: 9,
            count: 2,
            kind: kind.clone(),
        };
        let json = serde_json::to_string(&event).expect("serialize");
        let back: MonitorEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, event, "round trip changed {kind:?}");
    }
}

/// Guards the list above against going stale: every [`MonitorKindTag`] must be produced by some
/// entry in [`all_kinds`].
///
/// **This is the enumeration-staleness guard.** A list of "all the variants" written by hand is a
/// maintenance liability, so this asserts the list covers the type rather than trusting that it
/// does.
#[test]
fn every_kind_tag_is_produced_by_some_variant() {
    let produced: Vec<MonitorKindTag> = all_kinds().iter().map(|k| k.tag()).collect();
    for tag in [
        MonitorKindTag::Changed,
        MonitorKindTag::ChangedUnavailable,
        MonitorKindTag::Waiting,
        MonitorKindTag::Idle,
        MonitorKindTag::Busy,
        MonitorKindTag::Undetermined,
        MonitorKindTag::NotObserving,
        MonitorKindTag::Lagged,
    ] {
        assert!(
            produced.contains(&tag),
            "{tag:?} is not covered by all_kinds(), so the round-trip test does not reach it"
        );
    }
}

fn all_kinds() -> Vec<MonitorEventKind> {
    vec![
        changed(0),
        MonitorEventKind::ChangedUnavailable {
            envelope: Some(1),
            reason: DiffUnavailable::NoOutputSpan,
        },
        MonitorEventKind::ChangedUnavailable {
            envelope: Some(4),
            reason: DiffUnavailable::MarkEvicted {
                mark: 7,
                window_start: 11,
            },
        },
        MonitorEventKind::ChangedUnavailable {
            envelope: Some(2),
            reason: DiffUnavailable::MarkNotReached {
                mark: 10,
                stream_len: 5,
            },
        },
        MonitorEventKind::ChangedUnavailable {
            envelope: Some(3),
            reason: DiffUnavailable::Partial {
                end: 20,
                stream_len: 15,
                changed_rows: 2,
            },
        },
        MonitorEventKind::ChangedUnavailable {
            // The offset-anchored arm: `None` means "not about a command". Included so the
            // serde round trip covers both shapes of the field, not just the Some one.
            envelope: None,
            reason: DiffUnavailable::InvertedSpan { start: 9, end: 3 },
        },
        waiting(),
        MonitorEventKind::Idle {
            confidence: MonitorConfidence::Osc133,
            instrumentation: InstrumentationReading::NoOutputYet,
        },
        MonitorEventKind::Busy {
            confidence: MonitorConfidence::Osc133,
            instrumentation: InstrumentationReading::NoOutputYet,
        },
        MonitorEventKind::Undetermined {
            reason: UndeterminedReason::PhaseUnanchored { missed: 3 },
            instrumentation: InstrumentationReading::NoOutputYet,
        },
        MonitorEventKind::Undetermined {
            reason: UndeterminedReason::NoAuthoritativeSignal,
            instrumentation: InstrumentationReading::NoOutputYet,
        },
        MonitorEventKind::NotObserving {
            reason: NotObservingReason::CaptureStale {
                tick_age_ms: 900,
                pump_ticks: 4,
            },
        },
        MonitorEventKind::Lagged {
            dropped: 7,
            oldest_retained_seq: 8,
        },
    ]
}

// -------------------------------------------------------------------------------------------
// Latency — acceptance item 2, reported as a MAX
// -------------------------------------------------------------------------------------------

/// **Max** publish→delivery latency over 120 transitions, bounded far below the smallest interval
/// constant in this daemon (100 ms, `PUMP_POLL` / `CONSUMER_POLL` / `HEARTBEAT_POLL`).
///
/// The bound is the discriminator §2.2 asks for: an implementation that piggybacked delivery on any
/// of those timers could not pass a single-digit-millisecond max, and no amount of test-tuning
/// hides that. The publishes are deliberately spaced by an interval that is **not** a divisor of
/// 100 ms, so delivery cannot be accidentally correlated with a poll boundary.
///
/// The max is printed, not just asserted, because the number is the evidence.
#[test]
fn max_publish_to_delivery_latency_is_far_below_any_interval_in_this_daemon() {
    let bus = Arc::new(EventBus::new());
    let transitions = 120u64;
    let observed = Arc::new(AtomicU64::new(0));
    // Taken before the consumer is spawned and copied into it. An `Instant` is `Copy`, so both
    // threads measure against the same origin with no shared cell to race on — an earlier draft
    // used a `OnceLock` the consumer could read before the producer had set it.
    let start = Instant::now();

    let consumer = {
        let bus = Arc::clone(&bus);
        let observed = Arc::clone(&observed);
        thread::spawn(move || {
            let mut cursor = 0u64;
            let mut max_ns = 0u128;
            while observed.load(Ordering::SeqCst) < transitions {
                let fetched = bus.get_events(cursor, 1_000);
                let arrived = start.elapsed();
                if fetched.events.is_empty() {
                    continue;
                }
                for event in &fetched.events {
                    // `since` carries the publish instant's nanos-since-`start`, set below.
                    if let MonitorEventKind::Changed { since, .. } = event.kind {
                        let sent = Duration::from_nanos(since);
                        max_ns = max_ns.max(arrived.saturating_sub(sent).as_nanos());
                    }
                    observed.fetch_add(event.count, Ordering::SeqCst);
                }
                cursor = fetched.cursor;
            }
            max_ns
        })
    };

    for i in 0..transitions {
        // 7 ms is deliberately not a divisor of the 100 ms interval constants, so a timer-driven
        // delivery would show a sawtooth rather than a flat sub-millisecond max.
        thread::sleep(Duration::from_millis(7));
        let nanos = start.elapsed().as_nanos() as u64;
        bus.publish(sid(i % 4), changed(nanos)).expect("closed");
    }

    let max_ns = consumer.join().expect("consumer panicked");
    let max_ms = max_ns as f64 / 1_000_000.0;
    println!("2.10 latency: {transitions} transitions, MAX publish->delivery = {max_ms:.3} ms");
    assert!(
        max_ms < 20.0,
        "max publish->delivery latency was {max_ms:.3} ms; anything approaching the 100 ms \
         interval constants means delivery is riding a timer rather than the publish"
    );
}
