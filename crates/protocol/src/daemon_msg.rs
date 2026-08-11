//! Daemon control protocol (Phase 2) — the wire types `manifoldd` and its clients share.
//!
//! This module is **additive**. [`crate::envelope`] is frozen: envelope v0 is the L2 buffer
//! store's record and its own commit marker, and nothing about session control belongs in it.
//! The two protocols share a crate because both are "things two binaries must agree on
//! byte-for-byte", and nothing else.
//!
//! # Framing
//!
//! A frame is a little-endian `u32` byte length followed by that many bytes of JSON. Length
//! prefixing (rather than newline delimiting) is what lets the daemon reject an oversized frame
//! before allocating for it, and what keeps the reader from having to scan payload bytes.
//!
//! # The client model is connect-per-request
//!
//! Spike 2.1 (`daemon/spikes/codex-sandbox.md` §5) established that Codex cannot connect to the
//! daemon socket from inside its sandbox; it reaches `manifoldd` through a stdio shim it spawns
//! itself, which connects on Codex's behalf. That shim is short-lived and may well connect once
//! per request. So the protocol is deliberately **stateless per connection**: one request, one
//! response, no session state on the connection, no handshake to replay. A long-lived client is
//! supported as the degenerate case of sending several request/response pairs before closing —
//! but nothing may *require* it.

use std::io::{self, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Version of the message set in this module. Independent of
/// [`crate::envelope::ENVELOPE_VERSION`] — the two protocols version separately because they
/// change for unrelated reasons.
pub const DAEMON_PROTOCOL_VERSION: u32 = 0;

/// Largest frame the daemon will read. A control message is a few hundred bytes; this is three
/// orders of magnitude of headroom and still small enough that a hostile length prefix cannot
/// make the daemon allocate anything interesting.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Identifier for one daemon-owned session. Monotonic per daemon process and never reused, so a
/// stale client holding an old id gets [`ErrorKind::NoSuchSession`] rather than someone else's
/// session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SessionId(pub u64);

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::str::FromStr for SessionId {
    type Err = std::num::ParseIntError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse::<u64>().map(SessionId)
    }
}

/// One request. The `version` travels with every request rather than being negotiated once,
/// because a connect-per-request client has no "once".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub version: u32,
    pub payload: RequestPayload,
}

impl Request {
    pub fn new(payload: RequestPayload) -> Self {
        Self {
            version: DAEMON_PROTOCOL_VERSION,
            payload,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestPayload {
    /// Liveness + identity. The only request `manifoldd status` sends.
    Status,
    /// Every session the daemon knows about, exited ones included.
    ListSessions,
    /// Spawn a session. In 2.3 this is a plain child process; 2.4 swaps the spawn implementation
    /// for a ConPTY/PTY one without changing this message.
    CreateSession(CreateSession),
    /// Force-terminate one session now. No grace window — that is the point of it.
    KillSession { id: SessionId },
    /// Graceful drain of every session, then daemon exit.
    StopDaemon,
    /// **Fetch monitor events after a cursor, blocking until one arrives.** Task 2.10.
    ///
    /// `since` is the previous [`MonitorEvents::cursor`], or `0` to start from the oldest retained
    /// event.
    ///
    /// **`wait_ms` is what makes this not a poll, and it is load-bearing rather than an
    /// optimisation.** A cursor-addressed pull that returns "nothing yet" is a poll wearing a
    /// cursor — the background-polling token burn this whole layer exists to delete. So when
    /// `wait_ms > 0` and no event is available, the daemon **parks** until one is published or the
    /// full `wait_ms` elapses; it does not return an empty list early. `wait_ms: 0` is an explicit
    /// opt-out for a client that wants a snapshot, and is the only way to get an immediate empty
    /// answer. Clamped to [`MAX_WAIT_MS`] on arrival.
    GetEvents {
        #[serde(default)]
        since: u64,
        #[serde(default)]
        wait_ms: u64,
    },
}

/// Longest a `GetEvents` may park, clamped on arrival.
///
/// It exists because each connection is a thread: an unbounded wait would let a client pin one
/// indefinitely. Thirty seconds is far longer than any agent's turn latency budget and short enough
/// that a daemon draining does not wait on an abandoned client — and a woken-on-close path means
/// shutdown does not wait even this long.
pub const MAX_WAIT_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateSession {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Working directory for the child. `None` inherits the daemon's.
    #[serde(default)]
    pub cwd: Option<String>,
    /// `Some(size)` asks for a PTY-backed session at that initial size; `None` is the 2.3
    /// pipe-exec session.
    ///
    /// Additive, and `#[serde(default)]`, so a client built against the 2.3 message set still
    /// deserialises here and still gets exactly what it asked for. It is a request rather than a
    /// flag-plus-size pair because a PTY without a size is not a thing that can be created — the
    /// pseudoconsole is sized at `CreatePseudoConsole` time.
    #[serde(default)]
    pub pty: Option<TermSize>,
}

/// A terminal's dimensions, in character cells.
///
/// Spike 2.2 §7 G5 measured `resize(0, 0)` returning `Ok(())`, so ConPTY validates nothing here
/// and every construction path goes through [`TermSize::new`], which clamps to >= 1. The fields
/// are public for pattern-matching and serialisation; nothing constructs one by struct literal
/// outside this module's own `new`, and [`TermSize::clamped`] exists for the deserialisation path
/// where a peer could have sent zeroes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSize {
    pub rows: u16,
    pub cols: u16,
}

impl TermSize {
    /// The only constructor. Clamps both dimensions to >= 1 (G5).
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            rows: rows.max(1),
            cols: cols.max(1),
        }
    }

