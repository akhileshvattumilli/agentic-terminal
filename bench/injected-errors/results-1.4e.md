# 1.4e results — error-biased truncation + detector

Captured 2026-07-26, revised 2026-07-27, on branch `leg/p1-truncate`. Commands and their raw output are reproducible
from a clean worktree; every number below came from a run, none is estimated.

- Detector: `crates/shape/src/stages/detector.rs`
- Stage: `crates/shape/src/stages/truncate.rs`
- Harness: `bench/injected-errors/harness.mjs`

This revision covers **two hardening passes** over the first 1.4e delivery, ten review findings in
all. The four that changed behavior visibly are recorded in full below, because each reverses
something an earlier revision documented as deliberate:

1. The stage was **unbounded**. "Retention beats budget" had no bound at all — measured, a
   5,000-line build with 1,500 warnings came back byte-identical at 206,126 B. The budget is now a
   hard cap. See *The bound*.
2. `ShapeProfile::TestRunnerFailure` was accepted and ignored, with a test pinning that shut. It is
   now implemented here. See *Per-profile behavior*.
3. The **head anchor was exempt from the cap**, so a wide first line escaped it proportionally — a
   5 MB first line returned 5,000,102 B against a 2 KB cap, 2,441×. The **tail anchor** was
   silently droppable while the module doc claimed both were "two lines, always". One rule closes
   both. See *Anchors*.
4. R2's uppercase-`FAIL` **token-anywhere scan** fired on ten `grep`/`cat`/`--help` shapes that
   `bench/benign`'s four cargo/git/npm fixtures could not see. See *R2, narrowed*.

## Headline

| Acceptance criterion | Bar | Measured |
|---|---|---|
| Marker retention through the 1.4e stage | 100% | **9/9 (100%)** — but see *What the retention number is worth* |
| Detector recall | — | **UNMEASURED. There is no denominator.** See below. |
| Detector false positives on `bench/benign` | 0 | **0 of 407 lines, 0 of 5 fixtures** |
| Shaped output `<= max_shaped_bytes` (+25% single-region allowance) | always | **holds at every density swept, and at every first-line width up to 5 MB** |
| `cargo test --workspace` | green | **153 passed, 0 failed** (78 in `shape`) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean | **clean** |

**Recall is unmeasured, and nothing here should be read as a recall figure.** There is no labelled
corpus of error lines to divide by. The injected-errors fixtures assert that specific known markers
survive; they do not say what fraction of all error lines the detector finds. The recall work this
pass did was to close six *named* gaps found by probing (below) — that is a list of fixed misses,
not a measurement.

## The bound

`output.len() <= max_shaped_bytes`, with one documented exception: an overrun of up to **25%** is
allowed where cutting further would split a single error region mid-way. `output.len() <= raw.len()`
holds structurally — `walk` emits a gap's original lines rather than its marker whenever the marker
would be the larger of the two, so the stage cannot grow a payload. `truncated` is never `false` on
a result that missed the budget.

Swept at 5,000 lines against the default 2,048 B cap (2,560 B ceiling). Every one of these
densities returned the **entire payload unchanged** before the fix:

| Error-line density | Raw | Shaped | `truncated` |
|---|---:|---:|---|
| 1-in-2 | 171,390 B | 1,681 B | true |
| 1-in-4 | 172,640 B | 1,727 B | true |
| 1-in-8 | 173,265 B | 2,093 B | true |
| 1-in-20 | 173,640 B | 2,101 B | true |
| 1-in-100 | 173,840 B | 2,108 B | true |
| all-error, 100k lines | 3,488,890 B | 1,671 B | true |
| 5,000-line build, 1,500 warnings | 291,484 B | 1,653 B | true |
| 5,000-line build, 200 warnings | 297,025 B | 1,624 B | true |

The last two rows reconstruct the review's regression shapes rather than reusing its exact payloads,
so the raw byte counts differ from the ones in the finding (206,126 B and 150,380 B) while the
shapes match. The 200-warning case is the one that mattered most: on the reviewer's payload the
stage used to emit 50,213 B, which crosses Claude Code's ~30 KB persistence threshold, so CC cut it
content-blind to the first ~2 KB and the model saw the head of a build log with no warning in it —
the P0 backstop would have done better. The equivalent payload now shapes to 1,624 B, all of it
chosen.

The same sweep repeated with a **20 KB first line prepended**, because position 0 was the one place
anything ever escaped the cap (see *Anchors*) and a sweep that only ever puts a narrow line there
cannot see it:

| Error-line density, 20 KB first line | Raw | Shaped | `truncated` |
|---|---:|---:|---|
| 1-in-2 | 191,391 B | 1,685 B | true |
| 1-in-4 | 192,641 B | 1,696 B | true |
| 1-in-8 | 193,266 B | 2,062 B | true |
| 1-in-20 | 193,641 B | 2,070 B | true |
| 1-in-100 | 193,841 B | 2,077 B | true |

Covered by `the_cap_holds_at_every_error_density` (which now sweeps both with and without the wide
head), `the_cap_holds_on_a_multi_megabyte_all_error_payload`, and
`truncated_is_never_false_on_a_result_that_missed_the_budget`.

## Anchors (findings 1 and 2 of the second pass)

The module doc used to say the anchors were "two lines, always". They were not, in either
direction, and the two failures were the same asymmetry seen from opposite ends.

**The head anchor was unconditional**, so a wide first line escaped the cap proportionally. Measured
at the default cap, first line wide, ≥2 lines following:

| First-line width | Before | After | × cap, after |
|---:|---:|---:|---:|
| 2,400 B | 2,511 B | 2,028 B | 0.99 |
| 2,600 B | 2,702 B (1.3×) | 2,029 B | 0.99 |
| 5,000 B | — | 2,029 B | 0.99 |
| 20,000 B | — | 2,029 B | 0.99 |
| 100,000 B | 100,102 B (48.9×) | 2,030 B | 0.99 |
| 5,000,000 B | 5,000,102 B (**2,441×**) | 2,031 B | 0.99 |

The cause was pinned by position: the same wide line **mid-payload** shaped to 1,454 B and **as the
last line** to 111 B. Only `keep[0]` escaped. The trigger was ~1.25×cap − 100 B, not "a line larger
than the cap" as the previous revision of this document claimed — that wording described a small
residual, and the behavior was proportional growth without limit. A zero-exit build script whose
first line is a minified bundle, a one-line JSON dump, or a `java -cp` with a long classpath is
enough to reach it, and 100 KB against a 2 KB cap crosses the persistence threshold and gets cut
content-blind — the same failure the hardening exists to prevent, through a narrower door.

