---
title: Manifold — Agent-Forward Terminal Roadmap
type: roadmap-index
status: p0-complete-no-go-on-l1 — P1 re-scope pending owner ratification (see docs/p0-gate.md)
tags: [roadmap, manifold, agentic-terminal]
---

# Manifold — Implementation Roadmap (index)

Codename **Manifold**: the terminal layer that treats the AI coding agent as its primary user — structured command-result envelopes, deterministic token shaping at the source, event-driven lifecycle, authoritative input-state detection, a unified supervision surface, and ANSI security sanitization. This roadmap fleshes tasks, dependencies, verification, and parallelization **within** the spec's fixed phase skeleton. It is the product of a multi-agent pipeline: 4 drafts → 4 adversarial critiques → 2 syntheses → 1 Opus stress-test merge → 2 parallelization finders → 1 Opus parallelization vet.

**Context:** solo developer side project, **Rust core** (re-decided 2026-07-24 under an owner efficiency mandate — see spec §10; TypeScript survives only in the P3 browser UI). "Parallel" throughout means the developer's own concurrent agent-assisted sessions on disjoint files — never a team.

## Cargo workspace layout (path key for all task file references)
- `crates/mfd/` — single user-facing binary: `init`/`uninstall`/`exec`/`shape`/`hook pre`/`hook post`. **No tokio.** Size profile (`opt-level="z"`, fat LTO, `codegen-units=1`, `panic="abort"`, `strip`).
- `crates/shape/` — shaping-pipeline lib (`vte`, `avt`, `memchr`); pure `shape(buffer) -> ShapedResult`, shared by `mfd` and `manifoldd`.
- `crates/protocol/` — envelope v0 + daemon↔client types (serde; TS types for the UI generated via `ts-rs`).
- `crates/manifoldd/` — P2 daemon: tokio, `portable-pty`, VT grid, `rmcp` MCP, `interprocess` IPC, asciicast recorder. `opt-level=3`.
- `ui/` — P3 browser app (TypeScript + xterm.js), served by `manifoldd` over localhost.
- `bench/`, `wrinkle-suite/`, `dist/` (cargo-dist config), `npm/` (wrapper package) — language-agnostic support dirs.

## Fixed phase skeleton
`P0 spike (GO/NO-GO)` → `P1 headless shaping core (MVP)` → `P2 PTY session daemon` → `P3 supervisor UI` → `P4 gated`. Appendix-A items (ATP protocol publication, LLM-summarization tier, native face/libghostty) are **gate-watch only** in P4 — never resurrected.

## Phases
- [[phase-0-steering-shaping-spike]] — ✅ **COMPLETE 2026-07-25. Verdict: NO-GO on L1 command rewriting; GO on L2-only + MCP re-architecture** (`docs/p0-gate.md`). Decisive: CC 2.1.220 re-matches permission rules against the rewritten command (live deny bypass); hooks bash-wrapped ~139 ms each (no exec form); no persistent shell across Bash calls. 0.1 scaffold + 0.5 L2 backstop graduate; L1 classifier archived in-tree (58 tests).
- [[phase-1-headless-shaping-core]] — ⚠️ **NEEDS RE-SCOPE before execution** (assumes L1; see p0-gate.md §Corrections). Original intent: **The true MVP.** One-line install (`curl`/`irm`, npm channel parallel) + `mfd init` shapes every CC session's output; full raw always recoverable; secrets/malicious escapes handled; benchmark proves real task-completion help. Pipe-based, no PTY. Parallel saving ~4–5d (biggest phase).
- [[phase-2-session-daemon]] — **PTY ownership begins.** `manifoldd` owns interactive sessions; VT grid, OSC133, input-state (3 wedges), L3 MCP tools, asciicast, Codex adapter. Parallel saving ~5–6d (two of the biggest levers).
- [[phase-3-supervisor-ui]] — **Supervision surface.** Dashboard of every concurrent session, stuck-flagging, live intervention with an automated keystroke-isolation safety test, replay. Parallel saving ~2–3d.
- [[phase-4-gated]] — **Build only what clears its gate.** Persistence → multi-client → state-diff sync, each gated on real dogfooding pain. Parallel saving ~0d.

## Risk & parallelization
- [[risk-register]] — sequencing risk register (R1–R12; R11/R12 added at the Rust re-decision), the three stress-test rulings, and the full parallelization verdict table.

