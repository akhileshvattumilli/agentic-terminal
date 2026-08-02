# Leg E — harness-truth hardening: the Leg D review's non-blocking findings

Ordered 2026-08-03. Leg D merged as `79282e0` after an APPROVE_WITH_FINDINGS review (zero blocking).
This leg closes the reviewer's non-blocking findings before 1.9b arms them, plus one parked
NEXT-STEPS loose end. Baseline at base `79282e0`: **339 passed / 0 failed / 1 ignored**, clippy
`-D warnings` clean, harness RED at exit 1 (expected while gap 20 stands) with the four standing
invariants: `retention: 6/10`, `shipping-path 0/4 scored`, `false positives 0/407`, exit 1.

## 1. What to build — five items, ONE COMMIT EACH, in this order

### (A) F1 — pin the vocabulary's MEANING, not just its names (MEDIUM)

The reviewer proved a one-word mutation (`unchanged_over_budget: "over-attributable"` →
`"within"` in `DECLINE_REASON_BODY_BUDGET`, `bench/injected-errors/harness.mjs:424-431`) leaves
`cargo test` green while the harness prints the exact HIGH-1 falsehood ("shaped body was WITHIN
the budget") about a dead shaper. The run stayed RED only via unrelated nets.

Fix, in `crates/mfd/tests/pipeline_1_6.rs`'s vocabulary pin
(`the_decline_reason_vocabulary_still_matches_what_the_harness_hardcodes`):
1. **Naming-convention assert**: no constant whose name ends `_over_budget` may map to `"within"`;
   none ending `_within_budget` may map to an `over-*` verdict.
2. **The stronger half, if it holds cleanly**: `every_decline_reason_is_reachable_and_named`
   already drives a real payload per reason and reads the committed record — cross-check
   attributability from the outside as `truncated == false && bytes_shaped == bytes_raw` per
   reason. If this half fights you (a reason class where the identity is not derivable from the
   envelope alone), ship item 1 alone and report why.

Acceptance: the reviewer's exact one-word mutation now fails a test, loudly, for the right reason.

### (B) F2 — a corpus fixture on the shipping half's liveness ERROR

Against the pristine six-fixture corpus with a dead `fit_to_budget`, the reviewer measured **zero**
liveness ERRORs on either half — every eligible fixture emits `reply_over_budget` and lands in the
adjudication/zero-scored nets instead. The branch that reads `decline_reason` and ERRORs — the
leg-D headline instrument — has no fixture exercising it.

Add ONE fixture to `bench/injected-errors/` (+ `markers.json` entry): ~2,000 B, ≥3 lines,
**dedup-resistant and monotonic-resistant** (must defeat every compression stage — a
sequential-name generator was collapsed by `monotonic` in Leg C and made a band look 10× too wide),
exit 0, inside the old `rawBytes <= 2048` reserve band. The reviewer's `band-probe` recipe is the
model: 250 lines / 2,000 B worked. Requirements:
- Healthy binary: the fixture must NOT false-fire on either half (it will legitimately shape or
  passthrough — pin whichever it is in the expected-adjudication table).
- Dead `fit_to_budget`: the fixture must produce the shipping half's liveness ERROR naming the
  reason mismatch — a real fixture now sits on the leg-D instrument.
- The four standing invariants must not change; the expected-adjudication table gains exactly your
  fixture's rows. Paste the before/after verdict-line diff.

### (C) Prereq-4 in the form it was asked for — the opts.rs sibling assert

RESUME-2026-07-29 §5 prerequisite 4 asked for `max_shaped_bytes < CC_PERSISTENCE_FLOOR_BYTES`
pinned **the way `byte_threshold` is** — i.e., beside the existing product-level assertion in the
profile-invariants test at `crates/shape/src/opts.rs:325`. Leg D covers this only transitively
through the harness table, and the transitive path's own failure message names an escape hatch a
1.9b editor could take. Add the one-line per-profile assert in that opts.rs test. Do NOT make any
product const `pub` to do it — mirror how the existing invariant reads its values.

### (D) Reword the unearned claim at `harness.mjs:668`

The comment asserts "Verified in both directions by the reviewer" — written before any review had
happened. It happens to be true now, but a sentence asserting another party's action is the exact
claim-class this project spends legs removing. Reword to state the verifiable fact and its
mechanism (the 2,999-char-lines measurement: eligible under Generic, bytes changed, output 3,059 B
vs the 2,048 B budget — the old `eligible && shaped > budget` check would false-ERROR a healthy
binary), not who checked it.

### (E) The parked store.rs comment fix (NEXT-STEPS loose end)

`crates/mfd/src/hook/store.rs:23-28` and `:67` still say pruning is "task 1.7" future work;
pruning shipped. Comment-only diff — zero executable change. Verify by confirming
`git diff <base> --stat -- crates/mfd/src/hook/store.rs` shows the file and
`cargo test --workspace` is unchanged at 339/0/1.

## 2. Files

- YOURS: `bench/injected-errors/harness.mjs` (items A-context/D only — A's assert lives in the
  Rust pin), `bench/injected-errors/markers.json` + new fixture dir (item B),
  `crates/mfd/tests/pipeline_1_6.rs` (item A), `crates/shape/src/opts.rs` **test module only**
  (item C), `crates/mfd/src/hook/store.rs` **comments only** (item E).
- NOT YOURS: everything else — `crates/*/src` executable code, `docs/**` (orchestrator),
  `crates/protocol/**`. Stop and report if an item seems to need one.
- Product-diff audit with your report: `git diff <base> --stat -- crates/` must show ONLY
  `pipeline_1_6.rs`, the `opts.rs` test-module lines, and `store.rs` comment lines.

## 3. Discipline (non-negotiable — docs/agent-workflow.md §6 in full)

- Absolute paths everywhere; `git -C <abs>` for every git command; cwd resets between calls.
- `MANIFOLD_HOME=<your scratch dir>` INLINE on the same command line as any `mfd` invocation.
- Bite-check EVERY new assert/fixture: commit first → mutate on a scratch **clone** (`git clone`,
  never `cp -r`) → prove the mutation landed (print the changed line) → run the covering check →
  right-reason failure → restore from snapshot, never any `git checkout`-family command. Run one
  deliberately-wrong-anchor control to prove your mutator aborts.
- Item A's bite-check IS the reviewer's mutation: flip `unchanged_over_budget` to `"within"` and
  show the new assert catches it.
- CRLF tree: EOL-agnostic anchors, abort unless exactly one match.
- No verdict through a pipe — file + bare exit code. No `jq`; use `node -e`. NEVER invoke the
  `claude` CLI. Repo LOCAL-ONLY: never push, never add a remote.

## 4. Report

Status (DONE | DONE_WITH_CONCERNS | BLOCKED | NEEDS_CONTEXT); five commit SHAs; per-item
file:line; pasted verification (test totals, clippy, harness before/after verdict diff for item B,
the four standing invariants unchanged); the full bite-check table incl. the wrong-anchor control;
product-diff audit; the concluding-from-absence answer.

It is always OK to stop and escalate with findings. Bad work is worse than no work. If a ruling
here looks wrong once you are in the code, say so with reasoning rather than implementing it.
