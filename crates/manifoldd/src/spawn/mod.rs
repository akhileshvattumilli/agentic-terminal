//! The spawn seam.
//!
//! Task 2.3 spawns a plain child process. Task 2.4 replaces the implementation with ConPTY /
//! `portable-pty` **without changing the daemon above it**: the registry, the teardown state
//! machine and the wire protocol all address a session through the three traits below.
//!
//! # What 2.4 fills in here, and the constraints it inherits
//!
//! These come from spike 2.2 (`daemon/spikes/conpty.md`), which measured them on this machine.
//! They are written down here, at the seam, because each one is a decision that has to be taken
//! *inside* the spawner and is invisible from the daemon's side.
//!
//! **1. ConPTY host pinning happens ONCE at process start, before the first spawn — so it
//! belongs in the spawner's constructor, not in [`SessionSpawner::spawn`].** `portable-pty` 0.9
//! resolves its ConPTY entry points with a bare `LoadLibrary("conpty.dll")`, which follows the
//! standard DLL search order **including `PATH`** (§2). On the spike machine that silently bound
//! to WezTerm's `conpty.dll` and spawned WezTerm's `OpenConsole.exe` as the console host, never
//! touching the system implementation — and the two hosts *disagree* on the resize repaint that
//! the whole VT-grid design depends on (749 bytes and 11 re-sent markers under the OS host, 10
//! bytes and 0 markers under the sideloaded one, stable over three runs each). The crate exposes
//! no override: `load_conpty()` is private and the choice is **memoized once per process** at
//! first PTY use. So the pin is a process-startup action (`LoadLibrary` by absolute path, or
//! removing the sideloading directory from the search path) or a crate fork. It cannot be a
//! per-session option, and it cannot be decided lazily on first spawn. The signature 2.4 adds:
//!
//! ```ignore
//! /// Pins the ConPTY host. MUST be called before any PTY is created in this process.
//! /// Idempotent; returns which implementation was pinned so it can be recorded in fixtures
//! /// (spike 2.2 §2: a fixture that does not name its host is measuring the developer's PATH).
//! impl PtySpawner {
//!     pub fn new(host: ConPtyHost) -> io::Result<(Self, PinnedHost)>;
//! }
//! ```
//!
//! **2. PTY resize and grid resize must be ONE operation on this interface.** Spike 2.2 §5
//! arm B is a real VT parser that simply never had `Term::resize` called while the PTY was
//! resized, and it double-counted 9 of 11 markers — nearly as badly as having no parser at all.
//! Two separate calls a caller could interleave output between reproduce exactly that. So the
//! method 2.4 adds takes both sides at once and is the only way to resize either:
//!
//! ```ignore
//! /// Resizes the pseudoconsole and the grid together, under one lock, with no output
//! /// processed in between. There is deliberately no way to resize just one of them.
//! /// Sizes are clamped to >= 1 first: spike 2.2 §7 G5 measured `resize(0,0)` returning
//! /// `Ok(())`, so ConPTY will not validate this for us.
//! fn resize(&self, size: TermSize) -> io::Result<()>;
//! ```
//!
//! **3. The write path is not a pure pass-through of user keystrokes.** ConPTY's first upstream
//! write is a DSR cursor-position request and the child shell **does not reach a prompt** until
//! something writes a CPR reply back (§1: 20 bytes then a hang, forever). So the session's write
//! side must accept synthesised bytes that did not come from a user. 2.5's grid is the right
//! place to generate the real reply; a hardcoded `ESC[1;1R` at startup is the proven stopgap.
//!
//! **4. Liveness comes from [`ExitWaiter::wait`] and from nothing else.** Not from reader EOF —
//! §7 G1 measured a blocking read that stayed blocked 5s after the child exited and only
//! returned once the *master* was dropped. Not from write success — §7 G4 measured writes into a
//! dead session returning `Ok(())`. Not from `resize` — §7 G5 measured it returning `Ok(())`
//! after exit and for degenerate sizes alike.
//!
//! **5. [`SessionControl::release`] is where `ClosePseudoConsole` goes**, and the caller runs it
//! under [`crate::bounded::run_bounded`] because §1 measured it never returning.
//!
//! # 2.4 amends constraint 3, and 2.5 needs to read this before designing its grid
//!
//! **The startup DSR/CPR handshake above is not a property of ConPTY. It is caused by one flag,
//! and `manifoldd` does not set it.** `PSEUDOCONSOLE_INHERIT_CURSOR` is what makes ConPTY ask the
//! terminal where the cursor is, so a pseudoconsole attached to an already-drawn screen can carry
//! on from the right place. `portable-pty` 0.9 ORs it into **every** `CreatePseudoConsole` call,
//! unconditionally and with no way to opt out (`win/psuedocon.rs:82-90`, alongside
//! `RESIZE_QUIRK` and `WIN32_INPUT_MODE`) — which is why spike 2.2, measuring through that crate,
//! saw the handshake as unavoidable and concluded it was ConPTY's own behaviour.
//!
//! Measured in 2.4 with a direct binding and the flag off: **`ESC[6n` is never sent at startup,
//! and `cmd` and PowerShell both reach a prompt with no reply from anyone.** A daemon-owned
//! session begins on a fresh grid and has no cursor to inherit, so the flag buys nothing and
//! costs a handshake every session must then be rescued from. It is off by default and reachable
//! as [`pty::PtyOptions::inherit_cursor`].
//!
//! Three consequences for 2.5:
//!
//! 1. **Do not design the grid around owning a startup CPR reply.** There is no startup query to
//!    answer. What the grid should own is the reply to queries from *programs inside* the
//!    session — a prompt, a line editor, a full-screen application — which do issue `ESC[6n` and
//!    do block on it. 2.4 answers those with a hardcoded `ESC[1;1R`
//!    ([`pty::DSR_REPLY`]); the grid knows the real cursor position and should replace it. The
//!    seam is unchanged: [`Terminal::write`] with [`WriteOrigin::Synthesized`].
//! 2. **The wedged-console failure mode spike 2.2 §1 describes is not reachable by default.**
//!    Several teardown primitives stall while a wedged console host is alive; with the handshake
//!    gone, sessions do not enter that state. See "Teardown order" in `spawn/pty/windows.rs`.
//! 3. **Any fixture that reproduces spike 2.2's numbers must say which flags it used**, for the
//!    same reason §2 says it must name its host. `inherit_cursor` on is not the daemon's regime.

