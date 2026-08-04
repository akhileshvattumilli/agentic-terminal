//! The injectable failure seam — named call sites a test can make fail, and an ordered event log
//! the same test reads back.
//!
//! # Why this exists
//!
//! Task 2.4 shipped five correctness fixes as *reasoned, not tested*, all blocked on the same
//! thing: **no Win32 call can be made to fail on demand.** `CreateProcessW` succeeds; a job
//! adoption of a live process succeeds; a thread spawn succeeds. The failure arms that clean up
//! after those calls are therefore unreachable from a test, and the 2.4 record listed them
//! honestly rather than claiming a green that covered nothing. This module is the seam that was
//! scoped out of 2.4 to be built here.
//!
//! It injects **failures at named points**, not an abstraction over every Win32 call. The
//! production code still calls `CreateProcessW` directly; what the seam adds is one question asked
//! immediately before it — "has a test armed this point?" — whose answer is compiled out entirely
//! when the feature is off.
//!
//! # The release-build cost, and why it is exactly zero
//!
//! Everything here is behind `feature = "win32-fault-injection"`, which **no product target
//! enables**: it is switched on only by the `cargo test --features win32-fault-injection` run that
//! exercises the converted paths. The erasure is structural rather than optimiser-dependent:
//! [`fail_if_armed!`] and [`fault_note!`] have two definitions, selected by `cfg`, and the
//! feature-off definition expands to **nothing at all** — not `false`, not a `const fn` call the
//! optimiser is trusted to fold, but an empty token stream. The error expression a call site
//! passes is inside the macro's arguments, so in a default build it is never even type-checked,
//! let alone codegen'd. There is no branch to predict, no symbol to link, and no state to
//! initialise; `armed()`, the mutex and the event log do not exist as items.
//!
//! The price of that strength is that a default `cargo check` does not typecheck the injected
//! error expressions, so **both configurations must be built and linted**. That is a standing
//! verification requirement, not an optional extra.
//!
//! # Isolation between tests: split, because the two halves have different lifetimes
//!
//! **Arming is per-thread. The event log is process-wide.** That split is not tidiness; each half
//! is wrong the other way round, and both mistakes were made here before it settled.
//!
//! *Arming* was global first, and was stolen twice on two consecutive full-suite runs — once by a
//! concurrent PTY test, once by a plain non-PTY session that reached `WaitThreadSpawn` first. The
//! obvious patch was a rule ("hold [`exclusive`] whenever you spawn a PTY"), and it was wrong
//! twice: its real scope was every `Registry::create`, not every PTY, and a rule that must be
//! remembered at every future call site will be forgotten at one of them. Per-thread arming
//! removes the hazard instead of policing it — see [`arm`]'s neighbours for the enumeration
//! showing every point fires on its caller's own thread.
//!
//! *The log* cannot be per-thread, because the interesting observations happen on threads nobody
//! arranged: an I/O thread closing its own handle, `release` running under `run_bounded`.
//!
//! > [!warning] A shared log means a line can be answered by the wrong session — including a
//! > *sequential* one. Use [`mark`] and [`log_since`].
//! >
//! > The HPCON bite-check passed with its fix reverted because `conpty:close-returned` was already
//! > in the log, written by the same test's positive-control session tearing down moments earlier.
//! > Nothing concurrent was involved. [`exclusive`] keeps other tests out; only a mark keeps the
//! > test's own earlier work out.
//!
//! [`exclusive`] therefore remains, and exists in the default build too so that "hold it while you
//! read the log" is one rule rather than one with a configuration-dependent exception.

/// Fail the enclosing function if a test has armed `$point`.
///
/// Expands to nothing when `win32-fault-injection` is off — see the module docs. `$err` is the
/// `io::Error` the real failure of that call site would have produced, so an armed run and a
/// genuine OS failure are indistinguishable to everything downstream, which is the only way the
/// cleanup arm under test is the one that actually runs.
#[cfg(feature = "win32-fault-injection")]
macro_rules! fail_if_armed {
    ($point:expr, $err:expr) => {
        if $crate::faults::armed($point) {
            return Err($err);
        }
    };
}

#[cfg(not(feature = "win32-fault-injection"))]
macro_rules! fail_if_armed {
    ($point:expr, $err:expr) => {};
}

