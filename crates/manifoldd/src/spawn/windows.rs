//! Windows session lifecycle: a Job Object, attached before the child runs an instruction.
//!
//! Spike 2.2 §9 read Codex's production ConPTY implementation and found it creating a Job Object
//! and attaching it **at spawn time**, as a second proc-thread attribute alongside the
//! pseudoconsole. That is the mechanism that makes this task's no-orphan and force-kill
//! acceptances deterministic, and the spike recommends it explicitly for 2.3. `portable-pty` 0.9
//! does not do it, so it is ours to add either way.
//!
//! Why a job rather than `Child::kill()`: `TerminateProcess` kills one process. Spike 2.2 §1
//! leaked an `OpenConsole.exe` whose parent was **already gone** — reparented, so not reachable
//! by walking down from the daemon, and not killed by killing the child we spawned. Job
//! membership is inherited by every descendant automatically and `TerminateJobObject` takes the
//! whole set at once, without depending on any handle closing cleanly.
//!
//! # The spawn dance, and the window it closes
//!
//! Assigning the job *after* `CreateProcess` returns leaves a window in which the child is
//! already running and can spawn a grandchild outside the job — which would then survive
//! teardown as an orphan, silently and only sometimes. So the child is created
//! `CREATE_SUSPENDED`, assigned, and only then resumed. A freshly created process has exactly
//! one thread and it has executed nothing.
//!
//! `std::process::Command` cannot pass a proc-thread attribute list, which is how Codex attaches
//! its job; resuming the child's threads by hand reaches the same guarantee without hand-rolling
//! `CreateProcessW`. Task 2.4 must use the attribute-list form regardless, because ConPTY
//! already requires an attribute list for the pseudoconsole itself — at which point the job
//! becomes the second entry in a list that has to exist anyway, and this file's dance goes away.
//!
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` is set as the backstop: if the daemon dies for any
//! reason — including being killed itself — every handle it holds is closed by the OS, and the
//! job takes its whole process tree down with it. That covers the case no in-process teardown
//! path can: the daemon not getting to run its teardown at all.

use std::io;
use std::mem;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::ptr;
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    OpenThread, ResumeThread, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME,
};

use super::{ExitWaiter, SessionControl, SpawnSpec, Spawned};
use crate::registry::lock;

/// Exit code reported for a process the daemon force-terminated. Chosen to be distinguishable
/// from a plausible program exit code so a `Terminated { code: Some(_) }` in a session record is
/// self-explaining.
const JOB_KILL_EXIT_CODE: u32 = 0x4D46_444B; // "MFDK"

pub fn spawn(spec: &SpawnSpec) -> io::Result<Spawned> {
    // Created before the child exists, so a failure here cannot leave a running process behind.
    let job = Job::create()?;

    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        // stdin is a pipe because closing it is the graceful stop signal Windows does not
        // otherwise provide (there is no SIGTERM). 2.4 replaces all three with the PTY.
        .stdin(Stdio::piped())
        // Null, not inherit: a session's output must not land in the daemon's own stdout, which
        // carries the readiness line clients parse.
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_SUSPENDED);
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }

    let mut child = cmd.spawn()?;
    let pid = child.id();

    if let Err(e) = job.assign(child.as_raw_handle() as HANDLE) {
        // The child is still suspended and has run nothing, so killing it here is total.
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::new(
            e.kind(),
            format!("assigning pid {pid} to its job object: {e}"),
        ));
    }

    if let Err(e) = resume_process(pid) {
        // Now it is in the job, so this reaches anything it might somehow have started.
        let _ = job.terminate();
        let _ = child.wait();
        return Err(io::Error::new(
            e.kind(),
            format!("resuming pid {pid} after job assignment: {e}"),
        ));
    }

    let stdin = child.stdin.take();
    Ok(Spawned {
        pid,
        control: Arc::new(WindowsControl {
            job: Mutex::new(Some(job)),
            stdin: Mutex::new(stdin),
        }),
        waiter: Box::new(ChildWaiter(child)),
        // A pipe-exec session has no terminal. `None` rather than a do-nothing implementation, so
        // that a caller which needs one has to notice.
        terminal: None,
    })
}

struct WindowsControl {
    job: Mutex<Option<Job>>,
    stdin: Mutex<Option<ChildStdin>>,
}

impl SessionControl for WindowsControl {
    fn request_stop(&self) -> io::Result<()> {
        // Dropping the write end is what the child sees as EOF on stdin. A child that reads its
        // input to completion ends; one that never reads it is unaffected, which is the wedged
        // case and is handled by the grace window expiring, not by an error here.
        lock(&self.stdin).take();
        Ok(())
    }

    fn force_kill(&self) -> io::Result<()> {
        match lock(&self.job).as_ref() {
            Some(job) => job.terminate(),
            // Already released, which closed the last handle and — via KILL_ON_JOB_CLOSE — took
            // the tree with it. Nothing left to kill is success, not an error.
            None => Ok(()),
        }
    }

    fn release(&self) {
        lock(&self.stdin).take();
        lock(&self.job).take();
    }
}

struct ChildWaiter(Child);

impl ExitWaiter for ChildWaiter {
    fn wait(mut self: Box<Self>) -> io::Result<Option<i32>> {
        self.0.wait().map(|status| status.code())
    }
}

/// An owned job object handle. Dropping it closes the handle, which — because
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` is set and this is the only handle we ever create —
/// terminates every process still in the job.
///
/// `pub(crate)` for task 2.4: `spawn/pty/windows.rs` attaches the same job through a proc-thread
/// attribute list instead of the create-suspended dance below, and adopts the console host into
/// it. One implementation, two attachment mechanisms — duplicating it would mean two places to
/// get `KILL_ON_JOB_CLOSE` wrong.
pub(crate) struct Job(HANDLE);

