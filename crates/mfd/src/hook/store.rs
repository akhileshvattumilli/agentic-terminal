//! Store-before-shape: the buffer write that has to happen before anything is removed.
//!
//! This is an **ordering invariant, not an implementation detail**. Under L1 Manifold owned
//! execution and therefore owned the buffer; under L2 it does not, and the only thing standing
//! between error-biased truncation and permanent data loss is that the raw bytes reach disk
//! before the shaper runs. If the write fails for any reason the hook **fails open and shapes
//! nothing** — Manifold never removes text it has not first made recoverable.
//!
//! Write order within a buffer is content-first, marker-last: `raw.out`, then `meta.json` via
//! temp-file-plus-rename. Between those two moments the directory is uncommitted and invisible to
//! every reader, which is what makes concurrent Bash calls safe.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use protocol::buf::{self, BUFFER_TRUNCATION_MARKER, MAX_BUFFER_BYTES};
use protocol::{Envelope, PersistedSource};
use serde_json::Value;

/// Generous ceiling on buffer-directory count, checked cheaply before each write.
///
/// The real quota and its pruning policy live in `hook::prune`, which keeps the store four times
/// below this line; reaching it means pruning could not do its job (an unidentifiable session
/// disables it entirely, and the most-recent floor outranks the count cap), so this is the last
/// backstop rather than the working limit. Hitting it is treated as a store failure, which means
/// passthrough — the store-before-shape invariant says that if output cannot be made recoverable
/// it must not be shaped, and quietly shaping into a store that can no longer accept writes would
/// be exactly the silent data loss the invariant exists to prevent.
const SOFT_CAP_BUFFERS: usize = 2_000;

/// A buffer whose content is on disk but which has not been committed yet.
pub struct PendingBuffer {
    pub dir: PathBuf,
    /// The id actually used, which is `tool_use_id` unless a collision forced a suffix.
    pub id: String,
    pub bytes_raw: u64,
    pub persisted_source: PersistedSource,
    pub persisted_output_size: Option<u64>,
    pub source_truncated_upstream: bool,
    pub buffer_truncated: bool,
}

/// True when this payload is a background *launch* rather than a completed command.
///
/// Probe P3: CC fires PostToolUse immediately for `run_in_background`, with empty output and a
/// `backgroundTaskId`; the real output arrives later through a separate tool. Such a payload must
/// pass through **without writing a buffer** — a store full of zero-byte buffers would corrupt
/// `list_recent` and the pruning floor.
///
/// Detection keys on the field, not on a tool name: the poll tool on CC 2.1.220 is `TaskOutput`,
/// not the `BashOutput` the roadmap assumed, and a field cannot drift when upstream renames a
/// tool.
pub fn is_background_launch(response: &Value) -> bool {
    response.get("backgroundTaskId").is_some()
}

/// Write the raw output to a fresh buffer directory. The caller commits afterwards, once shaping
/// has produced the envelope.
pub fn store_raw(payload: &Value, response: &Value, raw: &str) -> io::Result<PendingBuffer> {
    let root = buf::root().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "no home directory for the store")
    })?;
    buf::ensure_root(&root)?;

    if over_soft_cap(&root) {
        return Err(io::Error::new(
            io::ErrorKind::QuotaExceeded,
            "buffer store soft cap reached; pruning did not keep the store below it",
        ));
    }

    let id = payload
        .get("tool_use_id")
        .and_then(Value::as_str)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "payload has no tool_use_id"))?;
    let (dir, id) = buf::reserve_dir(&root, id)?;

    // Prefer CC's own persisted file when there is one: above its ~30 KB clamp the payload holds
    // only a prefix, while that file holds the command's complete output (probe P1). Copying it
    // here, inside the hook window, is what lets `full_ref` mean what it says — and it makes the
    // store self-contained, so nothing later depends on CC's undocumented retention behavior.
    let persisted_path = response
        .get("persistedOutputPath")
        .and_then(Value::as_str)
        .filter(|p| is_plausible_persisted_path(Path::new(p)));
    let persisted_output_size = response.get("persistedOutputSize").and_then(Value::as_u64);

    let (bytes, persisted_source, source_truncated_upstream) = match persisted_path {
        Some(path) => match read_capped(Path::new(path)) {
            Ok(bytes) => (bytes, PersistedSource::CcPersisted, false),
            // The field was there but the file was not readable. Fall back rather than fail: the
            // ratified fallback branch is precisely why depending on an undocumented field is
            // acceptable at all.
            Err(_) => (
                raw.as_bytes().to_vec(),
                PersistedSource::HookPayload,
                true,
            ),
        },
        // No persisted file means CC did not truncate: the payload IS the whole output.
        None => (
            raw.as_bytes().to_vec(),
            PersistedSource::HookPayload,
            false,
        ),
    };

    let (bytes, buffer_truncated) = apply_cap(bytes);
    let bytes_raw = bytes.len() as u64;

    let mut f = File::create(dir.join(buf::RAW_OUT))?;
    f.write_all(&bytes)?;
    // Content must be durable before the commit marker names it. Without this the marker can
    // reach disk first after a crash, leaving a "committed" buffer pointing at absent content.
    f.sync_all()?;

    Ok(PendingBuffer {
        dir,
        id,
        bytes_raw,
        persisted_source,
        persisted_output_size,
        source_truncated_upstream,
        buffer_truncated,
    })
}

