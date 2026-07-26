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
//!
//! **Documented limitation: English only.** A localized toolchain (`erreur:`, `Fehler:`,
//! `エラー:`, `失败`) is not detected, and no rule attempts it. Every rule here earns its recall by
//! being anchored to a shape a passing log does not produce; a guessed translation table has no
//! fixture behind it and would spend precision — the one thing the bar is actually measured on —
//! on a case P1 has never seen. Recorded here rather than closed.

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
        || fail_marker(body, indent_of(line) == 0)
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
        || bracketed_severity(body)
        || prefixed_severity(body)
        || exit_code_failure(body)
        || linter_problem(body)
}

/// Strip the trailing line ending and leading horizontal whitespace, leaving the line's content.
///
/// `pub(crate)` because `stages::truncate` decides how far an error *block* extends, and that
/// decision is made on the same trimmed body and indentation this module matches on. Sharing the
/// two accessors keeps the two files from disagreeing about where a line starts.
pub(crate) fn body_of(line: &[u8]) -> &[u8] {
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

/// Count of leading spaces/tabs, each counted as one. See [`body_of`] for why this is shared.
///
/// Widened from `pub(crate)` by task 1.7. `crates/mfd`'s hook stamps the buffer id into every
/// marker Manifold emits, and it must stamp **exactly** the set of lines
/// `shape::neutralize_foreign_markers` declined to escape — if the two disagreed about where a
/// line starts, a forged marker could be stamped with a genuine id, which is strictly worse than
/// the hole the stamping exists to close. Sharing the one accessor is what makes that agreement
/// structural rather than asserted.
pub fn indent_of(line: &[u8]) -> usize {
    line.iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count()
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

/// `needle` occurs in `hay` flanked on both sides by something that is not a word byte — so
/// `FAIL` matches in `--- FAIL: Test` but not in `MARKER_GIT_FAIL_a12f`.
fn contains_token(hay: &[u8], needle: &[u8]) -> bool {
    let mut from = 0;
    while let Some(p) = memchr::memmem::find(&hay[from..], needle) {
        let at = from + p;
        let before_ok = at == 0 || !is_word_byte(hay[at - 1]);
        let after_ok = !hay.get(at + needle.len()).copied().is_some_and(is_word_byte);
        if before_ok && after_ok {
            return true;
        }
        from = at + 1;
    }
    false
}

/// Case-insensitive [`memchr::memmem::find`]. Only used by rules whose needle is short and whose
/// call site is already gated, so the naive scan costs nothing that matters.
fn find_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()].eq_ignore_ascii_case(needle))
}

/// Read a number at `at`, after skipping one optional `:`/`=` and any spaces, and report whether
/// it is present and non-zero. `exit code: 0` is the single most common line in successful output
/// and must never flag.
fn nonzero_number_at(body: &[u8], at: usize) -> bool {
    let mut i = at;
    if matches!(body.get(i), Some(b':') | Some(b'=')) {
        i += 1;
    }
    while matches!(body.get(i), Some(b' ') | Some(b'\t')) {
        i += 1;
    }
    let start = i;
    while body.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    i > start && body[start..i].iter().any(|&d| d != b'0')
}

/// R1 — a severity keyword *introducing* the line: `error:`, `error[E0308]:`, `fatal:`,
/// `warning:`, `panic:`, `ERROR: process "…" did not complete`.
///
/// The `:`/`[` requirement is what separates this from the false-positive trap: rustc's
/// `--error-format=json` is neither at the start of a line nor followed by a colon, and
/// `Running \`…rustc.exe … --error-format=json …\`` starts with "Running".
///
/// `exception` is deliberately *not* in the list: `Exception: this section is optional` is
/// ordinary English, and every genuinely typed exception carries a qualifier and is caught by R9.
fn severity_prefix(body: &[u8]) -> bool {
    const KEYWORDS: [&[u8]; 5] = [b"error", b"fatal", b"panic", b"warning", b"failure"];
    KEYWORDS.iter().any(|kw| {
        starts_with_ci(body, kw)
            && matches!(body.get(kw.len()), Some(b':') | Some(b'['))
    })
}

