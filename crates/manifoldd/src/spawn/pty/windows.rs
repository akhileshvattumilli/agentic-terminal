//! ConPTY, bound by hand, and a child created with one proc-thread attribute list carrying both
//! the pseudoconsole and the Job Object.
//!
//! # The spawn shape, and the two windows it closes
//!
//! Spike 2.2 §9 read Codex's production implementation and found exactly this: a job created
//! first, then `ProcThreadAttributeList::new(2)` carrying `set_pseudoconsole` and `set_job`. It is
//! the pattern because it closes the grandchild window *at spawn time* — the child is inside the
//! job before its first instruction, without `spawn/windows.rs`'s create-suspended-assign-resume
//! dance, which exists only because `std::process::Command` cannot pass an attribute list.
//!
//! It does **not** close the second window, and that one is this file's own problem: **the console
//! host is not created by us and is not in the job.** `CreatePseudoConsole` starts
//! `OpenConsole.exe` (or `conhost.exe`) as a child of the *daemon*, before the session's child
//! exists, so no attribute list can reach it. That process is precisely spike 2.2 §1's orphan —
//! reparented, invisible to a walk down from the daemon, and surviving a teardown that only killed
//! what it spawned. So the host is identified by a before/after process snapshot around
//! `CreatePseudoConsole` and **adopted into the session's job**, which makes
//! `TerminateJobObject` and `KILL_ON_JOB_CLOSE` cover it too.
//!
//! Identification can fail — a future Windows could name the host something else, or start it
//! lazily. That is why it is `Option<u32>` all the way out to `SessionInfo`: a session whose
//! console host the daemon cannot name is a session whose no-orphan guarantee is weaker, and
//! that has to be visible rather than assumed away.
//!
//! # Teardown order: kill the tree first, then handles, then the pseudoconsole
//!
//! The brief expected `release`'s hazard to be spike 2.2 §1's `ClosePseudoConsole` blocking
//! forever on a session whose cursor-position handshake was never answered, and expected that
//! session to be the reproducer that finally makes `Teardown::release_timed_out` true. **Neither
//! held, and what was measured instead is why this order is what it is.**
//!
//! Reconstructing §1's configuration exactly — `inherit_cursor` on, the reply suppressed —
//! produced a session in which *several* teardown primitives stall while the console host is
//! alive and wedged, and not reproducibly the same one twice:
//!
//! - `ClosePseudoConsole` took over 750 ms on one run and returned inside 750 ms on another;
//! - closing the **output read handle** under the reader's pending `ReadFile` stalled;
//! - closing the **job handle** while a `ClosePseudoConsole` was in flight stalled, so the
//!   `KILL_ON_JOB_CLOSE` teardown got stuck behind the same console state.
//!
//! The common factor is a live but wedged console host, and every one of those calls returns once
//! it is gone. So `release` takes the tree down first — which also takes the adopted console host
//! — and only then closes handles and the pseudoconsole. Two consequences worth stating plainly:
//! `teardown` calling `force_kill` before `release` is load-bearing for the same reason, and
//! `release_timed_out` remains a report this machine does not currently produce rather than a
//! path 2.4 made reachable. Its plumbing is covered by `registry`'s
//! `a_release_that_never_returns_does_not_hang_teardown`.
//!
//! The stalls above are still not covered by an automated test. One was written and withdrawn: it
//! has to leave a wedged console host alive to measure anything, and in that state its own cleanup
//! stalls — it hung the suite twice and leaked a `cmd.exe` and a `conhost.exe` once. A test that
//! can only run by putting the machine somewhere it cannot reliably return from is worse than a
//! recorded measurement, so this is a recorded measurement.
//!
//! **What task 2.13 did and did not change about that.** It did not reproduce the stalls. What it
//! established is that a wedged session is now *safe to create and dispose of* in a test — which
//! is a consequence of the order this section argues for — and it used that to measure two things
//! the 2.4 record could only reason about: that `release` reaches `ClosePseudoConsole` only after
//! the tree is observably reaped (`release_reaches_closepseudoconsole_only_after_the_tree_is_dead`,
//! on a real wedged session with no force-kill in front of it), and that a wedged host **still
//! drains its input pipe**, so the writer-parked-forever residual has no reproducer here (see
//! `SharedHandle`). The stall itself remains a measurement in this comment and nothing more.

use std::ffi::c_void;
use std::io;
use std::mem;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HMODULE, INVALID_HANDLE_VALUE, MAX_PATH, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetProcAddress, LoadLibraryExW, LoadLibraryW,
    LOAD_WITH_ALTERED_SEARCH_PATH,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetCurrentProcessId, GetExitCodeProcess, OpenProcess, TerminateProcess,
    WaitForSingleObject,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, PROCESS_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_TERMINATE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use super::super::platform::Job;
use super::super::{ExitWaiter, SessionControl, SpawnSpec, Spawned, Terminal};
use super::bridge::{Bridge, RawReader, RawWriter};
use super::{
    build_command_line, wide, wide_path, ConPtyHost, PinnedHost, PtyOptions, PtyTerminal,
};
use crate::bounded::run_bounded;
use crate::registry::{lock, RELEASE_DEADLINE};
use protocol::daemon_msg::TermSize;

// ---------------------------------------------------------------------------------------------
// Win32 pieces windows-sys does not carry, or carries in a shape this file cannot use
// ---------------------------------------------------------------------------------------------

/// `ProcThreadAttributeValue(22, FALSE, TRUE, FALSE)` — 22 | 0x00020000.
const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
/// `ProcThreadAttributeValue(13, FALSE, TRUE, FALSE)` — 13 | 0x00020000.
const PROC_THREAD_ATTRIBUTE_JOB_LIST: usize = 0x0002_000D;

/// `PSEUDOCONSOLE_RESIZE_QUIRK`.
///
/// Set because `portable-pty` 0.9 ORs it into **every** `CreatePseudoConsole` call (spike 2.2 §2
/// identifies the single call site), so every number in spike 2.2 — the 749-byte / 11-marker
/// repaint, the exact `40x120` the child reported after a resize — was measured with it on.
/// Matching that keeps the daemon inside the regime 2.5 is being designed against. Per §2 this is
/// **not** the lever that makes the two hosts differ: both receive this identical flag and they
/// diverge anyway.
const PSEUDOCONSOLE_RESIZE_QUIRK: u32 = 0x2;

/// `E_FAIL`, the HRESULT the injectable seam reports when a test arms `CreatePseudoConsole` or
/// `ResizePseudoConsole`. It is what a ConPTY host returns when it cannot start its console host,
/// so the arm under test sees exactly the value a real failure would deliver.
#[cfg(feature = "win32-fault-injection")]
const E_FAIL: i32 = -2_147_467_259; // 0x80004005

/// `PSEUDOCONSOLE_INHERIT_CURSOR` — **the actual cause of spike 2.2 §1's startup deadlock**, and
/// off by default here.
///
/// The spike concluded that "the first thing ConPTY writes upstream is a DSR cursor-position
/// request" and that the child shell never reaches a prompt until something replies. That is
/// true of what it measured, but the cause was one flag: `portable-pty` 0.9 passes
/// `PSUEDOCONSOLE_INHERIT_CURSOR | PSEUDOCONSOLE_RESIZE_QUIRK | PSEUDOCONSOLE_WIN32_INPUT_MODE`
/// on every `CreatePseudoConsole` (`win/psuedocon.rs:82-90`), and `INHERIT_CURSOR` is what makes
/// ConPTY ask the terminal where the cursor is — so that a pseudoconsole attached to an
/// already-drawn screen can carry on from the right place. Measured here, with our own binding
/// and the flag off: **`ESC[6n` is never sent, and `cmd` and PowerShell reach a prompt with no
/// reply from anyone.**
///
/// A daemon-owned session starts on a fresh grid with nothing to inherit, so the flag buys
/// nothing and costs a mandatory startup handshake that every session must then be rescued from.
/// Leaving it off removes that failure mode at its source rather than surviving it.
///
/// It stays reachable as [`super::PtyOptions::inherit_cursor`] for two reasons: it is how this
/// file's tests reconstruct the configuration spike 2.2 measured, and a future task that attaches
/// a pseudoconsole to an already-drawn grid will need it.
const PSEUDOCONSOLE_INHERIT_CURSOR: u32 = 0x1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Coord {
    x: i16,
    y: i16,
}

impl From<TermSize> for Coord {
    fn from(size: TermSize) -> Self {
        let size = size.clamped();
        Coord {
            x: size.cols.min(i16::MAX as u16) as i16,
            y: size.rows.min(i16::MAX as u16) as i16,
        }
    }
}

type Hpcon = *mut c_void;

type CreatePseudoConsoleFn =
    unsafe extern "system" fn(Coord, HANDLE, HANDLE, u32, *mut Hpcon) -> i32;
type ResizePseudoConsoleFn = unsafe extern "system" fn(Hpcon, Coord) -> i32;
type ClosePseudoConsoleFn = unsafe extern "system" fn(Hpcon);

// The attribute-list API is declared here rather than taken from `windows-sys` because the
// generated binding wraps the list pointer in a newtype whose only constructor is another
// generated call; a raw `*mut c_void` is what the three functions actually take and is what the
// buffer this file allocates actually is.
#[link(name = "kernel32")]
extern "system" {
    fn InitializeProcThreadAttributeList(
        list: *mut c_void,
        count: u32,
        flags: u32,
        size: *mut usize,
    ) -> i32;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *const c_void,
        size: usize,
        previous: *mut c_void,
        return_size: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
}

fn last_error(what: &str) -> io::Error {
    io::Error::other(format!("{what}: {}", io::Error::last_os_error()))
}