//!
//! # What 2.4 actually froze here, and where each seam landed
//!
//! 1. **Host pinning** → [`pty::PtySpawner::new`] / [`pty::PinnedHost`]. 2.4 does **not** use
//!    `portable-pty`: it binds ConPTY itself, because non-negotiable 1 (one proc-thread attribute
//!    list carrying the pseudoconsole *and* the Job Object) is not expressible through that
//!    crate's API at all, and hand-rolling `CreateProcessW` is a precondition for it. Doing its
//!    own `GetProcAddress` makes the pin exact and, unlike the crate's memoized
//!    `LoadLibrary("conpty.dll")`, **per-spawner rather than per-process** — which is what makes
//!    the substitution test in `tests/daemon_2_4.rs` possible to write at all.
//! 2. **Atomic resize** → [`Terminal::resize`], the only mutator of either side. See its docs for
//!    the exact boundary of the guarantee.
//! 3. **Synthesised writes** → [`Terminal::write`] takes a [`WriteOrigin`], and the DSR/CPR reply
//!    is generated inside the bridge, not by any caller.
//! 4. **Liveness** → unchanged: [`ExitWaiter::wait`] and nothing else. The write path checks it
//!    explicitly at the session layer ([`crate::registry::Session::write_input`]) because §7 G4
//!    measured writes into a dead session returning `Ok(())`.
//! 5. **`release`** → [`SessionControl::release`] is where `ClosePseudoConsole` goes, and
//!    [`crate::registry::teardown`] already runs it under [`crate::bounded::run_bounded`].

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use protocol::daemon_msg::{TermSize, TerminalInfo};

pub mod pty;

#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

