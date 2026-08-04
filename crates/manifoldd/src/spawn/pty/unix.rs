//! Unix PTY sessions: **not implemented, and deliberately not faked.**
//!
//! > [!warning] Verification status
//! > There is no Unix PTY here at all. Every measurement behind task 2.4 was made on Windows 11
//! > against ConPTY (`daemon/spikes/conpty.md`), and none of it transfers: `openpty`/`forkpty` has
//! > no `CreatePseudoConsole` handshake, no DSR deadlock at startup, a `SIGWINCH` resize model
//! > instead of `ResizePseudoConsole`, and no console host to orphan. A translation written
//! > without a Unix spike would be a guess wearing the same interface, and the interface is what
//! > 2.5 through 2.13 build against.
//!
//! [`Binding::pin`] therefore fails, with a message that says which file to look at — so a Unix
//! caller learns "this was never built" at the moment it asks, rather than discovering it as a
//! runtime misbehaviour later. [`Binding::spawn`] is `unimplemented!()` and is unreachable:
//! `pin` is the only way to obtain a `Binding`.
//!
//! This file exists so `cargo check --target x86_64-unknown-linux-gnu --all-targets` stays green,
//! which is what keeps the seam honest on the platform that has not been done yet. It is the same
//! discipline as `spawn/unix.rs`, one notch stricter: that file is a real implementation that has
//! never been executed, this one does not claim to be an implementation at all.

use std::io;
use std::path::PathBuf;
use super::super::{SpawnSpec, Spawned};
use super::{ConPtyHost, PinnedHost, PtyOptions};

pub(crate) struct Binding {
    _private: (),
}

impl Binding {
    pub(crate) fn pin(host: &ConPtyHost) -> io::Result<(Self, PinnedHost)> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "PTY sessions are Windows-only in task 2.4 (asked for {host:?}); see the \
                 verification note at the top of crates/manifoldd/src/spawn/pty/unix.rs. Plain \
                 process sessions work on this platform."
            ),
        ))
    }

    pub(crate) fn spawn(
        &self,
        _spec: &SpawnSpec,
        _pinned: &PinnedHost,
        _options: &PtyOptions,
    ) -> io::Result<Spawned> {
        // Unreachable: `pin` never yields a `Binding` on this platform. A panic rather than an
        // error because reaching it would mean the type's own invariant was broken, which is not
        // a condition a caller can handle.
        unimplemented!("no Unix PTY implementation exists; see this file's header")
    }
}

pub(crate) fn what_the_search_path_finds() -> io::Result<Option<PathBuf>> {
    // The hazard being probed is the Windows DLL search order; there is no analogue here, and
    // reporting one would be inventing a measurement.
    Ok(None)
}