fn hresult(what: &str, hr: i32) -> io::Result<()> {
    if hr < 0 {
        return Err(io::Error::other(format!("{what} failed: HRESULT {hr:#010x}")));
    }
    Ok(())
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

// ---------------------------------------------------------------------------------------------
// The pin
// ---------------------------------------------------------------------------------------------

/// The ConPTY entry points, resolved from one specific module.
pub(crate) struct Binding {
    create: CreatePseudoConsoleFn,
    resize: ResizePseudoConsoleFn,
    close: ClosePseudoConsoleFn,
}

// The three values are plain function pointers into a module that is never freed (see `pin`),
// and the module handle itself is not retained. Nothing here has interior state.
unsafe impl Send for Binding {}
unsafe impl Sync for Binding {}

fn system_directory() -> io::Result<PathBuf> {
    let mut buf = [0u16; MAX_PATH as usize + 1];
    // SAFETY: `buf` is writable for the length passed.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 || len as usize >= buf.len() {
        return Err(last_error("GetSystemDirectoryW"));
    }
    Ok(PathBuf::from(from_wide(&buf[..len as usize])))
}

fn module_path(module: HMODULE) -> io::Result<PathBuf> {
    let mut buf = [0u16; 32768];
    // SAFETY: `buf` is writable for the length passed; a zero return is checked.
    let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 {
        return Err(last_error("GetModuleFileNameW"));
    }
    Ok(PathBuf::from(from_wide(&buf[..len as usize])))
}

/// Load the module a host names, **without** binding anything to it.
fn open_module(host: &ConPtyHost) -> io::Result<(HMODULE, &'static str)> {
    let (module, kind) = match host {
        ConPtyHost::System => {
            let path = system_directory()?.join("kernel32.dll");
            let wide = wide_path(&path);
            // SAFETY: a null-terminated absolute path. kernel32 is already mapped in every
            // process, so this raises its reference count and returns the module the OS loaded —
            // it cannot introduce a second implementation.
            let module = unsafe { LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), 0) };
            (module, "os-kernel32")
        }
        ConPtyHost::Sideloaded(path) => {
            if !path.is_absolute() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "a sideloaded ConPTY host must be named by absolute path, got {}; a \
                         relative name is resolved by the DLL search order, which is the very \
                         thing pinning exists to take away",
                        path.display()
                    ),
                ));
            }
            let wide = wide_path(path);
            // SAFETY: null-terminated absolute path. ALTERED_SEARCH_PATH so the DLL's own
            // dependencies resolve from its directory — a sideloaded conpty.dll ships an
            // `OpenConsole.exe` next to it and expects to find it there.
            let module = unsafe {
                LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH)
            };
            (module, "sideloaded")
        }
        ConPtyHost::SearchPath => {
            let name = wide("conpty.dll");
            // SAFETY: null-terminated name. This is deliberately the unqualified form — it is
            // the hazard under test, not a code path the daemon selects.
            let module = unsafe { LoadLibraryW(name.as_ptr()) };
            (module, "search-path")
        }
    };
    if module.is_null() {
        return Err(io::Error::other(format!(
            "loading the ConPTY host for {host:?}: {}",
            io::Error::last_os_error()
        )));
    }
    Ok((module, kind))
}

impl Binding {
    /// Resolve the three ConPTY entry points from the named host and report which module answered.
    ///
    /// **The module is never freed.** Freeing it would invalidate the function pointers under any
    /// session still running, and for [`ConPtyHost::System`] it would be a reference-count
    /// decrement on kernel32 — a thing no process should do. One module handle per distinct host
    /// per process is the entire cost.
    pub(crate) fn pin(host: &ConPtyHost) -> io::Result<(Self, PinnedHost)> {
        let (module, kind) = open_module(host)?;
        // Read back rather than report what was asked for. Spike 2.2 §2's failure is a host that
        // is silently *not* the one you named; only the loaded module knows the truth.
        let path = module_path(module)?;

        let create: CreatePseudoConsoleFn = unsafe { entry(module, b"CreatePseudoConsole\0")? };
        let resize: ResizePseudoConsoleFn = unsafe { entry(module, b"ResizePseudoConsole\0")? };
        let close: ClosePseudoConsoleFn = unsafe { entry(module, b"ClosePseudoConsole\0")? };

        Ok((
            Binding {
                create,
                resize,
                close,
            },
            PinnedHost { kind, path },
        ))
    }
}

/// Resolve one export and transmute it to the expected signature.
///
/// # Safety
///
/// The caller asserts that `name` in `module` has the signature `F`. The three ConPTY exports
/// have had stable signatures since Windows 10 1809 and are declared in `consoleapi.h`.
unsafe fn entry<F: Copy>(module: HMODULE, name: &[u8]) -> io::Result<F> {
    debug_assert_eq!(mem::size_of::<F>(), mem::size_of::<usize>());
    let proc = GetProcAddress(module, name.as_ptr());
    match proc {
        Some(p) => Ok(mem::transmute_copy(&p)),
        None => Err(io::Error::other(format!(
            "{} does not export {}; it is not a ConPTY implementation",
            module_path(module)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "the pinned module".into()),
            String::from_utf8_lossy(&name[..name.len() - 1]),
        ))),
    }
}

pub(crate) fn what_the_search_path_finds() -> io::Result<Option<PathBuf>> {
    let name = wide("conpty.dll");
    // SAFETY: null-terminated name; the handle is not freed, matching `pin`.
    let module = unsafe { LoadLibraryW(name.as_ptr()) };
    if module.is_null() {
        return Ok(None);
    }
    module_path(module).map(Some)
}

// ---------------------------------------------------------------------------------------------
// Handles
// ---------------------------------------------------------------------------------------------

/// A pipe handle whose close is owned by the single thread that does I/O on it.
///
/// # Why not "close it from teardown and let the pending read fail"
///
/// That is what this used to do, and the residual was described here as "a read already inside
/// the kernel when the close lands ... fails". **That understated it.** Windows recycles handle
/// values aggressively. Between `get()` returning a raw `HANDLE` and `ReadFile`/`WriteFile`
/// consuming it, another thread closing that handle frees the value — and a concurrent
/// `CreatePipe` for a *different session* can be handed the same value. The parked call then
/// performs real I/O on an unrelated object: at best an error, at worst one session's reader
/// consuming another session's bytes. Nothing in the type system or the swap-to-null prevents
/// that, because the raw value has already escaped the atomic by the time the syscall runs.
///
/// # What is done instead
///
/// The handle is closed **only by the thread that reads or writes it**, from
/// [`super::bridge::RawReader::close`] / [`super::bridge::RawWriter::close`], after that thread's
/// loop has ended. Nothing else closes it while the session is live: `release` no longer touches
/// these handles at all. Unblocking the parked I/O is the *job's* responsibility instead —
/// `release` drops the job, `KILL_ON_JOB_CLOSE` takes the console host, the OS closes the pipe's
/// far end, and the pending `ReadFile` completes on its own. That is the same event the old code
/// was trying to force, arrived at without a cross-thread close.
///
/// The swap-to-null is kept: it makes the close idempotent, so the `Drop` below cannot double-close
/// a handle its owning thread already released.
///
/// **The recycle race itself is still not reproducible, and that has not changed.** Handing a
/// specific freed handle value to a concurrent `CreatePipe` inside a microseconds-wide window
/// cannot be forced from Rust. What task 2.13's seam made testable is the *property the fix rests
/// on*, which is a different and checkable claim: every close of a session's pipe handles is
/// performed by that handle's own I/O thread, and `release` performs none. Each close notes the
/// closing thread's name into the seam's log, and
/// `only_the_io_thread_closes_its_own_handle_and_release_closes_neither` asserts the attribution
/// (`spawn/pty/windows.rs` tests). A cross-thread close reintroduced anywhere fails that test by
/// name, which is the regression the structural argument exists to prevent.
///
/// **The residual, and it is now measured rather than inferred.** The disclosure was: if an I/O
/// thread never returns — a `WriteFile` into a console host that outlives even the job kill — its
/// handle is never closed and leaks for the life of the daemon. 2.4 could not test that, because
/// the test needs a wedged console host left alive and the 2.4-era one hung the suite twice.
///
/// 2.13 measured it, because 2.4's own teardown-order fix made a wedged session disposable:
/// `a_wedged_host_still_drains_its_input_so_the_writer_never_parks`. **The premise does not hold
/// on 10.0.26200.** A wedged console host — `INHERIT_CURSOR` on, nothing ever answering its
/// cursor query — still consumes its input pipe. The writer falls *behind* (a tight producer
/// outruns it after 259 accepted 4 KiB writes) but it never stalls: 257 `WriteFile` calls
/// complete in the next two seconds and the backlog drains to zero. There is no parked write here
/// for the job kill to reach.
///
/// **What ends the writer thread, then, depends on the writer's state — and neither reaper is
/// what does it in the steady case.** Idle in `recv()`, which is where the writer sits once its
/// queue has drained, only [`super::bridge::Bridge::shutdown`] ends it: it is not blocked on the
/// pipe at all, so neither the job kill nor `ClosePseudoConsole` has anything to interrupt.
/// Mid-`WriteFile`, the job drop ends it as well, by killing the host and breaking the pipe.
/// `ClosePseudoConsole` alone ends it in neither state. Measured by isolating mutation on a clone
/// at `4697dd5`, every mutant compiled.
///
/// That distinction is easy to lose, and this record lost it once: an earlier version of it read
/// "the job drop alone ends the writer", which was measured against a *superseded* form of the
/// test whose faulty positive control broke out of its sampling loop while the backlog was still
/// draining — so `release` ran mid-write and selected the other cell of the table. The shipped
/// test drains for two seconds first and therefore exercises the **idle-writer** path,
/// deliberately: that is the steady state a real teardown meets.
///
/// So the residual is **not reachable by the route it was written about**, and that is as far as
/// the measurement goes. It is not proven unreachable in general — a console host that stopped
/// reading its input, or one that survived the job kill, would still strand the thread, and
/// nothing available here produces either. The disclosure stays; what changed is that its named
/// scenario has been tried and does not occur.
struct SharedHandle {
    raw: AtomicIsize,
    /// Which of the session's handles this is, for the ownership assertion above. Present only
    /// under the fault-injection feature, so a product build carries no extra word.
    #[cfg(feature = "win32-fault-injection")]
    label: &'static str,
}

/// The current thread's name, for the handle-ownership attribution.
#[cfg(feature = "win32-fault-injection")]
fn current_thread_label() -> String {
    std::thread::current()
        .name()
        .unwrap_or("<unnamed>")
        .to_string()
}