/// Append a line to the seam's ordered event log. Expands to nothing when the feature is off.
///
/// `allow(unused_macros)`: every call site is in `spawn/pty/windows.rs`, so on the Linux typecheck
/// target this definition is genuinely unused — and that target has to stay warning-clean.
#[allow(unused_macros)]
#[cfg(feature = "win32-fault-injection")]
macro_rules! fault_note {
    ($($arg:tt)*) => {
        $crate::faults::note(format!($($arg)*))
    };
}

#[allow(unused_macros)]
#[cfg(not(feature = "win32-fault-injection"))]
macro_rules! fault_note {
    ($($arg:tt)*) => {};
}

#[cfg(feature = "win32-fault-injection")]
mod imp {
    use std::sync::{Mutex, MutexGuard, OnceLock};

    /// A call site that can be made to fail.
    ///
    /// Each variant names one real Win32 call or thread spawn, at the exact place the production
    /// code makes it. Adding a variant without a call site, or a call site without a test, is how
    /// this becomes a mock jungle; both halves are checked by
    /// `every_fault_point_has_a_call_site`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FaultPoint {
        /// `InitializeProcThreadAttributeList`'s size query returning a zero size.
        AttrListSize,
        /// `InitializeProcThreadAttributeList` proper.
        AttrListInit,
        /// `UpdateProcThreadAttribute(PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE)`.
        UpdateAttrPseudoconsole,
        /// `UpdateProcThreadAttribute(PROC_THREAD_ATTRIBUTE_JOB_LIST)`.
        UpdateAttrJobList,
        /// `CreateProcessW`.
        CreateProcess,
        /// `CreatePseudoConsole`.
        CreatePseudoConsole,
        /// `ResizePseudoConsole`.
        ResizePseudoConsole,
        /// `AssignProcessToJobObject` for the adopted console host.
        AdoptIntoJob,
        /// One of the bridge's three `thread::Builder::spawn` calls.
        BridgeThreadSpawn,
        /// The registry's per-session wait-thread `thread::Builder::spawn`.
        WaitThreadSpawn,
    }

    /// Every variant, for the completeness check.
    pub const ALL: &[FaultPoint] = &[
        FaultPoint::AttrListSize,
        FaultPoint::AttrListInit,
        FaultPoint::UpdateAttrPseudoconsole,
        FaultPoint::UpdateAttrJobList,
        FaultPoint::CreateProcess,
        FaultPoint::CreatePseudoConsole,
        FaultPoint::ResizePseudoConsole,
        FaultPoint::AdoptIntoJob,
        FaultPoint::BridgeThreadSpawn,
        FaultPoint::WaitThreadSpawn,
    ];

    #[derive(Default)]
    struct Arming {
        /// Points still owed a failure, in arming order.
        armed: Vec<FaultPoint>,
        /// Points that actually fired. **This is the mutation-landed proof** — a test that arms a
        /// point and sees the behaviour it expected has not established that the injection was
        /// what produced it until this says the point fired. §6's "prove the mutation landed",
        /// applied to the seam itself.
        fired: Vec<FaultPoint>,
    }

    thread_local! {
        /// **Arming is per-thread, and every injection point makes that correct.**
        ///
        /// It did not start that way. A global arming was stolen twice on its first two full-suite
        /// runs — once by a concurrent PTY test, once by a plain non-PTY session that happened to
        /// reach `WaitThreadSpawn` first. Both were loud, and the fix of "hold `exclusive()`
        /// whenever you spawn a PTY" was wrong twice over: the rule's real scope was every
        /// `Registry::create`, and a rule that has to be remembered at every future call site is
        /// a rule that will be forgotten at one of them.
        ///
        /// Per-thread removes the hazard structurally instead. Check every point: `create_child`'s
        /// five, `CreatePseudoConsole`, `AdoptIntoJob` and `BridgeThreadSpawn` all run inside
        /// `Binding::spawn` on its caller's thread; `ResizePseudoConsole` runs inside
        /// `Terminal::resize` on its caller's thread; `WaitThreadSpawn` runs inside
        /// `Registry::create` on its caller's thread. **Not one of them fires on a thread the
        /// caller did not already own**, so a test can only ever arm its own work. Adding a point
        /// that fires on a background thread would break that and must not be done without
        /// revisiting this.
        ///
        /// The *log* stays global, because the things it observes — an I/O thread closing its
        /// handle, `release` running under `run_bounded` — genuinely do happen elsewhere.
        static ARMING: std::cell::RefCell<Arming> = std::cell::RefCell::new(Arming::default());
    }

    fn log_state() -> &'static Mutex<Vec<String>> {
        static LOG: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
        LOG.get_or_init(Default::default)
    }

    fn locked<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
        m.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Forget this thread's armings and the shared log.
    pub(super) fn reset() {
        ARMING.with(|a| *a.borrow_mut() = Arming::default());
        locked(log_state()).clear();
    }

    /// Owe `point` exactly one failure, **on this thread**. One-shot on purpose: a point armed
    /// forever would make the *recovery* the test is checking fail too, and the arm under test
    /// would never be observed completing.
    pub fn arm(point: FaultPoint) {
        ARMING.with(|a| a.borrow_mut().armed.push(point));
    }

    /// Called by the production code, immediately before the real call.
    pub fn armed(point: FaultPoint) -> bool {
        let fires = ARMING.with(|a| {
            let mut a = a.borrow_mut();
            match a.armed.iter().position(|p| *p == point) {
                Some(at) => {
                    a.armed.remove(at);
                    a.fired.push(point);
                    true
                }
                None => false,
            }
        });
        if fires {
            note(format!("fault-fired:{point:?}"));
        }
        fires
    }

    /// Whether `point` was reached and made to fail on this thread.
    pub fn fired(point: FaultPoint) -> bool {
        ARMING.with(|a| a.borrow().fired.contains(&point))
    }

    /// Append an observation to the ordered log.
    pub fn note(line: String) {
        locked(log_state()).push(line);
    }

    /// The ordered log, oldest first.
    pub fn log() -> Vec<String> {
        locked(log_state()).clone()
    }

    /// How many lines the log holds right now.
    ///
    /// **Take one of these before the thing you are about to measure, and read the log with
    /// [`log_since`].** A test that runs a positive-control session and then an armed one shares
    /// one log between them, and the control's teardown emits the same lines the armed run is
    /// supposed to produce. That is not hypothetical: the first bite-check of the HPCON test
    /// passed with the fix reverted, because its `conpty:close-returned` had been written by the
    /// control session tearing down thirty milliseconds earlier.
    pub fn mark() -> usize {
        locked(log_state()).len()
    }

    /// The log from `mark` onward.
    pub fn log_since(mark: usize) -> Vec<String> {
        let log = locked(log_state()).clone();
        log.get(mark..).map(<[String]>::to_vec).unwrap_or_default()
    }

    /// Index of the first log line starting with `prefix`, if any.
    pub fn position(prefix: &str) -> Option<usize> {
        log().iter().position(|l| l.starts_with(prefix))
    }

    /// Poll until a line starting with `prefix` appears, or `timeout` elapses.
    ///
    /// Returns whether it appeared. **The timeout is the assertion** at every call site: a
    /// teardown chain that never completes must fail a test in seconds rather than hang the suite,
    /// which is the shape the withdrawn 2.4 wedge test got wrong.
    pub fn wait_for(prefix: &str, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if position(prefix).is_some() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(feature = "win32-fault-injection")]
