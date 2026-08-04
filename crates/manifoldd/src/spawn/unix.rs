//! Unix session lifecycle: a process group, which is the closest analogue to a Job Object and a
//! materially weaker one.
//!
//! > [!warning] Verification status
//! > This file is **typechecked but never executed**. Every measurement behind task 2.3 was made
//! > on Windows 11 (spikes 2.1 and 2.2 both say so explicitly, and 2.1 §"Platform honesty" says
//! > Seatbelt and Landlock were never run). It is compiled with
//! > `cargo check --target x86_64-unknown-linux-gnu`, so it is known to build; nothing here is
//! > known to *work*. The integration tests that prove the no-orphan and force-kill acceptances
//! > are `#[cfg(windows)]` for exactly this reason — a green suite on Windows says nothing about
//! > this file, and a test that cannot fail here must not be allowed to look like one that can.
//!
//! The child is made a process-group leader at spawn (`process_group(0)`, applied between fork
//! and exec, so there is no window in which it is outside its own group), and teardown signals
//! the negative pgid to reach the whole group.
//!
//! **The asymmetry with Windows is real, and it has two halves. Do not fix only the first one.**
//!
//! 1. *A descendant can escape.* A Job Object cannot be escaped; a process group can — any child
//!    that calls `setsid()` leaves it, and daemonising programs do exactly that on purpose.
//! 2. *There is no backstop if the daemon dies.* This is the larger hole. On Windows the job
//!    carries `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so if the daemon is killed — `SIGKILL`, a
//!    crash, a power-user with Task Manager — the OS closes its handles and the whole session
//!    tree dies with it, without the daemon having run a line of teardown. **Nothing here does
//!    that.** A `SIGKILL`ed daemon on Unix leaks *every* session child, not merely the ones that
//!    called `setsid()`, because the signalling in this file only ever happens if the daemon is
//!    alive to send it.
//!
//! Whoever first runs this on Linux or macOS should treat those as one problem, not two: a cgroup
//! (Linux) closes hole 1 and, with a delegated cgroup the kernel reaps, hole 2 as well, whereas a
//! `PID`-tracking supervisor closes hole 1 and leaves hole 2 entirely open. Fixing the escape and
//! shipping the leak would be the easy mistake, so the guarantee should not be claimed on Unix
//! until both are answered.

use std::io;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

use std::os::unix::process::CommandExt;

use super::{ExitWaiter, SessionControl, SpawnSpec, Spawned};
use crate::registry::lock;

pub fn spawn(spec: &SpawnSpec) -> io::Result<Spawned> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Own group, leader is the child, so pgid == pid. Applied in the child between fork and
        // exec: there is no interval during which the child is running outside its group.
        .process_group(0);
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }

    let mut child = cmd.spawn()?;
    let pid = child.id();
    let stdin = child.stdin.take();

    Ok(Spawned {
        pid,
        control: Arc::new(UnixControl {
            pgid: pid as i32,
            stdin: Mutex::new(stdin),
        }),
        waiter: Box::new(ChildWaiter(child)),
        // A pipe-exec session has no terminal; see the note in `spawn/windows.rs`.
        terminal: None,
    })
}

struct UnixControl {
    pgid: i32,
    stdin: Mutex<Option<ChildStdin>>,
}

impl UnixControl {
    fn signal_group(&self, sig: i32) -> io::Result<()> {
        // SAFETY: `kill` with a negative pid signals the process group; both arguments are
        // plain integers and the call has no memory effects.
        if unsafe { libc::kill(-self.pgid, sig) } != 0 {
            let err = io::Error::last_os_error();
            // The group is already gone. Teardown races the child exiting on its own by
            // construction, so this is the expected outcome of a graceful stop that worked, not
            // a failure.
            if err.raw_os_error() == Some(libc::ESRCH) {
                return Ok(());
            }
            return Err(err);
        }
        Ok(())
    }
}

impl SessionControl for UnixControl {
    fn request_stop(&self) -> io::Result<()> {
        // Both signals of intent: EOF on stdin for a child that reads it, SIGTERM for one that
        // does not. Neither is binding — a session may ignore both, which is the wedged case.
        lock(&self.stdin).take();
        self.signal_group(libc::SIGTERM)
    }

    fn force_kill(&self) -> io::Result<()> {
        self.signal_group(libc::SIGKILL)
    }

    fn release(&self) {
        lock(&self.stdin).take();
    }
}

struct ChildWaiter(Child);

impl ExitWaiter for ChildWaiter {
    fn wait(mut self: Box<Self>) -> io::Result<Option<i32>> {
        self.0.wait().map(|status| status.code())
    }
}
