//! macOS kernel PTYs. Other Unix targets remain explicitly unsupported.
//!
//! The leader remains waitable with `waitid(WNOWAIT)` while same-session jobs are cleaned up.
//! Signals are retired before the final reap, so later teardown cannot signal a reused identity.
//! This is process-session supervision, not containment: deliberate `setsid` escapes and daemon
//! crashes are outside the guarantee. Irrecoverable OS observation failures return an error and
//! report that jobs may remain; later signals are retired before reaping even on that failure.
//! Startup detector replay is a separate integration gap.

use std::io;
use std::path::PathBuf;

#[cfg(target_os = "macos")]
pub(crate) use macos::Binding;

#[cfg(target_os = "macos")]
pub(crate) trait Resizer: Send + Sync {
    fn resize(&self, size: protocol::daemon_msg::TermSize) -> io::Result<()>;
}

#[cfg(target_os = "macos")]
mod macos {
    use std::collections::BTreeMap;
    use std::ffi::CStr;
    use std::mem::{size_of, MaybeUninit};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
    use std::time::{Duration, Instant};

    use super::super::bridge::{Bridge, RawReader, RawWriter};
    use super::super::{ConPtyHost, PinnedHost, PtyOptions, PtyTerminal};
    use super::{io, PathBuf, Resizer};
    use crate::registry::lock;
    use crate::spawn::{ExitWaiter, SessionControl, SpawnSpec, Spawned, Terminal};
    use protocol::daemon_msg::TermSize;

    // Darwin SDK sys/ttycom.h: these PTY ioctls are not exposed by the libc crate.
    const TIOCPTYGRANT: libc::c_ulong = 0x2000_7454;
    const TIOCPTYUNLK: libc::c_ulong = 0x2000_7452;
    const TIOCPTYGNAME: libc::c_ulong = 0x4080_7453;
    const TIOCSIG: libc::c_ulong = 0x2000_745f;
    const PROC_ALL_PIDS: u32 = 1;
    const ZOMBIE: u32 = 5;
    const IO_POLL_MS: i32 = 20;
    const CLEANUP: Duration = Duration::from_millis(200);
    const DRAIN: Duration = Duration::from_millis(250);

    pub(crate) struct Binding {
        #[cfg(test)]
        fault: Arc<SnapshotFault>,
    }
    #[cfg(test)]
    #[derive(Default)]
    struct SnapshotFault {
        remaining: std::sync::atomic::AtomicIsize,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl Binding {
        pub(crate) fn pin(host: &ConPtyHost) -> io::Result<(Self, PinnedHost)> {
            if *host != ConPtyHost::System {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "macOS uses its kernel PTY; ConPTY DLL selection is Windows-only",
                ));
            }
            Ok((
                Self {
                    #[cfg(test)]
                    fault: Arc::new(SnapshotFault::default()),
                },
                PinnedHost {
                    kind: "macos-pty",
                    path: PathBuf::from("/dev/ptmx"),
                },
            ))
        }

