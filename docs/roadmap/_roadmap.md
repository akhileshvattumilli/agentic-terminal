---
title: Manifold — Agent-Forward Terminal Roadmap
type: roadmap-index
status: paused
tags: [roadmap, manifold, agentic-terminal]
---

# Manifold — Implementation Roadmap (index)

## Current checkpoint — 2026-11-07

**Paused by the owner. macOS is the sole current delivery target; Windows is deferred.** Current implementation state is in [the resume](../RESUME-2026-11-07.md) and [the session overview](../sessions/11-07-26 NW-1/_overview.md). Phase details below are historical planning; do not treat their old status claims as the latest checkpoint.

- [x] External-only environment and replay rollover repair independently reviewed.
- [x] Native Mac PTY implementation committed at `3b3ef06`; 28 developer checks passed.
- [ ] Mac mutation checks: not started; prepared runner unvalidated.
- [ ] Independent native runtime review and final approval: pending; corrected static review is clean.
- [ ] Preserve startup detector events and implement daemon IPC/MCP control on Mac.
- [ ] Supervisor schema/UI after the Mac control workflow is verified.

Do not resume implementation or verification until the owner asks to continue.

Codename **Manifold**: the terminal layer that treats the AI coding agent as its primary user — structured command-result envelopes, deterministic token shaping at the source, event-driven lifecycle, authoritative input-state detection, a unified supervision surface, and ANSI security sanitization. This roadmap fleshes tasks, dependencies, verification, and parallelization **within** the spec's fixed phase skeleton. It is the product of a multi-agent pipeline: 4 drafts → 4 adversarial critiques → 2 syntheses → 1 Opus stress-test merge → 2 parallelization finders → 1 Opus parallelization vet.

**Context:** solo developer side project, **Rust core** (re-decided 2026-07-24 under an owner efficiency mandate — see spec §10; TypeScript survives only in the P3 browser UI). "Parallel" throughout means the developer's own concurrent agent-assisted sessions on disjoint files — never a team.

## Cargo workspace layout (path key for all task file references)
- `crates/mfd/` — the per-command binary: `init`/`uninstall`/`shape`/`hook post`. **No tokio.** Size profile (`opt-level="z"`, fat LTO, `codegen-units=1`, `panic="abort"`, `strip`) — it is spawned on every Bash tool call. (`hook pre` and `exec` are P0 artifacts: `hook pre` is dead with L1; `exec` survives bench-only. P1 v2 ruling (a).)
- `crates/shape/` — shaping-pipeline lib (`vte`, `avt`, `memchr`); pure `shape(buffer, opts) -> ShapedResult`, shared by `mfd` and `manifoldd`. Stays syntax-agnostic — command classification lives in `mfd`.
- `crates/protocol/` — envelope v0, the `~/.manifold/buf` store layout (`buf.rs`), + daemon↔client types (serde; TS types for the UI generated via `ts-rs`). Shared by `mfd` (writer) and `mfd-mcp` (reader).
- `crates/mfd-mcp/` — **(P1 v2)** the MCP recovery server: `rmcp` (pinned 2.x, `server,macros,transport-io`), stdio, read-only tools over the buffer store. Long-lived (one spawn per CC session), so tokio + `opt-level=3` are correct here and the no-tokio rule that governs `mfd` does not apply.
- `crates/manifoldd/` — P2 daemon: tokio, `portable-pty`, VT grid, `rmcp` MCP, `interprocess` IPC, asciicast recorder. `opt-level=3`.
- `ui/` — P3 browser app (TypeScript + xterm.js), served by `manifoldd` over localhost.
- `bench/`, `wrinkle-suite/`, `dist/` (cargo-dist config), `npm/` (wrapper package) — language-agnostic support dirs.

## Fixed phase skeleton
`P0 spike (GO/NO-GO)` → `P1 headless shaping core (MVP)` → `P2 PTY session daemon` → `P3 supervisor UI` → `P4 gated`. Appendix-A items (ATP protocol publication, LLM-summarization tier, native face/libghostty) are **gate-watch only** in P4 — never resurrected.