pub use imp::*;

// -----------------------------------------------------------------------------------------------
// Exclusion, which exists in BOTH configurations — see the danger note in the module docs.
// -----------------------------------------------------------------------------------------------

#[cfg(feature = "win32-fault-injection")]
fn reset_state() {
    imp::reset();
}

// `test` and not the feature: there is no state to reset, but `exclusive()` still exists so that
// "hold the guard whenever you spawn a PTY" is one rule rather than one with an exception.
#[cfg(all(test, not(feature = "win32-fault-injection")))]
fn reset_state() {}

#[cfg(any(test, feature = "win32-fault-injection"))]
fn exclusive_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(Default::default)
}

/// Exclusive access to the seam and to the machine's PTY-spawning capacity, for one test.
///
/// The state is cleared on acquisition as well as on drop: a test that panicked mid-run released
/// its guard through unwinding, and starting from its leftovers would make the next test's result
/// depend on the last one's failure mode.
#[cfg(any(test, feature = "win32-fault-injection"))]
pub struct Exclusive(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(any(test, feature = "win32-fault-injection"))]
impl Drop for Exclusive {
    fn drop(&mut self) {
        reset_state();
    }
}

/// Take the seam for one test. **Required of every test that spawns a real PTY**, armed or not.
#[cfg(any(test, feature = "win32-fault-injection"))]
pub fn exclusive() -> Exclusive {
    let guard = exclusive_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    reset_state();
    Exclusive(guard)
}