impl SharedHandle {
    fn new(handle: HANDLE, label: &'static str) -> Self {
        #[cfg(not(feature = "win32-fault-injection"))]
        let _ = label;
        SharedHandle {
            raw: AtomicIsize::new(handle as isize),
            #[cfg(feature = "win32-fault-injection")]
            label,
        }
    }

    fn get(&self) -> Option<HANDLE> {
        match self.raw.load(Ordering::SeqCst) {
            0 => None,
            raw => Some(raw as HANDLE),
        }
    }

    fn close(&self) {
        let raw = self.raw.swap(0, Ordering::SeqCst);
        if raw != 0 {
            // The swap is what makes this attribution trustworthy: exactly one caller ever
            // observes a non-zero value, so exactly one thread name is ever recorded per handle.
            fault_note!("handle-closed:{}:{}", self.label, current_thread_label());
            // SAFETY: the swap makes this the only caller that observes a non-zero value, so the
            // handle is closed exactly once.
            unsafe { CloseHandle(raw as HANDLE) };
        }
    }
}

impl Drop for SharedHandle {
    fn drop(&mut self) {
        self.close();
    }
}

struct PipeReader(Arc<SharedHandle>);

impl RawReader for PipeReader {
    fn close(&mut self) {
        self.0.close();
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(handle) = self.0.get() else {
            return Ok(0);
        };
        let mut read = 0u32;
        // SAFETY: `buf` is writable for `buf.len()`; `read` is a live out-parameter.
        let ok = unsafe {
            ReadFile(
                handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut read,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            // ERROR_BROKEN_PIPE is the normal end of a pseudoconsole's output, not a fault.
            if err.raw_os_error() == Some(109) {
                return Ok(0);
            }
            return Err(err);
        }
        Ok(read as usize)
    }
}

struct PipeWriter(Arc<SharedHandle>);

impl RawWriter for PipeWriter {
    fn close(&self) {
        self.0.close();
    }

    fn write_all(&self, bytes: &[u8]) -> io::Result<()> {
        let mut at = 0;
        while at < bytes.len() {
            let Some(handle) = self.0.get() else {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "the session's input handle has been released",
                ));
            };
            let mut written = 0u32;
            // The pair of notes is what makes "the writer is parked in `WriteFile`" a thing a test
            // can *observe* rather than infer. `Bridge::write` returning `WouldBlock` does not
            // establish it — a full queue is equally what a tight producer loop produces against a
            // writer that is draining perfectly well, and that mistake was made here before these
            // notes existed. An `enter` with no matching `returned` is the real thing.
            fault_note!("write:enter");
            // SAFETY: `bytes[at..]` is readable for the length passed.
            let ok = unsafe {
                WriteFile(
                    handle,
                    bytes[at..].as_ptr(),
                    (bytes.len() - at) as u32,
                    &mut written,
                    ptr::null_mut(),
                )
            };
            fault_note!("write:returned");
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            if written == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "WriteFile accepted no bytes",
                ));
            }
            at += written as usize;
        }
        Ok(())
    }
}

fn create_pipe() -> io::Result<(HANDLE, HANDLE)> {
    let mut read: HANDLE = ptr::null_mut();
    let mut write: HANDLE = ptr::null_mut();
    // Not inheritable: the child gets its ends through the pseudoconsole, not through handle
    // inheritance, and `CreateProcessW` below passes `bInheritHandles = FALSE`.
    let attrs = SECURITY_ATTRIBUTES {
        nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 0,
    };
    // SAFETY: both out-parameters are live; `attrs` is correctly sized.
    if unsafe { CreatePipe(&mut read, &mut write, &attrs, 0) } == 0 {
        return Err(last_error("CreatePipe"));
    }
    Ok((read, write))
}

// ---------------------------------------------------------------------------------------------
// The pseudoconsole
// ---------------------------------------------------------------------------------------------

struct ConPty {
    hpc: Hpcon,
    resize: ResizePseudoConsoleFn,
    close: ClosePseudoConsoleFn,
}

// The `HPCON` is an opaque kernel-side reference used from whichever thread holds the mutex that
// guards it; ownership is single and it is closed exactly once.
unsafe impl Send for ConPty {}
unsafe impl Sync for ConPty {}

/// The pseudoconsole, and the mutex that keeps `resize` and `release` off each other.
pub(crate) struct PtyCore {
    conpty: Mutex<Option<ConPty>>,
}

/// What [`PtyTerminal`] calls inside the publisher's lock. Split out as a trait so `pty/mod.rs`
/// stays platform-neutral.
pub(crate) trait Resizer: Send + Sync {
    fn resize(&self, size: TermSize) -> io::Result<()>;
}

impl Resizer for PtyCore {
    fn resize(&self, size: TermSize) -> io::Result<()> {
        let guard = lock(&self.conpty);
        let Some(pty) = guard.as_ref() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the session's pseudoconsole has been released",
            ));
        };
        // Reported with what survives it, because a failing resize is *not* a failing session.
        // `resize_under_lock` runs this before it touches the recorded size or publishes a
        // marker, so a caller that sees this error is looking at a session still running at its
        // previous size — not one whose two sides have drifted apart.
        hresult("ResizePseudoConsole", resize_pseudoconsole(pty, size.into())).map_err(|e| {
            io::Error::other(format!(
                "{e}; the session is still running at its previous size and neither side moved"
            ))
        })
    }
}

/// `ResizePseudoConsole`, with the seam's failure arm in front of it.
///
/// Split out so the injection is one `cfg`-gated early return rather than a branch woven into
/// the call: with the feature off this function *is* the `unsafe` call and nothing else.
fn resize_pseudoconsole(pty: &ConPty, size: Coord) -> i32 {
    #[cfg(feature = "win32-fault-injection")]
    if crate::faults::armed(crate::faults::FaultPoint::ResizePseudoConsole) {
        return E_FAIL;
    }
    // SAFETY: `hpc` is live for as long as it is in the mutex, and the caller holds it.
    unsafe { (pty.resize)(pty.hpc, size) }
}

impl PtyCore {
    /// Take the pseudoconsole out and close it. **Allowed to block, and treated as such** — spike
    /// 2.2 §1 measured it never returning, and although 2.4 could not reproduce that (see
    /// "Teardown order" above), it was measured taking over 750 ms once, so every caller still
    /// runs it under [`crate::bounded::run_bounded`].
    ///
    /// The `ConPty` is moved out of the mutex *before* the close, so a `resize` racing teardown
    /// gets a clean `BrokenPipe` instead of blocking forever behind a call that never comes back.
    fn close(&self) {
        let taken = lock(&self.conpty).take();
        if let Some(pty) = taken {
            fault_note!("conpty:close-enter");
            // SAFETY: sole owner; called at most once because the value was moved out.
            unsafe { (pty.close)(pty.hpc) };
            fault_note!("conpty:close-returned");
        }
    }
}

/// Whether `pid` names a process that is still running.
///
/// Used by the seam's tests as a **positive control**: every leak assertion checks the process was
/// alive before the step under test and gone after it, so "no process found" cannot pass for
/// "cleaned up" when the process was never started. Pid reuse is a theoretical confounder and an
/// irrelevant one at the seconds-long scale these tests run at.
#[cfg(feature = "win32-fault-injection")]
pub(crate) fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
    /// `STILL_ACTIVE`.
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: opening by id; a null return is checked and the handle is closed exactly once.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok != 0 && code == STILL_ACTIVE
    }
}

/// Poll until `pid` is gone, or give up.
///
/// A single sample is not enough: `TerminateJobObject` and `KILL_ON_JOB_CLOSE` both *initiate*
/// termination rather than waiting for it, so a leak assertion taken immediately after a teardown
/// step races the kernel and fails intermittently for the wrong reason. The bound is what stops
/// this from becoming the hang it is checking for.
#[cfg(all(test, feature = "win32-fault-injection"))]
pub(crate) fn wait_until_dead(pid: u32, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if !process_alive(pid) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------------------------------------
// Console-host identification
// ---------------------------------------------------------------------------------------------

/// Serialises the snapshot / create / snapshot sequence so two concurrent session creations
/// cannot attribute each other's console host.
fn host_identification_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Pids of every console-host process that is currently a direct child of this process.
fn console_hosts_of_self() -> io::Result<Vec<u32>> {
    // SAFETY: documented call; the handle is checked and closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(last_error("CreateToolhelp32Snapshot(PROCESS)"));
    }
    struct Snapshot(HANDLE);
    impl Drop for Snapshot {
        fn drop(&mut self) {
            // SAFETY: closed exactly once; this type owns it and is not `Clone`.
            unsafe { CloseHandle(self.0) };
        }
    }
    let _snapshot = Snapshot(snapshot);

    // SAFETY: `GetCurrentProcessId` has no preconditions.
    let me = unsafe { GetCurrentProcessId() };
    let mut entry: PROCESSENTRY32W = unsafe { mem::zeroed() };
    entry.dwSize = mem::size_of::<PROCESSENTRY32W>() as u32;

    let mut found = Vec::new();
    // SAFETY: `dwSize` is set as the API requires and `entry` outlives the calls.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32ParentProcessID == me {
            let name = from_wide(&entry.szExeFile).to_ascii_lowercase();
            if name == "openconsole.exe" || name == "conhost.exe" {
                found.push(entry.th32ProcessID);
            }
        }
        // SAFETY: same invariants as `Process32FirstW`.
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    Ok(found)
}

/// Kill one process without going through any job object.
///
/// Used only where the job demonstrably cannot reach it: a console host whose adoption failed, or
/// one that was never identified. Best-effort by construction -- the pid may already be gone, and
/// a failure here has no better recourse than the disclosure on `TerminalInfo::console_host_pid`.
fn terminate_by_pid(pid: u32) {
    // SAFETY: opening by id; a null return is checked and the handle is closed exactly once.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !handle.is_null() {
            TerminateProcess(handle, 1);
            CloseHandle(handle);
        }
    }
}

