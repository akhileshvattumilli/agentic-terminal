---
title: "Phase 2 — Session Daemon (PTY)"
type: roadmap-phase
phase: 2
tags: [roadmap, manifold, phase-2]
---

# Phase 2 — Session Daemon (PTY ownership begins)

**Goal:** `manifoldd` owns long-running interactive PTY sessions outside the tool-call lifecycle, exposing VT-grid state / input-state / L3 MCP so an agent can ask "waiting on me?" and answer, with no polling; Codex is the second client.

**Decision up front:** the L1 classifier operates on one `tool_input.command` per hook call and does **NOT** apply to PTY. **PTY input is RAW/unshaped** — keystrokes via `term_answer` pass byte-for-byte, never intercepted. The output-shaping pipeline (1.4/1.6) carries forward for PTY streams **but only after re-validation (2.6)**.

**Risk rationale:** the two spec-named unknowns (Codex sandbox, Windows/ConPTY) are pulled to the FRONT as parallel spikes before the daemon commits a spawn model; then build the VT grid before anything reads it; OSC133 + input-state are independent parallel consumers.

> [!danger] 2.6 is a hard blocker
> The Phase 1 shaping pipeline was tuned against pipe output. 2.6 re-validates it against PTY-captured output and **blocks the rest of Phase 2** on regression. Never start 2.7/2.9/2.11 concurrent with or before 2.6, even though their Deps list only 2.5 — 2.6 gates them in spirit.

## Ordered tasks
- [ ] **2.1 — Codex sandbox spike.** File: `daemon/spikes/codex-sandbox.md`. Acc: Seatbelt/Landlock vs MCP-spawned — does the sandbox permit a `manifoldd`-owned process to read its I/O? Finding w/ actual denial messages if blocked. **Size M.** Deps: —.
- [ ] **2.2 — Windows/ConPTY minimal spike.** File: `daemon/spikes/conpty.md`. Acc: `node-pty` ConPTY spawn + echo + resize; in-band resize mode 2048 checked before the VT grid assumes a resize model; IsWindows fallback identified. **Size M.** Deps: —.
- [ ] **2.3 — `manifoldd` skeleton + registry + stop/kill.** File: `packages/daemon/index.ts`. Acc: local IPC; `start` persists, `status` 0 fresh; `stop` graceful-drains no orphan (process-tree check); `kill` force-terminates a wedged child <2s. **Size M.** Deps: 2.1, 2.2.
- [ ] **2.4 — PTY-owning session spawn.** File: `packages/daemon/pty.ts`. Acc: `node-pty` informed by 2.1/2.2 spawn shape, no rework; `session create -- bash` real TTY behaviors vs pipe-exec. **Size L.** Deps: 2.3. *(Freeze the `pty.ts` stream/session interface here.)*
- [ ] **2.5 — Headless VT grid.** File: `packages/daemon/vt-grid.ts` (`@xterm/headless`). Acc: fixture stream → correct final screen (hand-verified); built once, read by OSC133 (2.7) + input-state (2.9). **Size L.** Deps: 2.4.
- [ ] **2.6 — PTY re-validation of P1 pipeline — PHASE 2 BLOCKER.** File: `bench/harness.ts` (PTY mode). Acc: re-run the FULL frozen checksummed corpus (1.1) via `node-pty` vs `child_process.spawn`, same 1.4/1.6 **unmodified**; if any locked metric regresses (median drops >10pp on a class, or any retention fixture fails, or precision <95%) → BLOCKS the rest of P2 until the stage is patched for PTY rendering. **Size M.** Deps: 2.5. **Run FIRST and ALONE after 2.5.**
- [ ] **2.7 — OSC133 A/B/C/D anchors bash/zsh + PowerShell spike-then-decide.** File: `packages/daemon/osc133.ts`. Acc: fixture OSC133 around 3 bash commands → 3 bounded envelopes with correct D exit codes; ADDED lightweight PSReadLine/Windows-Terminal OSC133 spike — promote PowerShell from descoped to spike-then-decide; keep descope only as a documented fallback if genuinely too unstandardized. **Size L.** Deps: 2.5 (and 2.6 cleared).
- [ ] **2.8 — Offsets → diff-since-mark.** File: `packages/daemon/diff.ts`. Acc: mark, output, diff → exactly the new region; covered by 2.11 replay regression. **Size M.** Deps: 2.7, 2.5.
- [ ] **2.9 — Input-state wedges-first (2.9a spike / 2.9b module).** Files: `packages/daemon/input-state.ts`, `wedge-detectors/`. Acc: 2.9a feasibility spike vs static fixtures, hardest wedges first (S); 2.9b real module vs live 2.5 grid: running/awaiting-input/at-prompt + negative fixture (M); **CAPPED at 3 wedges (password, y/N, pager)** for exit; docker/ssh-host-key/git-cred/REPLs documented backlog, not solved; regression = replay-based (asciicast 2.11 corpus asserts same transitions) + explicit bare-prompt test (idle shell → at-prompt distinct from running/awaiting); **2.9a fixtures MUST include ≥1 PowerShell/Windows prompt** (`Read-Host`, credential prompt, `pause`). **Size L.** Deps: 2.5 only (and 2.6 cleared).
- [ ] **2.10 — Background monitors notify-don't-poll (via L3).** File: `packages/daemon/monitors.ts`. Acc: event within one event-loop tick; code review confirms no polling interval (needs both "changed" 2.8 + "waiting" 2.9b). **Size M.** Deps: 2.8, 2.9b.
- [ ] **2.11 — asciicast v3 recording.** File: `packages/daemon/recorder.ts`. Acc: validates v3 schema + replays; feeds P3 replay AND back-fills the 2.9 regression corpus. **Size M.** Deps: 2.4, 2.5 (and 2.6 cleared).
- [ ] **2.12 — L3 MCP server (last — every tool reads a subsystem above).** Files: `packages/daemon/mcp/`. Acc: `term_events`/`term_sessions`/`term_output` (since, on 2.8 offsets)/`term_answer` (raw write via 2.4, unshaped)/`term_screen` (reads 2.5); each callable from a local MCP client; `term_answer` unblocks a stuck y/N end-to-end. **Size L.** Deps: 2.3, 2.5, 2.8, 2.9, 2.10.
- [ ] **2.13 — ConPTY full-fallback hardening (own task).** File: `packages/daemon/pty.ts`. Acc: remaining production solidity after the 2.2 spike — simulated ConPTY-unavailable degrades gracefully, no crash. **Size M.** Deps: 2.4.
- [ ] **2.14 — Codex adapter.** Files: `codex/config.toml`, adapter. Acc: MCP-only, no L1/L2 hook dep; Codex CLI w/ `config.toml` calls `term_sessions`/`term_output`/`term_answer` against a live `manifoldd`: (i) no crash (ii) data matches manual ground truth (iii) `term_answer` round-trips unblocking a wedge. **Size M.** Deps: 2.1, 2.12.

