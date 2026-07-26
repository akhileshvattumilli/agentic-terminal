//! Task 1.0 — the PostToolUse payload contract, pinned against live captures.
//!
//! Every fixture here was captured from a real Claude Code session (2.1.220) — all of them by
//! the task-1.0 probe harness in `probes/`, except `post-payload-sample.json`, which is the
//! pre-1.0 capture from task 0.5 with its paths sanitized (hence its placeholder `C:\repo` cwd).
//! The point of these tests is that a Claude Code upgrade which changes
//! the payload shape breaks a test on someone's machine instead of silently changing what
//! Manifold stores or shapes in production. `docs/l2-payload-contract.md` records the
//! observations and what each one obliges the implementation to do.
//!
//! These are contract assertions, not behavior tests: they assert what the PLATFORM sends, so
//! they deliberately do not exercise `hook::post`. The 0.5 behavior tests live in `post_0_5.rs`
//! and are unaffected.

use serde_json::Value;

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {path}: {e}"))
}

/// The subset of PostToolUse fields `mfd` is allowed to rely on unconditionally.
///
/// This is a deliberately conservative choice, not an exhaustive census: `prompt_id`,
/// `permission_mode`, `effort` and `duration_ms` also appeared on every committed fixture, but
/// none of them is load-bearing, so none is depended on. Keeping the rely-on set to what the
/// implementation actually needs means a CC release that drops an incidental field is a
/// non-event rather than a broken hook.
const REQUIRED_TOP_LEVEL: &[&str] = &[
    "session_id",
    "transcript_path",
    "cwd",
    "hook_event_name",
    "tool_name",
    "tool_input",
    "tool_response",
    "tool_use_id",
];

const REQUIRED_RESPONSE: &[&str] = &[
    "stdout",
    "stderr",
    "interrupted",
    "isImage",
    "noOutputExpected",
];

#[test]
fn every_fixture_carries_the_required_field_set() {
    for name in [
        "post-payload-sample.json",
        "post-payload-large.json",
        "post-payload-stderr-only.json",
        "post-payload-background.json",
    ] {
        let p = fixture(name);
        for field in REQUIRED_TOP_LEVEL {
            assert!(p.get(field).is_some(), "{name}: missing top-level `{field}`");
        }
        assert_eq!(p["hook_event_name"], "PostToolUse", "{name}");
        assert_eq!(p["tool_name"], "Bash", "{name}");

        let r = p["tool_response"]
            .as_object()
            .unwrap_or_else(|| panic!("{name}: tool_response is not an object"));
        for field in REQUIRED_RESPONSE {
            assert!(r.contains_key(*field), "{name}: missing tool_response.`{field}`");
        }
        // The whole reason `hook post` returns the response OBJECT with only text fields
        // replaced: both stream fields are strings, and the object carries fields we do not
        // understand and must not drop.
        assert!(r["stdout"].is_string(), "{name}: stdout is not a string");
        assert!(r["stderr"].is_string(), "{name}: stderr is not a string");
    }
}

/// P1. Above the persistence threshold CC hands the hook a hard-clamped 30,000-char `stdout`
/// and, separately, the path to the complete output it saved itself.
///
/// The clamp is what bounds the store's fidelity. The two `persisted*` fields are UNDOCUMENTED
/// and absent from the pre-1.0 capture, so nothing may depend on them without a present-check —
/// this test pins that they existed on 2.1.220 so their disappearance is visible.
#[test]
fn p1_large_output_is_clamped_and_separately_persisted() {
    let p = fixture("post-payload-large.json");
    let r = &p["tool_response"];

    assert_eq!(
        r["stdout"].as_str().unwrap().chars().count(),
        30_000,
        "the inline stdout clamp moved off 30,000 chars"
    );

    let persisted_size = r["persistedOutputSize"].as_u64().expect("persistedOutputSize");
    assert!(
        persisted_size > 30_000,
        "a persisted output smaller than the clamp makes no sense: {persisted_size}"
    );
    assert!(
        r["persistedOutputPath"].as_str().is_some_and(|s| !s.is_empty()),
        "persistedOutputPath missing or empty"
    );

    // Head-truncation, not middle-elision: the surviving lines are a contiguous prefix.
    let stdout = r["stdout"].as_str().unwrap();
    assert!(stdout.starts_with("L000000:"), "capture no longer starts at line 0");
    assert!(
        !stdout.contains("L001999:"),
        "the final emitted line survived — the output was NOT truncated"
    );
}

