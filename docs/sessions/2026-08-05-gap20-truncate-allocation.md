# 2026-08-05 — Gap 20: `truncate.rs` allocation, both diagnosed faults fixed

**GATED 2026-08-06: REJECT → fix round applied.** `leg/p1-gap20-truncate` @ `ade3acf` (was `6646830`
at the gate), worktree `~/agentic-terminal-p1-gap20`, based on trunk `e5e33f2`. One file touched:
`crates/shape/src/stages/truncate.rs`. Implemented on Sonnet (Opus/Fable spend-limited); gated on
Opus/high; fix round on Opus/high. Gate report: `docs/reviews/2026-08-06-gap20-gate.md`.

## Result

**Every row below names the instrument that produced it.** The original version of this table did
not, and mixed three of them silently — retention rows were the generic `mfd shape` harness,
utilisation rows were the shipping `mfd hook post` path, and the one row where the two instruments
agree (shipping-path retention) was absent entirely. That omission is corrected here as a gate
condition, not because the number is flattering.

There are three distinct instruments in play and they do not measure the same thing:

- **generic `mfd shape`** — `bench/injected-errors/harness.mjs` against the generic CLI path;
- **shipping `mfd hook post`** — the real `TestRunnerFailure` profile through
  `crates/mfd/src/hook/post.rs`, which reserves ~100 B of pointer header and re-runs redaction;
- **direct stage** — `truncate()` called from a unit test with `ShapeOpts::default()`, no
  `fit_to_budget` wrapper and no pointer header. This is what the new floor test measures, and both
  its endpoints were measured in the fix round (pre-fix stage restored from `e5e33f2`).

| Instrument | Metric | Before | After |
|---|---|---|---|
| shipping `mfd hook post` | Budget utilisation, `-long` | 1256 / 2048 = **61.3%** | **1731 / 2048 = 84.5%** |
| shipping `mfd hook post` | Budget utilisation, `single-mid` | 1162 / 2048 = **56.7%** | **1636 / 2048 = 79.9%** |
| generic `mfd shape` | Budget utilisation, `-long` | 1120 / 2048 = **54.7%** | **2015 / 2048 = 98.4%** |
| generic `mfd shape` | Budget utilisation, `single-mid` | 1026 / 2048 = **50.1%** | **2043 / 2048 = 99.8%** |
| generic `mfd shape` | Retention over genuinely-at-risk markers | **6 / 10** | **8 / 10 (80.0%)** |
| generic `mfd shape` | Markers dropped | 4 | **2** (`-long` [early] and [mid]) |
| generic `mfd shape` | Markers recovered | — | `-long` [late]; `single-mid` [mid] (1/1) |
| **shipping `mfd hook post`** | **Retention (real `TestRunnerFailure` profile)** | **0 / 4** | **0 / 4 — UNCHANGED** |
| generic `mfd shape` | Benign false positives | 0 / 407 | **0 / 407** — unchanged |
| direct stage | `cargo-test-workspace-single-mid` output | **1026 B (50.1%)** | **2043 B (99.8%)** |
| direct stage | `cargo-test-workspace-long` output | **1120 B (54.7%)** | **2489 B** (over cap, `fit_to_budget` retries it to 2015) |
| — | `cargo test --workspace` | 501 / 0 / 8 | **506 / 0 / 8** (+5 new tests) |
| — | fault-injection (`-p manifoldd --features win32-fault-injection`) | 157 / 0 / 7 | **157 / 0 / 7** |
| — | clippy, both configs `-D warnings` | exit 0 | **exit 0** |

The two generic utilisation rows are **the leg's strongest result and its own record originally
omitted them**: on the generic path the 45%-under-budget defect is essentially closed (98.4% and
99.8%). They were surfaced by the gate's independent measurement, not by the leg.

The shipping-retention row is the row that decides the ruling below, and it is the row that was
missing.

### Reconciling the generic and direct-stage instruments — and what `-long` actually is

Measured in the fix round by running the pre-fix stage (`e5e33f2`) and the fixed stage directly,
against both EOL materialisations of each fixture:

