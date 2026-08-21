//! PTY-backed sessions, and the host pin they are created under.
//!
//! # Why this does not use `portable-pty` — the recorded reason
//!
//! > **If you are here to simplify this module by taking the dependency, this section is the
//! > thing to argue against.** It is not a preference. Every claim below cites the version and
//! > line it was read at: `portable-pty` **0.9.0** from crates.io, the version spike 2.2 measured.
//!
//! The seam comment in `spawn/mod.rs` assumed 2.4 would take the crate and work around its
//! memoized `LoadLibrary("conpty.dll")`. It does not, for a reason only visible from inside the
//! code: **brief non-negotiable 1 is structurally inexpressible through that crate.**
//!
//! 1. **The attribute list has exactly one entry and the crate builds it.**
//!    `PsuedoCon::spawn_command` (`src/win/psuedocon.rs:127-129`) does:
//!    ```ignore
//!    let mut attrs = ProcThreadAttributeList::with_capacity(1)?;   // :127
//!    attrs.set_pty(self.con)?;                                     // :128
//!    si.lpAttributeList = attrs.as_mut_ptr();                      // :129
//!    ```
//!    The capacity is the literal `1`; `ProcThreadAttributeList`
//!    (`src/win/procthreadattr.rs:15-47`) exposes `with_capacity` and `set_pty` and nothing that
//!    adds a job. Both the list and the count are local to that function, so there is no seam to
//!    reach — not a feature flag, not a builder, not a public field.
//! 2. **The `CreateProcessW` call is the crate's** (`src/win/psuedocon.rs:139+`), so neither the
//!    job attribute nor `CREATE_SUSPENDED` can be introduced from outside.
//! 3. **Attaching the job after the fact is exactly the window** `spawn/windows.rs` opened
//!    `CREATE_SUSPENDED` to close — the child is running and can spawn a grandchild outside the
//!    job — and option 2 removes that fallback too.
//!
//! So `CreateProcessW` has to be hand-rolled regardless of anything else, and once it is, the
//! remaining ConPTY surface is three `GetProcAddress` calls. Binding them directly costs less
//! than the dependency and pays for itself twice over:
//!
//! - **The pin becomes exact and provable.** The entry points come from a module *we* opened, by
//!   absolute path, and [`PinnedHost::path`] is read back out of the loaded module with
//!   `GetModuleFileNameW` — so it reports the host that was actually bound, not the one that was
//!   requested. Spike 2.2 §2's failure is a host that is silently *different from what you think*,
//!   and only a read-back can catch that. The crate's `load_conpty`
//!   (`src/win/psuedocon.rs:44-58`) reports nothing at all.
//! - **The pin becomes per-spawner instead of per-process.** The crate memoizes the choice in a
//!   `lazy_static CONPTY` (`src/win/psuedocon.rs:61-63`), which would make the substitution test
//!   in `tests/daemon_2_4.rs` unwritable: it pins two different hosts **in one process** and
//!   asserts they differ. A test that cannot pin the wrong host cannot prove the right one was
//!   pinned.
//!
//! What taking the dependency *would* have given us, and what was reimplemented instead: the
//! `INVALID_HANDLE_VALUE` std-handle fix (`src/win/psuedocon.rs:118-125` — 2.4 hit the identical
//! failure independently and arrived at the same three lines), and Windows argument quoting.
//!
//! The cost is honest and should be weighed, not hidden: ~450 lines of `unsafe` Win32 in
//! `windows.rs` that a dependency would have carried and that is now this leg's
//! correctness-critical surface, and no Unix implementation at all (see `unix.rs`).

use std::io;
use std::path::PathBuf;

use super::{SessionSpawner, SpawnSpec, Spawned};

// Only the ConPTY half needs these, and on Linux that half does not exist. Gated with the items
// that use them so `cargo check --target x86_64-unknown-linux-gnu --all-targets` stays clean
// rather than reporting the whole Windows implementation as unused.
#[cfg(windows)]
use std::path::Path;
#[cfg(any(windows, target_os = "macos"))]
use std::sync::Arc;

#[cfg(any(windows, target_os = "macos"))]
use protocol::daemon_msg::TerminalInfo;

#[cfg(any(windows, target_os = "macos"))]
use super::{Terminal, WriteOrigin};

pub mod bridge;

pub use bridge::{EventStream, OutputTap, PtyEvent, DSR_QUERY, DSR_REPLY};

#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

