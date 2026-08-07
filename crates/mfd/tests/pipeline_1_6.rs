//! Task 1.6 acceptance: the composed pipeline as the hook actually runs it.
//!
//! `crates/shape`'s own tests prove the pipeline respects `max_shaped_bytes`. They cannot prove
//! what the model receives, because two things happen to the shaped text after `shape()` returns
//! and both are `mfd`'s: the pointer header is prepended, and redaction rewrites the body. These
//! tests drive the real binary end to end and measure the finished `stdout` string.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

/// A disposable `MANIFOLD_HOME` for one test.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        let dir = std::env::temp_dir().join(format!(
            "mfd-1-6-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&dir).expect("create temp home");
        Home(dir)
    }
    fn only_envelope(&self) -> Value {
        let mut dirs: Vec<PathBuf> = fs::read_dir(self.0.join("buf"))
            .expect("buf dir exists")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        assert_eq!(dirs.len(), 1, "expected exactly one buffer, got {dirs:?}");
        let dir = dirs.pop().unwrap();
        serde_json::from_str(&fs::read_to_string(dir.join("meta.json")).expect("meta.json"))
            .expect("meta.json parses")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn payload(id: &str, command: &str, stdout: &str) -> Value {
    json!({
        "session_id": "s",
        "transcript_path": "t",
        "cwd": "C:\\repo",
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "tool_response": {
            "stdout": stdout,
            "stderr": "",
            "interrupted": false,
            "isImage": false,
            "noOutputExpected": false
        },
        "tool_use_id": id,
        "duration_ms": 1234
    })
}

fn run_hook(home: &Home, payload: &Value) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mfd"))
        .args(["hook", "post"])
        .env("MANIFOLD_HOME", &home.0)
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
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The replacement `stdout` the hook produced, or `None` for passthrough.
fn replacement(out: &str) -> Option<String> {
    if out.is_empty() {
        return None;
    }
    let v: Value = serde_json::from_str(out).expect("hook output parses");
    Some(
        v["hookSpecificOutput"]["updatedToolOutput"]["stdout"]
            .as_str()
            .expect("stdout is a string")
            .to_string(),
    )
}

/// The default `max_shaped_bytes` every shipped profile carries. Duplicated as a literal on
/// purpose: a test that read the constant back out of `shape` would agree with a wrong value.
const BUDGET: usize = 2048;

/// Output no compression stage can collapse — see `noisy_lines` in `crates/shape/src/lib.rs` for
/// why the obvious `format!("line {i}")` fixture is a trap (it is one monotonic run, so it shrinks
/// to a couple of hundred bytes on its own and never contests the budget).
fn noisy_output(n: usize, width: usize) -> String {
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut s = String::with_capacity(n * (width + 1));
    for _ in 0..n {
        for _ in 0..width {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            s.push((b'a' + ((state >> 33) % 26) as u8) as char);
        }
        s.push('\n');
    }
    s
}

// ---------------------------------------------------------------------------------------------
// the budget, measured on what the model receives
// ---------------------------------------------------------------------------------------------

/// The header spends part of the same budget the body does, so the sum is what has to fit.
///
/// Run in both bands: below Claude Code's persistence floor the budget is the profile's ordinary
/// one, and at or above it the effective budget is CC's ~2 KB preview because CC re-cuts anyway.
#[test]
fn the_whole_reply_fits_the_budget_in_both_bands() {
    for (tag, lines) in [("below-floor", 300), ("above-floor", 1000)] {
        let home = Home::new(tag);
        let raw = noisy_output(lines, 60);
        let out = run_hook(&home, &payload("toolu_budget", "cat big.log", &raw));
        let reply = replacement(&out).expect("an oversized payload must be shaped");
        assert!(
            reply.len() <= BUDGET,
            "{tag}: the model receives {} B against a {BUDGET} B budget (header is {} B of it)",
            reply.len(),
            reply.lines().next().unwrap_or_default().len() + 1
        );
        assert!(
            reply.starts_with("[manifold:toolu_budget] shaped "),
            "{tag}: the pointer header must come first"
        );
    }
}

/// `bytes_shaped` must be the size of the thing the model got, header included.
///
/// The gap this closes is measured: `probes/results/e2e-1-3-live-validation.json` recorded
/// `bytes_shaped = 9,642` for a payload whose model-visible form was about 2 KB.
#[test]
fn bytes_shaped_is_exactly_what_the_model_receives() {
    let home = Home::new("bytes");
    let raw = noisy_output(600, 60);
    let out = run_hook(&home, &payload("toolu_bytes", "cat big.log", &raw));
    let reply = replacement(&out).expect("shaped");

    let env = home.only_envelope();
    assert_eq!(
        env["bytes_shaped"].as_u64().unwrap(),
        reply.len() as u64,
        "bytes_shaped must measure the finished reply, not one of its parts"
    );
    assert_eq!(
        env["shaped_output"].as_str().unwrap().len(),
        reply.len(),
        "shaped_output and bytes_shaped must describe the same string"
    );
    assert!(env["bytes_shaped"].as_u64().unwrap() <= BUDGET as u64);
}

/// The header reports the size of the whole reply, itself included — a self-referential number
/// that `frame()` solves for. If the solver ever failed to converge the printed figure would be
/// off by a digit's worth of width, so it is asserted exactly rather than approximately.
#[test]
fn the_header_states_the_true_reply_size() {
    // A spread of sizes, because the fixed point is only interesting where a digit boundary can be
    // crossed by adding the header's own length.
    for (i, lines) in [250usize, 400, 600, 1500].into_iter().enumerate() {
        let home = Home::new(&format!("hdr{i}"));
        let raw = noisy_output(lines, 60);
        let out = run_hook(&home, &payload("toolu_hdr", "cat big.log", &raw));
        let reply = replacement(&out).expect("shaped");

        let header = reply.lines().next().unwrap();
        let stated: usize = header
            .split('\u{2192}')
            .nth(1)
            .and_then(|s| s.split(" B").next())
            .map(|s| s.replace(',', ""))
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("no shaped size in header: {header}"));
        assert_eq!(
            stated,
            reply.len(),
            "{lines} lines: the header claims {stated} B but the reply is {} B",
            reply.len()
        );
    }
}

/// Redaction runs after shaping and can GROW the body — `[manifold:redacted]` is 19 bytes and the
/// match it replaces may be shorter. The reply still has to fit.
///
/// Three things had to line up, and two obvious fixtures got each of them wrong.
///
/// 1. **The secret must be shorter than the placeholder.** An `AKIA…` AWS key is 20 characters and
///    a GitHub PAT is 40, so both *shrink* to the 19-byte `[manifold:redacted]` and leave the
///    growth path untested. `apikey:xxxxxxxx` is 15 characters — the shortest form the generic
///    assignment pattern accepts — so every match grows the body by 4 bytes.
/// 2. **The secrets must survive the compression stages.** A numbered suffix (`apikey:abcdef07`)
///    is a monotonic run, so `monotonic` collapses 900 of them to a couple of dozen lines and the
///    body never gets near the budget. The suffix is random letters for that reason.
/// 3. **The body must actually fill the budget.** Growth only matters when the shaped body is
///    already close to the cap; ~120 secrets inside a 2 KB budget grow it by ~480 bytes, a quarter
///    of the budget, arriving after the cap has already been enforced.
///
/// The first two versions of this test passed with the re-shape deleted.
#[test]
fn redaction_growth_cannot_push_the_reply_past_the_budget() {
    let home = Home::new("growth");
    let mut state: u64 = 0xDEAD_BEEF_1234_5678;
    let mut raw = String::new();
    for _ in 0..2000 {
        raw.push_str("apikey:");
        for _ in 0..8 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            raw.push((b'a' + ((state >> 33) % 26) as u8) as char);
        }
        raw.push('\n');
    }

    let out = run_hook(&home, &payload("toolu_growth", "cat big.log", &raw));
    let reply = replacement(&out).expect("shaped");
    // Guard the guard: if redaction did not fire, this test is measuring nothing.
    assert!(
        reply.matches("[manifold:redacted]").count() > 20,
        "the fixture did not produce enough redactions to grow the body:\n{reply}"
    );
    assert!(
        reply.len() <= BUDGET,
        "redaction growth escaped the budget: {} B against {BUDGET} B",
        reply.len()
    );
    assert_eq!(
        home.only_envelope()["bytes_shaped"].as_u64().unwrap(),
        reply.len() as u64
    );
}

// ---------------------------------------------------------------------------------------------
// the profile actually routes through
// ---------------------------------------------------------------------------------------------

/// Task 1.5 exists to make the thresholds depend on the command. A hook that ignored
/// `tool_input.command` would shape both of these identically.
///
/// 300 lines sits between `vcs-log`'s 120-line threshold and `test-runner-failure`'s 400-line one,
/// so the same bytes must be shaped under one command and passed through under the other.
#[test]
fn the_command_selects_the_profile() {
    let raw = noisy_output(300, 20);

    let vcs = Home::new("vcs");
    let shaped = replacement(&run_hook(&vcs, &payload("toolu_vcs", "git log -p", &raw)));
    assert!(
        shaped.is_some(),
        "git log at 300 lines is over vcs-log's 120-line threshold and must be shaped"
    );

    let test = Home::new("trf");
    let passed = replacement(&run_hook(
        &test,
        &payload("toolu_trf", "cargo test --all", &raw),
    ));
    assert!(
        passed.is_none(),
        "cargo test at 300 lines is under test-runner-failure's 400-line threshold and must pass \
         through untouched; got: {passed:?}"
    );
    // Empty stdout is ALSO what fail-open produces, so "no replacement" on its own does not prove
    // the hook reached a passthrough decision — it is equally consistent with the hook erroring
    // before it ever read the command. The committed envelope is the independent evidence that it
    // ran the whole way: `only_envelope` panics unless exactly one buffer was committed, and
    // `bytes_raw` proves it saw this payload.
    let env = test.only_envelope();
    assert_eq!(env["truncated"], false);
    assert_eq!(
        env["bytes_raw"].as_u64().unwrap(),
        raw.len() as u64,
        "the hook did not process this payload; the empty stdout was fail-open, not passthrough"
    );
}

/// An unrecognized command gets `Generic`, which is the most conservative profile and not the most
/// aggressive one. Deny-by-default has to survive the trip through the orchestrator.
#[test]
fn an_unrecognized_command_still_shapes_under_generic() {
    let home = Home::new("generic");
    let raw = noisy_output(300, 60); // over Generic's 16 KiB byte threshold
    let reply = replacement(&run_hook(
        &home,
        &payload("toolu_gen", "./some-unknown-tool --wat", &raw),
    ))
    .expect("Generic still shapes an oversized payload");
    assert!(reply.len() <= BUDGET);
}

// ---------------------------------------------------------------------------------------------
// passthrough, which is what makes the kill-switch trustworthy
// ---------------------------------------------------------------------------------------------

/// Below the threshold the hook must emit nothing at all: no header, no replacement, no claim.
#[test]
fn small_output_is_silent_passthrough() {
    let home = Home::new("small");
    let raw = noisy_output(20, 40);
    let out = run_hook(&home, &payload("toolu_small", "cat small.log", &raw));
    assert!(out.is_empty(), "small output must pass through silently: {out}");

    let env = home.only_envelope();
    assert_eq!(env["truncated"], false);
    assert_eq!(
        env["bytes_shaped"].as_u64().unwrap(),
        env["bytes_raw"].as_u64().unwrap(),
        "on passthrough the model keeps the original, so no reduction may be claimed"
    );
}

// ---------------------------------------------------------------------------------------------
// the reply may never be larger than what it replaces
// ---------------------------------------------------------------------------------------------