| Fixture | pre-fix, direct | fixed, direct | generic `mfd shape` (gate) |
|---|---|---|---|
| `cargo-test-workspace-single-mid` | **1026 B** | **2043 B** | 1026 → 2043 |
| `cargo-test-workspace-long` | **1120 B** | **2489 B** | 1120 → 2015 |
| `cargo-test-long` | 2025 B | 2025 B | — (untouched by the fix) |

Two things fall out of this, and both matter to anyone reading the numbers again:

1. **`-long` in the gate report is `cargo-test-workspace-long`, not `cargo-test-long`** — the
   pre-fix direct figures reproduce the gate's generic "before" numbers to the byte (1026 and 1120),
   which settles the ambiguity. `cargo-test-long` is unchanged by this leg in either direction.
2. **The generic harness is NOT the raw stage.** They agree exactly when the stage's output already
   fits the cap (`single-mid`: 2043 both). They diverge when it does not: the stage returns 2489 B on
   `cargo-test-workspace-long` — legal, inside the 5/4 ceiling — and `lib.rs::fit_to_budget` then
   retries it down to the 2015 B the harness reports. So the two columns are **not**
   interchangeable, and quoting one as the other is the same category of error this table was
   corrected for.

**Budget utilisation is the metric that matters.** The defect was structural waste — a run ending
45% under budget with regions abandoned unevaluated. Marker count is downstream of that. But see the
ruling: utilisation improving is not the same claim as the owner-flagged criterion closing.

## RULING (orchestrator, 2026-08-06): Gap 20 does **NOT** close §12 criterion 3

Generic-path retention improved 6/10 → 8/10. **Shipping-path retention is unchanged at 0/4**, and
`bench/injected-errors/markers.json` states that `-long` is the **only** fixture that produces
shipping-path retention evidence at all. The corrected bar — verified as genuinely predating the
brief, having entered `markers.json` in `8a0784a` on 2026-07-28 — is

> *"Two repairs, EITHER of which alone would have funded at least one panic block in this payload."*

That bar **PASSES on the generic instrument and FAILS on the shipping one.**

Gap 20 is a **genuine allocator improvement** and is recorded as exactly that. It is **not** recorded
as closing criterion 3. The remaining blocker is the generic-vs-shipping budget gap of 284–407 B in
`crates/mfd/src/hook/post.rs` — that ~300 B is precisely the margin between meeting and missing the
bar in production, and it is tracked as its own leg, not as part of this one.

## ORCHESTRATOR ERROR: the brief's acceptance bar was wrong when it was written

`docs/briefs/p1-gap20-truncate-allocation.md` demanded **"exit 0, 0 markers dropped."**
`markers.json` — written 2026-07-28, **long before that brief** — already carried the prediction
quoted above. So the record predicted *at least one panic block per payload*, and the work delivered
exactly that on the generic path (`single-mid` 1/1, `-long` 1/3). **The bar was stricter than the
evidence supported, and I set it without checking the file that already contained the prediction.**
Recorded as my error rather than quietly relaxed after the fact — the verification is a verbatim
quote from a file that predates the brief, not a post-hoc reinterpretation.

Lesson, and it is the same one this build keeps re-learning: **an acceptance bar asserted without
checking the artifact that already answers it is a claim, not a criterion.**

## The gate: REJECT on evidence, and what closed it

The gate found **no correctness defect in the shipped allocator**. It rejected on evidence.

### CRITICAL — a named half of the fix reverted with the whole workspace green

Fault 2 is **two** changes, and only one was covered:

- (a) the step-2 loop stopped aborting — covered by
  `a_lower_priority_region_is_still_evaluated_after_a_split`;
- (b) step 3's `expand_anchors` call at `truncate.rs:214` stopped being gated behind `if !exhausted`
  — **covered by ZERO tests.**