// Task 2.13's leak probes. `registry.rs`'s tests need them to assert that a session whose wait
// thread could not start left no process behind, and they can only be implemented against Win32.
// Gated on the fault-injection feature so a product build carries neither.
#[cfg(all(test, windows, feature = "win32-fault-injection"))]
pub(crate) use platform::{process_alive, wait_until_dead};

/// Which ConPTY implementation to bind, decided **once, before the first PTY exists**.
///
/// Spike 2.2 §2 measured this machine running two different ConPTY implementations depending
/// only on `PATH`, disagreeing on the resize repaint the entire VT-grid design rests on (749
/// bytes and 11 re-sent markers under the OS host; 10 bytes and 0 markers under WezTerm's
/// sideloaded one, stable over three runs each). This enum is what makes that a decision instead
/// of an accident.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ConPtyHost {
    /// The operating system's implementation, from `%SystemRoot%\System32\kernel32.dll` by
    /// absolute path. **The default, and what every 2.4 measurement was taken under.** kernel32
    /// is already loaded in every process, so opening it by absolute path cannot load a second
    /// copy of anything — it resolves to the module that is already there, which is the one the
    /// OS put there.
    #[default]
    System,
    /// A specific `conpty.dll`, by absolute path. This is the sideload shape, made explicit: if a
    /// deployment wants WezTerm's or Windows Terminal's ConPTY, it says so and the choice is
    /// recorded in every `SessionInfo` it produces.
    Sideloaded(PathBuf),
    /// Whatever a bare `LoadLibrary("conpty.dll")` finds — the standard DLL search order,
    /// **including `PATH`**.
    ///
    /// This is what `portable-pty` 0.9 and Codex's vendored fork both do (spike 2.2 §2, §9), and
    /// it is here **only so the hazard is testable**. It is never a default and nothing in the
    /// daemon selects it. On the machine 2.4 was built on it resolves to
    /// `C:\Program Files\WezTerm\conpty.dll`, which is what makes the substitution test's
    /// positive control real rather than hypothetical.
    SearchPath,
}

/// Which implementation was pinned, as read back from the loaded module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedHost {
    /// Short, stable name for the class of host: `os-kernel32`, `sideloaded`, `search-path`.
    pub kind: &'static str,
    /// Windows: the loaded module path, read back after binding. macOS: the kernel PTY
    /// master device opened atomically for every session (`/dev/ptmx`).
    pub path: PathBuf,
}

impl PinnedHost {
    /// Whether this is the operating system's own implementation.
    pub fn is_os(&self) -> bool {
        matches!(self.kind, "os-kernel32" | "macos-pty")
    }
}

impl std::fmt::Display for PinnedHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.kind, self.path.display())
    }
}

/// Knobs that are not part of the session protocol.
#[derive(Debug, Clone)]
pub struct PtyOptions {
    /// Answer any `ESC[6n` in the output stream with the `ESC[1;1R` stopgap.
    ///
    /// **True in every product path.** It is a field at all because brief §3 requires proving the
    /// reply is *necessary* rather than asserting that nothing goes wrong without it — which can
    /// only be done by suppressing it and showing the session then wedges.
    ///
    /// Note that with [`PtyOptions::inherit_cursor`] off, ConPTY itself never asks (see the
    /// measurement on `PSEUDOCONSOLE_INHERIT_CURSOR` in `windows.rs`). The responder still
    /// matters, because the *programs inside* the session ask: a shell prompt, a line editor or a
    /// full-screen application issuing `ESC[6n` blocks until the terminal replies, exactly as
    /// ConPTY did. The daemon is the terminal, so answering is its job either way.
    pub answer_dsr: bool,
    /// Pass `PSEUDOCONSOLE_INHERIT_CURSOR` to `CreatePseudoConsole`.
    ///
    /// **False**, which is a change from what spike 2.2 measured through `portable-pty` and is
    /// the single most consequential decision in this file. The full reasoning and the
    /// measurement are on `PSEUDOCONSOLE_INHERIT_CURSOR` in `windows.rs`; the short form is that
    /// this flag is what makes ConPTY demand a cursor-position reply before the shell will start,
    /// and a daemon-owned session has no cursor to inherit. Turning it off removes that startup
    /// handshake, and with it the wedged-console state in which several teardown primitives were
    /// measured stalling (see "Teardown order" in `windows.rs`).
    pub inherit_cursor: bool,
    /// How many bytes of output [`OutputTap`] keeps. Beyond this the oldest are dropped, counted
    /// by [`OutputTap::dropped_bytes`].
    pub output_capacity: usize,
}

