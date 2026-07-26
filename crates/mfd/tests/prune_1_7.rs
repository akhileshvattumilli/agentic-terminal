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

impl Quota {
    /// The count cap as a number.
    ///
    /// Assertions about where a pass leaves the store **must** derive their bound from this rather
    /// than repeat the literal. A quota edit that is not mirrored in the assertion deletes the
    /// coverage without failing: dropping the cap to 9 leaves a hardcoded `< 10` satisfied by a
    /// store sitting exactly at its cap, which is the very state these tests exist to reject.
    fn max_buffers(&self) -> usize {
        self.0.parse().expect("the count cap must be a number")
    }

    /// The most-recent floor as a number. Same rule as [`Quota::max_buffers`]: an assertion about
    /// where the floor stops a pass derives its bound from here rather than repeating the literal.
    fn keep_recent(&self) -> usize {
        self.1.parse().expect("the floor must be a number")
    }
}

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
    run_hook_with(home, quota, None, payload)
}

/// `run_hook`, optionally with a byte quota. Only the byte-path test sets one; everything else
/// runs on the 512 MiB default, where bytes never bind and the count cap is the whole story.
fn run_hook_with(home: &Home, quota: &Quota, max_store_bytes: Option<&str>, payload: &Value) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mfd"));
    cmd.args(["hook", "post"])
        .env("MANIFOLD_HOME", &home.0)
        .env("MANIFOLD_MAX_BUFFERS", quota.0)
        .env("MANIFOLD_KEEP_RECENT", quota.1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(bytes) = max_store_bytes {
        cmd.env("MANIFOLD_MAX_STORE_BYTES", bytes);
    }
    let mut child = cmd.spawn().expect("spawn mfd");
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

    let (floor, cap) = (quota.keep_recent(), quota.max_buffers());
    // The premise, asserted rather than assumed. Unless the cap is BELOW the floor, the cap alone
    // produces the same store and the floor is never consulted — the assertion below then passes
    // without exercising the thing it names. Measured, not hypothetical: `Quota("4", "4")` leaves
    // exactly 4 buffers by the cap alone.
    //
    // Deliberately the strict form. The exact condition is `cap - cap / 10 < floor`, but writing
    // that couples this test to the hysteresis formula, which is not what it covers; `cap < floor`
    // implies it and stays true if the formula changes.
    assert!(
        cap < floor,
        "a cap of {cap} against a floor of {floor} does not exercise the floor: the cap alone \
         would leave {cap}, so the assertion below would pass with the floor doing nothing"
    );
    let ids = home.ids();
    assert_eq!(
        ids.len(),
        floor,
        "expected the {floor}-buffer floor to hold against a cap of {cap}: {ids:?}"
    );
    assert!(ids.contains(&"toolu_last".to_string()), "the newest was evicted: {ids:?}");
}

// ---------------------------------------------------------------------------------------------
// hysteresis: a pass has to leave headroom, or the trigger re-arms on the very next write
// ---------------------------------------------------------------------------------------------

/// A pass must leave the store **strictly below** the cap.
///
/// The trigger fires at `>= max_buffers`, so a pass that stops the moment the store is back *at*
/// the cap re-arms it for the next command: every subsequent write pays a full pass — `read_dir`,
/// a parse of every `meta.json`, a `metadata()` per directory, a sort and the index sweep — to
/// evict exactly one directory. Resting below the cap is the property that makes the next write
/// cheap, so it is the property asserted here.
///
/// A cap of at least 10 is needed to observe it at all: the low-water mark is a tenth below the
/// cap, and integer division leaves anything smaller unchanged.
#[test]
fn a_prune_pass_leaves_the_store_below_the_cap() {
    let home = Home::new("hysteresis");
    // Cap 10 → low-water 9. A floor of 2 against a store of 13 keeps the floor well clear of the
    // mark, so it cannot be what stops the pass.
    let quota = Quota("10", "2");
    write_seq(&home, &quota, "sessold", "toolu_y", 12);
    // An earlier session wrote all 12, so the pass that this write triggers is free to evict.
    run_hook(&home, &quota, &payload("sessnew", "toolu_ylast", "some output\n"));

    let cap = quota.max_buffers();
    let ids = home.ids();
    assert!(
        ids.len() < cap,
        "the pass left the store at the cap ({} against {cap}), so the next write re-triggers a \
         full pass: {ids:?}",
        ids.len()
    );
}