/// One 25 KB line of JSON. `truncate`'s `MIN_LINES = 3` cannot cut it, and no other stage shrinks
/// a single line — so whatever else happens, this payload has nothing to gain from shaping.
fn one_enormous_json_line() -> String {
    let body: Vec<String> = (0..700)
        .map(|i| format!("{{\"id\":{i},\"v\":\"xxxxxxxxxxxxxxxxxxxx\"}}"))
        .collect();
    format!("{{\"data\":[{}]}}\n", body.join(","))
}

/// The regression the review caught, pinned as the pair that makes it visible.
///
/// Adding ONE colour-coded line flips this payload from silent passthrough into a replacement
/// *larger than its input*: `ansi::strip` removes the SGR bytes, so `truncated` goes true — it
/// means "some byte changed", not "the output got smaller" — and `post.rs` gated the whole
/// replacement on that flag. `truncate` then refuses (`MIN_LINES`), both retries return identical
/// bytes and are rejected as "not smaller", and the ~95 B pointer header is added on top.
/// Measured before the fix: 26,535 B in, **26,637 B out**, header reading
/// `shaped 26,535→26,637 B`.
///
/// The control half is what makes this a test rather than an anecdote. Without it, "passthrough"
/// proves nothing — the payload might never have been eligible.
#[test]
fn one_ansi_code_cannot_flip_a_huge_single_line_into_a_larger_reply() {
    let plain = one_enormous_json_line();
    let coloured = format!("{plain}\u{1b}[33mwarning: rate limit near\u{1b}[0m\n");

    // Control: without the escape this is passthrough, and always was.
    let control = Home::new("sgrctl");
    assert!(
        replacement(&run_hook(
            &control,
            &payload("toolu_sgrctl", "curl -s api | jq -c .", &plain)
        ))
        .is_none(),
        "control: the un-coloured payload must be passthrough, or this test proves nothing"
    );
    // ...and the hook genuinely ran, rather than failing open before it decided anything.
    assert_eq!(
        control.only_envelope()["bytes_raw"].as_u64().unwrap(),
        plain.len() as u64
    );

    let home = Home::new("sgrflip");
    let out = run_hook(&home, &payload("toolu_sgr", "curl -s api | jq -c .", &coloured));
    if let Some(reply) = replacement(&out) {
        assert!(
            reply.len() < coloured.len(),
            "the replacement is {} B against a {} B input — Manifold made the model read MORE",
            reply.len(),
            coloured.len()
        );
        assert!(
            reply.len() <= BUDGET,
            "the replacement is {} B, over the {BUDGET} B budget",
            reply.len()
        );
    }
    // Whether it shapes or passes through, the envelope must not claim a reduction that did not
    // happen.
    let env = home.only_envelope();
    assert!(
        env["bytes_shaped"].as_u64().unwrap() <= env["bytes_raw"].as_u64().unwrap(),
        "envelope claims {} B shaped from {} B raw — that is growth reported as shaping",
        env["bytes_shaped"],
        env["bytes_raw"]
    );
}

/// `post.rs` has TWO refusals — reply-not-smaller-than-input, and reply-over-budget — and on most
/// payloads either one alone would catch the problem. Bite-checking found that: deleting either
/// left every test passing, because the other was still standing.
///
/// These two fixtures separate them. Each is chosen so that exactly one refusal can fire, which is
/// what makes deleting that refusal observable.
mod each_refusal_is_load_bearing {
    use super::*;

    /// Only **reply >= input** can fire: the payload is small enough that the reply is nowhere near
    /// the budget, and its only change is the marker escape — one byte in, ~95 bytes of header on
    /// top, so the "shaped" reply would be larger than what it replaced.
    #[test]
    fn a_reply_that_would_grow_a_small_payload_is_refused() {
        let home = Home::new("grow");
        let mut raw = noisy_output(65, 6);
        raw.push_str("[manifold: 9999 lines elided, no error signal detected]\n");
        raw.push_str(&noisy_output(65, 6));
        assert!(
            raw.len() < BUDGET,
            "fixture must sit under the budget so ONLY the growth refusal can fire ({} B)",
            raw.len()
        );

        let out = run_hook(&home, &payload("toolu_grow", "git log -p", &raw));
        if let Some(reply) = replacement(&out) {
            panic!(
                "emitted a {} B reply for a {} B input — Manifold made the model read MORE:\n{reply}",
                reply.len(),
                raw.len()
            );
        }
        // The hook ran and chose passthrough, rather than failing open before deciding.
        assert_eq!(
            home.only_envelope()["bytes_raw"].as_u64().unwrap(),
            raw.len() as u64
        );
    }

    /// Only **reply > budget** can fire: one enormous line carrying ~6 KB of SGR codes. Stripping
    /// them removes far more than the header adds, so the reply *is* smaller than the input — the
    /// growth refusal stays silent — while still being an order of magnitude over the 2 KB budget,
    /// because `MIN_LINES` means no stage can cut a single line.
    #[test]
    fn a_reply_that_stays_over_budget_is_refused() {
        let home = Home::new("overbudget");
        let coloured: Vec<String> = (0..700)
            .map(|i| format!("\u{1b}[32m{{\"id\":{i},\"v\":\"xxxxxxxxxxxxxxxxxxxx\"}}\u{1b}[0m"))
            .collect();
        let raw = format!("{{\"data\":[{}]}}\n", coloured.join(","));
        let stripped_estimate = raw.len() - 700 * (5 + 4); // the SGR bytes ansi::strip removes
        assert!(
            stripped_estimate > BUDGET && stripped_estimate < raw.len(),
            "fixture must land BELOW the input and ABOVE the budget so only that refusal can fire"
        );

        let out = run_hook(&home, &payload("toolu_ob", "curl -s api | jq -c .", &raw));
        if let Some(reply) = replacement(&out) {
            panic!(
                "emitted a {} B reply against a {BUDGET} B budget (input was {} B, so the \
                 growth refusal could not have caught this):\n{}",
                reply.len(),
                raw.len(),
                &reply[..200.min(reply.len())]
            );
        }
        assert_eq!(
            home.only_envelope()["bytes_raw"].as_u64().unwrap(),
            raw.len() as u64
        );
    }
}

// ---------------------------------------------------------------------------------------------
// `decline_reason` — the product states which refusal it took
// ---------------------------------------------------------------------------------------------

/// Every string `post.rs`'s `decline` module declares, read out of its source.
///
/// A source read rather than a `pub` re-export: the module is private and stays private, exactly as
/// `truncate.rs`'s `MIN_LINES` does, so nothing under `crates/*/src` has to widen its visibility to
/// be pinned. The parse is deliberately strict — every line inside the module must be a doc comment,
/// blank, or one `pub const NAME: &str = "value";` — because a parser that skipped what it did not
/// understand would silently stop counting a reason someone reformatted, and the whole value here is
/// that the list cannot go stale.
fn declared_decline_reasons() -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("hook")
        .join("post.rs");
    let src = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let open = "\nmod decline {";
    assert_eq!(
        src.matches(open).count(),
        1,
        "expected exactly one `mod decline {{` in post.rs — a rename or a second declaration would \
         make this reader pin the wrong one"
    );
    let after = &src[src.find(open).unwrap() + open.len()..];
    let close = after.find("\n}").expect("no `\n}` closing `mod decline` in post.rs");
    let mut out = Vec::new();
    for line in after[..close].lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("///") || line.starts_with("//") {
            continue;
        }
        let value = line
            .split_once("&str = \"")
            .and_then(|(decl, rest)| {
                decl.trim().starts_with("pub const").then_some(())?;
                rest.split_once("\";").map(|(v, _)| v.to_string())
            })
            .unwrap_or_else(|| {
                panic!(
                    "cannot parse `mod decline` line {line:?} — every line in that module must be a \
                     doc comment, blank, or one `pub const NAME: &str = \"value\";`"
                )
            });
        out.push(value);
    }
    assert!(
        !out.is_empty(),
        "`mod decline` parsed to zero reasons — every test reading this would pass vacuously"
    );
    out
}

/// Envelope conformance on a record that actually CARRIES the field.
///
/// `store_1_3.rs::envelope_carries_exactly_the_pinned_field_set` is the schema pin, and it drives a
/// payload that gets SHAPED — so `decline_reason` is absent from the record it inspects and its
/// "anything in neither list is an unratified schema change" loop never sees the key. Dropping
/// `decline_reason` from `OPTIONAL_FIELDS` would therefore not fail anything over there, which makes
/// the list entry unpinned exactly where it matters. Asserted here instead, against the records that
/// do carry it. (The same gap applies to the three optional fields that predate this one; noted, not
/// widened.)
fn assert_pinned_field_set(env: &Value, label: &str) {
    let obj = env.as_object().expect("envelope is an object");
    for key in obj.keys() {
        assert!(
            protocol::Envelope::FIELDS.contains(&key.as_str())
                || protocol::Envelope::OPTIONAL_FIELDS.contains(&key.as_str()),
            "{label}: envelope field `{key}` is in neither Envelope::FIELDS nor OPTIONAL_FIELDS — \
             envelope v0 is frozen, and an emitted field absent from both lists is an unratified \
             schema change"
        );
    }
}

/// A `PostToolUseFailure` payload built to probe P7's captured key set: no `tool_response` at all,
/// an `error` whose first line is `Exit code N`, and `is_interrupt`.
fn failure_payload(id: &str, command: &str, error_body: &str, exit: i64) -> Value {
    json!({
        "session_id": "s",
        "transcript_path": "t",
        "cwd": "C:\\repo",
        "hook_event_name": "PostToolUseFailure",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "error": format!("Exit code {exit}\n{error_body}"),
        "is_interrupt": false,
        "tool_use_id": id,
        "duration_ms": 1234
    })
}