Re-gating (b) while leaving the loop continuing left the truncate module 33/33 green and the full
workspace **504 / 0 / exit 0**. It is not inert: `single-mid` utilisation drops **1636 B → 1349 B
(79.9% → 65.9%)** on the shipping instrument, and **2043 B → 1881 B** on the direct stage. The suite
could not see a seventh of the budget being handed back, on the metric this record calls the one
that matters.

**Closed** by `anchor_expansion_still_runs_after_a_region_had_to_be_split`
(`crates/shape/src/stages/truncate.rs:1110`). The payload separates the three funding mechanisms by
inspection: line 0 is step 1's anchor, the region's lead-in context line is step 2's, and the
`HEAD_TAG_*` lines at indices 1.. can be funded by nothing but head expansion. The split marker is
asserted **first, as a precondition** — it is present in both the fixed and the re-gated state, so it
proves the mechanism under test was reached rather than standing in as the discriminator. Proven
two-sided: **FAILS** under the re-gate (`HEAD_TAG_00` absent, 407 B), **PASSES** unmutated (673 B).
Under the re-gate the whole workspace is now **RED**, where it was green at the gate.

### The absence finding: 20+ upper bounds, zero floors — on an under-utilisation fix

The gate swept every size assertion in the 33-test module: **20+ `<=` upper bounds and not one `>=`.**
A 100 B output passed all three of the leg's new tests. **The leg fixed *under*-utilisation and
shipped no instrument that could see under-utilisation** — the re-gate above is the live
demonstration, not a hypothesis.

**Closed** by `the_single_mid_fixture_keeps_the_budget_it_reclaimed` (`truncate.rs:1574`), the
module's first byte floor: **1953 B** on `cargo-test-workspace-single-mid` at the default 2048 B cap.

**The floor was computed, not chosen.** The fixture carries no `.gitattributes`, so it materialises
CRLF on a Windows checkout and LF on a POSIX one, and every byte count moves. All four states were
built and measured:

| | fixed | step 3 re-gated |
|---|---|---|
| CRLF checkout | 2043 B | 1881 B |
| LF checkout | 2026 B | 1847 B |

The band that discriminates on **both** checkouts is `(1881, 2026]` — bounded below by the best the
regression reaches and above by the worst the fix reaches. **1953 is its midpoint**: 72 B above
anything the regression can reach, 73 B below anything the fix does. Rounding out to 1900 or 2000
would sit inside one of the two margins and stop discriminating on one of the two checkouts. This is
§6's *"compute the band, don't pick a big number"* applied on the very allocator that produced that
scar.

### The disclosed gap was ruled a NON-ISSUE, and it aimed the gate at the wrong risk

The implementer disclosed that it had not mutated "remove the `break` from the fixed code" and asked
the gate to decide whether a termination test was owed. **Ruled: no.** `truncate.rs:190` is
`for &(from, to) in &error_regions(...)`, a bounded iterator over a finite `Vec` with no manual
cursor; §6's hang hazard is about hand-advanced loops. Same for both loops in `keep_region_tail`. The
one real `while` (`expand_anchors`) was traced: it terminates, and it survives being reached in the
new over-cap states. **No termination test warranted.**

Worth keeping as a method lesson: the disclosure was honest and correctly-shaped, and it still
pointed the gate at the wrong risk. The uncovered half was not the one that got disclosed.

### Two documentation defects, both fixed

- **`truncate.rs:454` (was inverted).** The trim justification said "`kept`'s LAST elements are
  nearest `to`" when they are the **farthest** — `kept` is built by a backward walk, so its *first*
  element is nearest `to`. The code was correct. A maintainer trusting the comment would "simplify"
  `kept.iter().rev()` to `kept.iter()` and start trimming the verdict first — silently, and with
  zero lower bounds in the module nothing would have caught it. The comment now states which
  direction each end of `kept` points and that the `.rev()` is load-bearing.
- **Module doc `:34` vs the step-2 loop's argument at `:184-189`.** The doc still said "**one**
  exception" while the loop argued at length that "one" names a *kind* of carve-out, not a usage
  count. Reconciled at the doc site, carrying the measured one-shot-token regression, so a next
  reader does not reintroduce the flag that was already measured as worse.