## Decisions resolved (the A-vs-B tensions)
1. **Envelope v0 = spec §6 verbatim:** `{v, id, cmd, cwd, exit, duration_ms, shaped_output, bytes_raw, bytes_shaped, truncated, full_ref}` (11 required) + one optional `redactions_applied`.
2. **P0 overhead threshold:** added latency ≤ max(200 ms, 10% of raw median), per canonical command, median of ≥20 runs.
3. **P0 parallelization:** opportunistic, not planned — the classifier track is the critical path.
4. **verbose-build canonical =** `tsc --build --verbose --force` on a committed multi-project TS solution (`--force` defeats the incremental cache → reproducible full output).
5. **P1 detector precision ≥95%** (≤1 false trigger / 20) + **100% error retention (recall)** as a separate hard binary gate.
6. **P2 granularity:** explicit `2.13` ConPTY hardening as its own task; `2.9a/2.9b` spike/module split; spikes-first-and-parallel.
7. **Stack (2026-07-24, supersedes "Node/TypeScript settled"):** Rust core per spec §10 — `mfd` + `manifoldd` binaries, crates per the workspace layout above; hooks registered in **exec form** with matcher+`if` (no per-command shell spawn); distribution = cargo-dist one-line installer primary, npm wrapper (optionalDeps + postinstall fallback) parallel; VT-grid crate decided by 1-day bake-off at 2.5 (`wezterm-term` lean, `alacritty_terminal` fallback); P3 UI = localhost browser app served by `manifoldd` (no Electron; Tauri = optional later gate).

## Cross-phase invariants
- Envelope v0 is **extended (new optional fields) never broken**; `id` stays per-command; P2 adds `session_id`+`seq` as new optional fields; offsets live in a separate table keyed by `id`, not embedded.
- Classifier reused P0→P1 **verbatim**, and **never extends to PTY input** (PTY input is raw/unshaped; only output-shaping carries forward, after re-validation at 2.6).
- Kill-switch + fail-open protect every phase; `uninstall` + `manifoldd stop`/force-kill = the full off-switch.
- **Two decoupled execution paths:** CC's Bash-tool calls always run through the P1 pipe-exec hooks; the P2 daemon owns only its own PTY sessions. P1 pipe-exec is never torn out — a wedged daemon degrades only daemon-owned sessions, CC keeps working.
- Full raw buffer on disk = a **data** recoverability net distinct from the kill-switch **control** net; redaction protects LLM context, not local forensics (stated, not silent).
- Two standing drift checks: the cross-version job (1.10, recurring) and the PTY re-validation (2.6, gating).

## Parallelization summary
**Total realistic wall-clock saving: ~11–15 dev-days off the critical path** (P0 ~0.5–1d, P1 ~4–5d, P2 ~5–6d, P3 ~2–3d, P4 ~0d), assuming ~2 concurrent agent sessions typical, occasionally 3. This is a calendar compression, not a labor reduction; savings already discount for overlapping windows.

**Highest-value opportunities to prioritize:**
1. **P2 — `2.7 ∥ 2.9(a/b) ∥ 2.11` after 2.6 clears (~4–5d, single largest win).** Three read-only consumers of the frozen VT grid, on the critical path.
2. **P1 — `1.4a-d` 2-way split + `1.5` concurrent (~2–2.5d + ~1.5–2.5d).** Preceded by the 1.4-pre PTY-escape fixture pre-step and the `ShapedResult` interface freeze.
3. **P2 — `2.1 ∥ 2.2` (~1–2d, on the critical path).** Two cheap disjoint spikes that unblock the entire daemon.
4. **P1 — FIXTURE track (1.1→1.2 + 1.9a) ∥ CORE track (1.3→1.4) (~2–3d).**

**Gate-discipline reminders (non-negotiable):**
- **2.6-first.** Never start 2.7/2.9/2.11 concurrent with or before the 2.6 PTY re-validation blocker, even though their Deps list only 2.5 — 2.6 gates them in spirit.
- **No gate-jumping.** Nothing from P1 (including "free" 1.1 corpus curation) starts before the §0.8 GO; nothing from P2 (spikes or daemon code) starts before §12 clears — and 1.11's dogfood outcome is itself a §12 criterion; no P4 item is built on dependency-readiness, only on observed dogfooding pain.
- **Interface freezes before every fan-out:** `ShapedResult` before the 1.4/1.5 fan-out; 2.4's `pty.rs` interface before 2.13; 3.1's transport schema before the P3 UI split.
- **Keep dangerous chains serial:** multi-session keystroke routing (3.1→3.2→3.3→3.4b) and persistence→multi-client→sync (4.1→4.2→4.3).