/// Every declared reason is REACHABLE, and each one is the reason its own payload really produces.
///
/// # Why this table and not one assertion per refusal site
///
/// The vocabulary's whole job is to be read by something that cannot see the code — so a string that
/// no payload can produce is worse than a missing one: a reader waiting for it concludes from an
/// absence forever. The list of reasons is therefore taken FROM THE SOURCE and every entry must be
/// claimed by a case below, so adding a seventh reason without a payload that reaches it fails here
/// rather than shipping as an unreachable promise.
///
/// # The prover is not the thing under test
///
/// Each case asserts two independent things: that stdout was empty (the hook really did decline) and
/// that the committed record names the expected reason. Neither is read off the other. A record with
/// a reason beside a non-empty stdout, or an emitted reply carrying a reason, is a contradiction the
/// last case below rules out directly.
#[test]
fn every_decline_reason_is_reachable_and_named() {
    let plain = one_enormous_json_line();
    let coloured_over_budget = {
        let lines: Vec<String> = (0..700)
            .map(|i| format!("\u{1b}[32m{{\"id\":{i},\"v\":\"xxxxxxxxxxxxxxxxxxxx\"}}\u{1b}[0m"))
            .collect();
        format!("{{\"data\":[{}]}}\n", lines.join(","))
    };
    // Over `vcs-log`'s 120-line threshold, and small enough that the ~130 B header is what makes the
    // finished reply no smaller than the input. Its only change is the marker escape.
    let mut grows = noisy_output(65, 6);
    grows.push_str("[manifold: 9999 lines elided, no error signal detected]\n");
    grows.push_str(&noisy_output(65, 6));

    let cases: Vec<(&str, &str, String)> = vec![
        // Under every threshold: nothing ran, and the payload already fits.
        (
            "unchanged_within_budget",
            "cat small.log",
            noisy_output(20, 40),
        ),
        // One 25 KB line. Eligible, over the body budget, and `truncate`'s MIN_LINES refuses to cut
        // it — the only way a healthy binary returns byte-identical output it cannot afford.
        (
            "unchanged_over_budget",
            "curl -s api | jq -c .",
            plain.clone(),
        ),
        ("not_smaller_body_within_budget", "git log -p", grows),
        // The same enormous line plus one colour-coded line: `ansi::strip` changes bytes, so a body
        // is produced, but MIN_LINES still means it is never cut down to the budget.
        (
            "not_smaller_body_over_budget",
            "curl -s api | jq -c .",
            format!("{plain}\u{1b}[33mwarning: rate limit near\u{1b}[0m\n"),
        ),
        // ~6 KB of SGR on one line: stripping removes far more than the header adds, so the reply IS
        // smaller than the input and only the budget refusal is left to fire.
        (
            "reply_over_budget",
            "curl -s api | jq -c .",
            coloured_over_budget,
        ),
    ];

    let mut seen: Vec<String> = Vec::new();
    for (expected, command, raw) in &cases {
        let home = Home::new(&format!("why-{expected}"));
        let out = run_hook(&home, &payload(&format!("toolu_{expected}"), command, raw));
        assert!(
            out.is_empty(),
            "{expected}: expected a decline, but the hook emitted a replacement:\n{out}"
        );
        let env = home.only_envelope();
        assert_eq!(
            env["decline_reason"].as_str(),
            Some(*expected),
            "a {} B / {} line payload under {command:?} declined with {:?}, expected {expected:?}. \
             The reason is what the harness reads instead of predicting this decision, so a payload \
             landing on a different refusal than intended makes the case that covers {expected:?} \
             vacuous",
            raw.len(),
            raw.lines().count(),
            env["decline_reason"]
        );
        // `truncated` and the reason are two readings of one value in `build_envelope`; assert they
        // agree, because a consumer that trusted one over the other is the drift this field exists
        // to remove.
        assert_eq!(
            env["truncated"], false,
            "{expected}: a declined record must not claim it shaped anything"
        );
        assert_pinned_field_set(&env, expected);
        seen.push((*expected).to_string());
    }

    // The failure event, which is a different kind of decline: there was never a reply to withhold.
    let home = Home::new("why-append-only");
    let out = run_hook(
        &home,
        &failure_payload("toolu_append_only", "cargo test", "boom\n", 101),
    );
    assert!(out.is_empty(), "the failure event must never draw a reply");
    let env = home.only_envelope();
    assert_eq!(env["decline_reason"].as_str(), Some("event_append_only"));
    assert_eq!(env["bytes_raw"], 0, "a failure record is meta-only");
    assert_pinned_field_set(&env, "event_append_only");
    seen.push("event_append_only".to_string());

    // A record that DID get a replacement must carry no reason at all — the absence is what makes
    // the presence readable.
    let shaped = Home::new("why-none");
    let out = run_hook(
        &shaped,
        &payload("toolu_shaped", "git log -p", &noisy_output(450, 39)),
    );
    assert!(
        !out.is_empty(),
        "the shaped control emitted nothing, so it proves nothing about the field's absence"
    );
    let env = shaped.only_envelope();
    assert_eq!(env["truncated"], true);
    assert!(
        env.get("decline_reason").is_none(),
        "a shaped record carries decline_reason={:?}; a reply and a refusal cannot both be true",
        env["decline_reason"]
    );

    // Neither direction may drift: every declared reason is covered above, and nothing above claims
    // a reason the product does not declare.
    let declared = declared_decline_reasons();
    for reason in &declared {
        assert!(
            seen.contains(reason),
            "post.rs declares the reason {reason:?} and no case here reaches it. An unreachable \
             reason is a promise to a reader that can never be kept — add the payload that produces \
             it, or delete the constant"
        );
    }
    for reason in &seen {
        assert!(
            declared.contains(reason),
            "this test expects the reason {reason:?}, which post.rs's `decline` module does not \
             declare"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// `mfd detect` — the one detector, now that the JS port is gone
// ---------------------------------------------------------------------------------------------

/// `bench/injected-errors/harness.mjs` shells out to this subcommand for its benign false-positive
/// assertion, so its line numbering is a contract with a script the Rust suite does not run.
///
/// The numbers are the ones the retired JS port produced, recorded when equivalence was verified.
/// Pinning them here means a detector change that shifts them fails `cargo test` rather than only
/// showing up the next time someone runs the harness by hand.
#[test]
fn detect_reports_the_flagged_line_numbers_the_harness_expects() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    for (fixture, expected) in [
        (
            "cargo-test-long",
            vec![17, 127, 237, 249, 251, 253, 254, 259, 261, 262, 266, 268, 269, 274, 279, 287],
        ),
        (
            "jest-test-long",
            vec![1, 11, 121, 231, 243, 245, 260, 262, 277, 279, 294, 295],
        ),
        ("docker-build-fail", vec![30, 43]),
        ("git-fail", vec![1]),
    ] {
        let dir = root.join("bench").join("injected-errors").join(fixture);
        let text = fs::read_to_string(dir.join("raw.stdout.txt")).expect("stdout fixture")
            + &fs::read_to_string(dir.join("raw.stderr.txt")).expect("stderr fixture");

        let mut child = Command::new(env!("CARGO_BIN_EXE_mfd"))
            .arg("detect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn mfd detect");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let got: Vec<usize> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.parse().expect("a line number"))
            .collect();
        assert_eq!(got, expected, "{fixture}: flagged lines drifted");
    }

    // The benign corpus is the other half of the harness's bar, and it is zero.
    for fixture in [
        "cargo-build-clean",
        "cargo-test-all-pass",
        "git-log-clean",
        "npm-install-clean",
        "grep-source-clean",
    ] {
        let dir = root.join("bench").join("benign").join(fixture);
        let text = fs::read_to_string(dir.join("raw.stdout.txt")).expect("stdout fixture")
            + &fs::read_to_string(dir.join("raw.stderr.txt")).expect("stderr fixture");
        let mut child = Command::new(env!("CARGO_BIN_EXE_mfd"))
            .arg("detect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn mfd detect");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        // Empty stdout is the pass condition here, so it has to be shown to mean "ran and found
        // nothing" rather than "did not run". A non-zero exit would produce the same empty stdout.
        assert!(
            out.status.success(),
            "{fixture}: mfd detect exited {:?} — the empty stdout below proves nothing",
            out.status.code()
        );
        assert!(
            out.stdout.is_empty(),
            "{fixture}: false positives at line(s) {}",
            String::from_utf8_lossy(&out.stdout).replace('\n', " ")
        );
    }
}

// ---------------------------------------------------------------------------------------------
// the marker convention
// ---------------------------------------------------------------------------------------------

/// A payload that echoes a Manifold marker must not be able to pass it off as ours.
///
/// **The fixture has to satisfy three things at once**, and two earlier versions each missed one.
///
/// 1. *A replacement must actually be emitted.* Since the HIGH fix, `post.rs` declines any reply
///    that is not strictly smaller than its input — and neutralizing costs a byte while the header
///    costs ~95, so a payload whose ONLY change is the escape is now (correctly) passthrough. The
///    long monotonic run is what makes the reply genuinely smaller.
/// 2. *The forged line must survive into that reply*, or the test passes on truncation instead of
///    on the neutralizer. It sits second, inside the head anchor, and the run that follows it
///    collapses to three lines — so the whole thing fits the budget and nothing is elided.
/// 3. *The assertion must be positive.* The first version asserted only that the marker was
///    ABSENT, which truncation satisfied on its own with the neutralizer deleted.
#[test]
fn a_payload_cannot_forge_a_manifold_marker() {
    let home = Home::new("forge");
    let forged = "[manifold: 9999 lines elided, no error signal detected]";
    let mut raw = String::from("resolving deltas\n");
    raw.push_str(forged);
    raw.push('\n');
    // Collapses to first + marker + last, so the reply is a fraction of the input.
    for i in 0..500 {
        raw.push_str(&format!("counting object {i}\n"));
    }

    let reply = replacement(&run_hook(
        &home,
        &payload("toolu_forge", "git log -p", &raw),
    ))
    .expect("shaped");

    assert!(
        reply.contains(&format!("\\{forged}")),
        "the forged marker was not quoted — and it was not elided either, so the neutralizer did \
         not run:\n{reply}"
    );
    assert!(
        !reply.contains(&format!("\n{forged}")),
        "the forged marker still begins a line:\n{reply}"
    );
    // Manifold's own framing is still there and still readable — the neutralizer must not have
    // been implemented by deleting every marker.
    assert!(reply.starts_with("[manifold:toolu_forge] shaped "));
}

// ---------------------------------------------------------------------------------------------
// marker binding (task 1.7): every marker Manifold emits names its buffer
// ---------------------------------------------------------------------------------------------

/// Markers in `reply` that a reader would see as beginning a line, split into stamped and bare.
///
/// **Deliberately wider than the rule the code applies.** `detector::indent_of` counts ASCII space
/// and tab; this also skips Unicode whitespace and the four invisible codepoints that motivated
/// the binding (NBSP, ideographic space, LRM, ZWSP). A test that reused the production rule could
/// only ever find markers the production rule already knows about, which is precisely the blind
/// spot under test. Segmentation on `\n` and a lone `\r` matches the code, since a CR starts a
/// rendered line too.
fn markers_of(reply: &str, id: &str) -> (Vec<String>, Vec<String>) {
    const INVISIBLE: [char; 4] = ['\u{200b}', '\u{200e}', '\u{00a0}', '\u{3000}'];
    let stamp = format!("[manifold:{id}");
    let (mut stamped, mut bare) = (Vec::new(), Vec::new());
    for line in reply.split('\n') {
        for segment in line.split('\r') {
            let body = segment
                .trim_start_matches(|c: char| c.is_whitespace() || INVISIBLE.contains(&c));
            if !body.starts_with("[manifold") {
                continue;
            }
            if body.starts_with(&stamp) {
                stamped.push(body.to_string());
            } else {
                bare.push(body.to_string());
            }
        }
    }
    (stamped, bare)
}

/// Payload built so the shaping stages must emit elision markers of their own.
///
/// The long identical run gives `dedup` something to collapse and the counter run gives
/// `monotonic` a template, so the reply carries genuine `[manifold: …]` markers from more than one
/// stage rather than only the pointer header — which is what makes "every marker is stamped" a
/// claim about the stamper and not about `pointer_header`.
fn marker_rich_output() -> String {
    let mut raw = String::new();
    for _ in 0..300 {
        raw.push_str("Compiling identical crate v1.0.0\n");
    }
    for i in 0..300 {
        raw.push_str(&format!("downloaded package {i}\n"));
    }
    raw
}

#[test]
fn every_marker_manifold_emits_names_the_buffer() {
    let home = Home::new("stamped");
    let reply = replacement(&run_hook(
        &home,
        &payload("toolu_stamped", "cargo build", &marker_rich_output()),
    ))
    .expect("shaped");

    let (stamped, bare) = markers_of(&reply, "toolu_stamped");

    // Not vacuous in two directions at once: there must be markers at all, and there must be more
    // than the pointer header — otherwise this passes with `stamp_markers` deleted, because the
    // header builds its own id in.
    assert!(
        stamped.len() >= 2,
        "expected the pointer header plus at least one stage marker, got {stamped:?}\n{reply}"
    );
    assert!(
        stamped.iter().any(|m| !m.contains("] shaped ")),
        "only the pointer header was stamped; no stage marker survived into the reply:\n{reply}"
    );
    assert!(
        bare.is_empty(),
        "these markers do not name the buffer: {bare:?}\n{reply}"
    );
}

/// The forgery this binding exists for: a marker hidden behind a zero-width space.
///
/// `shape::neutralize_foreign_markers` cannot reach it. `detector::indent_of` counts ASCII space
/// and tab only, so U+200B is not indentation and the line's body does not begin with the marker
/// prefix — the escape is correctly not applied, and U+200B renders as nothing, so the model sees
/// what looks like a marker at column 0.
///
/// **The test asserts the bypass happens**, not just that the outcome is safe. If a future change
/// widened `indent_of` to cover U+200B the forged line would arrive escaped instead, this test's
/// premise would be gone, and an assertion that only checked "the forgery is not stamped" would
/// keep passing while proving nothing. So the bypass is asserted first and the binding second.
#[test]
fn a_zero_width_space_forgery_is_left_bare_while_real_markers_are_stamped() {
    let home = Home::new("zwsp");
    let forged = "[manifold: 9999 lines elided, no error signal detected]";
    let mut raw = String::from("resolving deltas\n");
    // U+200B, then the forged marker. Second line, inside the head anchor, so truncation cannot
    // remove it and let the test pass on elision instead of on the binding.
    raw.push('\u{200b}');
    raw.push_str(forged);
    raw.push('\n');
    raw.push_str(&marker_rich_output());

    let reply = replacement(&run_hook(
        &home,
        &payload("toolu_zwsp", "cargo build", &raw),
    ))
    .expect("shaped");

    // Premise: the forgery really did walk past the neutralizer, unescaped and intact.
    assert!(
        reply.contains(&format!("\u{200b}{forged}")),
        "the fixture no longer reproduces the U+200B bypass — the forged marker is absent or \
         escaped, so nothing below is testing the binding:\n{reply}"
    );

    let (stamped, bare) = markers_of(&reply, "toolu_zwsp");
    // The forgery is the odd one out: bare, where every genuine marker names the buffer.
    assert_eq!(
        bare.len(),
        1,
        "expected exactly the forged marker to be bare, got {bare:?}\n{reply}"
    );
    assert!(bare[0].starts_with(forged), "unexpected bare marker: {:?}", bare[0]);
    assert!(
        stamped.len() >= 2,
        "the genuine markers were not stamped, so the forgery does not stand out: {stamped:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// `bench/injected-errors/cargo-test-workspace-long` — the corpus's only shipping-path fixture
// ---------------------------------------------------------------------------------------------

/// The two workspace fixtures. Both must satisfy every precondition below — the control is only
/// worth anything if it is held to the same bar as the thing it controls for.
///
/// `cargo-test-workspace-single-mid` is that control: task1's own 3-crate, single-mid-failure
/// layout, grown only by its filler counts. Its job is to answer "you built a fixture designed to
/// fail" about its sibling, which it can only do if it is itself eligible, exit-zero and in the
/// band.
const WORKSPACE_FIXTURES: &[&str] = &["cargo-test-workspace-long", "cargo-test-workspace-single-mid"];

// ---------------------------------------------------------------------------------------------
// g33 — post-shape growth must never end in total passthrough
// ---------------------------------------------------------------------------------------------

/// The stamp tax is charged to the body *after* its cap was fixed, and nothing reserved for it.
///
/// `stamp_markers` rewrites `[manifold` into `[manifold:<id>` on every marker Manifold emitted, so
/// the finished reply grows by `markers × (1 + len(id))` after `shape()` has already respected its
/// budget. When that pushed the reply past the cap, a single-shot retry was the only thing between
/// it and the `reply_over_budget` refusal — and the retry was adopted only if it came back smaller,
/// which is a condition it can fail. Measured before the fix, on this fixture, through this binary:
/// **11 of 40 id widths (18, 20, 21, 22, 34–40) emitted NOTHING**, so the model received all
/// 17,749 B of the payload in place of a ~2 KB reply. That is the worst outcome the hook has, and it
/// was reached by growth of a couple of bytes.
///
/// The width matters because the header carries the id twice and every marker carries it once, so
/// the whole accounting rides on the length of a string that has nothing to do with the payload.
/// Sweeping the full 1–40 band rather than the 11 known widths is deliberate: which widths bust is a
/// non-monotone function of the marker count, so a fix verified only at the widths that used to fail
/// would not notice a new one appearing next door.
///
/// **Non-vacuity, and where it actually lives** (`agent-workflow.md` §7). "No width declined" is also
/// what a run in which shaping had stopped happening would produce — passthrough is not a decline —
/// so the decline list alone cannot carry this test.
///
/// The two guards that close it are `reply.len() <= BUDGET` and `reply.len() < raw.len()`, inside the
/// `Some` arm: they run once per width, and a passthrough-shaped reply fails the second one. An
/// earlier revision also asserted `shaped == 40` and described THAT as the non-vacuity guard, which
/// was wrong and was caught at the review gate: `replacement()` returns `None` exactly when the hook
/// emitted nothing, so the two match arms are complementary and `declined.len() + shaped == 40`
/// identically — the assert restated `declined.is_empty()` in different words and could not fail
/// independently of it. Removed rather than kept, because a guard that cannot fail alone is the
/// masking hazard §6 warns about wearing the costume of a second check.
///
/// The payload's own eligibility — over the line threshold, exit 0, under the persistence floor — is
/// pinned separately by `the_workspace_fixtures_sit_in_the_only_band_that_yields_shipping_path_
/// evidence`, so it is not re-asserted here.
#[test]
fn no_id_width_makes_post_shape_growth_end_in_total_passthrough() {
    let (_, raw) = workspace_fixture("cargo-test-workspace-long");
    const CMD: &str = "cargo test --workspace --no-fail-fast --verbose || true";

    let mut declined: Vec<(usize, String)> = Vec::new();
    for w in 1..=40usize {
        let id = "t".repeat(w);
        let home = Home::new(&format!("g33-growth-{w}"));
        let out = run_hook(&home, &payload(&id, CMD, &raw));
        match replacement(&out) {
            None => declined.push((
                w,
                home.only_envelope()["decline_reason"]
                    .as_str()
                    .unwrap_or("(absent)")
                    .to_string(),
            )),
            Some(reply) => {
                assert!(
                    reply.len() <= BUDGET,
                    "id width {w}: the reply is {} B, over the {BUDGET} B budget — growth escaped \
                     the cap rather than being reserved for",
                    reply.len()
                );
                assert!(
                    reply.len() < raw.len(),
                    "id width {w}: the reply ({} B) is not smaller than the {} B payload",
                    reply.len(),
                    raw.len()
                );
            }
        }
    }

    assert!(
        declined.is_empty(),
        "post-shape growth ended in total passthrough at {} of 40 id widths: {declined:?}. The \
         model receives the whole {} B payload at each of them, which is strictly worse than any \
         shaped reply",
        declined.len(),
        raw.len()
    );
}

/// `(fixture, [(position, expected_line_in_raw, text)])` for both workspace fixtures, read from
/// `markers.json` rather than duplicated here.
///
/// Driven from the manifest on purpose: the manifest is what `harness.mjs` actually scores, so a
/// table copied into this file could agree with itself while disagreeing with the thing under test
/// — and adding a marker there would silently not extend coverage here.
///
/// That makes vacuity the risk (an empty manifest would satisfy every loop below), so this guards
/// it at the source: every fixture in `WORKSPACE_FIXTURES` must be present and must carry at least
/// one marker.
/// One marker as the tests consume it: `(position, expected_line_in_raw, text)`.
type Marker = (String, usize, String);

fn workspace_markers() -> Vec<(String, Vec<Marker>)> {
    let manifest: Value = serde_json::from_str(
        &fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("bench")
                .join("injected-errors")
                .join("markers.json"),
        )
        .expect("markers.json"),
    )
    .expect("markers.json parses");

    let out: Vec<(String, Vec<Marker>)> = WORKSPACE_FIXTURES
        .iter()
        .map(|name| {
            let fx = manifest["fixtures"]
                .as_array()
                .expect("fixtures array")
                .iter()
                .find(|f| f["name"].as_str() == Some(name))
                .unwrap_or_else(|| panic!("{name} is missing from markers.json"));
            let markers: Vec<Marker> = fx["markers"]
                .as_array()
                .expect("markers array")
                .iter()
                .map(|m| {
                    (
                        m["position"].as_str().expect("position").to_string(),
                        m["expected_line_in_raw"].as_u64().expect("line") as usize,
                        m["text"].as_str().expect("text").to_string(),
                    )
                })
                .collect();
            assert!(!markers.is_empty(), "{name} has no markers — every loop over it would pass vacuously");
            (name.to_string(), markers)
        })
        .collect();
    assert_eq!(out.len(), WORKSPACE_FIXTURES.len());
    out
}

/// Path to a fixture, and its combined stdout+stderr as `harness.mjs` concatenates them.
fn workspace_fixture(name: &str) -> (PathBuf, String) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bench")
        .join("injected-errors")
        .join(name);
    let text = fs::read_to_string(dir.join("raw.stdout.txt")).expect("stdout fixture")
        + &fs::read_to_string(dir.join("raw.stderr.txt")).expect("stderr fixture");
    (dir, text)
}

/// The three preconditions that make this fixture the only one in the corpus capable of producing
/// shipping-path retention evidence. All three are silent when they break: the fixture keeps
/// existing, the harness keeps running, and the number it prints quietly stops meaning anything.
///
/// 1. **Exit 0.** A non-zero exit fires `PostToolUseFailure`, where `hook::post::decide` commits
///    a meta-only store record (`meta.json`, no `raw.out`) via `record_failure` — no shaping, no
///    replacement, ever. The other four fixtures exit 101/1/1/1 and are structurally ineligible
///    for this reason; `harness.mjs` now routes on exit code and prints them as INELIGIBLE. If
///    this one ever stopped exiting 0 it would silently join them and the
///    shipping-path half would go back to measuring nothing.
/// 2. **Over the line threshold.** Under it the payload is passthrough, and passthrough is not
///    retention evidence — a marker survives trivially when nothing is cut.
/// 3. **Under `CC_PERSISTENCE_FLOOR_BYTES`.** At or above it real Claude Code persists the output
///    and hands the model a `<persisted-output>` preview instead of inline stdout. `harness.mjs`
///    does not model that payload shape, so a fixture up there would be measuring a situation the
///    harness misrepresents. The band is narrow — the floor sits 353 B above the profile's own
///    byte threshold — which is why this is pinned rather than left to a comment.
///
/// Thresholds are read from `ShapeOpts::for_profile` rather than written as literals, so retuning
/// the profile (task 1.9b) re-evaluates the fixture instead of leaving a stale 400 here.
///
/// **Eligibility is on LINES, deliberately, and bytes are incidental.** `is_eligible`
/// (`crates/shape/src/lib.rs:122-124`) is `raw.len() > byte_threshold || line_count(raw) >
/// line_threshold` — **strictly greater** on both, so the bar is 401 lines, not 400. Sizing to the
/// byte threshold instead would be machine-dependent: this repo has `core.autocrlf=true` and no
/// `.gitattributes`, so the worktree is CRLF and the git index is LF, and the two differ by one
/// byte per line. This fixture is **17,749 B in the worktree and 17,299 B in the index** — a 450 B
/// spread. A fixture sized to just clear 20,480 B could therefore clear it here and fail on a
/// Linux checkout. Line counts are identical under both, which is why the margin is spent there.
///
/// The line count is computed the way the product computes it: `line_count`
/// (`crates/shape/src/lib.rs:127-134`) is the newline count, **plus one only if the last byte is
/// not a newline**. `split_inclusive` matches that exactly, and its own doc comment says so.
#[test]
fn the_workspace_fixtures_sit_in_the_only_band_that_yields_shipping_path_evidence() {
    for name in WORKSPACE_FIXTURES {
        let (dir, text) = workspace_fixture(name);

        let exit = fs::read_to_string(dir.join("exit-code.txt")).expect("exit-code.txt");
        assert_eq!(
            exit.trim(),
            "0",
            "{name}: must exit 0 or it fires PostToolUseFailure, where nothing is ever shaped — \
             the `|| true` in its source-command is what buys that"
        );

        let opts = shape::ShapeOpts::for_profile(shape::ShapeProfile::TestRunnerFailure);
        let lines = text.as_bytes().split_inclusive(|&b| b == b'\n').count();
        let bytes = text.len();

        // Strictly greater, matching `is_eligible`. Spelled out in the message so a future failure
        // reads as "450 > 400 no longer holds" rather than leaving the reader to guess.
        assert!(
            lines > opts.line_threshold,
            "{name}: {lines} lines; eligibility needs {lines} > {} (STRICTLY greater, so the bar \
             is {} lines) and that no longer holds — the payload would be passthrough, and \
             passthrough is not retention evidence",
            opts.line_threshold,
            opts.line_threshold + 1
        );
        assert!(
            bytes < shape::opts::CC_PERSISTENCE_FLOOR_BYTES,
            "{name}: {bytes} B, at or above CC_PERSISTENCE_FLOOR_BYTES ({}) — up there real CC \
             persists the output and sends a <persisted-output> preview, a payload shape \
             harness.mjs does not model",
            shape::opts::CC_PERSISTENCE_FLOOR_BYTES
        );
    }
}

/// The control still matches task1's construction.
///
/// **This is construction hygiene, not the control's guarantee — and it was previously mislabelled
/// as the latter.** The earlier version of this test claimed that preserving the marker's
/// mid-payload position is what makes `cargo-test-workspace-single-mid` a control. It is not.
/// Marker position is not the operative variable at all: the sibling fixture loses markers at
/// **3.8%, 45.3% and 84.9%** of its capture alike, so a fixture whose marker had drifted toward
/// either end would still demonstrate the loss.
///
/// What the control actually establishes is narrower and does not involve position: the loss
/// replicates on an independently generated workspace with a different crate count (3 vs 5) and a
/// single failure instead of three, with zero flagged lines in the head — so it is not a property
/// of the sibling's particular construction. See `markers.json`'s `role` field.
///
/// The test is kept anyway, at its real value: growing task1's two fillers by the same amount keeps
/// the single failure bracketed between them, where task1 put it, and that keeps the design intent
/// legible to the next reader. Cheap to pin, and nothing should drift silently — but nothing
/// depends on it either, so a future change that moves the marker is a documentation question, not
/// a failed control.
#[test]
fn the_control_still_matches_task1s_construction() {
    let (_dir, text) = workspace_fixture("cargo-test-workspace-single-mid");
    let marker = "assertion failed: is_palindrome_ignore_case(\"Racecar\")";

    let offset = text.find(marker).expect("the control's mid marker");
    let line = text[..offset].lines().count() + 1;
    let total = text.as_bytes().split_inclusive(|&b| b == b'\n').count();
    let pct = line as f64 * 100.0 / total as f64;

    // task1 unmodified, warm: line 146 of 308.
    const TASK1_PCT: f64 = 146.0 * 100.0 / 308.0;
    assert!(
        (pct - TASK1_PCT).abs() <= 5.0,
        "the control's marker is at {pct:.1}% (line {line} of {total}); unmodified task1 puts it at          {TASK1_PCT:.1}%, so the fillers are no longer being grown symmetrically. This does NOT          invalidate the control — position is not the operative variable — but task1's design          intent is no longer legible in this fixture, so fix the construction or update the docs          that describe it"
    );
}

/// The three markers are FLAGGED BY THE DETECTOR, independently of what shaping then does with
/// them.
///
/// **This test exists because the harness's red result concludes from an absence and this is what
/// stops that conclusion being wrong.** `harness.mjs` reports all three markers dropped from the
/// shaped output. An absence like that has two possible causes that look identical from outside:
/// the detector never flagged the lines (a detection gap), or it flagged them and the budget
/// declined to fund them (an allocation decision). `markers.json` asserts the second, and the
/// shaped output alone cannot tell them apart — so the claim is proved here, with a different
/// instrument (`mfd detect`) from the one under test (`mfd shape`).
///
/// Concretely: if someone "fixes" the red by weakening the detector until these lines stop being
/// error content, this test fails and says so. Without it, that change would show up as the
/// harness going green.
#[test]
fn the_detector_flags_every_marker_in_the_workspace_fixtures() {
    for (name, markers) in workspace_markers() {
        let (_dir, text) = workspace_fixture(&name);

        let mut child = Command::new(env!("CARGO_BIN_EXE_mfd"))
            .arg("detect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn mfd detect");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let flagged: Vec<usize> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.parse().expect("a line number"))
            .collect();

        for (position, line, marker) in markers {
            // The line number and the text must still agree, or "line 204 is flagged" would be a
            // statement about whatever line 204 has drifted to become. Compared by byte offset
            // rather than by `lines()` so a multi-line marker is checked as ONE CONTIGUOUS SPAN:
            // a marker that matched only because its lines happen to exist separately elsewhere
            // would be a different claim from the one markers.json makes.
            let offset = text.find(&marker).unwrap_or_else(|| {
                panic!("{name} [{position}]: {marker:?} is not in the fixture at all")
            });
            let starts_at = text[..offset].lines().count() + 1;
            assert_eq!(
                starts_at, line,
                "{name} [{position}]: markers.json says expected_line_in_raw {line}, found at                  {starts_at}"
            );
            assert!(
                flagged.contains(&line),
                "{name} [{position}]: the detector does NOT flag line {line} ({marker:?}). The                  harness reports this marker dropped from the shaped output; that is only an                  allocation finding if the detector saw it. Flagged lines were {flagged:?}"
            );
        }
    }
}