/// The pass rate itself: a write landing in the headroom a pass just left must run **no pass**.
///
/// This is the trigger-to-target relationship, which nothing else covers — the seven tests around
/// it assert what a pass *does*, never when one *happens*, which is how a store that ran a full
/// pass on every single command stayed green.
///
/// Nothing counts passes (`MFD_HOOK_LOG` records only that the hook fired), so a pass is detected
/// by a side effect only it produces: `prune_session_index` runs at the end of a full pass and
/// **nowhere else** (`prune.rs`, sole call site), and it deletes an index naming only buffers that
/// are no longer on disk. The survival of such a file is therefore evidence that no pass ran —
/// which is a conclusion drawn from an absence, and worth nothing on its own. So the detector is
/// proved first, on the write that *must* run a pass, with an identical file; only then does the
/// second file's survival mean anything.
#[test]
fn a_write_into_the_headroom_a_pass_left_runs_no_pass_at_all() {
    let home = Home::new("nopass");
    // Cap 20 → low-water 18: two writes of headroom. A cap of 10 leaves one, and since the
    // trigger fires at `>=` the very next write would consume it and prove nothing.
    let quota = Quota("20", "2");
    write_seq(&home, &quota, "sessold", "toolu_z", 21);
    let sessions = home.0.join("sessions");
    // A session whose every buffer is long gone: it protects nothing, so a pass collects it.
    let dead = "toolu_longgone\n";

    // Control. This write takes the store to 22, over the cap, so a pass MUST run here.
    fs::write(sessions.join("sessdead_control"), dead).unwrap();
    run_hook(&home, &quota, &payload("sessnew", "toolu_za", "some output\n"));
    assert!(
        !sessions.join("sessdead_control").exists(),
        "the detector is dead: a pass ran on this write and did not collect an index protecting \
         nothing, so the survival asserted below would prove nothing"
    );
    let cap = quota.max_buffers();
    let after_pass = home.ids().len();
    assert!(
        after_pass < cap,
        "the pass left no headroom ({after_pass} against a cap of {cap}), so the write below is \
         not the case this test exists to exercise"
    );

    // The measurement. One more write, still inside that headroom, must not run a pass at all.
    fs::write(sessions.join("sessdead_probe"), dead).unwrap();
    run_hook(&home, &quota, &payload("sessnew", "toolu_zb", "some output\n"));
    assert!(
        sessions.join("sessdead_probe").is_file(),
        "a full pass ran on a write that fitted inside the headroom the previous pass left (the \
         store held {after_pass} against a cap of {cap})"
    );
}

