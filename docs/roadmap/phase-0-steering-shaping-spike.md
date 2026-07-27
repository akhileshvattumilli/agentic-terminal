---
title: "Phase 0 — Steering + Shaping Spike (GO/NO-GO)"
type: roadmap-phase
phase: 0
estimate: ~5.5–8 days
tags: [roadmap, manifold, phase-0]
---

# Phase 0 — Steering + Shaping Spike (GO/NO-GO)

> [!success] PHASE COMPLETE — 2026-07-25
> All tasks 0.1–0.8 executed and committed (`630d335..e82de5d`, 36/36 workspace tests green).
> **Gate verdict (§0.8): NO-GO for L1 command rewriting; GO for the L2-only + MCP-native re-architecture** — full evidence in `docs/p0-gate.md` (authoritative). Axis (a) failed hard (W7: CC 2.1.220 re-matches permission rules against the rewritten command — live deny bypass); axes (b)/(c) failed as measured; axis (d) partial-clean/superseded; axis (e) Rust validated. 0.1 + 0.5 graduate; the 0.3/0.4 classifier is archived in-tree with its test suite. Task checkboxes below left as executed record.

**Goal:** prove L1/L2 interception can reliably shape real Bash without corrupting shell state, and that token/overhead gains justify building — on the smallest defensible slice. Everything is throwaway-grade except the artifacts that graduate to Phase 1.

**Critical path:** fixtures → parser spike → classifier → measurement → gate.

> [!warning] Hard GO/NO-GO gate
> Nothing in Phase 1+ (including "free" corpus curation) starts until §0.8 returns **GO**. A NO-GO means re-architecting around L2-only + MCP-native, so overlapping later work would waste exactly the spend this gate protects.

## Ordered tasks
- [x] **0.1 — Scaffold + kill-switch + fail-open FIRST; stub `mfd exec` (pipe spawn passthrough), `mfd shape` (identity).** Files: cargo workspace (`crates/mfd/`, `crates/shape/` stub) with the size-profile release settings committed from day 1. Acc: `MANIFOLD_DISABLE=1` first-line → unmodified; forced panic + simulated hang → CC gets original verbatim (3 fixtures); `--version` runs; hooks registered in **exec form** (`args` set, verified — no shell spawn) with matcher + `if` predicate. **Size S.** Deps: — (blocks all). *(P0 is also the Rust-feasibility gate — see §0.8 axis (e).)*
- [x] **0.2 — Wrinkle fixtures BEFORE any classifier code.** File: `wrinkle-suite/cases.json` (~12–18). Acc: committed + hand-reviewed. **W1 cd** (bare; `cd x && npm install` → whole-compound passthrough) Tier A+B; **W2 env** (bare export; `export X=1 && npm test` → passthrough; `FOO=bar npm test` → rewrite preserving prefix) Tier A+B; **W4 quoting** (nested / `$()` / backticks, Tier A round-trip); **W7 permission-prompt** spec. **W3 pipes / W6 timeouts CUT** → hard rule: any pipe / `&` / `nohup` / `disown` / `-d` / `--detach` → always passthrough, logged to `known-gaps.md`. **Size M.** Deps: 0.1.
- [x] **0.3 — Shell-parser feasibility spike** (highest-uncertainty; its own honestly-sized task, NOT same-day). File: `crates/mfd/spikes/parser-eval.md`. Acc: written finding — "crate X tokenizes W1/W2/W4 correctly" (candidates to evaluate: `tree-sitter-bash`, `yash-syntax`, `conch-parser`, `shell-words`; weigh binary-size cost against the `mfd` size profile) OR "no adequate crate → classifier scoped to named leaf families + hand-rolled top-level tokenization; out-of-scope documented." **Either outcome defines what "100% fidelity" means.** **Size M (1–1.5d wildcard).** Deps: 0.2.
- [x] **0.4 — Classifier + L1 rewrite + W7 trust verification.** Files: `crates/mfd/src/hook/{classify.rs, pre.rs}`. Acc: 0.2 fixtures 0 failures; leaf → `mfd exec -- <argv>`; builtins/state-mutating → passthrough; compound/control → whole passthrough; pipe/bg/timeout → hard passthrough branch verified hit; end-to-end hook latency (spawn + classify + respond) <50 ms; W7: scratch-CC permission prompt shows ORIGINAL not `mfd exec`. **Size L (1.5–2d).** Deps: 0.3.
- [x] **0.5 — L2 PostToolUse backstop stub** (mechanical head/tail via `updatedToolOutput`). File: `crates/mfd/src/hook/post.rs`. Acc: reduces size ≥1 passthrough; no crash on malformed tail. **Size S.** Deps: 0.4 (build may precede — see parallel note).
- [x] **0.6 — Canonical-command capture + pinned real-tokenizer measurement.** File: `bench/canonical/`. Acc: 5 commands captured raw → fixtures; raw vs shaped via pinned Anthropic `count_tokens`; net token reduction required on ALL 5 individually. **Size M.** Deps: 0.5 (capture sub-part only needs 0.1).
- [x] **0.7 — Overhead measurement.** File: `bench/overhead/` (hyperfine + scripts). Acc: wall-clock/command vs raw, ≥20 runs median, vs gate threshold; **isolate + report the hook-spawn component on Windows specifically** (exec-form spawn cost incl. Defender; this is the number the Rust pivot was made for). **Size S.** Deps: 0.4 (harness scaffold may precede).
- [x] **0.8 — GO/NO-GO checkpoint.** File: `docs/p0-gate.md`. Four axes (below). **Size S.** Deps: 0.2, 0.4, 0.6, 0.7.

