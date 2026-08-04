//! Asks the operating system what its stdout actually is, and says so twice.
//!
//! This is the instrument behind task 2.4's headline acceptance — "`session create` of a real
//! shell shows REAL TTY behaviour vs pipe-exec". The claim is about what the *child* perceives,
//! so it has to be measured by a child, not by the daemon.
//!
//! # It reports through two independent channels, on purpose
//!
//! `--out <path>` writes the verdict to a file, and the same line goes to stdout. Neither alone
//! covers both arms: under the plain spawner stdout is `NUL` and nothing written there can ever
//! be read back, and under the PTY the file is the only reading that is not itself produced by
//! the mechanism under test. Two channels also make disagreement detectable, which a single one
//! cannot.
//!
//! # What discriminates a console from a pipe here
//!
//! Not `GetFileType`: the plain spawner gives the child `NUL`, and `NUL` is `FILE_TYPE_CHAR`
//! exactly like a console is. `GetConsoleMode` is the discriminator — it succeeds only on a real
//! console handle — and `GetConsoleScreenBufferInfo` is the corroborating one, because it also
//! reports the *size*, which the test can check against the size it asked the daemon for. A
//! console that is the wrong size would pass a bare is-it-a-console check.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out_path = None;
    let mut nonce = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                i += 1;
                out_path = Some(args.get(i).cloned().expect("--out needs a path"));
            }
            "--nonce" => {
                i += 1;
                nonce = args.get(i).cloned().expect("--nonce needs a value");
            }
            other => panic!("tty_probe: unknown argument {other}"),
        }
        i += 1;
    }

    let verdict = format!("TTYPROBE nonce={nonce} {}", platform::describe());
    if let Some(path) = out_path {
        std::fs::write(&path, verdict.as_bytes()).expect("writing the probe verdict");
    }
    println!("{verdict}");
}

#[cfg(windows)]
mod platform {
    use std::os::windows::io::AsRawHandle;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
        fn GetFileType(handle: *mut std::ffi::c_void) -> u32;
        fn GetConsoleScreenBufferInfo(
            handle: *mut std::ffi::c_void,
            info: *mut ConsoleScreenBufferInfo,
        ) -> i32;
    }

    #[repr(C)]
    #[derive(Default)]
    struct ConsoleScreenBufferInfo {
        size: [i16; 2],
        cursor: [i16; 2],
        attributes: u16,
        window: [i16; 4],
        max_window: [i16; 2],
    }

    pub fn describe() -> String {
        let handle = std::io::stdout().as_raw_handle().cast();
        // SAFETY: `handle` is this process's stdout; both calls take it read-only and write only
        // through their out-parameters.
        let file_type = unsafe { GetFileType(handle) };
        let mut mode = 0u32;
        let console = unsafe { GetConsoleMode(handle, &mut mode) } != 0;
        let mut info = ConsoleScreenBufferInfo::default();
        let sized = unsafe { GetConsoleScreenBufferInfo(handle, &mut info) } != 0;

        let kind = match file_type {
            0x0001 => "disk",
            0x0002 => "char",
            0x0003 => "pipe",
            _ => "unknown",
        };
        // `window` is left, top, right, bottom — inclusive — so the viewport is one more than the
        // difference. That is the number the daemon asked ConPTY for; `size` is the buffer, which
        // ConPTY may make taller.
        let viewport = if sized {
            format!(
                "{}x{}",
                info.window[3] - info.window[1] + 1,
                info.window[2] - info.window[0] + 1
            )
        } else {
            "none".to_string()
        };
        format!(
            "filetype={kind} console={} viewport={viewport}",
            if console { "yes" } else { "no" }
        )
    }
}

#[cfg(unix)]
mod platform {
    pub fn describe() -> String {
        // Never executed by the task-2.4 suite: those tests are `#[cfg(windows)]` because there
        // is no Unix PTY to compare against (`spawn/pty/unix.rs`). Present so the binary builds
        // under the Linux typecheck.
        format!(
            "filetype=unknown console={} viewport=none",
            // SAFETY: `isatty` takes an fd and has no memory effects.
            if unsafe { libc::isatty(1) } == 1 {
                "yes"
            } else {
                "no"
            }
        )
    }
}