    /// Re-clamp a value that arrived from somewhere untrusted — a wire frame or a CLI argument.
    /// Idempotent on anything [`TermSize::new`] produced.
    pub fn clamped(self) -> Self {
        Self::new(self.rows, self.cols)
    }
}

impl Default for TermSize {
    /// 24x80, the size every one of spike 2.2's measurements was taken at.
    fn default() -> Self {
        Self::new(24, 80)
    }
}

impl std::fmt::Display for TermSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.rows, self.cols)
    }
}

/// What a PTY-backed session's terminal side looks like from outside the daemon.
///
/// `host` and `host_path` are here rather than only in a log because of spike 2.2 §2: this
/// machine runs two different ConPTY implementations depending only on `PATH`, and they disagree
/// on the resize repaint the whole VT-grid design rests on. **A fixture, a bug report or a
/// support transcript that does not name its host is measuring the reporter's `PATH.`** Carrying
/// it on `SessionInfo` means `session list` names it without anyone having to think of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalInfo {
    /// Current size. Changes only through the daemon's single atomic resize path.
    pub size: TermSize,
    /// Short name of the pinned ConPTY implementation, e.g. `os-kernel32` or `sideloaded`.
    pub host: String,
    /// Absolute path of the module the ConPTY entry points were actually resolved from — read
    /// back from the loaded module, not the path that was requested.
    pub host_path: String,
    /// The console host process (`OpenConsole.exe` / `conhost.exe`) this session's pseudoconsole
    /// started, when the daemon could identify it.
    ///
    /// `None` is a real and disclosed outcome, not a silent one: it means the identification
    /// described in `spawn/pty/windows.rs` did not find a new console-host child, so this session
    /// has a console host the daemon cannot name — and therefore cannot have adopted into the
    /// session's job object. Spike 2.2 §1's orphan was exactly such a process.
    pub console_host_pid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub version: u32,
    pub payload: ResponsePayload,
}

