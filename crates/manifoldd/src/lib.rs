//! `manifoldd` — the session daemon.
//!
//! Task 2.3 builds the skeleton: transport, registry, lifecycle, and the teardown discipline.
//! **There is no PTY here.** A session in 2.3 is a plain child process spawned behind
//! [`spawn::SessionSpawner`], the narrow seam task 2.4 replaces with ConPTY. Everything that
//! makes teardown deterministic — the Job Object, the independent pid tracking, the bounded
//! steps, liveness from `wait()` — is built now, against real child processes, so that 2.4
//! inherits it rather than inventing it while also fighting ConPTY.
//!
//! **"Proven" applies to Windows only.** The lifecycle acceptances were measured on Windows 11
//! and the tests that prove them are `#[cfg(windows)]`. [`spawn`]'s Unix implementation is
//! typechecked and has never been executed, and its whole-tree guarantee is weaker by
//! construction — see the verification note at the top of `spawn/unix.rs` before claiming
//! anything about it.
//!
//! # Why the discipline looks paranoid
//!
//! Spike 2.2 (`daemon/spikes/conpty.md`) measured all three of these on this machine:
//!
//! - `ClosePseudoConsole` blocking **indefinitely**, after the child was already killed (§1);
//! - an **orphaned console host** surviving that, reparented and invisible to any check that
//!   walks from the daemon's own children (§1);
//! - a blocking read on the PTY master that does **not** return when the child exits — EOF means
//!   "the master was dropped", not "the child is gone" (§7 G1), and a write into a dead session
//!   succeeds silently (§7 G4).
//!
//! So: every teardown step is bounded and degrades to force-kill rather than hanging; the pid is
//! tracked independently of any handle; and session liveness comes from a dedicated thread in
//! `wait()` and from nothing else.
//!
//! # Layout
//!
//! - [`ipc`] — endpoint naming, bind, connect. Filesystem-path UDS / named pipe, never TCP.
//! - [`spawn`] — the spawn seam and its 2.3 plain-process implementation.
//! - [`registry`] — the session registry and the bounded teardown state machine.
//! - [`server`] — the accept loop and request handling.
//! - [`cli`] — argument parsing and the client side of every subcommand.
//! - [`bounded`] — run something that might never return, and stop waiting on time.
//! - [`vt_grid`] — the per-session headless screen model, fed from [`spawn::Terminal::subscribe`].
//! - [`osc133`] — command anchors, scanned off the raw byte stream *beside* the grid.
//! - [`diff`] — replays an [`osc133::CommandEnvelope`]'s output span against a grid to answer
//!   "what changed since this mark".
//! - [`input_state`] — the per-session assembly of a grid, an OSC 133 scanner and the instrument
//!   that says whether either is actually being fed. What a session is waiting for, and how much
//!   to believe the answer.
//! - [`wedge_detectors`] — the pure text-and-geometry layer [`input_state`] consults: what the
//!   cursor's row says, and whether the cursor is parked at the end of it.
//! - [`monitors`] — task 2.10's event bus: turns [`diff`] and [`input_state`] signals into events a
//!   client is *told* about, through one call that blocks until something actually changed.
//! - [`faults`] — task 2.13's injectable failure seam, compiled out of every product build.

// First, and `#[macro_use]`: `fail_if_armed!` / `fault_note!` are textually scoped, so every
// module that uses them has to be declared after this one.
#[macro_use]
pub mod faults;

pub mod bounded;
pub mod cli;
pub mod diff;
pub mod input_state;
pub mod ipc;
pub mod monitors;
pub mod osc133;
pub mod recorder;
pub mod registry;
pub mod server;
pub mod spawn;
pub mod vt_grid;
pub mod wedge_detectors;