/// R2 — the `FAIL` family of markers, at a position that *reports* a failure.
///
/// Lowercase `fail` is out entirely — that is ordinary English and appears in commit subjects
/// (`kill-switch, fail-open`) and flag names. What is left is an uppercase `FAIL` / `FAILED` /
/// `FAILURE` / `FAILURES` whole token, at one of three positions:
///
/// - **Banner** — the token starts the line: go's `FAIL\tgithub.com/acme/pkg`, jest's
///   `FAIL ./x.test.js`, pytest's `FAILED tests/test_a.py::test_x - …`. `FAILURE`/`FAILURES` are
///   deliberately excluded here; neither is a runner banner, and both are plausible prose headings.
/// - **Labelled** — the token is immediately followed by `:`: go's `--- FAIL: TestPaymentFlow`.
/// - **Terminal** — the token is preceded by whitespace and followed by nothing but whitespace and
///   decoration (`. ! = - * #`): MSBuild's `Build FAILED.`, Maven's `[INFO] BUILD FAILURE`,
///   pytest's `====== FAILURES ======`, libtest's `test test_x ... FAILED`.
///
/// **Why the position test and not a bare token scan.** A token-anywhere scan is what the previous
/// revision did, and `bench/benign`'s four cargo/git/npm fixtures could not see what it costs.
/// Review found ten shapes it fires on, every one of them ordinary output from `grep`/`rg` over
/// source, `cat` of a doc or config, or `--help` text — all plain Bash calls in the
/// `generic-noisy-other` and `vcs-log` corpus classes: `status: one of PASS, FAIL, SKIP` ·
/// `--on-error FAIL|WARN` · `{"status":"FAIL"}` · `tests/FAIL/case-1.snap` · `fixtures/FAIL.txt` ·
/// `== FAILURE MODES DOCUMENTED ==` · `Status::FAIL => retry(),` · `enum Verdict { PASS, FAIL }` ·
/// `VALUES ('FAIL');` · `| FAIL | 0 | none |`. All ten now live in
/// `bench/benign/grep-source-clean`, so the false-positive number has a denominator covering this
/// rule.
///
/// The three positions above are narrower than "first, last, or followed by `:`" in two respects,
/// and both were needed to reject all ten: the leading byte must be whitespace rather than any
/// non-word byte (which is what excludes `"FAIL"` and `'FAIL'`), and the trailing run is restricted
/// to decoration rather than any non-alphanumeric (which is what excludes `FAIL }` and `FAIL');`).
/// Nothing that fired before the narrowing stopped firing — see
/// `narrowed_r2_still_fires_on_every_shape_that_needs_it`.
///
/// The capitalized `Failed` at line start is separate, for dotnet's `Failed TestMethod1 [12 ms]`
/// and `Failed!  - Failed: 1, Passed: 12, …`.
///
/// **The uppercase banner branch requires column 0, and `at_line_start` is how it finds out.** It
/// matches on `body`, which [`body_of`] has already stripped of leading whitespace, so without the
/// gate an *indented* token reads as one that starts the line: `    FAIL => handle(),` and
/// `    FAIL = 2` in Rust source read by `cat` both flag. Nothing real is lost — `FAIL ./x.test.js`
/// and `FAIL\tpkg` are emitted at column 0 by construction, because a runner banner is the runner
/// announcing a result rather than something nested inside a block. The labelled and terminal
/// positions are untouched and still match at any indentation, which is what keeps pytest's
/// indented detail lines and libtest's `test x ... FAILED` working.
///
/// **The capitalized `Failed` rule is deliberately NOT gated**, and the reasoning is worth keeping
/// because it was got wrong once. 1.6 extended the gate to it on the argument that dotnet emits
/// `Failed TestMethod1 [12 ms]` at column 0 — but the VSTest console logger indents the per-test
/// failure block, and only the run summary (`Failed!  - Failed: 1, …`) sits at column 0. Gating it
/// would have dropped the per-test anchor and kept only the summary. There is no dotnet fixture in
/// `bench/`, so the claim was unverifiable in the repo **in either direction** — it was asserted,
/// not measured, and then pinned by a must-not-flag test, which is the part that made it dangerous.
/// Left ungated: its false-positive class (`Failed = 2`, a YAML `Failed:` key) is materially
/// narrower than the uppercase banner's, so it does not need the same protection.
fn fail_marker(body: &[u8], at_line_start: bool) -> bool {
    const BANNER: [&[u8]; 2] = [b"FAILED", b"FAIL"];
    for kw in [
        b"FAILURES".as_slice(),
        b"FAILURE".as_slice(),
        b"FAILED".as_slice(),
        b"FAIL".as_slice(),
    ] {
        if fail_token_reports(body, kw, at_line_start && BANNER.contains(&kw)) {
            return true;
        }
    }
    body.starts_with(b"Failed") && !body.get(6).copied().is_some_and(is_word_byte)
}

