//! The session registry, and the bounded teardown state machine.
//!
//! Two rules shape everything here, both from spike 2.2:
//!
//! 1. **Session state has exactly one writer: the wait thread.** Liveness comes from
//!    `child.wait()` on a dedicated thread and from nothing else — not reader EOF (§7 G1), not
//!    write success (§7 G4), not `resize` (§7 G5). Teardown *asks* for an exit and then observes
//!    the same signal every other reader observes, rather than assuming its request worked.
//! 2. **Every wait has a deadline.** §1 measured a teardown step blocking indefinitely. So each
//!    step here has a bound and a next move, and the last one is to give up and say so.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use protocol::daemon_msg::{
    SessionId, SessionInfo, SessionState, StopOutcome, Teardown, TeardownOutcome,
};

use crate::bounded::run_bounded;
use crate::input_state::{ChildProbe, InputState};
use crate::monitors::{EventBus, SessionMonitor};
use crate::spawn::{SessionControl, SessionSpawner, SpawnSpec, Spawned, Terminal, WriteOrigin};
use crate::vt_grid::DEFAULT_SCROLLBACK;

/// How long a session gets to end on its own after being asked to.
///
/// Sized against the acceptance it has to fit inside: `kill` must force-terminate a wedged child
/// in under 2s, and `stop` runs stop-request + grace + force-kill + force-wait + release in
/// sequence: 250 + 750 + 250 + 750 + 500 = **2.5s** of deadlines for one session. `kill` skips the
/// grace window entirely — and with it the stop request — so its deadline total is **1.5s**, which
/// is what the under-2s acceptance is measured against.
///
/// **Task 2.9b adds one step that is bounded by construction rather than by a deadline**: stopping
/// the session's input-state assembly, which observes the flag within one poll of its own
/// (`input_state::HEARTBEAT_POLL`, 100ms) and cannot block on any OS call. It runs first, and the
/// two thread joins inside it overlap, so it adds **≈0.1s**: worst case **≈2.6s** for `stop` and
/// **≈1.6s** for `kill`, still inside the under-2s acceptance with 0.4s of margin. It is a
/// construction bound and not a deadline on purpose — there is nothing here that *can* fail to
/// return, so a deadline would only add a way to give up on a wait that always ends.
///
/// Both deadline totals grew by task 2.13's [`FORCE_KILL_DEADLINE`]; every quoted figure in this
/// file moved with them.
pub const GRACE: Duration = Duration::from_millis(750);

/// How long to give a session to *accept* a stop request, before forcing it.
///
/// Small on purpose: asking a session to stop is meant to be a non-blocking signal, so reaching
/// this deadline already means something is wrong and the force path below is the answer. It adds
/// to `stop`'s deadline total (0.25 + 0.75 + 0.25 + 0.75 + 0.5 = 2.5s per session, plus [`GRACE`]'s
/// note on the ≈0.1s construction-bounded monitor stop) and **not** to `kill`'s, which skips the
/// grace window and therefore this step entirely — so the "kill a wedged child in under 2s"
/// acceptance sees only [`FORCE_KILL_DEADLINE`], at 1.5s of deadlines.
pub const STOP_REQUEST_DEADLINE: Duration = Duration::from_millis(250);

/// How long to wait for the exit that a force-kill should have produced. Reaching this means the
/// OS accepted the kill and the process still has not been reaped, which is a genuine anomaly —
/// it is reported as [`TeardownOutcome::Abandoned`] rather than waited out.
pub const FORCE_DEADLINE: Duration = Duration::from_millis(750);

/// How long to wait for the force-kill *call itself* to return, as distinct from the exit it asks
/// for ([`FORCE_DEADLINE`], above).
///
/// **Task 2.13 item C1.** `force_kill` ran outside `run_bounded`, and it was the one step in
/// `teardown` with no bound at all. For a 2.3 pipe-exec session that is fine — it is a
/// `TerminateJobObject` on a handle nothing else touches. For a 2.4 PTY session it is not: the
/// measurement in `spawn/pty/windows.rs`'s header is that **a job-handle operation can stall
/// while a wedged console host is alive**, and that is the exact state this call exists to get the
/// daemon out of. An unbounded call here is the `request_stop` hazard one step later —
/// everything that could rescue the session (`FORCE_DEADLINE`'s wait, the bounded release, the
/// report) lives after it, so a stall would not degrade teardown, it would delete it: `stop`
/// hangs the client's thread and `drain_all` hangs daemon shutdown.
///
/// Never observed true on 10.0.26200 — the same honest status as
/// [`protocol::daemon_msg::Teardown::release_timed_out`]. It is kept for the reason the
/// `request_stop` bound is kept: the difference between "this specific hang is fixed" and "a hang
/// here cannot take the daemon down", and only the second survives the next change.
///
/// 250ms matches [`STOP_REQUEST_DEADLINE`] because it bounds the same kind of thing — a call that
/// is meant to return immediately, where reaching the deadline already means something is wrong
/// and the steps after it are the answer. It costs `kill` 0.25s of its 2s budget.
pub const FORCE_KILL_DEADLINE: Duration = Duration::from_millis(250);

/// How long to wait for the resource-release step. This is the bound that exists because of
/// spike 2.2 §1: in 2.4 this step is `ClosePseudoConsole`, which §1 measured never returning.
///
/// Task 2.4 could not reproduce that on Windows 10.0.26200 and the bound has never fired here —
/// see [`protocol::daemon_msg::Teardown::release_timed_out`] for the honest status. The deadline
/// stays: the call is still allowed to block, and it is now the *last* thing `release` does
/// precisely so that reaching this deadline costs a handle and a thread rather than a process.
pub const RELEASE_DEADLINE: Duration = Duration::from_millis(500);

/// Take a lock without caring whether a previous holder panicked.
///
/// A poisoned mutex here means some other thread panicked while holding it. The registry's
/// invariants do not depend on a panicking thread having completed anything, and refusing to
/// tear down sessions because an unrelated thread died is a worse outcome than proceeding — a
/// daemon that cannot be stopped leaks processes.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// One session. Cloned around as `Arc<Session>`; the registry holds one and each wait thread
/// holds another.
pub struct Session {
    pub id: SessionId,
    /// Recorded at spawn, independently of any handle — the thing a process-tree check outside
    /// this program can actually be run against (spike 2.2 §1).
    pub pid: u32,
    pub program: String,
    pub args: Vec<String>,
    pub started_unix_ms: u64,
    control: Arc<dyn SessionControl>,
    /// The terminal side, for PTY-backed sessions only.
    terminal: Option<Arc<dyn Terminal>>,
    /// Task 2.9b's per-session assembly: a grid, an OSC 133 scanner, and the instrument that says
    /// whether either is being fed. **`Some` exactly when `terminal` is `Some`.**
    ///
    /// A `OnceLock` rather than a plain field because the assembly holds a `Weak<Session>` as its
    /// child-alive probe, so it can only be built *after* this `Arc` exists. Set exactly once, in
    /// [`Registry::create`], and never cleared — a stopped assembly is a frozen model that can
    /// still be read, which is what a client asking about an exited session wants.
    ///
    /// **The invariant holds for every observer, not merely eventually**, because
    /// [`Registry::create`] sets this *before* inserting the session into the map — see the comment
    /// there for why holding a spawned child outside the map is safe. Round-1 review finding C7 was
    /// the reverse order, where a client could reach a PTY session whose assembly was not yet
    /// attached and read the `None` as "no terminal".
    ///
    /// An attach failure **fails the create** rather than leaving this empty. Otherwise `None`
    /// would mean either "no terminal" or "the monitor silently did not start", which is the
    /// indistinguishable-from-dead shape the whole module exists to avoid.
    input_state: OnceLock<Arc<InputState>>,
    /// Set before the kill, read by the wait thread when the exit lands. It is what distinguishes
    /// "exited on its own" from "we terminated it" without the wait thread having to be told
    /// twice or the teardown path having to write state it did not observe.
    forced: AtomicBool,
    state: Mutex<SessionState>,
    exited: Condvar,
}