impl Response {
    pub fn new(payload: ResponsePayload) -> Self {
        Self {
            version: DAEMON_PROTOCOL_VERSION,
            payload,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsePayload {
    Status(DaemonStatus),
    Sessions(Vec<SessionInfo>),
    Session(SessionInfo),
    Killed(Teardown),
    Stopping(StopOutcome),
    /// The answer to a `GetEvents`. Task 2.10.
    Events(MonitorEvents),
    Error(DaemonError),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DaemonStatus {
    /// The daemon's own process id.
    pub pid: u32,
    /// The endpoint it is listening on, as a human-readable string for diagnostics.
    pub endpoint: String,
    pub sessions_total: usize,
    pub sessions_running: usize,
    pub uptime_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: SessionId,
    /// The child's process id, **tracked by the daemon independently of any spawn library's
    /// handle**. Spike 2.2 §1 measured a console host outliving both the child handle and the
    /// pseudoconsole handle, so a lifecycle claim that reads back the library's own state is not
    /// evidence of anything; the pid is what a process-tree check can be run against.
    pub pid: u32,
    pub program: String,
    pub args: Vec<String>,
    pub started_unix_ms: u64,
    pub state: SessionState,
    /// Present exactly when this session is PTY-backed. Additive and defaulted, so a 2.3 client
    /// reading a 2.4 daemon's reply still parses it and simply sees no terminal.
    #[serde(default)]
    pub terminal: Option<TerminalInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Running,
    /// The child exited on its own. `code` is its wait status where the OS reports one.
    Exited {
        code: Option<i32>,
    },
    /// The daemon force-terminated the session.
    Terminated {
        code: Option<i32>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopOutcome {
    pub sessions: Vec<Teardown>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Teardown {
    pub id: SessionId,
    pub pid: u32,
    pub outcome: TeardownOutcome,
    /// The final release-the-OS-resources step did not return inside its bound.
    ///
    /// Separate from `outcome` because it is a different claim: `outcome` is about the session's
    /// processes, this is about the daemon's own handles. The difference between "the tree is
    /// dead but we leaked a handle" and "the tree may still be alive" is exactly the difference a
    /// `stop` report must not blur.
    ///
    /// **Honest status after task 2.4: insurance, never observed true.** It was expected to become
    /// reachable in 2.4, because spike 2.2 §1 measured `ClosePseudoConsole` never returning on a
    /// session whose cursor-position handshake was left unanswered. 2.4 reconstructed that
    /// configuration deliberately and **could not reproduce an unbounded close** on Windows
    /// 10.0.26200 — it was slow and non-deterministic, not unbounded (see "Teardown order" in
    /// `manifoldd/src/spawn/pty/windows.rs`). So this field is still always `false` in practice
    /// here. It stays because the release step is genuinely allowed to block, the bound around it
    /// is real, and a bound that fires without being reported is worse than no bound; its
    /// plumbing is covered by `registry`'s `a_release_that_never_returns_does_not_hang_teardown`.
    /// Do not read a `false` here as evidence that release cannot block.
    ///
    /// **Reading this report for a possibly-surviving console host takes two fields, not one.**
    /// Nothing in a `Teardown` restates the weaker guarantee that
    /// [`TerminalInfo::console_host_pid`] `== None` carries, so an operator has to join them: a
    /// session whose console host was never identified was never adopted into the job, so the
    /// job kill did not reach it, and a `release_timed_out == true` on that session means the
    /// pseudoconsole close did not complete either. `None` **and** `true` together is the
    /// combination that says a console host may still be running; either alone does not.
    pub release_timed_out: bool,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeardownOutcome {
    /// The session was already gone when teardown reached it.
    AlreadyExited,
    /// The child exited within the grace window after being asked to stop.
    Graceful,
    /// The child did not take the grace window, so the session was force-terminated.
    Forced,
    /// **Neither path confirmed exit inside its deadline, and the daemon stopped waiting.**
    /// Spike 2.2 §1 measured a teardown step blocking indefinitely (see the note on
    /// [`Teardown::release_timed_out`] for what 2.4 could and could not reproduce of that), so
    /// every step here is bounded and this is the honest report when a bound is hit. It is a
    /// degraded outcome, not a success, and it is reported rather than hidden precisely because
    /// a `stop` that hangs is worse than a `stop` that admits it left something behind.
    Abandoned,
}

// -------------------------------------------------------------------------------------------
// Shell-integration capability — task 2.9b, additive
// -------------------------------------------------------------------------------------------

/// How much OSC 133 shell integration a session's shell has been **measured** to have.
///
/// Three values, ruled in `docs/p2-open-decisions.md` §1 ruling 2, and they live in the protocol
/// rather than inside `manifoldd` so that the background monitors (2.10) and the MCP server
/// (2.12) match on the same type rather than each mapping their own.
///
/// **This is a measurement, never an inference from silence.** On an uninstrumented shell "no
/// marks arrived" and "this shell has no marks to send" are the same observation, so a reading is
/// only ever produced from positive evidence — see [`InstrumentationReading`], which is the type
/// a consumer actually receives and which can say "not yet measurable" instead of guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstrumentationState {
    /// Output flowed, our view of it had no holes, and **zero** OSC 133 marks were in it. This is
    /// the default Windows box: `cmd.exe`, or `powershell.exe -NoProfile`.
    Uninstrumented,
    /// Marks arrive, commands are delimited, but no `C` mark ever does — so no envelope has an
    /// output span and `diff_since_mark` returns `NoOutputSpan` for every command. The documented
    /// Windows Terminal PowerShell profile produces exactly this, because PowerShell has no
    /// `PS0`-equivalent hook; it announces itself through
    /// `manifoldd`'s `FinishWithoutExecute` anomaly, which is a positive signal rather than an
    /// absence.
    PartialNoCommandMark,
    /// A `C` mark has been observed, so commands have output spans and everything anchored on
    /// them works.
    Full,
}

/// The read numbers a reading was computed from.
///
/// Carried so that "we measured `Uninstrumented`" is checkable by a client, and by a test,
/// without reading the daemon's source: `output_bytes == 0` would mean the scanner never ran,
/// which is the reading that makes every other zero meaningless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct InstrumentationEvidence {
    /// Output bytes the scanner consumed.
    pub output_bytes: u64,
    /// Complete OSC strings of any kind, including the `OSC 0;title` and `OSC 9;9;cwd` traffic
    /// that is not shell integration. Non-zero with `marks == 0` is the signature of a session
    /// whose shell emits OSC but has no OSC 133 integration installed.
    pub osc_strings: u64,
    /// Well-formed `OSC 133` marks of any kind.
    pub marks: u64,
    /// Times the scanner entered its executing phase, i.e. **`C` marks that opened an output
    /// span**. This is the decisive signal for [`InstrumentationState::Full`] and it is
    /// deliberately not `marks`: the ruling's own measurement table has an arm with eleven marks
    /// and no output span on any envelope.
    pub command_marks_seen: u64,
    /// `FinishWithoutExecute` anomalies — a `D` closing an envelope that never saw a `C`. The
    /// positive signal for [`InstrumentationState::PartialNoCommandMark`].
    pub finish_without_execute: u64,
    /// Closed envelopes that carry an output span.
    pub envelopes_with_output_span: u64,
    /// Events the daemon's own subscription dropped before they could be scanned — a hole in the
    /// *view*, not in the session.
    ///
    /// Non-zero on a [`InstrumentationState::Full`] reading is a real and expected combination, and
    /// it is why this field exists: a `C` mark that **was** observed cannot be retracted by a later
    /// hole, so the state stands — but the consumer still needs to know its view is incomplete. Any
    /// reading whose claim rests on an *absence* is reported as
    /// [`InstrumentationReading::ViewIncomplete`] instead and never reaches this struct.
    pub missed: u64,
}

/// What the daemon has measured about a session's shell integration — including the honest
/// answers that are not yet a state.
///
/// The three non-`Measured` variants exist because a consumer must be able to tell "this shell
/// cannot tell you" from "we cannot tell yet", and neither from "no output". Ruling 3 of
/// `docs/p2-open-decisions.md` §1 forbids silent degradation, and an `Option` would let a client
/// treat "unknown" as "uninstrumented" by writing `unwrap_or`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "reading")]
pub enum InstrumentationReading {
    /// No output bytes have reached the scanner yet, so nothing has been measured. Distinct from
    /// [`InstrumentationState::Uninstrumented`], which requires bytes to have flowed.
    NoOutputYet,
    /// Our subscription to the session dropped `missed` events, so marks may have been inside the
    /// hole — and every claim that rests on **not having seen** a mark is therefore unsupported.
    ///
    /// This governs the absence-derived states only. A hole does **not** retract a mark that was
    /// already observed, so a session whose `C` mark was seen before the hole still reports
    /// [`InstrumentationState::Full`], carrying the same `missed` count on
    /// [`InstrumentationEvidence`]. A consumer that treats this variant as "we know nothing" is
    /// reading it correctly; one that infers "the shell has no integration" is not.
    ViewIncomplete { missed: u64, output_bytes: u64 },
    /// Marks are arriving but no command has yet been executed or completed, so
    /// [`InstrumentationState::Full`] and [`InstrumentationState::PartialNoCommandMark`] are not
    /// yet distinguishable. This is the first prompt of an instrumented shell.
    PendingFirstCommand { marks: u64, output_bytes: u64 },
    /// A state, with the numbers it was derived from.
    Measured {
        state: InstrumentationState,
        evidence: InstrumentationEvidence,
    },
}

impl InstrumentationReading {
    /// The measured state, or `None` when nothing has been measured yet. **Deliberately not a
    /// defaulting accessor**: there is no state that is safe to substitute for "we do not know",
    /// which is why the variants above carry their own numbers.
    pub fn state(&self) -> Option<InstrumentationState> {
        match self {
            InstrumentationReading::Measured { state, .. } => Some(*state),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DaemonError {
    pub kind: ErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The frame parsed but the request is not one the daemon can act on.
    BadRequest,
    /// `version` is not [`DAEMON_PROTOCOL_VERSION`].
    UnsupportedVersion,
    NoSuchSession,
    SpawnFailed,
    Internal,
}

// ---------------------------------------------------------------------------------------------
// Background monitors — task 2.10
// ---------------------------------------------------------------------------------------------

/// One thing a monitor noticed about one session.
///
/// # `seq` is a bus cursor, and what it does and does not order
///
/// `seq` is assigned **at publish time, under the event bus's own mutex**, and is monotonic across
/// every session the daemon owns. So it is a total order on *events as the bus accepted them*, and
/// that is a fact about the bus rather than about the sessions. Precisely:
///
/// - **Relied on:** within one session, `seq` is strictly increasing, and it increases in the order
///   that session's pump applied the causing signals — the pump is one thread, so that order is
///   real. A client's cursor is `seq`, and passing the previous [`MonitorEvents::cursor`] back as
///   `since` never re-delivers and never skips, unless a [`MonitorEventKind::Lagged`] says it did.
/// - **NOT relied on:** any causal meaning to the interleaving of two *different* sessions. Two
///   sessions' pumps are independent threads and the bus orders them by arrival, so `a.seq <
///   b.seq` across sessions means only "the bus saw a first".
/// - **NOT relied on during teardown:** whether a session's final event is published at all. The
///   registry guarantees no cross-step arrival order once any bounded teardown step reaches its
///   deadline, and a session's pump may be joined before it observes its last signal. A client must
///   not read the absence of a closing event as the session still being live — the *session list*
///   is the authority on that, never this stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorEvent {
    pub session: SessionId,
    /// See the type-level note. Bus-global, monotonic, assigned under the bus lock.
    pub seq: u64,
    /// How many causing signals this event stands for. `1` unless coalescing merged later signals
    /// of the same `(session, kind)` into it while it was still undelivered — then it is the real
    /// count, never a flag saying "some".
    pub count: u64,
    pub kind: MonitorEventKind,
}

/// What a monitor noticed.
///
/// **Every degradation and failure is a named variant here, and none of them is a silence.** That
/// is the whole design constraint: a client must be able to tell "this session is quiet" from
/// "this monitor is dead" without reading the daemon's source, because tasks 2.12 and 2.14 put an
/// external MCP client on the other end of this type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorEventKind {
    /// New output, as **offsets into the session's byte stream — never the text.** Fetch it with
    /// `term_output(since)`; an event that carried output would re-import into an unprompted
    /// surface exactly the spam this layer exists to delete.
    Changed {
        /// The replayed region's start and end, from the command envelope's output span.
        since: u64,
        until: u64,
        /// How many viewport rows differ. A count, not the rows.
        changed_rows: u64,
        /// Bytes the replay actually fed, measured from the replay's own position. A client
        /// asserting "nothing visibly changed" should be reading this alongside `changed_rows`.
        region_bytes: u64,
        /// Some of `changed_rows` may be a ConPTY viewport repaint rather than something the
        /// program printed. Carried through from the envelope, never interpreted here.
        contains_repaint: bool,
    },
    /// **The diff engine ran and did not produce a completed diff.** A named variant rather than a
    /// `Changed` with `changed_rows: 0`, because "the command printed nothing new" and "the region
    /// was never replayed" are different facts and one of them is not a diff at all.
    ChangedUnavailable {
        /// Which command this is about: `Some(id)` for a shell-marked command envelope, **`None`
        /// when the report is about a raw byte range rather than a command.**
        ///
        /// **An `Option` rather than a `0` sentinel, deliberately.** The daemon reports changed
        /// output two ways — anchored on an OSC 133 command envelope, and anchored on a plain
        /// offset range for the shells that emit no marks at all (the Windows default). A sentinel
        /// id would make an external client guess which it was holding, and tasks 2.12 and 2.14 put
        /// exactly such a client on the other end of this type. `None` says "not about a command"
        /// in the type system instead of in a comment nobody reads.
        ///
        /// It is also the **coalescing subject**: see [`MonitorEventKind::coalesce_subject`]. Two
        /// disclosures about different envelopes are about different things and never merge.
        envelope: Option<u64>,
        reason: DiffUnavailable,
    },
    /// Something in the session is waiting for the user to type, and **which** thing is named.
    Waiting {
        wedge: MonitorWedge,
        /// Always weigh this. A heuristic waiting verdict is a text match whose false-positive rate
        /// is a measured number; an OSC 133 one is the shell reporting its own state.
        confidence: MonitorConfidence,
        instrumentation: InstrumentationReading,
    },
    /// A shell is sitting at a prompt with nothing running.
    Idle {
        confidence: MonitorConfidence,
        instrumentation: InstrumentationReading,
    },
    /// A command is executing.
    Busy {
        confidence: MonitorConfidence,
        instrumentation: InstrumentationReading,
    },
    /// **No verdict was reached, and the reason is named.** Emitted rather than swallowed: on an
    /// uninstrumented shell — the default box — a monitor that simply stayed quiet here would be
    /// indistinguishable from a dead one.
    Undetermined {
        reason: UndeterminedReason,
        instrumentation: InstrumentationReading,
    },
    /// **This monitor is no longer observing the session.** The discriminator between a quiet
    /// session and a dead instrument, promoted to an event so a client learns it without asking.
    NotObserving { reason: NotObservingReason },
    /// **Events were evicted from the retention ring before this client fetched them.** A hole,
    /// reported and never rendered as if the stream were complete — modeled on `GridHealth::Lagged`
    /// for the same reason.
    Lagged {
        /// Events evicted, ever. Monotone.
        dropped: u64,
        /// The oldest `seq` still retained. A client's cursor below this has missed events.
        oldest_retained_seq: u64,
    },
}

/// The coalescing key: which *kind* of thing happened, without its payload.
///
/// Coalescing is per `(session, tag)`, so two `Changed` signals merge and carry a count while a
/// `Changed` and a `Waiting` never do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorKindTag {
    Changed,
    ChangedUnavailable,
    Waiting,
    Idle,
    Busy,
    Undetermined,
    NotObserving,
    Lagged,
}

impl MonitorEventKind {
    /// **What this event is *about*, when a kind can be about more than one thing.**
    ///
    /// Coalescing merges events sharing a `(session, tag, subject)`. The tag alone is not enough,
    /// and a review gate found why: the daemon reports changed output from two walks — one anchored
    /// on a command envelope, one on a raw offset range — and both publish
    /// [`MonitorEventKind::ChangedUnavailable`]. Merging on the tag alone meant two disclosures
    /// landing on the same turn produced **one** event whose payload was whichever came second, so
    /// `envelope: Some(7)`'s [`DiffUnavailable::NoOutputSpan`] was overwritten and became
    /// unrecoverable — the client saw `count: 2` and no way back to the fact it lost. That fact is
    /// the whole reason `NoOutputSpan` is a named variant, so losing it defeats the variant.
    ///
    /// Keep this subject distinction even when replay history is unavailable: an envelope and a
    /// raw range may need different disclosures on the same turn.
    ///
    /// `None` for every kind that can only ever be about one thing per session, which is all of
    /// them except `ChangedUnavailable`. Coalescing for those is unchanged.
    pub fn coalesce_subject(&self) -> Option<u64> {
        match self {
            MonitorEventKind::ChangedUnavailable { envelope, .. } => *envelope,
            _ => None,
        }
    }

    /// This kind's coalescing tag. **Not sufficient on its own** — see
    /// [`MonitorEventKind::coalesce_subject`].
    pub fn tag(&self) -> MonitorKindTag {
        match self {
            MonitorEventKind::Changed { .. } => MonitorKindTag::Changed,
            MonitorEventKind::ChangedUnavailable { .. } => MonitorKindTag::ChangedUnavailable,
            MonitorEventKind::Waiting { .. } => MonitorKindTag::Waiting,
            MonitorEventKind::Idle { .. } => MonitorKindTag::Idle,
            MonitorEventKind::Busy { .. } => MonitorKindTag::Busy,
            MonitorEventKind::Undetermined { .. } => MonitorKindTag::Undetermined,
            MonitorEventKind::NotObserving { .. } => MonitorKindTag::NotObserving,
            MonitorEventKind::Lagged { .. } => MonitorKindTag::Lagged,
        }
    }
}

/// Why a "changed" signal did not yield a completed diff. A faithful projection of the diff
/// engine's non-`Applied` outcomes; none of them is normalised into an empty diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffUnavailable {
    /// The envelope had no output span to anchor on. A **real shell shape**, not a bug: the
    /// documented Windows Terminal PowerShell profile never emits the `C` mark.
    NoOutputSpan,
    /// The mark precedes the retained window. Retrying the same window cannot recover it.
    MarkEvicted { mark: u64, window_start: u64 },
    /// The events ended at or before the mark. No "before" snapshot was ever taken, so there is no
    /// sense in which a diff ran.
    MarkNotReached { mark: u64, stream_len: u64 },
    /// A "before" exists and the replay was cut off short of the declared end. The partial diff's
    /// row count is carried, with the truncation explicit rather than inferable.
    Partial {
        end: u64,
        stream_len: u64,
        changed_rows: u64,
    },
    /// The span was inverted (`end < start`). Reached when an offset arrives from outside this
    /// daemon; not clamped, because a clamp would make it indistinguishable from a silent command
    /// that genuinely ran.
    InvertedSpan { start: u64, end: u64 },
}

/// How much weight to put on a verdict. A boolean would not be enough: these two differ in kind,
/// not in degree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorConfidence {
    /// The shell said so, through an OSC 133 mark.
    Osc133,
    /// A text match on the cursor's row, after every structural gate passed. A client that would
    /// **write bytes into the session** on the strength of a verdict must distinguish this from
    /// [`MonitorConfidence::Osc133`].
    Heuristic,
    /// Nothing decided.
    Insufficient,
}

/// Which named recognizer claimed the cursor's row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorWedge {
    /// A no-echo secret prompt.
    Password,
    /// A yes/no confirmation.
    ConfirmYesNo,
    /// A pager waiting for a keypress.
    Pager,
    /// `cmd.exe`'s `pause` and everything that copies its wording.
    PressAnyKey,
}

/// Why no verdict was reached. Each variant is a *different* refusal, so a client can tell "we
/// looked and found nothing" from "we declined to look".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndeterminedReason {
    /// The capture path could not be vouched for, so no verdict was read off what was or was not
    /// observed. See the accompanying [`MonitorEventKind::NotObserving`] for which layer failed.
    CapturePathNotProven,
    /// This session has never been observed quiet, so nothing about its current silence is
    /// interpretable. `None` means no output has ever been observed, which is a different fact
    /// from a short interval.
    NotSettledYet { quiet_ms: Option<u64> },
    /// Events were dropped before the monitor saw them, so the screen a detector would read is
    /// missing bytes. **Persists for the session:** a screen that lost bytes has no positive
    /// signal that says it is whole again.
    ViewIncomplete { missed: u64 },
    /// **An OSC 133 phase was available and was declined** — events were dropped since the last
    /// mark, so the phase may be latched at a state the shell has already left.
    ///
    /// **Distinct from [`UndeterminedReason::ViewIncomplete`], and a client must not collapse
    /// them.** This session *is* instrumented and will re-anchor on its next mark, so the right
    /// response is to keep waiting; `ViewIncomplete` has no such promise. Neither one means "this
    /// shell has no phase".
    PhaseUnanchored { missed: u64 },
    /// The session produced output within the quiet band. That is absence of evidence for
    /// *waiting*, and it is **not** evidence of *running* — a program can print a line and block
    /// on a read on the next instruction.
    RecentOutput { quiet_ms: u64 },
    /// The cursor is not parked at the end of its row's text, so there is no partial line for a
    /// prompt to be. Negative `gap` means the cursor is inside the text — a program repainting.
    CursorNotParked { gap: i64 },
    /// Every gate passed and **nothing claimed the row**. The honest end of the road: for a busy
    /// silent program there is no correct answer available from passive signals.
    NoAuthoritativeSignal,
}

/// Why a monitor stopped observing a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotObservingReason {
    /// Asked to stop — teardown, or the daemon draining.
    MonitorStopped,
    /// The event stream disconnected; the session's publisher is gone. No further event will ever
    /// arrive, so nothing later can be concluded from silence.
    CaptureClosed,
    /// **The observer's own heartbeat went stale and nothing explains it.** The dangerous case: if
    /// the monitor is not observing, nothing it could say about the session is current.
    CaptureStale { tick_age_ms: u64, pump_ticks: u64 },
    /// The child is gone. Whatever the session was waiting for, it is not waiting now.
    SessionEnded,
}

/// The answer to one `GetEvents`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorEvents {
    /// Events with `seq > since`, oldest first.
    pub events: Vec<MonitorEvent>,
    /// Pass this back as the next `since`. Advances past everything returned — and, when nothing
    /// was returned, stays where it was rather than skipping ahead.
    pub cursor: u64,
    /// Events the bus has ever published. **A read number, monotone**, so a client can prove the
    /// mechanism is alive rather than inferring it from having received something.
    pub published_total: u64,
    /// Events ever evicted from the retention ring. Pairs with
    /// [`MonitorEventKind::Lagged`].
    pub dropped_total: u64,
    /// How long this call actually blocked. `0` on an immediate answer. A client that asked to
    /// wait and got an empty list can check that the wait really happened.
    pub waited_ms: u64,
    /// The bus is closed — the daemon is shutting down. A parked client is woken rather than left
    /// to time out, and no further event will ever be published.
    pub closed: bool,
}