/// Put `pid` into `job`, so the whole-tree kill and `KILL_ON_JOB_CLOSE` reach it.
fn adopt_into_job(job: &Job, pid: u32) -> io::Result<()> {
    // SAFETY: opening by id; a null return is checked.
    let handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
        return Err(last_error(&format!("OpenProcess({pid})")));
    }
    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: closed exactly once; this type owns it and is not `Clone`.
            unsafe { CloseHandle(self.0) };
        }
    }
    let owned = Owned(handle);
    // Armed *after* the handle is open, so the arm under test is the one that has something to
    // clean up: `Owned::drop` must still close it. `ERROR_ACCESS_DENIED` is what
    // `AssignProcessToJobObject` genuinely returns when the target is already in a job that
    // cannot be nested.
    fail_if_armed!(
        crate::faults::FaultPoint::AdoptIntoJob,
        io::Error::from_raw_os_error(5)
    );
    job.assign(owned.0)
}

// ---------------------------------------------------------------------------------------------
// Spawn
// ---------------------------------------------------------------------------------------------

impl Binding {
    /// `CreatePseudoConsole`, with the seam's failure arm in front of it. Same shape and same
    /// reason as [`resize_pseudoconsole`]: with the feature off this is the `unsafe` call alone.
    ///
    /// The injected arm does **not** call through, so no pseudoconsole is created and none is
    /// leaked — which is what makes the caller's handle cleanup the only thing under test.
    fn create_pseudoconsole(
        &self,
        size: Coord,
        input: HANDLE,
        output: HANDLE,
        flags: u32,
        out: *mut Hpcon,
    ) -> i32 {
        #[cfg(feature = "win32-fault-injection")]
        if crate::faults::armed(crate::faults::FaultPoint::CreatePseudoConsole) {
            return E_FAIL;
        }
        // SAFETY: the two handles are live pipe ends and `out` is a live out-parameter.
        unsafe { (self.create)(size, input, output, flags, out) }
    }

    pub(crate) fn spawn(
        &self,
        spec: &SpawnSpec,
        pinned: &PinnedHost,
        options: &PtyOptions,
        defer_output: bool,
    ) -> io::Result<Spawned> {
        let size = spec.size.clamped();

        // Created before anything else exists, so a failure below cannot leave a process behind.
        let job = Job::create()?;

        let (hpc, console_host_pid, input_write, output_read) = {
            let _serialised = lock(host_identification_lock());
            // A FAILED "before" snapshot disables identification entirely rather than defaulting
            // to empty. With an empty `before`, a console host belonging to a *different* live
            // session would look new here, and adopting it into this session's job would mean
            // tearing this session down kills the other session's console host. Reporting
            // `console_host_pid: None` is a disclosed weaker guarantee; misattribution is a
            // silent wrong one.
            let before = console_hosts_of_self().ok();

            let (input_read, input_write) = create_pipe()?;
            let (output_read, output_write) = match create_pipe() {
                Ok(pair) => pair,
                Err(e) => {
                    // SAFETY: both handles are live and owned here.
                    unsafe {
                        CloseHandle(input_read);
                        CloseHandle(input_write);
                    }
                    return Err(e);
                }
            };

            let mut flags = PSEUDOCONSOLE_RESIZE_QUIRK;
            if options.inherit_cursor {
                flags |= PSEUDOCONSOLE_INHERIT_CURSOR;
            }
            let mut hpc: Hpcon = ptr::null_mut();
            let hr = self.create_pseudoconsole(size.into(), input_read, output_write, flags, &mut hpc);
            // The pseudoconsole duplicates what it needs; keeping our copy of the output write
            // end would mean the reader never sees EOF, because a handle to the write side would
            // still be open in this process.
            // SAFETY: both are live handles this function created and still owns.
            unsafe {
                CloseHandle(input_read);
                CloseHandle(output_write);
            }
            if let Err(e) = hresult("CreatePseudoConsole", hr) {
                // SAFETY: both are live handles this function created and still owns.
                unsafe {
                    CloseHandle(input_write);
                    CloseHandle(output_read);
                }
                // Named host, named consequence, and no invented fallback. The Win11 floor means
                // there is no winpty path to degrade to and none is bundled, so a message hinting
                // at one would send the reader looking for a switch that does not exist.
                return Err(io::Error::other(format!(
                    "{e}; the pinned ConPTY host is {pinned}. PTY-backed sessions cannot be \
                     created while this persists. Sessions created without a terminal are \
                     unaffected — they do not go through ConPTY at all — and there is no \
                     alternative PTY implementation to fall back to on this platform."
                )));
            }

            // `find`, not `collect`: **only the FIRST new console host is adopted.** Every
            // implementation measured here starts exactly one per `CreatePseudoConsole`, so this
            // is right today. If a future or third-party host ever started two, the sibling would
            // stay outside the job and outside `TerminalInfo::console_host_pid` -- surviving
            // teardown with nothing reporting it exists. Whoever changes hosts should re-check
            // this assumption rather than inherit it.
            let host = match (before, console_hosts_of_self()) {
                (Some(before), Ok(after)) => after.into_iter().find(|pid| !before.contains(pid)),
                _ => None,
            };
            (hpc, host, input_write, output_read)
        };

        let core = Arc::new(PtyCore {
            conpty: Mutex::new(Some(ConPty {
                hpc,
                resize: self.resize,
                close: self.close,
            })),
        });
        let input = Arc::new(SharedHandle::new(input_write, "input"));
        let output = Arc::new(SharedHandle::new(output_read, "output"));

        // From here on, every failure path goes through `abandon`.
        //
        // **The order is the same one `release` uses, and for the same measured reason**: the job
        // goes first, which takes the child and the adopted console host, and only then is the
        // pseudoconsole closed. Closing it while a console host is alive with nothing draining
        // its output pipe is the configuration in which teardown primitives were measured
        // stalling (see "Teardown order" above) — and on this path nothing *is* draining it,
        // because the bridge's reader thread does not exist yet. The two pipe handles are owned
        // by `input`/`output`, whose `SharedHandle::drop` closes them when this function returns.
        // **`adopted` is why this is not just `drop(job)` followed by `core.close()`.**
        //
        // Dropping the job only reaches the console host if the host is *in* the job, and there
        // are two failure paths on which it is not: adoption failed, and identification returned
        // `None`. On those `drop(job)` removes nothing and the host is still alive, with nothing
        // draining its output pipe — the bridge does not exist yet on the adopt-failure and
        // `create_child`-failure arms, and failed to start on the third.
        //
        // **How close that is to the measured stall, stated exactly.** "Teardown order" above
        // measured the stall with the output read handle *closed* and the host alive. Here the
        // handle is *open but unread* (it closes later, when these locals drop). Those are not
        // the same configuration, and the reasoning that a host with nobody consuming its output
        // can leave `ClosePseudoConsole` waiting remains an inference.
        //
        // The fix is therefore written to be correct whichever way that inference goes: kill the
        // host by pid when the job cannot reach it, and bound the close regardless. If the stall
        // is real, both halves prevent it; if it is not, the cost is one `TerminateProcess` on a
        // process that was about to be abandoned anyway.
        //
        // **What 2.13 measured, and it corrects the framing above.** The reasoning treats the job
        // drop and the pid-terminate as *the* things that reap the console host. On a healthy host
        // they are not: `ClosePseudoConsole` reaps it too, and reaps the child with it. Measured by
        // mutation, on the adopt-failure arm — with `terminate_by_pid` removed the host still died;
        // only with the bounded close ALSO removed did it survive (5.04 s, then reported by
        // `abandon_kills_an_unadopted_console_host_by_pid`). Same on the post-`CreateProcessW` arm:
        // `mem::forget(job)` plus no `job.terminate()` still left nothing behind; all three had to
        // go before the host outlived the call.
        //
        // Three redundant reapers, then — which is the mutually-masking-guards shape, and the
        // reason each was mutated separately. **The redundancy is not pointless and the fixes are
        // not being walked back**: `ClosePseudoConsole` is precisely the call this file's header
        // measured taking over 750 ms against a wedged host, so on the configuration these arms
        // were written for it is the reaper most likely to be the one that does not arrive, and
        // its bound would then expire with the host still alive. What is now known is narrower
        // than what was claimed: R1's pid-terminate is redundant *on a healthy host*, and no test
        // here reaches the wedged one — an abandoned spawn has no child to wedge the console with.
        //
        // **Task 2.13 made both arms reachable and they are now tested rather than reasoned.**
        // `crate::faults` fails `AssignProcessToJobObject`, `CreateProcessW` and the bridge's
        // thread spawn on demand; `abandon_kills_an_unadopted_console_host_by_pid` and
        // `abandon_after_create_process_fails_leaves_no_process_behind` assert, with a positive
        // control on each pid, that the console host is alive before the arm runs and gone after
        // it, and that the bounded close was entered. What is still *not* measured is the stall
        // itself — the inference above — only the cleanup that makes being wrong about it
        // survivable.
        //
        // Checked against the F2 rework rather than assumed: F2 moved handle closing out of
        // `release`, which is a different function. `abandon` never closed the handles and never
        // had a draining reader, so nothing F2 changed touches this path.
        let abandon = |core: &Arc<PtyCore>,
                       job: Job,
                       host: Option<u32>,
                       adopted: bool,
                       e: io::Error|
         -> io::Error {
            // `host_alive` is the positive control the leak assertions need: without it, a test
            // that finds the console host dead afterwards cannot tell "abandon killed it" from
            // "it was never started", which are the same observation. Recorded before anything
            // is torn down.
            fault_note!(
                "abandon:enter adopted={adopted} host={host:?} host_alive={}",
                host.map(process_alive).unwrap_or(false)
            );
            drop(job);
            fault_note!("abandon:job-dropped");
            if !adopted {
                if let Some(pid) = host {
                    terminate_by_pid(pid);
                    fault_note!("abandon:pid-killed:{pid}");
                }
            }
            let core = Arc::clone(core);
            fault_note!("abandon:close-entered");
            if run_bounded(RELEASE_DEADLINE, move || core.close()).is_none() {
                fault_note!("abandon:close-timed-out");
                eprintln!(
                    "manifoldd: ClosePseudoConsole did not return while abandoning a failed                      spawn; a pseudoconsole handle and a thread are leaked"
                );
            } else {
                fault_note!("abandon:close-returned");
            }
            e
        };

        let mut adopted = false;
        if let Some(pid) = console_host_pid {
            if let Err(e) = adopt_into_job(&job, pid) {
                return Err(abandon(
                    &core,
                    job,
                    console_host_pid,
                    false,
                    io::Error::new(
                        e.kind(),
                        format!(
                            "adopting console host {pid} into the session job: {e}; without it a \
                             wedged teardown leaks exactly the process spike 2.2 §1 orphaned"
                        ),
                    ),
                ));
            }
            adopted = true;
        }

        let (pid, process) = match self.create_child(spec, hpc, &job) {
            Ok(pair) => pair,
            Err(e) => return Err(abandon(&core, job, console_host_pid, adopted, e)),
        };

        let start_bridge = if defer_output {
            Bridge::start_deferred
        } else {
            Bridge::start
        };
        let bridge = match start_bridge(
            &pid.to_string(),
            Box::new(PipeReader(Arc::clone(&output))),
            Arc::new(PipeWriter(Arc::clone(&input))) as Arc<dyn RawWriter>,
            size,
            options.output_capacity,
            options.answer_dsr,
        ) {
            Ok(bridge) => bridge,
            Err(e) => {
                // **This arm, not `abandon`, is what reaps the tree on this path** — noted here
                // because the obvious reading is the other way round. `job.terminate()` below
                // kills the child and the adopted console host, so by the time `abandon` runs
                // they are already gone and its `drop(job)` only releases the handle. The
                // positive control for this path therefore has to be taken *here*; a test that
                // took it inside `abandon` would find the host already dead and could not tell
                // that from never having been started.
                fault_note!(
                    "post-spawn-failure:pid={pid} child_alive={} host_alive={}",
                    process_alive(pid),
                    console_host_pid.map(process_alive).unwrap_or(false)
                );
                // The child is already running inside the job, and its process handle is not yet
                // owned by a `ProcessWaiter` — so it is closed here explicitly. Without this the
                // one failure path that happens *after* `CreateProcessW` leaks a process handle,
                // which keeps the process object alive after the job has killed the process.
                // SAFETY: a live handle this function owns and has not handed to anything.
                unsafe { CloseHandle(process) };
                let _ = job.terminate();
                fault_note!("post-spawn-failure:job-terminated");
                return Err(abandon(&core, job, console_host_pid, adopted, e));
            }
        };

        let terminal = Arc::new(PtyTerminal {
            bridge,
            resizer: Arc::clone(&core) as Arc<dyn Resizer>,
            host: pinned.clone(),
            console_host_pid,
        });

        fault_note!("spawned:pid={pid} host={console_host_pid:?}");
        Ok(Spawned {
            pid,
            control: Arc::new(PtyControl {
                job: Mutex::new(Some(job)),
                core,
                terminal: Arc::clone(&terminal),
                #[cfg(feature = "win32-fault-injection")]
                child_pid: pid,
            }),
            waiter: Box::new(ProcessWaiter(SharedHandle::new(process, "child-process"))),
            terminal: Some(terminal as Arc<dyn Terminal>),
        })
    }