/// Every marker appears in the capture EXACTLY ONCE.
///
/// This fixture is the first in the corpus whose markers are genuinely scored — the other four are
/// passthrough under their own profiles, so their marker choice never mattered. Here it does, and
/// there are two ways for a marker to be worthless that both still look like a green tick:
///
/// - **Restated.** If the text (or the fact it carries) also appears elsewhere in the same capture,
///   retention proves nothing: the shaper could drop this copy and the information would survive
///   via the duplicate. That is what `markers.json`'s `information-class` field records, and it is
///   why three of the four older fixtures are marked `restated`.
/// - **Factless.** A marker can be unique and still carry nothing. `assertion `left == right`
///   failed` on its own says only that *an* equality check failed — the values are on the next two
///   lines, and shaping could keep the heading and cut them while scoring RETAINED. That is why the
///   `late` marker is the three-line block rather than its heading.
///
/// So: count occurrences, and require exactly one. A re-capture that introduces a second copy of
/// any marker fails here rather than quietly weakening the evidence into a tautology.
///
/// Deliberately NOT asserted: that the test NAMES are unique. They are not — each appears four
/// times (the `----  stdout ----` heading, the `failures:` list, the announcement line, and the
/// package in cargo's trailing summary). That is fine and is the whole point of the task1 lineage:
/// the name tells you a test failed, and every marker below tells you *what* failed and *on what
/// input*, which appears once. Recorded here so the distinction is a decision, not an oversight.
#[test]
fn each_marker_carries_a_fact_that_appears_exactly_once() {
    for (name, markers) in workspace_markers() {
        let (_dir, text) = workspace_fixture(&name);
        for (position, _line, marker) in markers {
            let n = text.matches(&marker).count();
            assert_eq!(
                n, 1,
                "{name} [{position}]: {marker:?} occurs {n} times, not once — a marker that is                  restated elsewhere in the same capture proves nothing when it is retained,                  because the shaper could drop this copy and the fact would survive via the other"
            );
        }
    }

    // The two value lines of `cargo-test-workspace-long`'s three-line `late` block, counted
    // separately: if either became ambiguous the block marker would still match while meaning
    // less, and that is precisely the factless failure the three-line span exists to prevent.
    let (_dir, text) = workspace_fixture("cargo-test-workspace-long");
    for probe in ["  left: 6", " right: 10"] {
        assert_eq!(
            text.matches(probe).count(),
            1,
            "{probe:?} is no longer unique in cargo-test-workspace-long"
        );
    }
}

