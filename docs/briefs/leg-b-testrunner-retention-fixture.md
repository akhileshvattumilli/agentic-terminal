# Leg B — `TestRunnerFailure` retention fixture (ruling 2)

Full rationale: `docs/p1-step1-rulings.md` ruling 2 and gap 14. Read ruling 2 before starting.

## The problem

`TestRunnerFailure` carries the **strictest** retention requirement of any profile and has **zero**
shipping-path retention evidence. All four injected-error fixtures are passthrough under their own
profile's thresholds, so `bench/injected-errors/harness.mjs` reports
`SHIPPING-PATH RETENTION: NO EVIDENCE, 0 of 9 markers scored`. §12 criterion 3 cannot claim
"retention verified under the shipping configuration."

Your job is to produce **one honest piece of evidence** that it does retain. Not a green checkbox —
evidence. There are two known ways to manufacture a fake pass here and the constraints below exist to
close both. If you find a third, report it rather than routing around it.

## Constraint 1 — exit 0 is mandatory, and the harness must enforce it

**This is the constraint most likely to be lost.** All four existing fixtures are *failing* commands:
`exit-code.txt` is 101 / 1 / 1 / 1. But `bench/injected-errors/harness.mjs:207` hardcodes
`hook_event_name: "PostToolUse"` for every fixture and **never reads `exit-code.txt`**.

In production a non-zero exit fires `PostToolUseFailure`, where `crates/mfd/src/hook/post.rs:79-82`
calls `record_failure` and returns `None` — no buffer, no shaping, ever. So if you grow a failing
fixture past its thresholds, the harness will happily shape it, score its markers, and print PASS
**for an event that structurally cannot occur in production.**

> [CORRECTION 2026-07-29] The line above is wrong about "no buffer": record_failure reserves a directory via store::reserve_meta_only and then commits a meta-only record (meta.json, no raw.out) via store::commit — see post.rs. "No shaping, no replacement" stands.

Required:
- Your new fixture carries `exit-code.txt` == `0`.
- The harness gains an assertion that routes fixtures by exit code: zero → `PostToolUse`, non-zero →
  `PostToolUseFailure`.
- **Expect this to re-report the existing four as structurally ineligible.** That is correct and
  intended. Do not soften it, do not special-case them to keep a number green. The gate standing
  getting worse-and-honest is the point. Say plainly in your report what the verdict block prints
  after your change.

The repo already knows this rule and applied it elsewhere: `bench/harness/README.md` Finding 2 states
*"any future benchmark task, dogfood measurement, or demo that wants to observe shaping must use a
command that exits zero."* It landed in `bench/tasks`, not here.

## Constraint 2 — the capture command is pinned

Use exactly:

```
cargo test --workspace --no-fail-fast --verbose || true
```

**Do NOT use the `2>&1 | cat` form** that `bench/tasks/manifest.json` task1 uses. Verified directly by
the orchestrator: `split_segments` (`crates/mfd/src/hook/profile.rs:341-390`) splits on `&` as well as
`|`, so that string yields `["cargo test … 2>", "1", "cat"]`, and segment 1 still contains `>`, which
`crates/mfd/src/hook/classify.rs:168` refuses (`'<' | '>' => return Err("redirection")`). It lands on
`Generic`. This is pinned by `crates/mfd/tests/profile_1_5.rs:312-327`.

A wrapper script is also useless here: `profile_of("./ci.sh")` → `Generic`, so it would prove Generic
retention, which is already 9/9 and vacuous for this profile.

**First action of this leg:** write a test asserting
`profile_of("cargo test --workspace --no-fail-fast --verbose || true") == TestRunnerFailure`. If that
does not hold, **stop and report** — the whole leg rests on it and improvising a different command
would silently change which profile you are proving.

## Constraint 3 — ADD a fixture, do not GROW one

Growing an existing fixture invalidates every hardcoded line-number table in the repo:
`crates/shape/src/stages/detector.rs:934-968`, `crates/shape/src/stages/truncate.rs:773-806`,
`crates/mfd/tests/pipeline_1_6.rs:495-535`, `markers.json`'s `expected_line_in_raw` fields and both
`why_mid_is_at_risk` narratives, and `truncate.rs:817-830`'s precondition that the mid marker sits
outside an 80-line head and 80-line tail.

## Constraint 4 — capture from the task1 workspace, not from this repo

`CC_PERSISTENCE_FLOOR_BYTES = 20_833` (`crates/shape/src/opts.rs:32`) sits only 353 B above
`TestRunnerFailure`'s 20,480 B byte threshold — a narrow band.

This repo's own suite cannot land in it: 323 test-name lines at ~65 B/line is ~24.5 KB in real-run
form, so any full-workspace capture here exceeds the floor, where real CC clamps inline `stdout` to
30,000 chars and supplies `persistedOutputPath` — a payload shape `harness.mjs` does not model.

`bench/tasks/repos/task1-cargo-mid-test-failure/` already ships a 3-crate workspace
(alpha-filler, textutils, zeta-filler) with a genuine mid-position failing test, measured at 317 lines.
Its test names are short (~35 B/line), so growing the filler counts past 400 lines lands ~450 lines at
~16 KB — over the line threshold, under the floor. **That is the only clean band.** Verify the real
numbers yourself; the above are estimates from a read, not measurements.

