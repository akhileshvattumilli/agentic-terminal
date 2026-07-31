//! Global store quota and pruning (task 1.7).
//!
//! The per-buffer 8 MiB floor shipped with the store in 1.3 (`protocol::buf::MAX_BUFFER_BYTES`).
//! This is the other half: a bound on the store as a whole, so a long-lived install does not
//! accumulate without limit.
//!
//! # The clause with teeth
//!
//! Oldest-first eviction behind a floor of the N most-recent buffers is the easy part. The hard
//! requirement is that **an id referenced in the current session is never removed**. A pointer
//! header advertises `manifold_fetch_full(id=…)`, and the model may call it at any later turn — so
//! a pruner that evicts a buffer the model is about to fetch converts Manifold's recovery
//! guarantee into a race, and the failure looks like "recovery is unreliable" rather than like a
//! pruning bug. The most-recent floor makes that unlikely; it does not make it impossible, because
//! a single session can write more buffers than any floor worth setting.
//!
//! So the set is tracked rather than approximated. Every committed write appends its id to
//! `$MANIFOLD_HOME/sessions/<session_id>`, and the pruner treats every id in the current session's
//! file as unevictable. `session_id` is on every hook payload (it is on all six committed
//! fixtures, success and failure alike).
//!
//! Deliberately **not** in the envelope: `Envelope` is frozen at 15 required + 3 optional fields
//! by task 1.3f, and adding one needs owner sign-off. The index also sits beside `buf/` rather
//! than inside it, so the frozen `<tool_use_id>/{raw.out, meta.json}` layout is untouched and no
//! reader has a new file to learn about.
//!
//! **If the current session cannot be identified, nothing is pruned.** A missing or unusable
//! `session_id` means the protected set is unknown, and evicting from an unknown-protection store
//! is the one outcome worse than not pruning: the store keeps growing until `store.rs`'s soft cap
//! turns writes into passthrough, which loses no data.
//!
//! # Why the trigger is two cheap integers
//!
//! `mfd` is spawned on every Bash tool call, so anything this module does unconditionally is paid
//! thousands of times a day. Summing the store's size means stat-ing every buffer — tens of
//! milliseconds on a store of a few hundred — which is not affordable per spawn.
//!
//! The full pass therefore runs only when one of two cheap checks trips:
//!
//! - a directory count that stops as soon as the answer is known ([`over_trigger_count`]), or
//! - the size of the buffer this invocation just wrote, which the caller already has.
//!
//! The second is what keeps the byte quota honest. Every byte in the store arrived through a write
//! this hook made, so a store can only approach the byte cap by writing buffers — and any write
//! large enough to matter trips the check on its own. A store of a hundred 8 MiB buffers cannot
//! sneak past a count trigger of five hundred, because each of those hundred writes triggered a
//! pass as it landed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use protocol::buf;

/// Directory count at which a full pass runs. Comfortably below `store::SOFT_CAP_BUFFERS` (2,000),
/// which turns writes into passthrough — pruning is meant to keep the store off that cliff, not to
/// meet it there.
const DEFAULT_MAX_BUFFERS: usize = 500;

/// Buffers never evicted, however old. The floor exists so that a store which is over quota for a
/// reason pruning cannot fix (one enormous recent buffer) does not empty itself trying.
const DEFAULT_KEEP_RECENT: usize = 100;

/// Total `raw.out` bytes the store may hold.
const DEFAULT_MAX_STORE_BYTES: u64 = 512 * 1024 * 1024;

/// A single write at or above this size triggers a pass on its own. Set at 1/512th of the default
/// byte quota, so reaching the quota through large buffers takes at least 512 triggering writes —
/// there is no path to the cap that does not run this repeatedly.
const LARGE_WRITE_BYTES: u64 = 1024 * 1024;

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// One buffer directory, as the pass needs to see it.
struct Entry {
    dir: PathBuf,
    id: String,
    mtime: std::time::SystemTime,
    bytes: u64,
}