/// What to spawn. 2.4 adds the initial terminal size; 2.3 has no terminal to size.
#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Initial terminal size. **[`ProcessSpawner`] ignores this** — a pipe-exec child has no
    /// terminal to size — and [`pty::PtySpawner`] passes it to `CreatePseudoConsole`, where it is
    /// fixed for the life of the pseudoconsole until [`Terminal::resize`].
    pub size: TermSize,
}

/// Where a write into a session came from.
///
/// The distinction exists because of spike 2.2 §1: ConPTY's first upstream write is a DSR
/// cursor-position request and the child shell **does not reach a prompt** until something writes
/// a CPR reply back — 20 bytes, then a hang, forever. So the write path cannot be a pure
/// pass-through of user keystrokes, and a byte on it is not necessarily something a user typed.
/// Anything that logs, records or replays session input needs to be able to tell the two apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOrigin {
    /// Bytes a client sent — a keystroke, a pasted command, `term_answer`'s payload.
    User,
    /// Bytes the daemon generated on the session's behalf. In 2.4 this is exactly the `ESC[1;1R`
    /// stopgap reply to `ESC[6n`; in 2.5 the grid generates the real cursor position and this
    /// stays the origin it writes under.
    Synthesized,
}

/// The terminal side of a PTY-backed session: size, input, and the ordered output stream.
///
/// Only [`pty::PtySpawner`] produces one. A [`ProcessSpawner`] session has no terminal, and
/// [`Spawned::terminal`] is `None` for it — deliberately an `Option` rather than a no-op
/// implementation, so that "this session has no terminal" is a thing a caller has to handle
/// rather than a thing it discovers when `resize` silently does nothing.
pub trait Terminal: Send + Sync {
    /// Resize the pseudoconsole and the recorded grid size **together, under one lock, with no
    /// output processed in between**. There is deliberately no way to resize just one of them:
    /// this is the only mutator of either, and neither the `HPCON` nor the recorded size is
    /// reachable from outside.
    ///
    /// Spike 2.2 §5 arm B is why. A real VT parser that simply never had `Term::resize` called
    /// while the PTY was resized double-counted 9 of 11 markers — nearly as badly as having no
    /// parser at all. Two separate calls a caller could interleave output between reproduce
    /// exactly that.
    ///
    /// Sizes are clamped to >= 1 first (§7 G5 measured `resize(0,0)` returning `Ok(())`).
    ///
    /// **The boundary of the guarantee, stated exactly.** A [`PtyEvent::Resized`] marker is
    /// enqueued into the session's event stream while this call still holds the lock the reader
    /// thread must also hold to enqueue output. So a consumer can never see the two sides in
    /// different orders, never miss the marker, and never process an output event that was
    /// enqueued before the resize *after* it. What this does **not** claim — because no terminal
    /// emulator can — is that bytes still sitting in the OS pipe buffer when `ResizePseudoConsole`
    /// is called are ordered before the marker. Those bytes were produced at the old size and are
    /// delivered after it. Draining them first would mean blocking the resize on a read that may
    /// never return (§7 G1), which is a worse failure than the one it fixes.
    ///
    /// Returning `Ok(())` says nothing about the session being alive: §7 G5 measured `resize`
    /// succeeding after the child exited.
    fn resize(&self, size: TermSize) -> io::Result<()>;

    /// Current size, pinned host, and console-host pid — everything a fixture must record about
    /// the terminal that produced it (spike 2.2 §2).
    fn info(&self) -> TerminalInfo;

    /// Write bytes to the child through the session's single writer.
    ///
    /// **Success here is not evidence the session is alive** — §7 G4 measured writes into a dead
    /// session returning `Ok(())`. The liveness check belongs one layer up, against
    /// [`ExitWaiter`]'s verdict; see [`crate::registry::Session::write_input`].
    fn write(&self, origin: WriteOrigin, bytes: &[u8]) -> io::Result<()>;

    /// 2.4's built-in output consumer: a bounded byte log with a dropped-byte counter.
    ///
    /// This is a **stopgap and is documented as one**. It exists so that the reader thread always
    /// has somewhere to put bytes (a bounded channel with no consumer wedges the PTY, and through
    /// it the child) and so that 2.4's acceptances can read what a shell actually said. 2.5's VT
    /// grid is the real consumer and subscribes via [`Terminal::subscribe`].
    fn output(&self) -> &pty::OutputTap;