    /// `CreateProcessW` with one attribute list carrying the pseudoconsole **and** the job.
    ///
    /// This is brief non-negotiable 1 and spike 2.2 §9's Codex pattern. The child is a member of
    /// the job before it executes an instruction, so the grandchild-escape window that
    /// `spawn/windows.rs` needs `CREATE_SUSPENDED` for does not exist here.
    fn create_child(&self, spec: &SpawnSpec, hpc: Hpcon, job: &Job) -> io::Result<(u32, HANDLE)> {
        let mut size = 0usize;
        // SAFETY: the documented two-call form — the first call is expected to fail and report
        // the buffer size through `size`.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 2, 0, &mut size) };
        // Armed before the size is consulted, so the injected arm returns with nothing allocated
        // and nothing initialised — the same state a real zero-size query leaves behind.
        fail_if_armed!(
            crate::faults::FaultPoint::AttrListSize,
            last_error("InitializeProcThreadAttributeList(size query)")
        );
        if size == 0 {
            return Err(last_error("InitializeProcThreadAttributeList(size query)"));
        }
        let mut buffer = vec![0u8; size];
        let list = buffer.as_mut_ptr().cast::<c_void>();
        // Armed before the call, not after: an `InitializeProcThreadAttributeList` that failed did
        // not initialise the list, so `DeleteProcThreadAttributeList` must NOT run on it. Injecting
        // here rather than faking a zero return is what keeps that true.
        fail_if_armed!(
            crate::faults::FaultPoint::AttrListInit,
            last_error("InitializeProcThreadAttributeList")
        );
        // SAFETY: `list` points at `size` writable bytes, which is what the query asked for.
        if unsafe { InitializeProcThreadAttributeList(list, 2, 0, &mut size) } == 0 {
            return Err(last_error("InitializeProcThreadAttributeList"));
        }
        struct AttributeList(*mut c_void);
        impl Drop for AttributeList {
            fn drop(&mut self) {
                // SAFETY: initialised exactly once above and deleted exactly once here.
                unsafe { DeleteProcThreadAttributeList(self.0) };
            }
        }
        let _list = AttributeList(list);

        // From here the list IS initialised, so every arm below must unwind through
        // `AttributeList::drop`. That is the property the two `UpdateProcThreadAttribute` faults
        // and the `CreateProcess` fault exist to exercise.
        fail_if_armed!(
            crate::faults::FaultPoint::UpdateAttrPseudoconsole,
            last_error("UpdateProcThreadAttribute(PSEUDOCONSOLE)")
        );
        // SAFETY: `hpc` is live and the attribute takes a copy of the pointer-sized value.
        if unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                hpc,
                mem::size_of::<Hpcon>(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(last_error("UpdateProcThreadAttribute(PSEUDOCONSOLE)"));
        }

        // Must outlive `CreateProcessW`: the attribute stores the pointer, not the contents.
        let jobs: [HANDLE; 1] = [job.handle()];
        fail_if_armed!(
            crate::faults::FaultPoint::UpdateAttrJobList,
            last_error("UpdateProcThreadAttribute(JOB_LIST)")
        );
        // SAFETY: `jobs` lives until after `CreateProcessW` returns, below.
        if unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST,
                jobs.as_ptr().cast(),
                mem::size_of::<HANDLE>(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(last_error("UpdateProcThreadAttribute(JOB_LIST)"));
        }

        let mut startup: STARTUPINFOEXW = unsafe { mem::zeroed() };
        startup.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
        startup.lpAttributeList = list;
        // The three std handles are set to INVALID_HANDLE_VALUE, and this is load-bearing.
        //
        // MEASURED HERE, not assumed: without it, a child spawned by a daemon whose own stdout is
        // a redirected *file* inherits that file as its stdout. `cmd /c dir` under the PTY wrote
        // its listing into the daemon's log and produced nothing through the pseudoconsole at
        // all. `bInheritHandles = FALSE` does not prevent it — the parent's handle values are
        // carried into the child's process parameters regardless — and the failure is invisible
        // in the obvious test, because an interactive `cmd` still paints its banner into the PTY:
        // it writes through the console API, not through a std handle. So the console attach
        // looks fine and every program that uses stdout is silently disconnected.
        //
        // `portable-pty` 0.9 carries the same three lines with a comment describing the same
        // symptom, hit while daemonizing `wezterm-mux-server` into a log file
        // (`win/psuedocon.rs:112-121`). Independent arrival at the same fix, from the same shape
        // of parent process — which is the shape a daemon always has.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;

        let mut command_line = wide(&build_command_line(&spec.program, &spec.args));
        let cwd = spec.cwd.as_ref().map(|p| wide_path(p));
        let mut info: PROCESS_INFORMATION = unsafe { mem::zeroed() };

        // The arm that matters most: no child exists, but the pseudoconsole, the job and the
        // adopted console host all do. Injected before the call so nothing is spawned and the
        // caller's `abandon` is genuinely cleaning up after a childless session.
        fail_if_armed!(
            crate::faults::FaultPoint::CreateProcess,
            io::Error::other(format!(
                "CreateProcessW({}): {}",
                spec.program,
                io::Error::from_raw_os_error(8) // ERROR_NOT_ENOUGH_MEMORY
            ))
        );
        // SAFETY: every pointer is either null or a live null-terminated buffer that outlives the
        // call; `command_line` is mutable as `CreateProcessW` requires.
        let ok = unsafe {
            CreateProcessW(
                ptr::null(),
                command_line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0, // bInheritHandles: the child needs nothing of ours by inheritance
                EXTENDED_STARTUPINFO_PRESENT,
                ptr::null(),
                cwd.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
                &startup.StartupInfo,
                &mut info,
            )
        };
        // `jobs` is borrowed by the attribute list until `CreateProcessW` has read it, and it is
        // still in scope here, which is the property that matters. It is not dropped explicitly:
        // it is `Copy`, so a `drop` would move nothing and prove nothing.
        if ok == 0 {
            return Err(io::Error::other(format!(
                "CreateProcessW({}): {}",
                spec.program,
                io::Error::last_os_error()
            )));
        }
        // SAFETY: a live handle this call produced; the process handle is kept, the thread is not
        // needed and holding it would keep a thread object alive for the session's whole life.
        unsafe { CloseHandle(info.hThread) };
        Ok((info.dwProcessId, info.hProcess))
    }
}

// ---------------------------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------------------------

/// Note what this does **not** hold: the two pipe handles.
///
/// They belong to the reader and writer threads, which are the only things that do I/O on them
/// and the only things that close them — see the ownership note on `SharedHandle`. Teardown
/// reaches them by killing the tree, which breaks the pipes and lets those threads finish, not by
/// closing handles from this side.
struct PtyControl {
    job: Mutex<Option<Job>>,
    core: Arc<PtyCore>,
    terminal: Arc<PtyTerminal>,
    /// The child's pid, so `release` can record whether the tree was already dead at the moment
    /// it reached `ClosePseudoConsole`. That recording is the whole content of the ordering
    /// assertion — see `release_reaches_closepseudoconsole_only_after_the_tree_is_dead`.
    #[cfg(feature = "win32-fault-injection")]
    child_pid: u32,
}