impl Session {
    pub fn info(&self) -> SessionInfo {
        SessionInfo {
            id: self.id,
            pid: self.pid,
            program: self.program.clone(),
            args: self.args.clone(),
            started_unix_ms: self.started_unix_ms,
            state: lock(&self.state).clone(),
            terminal: self.terminal.as_ref().map(|t| t.info()),
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(*lock(&self.state), SessionState::Running)
    }

    /// The terminal side, for PTY-backed sessions. `None` for a 2.3 pipe-exec session.
    pub fn terminal(&self) -> Option<&Arc<dyn Terminal>> {
        self.terminal.as_ref()
    }

    /// Task 2.9b's input-state assembly. `None` exactly for a session with no terminal — see the
    /// field's docs for why an attach failure is not a `None`.
    pub fn input_state(&self) -> Option<&Arc<InputState>> {
        self.input_state.get()
    }

    /// Stop observing this session. Idempotent, and a no-op for a session that never had a
    /// terminal. Called by [`teardown`] and by the failed-create path.
    pub fn stop_input_state(&self) {
        if let Some(monitor) = self.input_state.get() {
            monitor.stop();
        }
    }

    /// Write client-supplied bytes into the session, **after checking it is alive**.
    ///
    /// The liveness check is the whole reason this method exists rather than callers reaching
    /// [`crate::spawn::Terminal::write`] directly. Spike 2.2 §7 G4 measured a write into a dead
    /// session returning `Ok(())` — ConPTY will not tell us, and neither will the writer thread.
    /// A `term_answer` (2.12) that reported success for input nothing will ever read would be a
    /// lie the protocol has no way to correct later.
    ///
    /// The check is against [`SessionState`], which has exactly one writer: the wait thread. It
    /// races the child exiting, as every such check must — what it rules out is the *reported*
    /// success of a write into a session already known to be gone.
    pub fn write_input(&self, bytes: &[u8]) -> std::io::Result<()> {
        if !self.is_running() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                format!(
                    "session {} is not running; ConPTY would have accepted these {} byte(s) \
                     silently (spike 2.2 §7 G4)",
                    self.id,
                    bytes.len()
                ),
            ));
        }
        let Some(terminal) = self.terminal.as_ref() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!("session {} has no terminal to write to", self.id),
            ));
        };
        terminal.write(WriteOrigin::User, bytes)
    }

    /// Resize the session's terminal. Both sides move together or neither does; see
    /// [`crate::spawn::Terminal::resize`].
    pub fn resize(&self, size: protocol::daemon_msg::TermSize) -> std::io::Result<()> {
        let Some(terminal) = self.terminal.as_ref() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!("session {} has no terminal to resize", self.id),
            ));
        };
        terminal.resize(size)
    }

    /// Called once, by the wait thread, when `wait()` returns.
    fn note_exit(&self, code: Option<i32>) {
        let mut state = lock(&self.state);
        *state = if self.forced.load(Ordering::SeqCst) {
            SessionState::Terminated { code }
        } else {
            SessionState::Exited { code }
        };
        drop(state);
        self.exited.notify_all();
    }

    /// Block until this session is no longer running, or `timeout` elapses. Returns whether it
    /// exited. **Never blocks without a deadline**, which is the whole point.
    fn wait_for_exit(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        while matches!(*state, SessionState::Running) {
            let remaining = match deadline.checked_duration_since(Instant::now()) {
                Some(r) if !r.is_zero() => r,
                _ => return false,
            };
            let (next, _) = self
                .exited
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
        true
    }
}