impl Default for PtyOptions {
    fn default() -> Self {
        Self {
            answer_dsr: true,
            inherit_cursor: false,
            // Enough for a screenful of repaints many times over; small enough that a runaway
            // session costs a fixed 256 KB rather than the daemon's address space.
            output_capacity: 256 * 1024,
        }
    }
}

/// Creates ConPTY-backed sessions, all under one pinned host.
pub struct PtySpawner {
    binding: platform::Binding,
    pinned: PinnedHost,
    options: PtyOptions,
}

impl std::fmt::Debug for PtySpawner {
    /// Reports the pin, because that is the only thing about a spawner anyone needs to know and
    /// the one thing a report that omits it is wrong without (spike 2.2 §2).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtySpawner")
            .field("host", &self.pinned)
            .field("answer_dsr", &self.options.answer_dsr)
            .finish()
    }
}

impl PtySpawner {
    /// Pin the ConPTY host and build a spawner.
    ///
    /// **Must be called before any PTY is created under this spawner**, which is structurally
    /// guaranteed: there is no other way to obtain one. The returned [`PinnedHost`] is the same
    /// value every session's [`TerminalInfo`] will carry, so a fixture that records it is
    /// recording what actually produced it (spike 2.2 §2: a fixture that does not name its host
    /// is measuring the developer's `PATH`).
    pub fn new(host: ConPtyHost) -> io::Result<(Self, PinnedHost)> {
        Self::with_options(host, PtyOptions::default())
    }

    pub fn with_options(host: ConPtyHost, options: PtyOptions) -> io::Result<(Self, PinnedHost)> {
        let (binding, pinned) = platform::Binding::pin(&host)?;
        Ok((
            PtySpawner {
                binding,
                pinned: pinned.clone(),
                options,
            },
            pinned,
        ))
    }

    pub fn pinned_host(&self) -> &PinnedHost {
        &self.pinned
    }
}

impl SessionSpawner for PtySpawner {
    fn spawn(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
        self.binding.spawn(spec, &self.pinned, &self.options, false)
    }

    fn spawn_deferred(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
        self.binding.spawn(spec, &self.pinned, &self.options, true)
    }
}

/// Resolve `conpty.dll` the way `portable-pty` does, and report what that finds — without
/// binding it to anything.
///
/// Exists so a test can show that the search-order hazard is *live on this machine*, which is
/// what makes an assertion that the OS host was pinned mean something. `Ok(None)` means no
/// `conpty.dll` is reachable on the search path at all.
///
/// > [!warning] This probe EXECUTES code
/// > "Without binding it to anything" describes what *this function* does with the result, not
/// > what the operating system does to produce it. `LoadLibrary` maps the DLL and **runs its
/// > `DllMain`** — so probing the search path runs whatever `conpty.dll` the search order finds,
/// > in this process, with this process's privileges. On a machine where `PATH` is
/// > attacker-influenced that is the whole game, and it happens before anything here can inspect
/// > the result and reject it.
/// >
/// > Acceptable today only because this is reached from tests and never from the daemon: nothing
/// > in `server.rs` or `cli.rs` calls it, and [`ConPtyHost::SearchPath`] is likewise test-only.
/// > **A caller that wants to report the search path from the daemon must not use this** —
/// > `LoadLibraryExW` with `LOAD_LIBRARY_AS_DATAFILE` maps the file without executing it, which
/// > is enough to read a path back and is the correct tool for a diagnostic.
pub fn what_the_search_path_finds() -> io::Result<Option<PathBuf>> {
    platform::what_the_search_path_finds()
}

// These are the ConPTY implementation's own building blocks. Gated so the Linux typecheck
// stays warning-clean rather than reporting the whole Windows half as dead code — on that
// target `PtySpawner::new` cannot succeed, so none of it is reachable.
///
/// The terminal side of one PTY session. Produced only by [`PtySpawner`].
#[cfg(any(windows, target_os = "macos"))]
pub(crate) struct PtyTerminal {
    bridge: bridge::Bridge,
    resizer: Arc<dyn platform::Resizer>,
    host: PinnedHost,
    console_host_pid: Option<u32>,
}

#[cfg(any(windows, target_os = "macos"))]
impl Terminal for PtyTerminal {
    fn resize(&self, size: protocol::daemon_msg::TermSize) -> io::Result<()> {
        let resizer = Arc::clone(&self.resizer);
        // The pseudoconsole call happens *inside* the publisher's lock, alongside the recorded
        // size and the marker. This closure is the whole atomicity guarantee.
        self.bridge
            .publisher
            .resize_under_lock(size, move |clamped| resizer.resize(clamped))
            .map(|_epoch| ())
    }