## Phases
- [[phase-0-steering-shaping-spike]] — ✅ **COMPLETE 2026-07-25. Verdict: NO-GO on L1 command rewriting; GO on L2-only + MCP re-architecture** (`docs/p0-gate.md`). Decisive: CC 2.1.220 re-matches permission rules against the rewritten command (live deny bypass); hooks bash-wrapped ~139 ms each (no exec form); no persistent shell across Bash calls. 0.1 scaffold + 0.5 L2 backstop graduate; L1 classifier archived in-tree (58 tests).
- [[phase-1-headless-shaping-core]] — ✅ **RE-SCOPED to v2 (L2-only + MCP), 2026-07-26** — carries p0-gate.md §Corrections 1–4. **The true MVP.** One-line install (`curl`/`irm`, npm channel parallel) ships **two** binaries (`mfd` + `mfd-mcp`); `mfd init` registers **`PostToolUse` + `PostToolUseFailure`** (L1 is dead — mfd can never alter a command) with an `if` predicate at hook-entry placement, plus an MCP server; shaping happens via `updatedToolOutput` on the success event (the failure event is **append-only** — Manifold structurally cannot drop a failing command's error line), and everything elided is recoverable through MCP tools over a store written **before** shaping. **Task 1.0's live probes are COMPLETE** (`docs/l2-payload-contract.md`). Secrets/malicious escapes handled (L2 is now the only sanitization point); benchmark proves real task-completion help **and** publishes the ~139 ms/command overhead beside the token win. Pipe-based, no PTY. Parallel saving ~4–5d (biggest phase).
- [[phase-2-session-daemon]] — **PTY ownership begins.** `manifoldd` owns interactive sessions; VT grid, OSC133, input-state (3 wedges), L3 MCP tools, asciicast, Codex adapter. Parallel saving ~5–6d (two of the biggest levers).
- [[phase-3-supervisor-ui]] — **Supervision surface.** Dashboard of every concurrent session, stuck-flagging, live intervention with an automated keystroke-isolation safety test, replay. Parallel saving ~2–3d.
- [[phase-4-gated]] — **Build only what clears its gate.** Persistence → multi-client → state-diff sync, each gated on real dogfooding pain. Parallel saving ~0d.

## Risk & parallelization
- [[risk-register]] — sequencing risk register (R1–R12; R11/R12 added at the Rust re-decision), the three stress-test rulings, and the full parallelization verdict table.

## Decisions resolved (the A-vs-B tensions)
1. **Envelope v0 = spec §6:** `{v, id, cmd, cwd, exit, duration_ms, shaped_output, bytes_raw, bytes_shaped, truncated, full_ref}` + optional `redactions_applied`. **Amended 2026-07-26 (P1 v2 ruling (a)), one ratified break:** `exit` widens to `integer | null` + optional `exit_source: observed|unavailable|inferred`. **Updated after task 1.0's probes: the exit gap is CLOSED** — `PostToolUse` is success-only and `PostToolUseFailure` carries `Exit code N`, so the two events partition Bash outcomes exactly and `exit` is **observed on both paths**. The widening is kept as insurance for degraded cases (a future CC, a malformed payload, P2) but should never be exercised on 2.1.220. New optional fields: `persisted_source`, `source_truncated_upstream`. Extend-never-break resumes after task 1.3.
2. **Overhead threshold:** added latency ≤ max(200 ms, 10% of raw median), per canonical command, median of ≥20 runs. **P1 v2 reality:** with L1 gone there is one hook, ~139 ms/command on the dev machine — but **task 1.0 resolved that the hook `if` predicate IS honored** (at hook-entry placement; P0's negative was a schema-placement error), so that unconditional cost is now the **fallback** world, not the expected one: with `if` registered the hook does not spawn at all for non-matching commands. **Coverage gate RESOLVED: `{cargo, git, docker, npm}` = 4/4 noisy-corpus commands (100%) ≥ 80% → the success hook registers WITH `if`; `PostToolUseFailure` registers WITHOUT it** (rare, and allowlisting would silently drop failure telemetry for unlisted tools). **No multi-rule `if` exists — an array-valued one silently invalidates the entire settings file, so `mfd init` emits N single-rule entries.** The number is measured early (1.0-oh, matched/unmatched arms), re-measured after signing (1.8), and **published beside the token win** as a §12 criterion rather than being engineered around.
3. **P0 parallelization:** opportunistic, not planned — the classifier track is the critical path.
4. **verbose-build canonical =** `tsc --build --verbose --force` on a committed multi-project TS solution (`--force` defeats the incremental cache → reproducible full output).
5. **P1 detector precision ≥95%** (≤1 false trigger / 20) + **100% error retention (recall)** as a separate hard binary gate.
6. **P2 granularity:** explicit `2.13` ConPTY hardening as its own task; `2.9a/2.9b` spike/module split; spikes-first-and-parallel.
7. **Stack (2026-07-24, supersedes "Node/TypeScript settled"):** Rust core per spec §10 — `mfd` + `manifoldd` binaries (+ `mfd-mcp` from P1 v2), crates per the workspace layout above; ~~hooks registered in **exec form** with matcher+`if` (no per-command shell spawn)~~ **PARTLY FALSIFIED by P0: CC 2.1.220 has no true exec form — every hook is wrapped in `/usr/bin/bash -c`, and hook paths must use forward slashes on Windows or they silently never fire. The `if` predicate, however, IS honored — RESOLVED by task 1.0 probe P4: it must sit on the HOOK ENTRY, not the matcher group (where it is silently ignored, which is what P0 actually measured). Matching decomposes compound, env-prefixed and piped commands**; distribution = cargo-dist one-line installer primary, npm wrapper (optionalDeps + postinstall fallback) parallel; VT-grid crate decided by 1-day bake-off at 2.5 (`wezterm-term` lean, `alacritty_terminal` fallback); P3 UI = localhost browser app served by `manifoldd` (no Electron; Tauri = optional later gate).

## Cross-phase invariants
- Envelope v0 is **extended (new optional fields) never broken** — with exactly one ratified break, the `exit` widening in Decision 1, taken at task 1.3 and closed there; `id` stays per-command (= `tool_use_id` on the L2 path); P2 adds `session_id`+`seq` as new optional fields; offsets live in a separate table keyed by `id`, not embedded.
- **Manifold never alters a command.** P0 proved a `PreToolUse` rewrite bypasses CC's permission rules; from P1 v2 on, `tool_input.command` is **read-only** — legitimate for classification, never for rewriting. The archived P0 classifier is reused for tokenizing only; its `Decision::Rewrite` path ships nowhere.
- **Store-before-shape:** nothing is ever elided from output that has not first been persisted recoverably. A failed store write means shape nothing. The store is **raw**, a **single combined stream** (`raw.out` — CC folds stderr into stdout), written content-first with `meta.json` as the atomic commit marker; **redaction is applied at READ time** — to the hook replacement and to every MCP tool response — never to the stored bytes. Above ~30 KB the store **ingests CC's own persisted output file** (`persistedOutputPath`), falling back to the handed bytes when that undocumented field is absent.
- Kill-switch + fail-open protect every phase; `uninstall` (both binaries) + `manifoldd stop`/force-kill = the full off-switch. Shaping and MCP recovery are independently disableable.
- **Two decoupled execution paths:** CC's Bash-tool calls run through the P1 PostToolUse hook (CC executes the command itself); the P2 daemon owns only its own PTY sessions. The P1 hook path is never torn out — a wedged daemon degrades only daemon-owned sessions, CC keeps working.
- Full raw buffer on disk = a **data** recoverability net distinct from the kill-switch **control** net; redaction protects LLM context, not local forensics (stated, not silent). **P1 v2.1 bound — RESOLVED by probe 1.0 P1, and better than the pre-probe assumption:** above ~30 KB CC persists the full output itself and hands the hook `persistedOutputPath`, which the store **ingests** — so `full_ref` there genuinely means full (`persisted_source: "cc_persisted"`). When that undocumented field is absent or unreadable, the store falls back to what the hook received, flagged `source_truncated_upstream: true` (`persisted_source: "hook_payload"`). The one genuinely unrecoverable case: **>30 KB output from a FAILING command** — middle-elided to ~10 KB and never persisted by anyone, so it is lost until P2's PTY ownership. Never claim more than the mechanism delivers, and state which band applied.
- Two standing drift checks: the cross-version job (1.10, recurring) and the PTY re-validation (2.6, gating).

## Parallelization summary
**Total realistic wall-clock saving: ~11–15 dev-days off the critical path** (P0 ~0.5–1d, P1 ~4–5d, P2 ~5–6d, P3 ~2–3d, P4 ~0d), assuming ~2 concurrent agent sessions typical, occasionally 3. This is a calendar compression, not a labor reduction; savings already discount for overlapping windows.

**Highest-value opportunities to prioritize:**
1. **P2 — `2.7 ∥ 2.9(a/b) ∥ 2.11` after 2.6 clears (~4–5d, single largest win).** Three read-only consumers of the frozen VT grid, on the critical path.
2. **P1 — `1.4a-d` 2-way split + the `1.3-mcp`/`1.5` track concurrent (~2–2.5d + ~1.5–2.5d).** Preceded by the 1.4-pre PTY-escape fixture pre-step and a double interface freeze: `ShapeOpts`/`ShapedResult` **and** the `crates/protocol::buf` store layout (`mfd` writes it, `mfd-mcp` reads it).
3. **P2 — `2.1 ∥ 2.2` (~1–2d, on the critical path).** Two cheap disjoint spikes that unblock the entire daemon.
4. **P1 — FIXTURE track (1.1→1.2→1.4-pre + 1.9a) ∥ CONTRACT track (1.0→1.3) ∥ OVERHEAD (1.0-oh) (~2–3d).**

**Gate-discipline reminders (non-negotiable):**
- **2.6-first.** Never start 2.7/2.9/2.11 concurrent with or before the 2.6 PTY re-validation blocker, even though their Deps list only 2.5 — 2.6 gates them in spirit.
- **No gate-jumping.** Nothing from P1 (including "free" 1.1 corpus curation) starts before the §0.8 GO; nothing from P2 (spikes or daemon code) starts before §12 clears — and 1.11's dogfood outcome is itself a §12 criterion; no P4 item is built on dependency-readiness, only on observed dogfooding pain.
- **Interface freezes before every fan-out, and each freeze is an OWNED TASK, not an instruction:** P1 task **1.3f** freezes `ShapeOpts`/`ShapedResult`, the `crates/protocol::buf` layout, and every manifest edit in one commit before the Wave-2 fan-out (1.3-mcp/1.5/1.4a-d) — after which only 1.3f's owner touches a manifest; 2.4's `pty.rs` interface before 2.13; 3.1's transport schema before the P3 UI split.
- **Keep dangerous chains serial:** multi-session keystroke routing (3.1→3.2→3.3→3.4b) and persistence→multi-client→sync (4.1→4.2→4.3).