/// Every session the daemon owns, live and exited alike.
///
/// Exited sessions are retained: a client that asks what happened to session 3 after it crashed
/// deserves an answer, and 2.3 has no eviction policy to get wrong yet. Ids are never reused, so
/// a stale id gets `NoSuchSession` rather than someone else's session.
pub struct Registry {
    sessions: Mutex<BTreeMap<SessionId, Arc<Session>>>,
    /// Task 2.10's event bus, shared by every session's monitor.
    ///
    /// **Owned here rather than passed into [`Registry::create`]** so that the many existing
    /// `Registry::new()` call sites keep working unchanged — the alternative was a new parameter on
    /// a constructor used throughout the test suite, which is churn without a benefit. One bus per
    /// registry, and a daemon has one registry.
    events: Arc<EventBus>,
    next_id: AtomicU64,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(BTreeMap::new()),
            events: Arc::new(EventBus::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// Spawn a session and register it, starting its dedicated wait thread.
    pub fn create(
        &self,
        spawner: &dyn SessionSpawner,
        spec: &SpawnSpec,
    ) -> std::io::Result<SessionInfo> {
        let Spawned {
            pid,
            control,
            waiter,
            terminal,
        } = spawner.spawn_deferred(spec)?;
        let id = SessionId(self.next_id.fetch_add(1, Ordering::SeqCst));
        let session = Arc::new(Session {
            id,
            pid,
            program: spec.program.clone(),
            args: spec.args.clone(),
            started_unix_ms: now_unix_ms(),
            control,
            terminal,
            input_state: OnceLock::new(),
            forced: AtomicBool::new(false),
            state: Mutex::new(SessionState::Running),
            exited: Condvar::new(),
        });
        // **Task 2.9b ruling R1: the first live wiring of 2.5's grid and 2.7's scanner.** Nothing
        // on trunk constructed either for a live session; both shipped as libraries. The probe is
        // a `Weak`, so the assembly cannot keep the session alive, and it reads the one piece of
        // state whose only writer is the wait thread below.
        //
        // **This runs BEFORE the session is inserted into the map, and the order is load-bearing.**
        // The other way round — insert, then attach — leaves a window in which a PTY-backed session
        // is reachable through [`Registry::get`] / [`Registry::list`] while `input_state()` still
        // returns `None`, contradicting that field's own invariant. A client that lost that race
        // would read "this session has no terminal to monitor" about a session that has one, and a
        // panic inside `attach` would make that state **permanent** rather than transient. Round-1
        // review finding C7.
        //
        // **What makes it safe to hold a spawned child outside the map for this long**, which is the
        // question the reorder turns on: every session's job object carries
        // `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (`spawn/windows.rs`) and its handle lives inside the
        // `SessionControl` this `Arc<Session>` owns — so if anything here unwinds, dropping these
        // locals closes the last job handle and the OS takes the whole tree, with no help from
        // `drain_all`. That is **measured**, not reasoned: see
        // `dropping_a_spawned_session_before_it_is_registered_leaves_no_process` in
        // `tests/input_state_2_9b.rs`, which reproduces exactly this state against the OS process
        // table. The window it widens already existed — `spawn` returns a live child several
        // statements before any insert could happen — and the property that covers both is the same.
        if let Some(terminal) = session.terminal() {
            let watched = Arc::downgrade(&session);
            let alive: ChildProbe = Box::new(move || {
                // A dropped session record is a session that is definitively gone; the registry
                // retains exited sessions, so in practice only a test reaches that arm.
                watched.upgrade().is_some_and(|s| s.is_running())
            });
            match InputState::attach(terminal, alive, DEFAULT_SCROLLBACK) {
                Ok(monitor) => {
                    let monitor = Arc::new(monitor);
                    // **Task 2.10: attach the event monitor to the assembly's own pump.** It emits
                    // on the same thread turn that applies the causing signal, so there is no timer
                    // and no second subscription between a signal and its event. The monitor is
                    // kept alive by the `InputState` it observes (which holds it as an
                    // `Arc<dyn StateObserver>`), and it holds only a `Weak` back — same shape as
                    // the `ChildProbe` above, and for the same reason.
                    //
                    // A `None` here means an observer was somehow already attached, which cannot
                    // happen for a freshly-built assembly. Ignored rather than asserted: a
                    // `debug_assert!` compiles out of release, and failing a session create over a
                    // monitor is the wrong trade — the session still works, it is just unwatched.
                    let _ = SessionMonitor::attach(id, Arc::clone(&self.events), &monitor);
                    let _ = session.input_state.set(monitor);
                }
                Err(e) => {
                    return Err(self.abandon_create(
                        &session,
                        e,
                        "attaching the input-state monitor",
                    ))
                }
            }
        }

        // Only now is it reachable, and by then the invariant its field documents already holds.
        lock(&self.sessions).insert(id, Arc::clone(&session));

        // Both subscriptions, the monitor observer and registry visibility are now installed.
        // Activate before starting the waiter: an already-exited child must not spend its bounded
        // final drain waiting for a reader whose startup gate has not opened yet.
        if let Some(terminal) = session.terminal() {
            terminal.activate_output();
        }

        // One thread per session, parked in a blocking wait for its whole life. This is the only
        // writer of session state, and the only reason the daemon ever learns a child is gone.
        let watched = Arc::clone(&session);
        spawn_wait_thread(format!("manifoldd-wait-{id}"), move || {
            let code = waiter.wait().ok().flatten();
            watched.note_exit(code);
        })
        // A session whose exit nobody is watching would sit in the registry as Running
        // forever and make every teardown of it hit a deadline. Better to fail the create.
        .map_err(|e| self.abandon_create(&session, e, "starting the wait thread"))?;

        Ok(session.info())
    }

    /// Undo a `create` that cannot be completed, and return the error to report.
    ///
    /// **Extracted because there are now two arms that need exactly this cleanup** — the 2.9b
    /// input-state attach and the wait-thread spawn — and a second copy is how one of them
    /// silently stops doing part of it. The wait-thread arm is the one 2.4 shipped leaking the
    /// pseudoconsole; see
    /// `a_wait_thread_that_cannot_start_releases_the_pseudoconsole_and_leaves_no_process`, which
    /// still covers it through here.
    ///
    /// **The map removal is a no-op on one of the two arms, and that is correct rather than
    /// sloppy.** Since C7 moved the insert after the attach, a failed attach abandons a session that
    /// was never inserted. Removing an absent key is harmless, and the alternative — two cleanup
    /// paths differing by one line — is exactly how one arm quietly stops force-killing.
    fn abandon_create(
        &self,
        session: &Arc<Session>,
        cause: std::io::Error,
        what: &str,
    ) -> std::io::Error {
        let id = session.id;
        // Whatever was already watching this session must stop watching it. Bounded by
        // construction, not by a deadline — see `InputState::stop`.
        //
        // **Not redundant with `InputState`'s `Drop`, and bite row B9 says so honestly: removing
        // this line leaves the whole suite green**, because dropping the last `Arc<Session>` a
        // moment later stops the same threads. Two mechanisms, one end state — the shape
        // `agent-workflow.md` §7 warns about, where the weaker one rots unnoticed. It stays for a
        // reason the tests do not currently reach: `Registry::get` hands out `Arc<Session>` clones
        // to any caller, so a client holding one at the moment a create fails would keep the
        // session record — and with it two live threads and a subscription — alive indefinitely.
        // This call does not depend on being the last owner; `Drop` does.
        session.stop_input_state();
        // Bounded for the same reason as `teardown`'s, and against the same hazard: this path
        // also runs on a live PTY session whose console host may be wedged. Sibling of item
        // C1, swept rather than left as the one unbounded copy.
        let control = Arc::clone(&session.control);
        if run_bounded(FORCE_KILL_DEADLINE, move || control.force_kill()).is_none() {
            eprintln!(
                "manifoldd: session {id} did not accept the force-kill within {FORCE_KILL_DEADLINE:?} while failing to start"
            );
        }
        // `force_kill` takes the processes; **`release` is what takes the OS objects**,
        // and this path used to skip it. Every other resource has an owner that closes
        // it — the pipe handles belong to their I/O threads, the job and the process
        // handle to their wrappers — but the pseudoconsole deliberately has no `Drop`
        // (its close may block, so it must only ever run under a bound), which made the
        // `HPCON` the one kernel object this path silently orphaned.
        //
        // Bounded, because that is the whole reason `ConPty` has no `Drop`: reaching the
        // deadline here leaks the same handle it would have leaked anyway, and does not
        // hang a `session create` that has already failed.
        let control = Arc::clone(&session.control);
        if run_bounded(RELEASE_DEADLINE, move || control.release()).is_none() {
            eprintln!(
                "manifoldd: session {id} did not release within {RELEASE_DEADLINE:?} \
                     while failing to start; a pseudoconsole handle is leaked"
            );
        }
        lock(&self.sessions).remove(&id);
        std::io::Error::new(cause.kind(), format!("{what} for session {id}: {cause}"))
    }

    /// Task 2.10's event bus. Every session's monitor publishes here and every client reads
    /// here, which is what makes one blocking call cover every session a client is watching.
    pub fn events(&self) -> &Arc<EventBus> {
        &self.events
    }

    pub fn get(&self, id: SessionId) -> Option<Arc<Session>> {
        lock(&self.sessions).get(&id).cloned()
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        lock(&self.sessions).values().map(|s| s.info()).collect()
    }

    pub fn counts(&self) -> (usize, usize) {
        let sessions = lock(&self.sessions);
        let total = sessions.len();
        let running = sessions.values().filter(|s| s.is_running()).count();
        (total, running)
    }

    /// Graceful drain: ask every session to end, then make sure none of it is left.
    pub fn drain_all(&self) -> StopOutcome {
        let sessions: Vec<Arc<Session>> = lock(&self.sessions).values().cloned().collect();
        // Sequential, not concurrent. Each teardown is bounded at ≈2.6s (see [`GRACE`]) and the session count in
        // 2.3 is small; doing them in parallel would buy a fraction of a second and cost the
        // ability to say which session was responsible for a slow stop.
        StopOutcome {
            sessions: sessions.iter().map(|s| teardown(s, Some(GRACE))).collect(),
        }
    }
}

/// Start a session's wait thread, through task 2.13's failure seam.
///
/// Extracted from [`Registry::create`] for one reason: a real `thread::Builder::spawn` failure is
/// an out-of-memory condition no test can provoke, so the HPCON-leak fix on that error path
/// shipped in 2.4 as reasoned-not-tested. The arm is now reachable — see
/// `a_wait_thread_that_cannot_start_releases_the_pseudoconsole_and_leaves_no_process`.
///
/// `body` owns the session's [`crate::spawn::ExitWaiter`], and on the injected arm it is dropped
/// exactly as `thread::Builder::spawn` drops a closure it could not run. That is not decoration:
/// dropping the waiter is what closes the child's process handle, so an injection that leaked the
/// closure would hide the very leak the test is looking for.
fn spawn_wait_thread<F>(name: String, body: F) -> std::io::Result<()>
where
    F: FnOnce() + Send + 'static,
{
    #[cfg(feature = "win32-fault-injection")]
    if crate::faults::armed(crate::faults::FaultPoint::WaitThreadSpawn) {
        drop(body);
        return Err(std::io::Error::new(
            std::io::ErrorKind::OutOfMemory,
            "a fault-injection test armed WaitThreadSpawn",
        ));
    }
    thread::Builder::new().name(name).spawn(body).map(|_| ())
}

// The backing store for [`note_step`]. A thread-local needs no synchronization and no exclusivity:
// `teardown` always runs on its caller's thread, so each test's trace is private to it and
// concurrent tests cannot interleave. A doc comment cannot attach to a macro invocation, so the
// explanation lives on `note_step` below.
#[cfg(test)]
thread_local! {
    static STEP_TRACE: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// **Test-only observation point: which teardown step was INITIATED, and in what order.**
///
/// Every teardown step below runs its body on a [`run_bounded`] helper thread, so the only thing a
/// test double can observe is when that body *executed* — and when a step reaches its deadline, the
/// next step is initiated while the previous one's helper is still parked. Arrival order then stops
/// matching call order. That was measured, not assumed: under a `force_kill` starved past
/// [`FORCE_KILL_DEADLINE`], both the event channel **and** an invocation log recorded synchronously
/// inside the double reported `["request_stop", "release", "force_kill"]`, identically inverted,
/// while this trace reported the true `["request_stop", "force_kill", "release"]`.
///
/// So call order is observable in exactly one place: teardown's own thread, at the moment each step
/// is handed to `run_bounded`. That is what this records. It exists for the same reason
/// [`spawn_wait_thread`] does — a property that matters cannot otherwise be observed at all — and it
/// is the narrower of the two, being `cfg(test)` rather than a feature.
///
/// **It records initiation, not completion, and that is the point** — a step that was initiated and
/// then starved is exactly the case the channel cannot describe. Presence and completion are still
/// asserted from the event channel; this answers only "in what order did teardown ask?".
#[cfg(test)]
fn note_step(step: &'static str) {
    STEP_TRACE.with(|t| t.borrow_mut().push(step));
}

/// Compiled out of the shipping daemon entirely: no thread-local, no branch, no call.
#[cfg(not(test))]
#[inline(always)]
fn note_step(_step: &'static str) {}

#[cfg(test)]
fn take_step_trace() -> Vec<&'static str> {
    STEP_TRACE.with(|t| std::mem::take(&mut *t.borrow_mut()))
}

/// Tear one session down. `grace` is `None` for `kill`, which is force-only by definition.
///
/// The shape is: give it a chance (if asked to), take the tree regardless, release bounded.
///
/// **The job is terminated even when the child exited on its own**, and that is the load-bearing
/// line. A child exiting politely says nothing about its descendants — spike 2.2 §1's orphan was
/// a *console host* whose parent was already gone. "The process we spawned is gone" and "nothing
/// we spawned is left" are different claims, and only the second one is the acceptance.
pub fn teardown(session: &Arc<Session>, grace: Option<Duration>) -> Teardown {
    let t0 = Instant::now();

    // **First, and inside the measured elapsed time.** Task 2.9b's assembly holds two threads and
    // a subscription to a session that is about to stop existing; a verdict computed from a
    // session mid-teardown would be a verdict about a state nobody can act on. Bounded by
    // construction at one poll, not by a deadline — see `InputState::stop` — and counted in
    // `elapsed_ms` rather than hidden, which is why the budget figures on [`GRACE`] moved.
    session.stop_input_state();

    let mut outcome = if !session.is_running() {
        TeardownOutcome::AlreadyExited
    } else if let Some(grace) = grace {
        // **Bounded, like `release` below, and for the same reason one level earlier.**
        //
        // `request_stop` reaches into the session's own machinery, and in 2.4 that machinery has
        // locks and channels a wedged child can park a thread in. An unbounded call here is the
        // worst place in the whole state machine to have one: everything that rescues a stuck
        // session — `force_kill`, the job kill, the release bound — lives *after* it, so a
        // `request_stop` that never returns makes all of it unreachable and hangs `stop` and
        // `drain_all` outright. That exact chain was reproduced through `Bridge::write` holding a
        // mutex across a blocking send.
        //
        // The bridge has been fixed so nothing on this path can block. This bound stays anyway:
        // it is the difference between "this specific hang is fixed" and "a hang here cannot
        // take the daemon down", and only the second one survives the next change to the write
        // path. Ignoring the result is deliberate — a session that would not even take the
        // request is exactly the wedged case the force step below exists for.
        let control = Arc::clone(&session.control);
        note_step("request_stop");
        if run_bounded(STOP_REQUEST_DEADLINE, move || control.request_stop()).is_none() {
            eprintln!(
                "manifoldd: session {} did not accept the stop request within {STOP_REQUEST_DEADLINE:?}; \
                 forcing",
                session.id
            );
        }
        if session.wait_for_exit(grace) {
            TeardownOutcome::Graceful
        } else {
            TeardownOutcome::Forced // provisional; confirmed or downgraded below
        }
    } else {
        TeardownOutcome::Forced
    };

    let needs_confirmation = matches!(outcome, TeardownOutcome::Forced);
    if needs_confirmation {
        session.forced.store(true, Ordering::SeqCst);
    }
    // **Bounded — see [`FORCE_KILL_DEADLINE`].** The result is ignored for the same reason
    // `request_stop`'s is: a session whose kill will not even return is precisely the wedged case
    // the steps below exist for, and the honest report of it is the `Abandoned` outcome
    // `FORCE_DEADLINE` produces, not an error returned from here.
    let control = Arc::clone(&session.control);
    note_step("force_kill");
    if run_bounded(FORCE_KILL_DEADLINE, move || control.force_kill()).is_none() {
        eprintln!(
            "manifoldd: session {} did not accept the force-kill within {FORCE_KILL_DEADLINE:?}; continuing to the exit wait",
            session.id
        );
    }
    if needs_confirmation && !session.wait_for_exit(FORCE_DEADLINE) {
        // The OS took the kill and the process is still not reaped. Say so; do not keep waiting.
        outcome = TeardownOutcome::Abandoned;
    }

    let control = Arc::clone(&session.control);
    note_step("release");
    let released = run_bounded(RELEASE_DEADLINE, move || control.release()).is_some();

    Teardown {
        id: session.id,
        pid: session.pid,
        outcome,
        release_timed_out: !released,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::mpsc;

    /// A spawner with no processes behind it, so the state machine can be tested against a
    /// session that behaves however the test needs — including one that never exits, which is
    /// awkward to arrange with a real child and is the case the deadlines exist for.
    struct FakeSpawner {
        /// Whether the fake session honours `request_stop`.
        obeys_stop: bool,
        /// Whether the fake session honours `force_kill`.
        obeys_kill: bool,
        /// Whether `release` returns at all.
        release_returns: bool,
        /// Whether `request_stop` returns at all. The 2.4 shape: `request_stop` reaches into the
        /// session's bridge, which has locks a wedged child can park a thread in.
        stop_returns: bool,
        /// Whether `force_kill` returns at all. The 2.13 shape: a job-handle operation stalling
        /// behind a wedged console host, which is the state `force_kill` exists to end.
        kill_returns: bool,
        events: mpsc::Sender<&'static str>,
    }

    struct FakeControl {
        exit: Mutex<Option<mpsc::Sender<()>>>,
        obeys_stop: bool,
        obeys_kill: bool,
        release_returns: bool,
        stop_returns: bool,
        kill_returns: bool,
        events: mpsc::Sender<&'static str>,
    }

    impl SessionControl for FakeControl {
        fn request_stop(&self) -> io::Result<()> {
            let _ = self.events.send("request_stop");
            if !self.stop_returns {
                // The shape a blocked bridge lock produces, on purpose.
                thread::sleep(Duration::from_secs(30));
            }
            if self.obeys_stop {
                lock(&self.exit).take();
            }
            Ok(())
        }
        fn force_kill(&self) -> io::Result<()> {
            let _ = self.events.send("force_kill");
            if !self.kill_returns {
                // The shape a job-handle operation takes behind a wedged console host, on purpose.
                thread::sleep(Duration::from_secs(30));
            }
            if self.obeys_kill {
                lock(&self.exit).take();
            }
            Ok(())
        }
        fn release(&self) {
            let _ = self.events.send("release");
            if !self.release_returns {
                // The `ClosePseudoConsole` shape, on purpose.
                thread::sleep(Duration::from_secs(30));
            }
        }
    }

    struct FakeWaiter(mpsc::Receiver<()>);

    impl crate::spawn::ExitWaiter for FakeWaiter {
        fn wait(self: Box<Self>) -> io::Result<Option<i32>> {
            // Returns when the sender is dropped, which is how the fake "exits".
            let _ = self.0.recv();
            Ok(Some(0))
        }
    }

    impl SessionSpawner for FakeSpawner {
        fn spawn(&self, _spec: &SpawnSpec) -> io::Result<Spawned> {
            let (tx, rx) = mpsc::channel();
            Ok(Spawned {
                pid: 4242,
                control: Arc::new(FakeControl {
                    exit: Mutex::new(Some(tx)),
                    obeys_stop: self.obeys_stop,
                    obeys_kill: self.obeys_kill,
                    release_returns: self.release_returns,
                    stop_returns: self.stop_returns,
                    kill_returns: self.kill_returns,
                    events: self.events.clone(),
                }),
                waiter: Box::new(FakeWaiter(rx)),
                terminal: None,
            })
        }
    }

    fn spec() -> SpawnSpec {
        SpawnSpec {
            program: "fake".into(),
            args: vec![],
            cwd: None,
            size: protocol::daemon_msg::TermSize::default(),
        }
    }

    fn registry_with(
        obeys_stop: bool,
        obeys_kill: bool,
        release_returns: bool,
    ) -> (Registry, Arc<Session>, mpsc::Receiver<&'static str>) {
        let (tx, rx) = mpsc::channel();
        let spawner = FakeSpawner {
            obeys_stop,
            obeys_kill,
            release_returns,
            stop_returns: true,
            kill_returns: true,
            events: tx,
        };
        let registry = Registry::new();
        let info = registry.create(&spawner, &spec()).unwrap();
        let session = registry.get(info.id).unwrap();
        (registry, session, rx)
    }

    /// How long to wait for a teardown event that may still be in flight.
    ///
    /// Deliberately larger than every deadline in this file, because it is not measuring anything —
    /// it is the point at which "not yet" becomes "never", and the only cost of it being generous
    /// is how long a genuinely broken build takes to say so.
    const EVENT_WAIT: Duration = Duration::from_secs(5);

    /// Collect teardown events until `done` is satisfied, or until [`EVENT_WAIT`] elapses.
    ///
    /// **Why this exists, and why a non-blocking `try_iter` was wrong.** Every teardown step runs
    /// on a [`run_bounded`] helper thread and sends its event from that thread. When the step
    /// returns inside its deadline, `run_bounded`'s own `recv` orders that send before `teardown`
    /// returns, so draining afterwards sees it — but when the deadline is *reached*, no such edge
    /// exists: the event lands whenever the helper is finally scheduled, which can be after the
    /// assertion has already run. `try_iter` then reads "absent from what I drained" as "never
    /// happened", which is `agent-workflow.md` §7's shape exactly, and it is why the already-exited
    /// teardown test failed only under load — only a loaded machine takes longer than
    /// [`FORCE_KILL_DEADLINE`] to schedule a `thread::spawn`.
    ///
    /// Blocking with a deliberate bound reads that silence as "not yet" instead, and still fails —
    /// loudly, reporting everything it did see — if the mechanism genuinely never ran. It is not a
    /// larger sleep: it returns the instant the awaited event arrives, and
    /// `an_event_that_lands_after_teardown_returns_is_still_the_mechanism_running` pins that
    /// difference deterministically.
    ///
    /// A `Disconnected` receiver ends the wait immediately: every sender is gone, so no further
    /// event can ever arrive and there is nothing left to be patient about.
    fn events_until(
        rx: &mpsc::Receiver<&'static str>,
        done: impl Fn(&[&'static str]) -> bool,
    ) -> Vec<&'static str> {
        let deadline = Instant::now() + EVENT_WAIT;
        let mut seen: Vec<&'static str> = Vec::new();
        while !done(&seen) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(left) {
                Ok(event) => seen.push(event),
                Err(_) => break,
            }
        }
        seen
    }

    #[test]
    fn a_cooperative_session_tears_down_gracefully_and_is_still_force_killed() {
        let (_r, session, events) = registry_with(true, true, true);
        let _ = take_step_trace();
        let t = teardown(&session, Some(GRACE));
        assert_eq!(t.outcome, TeardownOutcome::Graceful);
        assert!(!t.release_timed_out);
        // The force step runs even on the graceful path: the child exiting says nothing about
        // its descendants, and the acceptance is about the tree.
        //
        // **Two instruments, because the claim has two halves.** Which steps were *reached* is a
        // fact about the steps' bodies, so it is read from the event channel — bound-waited, so the
        // prefix is proven complete rather than whatever had arrived. In what *order* teardown asked
        // is a fact about teardown's own thread, so it is read from [`take_step_trace`]; channel
        // arrival order is not that, and asserting it here is what made this test load-flaky.
        //
        // The trace also carries the "and nothing else" half more strongly than the old exact-vector
        // assertion did: a fourth step would appear as a fourth initiation even if its event had not
        // arrived yet.
        let seen = events_until(&events, |s| s.len() >= 3);
        let mut reached = seen.clone();
        reached.sort_unstable();
        assert_eq!(
            reached,
            vec!["force_kill", "release", "request_stop"],
            "every step must be reached exactly once, arrival order aside: {seen:?}"
        );
        assert_eq!(
            take_step_trace(),
            vec!["request_stop", "force_kill", "release"],
            "teardown must initiate the steps in this order, and initiate no others"
        );
    }

    #[test]
    fn a_session_that_ignores_the_stop_request_is_forced() {
        let (_r, session, _events) = registry_with(false, true, true);
        let t = teardown(&session, Some(Duration::from_millis(80)));
        assert_eq!(t.outcome, TeardownOutcome::Forced);
        assert!(!session.is_running());
        assert!(matches!(
            session.info().state,
            SessionState::Terminated { .. }
        ));
    }

    #[test]
    fn a_session_that_ignores_even_the_kill_is_abandoned_not_waited_out() {
        let (_r, session, _events) = registry_with(false, false, true);
        let t0 = Instant::now();
        let t = teardown(&session, Some(Duration::from_millis(80)));
        assert_eq!(t.outcome, TeardownOutcome::Abandoned);
        // The point is the bound, not the verdict: an unbounded implementation hangs here.
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "teardown did not honour its deadlines"
        );
    }

    #[test]
    fn a_release_that_never_returns_does_not_hang_teardown() {
        let (_r, session, _events) = registry_with(true, true, false);
        let t0 = Instant::now();
        let t = teardown(&session, Some(GRACE));
        assert_eq!(
            t.outcome,
            TeardownOutcome::Graceful,
            "the session itself did exit"
        );
        assert!(
            t.release_timed_out,
            "the blocked release must be reported, not swallowed"
        );
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "release was not bounded"
        );
    }

    #[test]
    fn force_kill_runs_before_release_on_every_path_because_a_live_console_stalls_release() {
        // **This ordering is load-bearing and the reason is not visible from `teardown`'s code.**
        //
        // Task 2.4 measured it on real ConPTY: while a wedged console host is still alive,
        // several teardown primitives stop returning — `ClosePseudoConsole` itself, closing the
        // output pipe under a pending read, and even closing the job handle while a close is in
        // flight. All of them return once the host is gone. `force_kill` is what makes it gone.
        // Flip these two and the daemon does not fail here; it acquires a non-deterministic stall
        // that only a wedged console host can produce and that no fast test can catch.
        //
        // So the ordering is pinned here, cheaply, against a fake. A test that reproduces the
        // *stall* still has to leave a wedged console host alive to measure anything, and in that
        // state its own cleanup stalls too: one was written during 2.4, hung the suite twice and
        // leaked a `cmd.exe` and a `conhost.exe` once, and was withdrawn.
        //
        // **What task 2.13 added is the other half, and it is not this one.** This pin covers the
        // order of `force_kill` and `release` *in teardown*, against a fake, on both paths. The
        // order of the steps *inside* `release` — which cannot be checked here, because a fake
        // control has no tree to reap — is asserted against a real wedged ConPTY session by
        // `spawn/pty/windows.rs`'s `release_reaches_closepseudoconsole_only_after_the_tree_is_dead`,
        // which is bounded and reaps what it spawns. Neither test covers the other's ordering.
        for (label, grace) in [("stop", Some(GRACE)), ("kill", None)] {
            let (_r, session, events) = registry_with(true, true, true);
            let _ = take_step_trace(); // the previous arm's teardown ran on this same thread
            teardown(&session, grace);
            // Presence from the channel, bound-waited; ordering from the initiation trace. Reading
            // this ordering off channel arrivals is wrong in the one state that matters most here:
            // when `force_kill` reaches its deadline, `release` is initiated and sends while the
            // kill's helper is still parked, so the arrivals invert while the calls did not.
            let seen = events_until(&events, |s| {
                s.contains(&"force_kill") && s.contains(&"release")
            });
            assert!(
                seen.contains(&"force_kill") && seen.contains(&"release"),
                "{label}: a step was never reached at all: {seen:?}"
            );
            let trace = take_step_trace();
            let kill = trace.iter().position(|e| *e == "force_kill");
            let release = trace.iter().position(|e| *e == "release");
            assert!(
                matches!((kill, release), (Some(k), Some(r)) if k < r),
                "{label}: force_kill must be initiated before release, got {trace:?}"
            );
        }
    }

    #[test]
    fn a_request_stop_that_never_returns_does_not_strand_the_session() {
        // **The defense-in-depth half of the 2.4 teardown-deadlock fix.**
        //
        // `request_stop` is the first thing teardown calls, and everything that rescues a stuck
        // session lives after it: `force_kill`, the job kill, the release bound. An unbounded
        // call here therefore does not degrade teardown, it deletes it — `stop` hangs the
        // client's thread and `drain_all` hangs daemon shutdown. That was a real chain in 2.4,
        // through `Bridge::write` holding a mutex across a blocking send.
        //
        // The bridge no longer blocks there, so this test does not reproduce that bug; it pins
        // the property that made the bug fatal rather than merely bad. A future change to the
        // write path cannot resurrect the hang without failing here.
        let (tx, rx) = mpsc::channel();
        let spawner = FakeSpawner {
            obeys_stop: false,
            obeys_kill: true,
            release_returns: true,
            stop_returns: false,
            kill_returns: true,
            events: tx,
        };
        let registry = Registry::new();
        let info = registry.create(&spawner, &spec()).unwrap();
        let session = registry.get(info.id).unwrap();

        let t0 = Instant::now();
        let t = teardown(&session, Some(Duration::from_millis(80)));
        let elapsed = t0.elapsed();

        assert!(
            elapsed < Duration::from_secs(5),
            "teardown did not bound a request_stop that never returns: {elapsed:?}"
        );
        assert_eq!(t.outcome, TeardownOutcome::Forced, "the force step must still have run");
        assert!(!session.is_running(), "the session was left running");
        // Third instance of the same defect, and the sweep that found it was a *measurement*: under
        // 28 CPU burners on 14 cores at `--test-threads=256` this assertion failed with
        // `["request_stop", "force_kill"]` — `release` had not landed yet. Presence-only, so
        // bounded-blocking is a pure fix here and weakens no claim.
        let seen = events_until(&rx, |s| {
            s.contains(&"force_kill") && s.contains(&"release")
        });
        assert!(
            seen.contains(&"force_kill") && seen.contains(&"release"),
            "the steps after request_stop were never reached: {seen:?}"
        );
    }

    /// **Item C1: a `force_kill` that never returns must not strand the session either.**
    ///
    /// Before 2.13 this was the one step in `teardown` with no bound. Everything that rescues a
    /// wedged session lives after it, so an unbounded call there would not degrade teardown — it
    /// would delete it, exactly as the unbounded `request_stop` did in 2.4.
    ///
    /// **Asserted on BOTH mechanisms, not on the end state.** `stop` and `kill` reach `force_kill`
    /// by different routes — one through the grace window, one straight past it — and a bound
    /// placed so only one of them benefited would look identical to a test that checked "the
    /// session ended". So each route is run, each is bounded, and each has its `TeardownOutcome`
    /// asserted: `Abandoned`, because a kill that never returns is a kill whose exit never lands,
    /// and reporting that rather than waiting it out is the whole design.
    #[test]
    fn a_force_kill_that_never_returns_does_not_strand_the_session_on_either_path() {
        for (label, grace) in [("stop", Some(Duration::from_millis(80))), ("kill", None)] {
            let (tx, rx) = mpsc::channel();
            let spawner = FakeSpawner {
                obeys_stop: false,
                obeys_kill: false,
                release_returns: true,
                stop_returns: true,
                kill_returns: false,
                events: tx,
            };
            let registry = Registry::new();
            let info = registry.create(&spawner, &spec()).unwrap();
            let session = registry.get(info.id).unwrap();

            let t0 = Instant::now();
            let t = teardown(&session, grace);
            let elapsed = t0.elapsed();

            assert!(
                elapsed < Duration::from_secs(5),
                "{label}: teardown did not bound a force_kill that never returns: {elapsed:?}"
            );
            assert_eq!(
                t.outcome,
                TeardownOutcome::Abandoned,
                "{label}: a kill that never returned must be reported, not smoothed over"
            );
            // **A stronger instance of the same defect than the already-exited test's**, found by
            // §7's "is that a one-off or a pattern?" sweep. Here `kill_returns: false` makes
            // `run_bounded(force_kill)` reach its deadline on *every* run, so this assertion never
            // had a happens-before edge to rely on — it passed only because the helper thread
            // usually reaches its send within 250ms. Bounded-blocking gives it a real one.
            let seen = events_until(&rx, |s| {
                s.contains(&"force_kill") && s.contains(&"release")
            });
            assert!(
                seen.contains(&"force_kill"),
                "{label}: the kill was never attempted: {seen:?}"
            );
            assert!(
                seen.contains(&"release"),
                "{label}: the step after the stalled kill was never reached: {seen:?}"
            );
        }
    }

    /// The other half of the same change, and why it is a pair: bounding a step is the classic way
    /// to accidentally convert every outcome into the pessimistic one, and "no orphan" would not
    /// notice. `Graceful` and `Forced` must still be told apart after item C1.
    #[test]
    fn bounding_the_force_kill_did_not_flatten_the_graceful_forced_distinction() {
        let (_r, cooperative, _e) = registry_with(true, true, true);
        assert_eq!(
            teardown(&cooperative, Some(GRACE)).outcome,
            TeardownOutcome::Graceful,
            "a cooperative session must still be reported as Graceful"
        );
        let (_r, stubborn, _e) = registry_with(false, true, true);
        assert_eq!(
            teardown(&stubborn, Some(Duration::from_millis(80))).outcome,
            TeardownOutcome::Forced,
            "a session that ignores the request must still be reported as Forced"
        );
    }

    #[test]
    fn kill_skips_the_grace_window_entirely() {
        let (_r, session, events) = registry_with(true, true, true);
        let _ = take_step_trace();
        teardown(&session, None);
        // **The claim is a NEGATIVE — `request_stop` was never asked for — and a negative is only
        // meaningful over a window proven complete.** An empty drain proves nothing: it is what a
        // kill-that-skipped-grace and a teardown-nobody-has-scheduled-yet both look like. So wait
        // for the positive first (both remaining steps observed), and only then assert what is
        // absent — from the initiation trace, since "was never asked for" is a statement about
        // teardown's calls and not about which events happened to have arrived.
        let seen = events_until(&events, |s| {
            s.contains(&"force_kill") && s.contains(&"release")
        });
        assert!(
            seen.contains(&"force_kill") && seen.contains(&"release"),
            "kill must still take the tree and then release: {seen:?}"
        );
        assert_eq!(
            take_step_trace(),
            vec!["force_kill", "release"],
            "kill must not ask nicely first, proven over the window in which force_kill and \
             release were both observed to run: {seen:?}"
        );
    }

    #[test]
    fn tearing_down_an_already_exited_session_still_reaps_the_tree() {
        let (_r, session, events) = registry_with(true, true, true);
        session.control.request_stop().unwrap(); // let it exit on its own
        assert!(session.wait_for_exit(Duration::from_secs(5)));
        let _ = events.try_iter().count();

        let t = teardown(&session, Some(GRACE));
        assert_eq!(t.outcome, TeardownOutcome::AlreadyExited);
        // Bounded-blocking, not `try_iter`: on this path `force_kill` runs under
        // `FORCE_KILL_DEADLINE`, and a machine loaded enough to miss that deadline delivers the
        // event *after* this line would have drained. See [`events_until`].
        let seen = events_until(&events, |s| s.contains(&"force_kill"));
        assert!(
            seen.contains(&"force_kill"),
            "descendants still need reaping: {seen:?}"
        );
    }

    /// A control whose `force_kill` event does not reach the channel until after
    /// [`FORCE_KILL_DEADLINE`] has passed — that is, until after `teardown` has already returned.
    ///
    /// **This is the load flake in `tearing_down_an_already_exited_session_still_reaps_the_tree`,
    /// made deterministic.** That test drained a non-blocking `try_iter` and concluded "the kill
    /// never happened" from "the kill has not arrived yet"; it failed only under load, because only
    /// a loaded machine takes longer than 250ms to schedule [`run_bounded`]'s helper thread.
    /// Sleeping before the send reproduces that machine's *observable* — a `None` from
    /// `run_bounded` and an event that lands later — with no load required, which is what makes the
    /// fix bite-checkable at all: with the drain reverted to `try_iter` the test below fails every
    /// run instead of occasionally.
    ///
    /// It is a separate fake rather than another flag on [`FakeSpawner`] on purpose: this is the
    /// only test that wants a late send, and threading a sixth field through six construction sites
    /// would put churn in every other test to serve one.
    struct LateKillControl {
        exit: Mutex<Option<mpsc::Sender<()>>>,
        events: mpsc::Sender<&'static str>,
    }

    impl SessionControl for LateKillControl {
        fn request_stop(&self) -> io::Result<()> {
            let _ = self.events.send("request_stop");
            lock(&self.exit).take();
            Ok(())
        }
        fn force_kill(&self) -> io::Result<()> {
            // Late, not absent. The margin is deliberate rather than tuned: it only has to put the
            // send on the far side of the deadline `run_bounded` is waiting on.
            thread::sleep(FORCE_KILL_DEADLINE + Duration::from_millis(150));
            let _ = self.events.send("force_kill");
            Ok(())
        }
        fn release(&self) {
            let _ = self.events.send("release");
        }
    }

    struct LateKillSpawner {
        events: mpsc::Sender<&'static str>,
    }

    impl SessionSpawner for LateKillSpawner {
        fn spawn(&self, _spec: &SpawnSpec) -> io::Result<Spawned> {
            let (tx, rx) = mpsc::channel();
            Ok(Spawned {
                pid: 4242,
                control: Arc::new(LateKillControl {
                    exit: Mutex::new(Some(tx)),
                    events: self.events.clone(),
                }),
                waiter: Box::new(FakeWaiter(rx)),
                terminal: None,
            })
        }
    }

    /// **The guard on the fix, and it asserts the mechanism rather than the end state.**
    ///
    /// A kill that ran late and a kill that never ran leave the same `AlreadyExited` outcome and the
    /// same empty channel at the moment `teardown` returns — §7's "two mechanisms, one end state".
    /// So this waits for the event and asserts `force_kill` was observed. It is not a longer sleep:
    /// it returns as soon as the event lands, and it still fails if nothing ever arrives.
    ///
    /// The order it observes is `release` first: once `run_bounded(force_kill)` reaches its
    /// deadline, `release` is called and sends while the kill's helper is still parked. That is why
    /// the assertion is on presence and not on position — the channel's arrival order stops
    /// matching `teardown`'s call order the moment a bounded step times out.
    #[test]
    fn an_event_that_lands_after_teardown_returns_is_still_the_mechanism_running() {
        let (tx, events) = mpsc::channel();
        let registry = Registry::new();
        let info = registry
            .create(&LateKillSpawner { events: tx }, &spec())
            .unwrap();
        let session = registry.get(info.id).unwrap();
        session.control.request_stop().unwrap(); // let it exit on its own
        assert!(session.wait_for_exit(Duration::from_secs(5)));
        let _ = events.try_iter().count();

        let t = teardown(&session, Some(GRACE));
        assert_eq!(t.outcome, TeardownOutcome::AlreadyExited);
        let seen = events_until(&events, |s| s.contains(&"force_kill"));
        assert!(
            seen.contains(&"force_kill"),
            "the kill landed late, which is not the same as never: {seen:?}"
        );
    }

    #[test]
    fn state_records_a_self_exit_differently_from_a_termination() {
        let (_r, session, _e) = registry_with(true, true, true);
        session.control.request_stop().unwrap();
        assert!(session.wait_for_exit(Duration::from_secs(5)));
        assert!(
            matches!(session.info().state, SessionState::Exited { .. }),
            "a session that ended on its own must not be reported as terminated by us"
        );
    }

    #[test]
    fn ids_are_never_reused_and_exited_sessions_are_retained() {
        let (tx, _rx) = mpsc::channel();
        let spawner = FakeSpawner {
            obeys_stop: true,
            obeys_kill: true,
            release_returns: true,
            stop_returns: true,
            kill_returns: true,
            events: tx,
        };
        let registry = Registry::new();
        let a = registry.create(&spawner, &spec()).unwrap();
        let b = registry.create(&spawner, &spec()).unwrap();
        assert_ne!(a.id, b.id);
        teardown(&registry.get(a.id).unwrap(), None);
        assert_eq!(
            registry.list().len(),
            2,
            "an exited session is still a session"
        );
        let c = registry.create(&spawner, &spec()).unwrap();
        assert!(
            c.id > b.id,
            "ids must be monotonic so a stale id cannot hit a live session"
        );
        let (total, running) = registry.counts();
        assert_eq!((total, running), (3, 2));
    }

    /// **The HPCON path: a session whose wait thread cannot start.**
    ///
    /// 2.4 found this arm leaking the pseudoconsole — every other resource has an owner that
    /// closes it, but `ConPty` deliberately has no `Drop`, so the `HPCON` was the one kernel
    /// object this path orphaned. The fix (a bounded `release` before the error is returned)
    /// shipped as reasoned-not-tested because `thread::Builder::spawn` cannot be made to fail.
    /// Task 2.13's seam makes it fail, against a **real ConPTY session** rather than a fake.
    #[cfg(all(windows, feature = "win32-fault-injection"))]
    #[test]
    fn a_wait_thread_that_cannot_start_releases_the_pseudoconsole_and_leaves_no_process() {
        use crate::faults::{self, FaultPoint};
        use crate::spawn::pty::{process_alive, wait_until_dead, ConPtyHost, PtySpawner};

        let _seam = faults::exclusive();
        let (spawner, _pinned) = PtySpawner::new(ConPtyHost::System).expect("pinning");
        let pty_spec = SpawnSpec {
            program: "cmd.exe".into(),
            args: vec![],
            cwd: None,
            size: protocol::daemon_msg::TermSize::new(24, 80),
        };

        // The positive control, and it is a separate session on purpose: it establishes that this
        // spawner really does produce a live child and a live console host, so that finding them
        // dead after the armed run means something. Without it, a spawner that quietly produced
        // nothing would pass every assertion below.
        let registry = Registry::new();
        let control_info = registry.create(&spawner, &pty_spec).expect("the control session");
        let control_host = control_info
            .terminal
            .as_ref()
            .and_then(|t| t.console_host_pid)
            .expect("the control session identified no console host");
        assert!(process_alive(control_info.pid), "the control child is not running");
        assert!(process_alive(control_host), "the control console host is not running");
        teardown(&registry.get(control_info.id).unwrap(), None);

        // Now the armed run. **The mark matters**: the control session's own teardown wrote
        // `conpty:close-returned` into this same log, and reading the log from the start would
        // let that line answer the assertion below. The first bite-check of this test passed
        // with the fix reverted for exactly that reason.
        let mark = faults::mark();
        faults::arm(FaultPoint::WaitThreadSpawn);
        let before = registry.list().len();
        let err = registry
            .create(&spawner, &pty_spec)
            .expect_err("the armed create succeeded");

        assert!(faults::fired(FaultPoint::WaitThreadSpawn), "the point never fired");
        assert!(
            err.to_string().contains("starting the wait thread"),
            "the error does not name what failed: {err}"
        );
        assert_eq!(
            registry.list().len(),
            before,
            "a session that never started being watched was left in the registry"
        );

        let log = faults::log_since(mark);
        let spawned = log
            .iter()
            .rev()
            .find(|l| l.starts_with("spawned:pid="))
            .unwrap_or_else(|| panic!("the armed session was never spawned: {log:?}"));
        let pid: u32 = spawned["spawned:pid=".len()..]
            .split(' ')
            .next()
            .and_then(|d| d.parse().ok())
            .expect("a pid");
        let host: u32 = spawned
            .split("host=Some(")
            .nth(1)
            .and_then(|r| r.split(')').next())
            .and_then(|d| d.parse().ok())
            .expect("this path asserts nothing if no console host was identified");

        // The HPCON itself: the bounded release ran and `ClosePseudoConsole` returned. This is the
        // assertion the 2.4 leak would fail — the arm used to return without releasing at all.
        assert!(
            log.iter().any(|l| l == "conpty:close-returned"),
            "the pseudoconsole was never closed on the failed-create path: {log:?}"
        );
        assert!(
            wait_until_dead(pid, Duration::from_secs(5)),
            "child {pid} outlived a create that failed"
        );
        assert!(
            wait_until_dead(host, Duration::from_secs(5)),
            "console host {host} outlived a create that failed"
        );
    }

    #[test]
    fn drain_reports_every_session() {
        let (tx, _rx) = mpsc::channel();
        let spawner = FakeSpawner {
            obeys_stop: true,
            obeys_kill: true,
            release_returns: true,
            stop_returns: true,
            kill_returns: true,
            events: tx,
        };
        let registry = Registry::new();
        registry.create(&spawner, &spec()).unwrap();
        registry.create(&spawner, &spec()).unwrap();
        let outcome = registry.drain_all();
        assert_eq!(outcome.sessions.len(), 2);
        assert!(outcome
            .sessions
            .iter()
            .all(|t| t.outcome == TeardownOutcome::Graceful));
        assert_eq!(registry.counts().1, 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn startup_activation_follows_registry_and_monitor_attachment() {
        use crate::spawn::pty::{ConPtyHost, EventStream, OutputTap, PtySpawner};
        use crate::spawn::{Terminal, WriteOrigin};
        use protocol::daemon_msg::{MonitorEventKind, TermSize, TerminalInfo};
        use std::sync::Weak;

        struct CheckedTerminal {
            terminal: Arc<dyn Terminal>,
            registry: Weak<Registry>,
            ready: Arc<AtomicBool>,
        }
        impl Terminal for CheckedTerminal {
            fn resize(&self, size: TermSize) -> io::Result<()> {
                self.terminal.resize(size)
            }
            fn info(&self) -> TerminalInfo {
                self.terminal.info()
            }
            fn write(&self, origin: WriteOrigin, bytes: &[u8]) -> io::Result<()> {
                self.terminal.write(origin, bytes)
            }
            fn output(&self) -> &OutputTap {
                self.terminal.output()
            }
            fn subscribe(&self) -> EventStream {
                self.terminal.subscribe()
            }
            fn activate_output(&self) {
                let registry = self.registry.upgrade().unwrap();
                let sessions = lock(&registry.sessions);
                let ready = sessions
                    .values()
                    .next()
                    .and_then(|session| session.input_state())
                    .is_some_and(|input| input.observer_attached());
                self.ready.store(ready, Ordering::SeqCst);
                drop(sessions);
                self.terminal.activate_output();
            }
        }
        struct CheckedSpawner {
            spawner: PtySpawner,
            registry: Weak<Registry>,
            ready: Arc<AtomicBool>,
        }
        impl SessionSpawner for CheckedSpawner {
            fn spawn(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
                self.spawner.spawn(spec)
            }
            fn spawn_deferred(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
                let mut spawned = self.spawner.spawn_deferred(spec)?;
                spawned.terminal = Some(Arc::new(CheckedTerminal {
                    terminal: spawned.terminal.take().unwrap(),
                    registry: self.registry.clone(),
                    ready: Arc::clone(&self.ready),
                }));
                Ok(spawned)
            }
        }
        let directory = std::env::temp_dir().join(format!("mac-activation-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let registry = Arc::new(Registry::new());
        let ready = Arc::new(AtomicBool::new(false));
        let spawner = CheckedSpawner {
            spawner: PtySpawner::new(ConPtyHost::System).unwrap().0,
            registry: Arc::downgrade(&registry),
            ready: Arc::clone(&ready),
        };
        let spec = SpawnSpec {
            program: "/usr/bin/env".into(),
            args: vec![
                format!("ZDOTDIR={}", directory.display()),
                format!("HISTFILE={}/history", directory.display()),
                format!("MANIFOLD_HOME={}/store", directory.display()),
                "/bin/zsh".into(),
                "-f".into(),
                "-c".into(),
                "printf '\\033]133;A\\007FIRST> \\033]133;B\\007'; read -r answer".into(),
            ],
            cwd: Some(directory.clone()),
            size: TermSize::new(24, 80),
        };
        let info = registry.create(&spawner, &spec).unwrap();
        let session = registry.get(info.id).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while session.input_state().unwrap().observed().output_bytes == 0
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(2));
        }
        let observed = session.input_state().unwrap().observed().output_bytes;
        while !registry.events().get_events(0, 0).events.iter().any(|e|
            matches!(e.kind, MonitorEventKind::Changed { since: 0, region_bytes, .. } if region_bytes == observed))
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(2));
        }
        let events = registry.events().get_events(0, 0).events;
        teardown(&session, Some(Duration::from_millis(100)));
        std::fs::remove_dir_all(directory).unwrap();
        assert!(
            ready.load(Ordering::SeqCst),
            "startup activated before registry visibility and monitor observer attachment"
        );
        assert!(
            observed > 0,
            "startup reader did not deliver its initial prompt"
        );
        assert!(events.iter().any(|e| matches!(e.kind, MonitorEventKind::Changed { since: 0, region_bytes, .. } if region_bytes == observed)),
            "attached monitor did not replay the initial output: {events:?}");
    }
}