## Recorded as KNOWN, ACCEPTED and UNTESTED — deliberately not fixed

**MEDIUM, `truncate.rs:433`** — `len > max_line`, with `max_line = cap / ANCHOR_MAX_SHARE_DEN`
(512 B at the 2048 B default), now **permanently excludes any error-region line wider than cap/4 from
split-path funding**. This extends `anchor_is_affordable`'s *decorative-anchor* precedent to
detector-flagged *error content*, which is a **new semantic**: a 600 B `assert_eq!` diff or a long
panic message is now unfundable by the split path. **No test pins the band edge.**

This is recorded rather than changed. It is a design question — whether error content deserves a
different width rule from decoration — and a fix round is not the place to settle it. Both halves of
the `:433` guard were separately mutation-proven load-bearing at the gate (dropping the static clause
alone and the dynamic clause alone each killed a different, non-overlapping test), so this is a
question about the *threshold's semantics*, not about dead code.

**MEDIUM, `crates/mfd/src/hook/post.rs`** — the 284–407 B generic-vs-shipping budget gap named in the
ruling above. Identical payload, identical 2048 B cap: generic reaches 2015/2043 B, shipping reaches
1731/1636 B. `post.rs` documents a ~100 B pointer-header reserve and a redaction re-check, which
explains part but not all of it. **Not traced to a conclusion.** Out of scope for this leg's file;
tracked as its own leg, and it is the real remaining blocker on §12 criterion 3.

## The remaining 2 drops are a DIFFERENT finding, and it needs its own leg

Traced with instrumentation (removed before commit). `-long`'s trailing `3 targets failed` region is
highest-priority under the existing last-first ranking. Even with all four oversized rustdoc lines
now correctly excluded, it still holds ~22 short lines (Doc-tests headers, `-p X --test generated`
paths) that consume ~1935 / 2048 of the cap on their own. ~113 B remain before the ceiling exception
must cover the "late" cluster, which absorbs the rest — so [early] and [mid] are never reached with
meaningful room. Confirmed deterministic by calling `truncate()` directly, bypassing `lib.rs`'s
`fit_to_budget` retry wrapper (traced and ruled out as the cause).

The gate confirmed this is **characterization, not an unexplained result**: 98.4% budget utilisation
on the generic path rules out an early give-up, so `-long` [early] (line 17/450) and [mid] (204/450)
are **evaluated-and-unfunded, not skipped**.

### Why this does NOT contradict markers.json, though it looks like it does

markers.json states plainly: *"It is NOT re-ranking regions: nothing after the first region is
reached under ANY ranking, because the break at truncate.rs:197 is unconditional."*

That was **true of the pre-fix code and remains true as a diagnosis of the original bug.** Re-ranking
would not have fixed Gap 20, because ranking never got a chance to matter — the loop aborted first.
**Fixing the abort changed which explanation binds.** Now that later regions *are* reached, allocation
strategy becomes the binding constraint for the first time. The two statements describe different
states of the code, and a reader who takes markers.json's sentence as timeless will mis-triage the
follow-up. The gate independently reached and endorsed this reconciliation.

**Follow-up leg, NOT attempted here:** value-aware or knapsack-style selection instead of strict
last-first-greedy. The implementer flagged it and **deliberately declined to attempt it unscoped** —
correct, and the §8 behaviour this build asks for. It is a materially larger design change than the
brief authorised.

## Two self-corrections the implementer made, both worth keeping

1. **A purely dynamic width check is insufficient.** "Skip if it doesn't fit the remaining room" still
   funds a wide line encountered *early* in the backward walk, when room is plentiful — funding by
   accident of position. Fixed with a **static** bound extending the one real precedent
   (`anchor_is_affordable`, `cap / ANCHOR_MAX_SHARE_DEN`), rejecting on width alone and **skipping**
   rather than terminating the walk so smaller lines behind it are still considered. (This is the
   guard now recorded as a MEDIUM above: the fix is right, its *semantic reach* is what is untested.)