/// Record `id` as belonging to `session_id`, so no later pass in this session can evict it.
///
/// Append-only and best-effort. A failure here costs protection for one id, which the most-recent
/// floor still covers in every ordinary case; surfacing it would turn a bookkeeping problem into a
/// hook failure on a path where Manifold has already done its job.
pub fn note_session_buffer(session_id: &str, id: &str) {
    let Some(dir) = sessions_dir() else { return };
    if !buf::is_safe_id(session_id) {
        return;
    }
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let index = dir.join(session_id);

    // The FIRST write is temp-file-plus-rename; later ones append.
    //
    // Without that, there is a window in which the file exists and is empty — between `create`
    // and the first `write` — and `prune_session_index` running concurrently in another session
    // would read it as naming nothing, conclude it protects nothing, and unlink it. The session
    // that was mid-write then has no protection for the rest of its life.
    //
    // Rename is atomic, so the file is never observable in the empty state: a concurrent reader
    // sees either no file (and `read_dir` does not list it, so it is not a deletion candidate) or
    // a file with at least one id in it. Same temp-then-rename discipline `protocol::buf::commit`
    // uses on `meta.json`, and for the same reason.
    //
    // Two narrower races remain, both bounded to a SINGLE session (nothing else can collide on
    // this filename) and both costing at most one buffer its explicit protection, which the
    // most-recent floor still covers. Stated rather than implied:
    //
    // - Two hook processes in one session appending at once. `O_APPEND` writes of one short line
    //   do not interleave in practice.
    // - Two processes creating the index at once. On Unix `rename` REPLACES, so the loser's line
    //   is dropped; on Windows it fails and the fallback below appends instead. Closing this
    //   properly means file locking, which is not a dependency worth taking to protect one id in
    //   a store that already has a 100-buffer floor.
    if index.exists() {
        append_id(&index, id);
        return;
    }
    // Unique temp name: two processes racing to create the same session's index must not write
    // through each other's temp file and rename a half-formed one into place.
    let tmp = dir.join(format!(".{session_id}.{}.tmp", std::process::id()));
    if fs::write(&tmp, format!("{id}\n")).is_ok() && fs::rename(&tmp, &index).is_err() {
        // Lost the create race (Windows; on Unix the rename would have succeeded by replacing).
        // Ours is redundant now, so append instead and leave theirs alone.
        let _ = fs::remove_file(&tmp);
        append_id(&index, id);
    }
}

fn append_id(index: &Path, id: &str) {
    let _ = fs::OpenOptions::new()
        .append(true)
        .open(index)
        .and_then(|mut f| {
            use std::io::Write;
            writeln!(f, "{id}")
        });
}

/// Bring the store within quota, if either cheap trigger says a pass is warranted.
///
/// `just_wrote` is the size of the buffer this invocation stored; pass 0 for a meta-only record.
/// Errors are swallowed: the buffer is already committed and the model already has its pointer, so
/// a housekeeping failure must not become a hook failure.
pub fn maybe_prune(session_id: &str, just_wrote: u64) {
    let Some(root) = buf::root() else { return };
    if !buf::is_safe_id(session_id) {
        // Protection set unknowable — see the module doc. Growing is safe; guessing is not.
        return;
    }
    let max_buffers = env_usize("MANIFOLD_MAX_BUFFERS", DEFAULT_MAX_BUFFERS);
    if just_wrote < LARGE_WRITE_BYTES && !over_trigger_count(&root, max_buffers) {
        return;
    }
    let _ = prune(&root, session_id, max_buffers);
}

/// Does the store hold at least `max_buffers` entries? Stops counting as soon as it knows.
fn over_trigger_count(root: &Path, max_buffers: usize) -> bool {
    match fs::read_dir(root) {
        Ok(entries) => entries.take(max_buffers).count() >= max_buffers,
        Err(_) => false,
    }
}