    /// Attach a consumer to the ordered event stream, from this moment forward.
    ///
    /// This is the seam 2.5 attaches its grid to. Each subscriber gets its own bounded queue and
    /// its own copy of every event, so subscribing does not steal bytes from anyone — unlike
    /// cloning the PTY reader, which §7 G3 measured doing exactly that. A subscriber that falls
    /// behind its queue has events **dropped, with a count**, rather than stalling the PTY;
    /// [`pty::EventStream::lagged`] is how a consumer learns its view has a hole in it instead of
    /// silently rendering a corrupt grid.
    fn subscribe(&self) -> pty::EventStream;

    /// Release startup capture after every registry-owned consumer is attached.
    /// Eager terminals and non-PTY test doubles need no activation.
    fn activate_output(&self) {}
}

/// The three pieces a spawned session is made of, deliberately kept separate.
///
/// `control` and `waiter` are split because they are used from different threads at the same
/// time and must not contend: the waiter is parked in a blocking `wait()` on its own thread for
/// the whole life of the session, which is precisely when teardown needs to reach the control
/// side. A single object owning both would have to be locked by the waiter for the entire
/// session, and teardown would block on that lock rather than on the child.
pub struct Spawned {
    /// The child's process id, recorded by the daemon **independently of any handle**. Spike 2.2
    /// §1 orphaned a console host that outlived every handle involved, so a lifecycle claim that
    /// reads back the spawn library's own state is not evidence. A pid can be checked against
    /// the real process tree by something outside this program.
    pub pid: u32,
    pub control: Arc<dyn SessionControl>,
    pub waiter: Box<dyn ExitWaiter>,
    /// `Some` exactly for PTY-backed sessions. See [`Terminal`] for why this is an `Option`.
    pub terminal: Option<Arc<dyn Terminal>>,
}

/// Creates sessions. 2.4 supplies a ConPTY-backed implementation of this one method.
pub trait SessionSpawner: Send + Sync {
    fn spawn(&self, spec: &SpawnSpec) -> io::Result<Spawned>;

    /// Registry creation uses deferred capture when the backend supports it.
    /// Existing non-PTY spawners retain their normal spawn behavior.
    fn spawn_deferred(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
        self.spawn(spec)
    }
}

/// Everything teardown needs, callable from any thread while the session is running.
pub trait SessionControl: Send + Sync {
    /// Ask the session to end on its own. In 2.3 this closes the child's stdin (and on Unix
    /// additionally sends `SIGTERM` to its process group); in 2.4 it will do the PTY equivalent.
    ///
    /// A session is entitled to ignore this. That is what the grace window is for, and a session
    /// that ignores it is exactly the wedged case `kill` exists to handle.
    fn request_stop(&self) -> io::Result<()>;

    /// End the session now, with no cooperation from it, and take its descendants with it.
    ///
    /// This must not depend on any handle closing cleanly — that is the whole lesson of spike
    /// 2.2 §1, where teardown-by-handle-drop hung forever *and* leaked a reparented process.
    fn force_kill(&self) -> io::Result<()>;

    /// Release the session's OS resources. **May block forever**; every caller runs it under
    /// [`crate::bounded::run_bounded`]. This is where 2.4's `ClosePseudoConsole` goes.
    fn release(&self);
}

/// Owns whatever must be blocked on to learn that the child exited. Consumed by the dedicated
/// wait thread the registry starts for every session.
pub trait ExitWaiter: Send {
    /// Blocks until the child exits. `Ok(None)` means it exited without a code the OS reported.
    fn wait(self: Box<Self>) -> io::Result<Option<i32>>;
}

/// The 2.3 spawner: an ordinary child process, with the platform's strongest available
/// whole-tree kill attached to it at spawn time.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProcessSpawner;

impl SessionSpawner for ProcessSpawner {
    fn spawn(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
        platform::spawn(spec)
    }
}