/// What may trail an uppercase FAIL token and still leave it *terminal*: whitespace and the
/// characters runners use to rule off a banner or end a sentence. Deliberately excludes quotes,
/// brackets, braces, `;`, `,`, `|` and `/` — those are what turn a failure report into a mention of
/// one inside JSON, SQL, an enum, a table or a path.
fn is_trailing_decoration(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'.' | b'!' | b'=' | b'-' | b'*' | b'#')
}

/// Whether `kw` occurs in `body` as a whole token at a reporting position. See [`fail_marker`].
fn fail_token_reports(body: &[u8], kw: &[u8], banner_ok: bool) -> bool {
    let mut from = 0;
    while let Some(p) = memchr::memmem::find(&body[from..], kw) {
        let at = from + p;
        from = at + 1;
        let before = at.checked_sub(1).map(|i| body[i]);
        let after = &body[at + kw.len()..];
        if before.is_some_and(is_word_byte) || after.first().copied().is_some_and(is_word_byte) {
            continue; // not a whole token — `MARKER_GIT_FAIL_a12f`, or `FAILURE` inside `FAILURES`
        }
        let lead_is_space = matches!(before, None | Some(b' ') | Some(b'\t'));
        if (banner_ok && before.is_none())
            || after.first() == Some(&b':')
            || (lead_is_space && after.iter().all(|&b| is_trailing_decoration(b)))
        {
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
/// words, and then by a **clause terminator** — the tally shape (`3 failed,` / `3 failed;` /
/// `(3 errors,` / `Found 1 error.`) rather than the prose shape.
///
/// That last requirement is the difference between a summary line and English that happens to
/// count things. Without it the rule fires on `The linter found 12 errors last release, now 0.`,
/// on the git-log subject `abc1234 fix: 3 errors in parser`, and on `1 failure tolerated by
/// policy` — all plausible lines in a `vcs-log` or build payload, all benign. See
/// `benign_prose_that_counts_errors_is_not_an_error`.
fn nonzero_failure_count(body: &[u8]) -> bool {
    const COUNTED: [&[u8]; 5] = [b"failed", b"failures", b"failure", b"errors", b"error"];
    /// The clause has to end at the counted word for it to read as a tally.
    fn terminates_a_tally(b: Option<u8>) -> bool {
        matches!(
            b,
            None | Some(b',')
                | Some(b';')
                | Some(b'.')
                | Some(b')')
                | Some(b']')
                | Some(b'}')
                | Some(b'!')
                | Some(b':')
        )
    }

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
        if COUNTED
            .iter()
            .any(|w| starts_with_ci(rest, w) && terminates_a_tally(rest.get(w.len()).copied()))
        {
            return true;
        }
    }
    false
}

/// R5 — the failure glyph a test runner prints in place of a checkmark: jest's `×` summary line
/// and `●` detail heading, the `✗`/`✘`/`✕` other runners use, and `❌`, which is the most common
/// emoji failure marker in hand-rolled wrapper scripts and CI shims. The trailing space matters:
/// it keeps this off decorative rules and box-drawing.
fn failure_glyph(body: &[u8]) -> bool {
    const GLYPHS: [&[u8]; 6] = [
        "×".as_bytes(),
        "●".as_bytes(),
        "✗".as_bytes(),
        "✘".as_bytes(),
        "✕".as_bytes(),
        "❌".as_bytes(),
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
/// be a single identifier ending in `Error`/`Exception`, carry a qualifier in front of that
/// suffix, and be followed by `: `.
///
/// The qualifier requirement is the benign trap: a *bare* `Exception: this section is optional` is
/// English, not a stack trace. `Error: …` on its own still flags, via R1.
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
    for suffix in [b"Error".as_slice(), b"Exception".as_slice()] {
        if name.ends_with(suffix) && name.len() > suffix.len() {
            return true;
        }
    }
    false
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

/// R13 — a bracketed severity tag introducing the line: `[ERROR] Failed to execute goal …`,
/// `[FATAL] …`. This is how Maven, Gradle and essentially every Java/CI logger marks severity, and
/// R1 cannot see it because the keyword is not the first token.
fn bracketed_severity(body: &[u8]) -> bool {
    const TAGS: [&[u8]; 4] = [b"[ERROR]", b"[FATAL]", b"[SEVERE]", b"[CRITICAL]"];
    TAGS.iter().any(|t| starts_with_ci(body, t))
}

/// R14 — a tool name prefixing the severity, which is npm's house style and the reason a
/// zero-exit `npm` wrapper currently loses its whole error block: `npm ERR! code ELIFECYCLE`,
/// `npm error code ELIFECYCLE` (npm 10+), `gyp ERR! stack …`.
///
/// `npm` is one of the four corpus command classes in the shipping hook allowlist, so this is a
/// live gap rather than a hypothetical one.
fn prefixed_severity(body: &[u8]) -> bool {
    if contains_token(body, b"ERR!") {
        return true;
    }
    for tool in [b"npm ".as_slice(), b"pnpm ".as_slice(), b"yarn ".as_slice()] {
        if starts_with_ci(body, tool) && starts_with_ci(&body[tool.len()..], b"error ") {
            return true;
        }
    }
    false
}

/// R15 — an echoed non-zero exit status. A wrapper script that reports the child's exit code and
/// then returns 0 itself is exactly the shape this stage exists for, and none of these were
/// covered: `Exit status 1`, `Command exited with status 1`, `rc=1`,
/// `make: *** [Makefile:12: all] Error 2`, `Segmentation fault (core dumped)`.
///
/// Every numeric form requires the number to be **non-zero**, because `exit code: 0` and
/// `npm verbose exit 0` are ordinary successful output.
fn exit_code_failure(body: &[u8]) -> bool {
    const LEADS: [&[u8]; 4] = [
        b"exit code",
        b"exit status",
        b"exited with status",
        b"exited with code",
    ];
    for lead in LEADS {
        if let Some(p) = find_ci(body, lead) {
            if nonzero_number_at(body, p + lead.len()) {
                return true;
            }
        }
    }
    // `rc=` must start a token, and "start" means whitespace rather than merely a non-word byte:
    // the looser test fired on the version string `v1.2.3-rc=1`.
    if let Some(p) = find_ci(body, b"rc=") {
        let lead_is_space = p == 0 || matches!(body[p - 1], b' ' | b'\t');
        if lead_is_space && nonzero_number_at(body, p + 3) {
            return true;
        }
    }
    // `make: *** [target] Error 2` and `make[1]: *** No rule to make target`. The `: *** ` shape is
    // make's alone; nothing else in the corpus emits it.
    contains(body, b": *** ")
        || contains(body, b"Segmentation fault")
        || contains(body, b"core dumped")
}

/// R16 — the per-problem lines a linter prints under its file heading. Their *summary* line is
/// already caught by R4, but the lines that name the actual problems are what a reader needs, and
/// eliding them leaves a count with nothing behind it.
///
/// Two shapes, both tightly anchored:
/// - ESLint: `  12:5  error  'x' is assigned a value but never used  no-unused-vars` —
///   `<line>:<col>` then whitespace then `error`/`warning`.
/// - ruff / flake8: `src/app.py:1:1: F401 'os' imported but unused` — a `:line:col: ` position
///   followed by an uppercase rule code.
///
/// mypy's `file:line: error: msg` already flags via R10.
fn linter_problem(body: &[u8]) -> bool {
    // ESLint.
    let mut i = 0;
    while body.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i > 0 && body.get(i) == Some(&b':') {
        let mut j = i + 1;
        while body.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        let mut k = j;
        while matches!(body.get(k), Some(b' ') | Some(b'\t')) {
            k += 1;
        }
        if j > i + 1 && k > j {
            let rest = &body[k..];
            for kw in [b"error".as_slice(), b"warning".as_slice()] {
                if starts_with_ci(rest, kw)
                    && matches!(rest.get(kw.len()), Some(b' ') | Some(b'\t'))
                {
                    return true;
                }
            }
        }
    }
    ruff_style_code(body)
}

/// The `:<line>:<col>: <CODE><digits> ` tail of a ruff/flake8 diagnostic. Split out only because
/// it needs its own scan over the line's colons.
fn ruff_style_code(body: &[u8]) -> bool {
    let mut from = 0;
    while let Some(p) = memchr::memchr(b':', &body[from..]) {
        let at = from + p;
        let mut j = at + 1;
        while body.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        if j > at + 1 && body.get(j) == Some(&b':') {
            let mut k = j + 1;
            while body.get(k).is_some_and(u8::is_ascii_digit) {
                k += 1;
            }
            if k > j + 1 && body.get(k) == Some(&b':') && body.get(k + 1) == Some(&b' ') {
                let rest = &body[k + 2..];
                let letters = rest.iter().take_while(|b| b.is_ascii_uppercase()).count();
                let digits = rest[letters..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                if (1..=5).contains(&letters)
                    && (1..=5).contains(&digits)
                    && rest.get(letters + digits) == Some(&b' ')
                {
                    return true;
                }
            }
        }
        from = at + 1;
    }
    false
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

    /// Prose that counts errors is not a failure tally. These five are not in any fixture — they
    /// are lines a reviewer found the pre-tightening R4/R9 firing on, all of them plausible in a
    /// `vcs-log` or build payload, and they are the reason R4 now requires the counted word to end
    /// its clause and R9 requires a qualifier in front of `Error`/`Exception`.
    #[test]
    fn benign_prose_that_counts_errors_is_not_an_error() {
        for line in [
            "The linter found 12 errors last release, now 0.",
            "abc1234 fix: 3 errors in parser",
            "* fix: error handling improved in 2 error paths",
            "1 failure tolerated by policy",
            "Exception: this section is optional",
        ] {
            assert!(!is_error_line(line.as_bytes()), "false positive: {line}");
        }
    }

    /// **The R2 false-positive class the benign corpus could not see.** Every line here is
    /// ordinary output from `grep`/`rg` over source, `cat` of a doc or config, or `--help` text —
    /// all plain Bash calls in the `generic-noisy-other` and `vcs-log` corpus classes, and every
    /// one flagged under the token-anywhere scan that preceded the narrowing. They also live in
    /// `bench/benign/grep-source-clean`, so the harness's false-positive number has a denominator
    /// that covers this rule; asserted here too so a failure names the line.
    #[test]
    fn mentioning_fail_is_not_reporting_one() {
        for line in [
            "status: one of PASS, FAIL, SKIP",
            "  --on-error FAIL|WARN",
            "config/verdicts.json:3:  {\"status\":\"FAIL\"}",
            "tests/FAIL/case-1.snap",
            "fixtures/FAIL.txt",
            "== FAILURE MODES DOCUMENTED ==",
            "src/state.rs:12:    Status::FAIL => retry(),",
            "src/state.rs:31:enum Verdict { PASS, FAIL }",
            "migrations/0007_seed.sql:14:VALUES ('FAIL');",
            "src/report.rs:88:    writeln!(f, \"| FAIL | 0 | none |\")?;",
            // R15's `rc=` needed the same treatment: a version string is not a return code.
            "mytool v1.2.3-rc=1 (build 2024-05-02)",
        ] {
            assert!(!is_error_line(line.as_bytes()), "false positive: {line}");
        }
    }

    /// The other side of that narrowing, kept adjacent so the two are read together: nothing that
    /// fired before it still needs to, and the FAIL family is still caught at every position a
    /// runner actually reports one from.
    #[test]
    fn narrowed_r2_still_fires_on_every_shape_that_needs_it() {
        for line in [
            // banner
            "FAIL\tgithub.com/acme/billing\t0.014s",
            "FAIL ./generated.test.js",
            "FAILED tests/test_a.py::test_subtract - assert 1 == 2",
            // labelled
            "--- FAIL: TestPaymentFlow (0.00s)",
            "FAILURE: could not reach the registry",
            // terminal
            "Build FAILED.",
            "[INFO] BUILD FAILURE",
            "test test_120_marker_mid ... FAILED",
            "=================================== FAILURES ===================================",
        ] {
            assert!(is_error_line(line.as_bytes()), "missed: {line}");
        }
    }

    /// R2's banner branch requires column 0, and this is why.
    ///
    /// `body_of` strips leading whitespace before any rule sees the line, so an indented token used
    /// to arrive looking like one that starts the line. That made every `cat`, `grep -r` or diff of
    /// indented source a false-positive generator: a match arm, an enum discriminant and a dotnet
    /// look-alike all read as a runner banner. `grep-source-clean` covers the shapes at column 0
    /// but not these, because the ten shapes it was built from were all unindented.
    ///
    /// Reported as a LOW against 1.4e and closed here in 1.6, where the pipeline that consumes the
    /// detector was being composed.
    #[test]
    fn r2_banner_does_not_fire_on_indented_source() {
        for line in [
            "    FAIL => handle(),",
            "\tFAIL => handle(),",
            "    FAIL = 2",
            "        FAILED = 3,",
        ] {
            assert!(
                !is_error_line(line.as_bytes()),
                "indented source flagged as a banner: {line:?}"
            );
        }
    }

    /// The capitalized `Failed` rule stays ungated, and an indented one still flags.
    ///
    /// The previous revision of this file listed `  Failed TestMethod1 [12 ms]` here as an
    /// indented "look-alike inside a doc block". It is not a look-alike — it is byte-identical to
    /// what the VSTest console logger prints for a failing test, which is indented two spaces.
    /// Asserting it must NOT flag would have baked a recall loss into the suite on the strength of
    /// an unverified claim about a runner with no fixture in `bench/`. Kept as a positive
    /// assertion instead, so the next person to consider gating this rule has to break a test that
    /// says why.
    #[test]
    fn the_capitalized_failed_rule_is_not_gated_on_indentation() {
        for line in [
            "Failed!  - Failed: 1, Passed: 12, Skipped: 0, Total: 13",
            "  Failed MyTests.Test1 [4 ms]",
            "  Failed TestMethod1 [12 ms]",
        ] {
            assert!(
                is_error_line(line.as_bytes()),
                "dotnet's per-test failure line must still flag: {line:?}"
            );
        }
    }

    /// The other half of that restriction: a real banner is emitted at column 0, and the labelled
    /// and terminal positions are untouched by it and still match at any indentation.
    #[test]
    fn r2_banner_still_fires_at_column_zero_and_indentation_only_gates_the_banner() {
        for line in ["FAIL => handle(),", "FAIL = 2", "Failed = 2"] {
            assert!(
                is_error_line(line.as_bytes()),
                "the same text at column 0 must still flag: {line:?}"
            );
        }
        for line in [
            "    --- FAIL: TestPaymentFlow (0.00s)", // labelled, indented
            "    test test_120_marker_mid ... FAILED", // terminal, indented
            "        Build FAILED.",
        ] {
            assert!(
                is_error_line(line.as_bytes()),
                "only the banner branch is gated on indentation: {line:?}"
            );
        }
    }

    /// The traps the *new* rules (R2's token scan, R13-R16) open up, checked line by line so a
    /// later widening of any of them has to break a test rather than a corpus run.
    #[test]
    fn the_new_rules_do_not_fire_on_their_own_traps() {
        for line in [
            // R2 is a whole-token scan now, so uppercase FAIL inside an identifier must not count.
            "MARKER_GIT_FAIL_a12f is the tag this fixture greps for",
            "[INFO] BUILD SUCCESS",
            "[INFO] Building jar: target/app-1.0.jar",
            // R14's `ERR!` is a token, not a substring.
            "MYERR! is not npm",
            "npm notice run `npm fund` for details",
            // R15 requires a NON-ZERO status everywhere.
            "Process exited with code 0",
            "exit code: 0",
            "rc=0",
            "procrc=1 is a variable name, not a return code",
            // R16 must not read a clock or a plain positional message as a diagnostic.
            "2024-01-02 10:11:12 info starting build",
            "12:34 Started build",
            "src/app.py:1:1: hello world",
        ] {
            assert!(!is_error_line(line.as_bytes()), "false positive: {line}");
        }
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
            "grep-source-clean",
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

    /// The recall gap a reviewer measured end-to-end: 300-line zero-exit wrappers whose real
    /// failure block sat in the middle lost 1 of 3 lines (go), 4 of 4 (npm) and 3 of 3 (Maven)
    /// because no rule covered these shapes. One assert per shape so a regression names itself.
    #[test]
    fn the_shapes_that_used_to_be_missed_are_detected() {
        for line in [
            // go test
            "--- FAIL: TestPaymentFlow (0.00s)",
            "FAIL\tgithub.com/acme/billing\t0.014s",
            // npm, both the ERR! era and the npm 10+ wording
            "npm ERR! code ELIFECYCLE",
            "npm ERR! errno 1",
            "npm ERR! payments@1.0.0 test: `jest`",
            "npm ERR! Exit status 1",
            "npm error code ELIFECYCLE",
            "gyp ERR! stack Error: `gyp` failed with exit code: 1",
            // Maven / Gradle / Java loggers
            "[ERROR] Failed to execute goal org.apache.maven.plugins:maven-surefire-plugin",
            "[INFO] BUILD FAILURE",
            "[FATAL] Non-resolvable parent POM",
            // dotnet + MSBuild
            "Failed TestMethod1 [12 ms]",
            "Failed!  - Failed: 1, Passed: 12, Skipped: 0, Total: 13",
            "Build FAILED.",
            // exit-code echoes
            "Command exited with status 1",
            "make: *** [Makefile:12: all] Error 2",
            "rc=1",
            "Segmentation fault (core dumped)",
            // linter per-problem lines
            "  12:5  error  'x' is assigned a value but never used  no-unused-vars",
            "  7:1   warning  Unexpected console statement  no-console",
            "src/app.py:1:1: F401 'os' imported but unused",
            // emoji failure marker
            "❌ integration suite failed",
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

    /// The **drift guard** against `bench/injected-errors/harness.mjs`, whose rules are a manual
    /// port of these. Line numbers, not just counts: a count can agree by coincidence when two
    /// rules have swapped which lines they catch.
    ///
    /// `node bench/injected-errors/harness.mjs --dump-flagged` prints the same list from the JS
    /// side; the two are diffed and the result recorded in `bench/injected-errors/results-1.4e.md`.
    /// Change a rule on either side and one of the two has to be updated, which is the point.
    #[test]
    fn flagged_line_numbers_match_the_js_port() {
        let expected: [(&str, &str, &[usize]); 9] = [
            (
                "injected-errors",
                "cargo-test-long",
                &[
                    17, 127, 237, 249, 251, 253, 254, 259, 261, 262, 266, 268, 269, 274, 279, 287,
                ],
            ),
            (
                "injected-errors",
                "jest-test-long",
                &[1, 11, 121, 231, 243, 245, 260, 262, 277, 279, 294, 295],
            ),
            ("injected-errors", "docker-build-fail", &[30, 43]),
            ("injected-errors", "git-fail", &[1]),
            ("benign", "cargo-build-clean", &[]),
            ("benign", "cargo-test-all-pass", &[]),
            ("benign", "git-log-clean", &[]),
            ("benign", "npm-install-clean", &[]),
            ("benign", "grep-source-clean", &[]),
        ];
        for (kind, name, want) in expected {
            assert_eq!(
                flagged_lines(&read_fixture(kind, name)),
                want,
                "{name}: Rust and the JS port no longer agree"
            );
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