/// The full pass. Separated from [`maybe_prune`] so tests can drive it without reproducing the
/// trigger conditions, and so the trigger stays visibly cheap.
fn prune(root: &Path, session_id: &str, max_buffers: usize) -> io::Result<()> {
    // Deliberately NOT clamped against `max_buffers`. The floor is a refusal to delete, the count
    // cap is a target to reach, and where they conflict the refusal wins — a store that is over
    // quota for a reason pruning cannot fix must stop, not empty itself. Clamping the floor down
    // to the cap inverts that, and does so silently.
    let keep_recent = env_usize("MANIFOLD_KEEP_RECENT", DEFAULT_KEEP_RECENT);
    let max_bytes = env_u64("MANIFOLD_MAX_STORE_BYTES", DEFAULT_MAX_STORE_BYTES);
    let protected = session_ids(session_id);

    let mut entries = Vec::new();
    let mut total_bytes = 0u64;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let dir = entry.path();
        // Uncommitted directories are skipped, not evicted. A directory without a parseable
        // `meta.json` is most likely a concurrent write in flight — the normal state of a parallel
        // Bash call — and deleting one out from under its writer is the one thing a housekeeping
        // pass must never do. The cost is that genuine debris from a crashed write is never
        // collected; that is the right side to err on, and such a directory is reusable by
        // `buf::reserve_dir` anyway.
        if !buf::is_committed(&dir) {
            continue;
        }
        let Some(id) = dir.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        // A meta-only failure record has no `raw.out`; it costs a directory and an envelope, which
        // this accounting treats as zero. It is still evictable by count.
        let bytes = fs::metadata(dir.join(buf::RAW_OUT)).map(|m| m.len()).unwrap_or(0);
        total_bytes += bytes;
        entries.push(Entry { dir, id, mtime, bytes });
    }

    // Newest first, so the floor is the head of the list and eviction walks backwards from the tail.
    entries.sort_by_key(|e| std::cmp::Reverse(e.mtime));

    // Hysteresis: evict PAST the trigger point rather than to it.
    //
    // `over_trigger_count` fires at `>= max_buffers` and this loop used to stop at
    // `count <= max_buffers`, so a store parked at the cap ran a full pass — `read_dir`, a parse
    // of every `meta.json`, a `metadata()` per directory, a sort, and the index sweep — on every
    // single command, to evict exactly one directory. That is precisely the cost the trigger
    // exists to avoid (see "Why the trigger is two cheap integers" above). Aligning the two
    // boundaries would not have helped: the degeneration comes from the trigger and the target
    // being the same number, so `>` merely moves the parking point up by one.
    //
    // Stopping a tenth below the cap buys `max_buffers / 10` writes of headroom before the next
    // pass — one pass per fifty commands at the default cap of 500, instead of one per command.
    //
    // A tenth rather than a fixed margin because a fixed one silently rewrites small caps: integer
    // division leaves any cap below ten unchanged (`3 - 3/10 == 3`), so a deliberately tiny cap
    // still means exactly what it says, where a `- 1` form would quietly move it. What that buys
    // in honesty it gives up in coverage — see the third residual below.
    //
    // Both halves move together because the break is a conjunction — a low-water count against a
    // full-cap byte target would leave the store resting exactly at the byte cap. Note that this
    // does not cut pass *frequency* on the byte path the way it does on the count path: the byte
    // trigger keys on the size of the write just made, not on the store total, so a large write
    // runs a pass whatever the store holds. What it buys there is a resting state below both
    // caps, so the two halves cannot disagree about when the store is in quota.
    //
    // Three residuals, stated rather than hidden:
    //
    // - A cap of 1 through 9 gets NO hysteresis whatever: `max_buffers / 10` is zero there, so
    //   `low_water == max_buffers` and the store parks at the cap exactly as it did before this
    //   change. This is the direct price of the percentage form, and it is accepted rather than
    //   patched: a full pass over nine directories is microseconds, and a `max(1)` margin would
    //   reintroduce the silent rewriting of small caps the percentage form exists to avoid. The
    //   shipping default of 500 is more than fiftyfold above the top of the band (9).
    // - If `keep_recent >= low_water` the floor stops the pass above the mark, the store parks at
    //   the cap again, and the per-command pass returns. The defaults (100 against 450) are clear
    //   of it; `MANIFOLD_KEEP_RECENT=500` with `MANIFOLD_MAX_BUFFERS=500` reopens it. Detecting
    //   that needs "did the last pass evict anything" state this module does not keep, and the
    //   floor must not be clamped down to close it — see the refusal-versus-target note above.
    // - The trigger counts every entry `read_dir` yields, while this pass counts only *committed*
    //   directories. Uncommitted debris is deliberately never evicted, so more than
    //   `max_buffers / 10` stale directories eats the whole headroom. Closing that means deciding
    //   committedness inside the trigger, which is the per-`meta.json` parse the trigger exists to
    //   avoid.
    let low_water = max_buffers - max_buffers / 10;
    let low_bytes = max_bytes - max_bytes / 10;

    let mut count = entries.len();
    for entry in entries.iter().skip(keep_recent).rev() {
        if count <= low_water && total_bytes <= low_bytes {
            break;
        }
        if protected.iter().any(|p| p == &entry.id) {
            continue;
        }
        if fs::remove_dir_all(&entry.dir).is_ok() {
            count -= 1;
            total_bytes = total_bytes.saturating_sub(entry.bytes);
        }
    }

    prune_session_index(session_id);
    Ok(())
}

