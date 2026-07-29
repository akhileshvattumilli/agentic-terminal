---
tags: [session]
---
# 2026-07-28 Manifold Leg B merge and gap 21


**Project:** Manifold (agent-forward terminal) — Phase 1

## Summary

Resumed Phase 1 from `docs/RESUME-2026-07-28.md`, which named exactly one blocking action: a
fourth-round reviewer had died mid-review of Leg B without ever reporting its verdict, and Leg B
could not merge without it. Re-dispatched that review, merged Leg B, recorded the gate-blocking
defect it found, and ordered the fix.

## What happened

- Re-dispatched the round-4 review of `leg/p1-fixture-tr` over range `ea93855..ef129ee`. Verdict:
  **APPROVE_WITH_FINDINGS**.
- Merged Leg B `--no-ff` as `7de3582`; ancestry confirmed with `git merge-base --is-ancestor`;
  worktree removed.
- Verified independently post-merge: `cargo test --workspace` **332 passed / 0 failed / 1 ignored**,
  clippy clean, injected-errors harness **RED at a bare exit code of 1** (RED is the correct current
  state, not a defect).
- Recorded findings as `8c073ef`; ordered Leg C with brief `40bfcdb`.

## The finding that mattered — gap 21, "the layer four"

The reviewer was asked "is there a layer four?" of the dead-instrument bug, and found one.
`post.rs:258` refuses any over-budget reply, so when `fit_to_budget` dies the hook emits **nothing at
all** — and `harness.mjs:460` classifies that empty reply as `PASSTHROUGH`, printing "under its
profile's threshold, nothing was shaped", which is false for a 450-line fixture against a 400-line
threshold. The fail-safe refusal is laundered into a status that reads as healthy.

Demonstrated in a scratch copy: dead stage **plus task 1.9b's scheduled threshold retune** makes the
harness print `GREEN` and exit 0, silently erasing gap 20's known FAIL. The control run (same retune,
healthy shaper) stays RED, proving the retune alone is not the cause. Killing a stage flipping the
verdict RED to GREEN is the definitive dead-instrument signature. The shipping half is protected
today **only by accidental corpus overlap**, and 1.9b is the event that severs it.

Also cleared with measurement: the budget assertion's suspicious near-cap landings are arithmetic,
not coincidence — `2047 = floor(floor(2048*4/5)*5/4)` — so the "retry fails to converge" branch is
unreachable for any payload of 3 or more lines.

## Decisions and state changes

- Gap 21 recorded in `docs/p1-step1-rulings.md` with siblings 21b (the pin test binds Rust-side
  only), 21c (`MIN_LINES` false-ERROR, latent) and 21d (fixtures absent from `markers.json` go
  unscanned).
- Registered as `docs/p1-open-decisions.md` item 14: a **hard prerequisite of task 1.9b**.
- Corrected the §12 criterion 3 standing to **FAIL** — contradicted by measurement, not merely
  unproven.
- Gap-20 shaper repair still deliberately **not ordered** (scope is the owner's call). Leg R still
  **BLOCKED** on `/mcp disable`'s unverified process behaviour. Benchmark sweep still unfunded.

## Next action

Leg C is dispatched: pin `TestRunnerFailure`'s thresholds harness-side extending the same Rust pin
test, and treat an exit-0 fixture over its profile's thresholds returning `PASSTHROUGH` as `ERROR`
then `INVALID` — exempting payloads under 3 lines, since passthrough is legitimate for the
`MIN_LINES` class. Folds in 21b and 21d. Its covering test must fail with the **stage disabled**, not
merely with constants retuned.

## Method notes

- "If you find one site, sweep for siblings" found the sibling **of the fix itself** — the guard added
  in Leg B was correct, but its coverage was half the surface.
- A shell heredoc containing apostrophes silently broke a doc append, exactly the quoting hazard
  `agent-workflow.md` §9 warns about. Used the file-write path instead.
- A new global Claude Code hook now blocks any subagent spawn that lacks an explicit model and
  declared reasoning effort; this session was its first real use.

## Notes

Repo is LOCAL-ONLY — no remotes, nothing pushed. Paid quota spent this session: **$0**.

---


# 2026-07-29 — Leg C reviewed and approved

Continued from the above. Leg C (the gap-21 fix) was built across five commits, reviewed in two
rounds (both APPROVE_WITH_FINDINGS, no blocking finding) and is **approved but not merged** at
`a62ea39`. HIGH-1 (the pointer-header reserve band) was found, its first band formula retracted after
a definitive re-measurement, and it was scoped to a follow-up leg. Full state, next steps and open
owner decisions: `docs/RESUME-2026-07-29.md`.

**Owner instruction this day:** this project is documented **in this repo only** — session notes go
in `docs/sessions/`, not anywhere else.
