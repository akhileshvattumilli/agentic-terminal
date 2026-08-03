//! The daemon endpoint: a filesystem-path UDS on Unix, a named pipe on Windows.
//!
//! # Two transports are excluded on purpose
//!
//! **No loopback TCP, ever.** Spike 2.1 §2c measured it blocked under the Codex sandbox by an
//! explicit Windows Firewall rule (`codex_sandbox_offline_block_loopback_tcp`), and it is the
//! transport most likely to be filtered in a managed environment besides. There is no fallback
//! to it and there must never be one.
//!
//! **No abstract-namespace sockets on Linux.** Spike 2.1 §2a: abstract sockets are
//! network-namespace scoped, so they lose to `--unshare-net`, while a filesystem-path socket is
//! scoped by the mount namespace and survives it. `interprocess` would happily give us an
//! abstract socket through `GenericNamespaced` — on Windows that is the *only* thing a local
//! socket can be (a named pipe), which is why the choice is made per platform below rather than
//! by asking the crate what it supports.
//!
//! # Why the endpoint is derived from `MANIFOLD_HOME`
//!
//! So tests get their own daemon. Every integration test in this crate points `MANIFOLD_HOME` at
//! a scratch directory, which yields a distinct endpoint, which means a test can start a real
//! daemon without finding, or becoming, the developer's.

use std::io;
use std::path::PathBuf;

use interprocess::local_socket::traits::Stream as _;
use interprocess::local_socket::ListenerOptions;
#[cfg(unix)]
use interprocess::local_socket::{GenericFilePath, ToFsName};
#[cfg(windows)]
use interprocess::local_socket::{GenericNamespaced, ToNsName};

pub use interprocess::local_socket::{Listener, Stream};

/// `$MANIFOLD_HOME`, else `~/.manifold`. Mirrors `protocol::buf::root`'s resolution minus its
/// `buf` suffix; the store's root is not the daemon's business and vice versa.
pub fn manifold_home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("MANIFOLD_HOME") {
        if !home.is_empty() {
            return Some(PathBuf::from(home));
        }
    }
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))?;
    Some(PathBuf::from(home).join(".manifold"))
}

fn home() -> io::Result<PathBuf> {
    manifold_home().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no MANIFOLD_HOME, HOME or USERPROFILE is set, so the daemon has no endpoint to use",
        )
    })
}

/// FNV-1a over the home path, so two homes never collide on one pipe name.
///
/// Hand-rolled rather than `DefaultHasher` because this value is baked into a name that two
/// separately built binaries must agree on: `DefaultHasher`'s output is explicitly not stable
/// across Rust releases, so a client and a daemon built by different toolchains would compute
/// different endpoints and each conclude the other was not running.
fn home_tag(path: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The endpoint for a given home, as a human-readable string.
///
/// The `_at` forms exist so a caller can address a specific home without going through the
/// environment. That is what the integration tests use: `MANIFOLD_HOME` is process-global, so a
/// test that set it to reach its own daemon would be changing it underneath every other test in
/// the same binary. Passing the home explicitly removes the shared mutable state instead of
/// synchronising around it.
pub fn endpoint_label_at(home: &std::path::Path) -> String {
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\{}", pipe_name(home))
    }
    #[cfg(unix)]
    {
        socket_path(home).display().to_string()
    }
}

/// The endpoint as a human-readable string, for diagnostics and for the readiness line.
pub fn endpoint_label() -> io::Result<String> {
    Ok(endpoint_label_at(&home()?))
}

#[cfg(windows)]
fn pipe_name(home: &std::path::Path) -> String {
    format!("manifoldd-{:016x}", home_tag(&home.to_string_lossy()))
}

#[cfg(unix)]
fn socket_path(home: &std::path::Path) -> PathBuf {
    // Named by the home's hash as well as living inside it, so that a socket left in a shared
    // directory by an earlier layout can never be mistaken for this one's.
    home.join(format!(
        "manifoldd-{:016x}.sock",
        home_tag(&home.to_string_lossy())
    ))
}

