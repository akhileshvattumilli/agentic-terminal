//! The buffer store's on-disk layout, shared by the writer (`mfd`) and the reader (`mfd-mcp`).
//!
//! ```text
//! ~/.manifold/buf/
//!   <tool_use_id>/
//!     raw.out     the command's raw output, byte-identical to its source
//!     meta.json   envelope v0 — AND the commit marker
//! ```
//!
//! **One combined stream, not two.** Probe P1 found that Claude Code folds the child's stderr
//! into `tool_response.stdout` and leaves `stderr` empty on every payload; the failure event has
//! no stream fields at all, only a combined `error` string. There is no second stream to store,
//! so there is no `raw.stderr`. P2's PTY children may bring real stream separation, and that will
//! be an added file, not a rename of this one.
//!
//! **`meta.json` is the commit marker.** Content is written first, then `meta.json` via
//! temp-file-plus-rename. A directory without a complete `meta.json` is uncommitted and must be
//! invisible to every reader — that is what makes concurrent Bash calls safe, since a reader can
//! otherwise observe a half-written buffer at any instant.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::envelope::Envelope;

pub const RAW_OUT: &str = "raw.out";
pub const META: &str = "meta.json";

/// Per-buffer cap. A single unbounded write is a first-command bug, not a burn-in bug, so the
/// floor ships with the store itself; the global quota and its eviction policy are a separate
/// concern, and live in `mfd::hook::prune`.
pub const MAX_BUFFER_BYTES: u64 = 8 * 1024 * 1024;

/// Appended when [`MAX_BUFFER_BYTES`] forces a tail truncation, so the buffer is self-describing
/// and nobody mistakes a capped buffer for a complete one.
pub const BUFFER_TRUNCATION_MARKER: &str =
    "\n[manifold: buffer cap reached; earlier bytes retained, remainder dropped]\n";

/// Root of the store: `$MANIFOLD_HOME/buf`, else `~/.manifold/buf`.
///
/// `MANIFOLD_HOME` exists so tests and the fail-open fixtures can point the store at a scratch
/// directory. Without it every test would either write to the developer's real store or need a
/// mocked filesystem, and both make the store's most important property — that it really wrote
/// real bytes to a real disk — untestable.
pub fn root() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("MANIFOLD_HOME") {
        if !home.is_empty() {
            return Some(PathBuf::from(home).join("buf"));
        }
    }
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))?;
    Some(PathBuf::from(home).join(".manifold").join("buf"))
}

/// Create the store root with user-only permissions.
///
/// On Unix that is an explicit `0700`. On Windows the default `%USERPROFILE%` ACLs already
/// restrict to the owning user, and adding redundant ACL code would be more surface to get wrong
/// than it removes — so the platform default is relied on deliberately, not overlooked.
pub fn ensure_root(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Is `id` safe to use as a single path component?
///
/// `tool_use_id` comes from the payload, and the store joins it straight onto the root, so it is
/// an untrusted string in a filesystem position. Every id observed on CC 2.1.220 looks like
/// `toolu_01PDcvwku5k8Qr47NXWoynDV`, so a strict allowlist costs nothing and forecloses the whole
/// class: `..` walking out of the store, an absolute path replacing the root, a drive-relative
/// prefix on Windows, a NUL byte, or a nested path quietly creating directories elsewhere.
///
/// Deny-by-default, the same posture the P0 classifier took: anything unrecognized is refused
/// rather than sanitized, because a rewritten id would no longer match the `full_ref` the model
/// was handed.
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Path of a buffer directory for an id (no I/O, no existence check).
///
/// Callers must have checked [`is_safe_id`] first; [`reserve_dir`] does.
pub fn dir_for(root: &Path, id: &str) -> PathBuf {
    root.join(id)
}

/// A directory is committed iff it holds a `meta.json` that parses as an envelope.
///
/// Parsing rather than merely stat-ing is deliberate: a rename can be observed as a zero-length
/// file on some filesystems, and a reader that trusted existence alone would surface a buffer
/// whose envelope it then failed to read.
pub fn is_committed(dir: &Path) -> bool {
    read_envelope(dir).is_ok()
}

pub fn read_envelope(dir: &Path) -> io::Result<Envelope> {
    let text = fs::read_to_string(dir.join(META))?;
    serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Pick a directory for `id` that does not clash with an existing **committed** buffer, creating
/// it. Returns the directory and the id actually used (`id`, or `id-2`, `id-3`, …).
///
/// Collision safety is unconditional, not gated on probe P6's finding that ids are unique.
/// Silently overwriting one command's recoverable output with another's is the worst failure this
/// store can have, and preventing it costs a stat. An *uncommitted* directory is fair game to
/// reuse: it is either this same write retrying or the debris of a crashed one, and in neither
/// case does it hold data anyone can read.
pub fn reserve_dir(root: &Path, id: &str) -> io::Result<(PathBuf, String)> {
    if !is_safe_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tool_use_id is not usable as a path component",
        ));
    }
    for attempt in 0..1_000 {
        let candidate_id = if attempt == 0 {
            id.to_string()
        } else {
            format!("{id}-{}", attempt + 1)
        };
        let dir = dir_for(root, &candidate_id);
        if dir.exists() && is_committed(&dir) {
            continue;
        }
        fs::create_dir_all(&dir)?;
        return Ok((dir, candidate_id));
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free buffer directory after 1000 attempts",
    ))
}

