//! Task 1.7 acceptance, item 3: the global store quota and its pruning policy.
//!
//! Driven through the real binary over a real filesystem, like the rest of the store's tests. The
//! property that matters here is what is on disk after a sequence of hook fires, and a mocked
//! filesystem cannot state it.
//!
//! **Buffer ages come from directory mtime**, so the fixtures sleep between writes rather than
//! assuming creation order survives the filesystem's timestamp resolution. Windows can hand two
//! directories created in the same millisecond identical mtimes, which would make every
//! oldest-first assertion below a coin flip.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        let dir = std::env::temp_dir().join(format!(
            "mfd-1-7-prune-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&dir).expect("create temp home");
        Home(dir)
    }

    fn buf(&self) -> PathBuf {
        self.0.join("buf")
    }

    /// Ids of the committed buffers currently on disk, sorted for a stable assertion message.
    fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = fs::read_dir(self.buf())
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_dir())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        ids.sort();
        ids
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Tuning for one run: `(max_buffers, keep_recent)`.
struct Quota(&'static str, &'static str);

fn payload(session: &str, id: &str, stdout: &str) -> Value {
    json!({
        "session_id": session,
        "transcript_path": "t",
        "cwd": "C:\\repo",
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": "cargo build" },
        "tool_response": {
            "stdout": stdout, "stderr": "", "interrupted": false,
            "isImage": false, "noOutputExpected": false
        },
        "tool_use_id": id,
        "duration_ms": 1
    })
}

fn run_hook(home: &Home, quota: &Quota, payload: &Value) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mfd"))
        .args(["hook", "post"])
        .env("MANIFOLD_HOME", &home.0)
        .env("MANIFOLD_MAX_BUFFERS", quota.0)
        .env("MANIFOLD_KEEP_RECENT", quota.1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mfd");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(0), "the hook must always exit 0");
}

/// Write `n` buffers under `session`, ids `<prefix>_0…`, oldest first.
fn write_seq(home: &Home, quota: &Quota, session: &str, prefix: &str, n: usize) {
    for i in 0..n {
        run_hook(home, quota, &payload(session, &format!("{prefix}{i}"), "some output\n"));
        // Distinct mtimes. 30 ms clears the coarsest timestamp granularity these tests run on.
        std::thread::sleep(Duration::from_millis(30));
    }
}

// ---------------------------------------------------------------------------------------------
// the clause with teeth: the current session is never evicted
// ---------------------------------------------------------------------------------------------

/// Every buffer belongs to the session doing the pruning, so the quota must yield to it entirely.
///
/// This is the race the requirement exists to close: each of these ids was advertised to the model
/// in a pointer header during this same session, and the model may call `manifold_fetch_full` on
/// any of them at a later turn.
#[test]
fn no_buffer_from_the_current_session_is_ever_evicted() {
    let home = Home::new("samesession");
    // A count cap of 3 with no floor at all: nothing but the session rule can save these.
    let quota = Quota("3", "0");
    write_seq(&home, &quota, "sessalpha", "toolu_a", 6);

    let ids = home.ids();
    assert_eq!(
        ids.len(),
        6,
        "the quota evicted buffers belonging to the pruning session: {ids:?}"
    );
}

/// The discriminating control for the test above: identical store, identical ages, identical
/// quota — only the session differs. Without this pair, "nothing was evicted" is equally
/// consistent with a pruner that never runs.
#[test]
fn buffers_from_an_earlier_session_are_evicted_oldest_first() {
    let home = Home::new("othersession");
    let quota = Quota("3", "0");
    write_seq(&home, &quota, "sessold", "toolu_o", 5);
    // The pass that does the work: the current session protects only its own single buffer, so
    // the store has to come down from 6 to the cap of 3.
    run_hook(&home, &quota, &payload("sessnew", "toolu_new", "some output\n"));

    let ids = home.ids();
    assert_eq!(ids.len(), 3, "the store was not brought down to the cap: {ids:?}");
    // Oldest-first, not arbitrary: the three that went are the three earliest writes.
    for gone in ["toolu_o0", "toolu_o1", "toolu_o2"] {
        assert!(!ids.contains(&gone.to_string()), "{gone} should have been evicted: {ids:?}");
    }
    for kept in ["toolu_o3", "toolu_o4", "toolu_new"] {
        assert!(ids.contains(&kept.to_string()), "{kept} should have survived: {ids:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// the floor
// ---------------------------------------------------------------------------------------------

/// The floor outranks the count cap. A cap of 1 against a floor of 4 must leave 4, not 1.
///
/// The two are different kinds of instruction — the cap is a target, the floor is a refusal — and
/// a store that cannot reach its target must stop rather than empty itself.
#[test]
fn the_most_recent_floor_outranks_the_count_cap() {
    let home = Home::new("floor");
    let quota = Quota("1", "4");
    write_seq(&home, &quota, "sessold", "toolu_f", 5);
    run_hook(&home, &quota, &payload("sessnew", "toolu_last", "some output\n"));

    let ids = home.ids();
    assert_eq!(
        ids.len(),
        4,
        "expected the 4-buffer floor to hold against a cap of 1: {ids:?}"
    );
    assert!(ids.contains(&"toolu_last".to_string()), "the newest was evicted: {ids:?}");
}

// ---------------------------------------------------------------------------------------------
// the session index
// ---------------------------------------------------------------------------------------------

/// The index lives beside `buf/`, not inside it, so the frozen store layout gains no new file.
#[test]
fn the_session_index_sits_outside_the_frozen_buffer_layout() {
    let home = Home::new("indexlocation");
    let quota = Quota("500", "100");
    write_seq(&home, &quota, "sessindex", "toolu_i", 2);

    let index = home.0.join("sessions").join("sessindex");
    let listed = fs::read_to_string(&index).expect("session index should exist");
    assert_eq!(
        listed.lines().collect::<Vec<_>>(),
        vec!["toolu_i0", "toolu_i1"],
        "the index should name every committed buffer, in write order"
    );

    // And nothing was added inside a buffer directory.
    let entries: Vec<String> = fs::read_dir(home.buf().join("toolu_i0"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let mut entries = entries;
    entries.sort();
    assert_eq!(
        entries,
        vec!["meta.json", "raw.out"],
        "a buffer directory gained a file; the 1.3f store layout is frozen"
    );
}

/// A payload with no usable `session_id` must disable pruning rather than prune without knowing
/// what to protect.
///
/// Growing an unbounded store is recoverable — `store.rs`'s soft cap turns writes into passthrough
/// long before anything is lost. Evicting a buffer the model is about to fetch is not.
#[test]
fn an_unidentifiable_session_disables_pruning_rather_than_guessing() {
    let home = Home::new("nosession");
    let quota = Quota("2", "0");
    for i in 0..5 {
        let mut p = payload("ignored", &format!("toolu_n{i}"), "some output\n");
        // Not a safe id: the store refuses to use it as a path component, so it cannot key an
        // index, so the protected set is unknowable.
        p["session_id"] = json!("../escape");
        run_hook(&home, &quota, &p);
        std::thread::sleep(Duration::from_millis(30));
    }

    let ids = home.ids();
    assert_eq!(
        ids.len(),
        5,
        "pruning ran without a protected set — it must decline instead: {ids:?}"
    );
}