/// Connect to the daemon serving `home`.
pub fn connect_at(home: &std::path::Path) -> io::Result<Stream> {
    #[cfg(windows)]
    {
        Stream::connect(pipe_name(home).to_ns_name::<GenericNamespaced>()?)
    }
    #[cfg(unix)]
    {
        Stream::connect(socket_path(home).to_fs_name::<GenericFilePath>()?)
    }
}

/// Connect to a running daemon.
pub fn connect() -> io::Result<Stream> {
    connect_at(&home()?)
}

/// Bind the endpoint and start listening.
pub fn bind() -> io::Result<Listener> {
    let home = home()?;
    #[cfg(windows)]
    {
        ListenerOptions::new()
            .name(pipe_name(&home).to_ns_name::<GenericNamespaced>()?)
            .create_sync()
    }
    #[cfg(unix)]
    {
        // The socket is a file, so its directory has to exist and a dead daemon's socket has to
        // be cleared out of the way. `reclaim_name` is the crate's own stale-socket handling; it
        // only removes a name nothing is listening on.
        std::fs::create_dir_all(&home)?;
        ListenerOptions::new()
            .name(socket_path(&home).to_fs_name::<GenericFilePath>()?)
            .reclaim_name(true)
            .create_sync()
    }
}

/// Explain a failure to reach the daemon **without asserting why it failed**.
///
/// Spike 2.1 §7.6 is explicit about this: a named-pipe denial surfaced as `EPERM` (a
/// restricted-token ACL check) and a loopback-TCP denial as `ECONNREFUSED` (a firewall rule) —
/// two mechanisms, two error shapes, neither of which means "nothing is listening". A message
/// that reads the absence of a daemon off any single errno would be confidently wrong in exactly
/// the environment this daemon has to work in, so the raw error is reported and the likeliest
/// reading is offered as a reading.
pub fn describe_connect_failure(endpoint: &str, err: &io::Error) -> String {
    let os = err
        .raw_os_error()
        .map(|c| format!(" (os error {c})"))
        .unwrap_or_default();
    format!(
        "manifoldd: cannot reach a daemon at {endpoint}\n  \
         transport error: {err}{os} [kind: {:?}]\n  \
         the usual cause is that no daemon is running there — start one with `manifoldd start`.\n  \
         it is not the only cause: a connect can also be refused by a sandbox or an ACL, and \
         those denials do not share one error shape, so this message reports what the OS said \
         rather than guessing which case it is.",
        err.kind()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_is_stable_and_separates_homes() {
        // Pinned literal: if this value ever changes, a client and a daemon built either side of
        // the change stop finding each other. That is a breaking change and should look like one.
        assert_eq!(home_tag("C:\\scratch\\manifold"), 0xb2e0_e459_7798_5d16);
        assert_ne!(home_tag("/a/home"), home_tag("/b/home"));
        assert_eq!(home_tag("/a/home"), home_tag("/a/home"));
    }

    #[test]
    fn the_endpoint_is_never_a_tcp_address() {
        // A cheap standing guard on the one transport spike 2.1 measured as blocked. It would
        // catch a well-meaning "fall back to 127.0.0.1 if the pipe fails" arriving later.
        //
        // The label is asserted non-empty FIRST, and the resolution is unwrapped rather than
        // defaulted. With `unwrap_or_default()` an environment where the endpoint cannot be
        // resolved at all yields "", and both negative assertions below then pass without
        // examining anything — a guard against a TCP fallback that is satisfied by the absence
        // of any endpoint is not a guard.
        let label = endpoint_label().expect("no endpoint could be resolved, so this test would \
                                             be asserting about nothing");
        assert!(!label.is_empty(), "an empty label passes both checks below vacuously");
        assert!(!label.contains("127.0.0.1"), "{label}");
        assert!(!label.contains("localhost"), "{label}");
    }

    #[cfg(unix)]
    #[test]
    fn the_unix_socket_is_a_filesystem_path_not_an_abstract_name() {
        let path = socket_path(std::path::Path::new("/tmp/manifold-test"));
        assert!(path.is_absolute(), "{path:?}");
        assert!(
            !path.to_string_lossy().starts_with('@'),
            "an abstract socket is netns-scoped and loses to --unshare-net (spike 2.1 §2a)"
        );
    }
}