/// Write `meta.json` as the commit marker: to a temp file first, then rename into place.
///
/// The rename is what makes the commit atomic for a concurrent reader — it never sees a partial
/// `meta.json`, only its absence or its entirety.
pub fn commit(dir: &Path, envelope: &Envelope) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(envelope)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let tmp = dir.join(".meta.json.tmp");
    fs::write(&tmp, &json)?;
    fs::rename(&tmp, dir.join(META))
}

/// Committed buffers, newest first by directory mtime, capped at `limit`.
///
/// Uncommitted directories are skipped rather than reported as broken: a half-written buffer is
/// the normal, expected state of a concurrent write in flight, not an error condition.
pub fn list_committed(root: &Path, limit: usize) -> io::Result<Vec<(PathBuf, Envelope)>> {
    let mut found: Vec<(std::time::SystemTime, PathBuf, Envelope)> = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        let Ok(envelope) = read_envelope(&dir) else {
            continue;
        };
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        found.push((mtime, dir, envelope));
    }
    found.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    Ok(found
        .into_iter()
        .take(limit)
        .map(|(_, d, e)| (d, e))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envelope::{ExitSource, PersistedSource, ENVELOPE_VERSION};

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "protocol-buf-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        ensure_root(&dir).unwrap();
        dir
    }

    fn envelope(id: &str) -> Envelope {
        Envelope {
            v: ENVELOPE_VERSION,
            id: id.to_string(),
            cmd: "echo hi".into(),
            cwd: "/tmp".into(),
            exit: Some(0),
            exit_source: ExitSource::Observed,
            duration_ms: Some(1),
            bytes_raw: 3,
            bytes_shaped: 3,
            truncated: false,
            shaped_output: "hi\n".into(),
            full_ref: Envelope::full_ref_for(id),
            persisted_source: PersistedSource::HookPayload,
            persisted_output_size: None,
            source_truncated_upstream: false,
            buffer_truncated: false,
            error_summary: None,
            decline_reason: None,
            is_interrupt: None,
        }
    }

    #[test]
    fn a_directory_without_meta_json_is_not_committed() {
        let root = temp_root("uncommitted");
        let (dir, _) = reserve_dir(&root, "toolu_a").unwrap();
        fs::write(dir.join(RAW_OUT), b"content").unwrap();

        assert!(!is_committed(&dir), "content alone must not count as committed");
        commit(&dir, &envelope("toolu_a")).unwrap();
        assert!(is_committed(&dir));

        fs::remove_dir_all(&root).ok();
    }

    /// The concurrent-writer case: a reader must see committed buffers only, and must not error
    /// on a half-written one. A buffer mid-write is the normal state of a parallel Bash call, not
    /// a fault.
    #[test]
    fn list_committed_skips_half_written_buffers() {
        let root = temp_root("concurrent");
        let (good, _) = reserve_dir(&root, "toolu_good").unwrap();
        fs::write(good.join(RAW_OUT), b"done").unwrap();
        commit(&good, &envelope("toolu_good")).unwrap();

        // Content present, no commit marker: exactly what a writer looks like mid-flight.
        let (partial, _) = reserve_dir(&root, "toolu_partial").unwrap();
        fs::write(partial.join(RAW_OUT), b"half").unwrap();

        // And a directory whose meta.json exists but is garbage, which a bare existence check
        // would wrongly accept.
        let (corrupt, _) = reserve_dir(&root, "toolu_corrupt").unwrap();
        fs::write(corrupt.join(META), b"{not json").unwrap();

        let listed = list_committed(&root, 10).unwrap();
        assert_eq!(listed.len(), 1, "got {listed:?}");
        assert_eq!(listed[0].1.id, "toolu_good");

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn reserve_dir_suffixes_around_a_committed_buffer_but_reuses_an_abandoned_one() {
        let root = temp_root("reserve");

        let (first, id1) = reserve_dir(&root, "toolu_x").unwrap();
        assert_eq!(id1, "toolu_x");
        // Uncommitted: the next reservation may reuse it, since it holds nothing readable.
        let (again, id2) = reserve_dir(&root, "toolu_x").unwrap();
        assert_eq!(id2, "toolu_x");
        assert_eq!(first, again);

        // Once committed it is off-limits forever.
        fs::write(first.join(RAW_OUT), b"x").unwrap();
        commit(&first, &envelope("toolu_x")).unwrap();
        let (_, id3) = reserve_dir(&root, "toolu_x").unwrap();
        assert_eq!(id3, "toolu_x-2");

        fs::remove_dir_all(&root).ok();
    }
}