## Parallelization (~5–6d saved — two of the biggest levers in the roadmap)
> [!tip] Wave 1 (P2 kickoff, only after §12 clears)
> **TRACK 2.1 ∥ TRACK 2.2** — two independent external-system probes (`codex-sandbox.md` vs `conpty.md`), unrelated systems; both feed 2.3. **~1–2d on the critical path** (2.3 blocks everything downstream). Highest corroboration between analysts.

> [!tip] Wave 2 (after 2.4, interface frozen)
> **TRACK GRID:** 2.5 (`vt-grid.ts`, critical path) ∥ **TRACK HARDEN:** 2.13 (`pty.ts` ConPTY fallback). 2.13 runs AFTER 2.4 (shares `pty.ts`), never concurrent with it, and touches only internal fallback logic — it must NOT change 2.4's exported interface. ~1–2d, effectively free. 2.13 is not a shaping-pipeline consumer, so it is not gated behind 2.6.

> [!tip] Wave 3 (ONLY after 2.6 clears)
> **TRACK 2.7 (`osc133.ts`) ∥ TRACK 2.9a→2.9b (`input-state.ts` + `wedge-detectors/`) ∥ TRACK 2.11 (`recorder.ts`)** — three read-only consumers of the frozen 2.5 VT-grid stream (input-state depends on the grid, NOT on osc133 — the resolved dependency that makes this safe). **~4–5d, the single largest win.**
> - Convergence: 2.8 (needs 2.7) → 2.10 (needs 2.8, 2.9b) → 2.12 (last) → 2.14 (Codex, needs 2.12). 2.8 may marginally overlap the tail of 2.9/2.11 once 2.7 is done, but the window is too small to schedule as a track.

## Rollback
`manifoldd stop` tears down all PTY cleanly; a force-kill-all watchdog tracks child PIDs independently and kills the daemon + every child even if the daemon is unresponsive. **Structural:** CC Bash-tool calls run through the P1 pipe-exec hooks, never route through `manifoldd` → a wedged daemon degrades only daemon-owned sessions (UI/Codex/MCP) while ordinary CC keeps working. Removing `manifoldd` needs no `settings.json` undo — stop the process, gone.

## Done / runnable
`manifoldd` PTY on bash/zsh (full OSC133) + PowerShell (VT-grid + spike-decided OSC133 or flagged fallback); stop/kill work; VT grid parsed; input-state on 3 wedges + bare-prompt + replay-regression; **2.6 cleared**; MCP live; Codex data-correctness verified; asciicast records feed the input-state regression corpus.