Note the profile is eligible on **lines OR bytes** (`crates/shape/src/lib.rs:122-124`), so clearing
400 lines is sufficient even under 20 KiB.

## What "real capture" means

A genuine execution, captured the way the corpus does it. The method is recorded once, in
`bench/corpus/manifest.json`'s `capture-method` field:
`<cmd> > raw.stdout.txt 2> raw.stderr.txt; echo $? > exit-code.txt`, no TTY/PTY.

The existing four ARE real executions of in-repo generated projects — you are matching that standard,
not inventing one. **Do not pad, do not hand-write, do not replicate blocks to cross a threshold.**
Record provenance: the exact command, the workspace it ran in, and how the filler was sized. There is
currently no README in `bench/injected-errors/` and no generator script — adding a short provenance
note is in scope and welcome.

The markers you place must be genuine error content at genuine positions (head / mid / tail), matching
the existing fixtures' `markers.json` schema: `position`, `text`, `expected_line_in_raw`,
`information-class`, `note`, plus the fixture's `why_mid_is_at_risk`.

## File ownership

**YOURS:** `bench/injected-errors/**` (harness, `markers.json`, your new fixture dir),
`crates/shape/src/stages/detector.rs`, `crates/shape/src/stages/truncate.rs`,
`crates/mfd/tests/pipeline_1_6.rs`, `crates/mfd/tests/profile_1_5.rs`, and this brief. You may READ
`bench/tasks/repos/task1-cargo-mid-test-failure/**` and copy from it; treat the original as read-only.

**NOT YOURS — stop and report if you need one:**
- `crates/mfd/src/hook/prune.rs`, `crates/mfd/tests/prune_1_7.rs`,
  `crates/mfd/src/hook/store.rs`, `crates/protocol/src/buf.rs` — owned by a **concurrent** leg
  (leg/p1-prune). Do not touch them for any reason.
- `crates/mfd/src/hook/post.rs` — owned by a later leg.
- `bench/harness/**` (registration.mjs, classify.mjs, run.mjs, report.mjs) — NOT this leg. Gap 14
  lives there and is deliberately out of scope; report anything you notice.
- `docs/p1-open-decisions.md`, `docs/NEXT-STEPS.md`, `docs/HANDOFF-p1.md`,
  `docs/p1-step1-rulings.md` — orchestrator-owned. Report; do not edit.
- `probes/**`, `bench/*/results/**`, `bench/corpus/**` — frozen records. Never edit.

## Never run these

The benchmark harness in `bench/harness/` drives real `claude -p` invocations that spend the owner's
paid quota (~$26 floor for a sweep). **Never run `bench/harness/run.mjs` without `--dry-run`.** Your
leg has no reason to touch it at all.

## Verification

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MANIFOLD_HOME=<a scratch dir>          # MANDATORY in every test and harness run
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release -p mfd                  # the injected-errors harness drives this binary;
                                              # a missing binary is a hard error, not a red result
node bench/injected-errors/harness.mjs
```

Baseline measured by the orchestrator on this tip: **322 passed / 0 failed / 1 ignored**, clippy
clean, and the injected-errors harness at Generic **9/9 GREEN**, shipping-path **NO EVIDENCE (0/9)**,
benign 0/407. Report YOUR observed numbers.

The Generic 9/9 and the benign 0/407 must not regress. If your fixture changes the benign count,
that is a finding — report it, do not tune it away.

## Discipline

Read `docs/agent-workflow.md` §6 and follow it. **Bite-check every new test**: commit first, revert
one fix at a time, run only the covering test, confirm it fails **for the right reason**, restore
**from a scratchpad copy — never any `git checkout` variant**, including `git checkout-index`. Give me
the bite-check table.

**The question that matters most on this leg:** the harness cannot currently distinguish "the hook
deliberately did not shape" from "the hook failed open" — that distinction is the entire point of the
comment at `harness.mjs:180-188`, and the INVALID verdict exists to protect it. So answer explicitly:
**does anything you wrote conclude from an absence?** Does any check treat "X did not happen" as
evidence without independently proving X was attempted, with something other than the thing under
test? Then: one-off or pattern — sweep for siblings. This question found five defects in the
cross-version runner and a §12 headline gate that printed PASS when all 60 trials crashed.

Repo is **LOCAL-ONLY**: no remotes exist. **NEVER push, never add a remote.** Committing to
`leg/p1-fixture-tr` is expected and correct.

It is always OK to stop and say this is too hard, or that a constraint above looks wrong once you are
in the code — say so with reasoning rather than implementing something you believe is incorrect. Bad
work is worse than no work and you will not be penalized for escalating.

## Report

Status (DONE | DONE_WITH_CONCERNS | BLOCKED | NEEDS_CONTEXT), commit SHAs, per-item `file:line`,
pasted harness output before and after, the new fixture's measured lines/bytes against the 400-line /
20,480 B thresholds AND against the 20,833 B persistence floor, the bite-check table, what the
verdict block prints for the four pre-existing fixtures after the event-routing assertion, and
anything you noticed but deliberately did not change.
