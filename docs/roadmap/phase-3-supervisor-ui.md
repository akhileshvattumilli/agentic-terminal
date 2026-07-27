---
title: "Phase 3 — Supervisor UI"
type: roadmap-phase
phase: 3
tags: [roadmap, manifold, phase-3]
---

# Phase 3 — Supervisor UI

**Goal:** a dashboard of every concurrent session across worktrees, flagging the stuck ones, that lets the operator intervene without corrupting or misdirecting other sessions.

**Risk rationale:** the backend is solid by P2 exit (incl. 2.6 + input-state regression) — the risk shifts to UI interaction correctness, above all **keystrokes hitting the wrong session** (the real blast radius). Intervention gets an automated safety test before shipping broadly. Order: transport/schema first → single-session render → intervention with the safety test → lower-risk (grid/badges/metadata/replay).

## Ordered tasks
- [ ] **3.1 — Transport + payload schema FROZEN before forking.** Files: `crates/protocol/src/lib.rs` (serde structs = single source of truth) + generated TS types via `ts-rs` into `ui/src/protocol/`. Transport = WebSocket + JSON served by `manifoldd` (localhost). Acc: session-list/events/screen-state/asciicast-frame types defined + frozen as part of this task, committed, reviewed, imported by later tasks; TS generation wired into the build so drift is impossible. **Size M.** Deps: —.
- [ ] **3.2 — Minimal single-session app shell + live render.** Files: `ui/`. Acc: static app + WebSocket **served by `manifoldd` itself** over localhost, browser tab as the client (**NOT Electron** — packaging/signing burden + 80–150 MB installers; **zero extra native binary** is the committed lightweight default; a Tauri v2 wrapper is an optional later gate if dogfooding demands a native app); `xterm.js` + serialize one session live via 2.8 diff-since-mark; matches native terminal side-by-side. **Size L.** Deps: 3.1.
- [ ] **3.3 — Live intervention, single session.** File: `ui/src/intervene.ts`. Acc: keystrokes via 3.1 → 2.4 PTY write / 2.12 `term_answer`; typing a stuck y/N (reuse P2 wedge fixtures) actually unblocks — agent resumes, not cosmetic echo. **Size L.** Deps: 3.2.
- [ ] **3.4 — N-session grid + automated multi-client keystroke-isolation test (GATES broad intervention)** — split into **3.4a / 3.4b**. Files: `ui/src/grid.tsx`, `ui/test/isolation.spec.ts`.
  - [ ] **3.4a** N-tile grid layout (replicate the 3.2 single tile) + Playwright harness/fixtures scaffold (launch N dummy sessions). Deps: 3.2.
  - [ ] **3.4b** isolation assertions + intervention wiring: a headless-browser (Playwright) test sends a distinguishable keystroke to A while B/C are active, asserts B/C PTY input receives **zero bytes** from A and A received exactly the sent bytes byte-for-byte; passes with ≥3 concurrent. Deps: 3.3. **Size L (split).**
- [ ] **3.5 — Per-session state badges from 2.9.** File: `ui/src/badges.tsx`. Acc: 3+ different states show correct live badges simultaneously. **Size M.** Deps: 3.4.
- [ ] **3.6 — Attention rings + jump-to-unread.** File: `ui/src/attention.ts`. Acc: first place P2 input-state is operator-visible — a misfire means revisit 2.9 heuristics; ring appears/clears; jump cycles flagged tiles in order. **Size M.** Deps: 3.5.
- [ ] **3.7 — Metadata: branch/cwd/ports + worktree grouping.** File: `ui/src/meta.tsx` (+ small daemon-side capture if not built in P2). Acc: worktree `feature/x` + port 3000 shows all three hand-verified vs git/lsof/netstat; two worktrees group under a shared repo header with distinct labels. **Size M.** Deps: 3.4.
- [ ] **3.8 — Replay from asciicast.** File: `ui/src/replay.ts`. Acc: reproduces the same visible screen sequence as live. **Size M.** Deps: 2.11, 3.2.

## Parallelization (~2–3d saved; dangerous shared state kept serial)
> [!tip] Cross-phase pre-work (optional, downstream of 2.6 — leaf artifacts only)
> - **3.8 parsing** logic may start after 2.11 lands in P2 (asciicast v3 is a frozen format; the parser needs nothing from 3.1/3.2). *Only the parser* — wiring into the tile stays in P3. ~0.5–1d. Medium confidence.
> - **3.1 schema draft** (`crates/protocol` structs, pure type authoring) may be authored during the P2 tail once 2.5/2.7/2.8/2.9/2.11 signatures stabilize; keep the FROZEN/committed/reviewed step in P3 after 2.12 finalizes the `term_*` signatures. ~1–2d. **Low confidence / optional / weakest lever** — skip if 2.12 signatures look volatile.

> [!tip] Within Phase 3
> - **3.1 → 3.2 → 3.3** serial (the multi-session keystroke-routing chain is deliberately never split across disconnected sessions).
> - **3.4 split:** **3.4a** (grid layout + Playwright harness scaffold) overlaps **3.3** (`intervene.ts`); **3.4b** (the actual isolation assertions) waits on 3.3. Dangerous keystroke-routing stays serialized in 3.4b. ~1–1.5d.
> - **After 3.4:** **TRACK 3.5 → 3.6** (`badges.tsx`, `attention.ts`) ∥ **TRACK 3.7** (`meta.tsx`) — 3.6 depends on 3.5, not 3.7; metadata is independent of state badges. ~1–1.5d. **Caveat:** both 3.5 and 3.7 need a small mount edit in shared `grid.tsx` (one import + one JSX tag each) — build in parallel, then a quick sequential merge of the two small edits.
> - **3.8** parsing runs ∥ 3.3-3.7; its wiring into the shared `xterm.js` tile is SEQUENTIAL (tile built once at 3.2, 3.8 adds replay mode to the SAME component afterward). ~1–1.5d off the P3 tail.

## Rollback
The UI is a pure client of the P2 daemon — close the tab / stop the local server and it fully rolls back with zero effect on running sessions (nothing writes `settings.json`, nothing is a CC hook). Suspected misrouting → the 3.4 isolation test is the detector; operational fallback is to attach a normal terminal to the same daemon session (or `manifoldd stop` that one session as a last resort). No uninstall (the UI is never wired into the P0/P1 kill-switch).

## Done / runnable
≥2 concurrent sessions show correct live state; the automated isolation test passes; typing an answer actually unblocks; replays match live; worktree/branch/port metadata verified per-field.
