//! 1.4e — the error/failure-signal detector that biases truncation.
//!
//! **What this is actually for (P7 risk inversion).** Manifold structurally cannot drop a line
//! from a *failing* command: failures arrive on `PostToolUseFailure`, whose only mutation channel
//! adds. So the classic fear — "truncation swallowed the error from my failed build" — is
//! impossible by construction, not by test. The class that remains genuinely at risk, and the one
//! this detector exists for, is **error content inside SUCCESSFUL (zero-exit) output**: a failing
//! test behind a zero-exit wrapper script, compiler warnings in a build that returned 0, a linter
//! that reports problems and exits clean, a retry loop whose first attempts failed.
//!
//! **Deny-by-default.** Every rule below is *structurally anchored* — at the start of the line's
//! trimmed body, or on a shape (a digit run followed by a specific word, a `: error:` position
//! prefix) that a passing log does not produce incidentally. No rule is a bare substring search
//! for "error"/"fail", because the benign corpus proves why: every `cargo build` line in
//! `bench/benign/cargo-build-clean` carries rustc's own `--error-format=json` flag, and
//! `bench/benign/git-log-clean` contains the commit subject "kill-switch, fail-open". A
//! word-boundary keyword detector flags both. The bar is precision ≥95%, and the only way to hold
//! it is to require the *position*, not just the word.
//!
//! **No regex.** `crates/shape`'s manifest is frozen (task 1.3f) and the `regex` crate is not a
//! dependency; adding one would mean editing a shared manifest. Every rule is hand-rolled byte
//! matching over `memchr`, which is already a dependency. That is also why the JS port in
//! `bench/injected-errors/harness.mjs` is a manual port rather than a shared pattern table — see
//! the note there.
//!
//! Operates on raw bytes, never `String`: a build log with a stray invalid UTF-8 byte must
//! classify the same as any other, not panic.

/// Lines of context kept immediately *before* a detected error line. One is enough to carry the
/// "which thing was running" line that usually precedes a failure announcement.
pub const CONTEXT_BEFORE: usize = 1;

/// Lines of context kept immediately *after* a detected error line. Two catches the common
/// `expected: … / actual: …` and `left: … / right: …` pairs that follow an assertion failure
/// without the detector needing to understand either format.
///
/// Both windows are deliberately small: every context line is charged against
/// `ShapeOpts::max_shaped_bytes`, which P2 measured at ~2 KB. A generous window would spend the
/// whole budget on decoration around the errors it was supposed to make room for. Tuning these
/// per profile belongs to 1.5, not here.
pub const CONTEXT_AFTER: usize = 2;

/// True if `line` carries an error/failure signal. `line` may include its trailing `\n`/`\r\n`
/// and any leading indentation; both are stripped before matching.
pub fn is_error_line(line: &[u8]) -> bool {
    let body = body_of(line);
    if body.is_empty() {
        return false;
    }

    severity_prefix(body)
        || uppercase_fail_prefix(body)
        || rust_test_failure(body)
        || nonzero_failure_count(body)
        || failure_glyph(body)
        || panic_or_traceback(body)
        || assertion_failure(body)
        || cargo_failure_section(body)
        || typed_exception(body)
        || compiler_position_prefix(body)
        || build_solve_failure(body)
        || shell_failure(body)
}

/// Strip the trailing line ending and leading horizontal whitespace, leaving the line's content.
fn body_of(line: &[u8]) -> &[u8] {
    let mut end = line.len();
    while end > 0 && (line[end - 1] == b'\n' || line[end - 1] == b'\r') {
        end -= 1;
    }
    let mut start = 0;
    while start < end && (line[start] == b' ' || line[start] == b'\t') {
        start += 1;
    }
    &line[start..end]
}

fn starts_with_ci(hay: &[u8], needle: &[u8]) -> bool {
    hay.len() >= needle.len() && hay[..needle.len()].eq_ignore_ascii_case(needle)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(hay, needle).is_some()
}

/// A byte that can continue a word, for the crude boundary checks below.
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// R1 — a severity keyword *introducing* the line: `error:`, `error[E0308]:`, `fatal:`,
/// `warning:`, `panic:`, `ERROR: process "…" did not complete`.
///
/// The `:`/`[` requirement is what separates this from the false-positive trap: rustc's
/// `--error-format=json` is neither at the start of a line nor followed by a colon, and
/// `Running \`…rustc.exe … --error-format=json …\`` starts with "Running".
fn severity_prefix(body: &[u8]) -> bool {
    const KEYWORDS: [&[u8]; 6] = [b"error", b"fatal", b"panic", b"warning", b"exception", b"failure"];
    KEYWORDS.iter().any(|kw| {
        starts_with_ci(body, kw)
            && matches!(body.get(kw.len()), Some(b':') | Some(b'['))
    })
}

