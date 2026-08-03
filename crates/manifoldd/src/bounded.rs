//! Running something that may never return.
//!
//! Spike 2.2 §1 measured `ClosePseudoConsole` blocking forever on a session whose startup
//! handshake was never completed — after the child had already been killed. The spike only
//! survived it by bounding the call on a helper thread and calling `process::exit`. Task 2.4
//! inherits that hazard; task 2.3 builds the bound now, so `stop` cannot be made to hang by
//! anything a session does.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Run `f` on a helper thread, and stop waiting after `timeout`.
///
/// Returns `Some(value)` if `f` finished in time, `None` if the deadline was reached.
///
/// **The helper thread is deliberately never joined on timeout.** Joining is the exact thing
/// this function exists to avoid: the caller has already established that `f` may never return,
/// so waiting for its thread would reintroduce the hang one level up. A leaked thread parked in
/// a blocking OS call is the accepted cost, and it is bounded in practice by the number of
/// sessions that wedge, not by anything unbounded. `None` is therefore a real outcome the caller
/// must report rather than retry — see [`protocol::daemon_msg::TeardownOutcome::Abandoned`].
pub fn run_bounded<T, F>(timeout: Duration, f: F) -> Option<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    // Capacity 1 so the helper's send never blocks after we have stopped listening; without it a
    // timed-out helper would park forever on the send instead of on `f`, which is the same leak
    // wearing a disguise.
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(timeout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

    #[test]
    fn returns_the_value_when_it_finishes_in_time() {
        assert_eq!(run_bounded(Duration::from_secs(30), || 7), Some(7));
    }

    #[test]
    fn gives_up_on_a_call_that_never_returns() {
        // The `ClosePseudoConsole` shape: a call that genuinely does not come back. The test
        // asserts both halves — that we stop waiting, and that we stop waiting roughly when we
        // said we would rather than at some unrelated moment.
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let t0 = Instant::now();
        let got = run_bounded(Duration::from_millis(150), move || {
            while !flag.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(10));
            }
            "finished"
        });
        let waited = t0.elapsed();
        stop.store(true, Ordering::Relaxed); // let the helper retire

        assert_eq!(got, None);
        assert!(
            waited >= Duration::from_millis(150),
            "returned early: {waited:?}"
        );
        assert!(
            waited < Duration::from_secs(5),
            "did not honour the bound: {waited:?}"
        );
    }

    #[test]
    fn a_panicking_call_is_a_timeout_not_a_propagated_panic() {
        // The helper's sender is dropped without sending, so `recv_timeout` fails immediately
        // with Disconnected. That is reported as `None` — a teardown step that panicked did not
        // complete, which is the same thing the caller needs to know as one that hung.
        let got = run_bounded(Duration::from_secs(30), || -> u8 { panic!("boom") });
        assert_eq!(got, None);
    }
}