**The tail anchor was silently droppable** whenever two anchors plus one marker exceeded the cap
(confirmed at anchor widths ≥1,250 B at the default cap), and `bounded_tail_fallback` — the function
named for the tail — was the path that discarded it, because it seeded the head first and only ever
added. The shape that made this matter: a long `java -cp` classpath first, `[ERROR] Failed: …` last,
**the error line itself dropped**. The honesty layer worked (the marker said "including 1 error line
dropped") but both priorities were lost.

**One rule closes both: an anchor line wider than 1/4 of `max_shaped_bytes` is not funded as a whole
line; it is elided into a marker like any other line, at both ends.** Line-granular, so sub-line
truncation stays out of scope. Measured on the `java -cp` shape:

```
raw=13469 shaped=2035 truncated=true
  first line: [manifold: 334 lines / 11536 bytes elided, no error signal detected — recove…
  last  line: [ERROR] Failed to execute goal: 1 module did not compile
```

The head is elided *and marked*; the tail — the only error line in the payload — survives.

`anchors_survive_an_error_bearing_payload` still sweeps 4 densities × 4 caps with narrow lines and
asserts both anchors verbatim. `unaffordable_anchors_are_elided_and_marked_at_both_ends` pads the
ends independently and asserts the cap holds and the padded end carries a marker.
`a_wide_first_line_cannot_escape_the_cap` is the width sweep above;
`a_wide_head_anchor_does_not_cost_the_tail_its_place` is the `java -cp` case;
`the_last_resort_fallback_does_not_fund_an_unaffordable_head` covers `bounded_tail_fallback`
directly.

**The widths in those tests were chosen by bite-check, not by eye, and that mattered.** A first
version padded both ends to 4 KB and passed *with the width rule reverted*: at that width an
unconditional anchor overshoots the 2,560 B ceiling, `bounded_tail_fallback` takes over, and the
test was measuring the safety net rather than the rule. The discriminating band is ~2,300 B, where
an unconditional anchor still fits the ceiling — the exact band in which the old code returned an
over-cap result. Same class of problem in three other places: the width sweep asserted `<= ceiling`
when its payload (no error content) has no claim on the 25% allowance and should assert `<= cap`;
the `java -cp` classpath was 3.2 KB and needed to be ~2.3 KB; and the pytest fixture's `E` run was
two lines, shorter than one marker, so the per-gap honesty gate emitted it verbatim and
`continues_block`'s `E ` shape was never load-bearing. All four are fixed and all now fail when the
fix behind them is reverted.

**When error content alone exceeds the budget the stage ranks and drops.** Regions nearest the end
are funded first (a failure summary is conventionally last), earlier ones are elided, and the marker
over them says so and counts them. It no longer gives up and returns everything.

## Retention, measured directly through the stage

The harness's retention half drives the shipped `mfd shape`, which is still the P0 content-blind
head/tail backstop — the 1.4e stage is not composed into it until task 1.6. So retention is measured
here at stage level, by `stages::truncate::tests::every_injected_marker_survives_truncation`, against
every marker text in `markers.json` at every position.

| Fixture | Lines | Raw | Detected lines | Shaped | `truncated` | Markers retained |
|---|---:|---:|---:|---:|---|---|
| `cargo-test-long` | 287 | 8,862 B | 16 | 2,025 B | true | 3/3 (early, mid, late) |
| `jest-test-long` | 298 | 7,578 B | 12 | 2,036 B | true | 3/3 (early, mid, late) |
| `docker-build-fail` | 45 | 2,231 B | 2 | 2,231 B | false (below threshold) | 2/2 |
| `git-fail` | 1 | 105 B | 1 | 105 B | false (below threshold) | 1/1 |

Both truncating fixtures now land **under** the 2,048 B cap; the first delivery's 2,428 B overrun on
`cargo-test-long` is gone. Two changes paid for it, and both are improvements in their own right:
context windows no longer reach across a blank line (`block_start`/`block_end`), which stopped the
verdict line from hauling in cargo's 800-byte rustc invocation as "context"; and a gap whose marker
would cost more than the lines it replaces is now emitted verbatim.

### What the retention number is worth

9/9 overstates the evidence and is recorded here with its limits.

- **3 of the 9 are below-threshold passthroughs.** `docker-build-fail` (45 lines) and `git-fail`
  (1 line) never reach truncation at all, so their 3 markers test the threshold check, not
  retention.
- **The 6 non-trivial markers come from 2 fixtures of the same 2 runners** — one `cargo test` run
  and one `jest` run. Marker retention across *other* runners, other languages, and other output
  shapes is not evidenced by this number.
- Position independence is covered separately and synthetically by `an_error_at_any_position_survives`
  (error placed at lines 0, 1, 100, 250, 499 of a 500-line payload), because real fixtures cannot
  place a marker at an exact index on demand.

`the_mid_marker_p0_drops_is_retained` asserts the P0 drop as an explicit *precondition* before
asserting the 1.4e retention, so it cannot pass vacuously if the backstop's behavior ever changes.

## Detector recall — the gaps this pass closed

An end-to-end probe drove 300-line zero-exit wrapper payloads (a real failure block in the middle,
150 ordinary lines either side) through the stage at default opts. Before / after:

| Wrapper | Error-block lines retained, before | After | Raw | Shaped |
|---|---|---|---:|---:|
| `go test` (`--- FAIL: TestPaymentFlow` + detail + `FAIL\tpkg`) | 2/3 | **3/3** | 13,431 B | 2,031 B |
| `npm ERR! code ELIFECYCLE` / `errno 1` / `Exit status 1` | 0/4 | **4/4** | 13,410 B | 2,010 B |
| `[ERROR] Failed to execute goal …` / `[INFO] BUILD FAILURE` | 0/3 | **3/3** | 13,451 B | 2,008 B |

Rules added (`the_shapes_that_used_to_be_missed_are_detected` asserts one line per shape):

- **R2 widened** — an all-uppercase `FAIL`/`FAILED`/`FAILURE` **token anywhere in the line**, plus
  the capitalized `Failed …` at line start. Catches go's `--- FAIL: TestFoo`, MSBuild's
  `Build FAILED.`, Maven's `[INFO] BUILD FAILURE`, dotnet's `Failed TestMethod1 [12 ms]` and
  `Failed!  - Failed: 1, …`. Lowercase `fail` still never matches, and the token boundary keeps it
  off identifiers such as `MARKER_GIT_FAIL_a12f`.
- **R5 widened** — `❌` (U+274C) added to the failure-glyph set.
- **R13 bracketed severity** — `[ERROR]`, `[FATAL]`, `[SEVERE]`, `[CRITICAL]` (Maven, Gradle, most
  Java/CI loggers). R1 could not see these because the keyword is not the first token.
- **R14 prefixed severity** — the `ERR!` token (`npm ERR!`, `gyp ERR!`) and npm 10+'s
  `npm error …` / `pnpm` / `yarn`. `npm` is one of the four corpus command classes in the shipping
  hook allowlist, so this was a live gap.
- **R15 exit-code echoes** — non-zero `exit code: N` / `exit status N` / `exited with status N` /
  `rc=N`, make's `: *** ` line, `Segmentation fault`, `core dumped`. Every numeric form requires the
  number to be non-zero.
- **R16 linter per-problem lines** — ESLint's `  12:5  error  'x' is …` and ruff/flake8's
  `src/app.py:1:1: F401 …`. Their summary lines were already caught by R4; the lines naming the
  actual problems were not. mypy already worked via R10.

### pytest, which was losing its failure detail entirely

Second-pass finding. A 300-line zero-exit wrapper with a real pytest failure block in the middle
retained **2 of 7** meaningful lines: the agent learned *that* a test failed and not *why*, on one of
the most common runners. Two causes compounded — `====== FAILURES ======` was not detected at all
(the token test fails on `FAILURE`'s trailing `S` and on `FAIL`'s following `U`), and the blank line
after the `___ test ___` separator ended the block before the traceback started. Identical under
`TestRunnerFailure`.

Fixed by adding `FAILURES` to R2's token list and `E ` / `>` / `_` to `continues_block`'s literal
shapes. Now **7/7 under both profiles**, including the line that matters:

| Line | Before | After |
|---|---|---|
| `=================================== FAILURES ===================================` | LOST | KEPT |
| `________________________________ test_subtract _________________________________` | LOST | KEPT |
| `    def test_subtract():` | LOST | KEPT |
| `>       assert subtract(3, 1) == 2` | LOST | KEPT |
| **`E       assert 1 == 2`** | **LOST** | **KEPT** |
| `tests/test_a.py:7: AssertionError` | KEPT | KEPT |
| `1 failed, 3 passed in 0.03s` | KEPT | KEPT |

`a_pytest_failure_block_survives_end_to_end` asserts all seven under `Generic` and
`TestRunnerFailure`.

Review also measured blank-separated Java `Suppressed:` at 2/4 from the same blank-line rule. The
blank-line stop is kept: it costs nothing on Rust panics (10/10), Java `Caused by:` chains (6/6),
cargo `failures:` blocks (10/10), ESLint (4/4), go (3/3), npm (5/5) or Maven (4/4), and removing it
is what let a verdict line haul in cargo's 800-byte rustc invocation as "context". `Suppressed:` is
recorded as a known 2/4, not fixed.

### Documented limitation: English only

A localized toolchain (`erreur:`, `Fehler:`, `エラー:`) is **not** detected and no rule attempts it.
Every rule here earns its recall by matching a shape a passing log does not produce; a guessed
translation table has no fixture behind it and would spend precision — the one thing there is a bar
for — on a case P1 has never seen. Recorded, not closed.

## Benign false positives, and what the number is

Zero flagged lines across the whole benign corpus:

| Benign fixture | Lines | Flagged (Rust) | Flagged (JS port) |
|---|---:|---:|---:|
| `cargo-build-clean` | 59 | 0 | 0 |
| `cargo-test-all-pass` | 264 | 0 | 0 |
| `git-log-clean` | 15 | 0 | 0 |
| `npm-install-clean` | 20 | 0 | 0 |
| `grep-source-clean` **(new)** | 49 | 0 | 0 |
| **total** | **407** | **0** | **0** |

### R2, narrowed — and why the old number could not have caught it

Second-pass finding, and the one that most changes what the false-positive number *means*. R2's
uppercase-`FAIL` scan matched a whole token **anywhere** in the line. Ten shapes fire under that
rule, all of them ordinary output from `grep`/`rg` over source, `cat` of a doc or config, or
`--help` text — plain Bash calls in the `generic-noisy-other` and `vcs-log` corpus classes:

```
status: one of PASS, FAIL, SKIP          tests/FAIL/case-1.snap
--on-error FAIL|WARN                     fixtures/FAIL.txt
{"status":"FAIL"}                        == FAILURE MODES DOCUMENTED ==
Status::FAIL => retry(),                 enum Verdict { PASS, FAIL }
VALUES ('FAIL');                         | FAIL | 0 | none |
```

**The old 0/358 said nothing about this**, because `bench/benign` was four cargo/git/npm fixtures
and contained none of these shapes. A clean number over a corpus that cannot exercise the rule is
not evidence about the rule.

R2 now requires the token to be at a position that *reports* a failure rather than names one:
**banner** (starts the line; `FAIL`/`FAILED` only), **labelled** (followed by `:`), or **terminal**
(preceded by whitespace, followed by nothing but whitespace and decoration `. ! = - * #`).

This is narrower than the ruling's "first, last, or followed by `:`" in two respects, and **both
were needed** — the literal predicate still admits three of the ten. The leading byte must be
whitespace rather than any non-word byte, which is what rejects `{"status":"FAIL"}` and
`VALUES ('FAIL');`; and the trailing run is restricted to decoration rather than any
non-alphanumeric, which is what rejects `enum Verdict { PASS, FAIL }`. No recall was traded for it:
every shape that fired before still fires, asserted line by line in
`narrowed_r2_still_fires_on_every_shape_that_needs_it` (banner, labelled and terminal forms,
including pytest's `====== FAILURES ======`, which the literal "last" reading would also have lost).

R15's `rc=` needed the same treatment — its lead test accepted any non-word byte, so the version
string `v1.2.3-rc=1` read as a return code. It now requires whitespace or start-of-line.

**A benign fixture in the grep/cat/help class was added**, `bench/benign/grep-source-clean` (49
lines), carrying all ten shapes plus `v1.2.3-rc=1`, a verdict table, a `--help` dump and a git-log
excerpt. Additive only; the four existing fixtures are untouched. The false-positive number now has
a denominator that covers R2. `mentioning_fail_is_not_reporting_one` asserts the eleven lines
individually so a regression names the line rather than just moving a count.

**The old "precision: 100%" figure was not precision, and the harness no longer calls it that.**
`(fixtures − flagged fixtures) / fixtures` is *specificity*, not precision: precision is TP/(TP+FP),
and the benign set has no error content by construction, so TP is 0 always and the ratio is
undefined. Over four fixtures it also quantized in 25-point steps, which made "≥95%" reachable only
at exactly 100%. The harness now reports the **line-level false-positive count** — a real
denominator, 358, and a real bar, zero — and prints the fixture-level figure beside it under its
own name.

The traps the corpus carries, and the rule that defuses each:

- **`--error-format=json`** on all 24 `Running \`rustc …\`` lines in `cargo-build-clean`. R1 requires
  the severity keyword to *introduce* the trimmed line and be followed by `:` or `[`.
- **`test result: ok. 0 passed; 0 failed; 0 ignored`**, verbatim in `cargo-test-all-pass`. R4 counts
  only *non-zero* digit runs.
- **`kill-switch, fail-open`** in `git-log-clean`'s commit subject. No rule does a bare keyword
  search for "fail"; R2 is uppercase-only apart from the start-anchored `Failed`.
- **Version and timestamp digits** (`v3.20.10-114-ga410d2306e5`). R4's digit run must not be preceded
  by a word character, `.` or `-`.

Five more traps were found by review *outside* the fixture set — plausible lines the pre-hardening
rules fired on — and are now pinned as tests
(`benign_prose_that_counts_errors_is_not_an_error`):

| Line | Fired via | Fix |
|---|---|---|
| `The linter found 12 errors last release, now 0.` | R4 | R4 now requires the counted word to **end its clause** (`3 failed,` is a tally; `12 errors last release` is prose) |
| `abc1234 fix: 3 errors in parser` (a git-log subject; `vcs-log` is a corpus class) | R4 | same |
| `* fix: error handling improved in 2 error paths` | R4 | same |
| `1 failure tolerated by policy` | R4 | same |
| `Exception: this section is optional` | R1 + R9 | `exception` removed from R1's keyword list; R9 now requires a qualifier in front of `Error`/`Exception`, so `ValueError:` flags and a bare `Exception:` does not |

Twelve further trap lines guard the *new* rules specifically
(`the_new_rules_do_not_fire_on_their_own_traps`): `[INFO] BUILD SUCCESS`, `exit code: 0`, `rc=0`,
`procrc=1`, `MYERR!`, `2024-01-02 10:11:12 info starting build`, and others.

## Rust / JS detector agreement

The harness's rules are a manual port of `detector.rs`. Both sides were dumped and diffed after the
rule additions and again after the R2 narrowing — **identical, all 9 fixtures, same line numbers,
not merely the same counts**:

```
$ node bench/injected-errors/harness.mjs --dump-flagged
cargo-test-long     16  [17, 127, 237, 249, 251, 253, 254, 259, 261, 262, 266, 268, 269, 274, 279, 287]
jest-test-long      12  [1, 11, 121, 231, 243, 245, 260, 262, 277, 279, 294, 295]
docker-build-fail    2  [30, 43]
git-fail             1  [1]
cargo-build-clean    0  []
cargo-test-all-pass  0  []
git-log-clean        0  []
npm-install-clean    0  []
grep-source-clean    0  []

$ diff rust-flagged.txt js-flagged.txt   # rust side from detector.rs's rules
(no output)
```

The narrowing changed no fixture verdict: the FAIL-family lines in `cargo-test-long` and
`jest-test-long` are banners or terminal forms, and R3 independently covers libtest's.

That list is now pinned on the Rust side by
`detector::tests::flagged_line_numbers_match_the_js_port`, so a change to either implementation
breaks a test rather than drifting quietly. `--dump-flagged` is the reproducible other half.

## Per-profile behavior — `TestRunnerFailure` (finding #2)

The frozen 1.3f interface documents `ShapeProfile::TestRunnerFailure` as "the class with the
strictest retention requirement: truncation must not cut through the failure-summary region".
Truncation is this stage, so the behavior lives here. The first delivery left it unimplemented and
asserted `generic.output == test_runner.output`, which pinned the feature shut; that test is gone.

Under `TestRunnerFailure`, near-adjacent error spans merge across a short bridge (≤ 8 lines **and**
≤ 400 bytes — the byte guard is what stops a single 800-byte compiler invocation being swallowed to
keep two error lines contiguous), so a marker cannot land on the handful of unflagged lines inside a
failure block. `the_test_runner_profile_keeps_a_failure_summary_uncut` drives a zero-exit two-suite
wrapper whose failure block carries six lines of the failing test's own captured stdout, and asserts
that `Generic` *does* cut through it (precondition) and `TestRunnerFailure` does not.

**Merge note for the two legs.** `opts.rs` belongs to `leg/p1-mcp`, which has shipped
`ShapeProfile::protects_failure_summary()` / `ShapeOpts::protect_failure_summary()` for exactly this
decision. This leg cannot edit that file and the helper does not exist on its base, so
`error_regions` matches on `opts.profile` directly. The match site carries an all-caps
`RECONCILE THIS MATCH TO THE HELPER` comment so the merge is findable.

## Error blocks are kept whole (finding #4)

A region no longer stops at a fixed two lines after the flagged line. It grows over whatever
*continues* the block — strictly deeper indentation, or the `at ` / `-->` / `|` / `= note:` /
`= help:` diagnostic shapes — bounded at `REGION_MAX_LINES` (24) so a pathological payload cannot
pin itself whole. Requiring *strictly* deeper indentation is what keeps this bounded in practice:
jest prints `  × failing` and `  ✓ passing` at the same indent, so a flagged jest line stops at the
next test instead of absorbing the suite.

- `an_error_block_is_kept_past_the_fixed_two_line_window` — a real Rust panic keeps
  `my_crate::do_thing` and `my_crate::main`, the frames the old window dropped while keeping
  `rust_begin_unwind` and `core::panicking::panic_fmt`.
- `a_runaway_continuation_block_is_bounded` — 1,000 indented lines under one flagged line stay
  bounded and inside the cap.

Context windows (`CONTEXT_BEFORE`/`CONTEXT_AFTER`) now stop at a blank line, since a paragraph break
means the next line belongs to a different block.

### Marker honesty

The marker's claim is conditional on the gap's actual contents. `no error signal detected` over a
gap holding flagged lines is a positive instruction not to run the recovery fetch, on the one region
where the fetch is worth running; it is now impossible. A gap whose content was dropped for budget
reads `… including N error lines dropped to fit the budget …` instead.

`every_dropped_error_line_is_counted_by_the_marker_that_covers_it` checks this by conservation
rather than by wording: every flagged line in the input is either present in the output or counted
by exactly one marker. `a_gap_with_no_error_signal_still_says_so` checks the clean claim is still
used when it is true.

## Known trades, recorded rather than fixed

Four things review measured that are deliberately left as they are.

**R4's clause-terminator requirement cost three real count lines.** mypy's
`Found 5 errors in 3 files`, clang's `1 error generated.` and gcc's
`2 errors and 1 warning generated.` all flagged before the tightening and no longer do — they are
shape-identical to the prose false positives the tightening targeted (`The linter found 12 errors
last release`), and no predicate separates them without giving the prose back. Mitigated: the
per-problem lines still flag via R10, so what is lost is the count line, not the diagnostics behind
it. (`Found 3 errors.` — terminator present — does still flag.)

**`continues_block` was over-credited, and its docstring is corrected.** Strict-deeper indentation
never matches at equal indent, so npm's `npm ERR!` run, Maven's `[ERROR]` run and flat `error:`
blocks are held together by each line being flagged in its own right plus `CONTEXT_AFTER = 2`, not
by continuation. A same-indent block with one unflagged line in it keeps 3 of 4. Continuation does
real work for genuinely indented blocks — Java `at` frames, Rust backtrace frames, jest detail, go's
`    file_test.go:42:` line, pytest's traceback — and that is now what the doc claims.

**The cap is unachievable below ~85 B**, because one rendered marker is ~104 B. Documented in
`truncate.rs`'s module docs; no `debug_assert`, because a small cap is a legitimate caller choice
and the stage degrades honestly (it still shrinks, `truncated` stays true). The default is 24× that
floor.

**`TestRunnerFailure` can lose to `Generic` at a far-below-default cap.** At gap = 8 lines and
cap = 700, the bridged region is too large to fund whole, so the profile drops a tag `Generic`
keeps. Noted, not fixed: 700 B is roughly a third of the P2-derived default, and the fix would be to
make bridging budget-aware, which is more machinery than the case justifies.

## Anchors (finding #6 of the first pass)

Affordable anchors are funded **before** anything else, one line each. Previously a 541-line payload
with 40 error lines could shape to output whose first *and* last lines were both elision markers,
losing the command echo and the final verdict; the only anchor test used an error-free payload and
so never saw it. `anchors_survive_an_error_bearing_payload` sweeps four density/budget combinations
on an error-bearing payload and asserts both anchors verbatim.

That fix was correct but incomplete — it made the anchors unconditional, which is what created the
cap escape and the silent tail drop the second pass closed. See *Anchors* above for what replaced
it. The narrow-line sweep here is unchanged and still passes; it is the wide-line sweep beside it
that the first pass was missing.

## Harness run

`node bench/injected-errors/harness.mjs`, after `cargo build --release -p mfd`:

```
=== RETENTION (against the real, currently-shipped mfd shape backstop) ===
  ok    cargo-test-long [early]: retained
  FAIL  cargo-test-long [mid]: marker dropped by shaping — "test test_120_marker_mid ... FAILED"
  ok    cargo-test-long [late]: retained
  ok    jest-test-long [early]: retained
  FAIL  jest-test-long [mid]: marker dropped by shaping — "  × t120_marker_mid"
  ok    jest-test-long [late]: retained
  ok    docker-build-fail [early]: retained
  ok    docker-build-fail [fail-point]: retained
  ok    git-fail [only]: retained
retention: 7/9 (77.8%)

=== BENIGN FALSE POSITIVES (line level, over bench/benign) ===
  clean  cargo-build-clean (59 lines)
  clean  cargo-test-all-pass (264 lines)
  clean  git-log-clean (15 lines)
  clean  grep-source-clean (49 lines)
  clean  npm-install-clean (20 lines)
false positives: 0 / 407 benign lines (0 / 5 fixtures) — bar: 0

=== VERDICT ===
RETENTION: FAIL (2 marker(s) dropped) — EXPECTED, AND NOT A DETECTOR RESULT.
  This half drives the shipped `mfd shape` binary, whose cmd_shape still calls shape::shape —
  the P0 content-blind head/tail backstop. stages::truncate is not on that path until task 1.6
  composes the pipeline (a one-line change in crates/shape/src/lib.rs, outside 1.4e's files).
  The stage-level tests in crates/shape/src/stages/truncate.rs prove these same markers are
  retained. PENDING 1.6 PIPELINE WIRING — do not read this as a detector or truncation failure.
BENIGN FALSE POSITIVES: PASS (0 flagged)

Harness is RED. The only red half is retention, and it stays red until 1.6.
```

Exit code 1, deliberately. **The retention half is red by construction and stays 1.6's to close**:
the harness pipes fixtures through the shipped `mfd shape` binary, whose `cmd_shape` calls
`shape::shape` (the P0 backstop), not `stages::truncate`. Nothing in 1.4e's scope can change which
function that binary calls. The two `FAIL` lines above name exactly the two markers the stage-level
tests prove are retained.

## Known gaps routed onward

1. **Composition (1.6).** The harness's retention half stays red until `stages::truncate` replaces
   `shape::shape` on the shipped path. Nothing else is needed to close it.
2. **Marker spoofing (1.6).** A payload containing its own `[manifold: …]` line is indistinguishable
   from one this stage wrote. A marker convention that cannot be forged is a crate-wide decision,
   not one stage's. Noted in `truncate.rs`'s module docs.
3. **JS/Rust detector duplication (1.6).** Still a manual port; both single-source-of-truth routes
   remain outside this leg's single-writer scope (an `mfd detect` subcommand means editing
   `crates/mfd`; one shared pattern table means adding `regex` to `crates/shape`'s frozen 1.3f
   manifest). The guard is now a pinned line-number list on both sides rather than a recorded count.
4. **Sub-line truncation is out of scope and unclosed.** The stage is line-granular, so a payload
   that is one enormous line passes through unshaped (`one_enormous_line_is_passthrough`) — it is
   below `MIN_LINES`, so nothing can be elided without tearing the line. No stage in the pipeline
   can currently shrink it. Note this is now the *only* remaining wide-line exposure: a wide line
   anywhere in a multi-line payload, first position included, is elided and marked rather than
   funded. The previous revision of this section described the exposure as "a single line larger
   than `max_shaped_bytes` overruns it", which understated it — see *Anchors*.
5. **Non-English error text.** See *Documented limitation* above.
6. **`No such file or directory` is deliberately not a detector rule.** A real error signal, but also
   ordinary output from tooling probing for optional files, and no fixture forces the call.
   Deny-by-default: documented in R12 rather than guessed at.
7. **Recall has no denominator.** Closing that needs a labelled error-line corpus, which is a
   fixture-track question, not one this leg can answer.

---

## Status after task 1.6 (appended; nothing above was edited)

Everything above is the record of the 1.4e run and is left as written — including the harness
transcript, which was red at the time and for the reason it gives. Items 1-3 of *Known gaps routed
onward* were routed to 1.6 and are now closed; the rest stand.

1. **Composition — CLOSED.** `crates/shape/src/lib.rs` composes stages 1.4a-e, and `cmd_shape` /
   `hook post` both call it. Retention on the harness went **7/9 → 9/9, exit 1 → 0**, on that
   change alone. Both previously-dropped markers (`test test_120_marker_mid ... FAILED` and
   `  × t120_marker_mid`) are retained.
2. **Marker spoofing — CLOSED.** The convention is a property, enforced upstream of every
   marker-emitting stage: in output Manifold replaced, a line beginning with `[manifold` was
   emitted by Manifold. `neutralize_foreign_markers` prefixes a backslash to payload lines that
   would begin with it, running after the ANSI strip so an escape-hidden marker cannot slip past.
   Scoped to replaced output — passthrough is byte-identical and carries no Manifold framing for a
   payload marker to be confused with.
3. **JS/Rust detector duplication — CLOSED.** 1.6 owns `crates/mfd`, so it took the `mfd detect`
   route; the frozen `crates/shape` manifest is untouched. The 165-line JS port is deleted and
   `harness.mjs` shells out to the real detector. Equivalence was verified before deletion, not
   asserted: `--dump-flagged` output is byte-identical across all nine fixtures.
4. **Sub-line truncation — STILL OPEN, deliberately.** 1.6 looked and left it: bounding a
   single-enormous-line payload needs sub-line truncation, and the composed pipeline has no
   cheaper way to do it than the stage would. Stated honestly: **large single-line output is never
   shaped.** Not "passes through unchanged and might be improved later" — the hook now refuses a
   replacement for it outright, because a pointer header on top of an uncuttable line is larger
   than the line. Pinned by `shape::tests::a_single_enormous_line_still_passes_through_unshaped`
   and, at the hook level, by
   `one_ansi_code_cannot_flip_a_huge_single_line_into_a_larger_reply`.
5-7. Unchanged.

### Detector rule change made in 1.6

R2's banner branch now requires `indent_of(line) == 0`. `body_of` strips leading whitespace before
any rule sees a line, so an *indented* `FAIL`/`Failed` token read as one that starts the line, and
`cat`/`grep -r`/diff of indented source flagged: `    FAIL => handle(),`, `    FAIL = 2`,
`    Failed = 2`. A real banner is emitted at column 0 by construction. The labelled and terminal
positions are untouched and still match at any indentation. **No fixture's flagged-line set
changed** — the numbers below are identical before and after, which is expected: the shapes this
kills were found by review, and the benign corpus contains none of them.

```
cargo-test-long     16  [17, 127, 237, 249, 251, 253, 254, 259, 261, 262, 266, 268, 269, 274, 279, 287]
jest-test-long      12  [1, 11, 121, 231, 243, 245, 260, 262, 277, 279, 294, 295]
docker-build-fail    2  [30, 43]
git-fail             1  [1]
cargo-build-clean    0  []
cargo-test-all-pass  0  []
git-log-clean        0  []
npm-install-clean    0  []
grep-source-clean    0  []
```