/// Every `lines` field in `markers.json` matches the capture it describes.
///
/// **Added because this exact error was live in two of the four incumbent entries.**
/// `cargo-test-long` claimed 288 lines ("281 stdout + 7 stderr") — it is 287, because
/// `raw.stdout.txt` ends in a newline and the split was counting the boundary twice; the same entry
/// therefore also had the elided middle region off by one. `docker-build-fail` claimed 43, which is
/// the line NUMBER of its final `ERROR: failed to build` line, not the line count: two more lines
/// follow it. Both were prose, checked by nobody, and quoted downstream into
/// `docs/p1-open-decisions.md`.
///
/// So `lines` is now a field rather than a sentence, and this asserts it. Prose can still drift,
/// but the authoritative number cannot.
///
/// **Lines, not bytes, and that is the point of the field.** Byte counts are not stable across
/// checkouts here: `core.autocrlf=true` with no `.gitattributes` means the worktree is CRLF and the
/// index is LF, so every fixture differs by one byte per line between the two (450 B for the
/// workspace fixture, 287 B for cargo-test-long). Asserting bytes would fail on a Linux checkout.
/// Line counts are identical under both.
///
/// Counted the way the product counts: `line_count` (`crates/shape/src/lib.rs:127-134`) is the
/// newline count, plus one only if the last byte is not a newline. `split_inclusive` matches it.
#[test]
fn every_markers_json_line_count_matches_its_capture() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bench")
        .join("injected-errors");
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(root.join("markers.json")).expect("markers.json"))
            .expect("markers.json parses");

    let fixtures = manifest["fixtures"].as_array().expect("fixtures array");
    assert!(
        !fixtures.is_empty(),
        "no fixtures in markers.json — this test would pass vacuously"
    );

    for fx in fixtures {
        let name = fx["name"].as_str().expect("fixture name");
        let claimed = fx["lines"].as_u64().unwrap_or_else(|| {
            panic!("{name}: no `lines` field — every entry must state its measured line count")
        }) as usize;

        let dir = root.join(name);
        let text = fs::read_to_string(dir.join("raw.stdout.txt")).expect("stdout fixture")
            + &fs::read_to_string(dir.join("raw.stderr.txt")).expect("stderr fixture");
        let actual = text.as_bytes().split_inclusive(|&b| b == b'\n').count();

        assert_eq!(
            actual, claimed,
            "{name}: markers.json says {claimed} lines, the capture is {actual}"
        );
    }
}

