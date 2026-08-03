---
title: "Phase 1 gate memo — §12 exit criteria"
type: gate-memo
phase: 1
date: 2026-08-03
status: P2 GREENLIT BY OWNER RULING, with the token thesis explicitly UNPROVEN
---

# Phase 1 §12 gate memo

Mirrors `docs/p0-gate.md`. Each §12 criterion is scored against evidence, not intent. The standing
rule this memo operates under (committed in `NEXT-STEPS.md` step 4 and honored here): **the net
token delta must be positive to claim the token thesis; a P2 greenlight without it must state an
explicit infrastructure rationale — never a silent pass on corpus medians.**

## Owner ruling, 2026-08-03

The owner waives the 1.11 dogfood burn-in (criteria 3b and 5) for lack of time and orders Phase 2
development to begin. Per the standing rule, the greenlight rests on an **infrastructure
rationale, stated explicitly:**

> Phase 2 builds `manifoldd` — PTY session ownership, VT-grid state, input-state/wedge detection,
> and the L3 MCP surface, with Codex as a second client. That infrastructure's value (an agent can
> ask "is the terminal waiting on me?" and answer without polling) does not rest on the Phase 1
> token-reduction thesis, and PTY input is raw/unshaped by design. The shaping pipeline carries
> into P2 only through task 2.6's re-validation, which is a hard blocker in the P2 roadmap and
> remains one.

**What this ruling does NOT do:** it does not claim the token thesis (criterion 3 remains FAIL,
criterion 3b unmeasured), does not close gap 20, and does not fund the 1.9b sweep. Any future
claim of Phase 1 token wins still requires the waived measurements to actually run.

## §12 scoring

| # | Criterion | Verdict | Evidence |
|---|---|---|---|
| 1 | One-line installer + `mfd init` < 5 min on 3 OS | **PARTIAL** | Built + merged; Windows measured ~0.5 s; macOS/Linux + acquisition unrun; cargo-dist config unvalidated (open-decisions item 12) |
| 2 | L2 + MCP re-verified on ≥2 CC versions, 0 failures | **PARTIAL** | Runner built; 1 of 9 scenarios on 1 of 7 cached versions executed |
| 3 | Per-class token reduction, zero task-success regression, 100% retention in successful output, precision ≥95% | **FAIL — not waived, contradicted** | Gap 20: `TestRunnerFailure` drops 4 markers at ~45% of budget unspent, replicated on a second workspace, mechanism established (`truncate.rs:197`). Retention proven for `Generic` only. "Precision" is honestly fixture-level specificity over a 4-fixture denominator; recall unmeasured |
| 3b | Real-session net effect over ≥5 dogfood sessions | **WAIVED (owner, 2026-08-03)** | Never run. The token thesis is therefore UNPROVEN, and stated as such |
| 4 | Recovery end-to-end, both ingest branches | **PARTIAL** | Needs the (unfunded) 1.9b sweep |
| 5 | Dogfooded 1–2 weeks, no session-breaking | **WAIVED (owner, 2026-08-03)** | Never run |
| 6 | Overhead number published alongside the token win | **PARTIAL** | 1.0-oh baseline exists; signed-binary re-measure blocked on code signing (item 12) |

**Honest summary: Phase 1's code is built, reviewed, and merged (through Legs D/E, 341/0/1); its
evidence base is not complete and one criterion is contradicted by measurement.** Phase 2 proceeds
on the infrastructure rationale above, with these carried as open debts, owner-acknowledged:

1. **Gap 20** — the shaper repair remains unordered; §12(3) cannot be claimed until it is fixed
   and re-measured.
2. **The token thesis** — unproven either way; no marketing-shaped claim about token wins may cite
   Phase 1 until 3b-equivalent data exists.
3. **1.9b sweep** — unfunded; criteria 2 and 4 stay partial until it runs.
4. **Task 2.6 is the enforcement point** — the P1 pipeline carries into PTY territory only through
   a full re-validation that BLOCKS the rest of Phase 2 on regression. This memo does not weaken
   2.6; it depends on it.