/// R2 — jest/pytest-style `FAIL <target>` / `FAILED` banner. Uppercase-only on purpose: lowercase
/// "fail" is ordinary English that appears in commit subjects and flag names.
fn uppercase_fail_prefix(body: &[u8]) -> bool {
    for kw in [b"FAILED".as_slice(), b"FAIL".as_slice()] {
        if body.starts_with(kw) && !body.get(kw.len()).copied().is_some_and(is_word_byte) {
            return true;
        }
    }
    false
}

/// R3 — libtest's per-test announcement (`test test_120_marker_mid ... FAILED`) and its trailing
/// verdict (`test result: FAILED. 237 passed; 3 failed; …`).
fn rust_test_failure(body: &[u8]) -> bool {
    if !starts_with_ci(body, b"test ") && !starts_with_ci(body, b"test result:") {
        return false;
    }
    contains(body, b"... FAILED") || contains(body, b"result: FAILED")
}

/// R4 — a *non-zero* count of failures. This is the rule that separates
/// `test result: ok. 0 passed; 0 failed; 0 ignored` (benign, and present verbatim in
/// `bench/benign/cargo-test-all-pass`) from `Tests: 3 failed, 237 passed, 240 total`.
///
/// Requires a digit run that is not part of a longer token (so a version string like
/// `v3.20.10-114` cannot contribute), immediately followed by one space and one of the counted
/// words, itself ending at a word boundary.
fn nonzero_failure_count(body: &[u8]) -> bool {
    const COUNTED: [&[u8]; 5] = [b"failed", b"failures", b"failure", b"errors", b"error"];

    let mut i = 0;
    while i < body.len() {
        if !body[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // A digit run only counts if nothing word-like (or a `.`/`-`, which would make it part of
        // a version or timestamp) immediately precedes it.
        let preceded_ok = match i.checked_sub(1).map(|p| body[p]) {
            None => true,
            Some(b) => !is_word_byte(b) && b != b'.' && b != b'-',
        };
        let start = i;
        while i < body.len() && body[i].is_ascii_digit() {
            i += 1;
        }
        if !preceded_ok || body[start..i].iter().all(|&d| d == b'0') {
            continue;
        }
        let Some(rest) = body.get(i + 1..).filter(|_| body.get(i) == Some(&b' ')) else {
            continue;
        };
        if COUNTED.iter().any(|w| {
            starts_with_ci(rest, w) && !rest.get(w.len()).copied().is_some_and(is_word_byte)
        }) {
            return true;
        }
    }
    false
}

/// R5 — the failure glyph a test runner prints in place of a checkmark: jest's `×` summary line
/// and `●` detail heading, and the `✗`/`✘`/`✕` other runners use. The trailing space matters:
/// it keeps this off decorative rules and box-drawing.
fn failure_glyph(body: &[u8]) -> bool {
    const GLYPHS: [&[u8]; 5] = [
        "×".as_bytes(),
        "●".as_bytes(),
        "✗".as_bytes(),
        "✘".as_bytes(),
        "✕".as_bytes(),
    ];
    GLYPHS
        .iter()
        .any(|g| body.starts_with(g) && body.get(g.len()) == Some(&b' '))
}

/// R6 — panics and tracebacks, across the runtimes the corpus's command classes actually produce.
fn panic_or_traceback(body: &[u8]) -> bool {
    contains(body, b"panicked at")
        || starts_with_ci(body, b"Traceback (most recent call last)")
        || starts_with_ci(body, b"Exception in thread")
        || starts_with_ci(body, b"Caused by:")
        || starts_with_ci(body, b"stack backtrace:")
}

/// R7 — assertion failures, including the one libtest emits
/// (``assertion `left == right` failed: …``) and jest's `expect(received).toBe(expected)` header.
fn assertion_failure(body: &[u8]) -> bool {
    (contains(body, b"assertion") && contains(body, b"failed"))
        || starts_with_ci(body, b"AssertionError")
        || contains(body, b"expect(received)")
}

/// R8 — libtest's failure-detail scaffolding: the bare `failures:` section heading and the
/// `---- <test name> stdout ----` block heading that introduces each captured panic.
fn cargo_failure_section(body: &[u8]) -> bool {
    body.eq_ignore_ascii_case(b"failures:")
        || (body.starts_with(b"---- ") && body.ends_with(b" ----"))
}

/// R9 — a typed exception introducing the line: `ValueError: …`, `IOException: …`. The name must
/// be a single identifier ending in `Error`/`Exception` and be followed by `: `.
fn typed_exception(body: &[u8]) -> bool {
    let Some(colon) = memchr::memchr(b':', body) else {
        return false;
    };
    if body.get(colon + 1) != Some(&b' ') {
        return false;
    }
    let name = &body[..colon];
    if name.is_empty() || !name.iter().all(|&b| is_word_byte(b) || b == b'.') {
        return false;
    }
    name.ends_with(b"Error") || name.ends_with(b"Exception")
}

/// R10 — the `file:line:col: error:` / `: warning:` position prefix shared by gcc, clang, rustc's
/// rendered diagnostics and most linters, plus MSVC's `error C2065:` form.
fn compiler_position_prefix(body: &[u8]) -> bool {
    contains(body, b": error:")
        || contains(body, b": warning:")
        || contains(body, b": error C")
        || contains(body, b": fatal error")
}

/// R11 — BuildKit/docker, whose failure text is not always introduced by `ERROR:` (the recap and
/// context blocks are not).
fn build_solve_failure(body: &[u8]) -> bool {
    contains(body, b"failed to solve") || contains(body, b"did not complete successfully")
}

/// R12 — the two shell-level failures common enough inside zero-exit wrapper scripts to matter.
///
/// Deliberately *not* included: `No such file or directory`. It is a genuine error signal, but it
/// is also ordinary output from verbose tooling probing for optional files, and deny-by-default
/// says an omitted rule costs recall on a case we have no fixture for, while a wrong rule costs
/// precision on the bar we are actually held to. Routed to 1.6 if a fixture ever demands it.
fn shell_failure(body: &[u8]) -> bool {
    contains(body, b"command not found") || starts_with_ci(body, b"Permission denied")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flagged_lines(raw: &[u8]) -> Vec<usize> {
        raw.split_inclusive(|&b| b == b'\n')
            .enumerate()
            .filter(|(_, l)| is_error_line(l))
            .map(|(i, _)| i + 1)
            .collect()
    }

    fn read_fixture(kind: &str, name: &str) -> Vec<u8> {
        let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../../bench/");
        let mut raw = std::fs::read(format!("{base}{kind}/{name}/raw.stdout.txt"))
            .unwrap_or_else(|e| panic!("{kind}/{name} stdout: {e}"));
        raw.extend_from_slice(
            &std::fs::read(format!("{base}{kind}/{name}/raw.stderr.txt"))
                .unwrap_or_else(|e| panic!("{kind}/{name} stderr: {e}")),
        );
        raw
    }

    // --- the benign traps, line by line -------------------------------------------------

    /// The headline false-positive trap: every `Running \`rustc …\`` line in a perfectly clean
    /// `cargo build` carries the literal substring "error-format=json".
    #[test]
    fn rustc_error_format_flag_is_not_an_error() {
        let line = b"     Running `rustc.exe --crate-name quote --error-format=json --json=diagnostic-rendered-ansi,artifacts,future-incompat`\n";
        assert!(!is_error_line(line));
    }

    #[test]
    fn zero_failure_counts_are_not_errors() {
        assert!(!is_error_line(
            b"test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
        ));
        assert!(!is_error_line(b"Tests:       0 failed, 240 passed, 240 total\n"));
    }

    #[test]
    fn fail_as_ordinary_english_is_not_an_error() {
        assert!(!is_error_line(
            b"630d335 P0 task 0.1: scaffold, kill-switch, fail-open, stubs and live hook verification\n"
        ));
        assert!(!is_error_line(b"  Compiling error-chain v0.12.4\n"));
        assert!(!is_error_line(b"npm verbose exit 0\n"));
    }

    #[test]
    fn version_and_timestamp_digits_do_not_read_as_counts() {
        assert!(!is_error_line(
            b"#5 0.733 v3.20.10-114-ga410d2306e5 [https://dl-cdn.alpinelinux.org/alpine/v3.20/main]\n"
        ));
    }

    /// Whole-fixture sweep: the acceptance bar is measured at fixture granularity by
    /// `harness.mjs`, so zero flagged lines across all four benign fixtures is the thing to
    /// assert — a single stray line in any of them costs 25 precision points.
    #[test]
    fn benign_fixtures_have_zero_flagged_lines() {
        for name in [
            "cargo-build-clean",
            "cargo-test-all-pass",
            "git-log-clean",
            "npm-install-clean",
        ] {
            let raw = read_fixture("benign", name);
            let flagged = flagged_lines(&raw);
            assert!(
                flagged.is_empty(),
                "benign fixture {name} produced false positives on lines {flagged:?}"
            );
        }
    }

    // --- recall on the injected markers ------------------------------------------------

    #[test]
    fn injected_markers_are_all_detected() {
        // The exact marker texts from bench/injected-errors/markers.json whose *retention* the
        // harness asserts, for the two fixtures large enough for truncation to reach.
        for marker in [
            "test test_010_marker_early ... FAILED",
            "test test_120_marker_mid ... FAILED",
            "test test_230_marker_late ... FAILED",
        ] {
            assert!(is_error_line(marker.as_bytes()), "missed: {marker}");
        }
        for marker in [
            "  × t010_marker_early (1 ms)",
            "  × t120_marker_mid",
            "  × t230_marker_late (1 ms)",
        ] {
            assert!(is_error_line(marker.as_bytes()), "missed: {marker}");
        }
    }

    #[test]
    fn real_failure_shapes_are_detected() {
        for line in [
            "error: test failed, to rerun pass `--test generated`",
            "FAIL ./generated.test.js",
            "thread 'test_120_marker_mid' (28332) panicked at tests\\generated.rs:600:5:",
            "assertion `left == right` failed: MARKER_MID_UNIQUE_TAG_c91e: expected 9 got 5",
            "---- test_120_marker_mid stdout ----",
            "failures:",
            "test result: FAILED. 237 passed; 3 failed; 0 ignored; 0 measured; 0 filtered out",
            "Tests:       3 failed, 237 passed, 240 total",
            "Test Suites: 1 failed, 1 total",
            "  ● t120_marker_mid",
            "    expect(received).toBe(expected) // Object.is equality",
            "#6 ERROR: process \"/bin/sh -c echo\" did not complete successfully: exit code: 1",
            "ERROR: failed to build: failed to solve: process \"/bin/sh -c true\" exited",
            "fatal: 'does-not-exist-branch-xyz-MARKER_GIT_FAIL_a12f' is not a commit",
            "warning: unused variable: `x`",
            "src/main.rs:4:9: error: cannot find value `y` in this scope",
            "ValueError: invalid literal for int() with base 10: 'x'",
            "Traceback (most recent call last):",
            "panic: runtime error: index out of range [3] with length 2",
            "./wrapper.sh: line 4: pytest: command not found",
        ] {
            assert!(is_error_line(line.as_bytes()), "missed: {line}");
        }
    }

    #[test]
    fn both_long_injected_fixtures_flag_every_marker_line() {
        let cargo = read_fixture("injected-errors", "cargo-test-long");
        let cargo_text = String::from_utf8_lossy(&cargo).into_owned();
        for (i, line) in cargo_text.lines().enumerate() {
            if line.contains("marker") && line.contains("FAILED") {
                assert!(
                    is_error_line(line.as_bytes()),
                    "cargo line {} not flagged: {line}",
                    i + 1
                );
            }
        }
        let jest = read_fixture("injected-errors", "jest-test-long");
        let jest_text = String::from_utf8_lossy(&jest).into_owned();
        for (i, line) in jest_text.lines().enumerate() {
            if line.trim_start().starts_with('×') {
                assert!(
                    is_error_line(line.as_bytes()),
                    "jest line {} not flagged: {line}",
                    i + 1
                );
            }
        }
    }

    // --- robustness ---------------------------------------------------------------------

    #[test]
    fn crlf_and_indentation_do_not_change_the_verdict() {
        assert!(is_error_line(b"\t  error: boom\r\n"));
        assert!(is_error_line(b"error: boom"));
        assert!(!is_error_line(b"   \r\n"));
        assert!(!is_error_line(b""));
    }

    #[test]
    fn non_utf8_input_does_not_panic() {
        assert!(!is_error_line(&[0xFF, 0xFE, 0x00, b'\n']));
        let mut line = b"error: ".to_vec();
        line.extend_from_slice(&[0xFF; 8]);
        assert!(is_error_line(&line));
    }
}