    fn info(&self) -> TerminalInfo {
        TerminalInfo {
            size: self.bridge.publisher.size(),
            host: self.host.kind.to_string(),
            host_path: self.host.path.display().to_string(),
            console_host_pid: self.console_host_pid,
        }
    }

    fn write(&self, origin: WriteOrigin, bytes: &[u8]) -> io::Result<()> {
        self.bridge.write(origin, bytes)
    }

    fn output(&self) -> &OutputTap {
        &self.bridge.tap
    }

    fn subscribe(&self) -> EventStream {
        self.bridge.subscribe()
    }

    fn activate_output(&self) {
        self.bridge.activate_output();
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl PtyTerminal {
    pub(crate) fn shutdown(&self) {
        self.bridge.shutdown();
    }
}

/// Windows argument quoting, per the rules `CommandLineToArgvW` documents.
///
/// Hand-rolled because `CreateProcessW` takes one string and the child parses it back — a
/// mis-quoted argument is not a crash, it is a program silently receiving different arguments
/// than the daemon was asked to give it. `std::process::Command` does this internally and does
/// not expose it.
///
/// > [!warning] These rules do NOT cover `cmd.exe`
/// > `CommandLineToArgvW` is what a normal Win32 program uses to parse its command line, and this
/// > function is correct for that. **`cmd.exe` and `.bat`/`.cmd` files do not use it.** They
/// > re-parse the line with their own rules, in which `"` does not protect `%`, `&`, `|`, `^`,
/// > `<` and `>` — so an argument that is perfectly quoted here can still inject a second command
/// > when the program being run is a batch file or a shell (the "BatBadBut" class of bug).
/// >
/// > 2.4 is not exposed: a session runs the program a client names, directly, and there is no
/// > fixed shell with client-supplied arguments interpolated into it. **A future caller that
/// > builds a `cmd /c ...` line out of untrusted input would be**, and must escape for `cmd`'s
/// > grammar as well as this one — or, better, not build such a line at all.
#[cfg(windows)]
pub(crate) fn quote_argument(arg: &str, out: &mut String) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => {
                backslashes += 1;
                out.push('\\');
            }
            '"' => {
                // Every backslash immediately preceding a quote must be doubled, and the quote
                // itself escaped.
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push('\\');
                out.push('"');
            }
            other => {
                backslashes = 0;
                out.push(other);
            }
        }
    }
    // Trailing backslashes would otherwise escape the closing quote.
    for _ in 0..backslashes {
        out.push('\\');
    }
    out.push('"');
}

#[cfg(windows)]
pub(crate) fn build_command_line(program: &str, args: &[String]) -> String {
    let mut line = String::new();
    quote_argument(program, &mut line);
    for arg in args {
        line.push(' ');
        quote_argument(arg, &mut line);
    }
    line
}

/// A path that is `\\?\`-prefixed or otherwise fine to hand to Win32 as-is.
#[cfg(windows)]
pub(crate) fn wide(text: &str) -> Vec<u16> {
    let mut v: Vec<u16> = text.encode_utf16().collect();
    v.push(0);
    v
}

#[cfg(windows)]
pub(crate) fn wide_path(path: &Path) -> Vec<u16> {
    wide(&path.display().to_string())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_quoted_the_way_commandlinetoargvw_parses_them() {
        // The cases that matter are the ones where a naive `format!("\"{arg}\"")` is wrong.
        let cases: &[(&str, &str)] = &[
            ("plain", "plain"),
            ("has space", "\"has space\""),
            ("", "\"\""),
            // No space and no quote, so no quoting is needed at all — and trailing backslashes
            // are only dangerous *inside* quotes, where they would escape the closing one.
            (r"C:\path\", r"C:\path\"),
            // The same trailing backslash once quoting is forced by a space: now it must double.
            (r"C:\my path\", r#""C:\my path\\""#),
            (r#"say "hi""#, r#""say \"hi\"""#),
            (r#"end\"#, r#"end\"#),
            (r#"a\\"b"#, r#""a\\\\\"b""#),
        ];
        for (input, expected) in cases {
            let mut out = String::new();
            quote_argument(input, &mut out);
            assert_eq!(&out, expected, "quoting {input:?}");
        }
    }

    #[test]
    fn a_command_line_joins_program_and_arguments() {
        assert_eq!(
            build_command_line("C:\\a b\\cmd.exe", &["/c".into(), "echo hi".into()]),
            "\"C:\\a b\\cmd.exe\" /c \"echo hi\""
        );
    }
}
