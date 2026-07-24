# Agent-Forward Terminal (codename "Manifold") — Project Package

**State: fully researched + planned, zero code written. Next action: execute Phase 0.**
Packaged 2026-07-22. This folder is a self-contained snapshot — everything a fresh machine/session needs to start building. (Canonical master copies also live in the Obsidian vault under `Projects/Agentic Terminal/`; if the two ever diverge, whichever you actively work from becomes the truth — keep them synced or pick one.)

## What this project is

A terminal **layer** that treats AI coding agents (Claude Code, Codex CLI) as its **primary user** — explicitly NOT "a terminal with an AI chat bolted on."

It intercepts Claude Code's Bash traffic via documented hooks, shapes command output deterministically at the source (strip ANSI/progress spam, dedup, error-biased truncation), returns exit-code-first structured envelopes, and — in later phases — owns PTY sessions (input-wait detection, diff-since-mark reads, notify-don't-poll events) and gives the human one supervision surface for N parallel agents.

**Why it's worth building (research-verified):** ~89% of an agent's terminal tokens are CLI noise; measured shaping wins run 54 KB → 27 bytes on progress spam; interactive-prompt wedges and background-task polling loops (documented up to ~1M wasted tokens) are unfixable from the harness side alone. Nobody combines shaping + envelopes + lifecycle events + input-state + supervision in one layer — RTK, Warp, cmux, and the tmux MCPs each hold one shard only.

## Reading order

1. **`docs/spec.md`** — Product Spec v1.0. Vision, verified steering design (§4), staged architecture (§5), tech stack decision (§10), MVP exit criteria (§12), risks (§13). Appendix A = the adversarial-review decision log.
2. **`docs/roadmap/_roadmap.md`** — roadmap index: phase links, resolved decisions, cross-phase invariants, parallelization plan (~11–15 dev-days of wall-clock savings identified).
3. **`docs/roadmap/phase-0-steering-shaping-spike.md`** — **start executing here.**
4. `docs/roadmap/risk-register.md` — R1–R10 + stress-test rulings.
5. `docs/research/` — the five evidence annexes (all claims cited):
   - `landscape.md` — competitors, whitespace analysis, copy/avoid lessons
   - `agent-mechanics.md` — how CC/Codex actually run shells; failure-mode catalog F1–F10; the 10 agent-side requirements
   - `protocols.md` — OSC 133/633, tmux control mode, adopt/extend/invent substrate recommendation
   - `token-efficiency.md` — technique catalog, existing-tools survey, token cost math
   - `architecture-options.md` — build-vs-fork-vs-middleware scoring (D 30 > C 25 > B 23 > A 16)
6. `docs/review-contrarian.md` — the adversarial review (RETHINK → re-sequenced) + resolution note.

## Load-bearing facts (verified — do not re-derive, do not doubt without re-checking)

- **Steering is deterministic, not model-dependent:** Claude Code `PreToolUse` hooks can rewrite tool input via `hookSpecificOutput.updatedInput` (works for Bash; the modified command is what executes), and `PostToolUse` hooks can replace the result the model sees via `hookSpecificOutput.updatedToolOutput`. Verified against code.claude.com/docs/en/hooks (2026-07). Caveat: the permission prompt shows the ORIGINAL command; rewrite applies post-approval.
- **CC's Bash tool = one persistent shell over pipes (no PTY):** cwd/env persist across calls; `\r`/ANSI arrive raw; output middle-truncated at 30k chars (can drop the error line). Therefore command-wrapping must be **selective** — `cd`/`export`/built-ins pass through untouched or shell state breaks. This is the #1 Phase 0 wrinkle.
- **Progress bars are TTY-gated:** pipe-captured fixtures under-represent them; Phase 1 shaping fixtures must include PTY-captured output (roadmap task 1.4-pre).
- **Tech stack is DECIDED: Node/TypeScript.** Do not reopen (spec §10 has the rationale).
- **Phase gates are hard:** nothing from Phase 1 starts before Phase 0's GO (§0.8); nothing from Phase 2 before Phase 1's exit (§12). Appendix-A deferrals (public "ATP" protocol, LLM summarization tier, native libghostty face) stay deferred — gate-watch only.

## Next action

Run **Phase 0** (~5.5–8 days): a minimal `mfd` CLI + PreToolUse rewrite hook + PostToolUse backstop, measured against the wrinkle suite (cd/env persistence, quoting, permission-prompt behavior) and 5 canonical noisy commands. It is a deliberate GO/NO-GO gate — it can kill or confirm the project for a week's cost. Overhead threshold: added latency ≤ max(200 ms, 10% of raw median). Everything is specified in `docs/roadmap/phase-0-steering-shaping-spike.md`.

## Kickoff prompt for a fresh agent session

> Read README.md, docs/spec.md, docs/roadmap/_roadmap.md, and docs/roadmap/phase-0-steering-shaping-spike.md in this folder. The project is fully planned; do not re-litigate settled decisions (spec Appendix A + roadmap "Decisions resolved"). Begin executing Phase 0 as specified: set up the Node/TypeScript project skeleton and implement the spike tasks in dependency order, treating §0.8 as a hard GO/NO-GO gate before any Phase 1 work.

## Provenance

Produced 2026-07-22 by a /gocrazy run: 5 parallel research legs (web-sourced, citation-backed) → synthesized spec → adversarial contrarian review (all 11 objections ruled on; see Appendix A) → independent verification of the hook capabilities → multi-agent roadmap pipeline (4 drafts → 4 critiques → 2 syntheses → Opus stress-test merge → parallelization pass). Personal project — not GSS work; keep off shared company stores.