// ---------------------------------------------------------------------------------------------
// Framing
// ---------------------------------------------------------------------------------------------

/// Write one length-prefixed JSON frame and flush it.
///
/// Flushing is part of the contract, not a convenience: a client that writes a request and then
/// blocks reading the response deadlocks if the request is still sitting in a buffer.
pub fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    let body =
        serde_json::to_vec(msg).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "frame of {} bytes exceeds MAX_FRAME_BYTES ({MAX_FRAME_BYTES})",
                body.len()
            ),
        ));
    }
    w.write_all(&(body.len() as u32).to_le_bytes())?;
    w.write_all(&body)?;
    w.flush()
}

/// Read one length-prefixed JSON frame.
///
/// Returns `Ok(None)` for a clean end of stream **at a frame boundary** — the normal way a
/// connect-per-request client says "that was my last request". A stream that ends part-way
/// through a header or body is a truncation and is reported as [`io::ErrorKind::UnexpectedEof`],
/// because those two cases must not look alike to the caller.
pub fn read_frame<R: Read, T: DeserializeOwned>(r: &mut R) -> io::Result<Option<T>> {
    let mut header = [0u8; 4];
    let mut filled = 0;
    while filled < header.len() {
        match r.read(&mut header[filled..])? {
            0 if filled == 0 => return Ok(None),
            0 => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("stream ended after {filled} of 4 length-prefix bytes"),
                ))
            }
            n => filled += n,
        }
    }

    let len = u32::from_le_bytes(header) as usize;
    if len > MAX_FRAME_BYTES {
        // Rejected from the header alone: nothing of `len` size is ever allocated.
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("declared frame length {len} exceeds MAX_FRAME_BYTES ({MAX_FRAME_BYTES})"),
        ));
    }

    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request() -> Request {
        Request::new(RequestPayload::CreateSession(CreateSession {
            program: "cmd.exe".into(),
            args: vec!["/c".into(), "echo hi".into()],
            cwd: None,
            pty: None,
        }))
    }

    /// Every [`InstrumentationReading`] variant survives a JSON round trip, and the tag is what a
    /// client outside this workspace would have to match on.
    ///
    /// **Not one of the round-1 gate's six conditions** — the reviewer flagged it as unverified and
    /// left it to 2.10/2.12. It is closed here because these types are 2.9b's own additive surface
    /// and the shape has a real trap in it: an internally-tagged enum mixing unit and struct variants
    /// is legal, while the same attribute over a *newtype* variant fails at runtime rather than at
    /// compile time. Nothing else in the tree serialises these types yet, so without this test the
    /// first thing to try it would be 2.12, over the wire, at the worst possible moment.
    #[test]
    fn every_instrumentation_reading_round_trips_and_carries_its_tag() {
        let evidence = InstrumentationEvidence {
            output_bytes: 240,
            osc_strings: 1,
            marks: 19,
            command_marks_seen: 4,
            finish_without_execute: 0,
            envelopes_with_output_span: 4,
            missed: 7,
        };
        let readings = [
            InstrumentationReading::NoOutputYet,
            InstrumentationReading::ViewIncomplete {
                missed: 344,
                output_bytes: 76,
            },
            InstrumentationReading::PendingFirstCommand {
                marks: 2,
                output_bytes: 26,
            },
            InstrumentationReading::Measured {
                state: InstrumentationState::Full,
                evidence,
            },
        ];
        for reading in readings {
            let json = serde_json::to_string(&reading).expect("serialising");
            assert!(
                json.contains("\"reading\":"),
                "the variant tag a client matches on is missing from {json}"
            );
            let back: InstrumentationReading = serde_json::from_str(&json).expect("deserialising");
            assert_eq!(back, reading, "round trip changed the reading: {json}");
        }

        // The three states, and their wire names — a client reads these strings, not our enum.
        for (state, name) in [
            (InstrumentationState::Uninstrumented, "uninstrumented"),
            (
                InstrumentationState::PartialNoCommandMark,
                "partial_no_command_mark",
            ),
            (InstrumentationState::Full, "full"),
        ] {
            let json = serde_json::to_string(&state).expect("serialising");
            assert_eq!(json, format!("\"{name}\""));
            let back: InstrumentationState = serde_json::from_str(&json).expect("deserialising");
            assert_eq!(back, state);
        }

        // And the accessor does not default: only `Measured` yields a state.
        assert_eq!(InstrumentationReading::NoOutputYet.state(), None);
        assert_eq!(
            InstrumentationReading::ViewIncomplete {
                missed: 1,
                output_bytes: 1
            }
            .state(),
            None
        );
    }

    #[test]
    fn evicted_diff_offsets_round_trip_as_a_distinct_wire_reason() {
        let reason = DiffUnavailable::MarkEvicted {
            mark: 7,
            window_start: 11,
        };
        let json = serde_json::to_string(&reason).expect("serialising");
        assert_eq!(json, r#"{"mark_evicted":{"mark":7,"window_start":11}}"#);
        let back: DiffUnavailable = serde_json::from_str(&json).expect("deserialising");
        assert_eq!(back, reason);
    }

    #[test]
    fn a_2_3_create_session_frame_still_deserialises() {
        // The additive-field claim, checked rather than asserted in prose: this is the exact
        // JSON a client built against the 2.3 message set sends, with no `pty` key at all.
        let body = br#"{"version":0,"payload":{"create_session":{"program":"cmd.exe","args":["/c","echo hi"]}}}"#;
        let mut buf = (body.len() as u32).to_le_bytes().to_vec();
        buf.extend_from_slice(body);
        let got: Request = read_frame(&mut buf.as_slice()).unwrap().unwrap();
        match got.payload {
            RequestPayload::CreateSession(c) => {
                assert_eq!(c.program, "cmd.exe");
                assert_eq!(c.cwd, None);
                assert_eq!(c.pty, None, "an absent `pty` must mean the 2.3 session, not a PTY");
            }
            other => panic!("expected CreateSession, got {other:?}"),
        }
    }

    #[test]
    fn a_2_3_session_info_frame_still_deserialises() {
        let body = br#"{"id":1,"pid":42,"program":"cmd.exe","args":[],"started_unix_ms":0,"state":"running"}"#;
        let info: SessionInfo = serde_json::from_slice(body).unwrap();
        assert_eq!(info.terminal, None);
    }

    #[test]
    fn a_degenerate_terminal_size_is_clamped_rather_than_passed_on() {
        // Spike 2.2 §7 G5: ConPTY accepts 0x0 without complaint, so nothing downstream will
        // catch this for us. Both dimensions are checked separately — a clamp applied to only
        // one of them passes a test that checks only 0x0.
        assert_eq!(TermSize::new(0, 0), TermSize { rows: 1, cols: 1 });
        assert_eq!(TermSize::new(0, 80), TermSize { rows: 1, cols: 80 });
        assert_eq!(TermSize::new(24, 0), TermSize { rows: 24, cols: 1 });
        assert_eq!(TermSize::new(24, 80), TermSize { rows: 24, cols: 80 });
        // The wire path: a peer is free to send zeroes, and `clamped` is what the daemon owes
        // itself before handing them to ConPTY.
        let from_wire: TermSize = serde_json::from_slice(br#"{"rows":0,"cols":0}"#).unwrap();
        assert_eq!(from_wire, TermSize { rows: 0, cols: 0 }, "deserialisation is not the clamp");
        assert_eq!(from_wire.clamped(), TermSize { rows: 1, cols: 1 });
    }

    #[test]
    fn frame_round_trips() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &sample_request()).unwrap();
        let got: Option<Request> = read_frame(&mut buf.as_slice()).unwrap();
        assert_eq!(got, Some(sample_request()));
    }

    #[test]
    fn several_frames_share_one_stream() {
        // The long-lived-client case: N requests on one connection, then a clean close.
        let mut buf = Vec::new();
        write_frame(&mut buf, &Request::new(RequestPayload::Status)).unwrap();
        write_frame(&mut buf, &Request::new(RequestPayload::ListSessions)).unwrap();
        let mut r = buf.as_slice();
        let a: Option<Request> = read_frame(&mut r).unwrap();
        let b: Option<Request> = read_frame(&mut r).unwrap();
        let c: Option<Request> = read_frame(&mut r).unwrap();
        assert_eq!(a.unwrap().payload, RequestPayload::Status);
        assert_eq!(b.unwrap().payload, RequestPayload::ListSessions);
        assert_eq!(
            c, None,
            "clean EOF at a frame boundary must be None, not an error"
        );
    }

    #[test]
    fn empty_stream_is_clean_eof_not_an_error() {
        let got: Option<Request> = read_frame(&mut [].as_slice()).unwrap();
        assert_eq!(got, None);
    }

    #[test]
    fn truncated_header_is_unexpected_eof() {
        let err = read_frame::<_, Request>(&mut [1u8, 2].as_slice()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof, "{err}");
    }

    #[test]
    fn truncated_body_is_unexpected_eof() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &sample_request()).unwrap();
        buf.truncate(buf.len() - 1);
        let err = read_frame::<_, Request>(&mut buf.as_slice()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof, "{err}");
    }

    #[test]
    fn a_length_one_byte_over_the_cap_is_rejected_before_the_allocation() {
        // The discriminating case, and the reason it is separate from the `u32::MAX` test below.
        //
        // A declared length of `MAX_FRAME_BYTES + 1` with a two-byte body distinguishes the two
        // implementations that both "reject" it: with the guard, the header alone is enough and
        // the error is `InvalidData` naming the cap; without it, `read_exact` runs to the end of
        // a 2-byte stream and reports `UnexpectedEof` instead — after allocating a megabyte.
        // Same rejection, different mechanism, and only this test can tell them apart.
        //
        // One byte over rather than 4 GiB over so that the no-guard behaviour is *reachable in a
        // test*: the mutation costs a 1 MiB allocation instead of a 4 GiB one.
        let mut buf = ((MAX_FRAME_BYTES + 1) as u32).to_le_bytes().to_vec();
        buf.extend_from_slice(b"{}");
        let err = read_frame::<_, Request>(&mut buf.as_slice()).unwrap_err();
        assert_eq!(
            err.kind(),
            io::ErrorKind::InvalidData,
            "an UnexpectedEof here means the length was accepted and the body was allocated \
             before anything checked it: {err}"
        );
        assert!(err.to_string().contains("exceeds MAX_FRAME_BYTES"), "{err}");
    }

    #[test]
    fn oversize_length_prefix_is_rejected_from_the_header() {
        // A 4 GiB claim with no body behind it. If this allocated first it would be a trivial
        // memory-exhaustion lever on a daemon anyone on the box can connect to.
        //
        // This case cannot be mutation-tested: the only way to reach its failing state is to
        // delete the guard, and then this line allocates 4 GiB. That is why the test above
        // exists — it is the same assertion at a size a mutation can survive.
        let mut buf = u32::MAX.to_le_bytes().to_vec();
        buf.extend_from_slice(b"{}");
        let err = read_frame::<_, Request>(&mut buf.as_slice()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
        assert!(err.to_string().contains("exceeds MAX_FRAME_BYTES"), "{err}");
    }

    #[test]
    fn unknown_variant_is_invalid_data_not_a_panic() {
        let body = br#"{"version":0,"payload":"teleport"}"#;
        let mut buf = (body.len() as u32).to_le_bytes().to_vec();
        buf.extend_from_slice(body);
        let err = read_frame::<_, Request>(&mut buf.as_slice()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
    }

    #[test]
    fn partial_reads_are_reassembled() {
        /// A reader that hands back one byte at a time — what a real socket does under load, and
        /// the case a `read` that assumes it filled its buffer gets wrong.
        struct Dribble<'a>(&'a [u8]);
        impl Read for Dribble<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() || out.is_empty() {
                    return Ok(0);
                }
                out[0] = self.0[0];
                self.0 = &self.0[1..];
                Ok(1)
            }
        }

        let mut buf = Vec::new();
        write_frame(&mut buf, &sample_request()).unwrap();
        let got: Option<Request> = read_frame(&mut Dribble(&buf)).unwrap();
        assert_eq!(got, Some(sample_request()));
    }

    #[test]
    fn session_id_round_trips_through_display_and_parse() {
        let id: SessionId = "7".parse().unwrap();
        assert_eq!(id, SessionId(7));
        assert_eq!(id.to_string(), "7");
    }
}