impl SessionControl for PtyControl {
    fn request_stop(&self) -> io::Result<()> {
        // The PTY analogue of 2.3's stdin close, and the only cooperative signal available: the
        // daemon is not attached to the child's console, so `GenerateConsoleCtrlEvent` cannot
        // reach it, and writing `exit` would be guessing at the child's language. A session is
        // entitled to ignore this — that is what the grace window is for.
        //
        // `shutdown` drops the write channel; the writer thread's `recv` then ends and *it*
        // closes the input handle, which is what the child sees as EOF. The handle is not closed
        // from here: see the ownership note on `SharedHandle`. Every step is non-blocking, which
        // matters because `registry::teardown` reaches `force_kill` only by getting past this.
        self.terminal.shutdown();
        Ok(())
    }

    fn force_kill(&self) -> io::Result<()> {
        match lock(&self.job).as_ref() {
            Some(job) => job.terminate(),
            // Already released, which closed the last job handle and — via KILL_ON_JOB_CLOSE —
            // took the tree, console host included. Nothing left to kill is success.
            None => Ok(()),
        }
    }

    fn release(&self) {
        // Order is the whole point; see this file's header. Every step here can stall when the
        // console host is stalled, so the tree goes FIRST and everything after it operates on a
        // console that is already dead — the state all of these return from.
        //
        // **The order is asserted, not just documented** (task 2.13). The notes below are read by
        // `release_reaches_closepseudoconsole_only_after_the_tree_is_dead`, which does not check
        // that the *statements* are in this order — that would be a tautology restating the source
        // — but that the child process is observably gone by the time the close is entered. Swap
        // the two steps and the recorded liveness flips.
        fault_note!("release:enter");
        self.terminal.shutdown();
        // Dropping the last job handle terminates the tree via KILL_ON_JOB_CLOSE — the child,
        // its descendants, and the adopted console host.
        lock(&self.job).take();
        // **The pipe handles are deliberately NOT closed here.** Killing the tree above closes
        // the far end of both pipes, so the reader's parked `ReadFile` completes and the writer's
        // `WriteFile` fails on their own; each thread then closes its own handle. Closing them
        // from this thread is the handle-recycling race described on `SharedHandle`, and it was
        // also measured stalling when the console host was still alive.
        //
        #[cfg(feature = "win32-fault-injection")]
        self.note_tree_reaped();
        // And last, the call that may not come back at all. `run_bounded` above us leaks this
        // thread if it wedges; by this point that costs a thread and a handle, not a process.
        self.core.close();
    }
}