        pub(crate) fn spawn(
            &self,
            spec: &SpawnSpec,
            pinned: &PinnedHost,
            options: &PtyOptions,
            defer_output: bool,
        ) -> io::Result<Spawned> {
            if options.inherit_cursor {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "ConPTY cursor inheritance is not a macOS PTY option",
                ));
            }
            let size = spec.size.clamped();
            let (master, slave) = open_terminal(size)?;
            let reader = duplicate(&master)?;
            let writer = duplicate(&master)?;
            let mut command = Command::new(&spec.program);
            command
                .args(&spec.args)
                .stdin(Stdio::from(duplicate(&slave)?))
                .stdout(Stdio::from(duplicate(&slave)?))
                .stderr(Stdio::from(slave));
            if let Some(cwd) = &spec.cwd {
                command.current_dir(cwd);
            }
            // SAFETY: the post-fork hook performs only the two raw OS calls and errno reads.
            // Stdio has already been installed. No locks, allocation, or arbitrary Rust runs here.
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY as libc::c_ulong, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let child = command.spawn();
            drop(command); // The parent must not retain any slave descriptor.
            let mut child = child?;
            let pid = child.id();
            let core = Arc::new(Core {
                master: Mutex::new(Some(master)),
                reader: Mutex::new(Some(reader)),
                writer: Mutex::new(Some(writer)),
                #[cfg(test)]
                fault: Arc::clone(&self.fault),
                cancelled: AtomicBool::new(false),
                reader_done: AtomicBool::new(false),
                writer_done: AtomicBool::new(false),
                identity: Mutex::new(Identity {
                    pid: pid as i32,
                    retired: false,
                }),
            });
            let control = Arc::new(Control {
                core: Arc::clone(&core),
                terminal: OnceLock::new(),
            });
            let start_bridge = if defer_output {
                Bridge::start_deferred
            } else {
                Bridge::start
            };
            let bridge = match start_bridge(
                &pid.to_string(),
                Box::new(Reader(Arc::clone(&core))),
                Arc::new(Writer(Arc::clone(&core))),
                size,
                options.output_capacity,
                options.answer_dsr,
            ) {
                Ok(bridge) => bridge,
                Err(error) => {
                    let _ = control.signal(libc::SIGKILL);
                    let _ = finish_child(&mut child, &control);
                    return Err(error);
                }
            };
            let terminal = Arc::new(PtyTerminal {
                bridge,
                resizer: core as Arc<dyn Resizer>,
                host: pinned.clone(),
                console_host_pid: None,
            });
            let _ = control.terminal.set(Arc::clone(&terminal));
            Ok(Spawned {
                pid,
                control: Arc::clone(&control) as Arc<dyn SessionControl>,
                waiter: Box::new(Waiter {
                    child: Some(child),
                    control,
                }),
                terminal: Some(terminal as Arc<dyn Terminal>),
            })
        }
    }

    fn owned(raw: i32) -> io::Result<OwnedFd> {
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: callers transfer a newly opened/duplicated descriptor into exactly one owner.
        Ok(unsafe { OwnedFd::from_raw_fd(raw) })
    }

    fn duplicate(fd: &OwnedFd) -> io::Result<OwnedFd> {
        // SAFETY: fd remains owned for the call; CLOEXEC is set atomically, not after duplication.
        owned(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) })
    }

    fn open_terminal(size: TermSize) -> io::Result<(OwnedFd, OwnedFd)> {
        // SAFETY: the static path is NUL-terminated; every returned fd is immediately RAII-owned.
        let master = owned(unsafe {
            libc::open(
                c"/dev/ptmx".as_ptr(),
                libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        })?;
        let mut name = [0u8; 128];
        // SAFETY: these Darwin ioctls operate on our master; GNAME writes at most 128 bytes.
        unsafe {
            if libc::ioctl(master.as_raw_fd(), TIOCPTYGRANT, 0) < 0
                || libc::ioctl(master.as_raw_fd(), TIOCPTYUNLK, 0) < 0
                || libc::ioctl(master.as_raw_fd(), TIOCPTYGNAME, name.as_mut_ptr()) < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        let name = CStr::from_bytes_until_nul(&name)
            .map_err(|_| io::Error::other("PTY name was not terminated"))?;
        // SAFETY: GNAME supplied a validated NUL-terminated path. CLOEXEC is atomic at open.
        let slave = owned(unsafe {
            libc::open(
                name.as_ptr(),
                libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
            )
        })?;
        set_size(master.as_raw_fd(), size)?;
        Ok((master, slave))
    }

    fn set_size(fd: i32, size: TermSize) -> io::Result<()> {
        let size = libc::winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: fd is held by an owner/ownership lock; ioctl reads this initialized winsize.
        if unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &size) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    struct Identity {
        pid: i32,
        retired: bool,
    }
    struct Core {
        #[cfg(test)]
        fault: Arc<SnapshotFault>,
        master: Mutex<Option<OwnedFd>>,
        reader: Mutex<Option<OwnedFd>>,
        writer: Mutex<Option<OwnedFd>>,
        cancelled: AtomicBool,
        reader_done: AtomicBool,
        writer_done: AtomicBool,
        identity: Mutex<Identity>,
    }

    impl Core {
        fn snapshot(&self, sid: i32) -> io::Result<Vec<Member>> {
            #[cfg(test)]
            {
                self.fault.calls.fetch_add(1, Ordering::SeqCst);
                let remaining = self.fault.remaining.load(Ordering::SeqCst);
                if remaining != 0 {
                    if remaining > 0 {
                        self.fault.remaining.fetch_sub(1, Ordering::SeqCst);
                    }
                    return Err(io::Error::new(
                        if remaining > 0 {
                            io::ErrorKind::WouldBlock
                        } else {
                            io::ErrorKind::PermissionDenied
                        },
                        "injected process snapshot failure",
                    ));
                }
            }
            members(sid)
        }
        fn ready<'a>(
            &self,
            slot: &'a Mutex<Option<OwnedFd>>,
            events: i16,
        ) -> io::Result<MutexGuard<'a, Option<OwnedFd>>> {
            loop {
                let guard = lock(slot);
                if self.cancelled.load(Ordering::SeqCst) || guard.is_none() {
                    return Err(io::Error::new(io::ErrorKind::BrokenPipe, "PTY I/O closed"));
                }
                let mut fd = libc::pollfd {
                    fd: guard.as_ref().unwrap().as_raw_fd(),
                    events,
                    revents: 0,
                };
                // SAFETY: the ownership lock prevents close/reuse while poll accesses this descriptor.
                let ready = unsafe { libc::poll(&mut fd, 1, IO_POLL_MS) };
                if ready > 0 {
                    return Ok(guard);
                }
                if ready < 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() != io::ErrorKind::Interrupted {
                        return Err(error);
                    }
                }
            }
        }

        fn close_io(&self) {
            self.cancelled.store(true, Ordering::SeqCst);
            // Nonblocking I/O and finite poll waits bound each ownership-lock hold. Never close
            // a descriptor while another thread is inside poll/read/write with its numeric fd.
            for slot in [&self.reader, &self.writer, &self.master] {
                lock(slot).take();
            }
        }
    }

    impl Resizer for Core {
        fn resize(&self, size: TermSize) -> io::Result<()> {
            let master = lock(&self.master);
            let fd = master
                .as_ref()
                .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "PTY released"))?;
            set_size(fd.as_raw_fd(), size)
        }
    }

    struct Reader(Arc<Core>);
    impl RawReader for Reader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            loop {
                let guard = match self.0.ready(&self.0.reader, libc::POLLIN) {
                    Ok(guard) => guard,
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(0),
                    Err(error) => return Err(error),
                };
                // SAFETY: the lock owns the fd and buffer is valid writable memory for its length.
                let count = unsafe {
                    libc::read(
                        guard.as_ref().unwrap().as_raw_fd(),
                        buffer.as_mut_ptr().cast(),
                        buffer.len(),
                    )
                };
                if count >= 0 {
                    return Ok(count as usize);
                }
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::EIO) {
                    return Ok(0);
                }
                if !matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) {
                    return Err(error);
                }
            }
        }
        fn close(&mut self) {
            lock(&self.0.reader).take();
            self.0.reader_done.store(true, Ordering::SeqCst);
        }
    }

    struct Writer(Arc<Core>);
    impl RawWriter for Writer {
        fn write_all(&self, mut bytes: &[u8]) -> io::Result<()> {
            while !bytes.is_empty() {
                let guard = self.0.ready(&self.0.writer, libc::POLLOUT)?;
                // SAFETY: the lock owns the fd; bytes remains readable for its full length.
                let count = unsafe {
                    libc::write(
                        guard.as_ref().unwrap().as_raw_fd(),
                        bytes.as_ptr().cast(),
                        bytes.len(),
                    )
                };
                if count > 0 {
                    bytes = &bytes[count as usize..];
                    continue;
                }
                if count == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "PTY write returned zero",
                    ));
                }
                let error = io::Error::last_os_error();
                if !matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) {
                    return Err(error);
                }
            }
            Ok(())
        }
        fn close(&self) {
            lock(&self.0.writer).take();
            self.0.writer_done.store(true, Ordering::SeqCst);
        }
    }

    struct Member {
        pid: i32,
        group: i32,
        started: (u64, u64),
    }

    fn process_info(pid: i32) -> Option<libc::proc_bsdinfo> {
        let mut info = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
        // SAFETY: the buffer has the SDK's exact layout/size, and is read only after a full write.
        let count = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size_of::<libc::proc_bsdinfo>() as i32,
            )
        };
        if count != size_of::<libc::proc_bsdinfo>() as i32 {
            return None;
        }
        // SAFETY: proc_pidinfo reported a complete initialized proc_bsdinfo.
        Some(unsafe { info.assume_init() })
    }

    fn members(sid: i32) -> io::Result<Vec<Member>> {
        // SAFETY: a null/zero query asks libproc for its required PID-buffer size.
        let bytes = unsafe { libc::proc_listpids(PROC_ALL_PIDS, 0, std::ptr::null_mut(), 0) };
        if bytes <= 0 {
            return Err(io::Error::last_os_error());
        }
        let mut pids = vec![0i32; bytes as usize / size_of::<i32>() + 128];
        // SAFETY: pids is writable for the supplied byte length.
        let bytes = unsafe {
            libc::proc_listpids(
                PROC_ALL_PIDS,
                0,
                pids.as_mut_ptr().cast(),
                (pids.len() * size_of::<i32>()) as i32,
            )
        };
        if bytes <= 0 {
            return Err(io::Error::last_os_error());
        }
        if bytes as usize >= pids.len() * size_of::<i32>() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "process snapshot filled during cleanup",
            ));
        }
        let mut result = Vec::new();
        for pid in pids
            .into_iter()
            .take(bytes as usize / size_of::<i32>())
            .filter(|pid| *pid > 0 && *pid != sid)
        {
            let Some(info) = process_info(pid) else {
                continue;
            };
            // SAFETY: getsid reads process identity; a concurrent exit is an ordinary mismatch.
            if info.pbi_status != ZOMBIE && unsafe { libc::getsid(pid) } == sid {
                result.push(Member {
                    pid,
                    group: info.pbi_pgid as i32,
                    started: (info.pbi_start_tvsec, info.pbi_start_tvusec),
                });
            }
        }
        Ok(result)
    }

    fn signal_members(sid: i32, members: Vec<Member>, signal: i32) {
        let groups: BTreeMap<_, _> = members
            .into_iter()
            .filter(|m| m.group > 0)
            .map(|m| (m.group, m))
            .collect();
        for (group, member) in groups {
            let Some(info) = process_info(member.pid) else {
                continue;
            };
            // Check both generation and session membership immediately before signaling. The
            // unreaped session leader pins the owned session identity throughout this operation.
            // This is bounded ordinary-process supervision, not a security containment boundary.
            // SAFETY: integer-only process queries/signals; no pointers or borrowed kernel memory.
            unsafe {
                if (info.pbi_start_tvsec, info.pbi_start_tvusec) == member.started
                    && libc::getsid(member.pid) == sid
                    && libc::getpgid(member.pid) == group
                {
                    libc::kill(-group, signal);
                }
            }
        }
    }

    struct Control {
        core: Arc<Core>,
        terminal: OnceLock<Arc<PtyTerminal>>,
    }
    impl Control {
        fn signal(&self, signal: i32) -> io::Result<()> {
            let identity = lock(&self.core.identity);
            if identity.retired {
                return Ok(());
            }
            if let Some(master) = lock(&self.core.master).as_ref() {
                // SAFETY: the owned PTY targets its kernel-tracked foreground group, with no PID lookup.
                unsafe {
                    libc::ioctl(master.as_raw_fd(), TIOCSIG, signal);
                }
            }
            let jobs = self.core.snapshot(identity.pid);
            if let Ok(jobs) = &jobs {
                // Preserve the snapshot's identity records, then re-check before each group signal.
                signal_members(
                    identity.pid,
                    jobs.iter()
                        .map(|m| Member {
                            pid: m.pid,
                            group: m.group,
                            started: m.started,
                        })
                        .collect(),
                    signal,
                );
            }
            // SAFETY: identity is still ours and unreaped; this also covers an empty job snapshot.
            let result = unsafe { libc::kill(identity.pid, signal) };
            if result < 0 && io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
                return Err(io::Error::last_os_error());
            }
            jobs.map(|_| ())
        }

        fn retire(&self) -> io::Result<()> {
            let mut identity = lock(&self.core.identity);
            let deadline = Instant::now() + CLEANUP;
            let result = loop {
                match self.core.snapshot(identity.pid) {
                    Ok(jobs) if jobs.is_empty() => break Ok(()),
                    Ok(jobs) => signal_members(identity.pid, jobs, libc::SIGKILL),
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                        ) =>
                    {
                        // Re-query libproc's required size on the next attempt. Process-table
                        // growth can fill a previously sufficient buffer without losing ownership.
                    }
                    Err(error) => break Err(error),
                }
                if Instant::now() >= deadline {
                    break Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "could not verify owned terminal-session cleanup before deadline",
                    ));
                }
                std::thread::sleep(Duration::from_millis(2));
            };
            identity.retired = true; // Before the leader is reaped, and before another signal caller.
            if let Err(error) = &result {
                eprintln!("manifoldd: macOS PTY session {} cleanup failed: {error}; owned jobs may remain; future signals retired", identity.pid);
            }
            result
        }

        fn finish_io(&self) {
            if let Some(terminal) = self.terminal.get() {
                let deadline = Instant::now() + DRAIN;
                while !self.core.reader_done.load(Ordering::SeqCst) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(2));
                }
                terminal.shutdown(); // Bridge drains queued output before its consumer exits.
            }
            self.core.close_io();
        }
    }

    impl SessionControl for Control {
        fn request_stop(&self) -> io::Result<()> {
            self.signal(libc::SIGTERM)
        }
        fn force_kill(&self) -> io::Result<()> {
            self.signal(libc::SIGKILL)
        }
        fn release(&self) {
            if let Some(terminal) = self.terminal.get() {
                terminal.shutdown();
            }
            self.core.close_io();
        }
    }
    impl Drop for Control {
        fn drop(&mut self) {
            self.core.close_io();
        }
    }

    fn finish_child(child: &mut Child, control: &Control) -> io::Result<Option<i32>> {
        loop {
            let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
            // SAFETY: only this waiter observes this child; WNOWAIT leaves its identity reserved.
            // This blocks outside every control/descriptor mutex, so stop/kill remain callable.
            if unsafe {
                libc::waitid(
                    libc::P_PID,
                    child.id(),
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOWAIT,
                )
            } == 0
            {
                break;
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                lock(&control.core.identity).retired = true;
                control.finish_io();
                return Err(error);
            }
        }
        let cleanup = control.retire();
        // WNOWAIT proved this child exited; no control mutex is held across the final reap.
        let status = child.wait();
        control.finish_io();
        cleanup?;
        status.map(|status| status.code())
    }

    struct Waiter {
        child: Option<Child>,
        control: Arc<Control>,
    }
    impl ExitWaiter for Waiter {
        fn wait(mut self: Box<Self>) -> io::Result<Option<i32>> {
            finish_child(
                &mut self.child.take().expect("waiter owns child"),
                &self.control,
            )
        }
    }
    impl Drop for Waiter {
        fn drop(&mut self) {
            if let Some(mut child) = self.child.take() {
                let _ = self.control.signal(libc::SIGKILL);
                let _ = finish_child(&mut child, &self.control);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::spawn::WriteOrigin;

        fn test_spec(args: &[&str]) -> SpawnSpec {
            SpawnSpec {
                program: "/bin/zsh".into(),
                args: args.iter().map(|s| (*s).into()).collect(),
                cwd: Some(std::env::temp_dir()),
                size: TermSize::new(24, 80),
            }
        }
        fn alive(pid: i32) -> bool {
            let result = Command::new("/bin/ps")
                .args(["-p", &pid.to_string(), "-o", "stat="])
                .output()
                .unwrap();
            result.status.success()
                && !result.stdout.is_empty()
                && !String::from_utf8_lossy(&result.stdout)
                    .trim()
                    .starts_with('Z')
        }

        #[test]
        fn one_transient_snapshot_failure_still_cleans_a_real_background_job() {
            let (binding, pinned) = Binding::pin(&ConPtyHost::System).unwrap();
            let Spawned {
                pid,
                control: _,
                waiter,
                terminal,
            } = binding
                .spawn(
                    &test_spec(&["-f", "-i"]),
                    &pinned,
                    &PtyOptions::default(),
                    false,
                )
                .unwrap();
            let terminal = terminal.unwrap();
            terminal
                .write(
                    WriteOrigin::User,
                    b"unsetopt BANG_HIST; printf 'READY_%s\\n' PTY\n",
                )
                .unwrap();
            assert!(terminal
                .output()
                .wait_for(b"READY_PTY", Duration::from_secs(3)));
            terminal.write(WriteOrigin::User, b"unsetopt CHECK_JOBS HUP; trap '' HUP; sleep 60 & printf '\\nBG_%s\\n' \"$!\"\n").unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            let bg = loop {
                let text = String::from_utf8_lossy(&terminal.output().snapshot()).into_owned();
                if let Some(bg) = text.match_indices("BG_").find_map(|(at, _)| {
                    text[at + 3..]
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect::<String>()
                        .parse::<i32>()
                        .ok()
                }) {
                    break bg;
                }
                assert!(
                    Instant::now() < deadline,
                    "background PID missing: {text:?}"
                );
                std::thread::sleep(Duration::from_millis(5));
            };
            assert!(alive(bg));
            // SAFETY: integer-only identity observation, independently tying the live job to this shell.
            assert_eq!(unsafe { libc::getsid(bg) }, pid as i32);
            binding.fault.remaining.store(1, Ordering::SeqCst);
            terminal.write(WriteOrigin::User, b"exit 23\n").unwrap();
            let result = waiter.wait();
            let survived = alive(bg);
            // Clean up the pre-fix survivor even when the covering assertion is about to fail.
            if survived {
                // SAFETY: this live PID was positively identified as the fixture's background job.
                unsafe {
                    libc::kill(bg, libc::SIGKILL);
                }
            }
            println!(
                "cleanup={result:?}, bg_survived={survived}, snapshots={}",
                binding.fault.calls.load(Ordering::SeqCst)
            );
            assert_eq!(result.unwrap(), Some(23));
            assert!(
                !survived,
                "the transient snapshot error left the background job running"
            );
            assert!(binding.fault.calls.load(Ordering::SeqCst) >= 2);
        }

        #[test]
        fn a_retired_identity_cannot_signal_an_unrelated_live_pid() {
            let mut sentinel = Command::new("/bin/sleep")
                .arg("60")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            assert!(sentinel.try_wait().unwrap().is_none());
            let fault = Arc::new(SnapshotFault::default());
            let control = Control {
                core: Arc::new(Core {
                    master: Mutex::new(None),
                    reader: Mutex::new(None),
                    writer: Mutex::new(None),
                    cancelled: AtomicBool::new(true),
                    reader_done: AtomicBool::new(true),
                    writer_done: AtomicBool::new(true),
                    identity: Mutex::new(Identity {
                        pid: sentinel.id() as i32,
                        retired: true,
                    }),
                    fault: Arc::clone(&fault),
                }),
                terminal: OnceLock::new(),
            };
            control.force_kill().unwrap();
            control.request_stop().unwrap();
            let attempted = fault.calls.load(Ordering::SeqCst);
            let still_alive = sentinel.try_wait().unwrap().is_none();
            let _ = sentinel.kill();
            let _ = sentinel.wait();
            assert_eq!(
                attempted, 0,
                "retired identity reached OS process discovery"
            );
            assert!(
                still_alive,
                "a reused/unrelated PID was signaled after retirement"
            );
        }

        // Keep the producer blocked independently of finish_io. Otherwise a fast real PTY
        // can finish reading before process exit, masking removal of the drain wait entirely.
        struct GatedTail {
            release: std::sync::mpsc::Receiver<()>,
            core: Arc<Core>,
            sent: bool,
        }
        impl RawReader for GatedTail {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                if self.sent {
                    return Ok(0);
                }
                self.release.recv().map_err(|_| io::ErrorKind::BrokenPipe)?;
                let tail = b"GATED_TAIL\n";
                buffer[..tail.len()].copy_from_slice(tail);
                self.sent = true;
                Ok(tail.len())
            }
            fn close(&mut self) {
                self.core.reader_done.store(true, Ordering::SeqCst);
            }
        }

        fn gated_drain() -> (Arc<Control>, std::sync::mpsc::Sender<()>) {
            let core = Arc::new(Core {
                fault: Arc::new(SnapshotFault::default()),
                master: Mutex::new(None),
                reader: Mutex::new(None),
                writer: Mutex::new(None),
                cancelled: AtomicBool::new(false),
                reader_done: AtomicBool::new(false),
                writer_done: AtomicBool::new(false),
                identity: Mutex::new(Identity { pid: 0, retired: true }),
            });
            let (release, gate) = std::sync::mpsc::channel();
            let bridge = Bridge::start(
                "gated-drain",
                Box::new(GatedTail { release: gate, core: Arc::clone(&core), sent: false }),
                Arc::new(Writer(Arc::clone(&core))),
                TermSize::new(24, 80),
                1024,
                false,
            ).unwrap();
            let terminal = Arc::new(PtyTerminal {
                bridge,
                resizer: Arc::clone(&core) as Arc<dyn Resizer>,
                host: Binding::pin(&ConPtyHost::System).unwrap().1,
                console_host_pid: None,
            });
            let control = Arc::new(Control { core, terminal: OnceLock::new() });
            assert!(control.terminal.set(terminal).is_ok());
            (control, release)
        }

        fn wait_for_gated_cleanup(control: &Control) {
            let deadline = Instant::now() + Duration::from_secs(1);
            while !control.core.reader_done.load(Ordering::SeqCst)
                || !control.core.writer_done.load(Ordering::SeqCst)
                || !control.terminal.get().unwrap().output().is_closed()
            {
                assert!(Instant::now() < deadline, "gated drain fixture threads did not close");
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        #[test]
        fn finish_io_waits_for_the_reader_before_closing_output() {
            let (control, release) = gated_drain();
            let (started_tx, started_rx) = std::sync::mpsc::channel();
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let worker_control = Arc::clone(&control);
            let worker = std::thread::spawn(move || {
                started_tx.send(()).unwrap();
                worker_control.finish_io();
                done_tx.send(()).unwrap();
            });
            started_rx.recv().unwrap();
            assert!(!control.core.reader_done.load(Ordering::SeqCst));
            let closed_before_reader = done_rx.recv_timeout(Duration::from_millis(25)).is_ok();
            // Always unblock and join the producer/finisher before asserting, including mutants.
            release.send(()).unwrap();
            worker.join().unwrap();
            wait_for_gated_cleanup(&control);
            let output = control.terminal.get().unwrap().output();
            assert!(!closed_before_reader, "finish_io returned before the controlled reader completed");
            assert!(output.wait_for(b"GATED_TAIL", Duration::from_secs(1)), "controlled tail was lost before output shutdown");
        }

        #[test]
        fn finish_io_bounds_the_wait_for_a_reader_that_never_finishes() {
            let (control, release) = gated_drain();
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let worker_control = Arc::clone(&control);
            let worker = std::thread::spawn(move || {
                worker_control.finish_io();
                done_tx.send(()).unwrap();
            });
            let bounded = done_rx.recv_timeout(DRAIN + Duration::from_millis(250)).is_ok();
            let pending_at_return = !control.core.reader_done.load(Ordering::SeqCst);
            // Release even an unbounded-wait mutant so no fixture thread is abandoned.
            release.send(()).unwrap();
            worker.join().unwrap();
            wait_for_gated_cleanup(&control);
            assert!(bounded, "finish_io exceeded its bounded drain wait");
            assert!(pending_at_return, "fixture reader completed without being released");
            assert!(control.core.cancelled.load(Ordering::SeqCst));
        }

        #[test]
        fn allocated_and_duplicated_descriptors_are_noninheritable() {
            let (master, slave) = open_terminal(TermSize::new(24, 80)).unwrap();
            let duplicate = duplicate(&master).unwrap();
            for fd in [&master, &slave, &duplicate] {
                // SAFETY: every descriptor is locally owned; fcntl reads its flags.
                assert_ne!(
                    unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC,
                    0
                );
            }
            // SAFETY: same locally owned master; nonblocking mode is a kernel-observed fact.
            assert_ne!(
                unsafe { libc::fcntl(master.as_raw_fd(), libc::F_GETFL) } & libc::O_NONBLOCK,
                0
            );
        }

        #[test]
        fn cleanup_deadline_is_reported_and_signaling_is_retired() {
            let (binding, pinned) = Binding::pin(&ConPtyHost::System).unwrap();
            let Spawned {
                control, waiter, ..
            } = binding
                .spawn(
                    &test_spec(&["-fc", "exit 0"]),
                    &pinned,
                    &PtyOptions::default(),
                    false,
                )
                .unwrap();
            binding.fault.remaining.store(isize::MAX, Ordering::SeqCst);
            let started = Instant::now();
            let error = waiter.wait().unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            assert!(started.elapsed() < Duration::from_secs(1));
            let attempts = binding.fault.calls.load(Ordering::SeqCst);
            assert!(attempts > 1, "no transient retries were attempted");
            control.force_kill().unwrap();
            assert_eq!(binding.fault.calls.load(Ordering::SeqCst), attempts);
        }

        #[test]
        fn permanent_cleanup_failure_is_reported_and_later_signals_are_retired() {
            let (binding, pinned) = Binding::pin(&ConPtyHost::System).unwrap();
            let Spawned {
                control, waiter, ..
            } = binding
                .spawn(
                    &test_spec(&["-fc", "exit 0"]),
                    &pinned,
                    &PtyOptions::default(),
                    false,
                )
                .unwrap();
            binding.fault.remaining.store(-1, Ordering::SeqCst);
            let error = waiter.wait().unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            let attempts = binding.fault.calls.load(Ordering::SeqCst);
            assert!(attempts > 0, "cleanup was never attempted");
            control.force_kill().unwrap();
            control.request_stop().unwrap();
            assert_eq!(
                binding.fault.calls.load(Ordering::SeqCst),
                attempts,
                "late control retried a retired identity"
            );
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) struct Binding;
#[cfg(not(target_os = "macos"))]
impl Binding {
    pub(crate) fn pin(_host: &super::ConPtyHost) -> io::Result<(Self, super::PinnedHost)> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "interactive PTYs are implemented only on macOS and Windows",
        ))
    }
    pub(crate) fn spawn(
        &self,
        _spec: &super::super::SpawnSpec,
        _pinned: &super::PinnedHost,
        _options: &super::PtyOptions,
        _defer_output: bool,
    ) -> io::Result<super::super::Spawned> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no PTY backend for this Unix target",
        ))
    }
}

pub(crate) fn what_the_search_path_finds() -> io::Result<Option<PathBuf>> {
    Ok(None)
}
