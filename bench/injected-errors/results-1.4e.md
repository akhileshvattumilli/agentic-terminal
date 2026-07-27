# 1.4e results — error-biased truncation + detector

Captured 2026-07-26 on branch `leg/p1-truncate`. Commands and their raw output are reproducible
from a clean worktree; every number below came from a run, none is estimated.

- Detector: `crates/shape/src/stages/detector.rs`
- Stage: `crates/shape/src/stages/truncate.rs`
- Harness: `bench/injected-errors/harness.mjs` (1.2's placeholder replaced)

## Headline

| Acceptance criterion | Bar | Measured |
|---|---|---|
| Marker retention through the 1.4e stage | 100% | **9/9 (100%)** |
| Detector recall on truncation-reachable markers | 100% | **6/6 (100%)** |
| Detector precision on `bench/benign` | ≥95% | **100%** (0 false positives, 4/4 fixtures, 0/358 lines) |
| `cargo test --workspace` | green | **59 tests in `shape`, 0 failures** (workspace all green) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean | **clean** |

## Retention, measured directly through the stage

The harness's retention half drives the shipped `mfd shape`, which is still the P0 content-blind
head/tail backstop — the 1.4e stage is not composed into it until task 1.6. So retention is
measured here at stage level, by `stages::truncate::tests::every_injected_marker_survives_truncation`,
against every marker text in `markers.json` at every position.

| Fixture | Lines | Raw | Detected lines | Shaped | `truncated` | Markers retained |
|---|---:|---:|---:|---:|---|---|
| `cargo-test-long` | 287 | 8,862 B | 16 | 2,428 B | true | 3/3 (early, mid, late) |
| `jest-test-long` | 298 | 7,578 B | 12 | 2,039 B | true | 3/3 (early, mid, late) |
| `docker-build-fail` | 45 | 2,231 B | 2 | 2,231 B | false (passthrough) | 2/2 |
| `git-fail` | 1 | 105 B | 1 | 105 B | false (passthrough) | 1/1 |

The **mid** markers are the ones that matter: `markers.json`'s `why_mid_is_at_risk` documents that
the P0 backstop provably drops both, and the harness run below confirms it still does. The stage
retains them. `stages::truncate::tests::the_mid_marker_p0_drops_is_retained` asserts the P0 drop as
an explicit *precondition* before asserting the 1.4e retention, so the test cannot pass vacuously if
the backstop's behavior ever changes.

Position independence is covered separately and synthetically by
`an_error_at_any_position_survives` (error placed at lines 0, 1, 100, 250, 499 of a 500-line
payload), because real fixtures cannot place a marker at an exact index on demand.

## The retention-vs-budget overrun (finding, not a defect)

`cargo-test-long` shapes to **2,428 B against a `max_shaped_bytes` default of 2,048 B** — a 380 B,
19% overrun. This is the priority order working as designed: its 16 detected lines plus context
exceed the budget on their own, the head and tail anchors shrink to nothing, and the stage still
refuses to drop error content. `jest-test-long`, with 12 detected lines, fits at 2,039 B.

This is not a corner case at the P2-derived ~2 KB cap, so **1.6 must decide what a composed
pipeline does with an over-budget result** rather than assuming the stage always fits.
`the_budget_overrun_is_bounded_and_only_where_expected` pins both numbers so the answer stays a
known quantity.

Error-free payloads always fit: `cargo-build-clean` (31,625 B → 2,037 B) and `cargo-test-all-pass`
(10,298 B → 2,037 B) both land under budget, as does the 500-line synthetic in
`error_free_payload_is_truncated_within_budget`.

## Precision, and why the benign fixtures are real traps

Zero false positives, at both granularities:

| Benign fixture | Lines | Flagged (Rust) | Flagged (JS port) |
|---|---:|---:|---:|
| `cargo-build-clean` | 59 | 0 | 0 |
| `cargo-test-all-pass` | 264 | 0 | 0 |
| `git-log-clean` | 15 | 0 | 0 |
| `npm-install-clean` | 20 | 0 | 0 |

The traps these fixtures carry, and the rule that defuses each:

- **`--error-format=json`** on all 24 `Running \`rustc …\`` lines in `cargo-build-clean`. 1.2's
  placeholder flags every one of them. R1 requires the severity keyword to *introduce* the trimmed
  line and be followed by `:` or `[`; these lines start with "Running".
- **`test result: ok. 0 passed; 0 failed; 0 ignored`**, verbatim in `cargo-test-all-pass`. R4 counts
  only *non-zero* digit runs before a counted word, so `0 failed` is silent and `3 failed` is not.
- **`kill-switch, fail-open`** in `git-log-clean`'s commit subject. No rule does a bare keyword
  search for "fail"; R2's banner rule is uppercase-only and start-anchored.
- **Version and timestamp digits** (`v3.20.10-114-ga410d2306e5`). R4's digit run must not be
  preceded by a word character, `.` or `-`.

**Metric caveat, stated because it limits what this number proves.** Fixture-level precision over
four fixtures is quantized in 25-point steps — 95% is only reachable at 100%, so the bar is really
"zero false-positive fixtures". The line-level figure (0 of 358 benign lines) is the more
informative one and is what `detector::tests::benign_fixtures_have_zero_flagged_lines` asserts. A
wider benign corpus would make the percentage mean more; that is a fixture-track question, not one
1.4e can answer by itself.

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

=== PRECISION (placeholder naive detector over the benign set) ===
  clean  cargo-build-clean
  clean  cargo-test-all-pass
  clean  git-log-clean
  clean  npm-install-clean
precision over benign set: 100.0% (bar: 95%, placeholder detector — not 1.4e's real one)

=== VERDICT ===
RETENTION: FAIL (2 marker(s) dropped) — expected today: no error-biased detector exists yet (1.4e), only the content-blind mechanical backstop (0.5/1.3).
PRECISION: PASS
```

**Precision flipped from FAIL to PASS** — that half of the harness is 1.4e's and it is green.
**Retention is still red, by construction, and stays 1.6's to close**: the harness pipes fixtures
through the shipped `mfd shape` binary, whose `cmd_shape` calls `shape::shape` (the P0 backstop),
not `stages::truncate`. Nothing in 1.4e's scope can change which function that binary calls —
composing the stages is task 1.6, and the harness goes fully green the moment it does. The two
`FAIL` lines above name exactly the two markers the stage-level tests prove are retained.

## Known gaps routed onward

1. **Composition (1.6).** The harness's retention half stays red until `stages::truncate` replaces
   `shape::shape` on the shipped path. Nothing else is needed to close it.
2. **Over-budget results (1.6).** See above — 2,428 B against a 2,048 B cap on a real fixture.
3. **JS/Rust detector duplication (1.6).** The harness rules are a manual port, not a shared table.
   Both single-source-of-truth routes were outside 1.4e's single-writer scope: an `mfd detect`
   subcommand means editing `crates/mfd`, and one shared pattern table means adding `regex` to
   `crates/shape`'s frozen 1.3f manifest. The guard is numeric — per-fixture flagged-line counts
   agree exactly across both implementations (16 / 12 / 2 / 1 injected, 0 / 0 / 0 / 0 benign) and
   are recorded above, so drift shows up as disagreeing numbers.
4. **Sub-line truncation is out of scope and unclosed.** The stage is line-granular, so a payload
   that is one enormous line passes through unshaped (`one_enormous_line_is_passthrough`). No stage
   in the pipeline can currently shrink it.
5. **Per-profile behavior is not wired (1.5).** `ShapeOpts::profile` is accepted and ignored;
   `profile_does_not_yet_change_behavior` records that as the current, deliberate answer.
   `TestRunnerFailure`'s failure-summary protection is 1.5's to add.
6. **`No such file or directory` is deliberately not a detector rule.** A real error signal, but
   also ordinary output from tooling probing for optional files, and no fixture forces the call.
   Deny-by-default: documented in R12 rather than guessed at.