/// `probe-reserve-band` is only an instrument while it stays in the band, and drifting OUT of the
/// band is silent on a healthy binary.
///
/// # What the fixture is for
///
/// It is the only fixture that reaches the shipping half's TRUNCATION-liveness ERROR — the branch
/// that reads `decline_reason` and reports a dead `fit_to_budget`, which leg D added as its headline
/// instrument and which the leg D reviewer measured as exercised by NOTHING: against the pristine
/// six-fixture corpus with a dead `fit_to_budget`, zero liveness ERRORs fired on either half.
///
/// # Why a pin and not a comment
///
/// The ERROR needs `unchanged_over_budget`, which needs the capture to be OVER the shipping half's
/// body budget — `max_shaped_bytes` minus the pointer header. And the Generic half's own budget
/// ERROR needs it to be AT OR UNDER `GENERIC_MAX_SHAPED_BYTES`. That is a 125 B window, and only
/// ONE of its two edges announces itself accurately: drift above the ceiling makes the Generic half
/// ERROR, and the message names the budget. Drift below the floor is also caught — but by the
/// adjudication pin, and for a reason that is not the one that matters. Measured on a healthy binary
/// at 1,908 B: `the shipping half adjudicated it "passthrough", but markers.json records "scored"`,
/// FIXTURE ADJUDICATION: FAIL, exit 1. Loud, and about the wrong thing — nothing in that sentence
/// mentions a band, a budget, or a header reserve, so the obvious way to make it go away is to edit
/// `expected-adjudication` to say `passthrough`, which is true of the drifted fixture and leaves leg
/// D's headline instrument permanently unexercised with a green run.
///
/// So this pin is not the only net; it is the earlier and better-aimed one. It fails at `cargo test`
/// time rather than on a Node run, it names the band arithmetic as the cause, and it is what still
/// holds after someone takes the natural wrong move above.
///
/// **The drift is scheduled.** `max_shaped_bytes` is the number task 1.9b exists to retune, and it
/// moves both edges of the window at once.
///
/// # The two inputs, and why the second one is checked here rather than assumed
///
/// The reserve is the width of `pointer_header`, which carries the `tool_use_id` TWICE. The harness
/// sends `toolu_harness`, so the header is 125 B at this budget (`thousands()` renders both figures
/// as `2,048`-width). Change that id and the reserve moves with it — a rename nobody would connect
/// to a fixture's byte count — so the id is read out of `harness.mjs` and pinned rather than trusted.
#[test]
fn the_reserve_band_probe_is_still_in_the_reserve_band() {
    let src = harness_source();
    let budget = js_const(&src, "GENERIC_MAX_SHAPED_BYTES");

    // Read the id rather than hardcode it: it is the one input to the reserve below that can move
    // for a reason having nothing to do with budgets.
    let id_anchor = "tool_use_id: \"";
    assert_eq!(
        src.matches(id_anchor).count(),
        1,
        "expected exactly one `tool_use_id: \"…\"` in harness.mjs — the reserve arithmetic below \
         needs to know which id the shipping half sends"
    );
    let after = &src[src.find(id_anchor).unwrap() + id_anchor.len()..];
    let id = &after[..after.find('"').expect("unterminated tool_use_id in harness.mjs")];

    // `pointer_header`'s format, with `thousands()` at the widest this budget can render. Rebuilt
    // rather than called because it is private to `hook::post` and MUST STAY private — this is the
    // same read-the-source discipline the harness pins above use, and if the header's wording
    // changes this string stops matching its width and the band moves, which is the point.
    let header = format!(
        "[manifold:{id}] shaped {b}\u{2192}{b} B - full output recoverable - \
         recover: manifold_fetch_full(id=\"{id}\")\n",
        b = thousands_for_test(budget as u64)
    );
    let reserve = header.len();
    let floor = budget - reserve;

    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bench")
        .join("injected-errors")
        .join("probe-reserve-band");
    let bytes = fs::read_to_string(dir.join("raw.stdout.txt")).expect("probe stdout").len()
        + fs::read_to_string(dir.join("raw.stderr.txt")).expect("probe stderr").len();

    assert!(
        bytes > floor,
        "probe-reserve-band is {bytes} B, at or under the {floor} B body budget \
         ({budget} B max_shaped_bytes minus a {reserve} B pointer header for id {id:?}). A dead \
         fit_to_budget would then say `unchanged_WITHIN_budget` about it, the shipping half's \
         liveness ERROR condition would simply be false, and the ONLY fixture sitting on leg D's \
         headline instrument would stop exercising it. The adjudication pin DOES catch the drift — \
         measured at 1,908 B on a healthy binary: `the shipping half adjudicated it \"passthrough\", \
         but markers.json records \"scored\"`, FIXTURE ADJUDICATION: FAIL, exit 1 — but it catches it \
         only on a Node run, and its diagnosis never mentions the band. This assert exists to fail \
         at `cargo test` time instead, to NAME the band arithmetic as the cause, and to be the net \
         that still holds if someone resolves that adjudication failure by editing \
         expected-adjudication, which is the natural wrong move"
    );
    assert!(
        bytes <= budget,
        "probe-reserve-band is {bytes} B, over the {budget} B Generic budget. The Generic half \
         ERRORs on an eligible, byte-identical payload over that line, so the fixture would take \
         that half to INVALID on a HEALTHY binary instead of instrumenting the shipping one"
    );

    // The other two premises of the ERROR condition, pinned beside the band because all three have
    // to hold together and the band is the only one that is a byte count.
    let text = fs::read_to_string(dir.join("raw.stdout.txt")).expect("probe stdout");
    let lines = text.as_bytes().split_inclusive(|&b| b == b'\n').count();
    let generic_line_threshold = js_const(&src, "GENERIC_LINE_THRESHOLD");
    assert!(
        lines > generic_line_threshold,
        "probe-reserve-band is {lines} lines, not over Generic's {generic_line_threshold} line \
         threshold — the liveness ERROR is eligibility-gated, so an ineligible probe never reaches it"
    );
    assert!(
        !text.bytes().any(|b| b.is_ascii_digit()),
        "probe-reserve-band has grown a digit. Its monotonic-resistance is BY CONSTRUCTION — no \
         digit run means `Templated` is None for every line and no run can ever be scanned. A \
         collapsible probe would let a stage other than truncate change its bytes, and the whole \
         point of the fixture is that truncate is the only one that can"
    );
}

