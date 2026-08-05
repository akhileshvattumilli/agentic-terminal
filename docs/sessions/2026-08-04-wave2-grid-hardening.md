# Session 2026-08-04 (cont.) — Wave 2: VT grid (2.5) ∥ ConPTY hardening (2.13), both merged

Orchestrator session (Fable, orchestration-only). Two implementers ran concurrently on disjoint
files; one empirical reviewer served both gates sequentially; the Fable auditor took 2.13's
soundness arm. Paid quota: $0. LOCAL-ONLY held.

## Summary

- **2.5 merged `4bced0c`**: grid on `alacritty_terminal` (bake-off recorded and reproduced;
  wezterm disqualified on a characterized CUP clamp defect, NOT on reflow); reflow screen
  hand-derived three independent ways; lag as monotonic read-zero health; the `::tty` prohibition
  enforced by a statement-scoped guard whose want/got battery caught its own dead arm.
- **2.13 merged `eb592d8`**: the injectable Win32 fault seam (zero release cost, proven
  structurally) converted five reasoned-not-tested paths into bitten tests and falsified two of
  the leg's own claims — R1's pid-kill redundancy, and C3 reversed into a writer-state truth
  table after a reviewer/implementer discrepancy reconciled as two cells of the same table.
  force_kill bounded (stop ≤2.5s, kill ≤1.5s). **[SUPERSEDED 2026-08-06: task 2.9b round 1 adds a
  teardown step, moving the worst cases to ≈2.6s / ≈1.6s. The enforced deadlines are UNCHANGED and
  `kill` still clears the under-2s acceptance with ~0.4s margin; the added step is bounded by
  construction and the round-1 gate measured it at one 100ms poll rather than two. See
  `docs/p1-step1-rulings.md` at the Item C note, and
  `docs/reviews/2026-08-06-task-2.9b-round1-gate.md` §5.]**
- Merged tip: **442/0/4** default, **98/0/3** with fault injection, both clippys, Linux typecheck
  — all green. One mechanical lib.rs union conflict at the 2.13 merge, resolved by the
  orchestrator.
- Full record: `docs/p1-step1-rulings.md` final section "Wave 2".

## Orchestration notes

- The concurrent-legs experiment worked: zero cross-contamination, one trivially mechanical
  merge conflict. Explicit file ownership in both briefs is what made it safe.
- Two more message crossings (a fix order racing already-merged work). The reconcile-first rule
  held; the 2.5 implementer refused to act on a stale order and verified the finding was already
  fixed at the merged tip instead.
- Merge-on-implementer-evidence (after the reviewer pre-validates the exact fix) saved two full
  review rounds this wave without lowering the bar — both cases had the reviewer specify
  acceptance criteria in advance.
- Reviewer self-correction count keeps growing (the F3 premise refuted by measurement, adjudicated
  by the reviewer against itself). The gate's asymmetry — validate what's present AND ask what's
  absent — is now explicitly in the workflow doc.

## Next

**Task 2.6 — PTY re-validation of the Phase 1 pipeline. The hard blocker.** Everything downstream
(2.7/2.9/2.11 fan-out) waits on it. Run first and alone.
