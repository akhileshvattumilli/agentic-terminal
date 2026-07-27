---
title: "Phase 4 — Gated (Transport/Remote/Protocol)"
type: roadmap-phase
phase: 4
tags: [roadmap, manifold, phase-4]
---

# Phase 4 — Gated

**Goal:** not "build all" — evaluate each gate against real P2/P3 dogfooding pain and build only what clears. ATP publication + native/libghostty + LLM-summarization tier = **gate-watch ONLY, never resurrected**.

**Ordering rationale:** persistence → multi-client → sync. Local multi-client (a 2nd browser tab, same machine) doesn't need bandwidth-optimized remote-diff; it needs the daemon to broadcast the VT-grid to N transport connections (a natural P3 transport extension). State-diff sync only matters with a genuine remote/high-latency client. Persistence is lowest-risk and most self-contained → first.

> [!warning] Each item gated on EVIDENCE of pain, not readiness
> Do NOT start any P4 item just because it is technically ready once P3 ships. Each is gated on observed dogfooding pain — building ahead risks a feature nobody needed. That is the whole point of "P4 gated, not built wholesale."

## Ordered tasks (build only what clears its gate)
- [ ] **4.1 — Session persistence (VT-state-based).** *Gate:* operator hits daemon-restart/reattach pain in P2/P3. Acc: kill/restart mid-session, reattach → correct last screen (serialize snapshot, not byte replay). **Size L.**
- [ ] **4.2 — Multi-client attach.** *Gate:* same session, two local UI instances. Acc: policy decided + documented first (**single-controller-with-explicit-handoff**; reject silent last-writer-wins); extend the 3.4 isolation test to "two clients, one session" ownership; two clients identical state, controller writes visible to both, non-controller rejected/queued. **Size M.** Deps: 4.1.
- [ ] **4.3 — mosh-SSP state-diff sync.** *Gate:* multi-client built AND genuine remote/high-latency need. Acc: design/prototype spike first (mosh-adjacent, unproven at this shape); bandwidth reduction vs raw under `tc netem`; converges after dropped packets. **Size L.** Deps: 4.2.
- [ ] **4.4 — ATP publication — gate-watch only, NOT built.** *Gate:* ≥1 unaffiliated external integrator request.
- [ ] **4.5 — Native face / libghostty — gate-watch only, NOT built.** *Gate:* quarterly maturity + proven cross-platform embed.
- [ ] **4.6 — LLM-summarization tier — gate-watch only, NOT built.** *Gate:* not in scope until explicitly revisited.

## Parallelization (~0d — no real wall-clock lever)
- 4.4/4.5/4.6 gate-watch checks can be done anytime (no shared code, periodic external-evidence checks) — but they consume no dev-session time, so there is nothing to save.
- **4.1 → 4.2 → 4.3 is a genuine dependency chain, not parallelized.**

## Rollback
Each item is independently gated + reversible, nothing load-bearing for P1–P3. 4.1: disable the snapshot hook → sessions don't survive restart. 4.2: restrict transport to single-consumer. 4.3: fall back to raw byte streaming (additive). 4.4/4.5/4.6: nothing built.

## Done / runnable
No universal "done" — the artifact is a dated gate-check log, one line per item (gate-met + evidence); only cleared items are built, each separately verified.