2. **"The one exception" means a KIND of carve-out, not a global one-shot token.** Gating the
   ceiling-overrun exception behind a one-shot flag **measurably regressed retention** — the token got
   spent on a trivial region, then blocked every later `keep_region_tail` call via `room == 0`.
   Reverted, with a comment so nobody reintroduces it. **Caught by measurement, not by review.**

Note how narrowly markers.json's own warning applied here: it explicitly cautions that an implementer
told there were *two* width precedents would mirror `block_start`'s blank-line rule, which **would not
have excluded the 810 B line** because lines 362/363/364 are all non-blank. The correction in that
file did its job.

## Where the changes are

- **Fault 1** — `keep_region_tail` at `truncate.rs:423-467`; static bound `truncate.rs:434`
  (`let max_line = cap / ANCHOR_MAX_SHARE_DEN;`), applied at `truncate.rs:439`
  (`if len > max_line || len > room - used`). Extends the one real precedent, `anchor_is_affordable`.
  **Both halves are load-bearing**, mutation-proven separately at the gate.
- **Fault 2, half (a)** — the step-2 loop, `truncate.rs:196-214`. The unconditional `break` is gone.
- **Fault 2, half (b)** — anchor expansion at `truncate.rs:220` now always runs; it was gated behind
  `if !exhausted`. **This is the half that had no test until the fix round.**
- **Fix round** (`ade3acf`) — `anchor_expansion_still_runs_after_a_region_had_to_be_split`
  (`:1110`), `the_single_mid_fixture_keeps_the_budget_it_reclaimed` (`:1574`), the corrected trim
  comment (`:454`) and the reconciled module doc (`:34`).

## Instrument techniques worth reusing

1. **A compiler warning as proof the mutation reached the binary.** A bite-check that removed only
   the static `len > max_line` clause made the build emit `warning: unused variable: max_line` —
   *positive evidence the clause was gone from the compiled artifact*, strictly stronger than
   `running N tests`, which only proves *something* compiled. Reach for it whenever a mutation
   orphans a binding.
2. **Running the killed test and its sibling in one invocation.** Printing `running 2 tests` with one
   failing and one passing proves in a single observation that two guards are independent rather than
   mutually masking, instead of inferring it from two separate runs.
3. **A precondition assertion that is deliberately non-discriminating.** The new C1 test asserts the
   split marker *first*. That assertion holds in both the fixed and the mutated state on purpose — it
   is there to prove the mechanism under test was reached, so that the failure of the *next*
   assertion means "expansion did not run" rather than "the payload never got to a split". This is §7
   applied to a test's own internals.
4. **Measuring the mutation's effect before writing the assertion.** Both new tests' thresholds come
   from running the fixed and the mutated tree and reading the numbers off — including, for the
   fixture test, both EOL materialisations, because the fixture has no `.gitattributes`.

## Verification, fix round (Opus/high, own numbers, both configs)

Predicted before running: workspace 504 → **506** (+2, exactly the two new tests); fault-injection
**unchanged at 157** (the run is `-p manifoldd`, which does not compile `shape`'s lib tests). Both
matched exactly.

| Run | Result | Exit |
|---|---|---|
| `cargo test --workspace` | **506 passed / 0 failed / 8 ignored**, 32 suites | 0 |
| `cargo test -p manifoldd --features win32-fault-injection` | **157 passed / 0 failed / 7 ignored**, 11 suites | 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 warnings | 0 |
| `cargo clippy -p manifoldd --features win32-fault-injection --all-targets -- -D warnings` | 0 warnings | 0 |

No flakes; nothing needed isolation. Exit codes taken from the commands directly, not read through a
pipe.

## Untouched and deliberately so

`lib.rs::fit_to_budget`, `crates/mfd/src/hook/post.rs`, the region-ranking/merging logic
(`error_regions`, `block_start`, `block_end`, `continues_block`), and every threshold constant. **No
budget was raised, and the fix round changed no algorithm** — it added tests and corrected comments.