/// Reserve a directory for a **meta-only** record — a failed command, which has no buffer file.
///
/// `PostToolUseFailure` is append-only, so there is no elided text to make recoverable and
/// nothing to store beyond the envelope itself. The directory therefore holds `meta.json` and
/// nothing else; readers recognize it by `error_summary` being present and `bytes_raw` being 0,
/// and must not go looking for a `raw.out` that was never meant to exist.
///
/// It still passes through `reserve_dir`, so a failure record can never overwrite a committed
/// buffer either.
pub fn reserve_meta_only(payload: &Value) -> io::Result<PendingBuffer> {
    let root = buf::root().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "no home directory for the store")
    })?;
    buf::ensure_root(&root)?;
    if over_soft_cap(&root) {
        return Err(io::Error::new(
            io::ErrorKind::QuotaExceeded,
            "buffer store soft cap reached; pruning did not keep the store below it",
        ));
    }
    let id = payload
        .get("tool_use_id")
        .and_then(Value::as_str)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "payload has no tool_use_id"))?;
    let (dir, id) = buf::reserve_dir(&root, id)?;
    Ok(PendingBuffer {
        dir,
        id,
        bytes_raw: 0,
        persisted_source: PersistedSource::HookPayload,
        persisted_output_size: None,
        source_truncated_upstream: false,
        buffer_truncated: false,
    })
}

/// Write `meta.json` — the commit marker — making the record visible to readers.
pub fn commit(pending: &PendingBuffer, envelope: &Envelope) -> io::Result<()> {
    buf::commit(&pending.dir, envelope)
}

/// Does this look like a path Claude Code would have written a persisted tool result to?
///
/// The value arrives in the payload and the hook then opens it, so it is an untrusted path used
/// for a read. Two cheap checks keep that honest:
///
/// - **absolute**, because a relative path would resolve against whatever cwd the hook inherited
///   and could name something entirely unrelated to the command that ran;
/// - **inside a `tool-results` directory**, which is CC's own layout for these files
///   (`<project>/<session-id>/tool-results/<name>`), observed in probe P1.
///
/// A path failing either check is not an error — the caller falls back to the bytes the hook was
/// handed, exactly as it does when the file is unreadable. That fallback is what makes depending
/// on an undocumented field acceptable, and it applies just as well to a field whose *value*
/// looks wrong as to one that is missing.
///
/// This is a plausibility check, not a security boundary: the payload comes from Claude Code, and
/// anything able to forge it already has more direct options than making `mfd` read a file.
fn is_plausible_persisted_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case("tool-results"))
}

/// Read a file, stopping one byte past the cap so the overflow is detectable without loading a
/// pathological file into memory.
fn read_capped(path: &Path) -> io::Result<Vec<u8>> {
    let f = File::open(path)?;
    let mut bytes = Vec::new();
    f.take(MAX_BUFFER_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Enforce the per-buffer cap, tail-truncating with a self-describing marker.
///
/// The head is kept rather than the tail: it holds the command's opening context, and a reader
/// who needs more has the marker telling them the buffer is capped rather than complete.
fn apply_cap(mut bytes: Vec<u8>) -> (Vec<u8>, bool) {
    if bytes.len() as u64 <= MAX_BUFFER_BYTES {
        return (bytes, false);
    }
    let keep = MAX_BUFFER_BYTES as usize - BUFFER_TRUNCATION_MARKER.len();
    // Do not split a UTF-8 code point. Walking back at most 3 bytes finds a boundary; buffers are
    // arbitrary bytes so this is best-effort, and a non-UTF-8 buffer is simply cut where it is.
    let mut cut = keep;
    while cut > 0 && (bytes[cut] & 0b1100_0000) == 0b1000_0000 {
        cut -= 1;
    }
    bytes.truncate(cut);
    bytes.extend_from_slice(BUFFER_TRUNCATION_MARKER.as_bytes());
    (bytes, true)
}

/// Cheap directory-count check that stops as soon as the answer is known, rather than walking a
/// store that may hold thousands of entries.
fn over_soft_cap(root: &Path) -> bool {
    match fs::read_dir(root) {
        Ok(entries) => entries.take(SOFT_CAP_BUFFERS + 1).count() > SOFT_CAP_BUFFERS,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn under_the_cap_is_untouched() {
        let bytes = vec![b'x'; 1024];
        let (out, truncated) = apply_cap(bytes.clone());
        assert_eq!(out, bytes);
        assert!(!truncated);
    }

    #[test]
    fn over_the_cap_is_tail_truncated_with_a_marker() {
        let bytes = vec![b'x'; (MAX_BUFFER_BYTES + 4096) as usize];
        let (out, truncated) = apply_cap(bytes);
        assert!(truncated);
        assert!(out.len() as u64 <= MAX_BUFFER_BYTES);
        let tail = String::from_utf8_lossy(&out[out.len() - BUFFER_TRUNCATION_MARKER.len()..]);
        assert_eq!(tail, BUFFER_TRUNCATION_MARKER);
    }

    /// The cap must not slice a multi-byte character in half and leave mojibake at the seam.
    #[test]
    fn the_cap_does_not_split_a_utf8_code_point() {
        // 3-byte code points, so a naive cut lands mid-character with high probability.
        let s = "\u{4e2d}".repeat(((MAX_BUFFER_BYTES / 3) + 4096) as usize);
        let (out, truncated) = apply_cap(s.into_bytes());
        assert!(truncated);
        let body = &out[..out.len() - BUFFER_TRUNCATION_MARKER.len()];
        assert!(
            std::str::from_utf8(body).is_ok(),
            "the cap split a code point"
        );
    }
}