// The handle is an opaque kernel object reference; the Win32 calls made on it here are all
// thread-safe, and ownership is single (this struct closes it exactly once, in `Drop`).
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    /// The raw handle, for the one caller that must hand it to `UpdateProcThreadAttribute`.
    /// Borrowed, never owned: the returned value is valid only while `self` is.
    pub(crate) fn handle(&self) -> HANDLE {
        self.0
    }

    pub(crate) fn create() -> io::Result<Self> {
        // SAFETY: null attributes and a null (unnamed) name are both documented as valid.
        let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::other(format!(
                "CreateJobObjectW failed: {}",
                io::Error::last_os_error()
            )));
        }
        let job = Job(handle);

        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is a correctly sized, fully initialised value of the struct the
        // `JobObjectExtendedLimitInformation` class requires.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::addr_of!(info).cast(),
                mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::other(format!(
                "SetInformationJobObject(KILL_ON_JOB_CLOSE) failed: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(job)
    }

    pub(crate) fn assign(&self, process: HANDLE) -> io::Result<()> {
        // SAFETY: both handles are live and owned by the caller for the duration of the call.
        if unsafe { AssignProcessToJobObject(self.0, process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(crate) fn terminate(&self) -> io::Result<()> {
        // SAFETY: `self.0` is a live job handle for as long as `self` exists.
        if unsafe { TerminateJobObject(self.0, JOB_KILL_EXIT_CODE) } == 0 {
            return Err(io::Error::other(format!(
                "TerminateJobObject failed: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: closed exactly once — `Job` is not `Clone` and owns the handle.
        unsafe { CloseHandle(self.0) };
    }
}

/// Resume every thread of a `CREATE_SUSPENDED` process.
///
/// A just-created suspended process has exactly one thread, but the loop does not assume that:
/// leaving a thread suspended would hang the session in a way that looks like the child ignoring
/// us. Resuming nothing at all is an error rather than a silent no-op, because the caller cannot
/// otherwise tell "resumed" from "never found it".
fn resume_process(pid: u32) -> io::Result<()> {
    // SAFETY: documented call; the returned handle is checked and closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::other(format!(
            "CreateToolhelp32Snapshot failed: {}",
            io::Error::last_os_error()
        )));
    }
    let _snapshot = Handle(snapshot);

    let mut entry: THREADENTRY32 = unsafe { mem::zeroed() };
    entry.dwSize = mem::size_of::<THREADENTRY32>() as u32;

    // SAFETY: `entry.dwSize` is set as the API requires, and `entry` outlives the calls.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    let mut resumed = 0usize;
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: opening by id; a null return is checked.
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if !thread.is_null() {
                let owned = Handle(thread);
                // SAFETY: `owned` holds a live thread handle with SUSPEND_RESUME access.
                if unsafe { ResumeThread(owned.0) } != u32::MAX {
                    resumed += 1;
                }
            }
        }
        // SAFETY: same invariants as `Thread32First`.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }

    if resumed == 0 {
        return Err(io::Error::other(format!(
            "found no resumable thread for pid {pid}; it would stay suspended forever"
        )));
    }
    Ok(())
}

/// Closes a borrowed Win32 handle on drop. Local to this file; `Job` has its own `Drop` because
/// its close has meaning beyond releasing a handle.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: closed exactly once — `Handle` is not `Clone` and owns what it wraps.
        unsafe { CloseHandle(self.0) };
    }
}