## 5 canonical commands
1. `npm install` cold, scratch repo with lockfile, ~50+ deps
2. `pytest -v` — ≥1 failing among ≥10 passing
3. `docker build .` — Dockerfile ≥4 RUN layers, multi-KB output
4. `git log --stat -n 30` — pinned fixture-repo commit
5. `tsc --build --verbose --force` — committed multi-project TS solution (fallback `--extendedDiagnostics`)

## Gate (§0.8) — four hard axes (each individually thresholded) + one soft memo axis
- **(a) Fidelity** — 0 failures on W1/W2/W4/W7 in-scope, hard binary, no "or labelled-fallback" softening.
- **(b) Net token** — shaped < raw on **all 5** commands individually.
- **(c) Overhead** — ≤ max(200 ms, 10% of raw median) per command.
- **(d) No broken runs** — its *own* axis: n=5 scratch-CC sessions per command, hand-checked exit-code match + zero exceptions/crashes/hangs. Oracle explicitly **manual at n=5**.
- **(e) Rust feasibility (v1.1)** — soft axis, honest memo line: did language friction (not the 0.3 wildcard) drive any overrun? A "yes" doesn't auto-fail the gate but must be written down and weighed in the GO/NO-GO memo.

**GO** → 0.1/0.4/0.5 graduate to Phase 1 unchanged. **NO-GO** → re-architect as L2-only + MCP-native, hard stop (no iterating in place).

## Parallelization (~0.5–1d saved — meaningful given the tight R5 box)
> [!tip] Tracks
> - **TRACK A (critical path):** 0.1 → 0.2 → 0.3 → 0.4.
> - **TRACK B (bench, once 0.1):** 0.6 **capture sub-part** (`bench/canonical/`, needs only 0.1) runs disjoint from the classifier track. 0.7 **harness scaffold** may be *built* against the 0.1 stub — but real numbers require 0.4.
> - **TRACK C (once 0.3→0.4 underway):** 0.5 (`hook/post.rs`) built + unit-tested standalone; **wire and verify its acceptance after 0.4** defines the passthrough set.
> - **Convergence:** 0.6 measurement joins after 0.5; 0.7 measurement after 0.4; token number at 0.8.
> - **Not worth splitting** 0.5 vs 0.7 into two dedicated S sessions (coordination cost > saving).

## Rollback
Kill-switch + fail-open from 0.1 **are** the P0 rollback; the scratch CC project is disposable. On NO-GO → archive 0.1/0.2 (reusable for an L2-only re-architecture), discard 0.3/0.4.

## Done / runnable
`cargo test -p mfd --test wrinkles` → 0 in-scope failures; `bench/canonical` runner → 5-command table; overhead numbers (incl. isolated Windows hook-spawn cost); a written GO/NO-GO memo citing the four numeric criteria + the Rust-feasibility line. No product yet.