/// P1 (corollary). CC folds the child's stderr into `stdout`; the `stderr` field is empty even
/// for a command that wrote exclusively to stderr.
///
/// This is why the buffer store cannot assume two independently-populated streams: on this CC
/// version there is only ever one populated stream to persist.
#[test]
fn p1_stderr_is_folded_into_stdout() {
    let p = fixture("post-payload-stderr-only.json");
    let r = &p["tool_response"];

    assert_eq!(r["stderr"].as_str().unwrap(), "", "stderr became populated");
    let stdout = r["stdout"].as_str().unwrap();
    assert!(
        stdout.contains("L000000:"),
        "stderr-written content is no longer folded into stdout"
    );
    assert!(
        stdout.contains("EMIT-TOTAL-BYTES="),
        "the emitter's stderr trailer is no longer in stdout"
    );
}

/// P3. A background launch fires the hook immediately with empty output and a task id.
///
/// `hook post` must recognize this shape and pass through WITHOUT writing a buffer: a store full
/// of zero-byte buffers would corrupt `list_recent` and the pruning floor. The detection key is
/// the `backgroundTaskId` field, not the tool name — the poll tool on 2.1.220 is `TaskOutput`,
/// not the `BashOutput` the roadmap named.
#[test]
fn p3_background_launch_has_empty_output_and_a_task_id() {
    let p = fixture("post-payload-background.json");
    let r = &p["tool_response"];

    assert_eq!(p["tool_input"]["run_in_background"], true);
    assert_eq!(r["stdout"].as_str().unwrap(), "");
    assert_eq!(r["stderr"].as_str().unwrap(), "");
    assert!(
        r["backgroundTaskId"].as_str().is_some_and(|s| !s.is_empty()),
        "backgroundTaskId missing — the background-launch detection key is gone"
    );
}

/// P5/P7. The success/failure partition, which is what makes `exit` derivable at all.
///
/// PostToolUse is success-only: it never fires for a non-zero-exit command, so its arrival is
/// itself the observation that the command exited 0. Failures route to `PostToolUseFailure`,
/// which carries the code in `error`. Between the two events the exit status is always known,
/// which is why the envelope populates `exit` with `exit_source: "observed"` on both paths
/// rather than falling back to ruling (a)'s `null`.
///
/// This test pins the success half: no exit-like field on a success payload (none is needed —
/// the event itself carries the information) and no `error` field either, since an `error` on a
/// PostToolUse payload would mean the partition had broken.
#[test]
fn p5_success_payloads_carry_no_exit_field_because_the_event_implies_zero() {
    for name in [
        "post-payload-sample.json",
        "post-payload-large.json",
        "post-payload-stderr-only.json",
        "post-payload-background.json",
    ] {
        let p = fixture(name);
        for candidate in ["exit", "exitCode", "exit_code", "status", "code"] {
            assert!(
                p.get(candidate).is_none(),
                "{name}: top-level `{candidate}` appeared — an exit source may now exist"
            );
            assert!(
                p["tool_response"].get(candidate).is_none(),
                "{name}: tool_response.`{candidate}` appeared — an exit source may now exist"
            );
        }
        // `is_error` is a transcript-level field, not a payload field. Assert it stays absent so
        // nobody reaches for it as an exit proxy without re-probing.
        assert!(p["tool_response"].get("is_error").is_none(), "{name}");
        // An `error` here would mean a failure reached PostToolUse — the partition broken.
        assert!(p.get("error").is_none(), "{name}: a failure reached PostToolUse");
    }
}