#[cfg(feature = "win32-fault-injection")]
impl PtyControl {
    /// Wait, bounded, for the tree the job drop just killed, and record which way it went.
    ///
    /// **Only exists in the instrumented build**, and it is a wait rather than a single sample on
    /// purpose: `KILL_ON_JOB_CLOSE` *initiates* termination when the last handle closes, it does
    /// not block until the processes are reaped, so a bare sample here races the kernel and would
    /// make the ordering test flaky rather than wrong. The bound is what keeps it from becoming
    /// the hang it is checking for. Note the honest consequence: in this build `release` can spend
    /// up to `TREE_REAP_BUDGET` between the job drop and the close, which a product build does
    /// not.
    fn note_tree_reaped(&self) {
        /// Generous relative to the ~10 ms a job kill actually takes, small relative to
        /// `RELEASE_DEADLINE`'s 500 ms, which bounds the whole call above us.
        const TREE_REAP_BUDGET: std::time::Duration = std::time::Duration::from_millis(300);
        let pids: Vec<u32> = std::iter::once(self.child_pid)
            .chain(self.terminal.console_host_pid)
            .collect();
        let deadline = std::time::Instant::now() + TREE_REAP_BUDGET;
        loop {
            if !pids.iter().copied().any(process_alive) {
                fault_note!("release:tree-reaped");
                return;
            }
            if std::time::Instant::now() >= deadline {
                fault_note!("release:tree-still-alive");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// Waits on the child's process handle. **The only source of session liveness** — spike 2.2 §7
/// G1/G4/G5 ruled out reader EOF, write success and `resize` in turn.
struct ProcessWaiter(SharedHandle);

impl ExitWaiter for ProcessWaiter {
    fn wait(self: Box<Self>) -> io::Result<Option<i32>> {
        let Some(handle) = self.0.get() else {
            return Ok(None);
        };
        // SAFETY: a live process handle; `INFINITE` is the documented no-timeout form.
        let waited = unsafe { WaitForSingleObject(handle, INFINITE) };
        if waited != WAIT_OBJECT_0 {
            return Err(last_error("WaitForSingleObject(child)"));
        }
        let mut code = 0u32;
        // SAFETY: live handle, live out-parameter.
        if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
            return Err(last_error("GetExitCodeProcess"));
        }
        Ok(Some(code as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bounded::run_bounded;
    use std::time::Duration;

    fn wedged_options() -> PtyOptions {
        PtyOptions {
            // Exactly what spike 2.2 was measuring through `portable-pty`: the cursor-position
            // handshake is requested and nothing ever answers it.
            inherit_cursor: true,
            answer_dsr: false,
            ..PtyOptions::default()
        }
    }

    fn spec() -> SpawnSpec {
        SpawnSpec {
            program: "cmd.exe".into(),
            args: vec![],
            cwd: None,
            size: TermSize::new(24, 80),
        }
    }

    /// Spawn under `options` and wait until the session has produced some output, so the test is
    /// measuring a pseudoconsole that has actually started.
    fn spawn_and_settle(options: &PtyOptions) -> Spawned {
        let (binding, pinned) = Binding::pin(&ConPtyHost::System).expect("pinning");
        let spawned = binding
            .spawn(&spec(), &pinned, options, false)
            .expect("spawning");
        let terminal = spawned.terminal.as_ref().expect("a terminal");
        assert!(
            terminal
                .output()
                .wait_for(b"\x1b[", Duration::from_secs(20)),
            "the pseudoconsole never emitted anything, so there is nothing to measure"
        );
        spawned
    }

    /// And the shipped path: `release` on the same wedged session returns, because it takes the
    /// console host and the child down *before* it calls the function that may not come back.
    #[test]
    fn release_returns_on_a_wedged_session_because_of_the_order_it_uses() {
        // Not a fault test, and it holds the seam anyway: a concurrent fault test's one-shot
        // arming would otherwise be consumed by *this* session's spawn. See the danger note on
        // `crate::faults`.
        let _seam = crate::faults::exclusive();
        let spawned = spawn_and_settle(&wedged_options());
        let control = Arc::clone(&spawned.control);
        let returned = run_bounded(Duration::from_secs(5), move || control.release());
        assert!(
            returned.is_some(),
            "release did not return on a wedged session even though it drops the job first"
        );
    }

    // ------------------------------------------------------------------------------------------
    // Task 2.13: the five paths 2.4 shipped as reasoned-not-tested, now bitten through the seam.
    //
    // Every test below holds `faults::exclusive()` for its whole body — the seam's state is
    // process-wide, because the points that matter fire on threads the test did not create.
    // ------------------------------------------------------------------------------------------

    #[cfg(feature = "win32-fault-injection")]
    mod injected {
        use super::*;
        use crate::faults::{self, FaultPoint};
        use crate::spawn::WriteOrigin;

        /// The console host `abandon` was handed, and whether it was alive when `abandon` started.
        ///
        /// **Panics if no host was identified.** A `None` here would make every leak assertion
        /// below pass by having nothing to check — the exact concluding-from-absence shape
        /// agent-workflow §7 is about — so it is a test failure, not a skip.
        fn abandoned_host() -> (u32, bool) {
            let log = faults::log();
            let line = log
                .iter()
                .find(|l| l.starts_with("abandon:enter"))
                .unwrap_or_else(|| panic!("abandon never ran; log was {log:?}"));
            let pid = line
                .split("host=Some(")
                .nth(1)
                .and_then(|rest| rest.split(')').next())
                .and_then(|digits| digits.parse::<u32>().ok())
                .unwrap_or_else(|| {
                    panic!(
                        "no console host was identified, so this test would assert nothing: {line}"
                    )
                });
            (pid, line.contains("host_alive=true"))
        }

        /// Unwrap the error from a spawn that was supposed to fail.
        ///
        /// Hand-rolled rather than `expect_err` because `Spawned` is not `Debug` and 2.4's
        /// interface is frozen. It earns its place anyway: if the injection did *not* fail the
        /// spawn, this tears the resulting session down before failing the test rather than
        /// leaking a child and a console host into the rest of the run.
        fn expect_spawn_failure(result: io::Result<Spawned>, what: &str) -> io::Error {
            match result {
                Err(e) => e,
                Ok(spawned) => {
                    let control = Arc::clone(&spawned.control);
                    let _ = control.force_kill();
                    let control = Arc::clone(&spawned.control);
                    run_bounded(Duration::from_secs(5), move || control.release());
                    panic!("{what}: the armed spawn succeeded");
                }
            }
        }

        /// Which thread closed the handle labelled `label`, if it has been closed.
        fn closed_by(label: &str) -> Option<String> {
            let prefix = format!("handle-closed:{label}:");
            faults::log()
                .iter()
                .find(|l| l.starts_with(&prefix))
                .map(|l| l[prefix.len()..].to_string())
        }

        /// Everything in `source` before its test module.
        ///
        /// **The scan below has to exclude test code, and this is why.** The first version of
        /// `every_fault_point_has_a_call_site` searched whole files — including *this* file, which
        /// contains the tests that arm the points. So `FaultPoint::AdoptIntoJob` was found in the
        /// test's own `faults::arm(FaultPoint::AdoptIntoJob)` and the check passed whether or not
        /// a production call site existed. Measured by the reviewer, not argued: with the
        /// production arm deleted the completeness check stayed green while the path test
        /// correctly went red. A test that reads its own source is asserting that it was written,
        /// which is not in doubt.
        ///
        /// Split on `mod tests {` rather than on `#[cfg(test)]` because these files are pure CRLF
        /// and `include_str!` hands back their bytes unchanged, so any marker spanning a line
        /// break has to be written with the right ending or it silently matches nothing — and
        /// "matches nothing" here means the whole file is scanned again, which is the bug.
        fn before_tests(source: &str) -> &str {
            source.split("mod tests {").next().unwrap_or(source)
        }

        /// Every variant of [`FaultPoint`] is wired to a real, non-test call site.
        ///
        /// A variant with no call site is a point a test can arm and see nothing happen — which
        /// reads exactly like "the cleanup arm worked". Checked against the source rather than
        /// trusted, because that failure is silent in every other test here.
        #[test]
        fn every_fault_point_has_a_call_site() {
            let files = [
                ("windows.rs", include_str!("windows.rs")),
                ("bridge.rs", include_str!("bridge.rs")),
                ("registry.rs", include_str!("../../registry.rs")),
            ];

            // **Prove the exclusion happened before trusting what it excluded.** If a file were
            // ever renamed out of the `mod tests {` shape, `before_tests` would return it whole
            // and this check would quietly go back to matching its own test code — passing, and
            // for the original wrong reason. A fail-open in the guard against a fail-open.
            let mut production = String::new();
            for (name, source) in files {
                let head = before_tests(source);
                assert!(
                    head.len() < source.len(),
                    "{name}: no `mod tests {{` was found, so nothing was excluded and this check \
                     is scanning test code again"
                );
                production.push_str(head);
            }

            for point in faults::ALL {
                let name = format!("FaultPoint::{point:?}");
                assert!(
                    production.contains(&name),
                    "{name} has no production call site; arming it would prove nothing"
                );
            }
        }

        /// **Path 1 of 5: the `create_child` failure arms.**
        ///
        /// Each of the five points inside `create_child` is armed in turn, and each run asserts
        /// the same three things: the failure is reported naming the call that failed, the
        /// console host that `CreatePseudoConsole` started is *gone* (with the positive control
        /// that it was alive when `abandon` began), and the bounded `ClosePseudoConsole` ran and
        /// returned. Before 2.13 none of the five could be reached at all.
        #[test]
        fn every_create_child_failure_arm_reaps_the_console_host_and_closes_the_pseudoconsole() {
            let cases = [
                (
                    FaultPoint::AttrListSize,
                    "InitializeProcThreadAttributeList(size query)",
                ),
                (FaultPoint::AttrListInit, "InitializeProcThreadAttributeList"),
                (
                    FaultPoint::UpdateAttrPseudoconsole,
                    "UpdateProcThreadAttribute(PSEUDOCONSOLE)",
                ),
                (
                    FaultPoint::UpdateAttrJobList,
                    "UpdateProcThreadAttribute(JOB_LIST)",
                ),
                (FaultPoint::CreateProcess, "CreateProcessW"),
            ];
            for (point, expected) in cases {
                let _seam = faults::exclusive();
                faults::arm(point);
                let (binding, pinned) = Binding::pin(&ConPtyHost::System).expect("pinning");
                let err = expect_spawn_failure(
                    binding.spawn(&spec(), &pinned, &PtyOptions::default(), false),
                    &format!("{point:?}"),
                );

                assert!(
                    faults::fired(point),
                    "{point:?}: the point never fired, so the failure came from somewhere else"
                );
                assert!(
                    err.to_string().contains(expected),
                    "{point:?}: the error does not name the call that failed: {err}"
                );

                let (host, was_alive) = abandoned_host();
                assert!(
                    was_alive,
                    "{point:?}: console host {host} was already dead when abandon started, so \
                     the check below would pass without abandon doing anything"
                );
                assert!(
                    wait_until_dead(host, Duration::from_secs(5)),
                    "{point:?}: console host {host} survived the abandon path"
                );
                // `conpty:close-returned`, NOT `abandon:close-returned`: the latter only says
                // the bound returned, and a mutation that replaced the closure's body with a
                // no-op still produced it. This one is emitted inside `PtyCore::close`, after
                // the real `ClosePseudoConsole` came back.
                assert!(
                    faults::position("conpty:close-returned").is_some(),
                    "{point:?}: ClosePseudoConsole never ran: {:?}",
                    faults::log()
                );
            }
        }

        /// **Path 2 of 5: R1's abandon arms — the one where the job cannot reach the host.**
        ///
        /// Adoption failing is what leaves the console host *outside* the job, so `drop(job)`
        /// removes nothing. The arm is asserted by its effect on a real process, not by the
        /// presence of the call.
        ///
        /// **This test does not bite on the pid-terminate alone, and that is a finding rather
        /// than a weakness.** Removing `terminate_by_pid` leaves it green, because
        /// `ClosePseudoConsole` reaps the host as well; only removing both mechanisms makes the
        /// host survive. See the measurement recorded at `abandon` for why the redundancy is kept.
        ///
        /// The `abandon:pid-killed` assertion below pins that R1's arm was *reached* — that
        /// adoption failure routed through the unadopted branch and the pid-terminate was
        /// attempted. It does not pin its *effect*: the note is emitted next to the call, not
        /// conditional on it, so no-op'ing `terminate_by_pid`'s body leaves the assertion
        /// satisfied. Reachability is the most this can pin while the masking above holds.
        #[test]
        fn abandon_kills_an_unadopted_console_host_by_pid() {
            let _seam = faults::exclusive();
            faults::arm(FaultPoint::AdoptIntoJob);
            let (binding, pinned) = Binding::pin(&ConPtyHost::System).expect("pinning");
            let err = expect_spawn_failure(
                binding.spawn(&spec(), &pinned, &PtyOptions::default(), false),
                "AdoptIntoJob",
            );

            assert!(faults::fired(FaultPoint::AdoptIntoJob), "the point never fired");
            assert!(
                err.to_string().contains("adopting console host"),
                "the error does not name the adoption failure: {err}"
            );

            let log = faults::log();
            assert!(
                log.iter().any(|l| l.contains("abandon:enter adopted=false")),
                "abandon was told the host had been adopted, which is the R1 bug: {log:?}"
            );
            let (host, was_alive) = abandoned_host();
            assert!(was_alive, "console host {host} was dead before abandon ran");
            assert!(
                log.iter().any(|l| l == &format!("abandon:pid-killed:{host}")),
                "the unadopted host was never pid-terminated: {log:?}"
            );
            assert!(
                wait_until_dead(host, Duration::from_secs(5)),
                "console host {host} survived an abandon that could not use the job"
            );
        }

        /// **Path 3 of 5: the HPCON arm — a failure *after* `CreateProcessW` has succeeded.**
        ///
        /// This is the only path with a live child to clean up as well as a console host, and the
        /// only one where the process handle is closed explicitly rather than by a
        /// `ProcessWaiter`. Both the child and the host must be gone, and the pseudoconsole must
        /// have been closed under its bound.
        #[test]
        fn abandon_after_a_post_spawn_failure_leaves_neither_child_nor_host() {
            let _seam = faults::exclusive();
            // The bridge starts three threads; arming the point fails the first of them, which is
            // the writer — after `CreateProcessW` has already produced a running child.
            faults::arm(FaultPoint::BridgeThreadSpawn);
            let (binding, pinned) = Binding::pin(&ConPtyHost::System).expect("pinning");
            let err = expect_spawn_failure(
                binding.spawn(&spec(), &pinned, &PtyOptions::default(), false),
                "BridgeThreadSpawn",
            );

            assert!(
                faults::fired(FaultPoint::BridgeThreadSpawn),
                "the point never fired"
            );
            assert!(
                err.to_string().contains("BridgeThreadSpawn"),
                "the error does not name the thread-spawn failure: {err}"
            );
            // The positive control lives at the top of the arm, not inside `abandon`: on this
            // path `job.terminate()` runs first, so by the time `abandon` is entered the tree is
            // already dead and "dead now" would be true whether or not anything killed it.
            let log = faults::log();
            let control_line = log
                .iter()
                .find(|l| l.starts_with("post-spawn-failure:pid="))
                .unwrap_or_else(|| panic!("the post-CreateProcessW arm never ran: {log:?}"));
            assert!(
                control_line.contains("child_alive=true") && control_line.contains("host_alive=true"),
                "nothing was alive to clean up, so the assertions below prove nothing: {control_line}"
            );
            let child: u32 = control_line["post-spawn-failure:pid=".len()..]
                .split(' ')
                .next()
                .and_then(|d| d.parse().ok())
                .expect("a child pid in the control line");

            let (host, _) = abandoned_host();
            assert!(
                wait_until_dead(child, Duration::from_secs(5)),
                "child {child} survived a post-CreateProcessW failure"
            );
            assert!(
                wait_until_dead(host, Duration::from_secs(5)),
                "console host {host} survived a post-CreateProcessW failure"
            );
            assert!(
                faults::position("conpty:close-returned").is_some(),
                "ClosePseudoConsole never ran: {log:?}"
            );
        }

        /// **Path 4 of 5: the ordering inside `release`.**
        ///
        /// The claim in this file's header is that `ClosePseudoConsole` is reached only once the
        /// tree — child *and* adopted console host — is dead, because every teardown primitive was
        /// measured stalling while a wedged host is alive. The assertion is deliberately not "the
        /// statements are in this order", which would restate the source; it is that the tree was
        /// observably reaped *before* the close was entered, on a session that received no
        /// force-kill first. That is the configuration where the order is the only thing doing the
        /// work.
        #[test]
        fn release_reaches_closepseudoconsole_only_after_the_tree_is_dead() {
            let _seam = faults::exclusive();
            let spawned = spawn_and_settle(&wedged_options());
            let control = Arc::clone(&spawned.control);
            let returned = run_bounded(Duration::from_secs(10), move || control.release());
            assert!(returned.is_some(), "release did not return");

            let log = faults::log();
            let reaped = log.iter().position(|l| l == "release:tree-reaped");
            let close = log.iter().position(|l| l == "conpty:close-enter");
            assert!(
                reaped.is_some(),
                "the tree was still alive when release finished with it: {log:?}"
            );
            assert!(close.is_some(), "ClosePseudoConsole was never entered: {log:?}");
            assert!(
                reaped < close,
                "ClosePseudoConsole was entered while the tree was still alive: {log:?}"
            );
        }

        /// **Item C3: is the wedged-writer residual reachable at all?**
        ///
        /// The `SharedHandle` note discloses one: an I/O thread that never returns leaks its
        /// handle for the life of the daemon, and the case named is a `WriteFile` into a console
        /// host that outlives even the job kill. 2.4 could only argue about it — the test that
        /// would have measured it is the one that hung the suite twice and was withdrawn.
        ///
        /// It is measurable now, because 2.4's own teardown-order fix made a wedged session
        /// disposable. **And the answer is that the premise does not hold on 10.0.26200: a wedged
        /// console host keeps draining its input pipe.** The writer never parks. It falls behind —
        /// 259 accepted 4 KiB writes before a tight producer loop outruns it — but the
        /// `write:enter` / `write:returned` pairs keep coming throughout, hundreds of them, and no
        /// single `WriteFile` stays outstanding. There is nothing here for the job kill to
        /// unblock, so the residual is not reachable by the route it was written about.
        ///
        /// **Two wrong instruments were used before this one, and both said "parked".** First,
        /// `Bridge::write` returning `WouldBlock` — but a full 256-deep queue is equally what a
        /// fast producer does to a healthy writer. Then "at least one write in flight, sampled
        /// every 50 ms for 500 ms" — but a writer that is *continuously busy* has exactly one
        /// write in flight at every instant, which is indistinguishable from one write stuck. Only
        /// watching whether the `write:returned` COUNT advances tells the two apart, and it does.
        ///
        /// **The two-second window below is load-bearing, not padding: it means this test
        /// exercises the idle-writer path, deliberately.** By the time `release` runs the backlog
        /// has drained and the writer is parked in `recv()`, which is the steady state a real
        /// teardown meets — and the state in which only `Bridge::shutdown` ends the thread. Shorten
        /// the window and `release` lands on a writer that is mid-`WriteFile`, where the job drop
        /// ends it too; that is a different cell of the table recorded on `SharedHandle`.
        #[test]
        fn a_wedged_host_still_drains_its_input_so_the_writer_never_parks() {
            let _seam = faults::exclusive();
            let spawned = spawn_and_settle(&wedged_options());
            let terminal = spawned.terminal.as_ref().expect("a terminal");

            /// `(WriteFile`s entered, `WriteFile`s returned)`.
            fn writes() -> (usize, usize) {
                let log = faults::log();
                (
                    log.iter().filter(|l| *l == "write:enter").count(),
                    log.iter().filter(|l| *l == "write:returned").count(),
                )
            }

            // Push until the writer stops keeping up, so the rest is measured against a writer
            // that is definitely under pressure rather than idle.
            let chunk = vec![b'x'; 4096];
            let mut sent = 0usize;
            let mut backed_up = false;
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            while std::time::Instant::now() < deadline {
                match terminal.write(WriteOrigin::User, &chunk) {
                    Ok(()) => sent += 1,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        backed_up = true;
                        break;
                    }
                    Err(e) => panic!("the write path failed for an unrelated reason: {e}"),
                }
            }
            assert!(
                backed_up,
                "positive control failed: after {sent} 4 KiB writes the queue never filled, so                  the writer was never even under pressure"
            );

            // The measurement. A stuck write shows up as `returned` failing to advance while one
            // is in flight; a merely-slow writer advances it. Sampled over 2s, which is 4x the
            // window in which hundreds of pairs were observed.
            let (_, returned_before) = writes();
            std::thread::sleep(Duration::from_secs(2));
            let (entered_after, returned_after) = writes();
            let progress = returned_after - returned_before;
            println!(
                "wedged host, writer under pressure after {sent} accepted 4 KiB writes:                  {progress} WriteFile calls completed in 2s, {} still in flight",
                entered_after - returned_after
            );
            assert!(
                progress > 0,
                "the writer completed no WriteFile in 2s against a wedged host, so the residual                  IS reachable and the note on `SharedHandle` must be rewritten to say so.                  Log tail: {:?}",
                faults::log().split_off(faults::log().len().saturating_sub(20))
            );

            // And the half that is a guarantee rather than a measurement: after `release` the
            // writer's loop ends and *it* closes its own handle, under a bound.
            let control = Arc::clone(&spawned.control);
            assert!(
                run_bounded(Duration::from_secs(10), move || control.release()).is_some(),
                "release did not return on the wedged session"
            );
            assert!(
                faults::wait_for("handle-closed:input:", Duration::from_secs(10)),
                "the writer thread never ended after release, so its handle is leaked: {:?}",
                faults::log().split_off(faults::log().len().saturating_sub(20))
            );
            let closer = closed_by("input");
            assert_eq!(
                closer.as_deref().map(|c| c.starts_with("manifoldd-pty-write-")),
                Some(true),
                "the input handle was closed by the wrong thread: {closer:?}"
            );
        }

        /// **Item B, runtime half: `CreatePseudoConsole` failing.**
        ///
        /// The daemon must report it clearly rather than crash, must not leave the two pipes it
        /// had already created behind, and must not gesture at a fallback that does not exist on
        /// Windows 11.
        #[test]
        fn a_failing_createpseudoconsole_is_reported_clearly_and_promises_no_fallback() {
            let _seam = faults::exclusive();
            faults::arm(FaultPoint::CreatePseudoConsole);
            let (binding, pinned) = Binding::pin(&ConPtyHost::System).expect("pinning");
            let err = expect_spawn_failure(
                binding.spawn(&spec(), &pinned, &PtyOptions::default(), false),
                "CreatePseudoConsole",
            );
            assert!(
                faults::fired(FaultPoint::CreatePseudoConsole),
                "the point never fired"
            );

            let message = err.to_string();
            assert!(
                message.contains("CreatePseudoConsole failed: HRESULT"),
                "the error does not name the call or its HRESULT: {message}"
            );
            assert!(
                message.contains(&pinned.path.display().to_string()),
                "the error does not name the host that failed: {message}"
            );
            assert!(
                message.contains("without a terminal are unaffected"),
                "the error does not say what still works: {message}"
            );
            assert!(
                message.contains("no alternative PTY implementation"),
                "the error leaves a nonexistent fallback on the table: {message}"
            );
            // Nothing reached `abandon`: the failure is before the job has anything in it and
            // before a console host exists, so this arm's whole job is the two pipe handles.
            assert!(
                faults::position("abandon:enter").is_none(),
                "the pre-pseudoconsole arm went through abandon: {:?}",
                faults::log()
            );
        }

        /// **Item B, runtime half: `ResizePseudoConsole` failing.**
        ///
        /// The failure must be reported *and* must leave the session usable at its old size.
        /// `resize_under_lock` applies the pseudoconsole call before it touches the recorded size,
        /// so a failure that moved the record would be a session whose two sides disagree — which
        /// is spike 2.2 §5 arm B's defect arriving by a different road.
        #[test]
        fn a_failing_resizepseudoconsole_leaves_both_sides_where_they_were() {
            let _seam = faults::exclusive();
            let spawned = spawn_and_settle(&PtyOptions::default());
            let terminal = spawned.terminal.as_ref().expect("a terminal");
            let before = terminal.info().size;

            faults::arm(FaultPoint::ResizePseudoConsole);
            let err = terminal
                .resize(TermSize::new(40, 120))
                .expect_err("the armed resize succeeded");
            assert!(
                faults::fired(FaultPoint::ResizePseudoConsole),
                "the point never fired"
            );
            assert!(
                err.to_string().contains("ResizePseudoConsole failed: HRESULT"),
                "the error does not name the call: {err}"
            );
            assert!(
                err.to_string().contains("still running at its previous size"),
                "the error does not say what survived it: {err}"
            );
            assert_eq!(
                terminal.info().size,
                before,
                "a failed resize moved the recorded size, so the grid and the pseudoconsole now \
                 disagree about how wide the session is"
            );

            // And it is still usable: the next resize, unarmed, works.
            terminal
                .resize(TermSize::new(40, 120))
                .expect("the session was left unusable by a failed resize");
            assert_eq!(terminal.info().size, TermSize::new(40, 120));

            let control = Arc::clone(&spawned.control);
            let _ = control.force_kill();
            let control = Arc::clone(&spawned.control);
            run_bounded(Duration::from_secs(10), move || control.release());
        }

        /// **Path 5 of 5: F2's handle ownership.**
        ///
        /// The recycle race F2 fixed cannot be reproduced — that has not changed. What the seam
        /// makes checkable is the property the fix rests on: each pipe handle is closed by its own
        /// I/O thread, and `release` closes neither. Reintroduce a cross-thread close anywhere and
        /// the recorded closer stops being the I/O thread.
        #[test]
        fn only_the_io_thread_closes_its_own_handle_and_release_closes_neither() {
            let _seam = faults::exclusive();
            let spawned = spawn_and_settle(&PtyOptions::default());
            let control = Arc::clone(&spawned.control);
            assert!(
                run_bounded(Duration::from_secs(10), move || control.force_kill().ok()).is_some(),
                "force_kill did not return"
            );
            let control = Arc::clone(&spawned.control);
            assert!(
                run_bounded(Duration::from_secs(10), move || control.release()).is_some(),
                "release did not return"
            );

            assert!(
                faults::wait_for("handle-closed:output:", Duration::from_secs(10)),
                "the output handle was never closed at all: {:?}",
                faults::log()
            );
            assert!(
                faults::wait_for("handle-closed:input:", Duration::from_secs(10)),
                "the input handle was never closed at all: {:?}",
                faults::log()
            );

            let output_closer = closed_by("output").expect("an output closer");
            let input_closer = closed_by("input").expect("an input closer");
            assert!(
                output_closer.starts_with("manifoldd-pty-read-"),
                "the output handle was closed by {output_closer:?}, not by its reader thread"
            );
            assert!(
                input_closer.starts_with("manifoldd-pty-write-"),
                "the input handle was closed by {input_closer:?}, not by its writer thread"
            );
        }
    }
}