fn sessions_dir() -> Option<PathBuf> {
    // `buf::root()` is `$MANIFOLD_HOME/buf`; the index is its sibling, so the frozen store layout
    // gains no new file and no reader gains a new thing to skip.
    buf::root()?.parent().map(|p| p.join("sessions"))
}

/// Ids written during `session_id`, or empty if the index cannot be read.
///
/// An unreadable index yields an empty protected set, which would make the current session's
/// buffers evictable — but only those outside the most-recent floor, and only on a store already
/// over quota. Failing closed instead (refusing to prune) was considered and rejected: an index
/// that cannot be read is indistinguishable from a first-ever write in a fresh session, which is
/// the overwhelmingly common case and must not disable pruning forever.
fn session_ids(session_id: &str) -> Vec<String> {
    let Some(dir) = sessions_dir() else {
        return Vec::new();
    };
    match fs::read_to_string(dir.join(session_id)) {
        Ok(text) => text.lines().map(str::to_owned).collect(),
        Err(_) => Vec::new(),
    }
}

/// Drop index files for sessions that no longer protect anything.
///
/// Without this the index directory is the one part of the store that only ever grows. A file is
/// removed once none of the ids it names is still on disk: at that point it can protect nothing,
/// so keeping it buys nothing either. The current session's own file is never a candidate — it was
/// just appended to, and its buffer is still there.
///
/// **Call this only from the full pass.** Sweeping the index from a cheaper path is an obvious
/// optimization — this walk is the tail of an expensive pass and does not need to be — but
/// `a_write_into_the_headroom_a_pass_left_runs_no_pass_at_all`
/// (`crates/mfd/tests/prune_1_7.rs`) detects whether a pass ran *at all* by watching for this
/// sweep, and that is sound only while the pass is its sole caller. Adding a second caller breaks
/// that test for a reason unrelated to what it covers, and the natural repair — relaxing the
/// assertion — would delete the suite's only coverage of how OFTEN a pass runs, which is the hole
/// that let the store degenerate into a full pass per command through seven green tests.
fn prune_session_index(current: &str) {
    let (Some(dir), Some(root)) = (sessions_dir(), buf::root()) else {
        return;
    };
    let Ok(files) = fs::read_dir(&dir) else { return };
    for file in files.flatten() {
        let path = file.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name == current {
            continue;
        }
        // A `.<session>.<pid>.tmp` belongs to another process mid-write, between its `fs::write`
        // and its `fs::rename`. Deleting one would make that session's index vanish at the moment
        // it was being created — the very race the atomic first write exists to close, reopened
        // from the other side. Session ids are `is_safe_id`, so they never start with a dot.
        if name.starts_with('.') {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        // An EMPTY index is never a collectable one. The writer's temp-file-plus-rename means a
        // well-formed index is never observable empty — but that is a claim about the writer, and
        // this is the reader that would act on being wrong about it. Deleting a zero-byte index
        // costs a live session its protection; keeping one costs a few bytes until the session
        // that owns it writes a line. The race is closed from both ends because only this end can
        // be tested: the writer's window is microseconds wide and not deterministically
        // observable, while this branch is a plain condition.
        if text.trim().is_empty() {
            continue;
        }
        if !text.lines().any(|id| buf::dir_for(&root, id).exists()) {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard, OnceLock};

    /// `MANIFOLD_HOME` and the tuning variables are process-global, and Rust runs a crate's tests
    /// on parallel threads. Without this, two of these racing would produce exactly the kind of
    /// intermittent failure nobody trusts.
    fn env_lock() -> MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// `prune` is driven directly here rather than through `maybe_prune`: these are assertions
    /// about the policy, and reproducing the trigger conditions would only test the trigger twice.
    /// `crates/mfd/tests/prune_1_7.rs` covers the trigger and the end-to-end path.
    fn entry(root: &Path, id: &str, bytes: usize) {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(buf::RAW_OUT), vec![b'x'; bytes]).unwrap();
        fs::write(
            dir.join(buf::META),
            serde_json::to_vec(&protocol::Envelope {
                v: protocol::envelope::ENVELOPE_VERSION,
                id: id.to_string(),
                cmd: "cargo build".into(),
                cwd: "/tmp".into(),
                exit: Some(0),
                exit_source: protocol::envelope::ExitSource::Observed,
                duration_ms: None,
                bytes_raw: bytes as u64,
                bytes_shaped: 0,
                truncated: false,
                shaped_output: String::new(),
                full_ref: protocol::Envelope::full_ref_for(id),
                persisted_source: protocol::PersistedSource::HookPayload,
                persisted_output_size: None,
                source_truncated_upstream: false,
                buffer_truncated: false,
                error_summary: None,
                decline_reason: None,
                is_interrupt: None,
            })
            .unwrap(),
        )
        .unwrap();
    }

    fn bump() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::SeqCst)
    }

    fn home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mfd-prune-{tag}-{}-{}",
            std::process::id(),
            bump()
        ));
        fs::create_dir_all(dir.join("buf")).unwrap();
        dir
    }

    #[test]
    fn the_floor_is_never_breached() {
        let _lock = env_lock();
        let h = home("floor");
        let root = h.join("buf");
        for i in 0..10 {
            entry(&root, &format!("toolu_{i:02}"), 10);
        }
        std::env::set_var("MANIFOLD_HOME", &h);
        std::env::set_var("MANIFOLD_KEEP_RECENT", "8");
        // A quota of zero: without the floor this would empty the store.
        std::env::set_var("MANIFOLD_MAX_STORE_BYTES", "0");
        prune(&root, "sess", 0).unwrap();
        std::env::remove_var("MANIFOLD_KEEP_RECENT");
        std::env::remove_var("MANIFOLD_MAX_STORE_BYTES");
        std::env::remove_var("MANIFOLD_HOME");

        let left = fs::read_dir(&root).unwrap().count();
        assert_eq!(left, 8, "the {left}-entry store breached an 8-buffer floor");
        fs::remove_dir_all(&h).ok();
    }

    #[test]
    fn an_uncommitted_directory_is_skipped_not_evicted() {
        let _lock = env_lock();
        let h = home("uncommitted");
        let root = h.join("buf");
        for i in 0..5 {
            entry(&root, &format!("toolu_{i:02}"), 10);
        }
        // A write in flight: content present, no commit marker.
        let flight = root.join("toolu_inflight");
        fs::create_dir_all(&flight).unwrap();
        fs::write(flight.join(buf::RAW_OUT), b"half").unwrap();

        std::env::set_var("MANIFOLD_HOME", &h);
        std::env::set_var("MANIFOLD_KEEP_RECENT", "0");
        prune(&root, "sess", 0).unwrap();
        std::env::remove_var("MANIFOLD_KEEP_RECENT");
        std::env::remove_var("MANIFOLD_HOME");

        // Control first: survival proves nothing unless this pass actually evicted. A quota of
        // zero with no floor takes every COMMITTED directory, so anything left besides the
        // in-flight one means the pass declined to run and the assertion below is vacuous.
        let left: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert_eq!(
            left,
            vec!["toolu_inflight".to_string()],
            "the pass did not evict the committed buffers, so the survival asserted below is \
             equally consistent with a pruner that never ran: {left:?}"
        );
        assert!(flight.is_dir(), "a concurrent write in flight was deleted");
        fs::remove_dir_all(&h).ok();
    }
}