/// P7. `PostToolUseFailure` is the failure half of the partition, and it looks nothing like a
/// PostToolUse payload: there is no `tool_response` at all, only a combined `error` string.
///
/// The exit code is the first line, formatted `Exit code N`. That is a *string* contract, which
/// is exactly the kind of thing a CC release breaks silently, so it is pinned here.
#[test]
fn p7_failure_payload_carries_error_with_a_parseable_exit_code() {
    for (name, expected_code) in [
        ("post-failure-payload-small.json", 4),
        ("post-failure-payload-large.json", 5),
    ] {
        let p = fixture(name);

        assert_eq!(p["hook_event_name"], "PostToolUseFailure", "{name}");
        assert_eq!(p["tool_name"], "Bash", "{name}");
        assert!(
            p.get("tool_response").is_none(),
            "{name}: a tool_response appeared — the failure payload may now carry streams"
        );
        // Present and false for an ordinary failure; very likely how an interrupt surfaces.
        assert_eq!(p["is_interrupt"], false, "{name}");

        let error = p["error"].as_str().unwrap_or_else(|| panic!("{name}: error not a string"));
        let first_line = error.lines().next().unwrap_or_default();
        assert_eq!(
            first_line,
            format!("Exit code {expected_code}"),
            "{name}: the `Exit code N` first-line format changed — exit parsing is broken"
        );
        // The SHIPPING parser, not a copy of it. Pinning the format against a live fixture is
        // only worth anything if the thing being pinned is the code that actually runs.
        assert_eq!(
            protocol::envelope::parse_exit_code(error),
            Some(expected_code),
            "{name}: exit-code parse failed"
        );
    }
}

/// The degraded branch, which an interrupted command is expected to take: unparseable means
/// `None`, and the envelope then records `exit: null` with `ExitSource::Unavailable` rather than
/// inventing a code.
#[test]
fn an_unrecognized_error_first_line_yields_no_exit_code() {
    for error in [
        "Command was interrupted by the user",
        "",
        "exit code 3",           // wrong case
        "Exit code",             // no number
        "Exit code abc",         // not a number
        "prefix\nExit code 3",   // not the FIRST line
    ] {
        assert_eq!(
            protocol::envelope::parse_exit_code(error),
            None,
            "should not have parsed an exit code from {error:?}"
        );
    }
}

/// P7. The child's combined output rides along in `error` — both streams, no separation.
///
/// Small failures carry it whole. Large ones are middle-elided to ~10 KB with an explicit
/// marker, and — unlike the success path — nothing is persisted, so those bytes are gone for
/// everyone. The store can only ever hold what it was handed here.
#[test]
fn p7_failure_error_carries_combined_output_and_is_elided_when_large() {
    let small = fixture("post-failure-payload-small.json");
    let error = small["error"].as_str().unwrap();
    assert!(error.contains("P5-STDOUT-LINE"), "child stdout missing from error");
    assert!(error.contains("P5-STDERR-LINE"), "child stderr missing from error");

    let large = fixture("post-failure-payload-large.json");
    let error = large["error"].as_str().unwrap();
    assert!(
        error.contains("characters truncated"),
        "the middle-elision marker changed — large-failure truncation is no longer self-describing"
    );
    assert!(
        error.chars().count() < 30_000,
        "the failure error field is no longer capped well below the success clamp"
    );
    // No recovery path on failures: CC persists nothing here.
    assert!(large.get("persistedOutputPath").is_none());
    assert!(
        large["error"].as_str().unwrap().find("<persisted-output>").is_none(),
        "failures gained a persisted-output wrapper — recovery may now be possible"
    );
}

/// `duration_ms` measures CC's TOOL call, not the child process's runtime.
///
/// The committed fixtures show the gap directly: `post-payload-sample.json` reports **2,354 ms**
/// for a `git log --oneline -20` producing 84 bytes, while `post-payload-large.json` reports
/// **3,316 ms** for a command emitting 104 KB. The times do not track the work; they track the
/// tool call around it. This is why `envelope.rs` must not relabel the field as a child runtime.
#[test]
fn duration_ms_is_tool_scoped_not_child_runtime() {
    let sample = fixture("post-payload-sample.json");
    let small_output_ms = sample["duration_ms"].as_u64().expect("sample duration_ms");
    assert_eq!(sample["tool_response"]["stdout"].as_str().unwrap().len(), 84);

    let large = fixture("post-payload-large.json");
    let large_output_ms = large["duration_ms"].as_u64().expect("large duration_ms");

    // An 84-byte result taking the same order of magnitude as a 104 KB one is the evidence.
    assert!(small_output_ms > 1_000, "sample was {small_output_ms} ms");
    assert!(
        large_output_ms < small_output_ms * 10,
        "a 104 KB command at {large_output_ms} ms vs an 84-byte one at {small_output_ms} ms \
         no longer shows the field is tool-scoped"
    );
}
