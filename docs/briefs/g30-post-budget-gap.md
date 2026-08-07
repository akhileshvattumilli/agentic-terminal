# Leg g30 — trace the post.rs shipping-vs-generic budget gap to a conclusion

**Task ID #30 — the real §12 criterion 3 blocker.** Written 2026-08-07 by the orchestrator.
Read `docs/agent-workflow.md` first (§2 isolation, §6 EOL discipline, §7 absence, §9 quota),
then this, then the context docs below.

## The open question

On an **identical payload at an identical 2048 B cap**, the generic path reaches 2015/2043 B
while the shipping path (`mfd hook post`) reaches 1731/1636 B. `crates/mfd/src/hook/post.rs`
documents a ~100 B pointer-header reserve plus a redaction re-check, which explains **part but
not all** of the 284–407 B gap. This has never been traced to a conclusion, and it is why
shipping-path retention is 0/4 while generic is 8/10 (see `docs/RESUME-2026-08-06.md` §3.4 #30
and §4, and `docs/sessions/2026-08-05-gap20-truncate-allocation.md`).

## Deliverable — a measured accounting, not an argument

1. A **byte-level accounting of the full gap**: every reserve, re-check, header, and margin the
   shipping path applies that the generic path does not, each with a measured number, summing to
   the observed 284–407 B within a stated tolerance. Committed as a **script plus its output**
   (the D5 standard: never prose alone). `bench/injected-errors/markers.json` states `-long` is
   the only fixture producing shipping-path retention evidence — start there.
2. A written conclusion in `docs/research/g30-post-budget-gap.md`: is the gap (a) all
   principled reserves, correctly sized; (b) principled but oversized; or (c) partly
   unaccounted/buggy?
3. A **recommendation only** for any code change. **Do NOT change product code in this leg** —
   escalate with the accounting and your proposed fix; the fix (if any) will be ruled on and
   dispatched separately.

## Scope

- You own: `docs/research/g30-post-budget-gap.md`, plus a new instrumentation script under
  `bench/` in a directory you create (prefix `g30-`). Nothing else.
- Read-only: `crates/mfd/**` (especially `src/hook/post.rs`), `crates/shape/**`,
  `bench/injected-errors/**`.
- NOT yours: `crates/manifoldd/**` (two concurrent legs live there).
- **Never run `claude -p`** (§9 — real money). All measurement is local fixtures.

## Verification

Your script must be runnable by a reviewer from a fresh clone (§6 seventh gotcha: regeneration
proofs run in fresh checkouts). Report your own observed numbers, never the ones quoted above.