/// The byte half of the low-water mark, which neither test above can reach.
///
/// The two targets are a conjunction, so a low-water count against a full-cap byte target still
/// leaves the store resting exactly at the byte cap whenever bytes are the binding constraint.
/// The count tests run on the 512 MiB default, where they never are.
///
/// The band is narrow by construction: with a count cap of 10 the count target alone stops at 9
/// buffers, so the byte cap is set to exactly nine buffers' worth. A conjunction whose byte side
/// is the raw cap is satisfied there and stops; one with a low-water byte side is not, and evicts
/// one more. The unit is measured off the disk rather than assumed, so the band does not depend
/// on how many bytes a payload happens to store.
#[test]
fn a_pass_leaves_byte_headroom_as_well_as_count_headroom() {
    let home = Home::new("bytewater");
    let quota = Quota("10", "2");
    write_seq(&home, &quota, "sessold", "toolu_b", 12);

    // Every buffer here holds the same stdout, so one file's length is the unit.
    let unit = fs::metadata(home.buf().join("toolu_b0").join("raw.out")).unwrap().len();
    // Exactly what the count target alone would leave, derived rather than written as `9 * unit`
    // so that a quota edit moves the band with it instead of quietly mis-aiming it.
    let count_low_water = quota.max_buffers() - quota.max_buffers() / 10;
    let cap = count_low_water as u64 * unit;

    run_hook_with(
        &home,
        &quota,
        Some(&cap.to_string()),
        &payload("sessnew", "toolu_blast", "some output\n"),
    );

    let total: u64 = home
        .ids()
        .iter()
        .map(|id| {
            fs::metadata(home.buf().join(id).join("raw.out")).map(|m| m.len()).unwrap_or(0)
        })
        .sum();
    let low_water = cap - cap / 10;
    // The premise. `count_low_water` above is a COPY of the pass's formula, not a call to it, so it
    // follows a quota edit but not a formula edit — and if the count target starts binding first,
    // the pass stops for a reason that has nothing to do with bytes and the assertion below holds
    // for free. Measured: halving the count target to `max_buffers / 2` leaves 5 buffers at 60 B,
    // which satisfies a 98-byte mark with the byte side of the conjunction completely broken.
    //
    // One more buffer's worth above the mark is what "bytes stopped this pass" looks like: the loop
    // evicts until the total fits, so the state it stops in is the first one that does.
    assert!(
        total + unit > low_water,
        "the pass stopped at {total} bytes with a whole {unit}-byte buffer still to spare under \
         the {low_water}-byte mark, so bytes are not what stopped it and the assertion below \
         cannot tell a working byte target from a broken one"
    );
    assert!(
        total <= low_water,
        "the pass left {total} bytes against a {cap}-byte cap and a {low_water}-byte mark: the \
         byte target has no headroom, so the store rests at the byte cap exactly as it used to \
         rest at the count cap"
    );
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

/// The index is complete after every write and the atomic write leaves no temp file behind.
///
/// **This does not cover the atomicity itself, and says so rather than implying otherwise.** A
/// `create`-then-`write` implementation produces exactly the same residue — a complete index and
/// no debris — so this test stays green against it. Verified by substituting one and watching it
/// pass. The writer's empty-file window is microseconds wide and not deterministically observable
/// without instrumentation this repo does not have, which is why the same race is also closed
/// from the reader's end (see the test below), where it *is* a plain condition that can be
/// tested.
#[test]
fn the_session_index_is_written_atomically_and_leaves_no_temp_file() {
    let home = Home::new("atomicindex");
    let quota = Quota("500", "100");
    write_seq(&home, &quota, "sessatomic", "toolu_at", 3);

    let sessions = home.0.join("sessions");
    let index = sessions.join("sessatomic");
    assert_eq!(
        fs::read_to_string(&index).expect("index").lines().collect::<Vec<_>>(),
        vec!["toolu_at0", "toolu_at1", "toolu_at2"],
        "the index is incomplete"
    );

    let strays: Vec<String> = fs::read_dir(&sessions)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with('.') || n.ends_with(".tmp"))
        .collect();
    assert!(strays.is_empty(), "the atomic write left debris: {strays:?}");
}

/// The other side of the same race: the index sweeper must not delete another process's in-flight
/// temp file.
///
/// A `.<session>.<pid>.tmp` exists only between a `fs::write` and its `fs::rename`. Removing one
/// makes that session's index vanish exactly as it is being created — the race the atomic write
/// closes, reopened from the reader's end.
#[test]
fn the_index_sweeper_removes_a_dead_session_but_not_an_in_flight_temp_file() {
    let home = Home::new("sweeper");
    // Small cap so a full pass — and therefore the index sweep — actually runs.
    let quota = Quota("2", "0");
    let sessions = home.0.join("sessions");
    fs::create_dir_all(&sessions).unwrap();

    // A dead session: its index names buffers that are not on disk, so it protects nothing.
    fs::write(sessions.join("sessdead"), "toolu_longgone\ntoolu_alsogone\n").unwrap();
    // Another process, mid-write, in the two states that window can be observed in.
    let in_flight = sessions.join(".sessbusy.4242.tmp");
    fs::write(&in_flight, "toolu_beingwritten\n").unwrap();
    // A zero-byte index. This is the reader half of the atomicity race: an index that names
    // nothing YET is indistinguishable from one that will never name anything, and the safe
    // reading is that a session is mid-write. Deleting it costs a live session its protection.
    let empty = sessions.join("sessjuststarted");
    fs::write(&empty, "").unwrap();

    write_seq(&home, &quota, "sesslive", "toolu_s", 3);

    assert!(
        !sessions.join("sessdead").exists(),
        "the sweeper did not collect an index protecting nothing — so the assertions below that \
         things SURVIVED prove nothing, since the sweeper may simply not have run"
    );
    assert!(
        in_flight.is_file(),
        "the sweeper deleted another process's in-flight temp file"
    );
    assert!(
        empty.is_file(),
        "the sweeper deleted an empty index — a session that had just started would lose its \
         protection for the rest of its life"
    );
    assert!(sessions.join("sesslive").is_file(), "the live index was collected");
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