/// `thousands()` from `hook::post`, which is private and stays private. Duplicated for the band pin
/// above for the same reason the header format is: the pin's job is to fail when the product's
/// rendering and this arithmetic stop agreeing.
fn thousands_for_test(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `bench/injected-errors/harness.mjs` hardcodes the Generic profile's three numbers. This is the
/// pin that stops them drifting apart.
///
/// The harness is JS and the profile lives in Rust, so it cannot read `ShapeOpts::for_profile`; it
/// carries `GENERIC_LINE_THRESHOLD = 200`, `GENERIC_BYTE_THRESHOLD = 16 KiB` and
/// `GENERIC_MAX_SHAPED_BYTES = 2048` as literals. It uses the first two to decide which fixtures may
/// be SCORED and the third to prove TRUNCATION ran, so all three being right is what makes its
/// numbers mean anything.
///
/// **Why this needs a pin rather than a comment, which is the non-obvious part.** Generic does not
/// state its own thresholds: `ShapeProfile::Generic => ShapeOpts { profile, ..base }`
/// (`crates/shape/src/opts.rs:152`) inherits them from `ShapeOpts::default()`. That default is also
/// the fallback for every other profile's unspecified fields, and it is where `max_shaped_bytes`
/// lives — **the value task 1.9b is scheduled to retune.** So someone can move Generic's eligibility
/// while editing `Default` for a completely unrelated reason, never having read the word "Generic".
///
/// The loud case is already covered: a mismatch usually trips the harness's `eligible !== changed`
/// liveness check and the run reports INVALID. The case this closes is the quiet one — a retune that
/// leaves all six fixtures on the same side of the new threshold changes which markers are scored
/// while producing no signal at all, and the half goes vacuous without anyone noticing.
/// **The pin now READS the harness, and that is the whole point of this revision (gap 21b).**
///
/// The previous version compared `ShapeOpts::for_profile(Generic)` against Rust-side *copies* of the
/// JS literals and never opened `harness.mjs`, so it bound one direction only. The failure it could
/// not catch is the likely one: task 1.9b retunes `opts.rs`, this test fails, and the implementer
/// updates the literals **in this file** — the natural reading of "the pin" — while the harness goes
/// stale and silently starts scoring the wrong fixtures. Reading the literals out of the harness
/// leaves nowhere else to edit. `every_markers_json_line_count_matches_its_capture` above establishes
/// the same file-reading pattern.
#[test]
fn the_generic_profile_still_matches_what_the_harness_hardcodes() {
    let src = harness_source();
    let generic = shape::ShapeOpts::for_profile(shape::ShapeProfile::Generic);
    for (what, got) in [
        ("GENERIC_LINE_THRESHOLD", generic.line_threshold),
        ("GENERIC_BYTE_THRESHOLD", generic.byte_threshold),
        ("GENERIC_MAX_SHAPED_BYTES", generic.max_shaped_bytes),
    ] {
        let harness = js_const(&src, what);
        assert_eq!(
            got, harness,
            "ShapeProfile::Generic's {what} is now {got}, but bench/injected-errors/harness.mjs \
             hardcodes {harness}. Generic inherits this from ShapeOpts::default(), so it can move \
             without anyone editing the Generic arm. Fix the number IN THE HARNESS — this test reads \
             it from there, so there is no literal here to update instead"
        );
    }
}

/// The shipping half of the harness needs EVERY profile's thresholds, not just Generic's, because it
/// runs each fixture under its real profile and has to know whether a PASSTHROUGH was legitimate
/// (gap 21). This pins `PROFILE_THRESHOLDS` against `ShapeOpts::for_profile` in both directions: the
/// table is parsed out of `harness.mjs`, every enum variant must appear in it with matching numbers,
/// and a table key that is not a real profile fails too.
#[test]
fn the_profile_table_still_matches_what_the_harness_hardcodes() {
    let table = harness_profile_table();
    for p in all_profiles() {
        let opts = shape::ShapeOpts::for_profile(p);
        let name = p.as_str();
        let entry = table.iter().find(|e| e.name == name).unwrap_or_else(|| {
            panic!(
                "ShapeProfile::{name} is missing from PROFILE_THRESHOLDS in \
                 bench/injected-errors/harness.mjs. The shipping half throws on a fixture whose \
                 profile is not in that table, so add it there"
            )
        });
        assert_eq!(
            (entry.lines, entry.bytes, entry.max_shaped),
            (
                opts.line_threshold,
                opts.byte_threshold,
                opts.max_shaped_bytes
            ),
            "profile {name}: harness.mjs's PROFILE_THRESHOLDS says \
             (lines {}, bytes {}, maxShaped {}) but ShapeOpts::for_profile says \
             (lines {}, bytes {}, maxShaped {}). Fix the numbers IN THE HARNESS — the shipping-path \
             liveness check uses them to decide whether an unshaped payload was over threshold, so \
             stale numbers turn a dead shaper back into a legitimate-looking PASSTHROUGH",
            entry.lines,
            entry.bytes,
            entry.max_shaped,
            opts.line_threshold,
            opts.byte_threshold,
            opts.max_shaped_bytes,
        );
        // The clamp, which 1.9b arms. The comparison above is against `max_shaped_bytes`, the RAW
        // field — but above Claude Code's persistence floor the product does not use that number: it
        // uses `effective_max_shaped_bytes`, which takes the min with `CC_PREVIEW_BYTES` because CC
        // re-cuts our reply to a preview there anyway.
        //
        // The harness carries ONE `maxShaped` per profile and bounds the budget with it in BOTH bands,
        // so the two must be the same number for that single constant to be valid. Today they are —
        // `min(2048, 2048)` — which makes this assertion inert, and is exactly why it has to be written
        // before it starts mattering rather than after. A 1.9b retune above 2,048 B splits them: the
        // raw field moves, the effective one stays pinned to the preview width, and the assertion
        // above would go on passing while the harness bounded an above-floor payload by a budget the
        // product never applies there. That direction is the dangerous one — a LARGER bound is a
        // weaker check, so the shipping half's cross-check would quietly stop catching a product
        // statement that is wrong at the real budget.
        //
        // A source-level assertion over the DECLARATION rather than a fixture in the affected band, on
        // purpose: no fixture in this corpus reaches the floor (the largest is 17,749 B), and one built
        // to reach it would be pinning the clamp through whatever else a 20 KB payload does to the
        // pipeline. This fails on the numbers themselves.
        let effective_above_floor =
            opts.effective_max_shaped_bytes(shape::opts::CC_PERSISTENCE_FLOOR_BYTES + 1);
        assert_eq!(
            entry.max_shaped, effective_above_floor,
            "profile {name}: harness.mjs bounds the budget with maxShaped={} in both bands, but above \
             the {} B persistence floor the product's effective budget is {} B ({} clamped to \
             CC_PREVIEW_BYTES={}). One constant cannot describe both bands any more — either this \
             retune has to keep max_shaped_bytes at or under the preview width, or the harness needs a \
             second number and the checks that use it have to say which band they mean",
            entry.max_shaped,
            shape::opts::CC_PERSISTENCE_FLOOR_BYTES,
            effective_above_floor,
            opts.max_shaped_bytes,
            shape::opts::CC_PREVIEW_BYTES,
        );
        // And the other band, so the pair is stated rather than half-stated: below the floor the model
        // receives what we return, so the raw field IS the budget there.
        assert_eq!(
            opts.effective_max_shaped_bytes(shape::opts::CC_PERSISTENCE_FLOOR_BYTES - 1),
            opts.max_shaped_bytes,
            "profile {name}: the budget below the persistence floor is no longer max_shaped_bytes, so \
             the harness's single maxShaped does not describe the lower band either"
        );
    }
    for entry in &table {
        assert!(
            all_profiles().iter().any(|p| p.as_str() == entry.name),
            "PROFILE_THRESHOLDS in harness.mjs has an entry {:?}, which is not any \
             ShapeProfile::as_str(). A fixture claiming that name would be looked up successfully \
             and measured against numbers no profile actually uses",
            entry.name
        );
    }
}

/// `markers.json`'s new `profile` field is a CLAIM about what `profile_of` returns, and the harness's
/// liveness check is only as sound as that claim. A wrong value does not fail anything in JS — it
/// just measures the fixture against the wrong thresholds, and the direction that hurts is a profile
/// with a *higher* threshold than the real one, which turns an over-threshold payload into a
/// legitimate-looking PASSTHROUGH. So the claim is checked against the real classifier here.
#[test]
fn every_fixture_profile_matches_the_real_classifier() {
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(injected_errors_dir().join("markers.json")).expect("markers.json"))
            .expect("markers.json parses");
    let fixtures = manifest["fixtures"].as_array().expect("fixtures array");
    assert!(
        !fixtures.is_empty(),
        "no fixtures in markers.json — this test would pass vacuously"
    );
    for fx in fixtures {
        let name = fx["name"].as_str().expect("fixture name");
        let command = fx["source-command"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: no `source-command`"));
        let claimed = fx["profile"].as_str().unwrap_or_else(|| {
            panic!(
                "{name}: no `profile` field. harness.mjs's shipping half needs it to know which \
                 thresholds applied before it can tell a legitimate PASSTHROUGH from a dead shaper"
            )
        });
        let actual = mfd::hook::profile::profile_of(command).as_str();
        assert_eq!(
            actual, claimed,
            "{name}: markers.json claims profile {claimed:?}, but profile_of({command:?}) returns \
             {actual:?}"
        );
    }
}

/// The last JS-side constant the harness had left unpinned, and the one whose drift would defeat the
/// liveness guard it feeds.
///
/// `harness.mjs`'s `MIN_LINES` mirrors `crates/shape/src/stages/truncate.rs`'s private
/// `const MIN_LINES: usize = 3`. Both the shipping-path liveness guard and the Generic half's
/// NOT SCORED branch exempt payloads under it, so the two numbers disagreeing is not a cosmetic drift:
///
/// * LOWERED (3 -> 2) — the harness keeps exempting at `>= 3`, so a dead shaper on a **two-line**
///   over-threshold payload is exempted and printed as "passthrough is by design". That is exactly the
///   fixture class gap 21c anticipates someone adding, and the guard would be blind to it.
/// * RAISED (3 -> 5) — a legitimately unshaped three- or four-line payload false-ERRORs the half to
///   INVALID with a message pointing at the shaper.
///
/// The constant is **private and stays private**: this test regexes it out of the source, exactly as
/// the pins above regex `harness.mjs`, so nothing under `crates/*/src` has to change to be pinned. The
/// cost of that choice, stated rather than hidden: this reads the *text* of a `const` declaration, so
/// it would not follow the value if someone made it computed rather than literal — in which case
/// `int_expr` panics with the expression it could not read rather than passing quietly.
#[test]
fn truncates_min_lines_still_matches_what_the_harness_hardcodes() {
    let product = rust_const_usize(&truncate_source(), "MIN_LINES");
    let harness = js_const(&harness_source(), "MIN_LINES");
    assert_eq!(
        product, harness,
        "truncate.rs's MIN_LINES is {product}, but bench/injected-errors/harness.mjs hardcodes \
         {harness}. Both liveness halves exempt payloads under that many lines because truncation \
         refuses to cut them; if the two disagree, the exemption either hides a dead shaper on a \
         payload truncation WOULD have cut, or false-ERRORs a payload it legitimately would not"
    );
}

/// The `decline_reason` vocabulary, pinned against the harness table that reads it — in both
/// directions, and with no permissive default on either side.
///
/// This is the shape the brief pointed at: markers.json's `profile` field is the one member of this
/// family nobody has ever had to fix, because the claim is **stated in data and verified against the
/// real product by a test** rather than reimplemented. `DECLINE_REASON_BODY_BUDGET` in
/// `bench/injected-errors/harness.mjs` is that pattern applied to the refusal taxonomy: the harness
/// declares what each reason means for the body budget, and this test proves the declaration covers
/// exactly what `post.rs` can emit.
///
/// **Both directions matter, and they fail differently.** A reason the product gains and the harness
/// has not mapped would reach the shipping half's `undefined` branch — which reports it as an ERROR
/// rather than guessing, so that direction is caught at runtime too; pinning it here means it is
/// caught by `cargo test` instead of the next time someone runs a Node script by hand. A reason the
/// harness lists that the product cannot emit is the worse one and has no runtime signal at all: it
/// is a verdict sitting in a table waiting for a string that never arrives, which is a decision the
/// harness believes it is making and is not.
///
/// The verdict words are checked too. `"within"` and `"over"` drive opposite branches, and
/// `"no-shaping-path"` is itself an error when met on the success event — a typo in one of them would
/// land in the `undefined` branch for every fixture and turn the whole half INVALID, which is loud but
/// wastes a run.
#[test]
fn the_decline_reason_vocabulary_still_matches_what_the_harness_hardcodes() {
    let product = declared_decline_reasons();
    let harness = harness_decline_table();
    for reason in &product {
        assert!(
            harness.iter().any(|(name, _)| name == reason),
            "post.rs's `mod decline` declares {reason:?}, which is missing from \
             DECLINE_REASON_BODY_BUDGET in bench/injected-errors/harness.mjs. Add it there with the \
             verdict its body-budget measurement implies — the shipping half cannot tell a legitimate \
             passthrough from a dead truncation stage for a reason it has no entry for"
        );
    }
    for (name, verdict) in &harness {
        assert!(
            product.contains(name),
            "DECLINE_REASON_BODY_BUDGET in harness.mjs maps {name:?}, which post.rs's `mod decline` \
             does not declare. Nothing can ever emit it, so that entry is a verdict the harness \
             believes it is applying and never will — and unlike the opposite direction there is no \
             runtime signal for it"
        );
        assert!(
            matches!(
                verdict.as_str(),
                "within" | "over-attributable" | "over-unattributable" | "no-shaping-path"
            ),
            "DECLINE_REASON_BODY_BUDGET maps {name:?} to {verdict:?}, which is not one of \
             \"within\" / \"over-attributable\" / \"over-unattributable\" / \"no-shaping-path\". The \
             shipping half branches on those four words, so anything else falls into its \
             unknown-reason branch for every fixture. Note the over-* split is not cosmetic: \
             \"attributable\" means shape() returned the input byte for byte, which is the only \
             condition under which the harness's own line count describes what truncate saw"
        );
        assert_meaning_matches_the_name(name, verdict);
    }
}

/// The reasons deliberately outside the `_within_budget` / `_over_budget` convention, each with the
/// verdict it must carry.
///
/// Exempt from the SUFFIX rule, NOT from having a meaning checked. `event_append_only` is the
/// `PostToolUseFailure` path, where `updatedToolOutput` is ignored and there was never a reply to
/// withhold — no body exists, so there is no budget for a suffix to describe, which is why it is
/// here and why its verdict is the one word that is not about a budget at all.
///
/// A LIST rather than `if neither suffix { skip }`, because that skip is the hole this closes. See
/// [`assert_meaning_matches_the_name`]'s final arm.
const SUFFIXLESS_DECLINE_REASONS: &[(&str, &str)] = &[("event_append_only", "no-shaping-path")];

/// The half of the pin that a spell-checker cannot pass: the verdict must mean what the reason's
/// own NAME already says, not merely be one of the four legal words.
///
/// # The hole this closes, measured
///
/// Every assert above this one is a set comparison. Both directions of the name check pass, and the
/// word check passes, if `unchanged_over_budget` is remapped from `"over-attributable"` to
/// `"within"` — the table still lists exactly the six declared reasons and still uses only legal
/// words. `cargo test` stays green while the shipping half prints, about a payload it never shaped,
/// that the "shaped body was WITHIN the budget". That is the exact falsehood the `decline_reason`
/// field was added to remove, restored by editing one word in the reader.
///
/// # Why the name is a sound source of truth here, and not a second table
///
/// Both halves below read facts `post.rs` states in the constant's own identifier, at the site that
/// returns it:
///
/// * **Budget.** `shape_within_budget` picks between the `_within_budget` and `_over_budget` member
///   of a pair by measuring `combined.len() <= body_budget` (`post.rs:330-334`) or
///   `body.len() <= body_budget` (`:363`, read into `NOT_SMALLER_BODY_*`). The suffix IS that
///   measurement, so a `_over_budget` reason mapped to `"within"` contradicts the product rather
///   than merely disagreeing with a convention.
/// * **Attributability.** The `unchanged_*` pair is returned under exactly one condition —
///   `!shaped.truncated`, i.e. `shape()` gave back the input byte for byte (`post.rs:327`). Every
///   other reason is reached only after that branch did not fire, so its bytes DID change. That is
///   precisely the attributable/unattributable distinction: "attributable" is defined as `shape()`
///   returning the input unchanged, which is what lets the harness's own `rawLines` describe what
///   `truncate` saw.
///
/// # What was tried instead and rejected, with the measurement
///
/// The brief proposed deriving attributability from the committed envelope as
/// `truncated == false && bytes_shaped == bytes_raw`. It does not hold, and it does not fail safe:
/// on a decline `bytes_shaped` is `combined.len()` by design (`post.rs:668` — the field reports what
/// the model actually receives, and on passthrough the model receives the original in full), so
/// `bytes_shaped == bytes_raw` is true for EVERY decline regardless of what `shape()` did inside.
/// Measured on this tree's release binary: a 700-line SGR payload under `curl -s api | jq -c .`
/// declined `reply_over_budget` — an `over-unattributable` reason whose bytes `ansi::strip`
/// definitively changed — and committed `bytes_raw: 32801, bytes_shaped: 32801`. The proposed rule
/// would have called it attributable and false-failed a healthy binary.
///
/// # One of the three branches below is currently subsumed, and that is deliberate
///
/// No mutation can fail the `_over_budget` => `over-*` check without also failing the
/// attributable/unattributable check under it, because the latter's expected value is always an
/// `over-*` word. Kept anyway, and the order matters: it fires first, so the reviewer's mutation
/// gets the diagnosis that is actually true of it (the budget word is wrong) rather than a
/// downstream one about attributability. It is also the weaker and more durable claim — the
/// attributability rule rests on `unchanged_*` being the only reason class returned before
/// `shape()`'s verdict is read, and a future reason declining EARLIER than `shape_within_budget`
/// would break that premise while leaving the budget suffix meaningful. If that day comes, the
/// specific rule can be revised without leaving the general one uncovered.
///
/// Reproducing the real signal out of process is not available either: `shaped.truncated` is
/// computed against `body_budget`, which is the profile budget minus a header reserve whose width
/// depends on the `tool_use_id` — the one number `mod decline` documents as underivable from
/// outside. So the name is the strongest honest source, and it is the product's own statement.
fn assert_meaning_matches_the_name(name: &str, verdict: &str) {
    if name.ends_with("_within_budget") {
        assert_eq!(
            verdict, "within",
            "DECLINE_REASON_BODY_BUDGET maps {name:?} to {verdict:?}. The `_within_budget` suffix is \
             post.rs's own measurement that the text reaching framing fit the body budget, so any \
             other verdict makes the harness report the opposite of what the product measured — and \
             an `over-*` verdict here routes a benign passthrough into the liveness-ERROR branch"
        );
    }
    else if name.ends_with("_over_budget") {
        assert!(
            verdict.starts_with("over-"),
            "DECLINE_REASON_BODY_BUDGET maps {name:?} to {verdict:?}. The `_over_budget` suffix is \
             post.rs's own measurement that the body did NOT fit its budget, so a {verdict:?} \
             verdict makes the shipping half print that a body it never shaped was within budget — \
             the exact falsehood `decline_reason` exists to remove, and it is silent: the run stays \
             green on unrelated nets while the sentence is false"
        );
        // `unchanged_*` is returned under `!shaped.truncated` and nothing else; every other reason
        // is downstream of that branch not firing.
        let expected = if name.starts_with("unchanged_") {
            "over-attributable"
        } else {
            "over-unattributable"
        };
        assert_eq!(
            verdict, expected,
            "DECLINE_REASON_BODY_BUDGET maps {name:?} to {verdict:?}, but post.rs reaches it with \
             shape() output that is {} the input, so the harness's own rawLines {} describe what \
             truncate saw. Swapping the two over-* words is silent in both directions: \
             over-attributable wrongly claims this file's line count applies (it can then ERROR a \
             healthy binary on a MIN_LINES refusal counted post-compression), and \
             over-unattributable wrongly gives up coverage the harness really does have",
            if expected == "over-attributable" {
                "byte-for-byte identical to"
            } else {
                "different from"
            },
            if expected == "over-attributable" {
                "does"
            } else {
                "does not"
            }
        );
    }
    // NEITHER SUFFIX, and this arm is the finding that put it here.
    //
    // The two arms above were written as independent `if`s, so a reason carrying neither suffix fell
    // through both and got NO meaning check at all — while every other assert in the pin passed,
    // because they are set and legal-word comparisons and a remapped exempt reason violates neither.
    // Measured: remapping `event_append_only` from "no-shaping-path" to "within" left the entire
    // vocabulary pin GREEN at exit 0. At runtime that word turns a product-MIS-WIRING report — a
    // `no-shaping-path` reason met on a PostToolUse success event, which post.rs cannot legitimately
    // emit — into a benign PASSTHROUGH printing "the shaped body was WITHIN the budget". Same
    // sentence, same silence, same class as the mutation this whole helper was added to catch; the
    // helper simply had a door in the back.
    //
    // So the exemption is a LIST and not a fall-through. A future reason outside the convention has
    // to be exempted CONSCIOUSLY — with its verdict written down beside it, which is what keeps
    // "exempt from the suffix rule" from quietly becoming "exempt from having a meaning".
    else {
        let (_, expected) = *SUFFIXLESS_DECLINE_REASONS
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| {
                panic!(
                    "post.rs declares the decline reason {name:?}, which carries neither the \
                     `_within_budget` nor the `_over_budget` suffix and is not in \
                     SUFFIXLESS_DECLINE_REASONS. Nothing here would check what its verdict MEANS, \
                     and the other asserts in this pin cannot: they compare the two name sets and \
                     the four legal words, and a wrong verdict on this reason violates neither. Add \
                     it to that list with the verdict it must carry, or give it a name whose suffix \
                     states the budget measurement"
                )
            });
        assert_eq!(
            verdict, expected,
            "DECLINE_REASON_BODY_BUDGET maps {name:?} to {verdict:?}; SUFFIXLESS_DECLINE_REASONS \
             pins it to {expected:?}. This reason has no body and therefore no budget, so a \
             budget verdict on it is not a near-miss — it converts a report the shipping half is \
             supposed to treat as a PRODUCT MIS-WIRING into a benign passthrough, and prints a \
             sentence about a shaped body on a path where no body was ever produced"
        );
    }
}

