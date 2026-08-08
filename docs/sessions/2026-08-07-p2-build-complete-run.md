# Session log — 2026-08-07: five legs merged, 2.12 built; P2 build work effectively complete

Orchestrated run (orchestrator never writes product code; named implementer/
reviewer subagents in isolated worktrees; every leg through implement → gate → fix → delta-re-review
→ merge). State on entry: trunk `p1-l2-mcp` @ `b1941d3` per `RESUME-2026-08-06.md`. State on exit:
trunk @ `27ed34d`, 2.12 complete on `leg/p2-l3-mcp` @ `de40a76` awaiting its gate (verdict never
arrived before session end). Authoritative state: `docs/RESUME-2026-08-07.md`.

## Timeline (compressed)

1. **Parallel kickoff (3 legs, file-disjoint):** 2.9b round 2 (critical path), #30 budget-gap trace
   (g30), #32 registry flake (g32). Briefs for the two new legs committed (`e9ad3c0`).
2. **g32**: deterministic repro FIRST (5/5 via delayed force-kill send), bounded-blocking
   `events_until`, then round 2 re-instrumented the three order-asserting tests after MEASURING that
   a test-double invocation log is byte-identical to the channel (helper-thread bodies) — orchestrator
   ruling #3 overridden with evidence; `#[cfg(test)]` step trace approved into non-test registry.rs.
   Gate APPROVE (nothing above INFO; the two-halved cfg mutation is compiler-authoritative that the
   seam can't reach the shipping binary). Merged `a66508b`.
3. **g30**: the "284–407 B gap" premise was WRONG — accounting closes with residual 0 in all four
   cells; the criterion-3 blocker is `protect_failure_summary` bridging (allocation), not budget.
   Gate AWC (six conditions — notably F1: a synthetic generator id had been laundered into a
   "measured" badge to widen a single-valued fact into a range). Fix + nit rounds; APPROVE, safe to
   cite. Merged `044fce7`.
4. **g33** (opened on g30's finding): confirmed the mechanism inside `truncate.rs` (bridge merges six
   sub-spans into one all-or-nothing 506 B span; `keep_region_tail`'s flat 320 B reserve then funds
   nothing), fixed via sub-span fallback funded last-first. Shipping retention 0/4 → 2/4; declines
   11/40 → 0/40 widths; generic byte-identical across 160 cells; reviewer's 2,101-cap sweep: 0 caps
   where an uncut summary became cut. Gate AWC → APPROVE. Merged `025b2c7`.
5. **2.9b rounds 2+3**: quiet band DERIVED (7500 ms; the loaded arm proved unloaded-only derivation
   wrong by 10×), 12,093-line captured non-prompt corpus with 0 surviving false positives, four wedge
   recognizers, anomaly tally from the type (EIGHT variants — round-1 prose said six). Round 3 added
   the transient phase hole-gate (`Basis::PhaseUnanchored`) after an orchestrator ruling, and reverted
   its own pump reorder when a bite row survived (behaviour, not test, investigated). Gate AWC
   (C1 wrong comment, C2 lock atomicity) → APPROVE. Merged `aa6c099`.
6. **2.10**: EventBus + Condvar-parked `GetEvents{since, wait_ms}` (D1 amendment held under
   mutation: "returned after 104 µs … which makes it a poll"); StateObserver hook on the input-state
   pump's own turn (design (C), granted after the implementer proved options A/B fail the gate);
   2.9b's `finish()` gap closed same leg; max e2e latency 4.9 ms (20× under the interval constants).
   Gate AWC (cross-path coalescing MEDIUM + three) → fix round (subject in the coalescing key;
   `envelope: Option<u64>`; real Weak-leak assertion — reviewer additionally proved it against the
   REAL Arc-cycle mutation; raw-ESC bytes escaped) → APPROVE. Merged `27ed34d`.
7. **2.12** (last P2 build task): `manifoldd mcp` subcommand; five tools over real stdio JSON-RPC;
   E2E wedge unblock passes (Unknown → AwaitingInput{PressAnyKey} → 1 byte → exited(0)); truncated-
   window blindness fixed (`diff_since_mark_from` + `MarkEvicted`, granted additive protocol
   variant); registry-held `Session::monitor()` (granted); A11/A16 finished (DTOs, `phase`
   preserved); three real self-caught bugs incl. screen redaction being entirely broken across
   wrapped rows; three load-flaky wall-clock asserts hardened (median discriminates a timer) — the
   hardening bite-check caught the implementer's own first pass being WEAKER than the original
   (coalescing compressed the timer's signal out of the data). 21 bite arms, 20 RED + 1 documented
   informative no-op. **Gate dispatched at `de40a76`; verdict pending at session end.**

## Spend-limit interruption

The first 2.12-gate reviewer died at its first API call on an individual spend limit (~10:30),
recovered ~3 h later; probes (cheap single-word subagents) confirmed capacity before resuming the
same agent from its transcript rather than paying for a fresh run. Availability is per-model and
changes intra-day: probe, never assume; a spawn succeeding proves nothing.

## Numbers

Trunk battery progression (orchestrator-measured, quiet): 543/0/8 → 544 (g32) → 579 (2.9b) →
582 (g33) → FI 266/0/9 at 27ed34d (workspace re-measure owed; see RESUME §1). Leg 2.12 final:
658/0/10 + 304/0/9, clippys clean. Gates: 6 legs gated (5 merged), every completed gate found ≥1
real defect; 9 subagent overrides of orchestrator rulings, all 9 correct.