/// Parse `const DECLINE_REASON_BODY_BUDGET = { … };` out of the harness.
///
/// Strict for the same reason [`harness_profile_table`] is: a parser that skipped lines it did not
/// understand would silently stop pinning an entry someone reformatted, and quiet vacuity is the
/// failure mode this whole family of pins exists to remove.
fn harness_decline_table() -> Vec<(String, String)> {
    let src = harness_source();
    let open = "\nconst DECLINE_REASON_BODY_BUDGET = {";
    assert_eq!(
        src.matches(open).count(),
        1,
        "expected exactly one `const DECLINE_REASON_BODY_BUDGET = {{` in harness.mjs"
    );
    let after = &src[src.find(open).unwrap() + open.len()..];
    let close = after
        .find("\n};")
        .expect("no `\n};` closing DECLINE_REASON_BODY_BUDGET in harness.mjs");
    let mut out = Vec::new();
    for line in after[..close].lines() {
        let line = line.split("//").next().unwrap_or(line).trim();
        if line.is_empty() {
            continue;
        }
        let (name, rest) = line
            .split_once(':')
            .unwrap_or_else(|| panic!("cannot parse DECLINE_REASON_BODY_BUDGET entry {line:?}"));
        let verdict = rest
            .trim()
            .trim_end_matches(',')
            .trim()
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or_else(|| {
                panic!("DECLINE_REASON_BODY_BUDGET entry {line:?} has no quoted verdict")
            });
        out.push((name.trim().to_string(), verdict.to_string()));
    }
    assert!(
        !out.is_empty(),
        "DECLINE_REASON_BODY_BUDGET parsed to zero entries — this test would pass vacuously"
    );
    out
}

/// `crates/shape/src/stages/truncate.rs`, for the pin above.
fn truncate_source() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("shape")
        .join("src")
        .join("stages")
        .join("truncate.rs");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// One `const NAME: usize = <expr>;` from Rust source. The expression grammar is the same one
/// [`int_expr`] reads on the JS side, so `3` and `4 * 1024` both work.
fn rust_const_usize(src: &str, name: &str) -> usize {
    let needle = format!("\nconst {name}: usize = ");
    assert_eq!(
        src.matches(&needle).count(),
        1,
        "expected exactly one `const {name}: usize = …;` in the Rust source — a rename or a second \
         declaration would make this pin read the wrong one"
    );
    let from = src.find(&needle).unwrap() + needle.len();
    let rest = &src[from..];
    let end = rest
        .find(';')
        .unwrap_or_else(|| panic!("no `;` after `const {name}: usize =`"));
    int_expr(&rest[..end], name)
}

/// `bench/injected-errors/`, shared by the manifest-reading tests here.
fn injected_errors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bench")
        .join("injected-errors")
}

/// The harness's own source, so the pins above compare against what it will really run.
fn harness_source() -> String {
    let path = injected_errors_dir().join("harness.mjs");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// One `const NAME = <expr>;` from the harness, where `<expr>` is an integer or a product of
/// integers (`16 * 1024`). Products are supported so the harness can keep writing its byte
/// thresholds the readable way rather than as pre-multiplied magic numbers.
fn js_const(src: &str, name: &str) -> usize {
    let needle = format!("\nconst {name} = ");
    assert_eq!(
        src.matches(&needle).count(),
        1,
        "expected exactly one `const {name} = …;` in harness.mjs"
    );
    let from = src.find(&needle).unwrap() + needle.len();
    let rest = &src[from..];
    let end = rest
        .find(';')
        .unwrap_or_else(|| panic!("no `;` after `const {name} =` in harness.mjs"));
    int_expr(&rest[..end], name)
}

/// An integer, or a product of integers. Both languages here write their thresholds the same readable
/// way (`16 * 1024`, `20 * 1024`), so one reader serves the JS constants and the Rust one.
fn int_expr(expr: &str, what: &str) -> usize {
    expr.split('*')
        .map(|part| {
            part.trim().parse::<usize>().unwrap_or_else(|_| {
                panic!("{what}: cannot read {expr:?} in harness.mjs as an integer or a product of integers")
            })
        })
        .product()
}

struct HarnessProfileEntry {
    name: String,
    lines: usize,
    bytes: usize,
    max_shaped: usize,
}

/// Parse `const PROFILE_THRESHOLDS = { … };` out of the harness.
///
/// Deliberately strict rather than tolerant: every non-blank, non-comment line inside the object
/// must be exactly one `"name": { lines: A, bytes: B, maxShaped: C },` entry, and anything else
/// panics. A parser that skipped what it did not understand would silently stop pinning an entry
/// someone reformatted, which is the same class of quiet vacuity this pin exists to close.
fn harness_profile_table() -> Vec<HarnessProfileEntry> {
    let src = harness_source();
    let open = "\nconst PROFILE_THRESHOLDS = {";
    assert_eq!(
        src.matches(open).count(),
        1,
        "expected exactly one `const PROFILE_THRESHOLDS = {{` in harness.mjs"
    );
    let after = &src[src.find(open).unwrap() + open.len()..];
    let close = after
        .find("\n};")
        .expect("no `\n};` closing PROFILE_THRESHOLDS in harness.mjs");
    let mut out = Vec::new();
    for line in after[..close].lines() {
        // A trailing `// …` is stripped rather than rejected. No profile name contains `//`, and the
        // alternative was measured to be worse than strict: annotating an entry produced a "cannot
        // parse" panic in place of the threshold mismatch the reader was actually looking for.
        let line = line.split("//").next().unwrap_or(line).trim();
        if line.is_empty() {
            continue;
        }
        let entry = parse_profile_entry(line)
            .unwrap_or_else(|| panic!("cannot parse PROFILE_THRESHOLDS entry {line:?}"));
        out.push(entry);
    }
    assert!(
        !out.is_empty(),
        "PROFILE_THRESHOLDS parsed to zero entries — this test would pass vacuously"
    );
    out
}

/// `"name": { lines: A, bytes: B, maxShaped: C },` — the one shape the table is allowed to use.
fn parse_profile_entry(line: &str) -> Option<HarnessProfileEntry> {
    let (key, rest) = line.strip_prefix('"')?.split_once('"')?;
    let body = rest.trim_start().strip_prefix(':')?.trim();
    let body = body
        .strip_suffix(',')
        .unwrap_or(body)
        .trim()
        .strip_prefix('{')?
        .strip_suffix('}')?;
    let mut lines = None;
    let mut bytes = None;
    let mut max_shaped = None;
    for field in body.split(',') {
        let (k, v) = field.split_once(':')?;
        let value = int_expr(v, k.trim());
        match k.trim() {
            "lines" => lines = Some(value),
            "bytes" => bytes = Some(value),
            "maxShaped" => max_shaped = Some(value),
            _ => return None,
        }
    }
    Some(HarnessProfileEntry {
        name: key.to_string(),
        lines: lines?,
        bytes: bytes?,
        max_shaped: max_shaped?,
    })
}

/// Every `ShapeProfile`, walked as a chain so a new variant cannot escape the pins above.
///
/// `crates/shape`'s own `opts.rs` tests use exactly this pattern and explain why: a hand-maintained
/// array guarded by a length assertion compares two hardcoded numbers and enforces nothing, whereas
/// the exhaustive match in [`next_profile`] fails to COMPILE when a variant is added, and the arm the
/// author is then forced to write is the same edit that splices it into this list. That chain lives
/// in a `#[cfg(test)]` module of another crate and cannot be reached from here, so it is mirrored.
fn all_profiles() -> Vec<shape::ShapeProfile> {
    let mut v = vec![shape::ShapeProfile::PackageManagerInstall];
    while let Some(next) = next_profile(*v.last().unwrap()) {
        assert!(
            !v.contains(&next),
            "next_profile() cycles at {}; the chain must be a line, not a loop",
            next.as_str()
        );
        v.push(next);
    }
    v
}

/// The successor of `p` in canonical order, or `None` at the end of the chain.
fn next_profile(p: shape::ShapeProfile) -> Option<shape::ShapeProfile> {
    use shape::ShapeProfile::*;
    match p {
        PackageManagerInstall => Some(ContainerBuild),
        ContainerBuild => Some(TestRunnerFailure),
        TestRunnerFailure => Some(VcsLog),
        VcsLog => Some(CompilerBuildVerbose),
        CompilerBuildVerbose => Some(GenericNoisyOther),
        GenericNoisyOther => Some(Generic),
        Generic => None,
    }
}
