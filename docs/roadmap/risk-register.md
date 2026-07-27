---
title: "Manifold — Risk Register, Stress-Test Rulings & Parallelization Verdicts"
type: roadmap-risk
tags: [roadmap, manifold, risk, parallelization]
---

# Risk Register, Stress-Test Rulings & Parallelization Verdicts

Companion to [[_roadmap]]. Three sections: the sequencing risk register (R1–R12; R11/R12 added at the 2026-07-24 Rust re-decision), the three stress-test rulings that shaped the roadmap, and the full parallelization verdict table.

## Sequencing risk register

| # | Risk | Likelihood | Impact | Early-warning signal | Mitigation / contingency in the roadmap |
|---|---|---|---|---|---|
| R1 | P1 shaping built on pipe output needs PTY rework (TTY-gated escapes — progress bars/spinners/CR-redraws pipes never emit — hit 1.4a/1.4b, shift 1.4e) | High | Med-High | 2.6 median drops >10pp on a class, or a retention fixture fails, under `portable-pty` | 1.4a/1.4b fixtures mandated to include PTY-captured TTY escapes (1.4-pre) from Phase 1; 2.6 hard blocker before any PTY-dependent feature; pipeline is a pure `shape(buffer)` fn that re-runs unmodified |
| R2 | Shell-parser feasibility (0.3) finds no adequate Rust crate (candidates: tree-sitter-bash, yash-syntax, conch-parser, shell-words) → "100% fidelity" redefined to named leaf families | Medium | Medium | 0.3 finding says "no adequate crate" | 0.3 own honestly-sized wildcard before 0.4; both outcomes proceed-able; fixtures (0.2) first so the bar is explicit |
| R3 | PowerShell descope collides with the dev's daily shell — degraded mode concentrates in the primary interactive env | Med-High | Medium | Dogfooding P2 PowerShell sessions feel low-fidelity; wedge detector misses PowerShell prompts | 2.7 spike-then-decide (PSReadLine may make it cheap); 2.9a fixtures must include ≥1 PowerShell/Windows prompt; VT-grid fallback keeps input-state functioning |
| R4 | Input-state heuristic trickle — unbounded adversarial prompt space, no intrinsic "done" | High (of some slip) | Medium | Adding a 4th/5th wedge before the 3-wedge exit; "just one more heuristic" | Hard cap 3 wedges for P2 exit; others = dogfood-driven backlog, one at a time, never speculative; asciicast replay-regression makes later additions cheap+isolated |
| R5 | P0 1-week box overruns, driven by 0.3 | Medium | Low | 0.3 exceeds 1.5d; 0.4 blocked | Honest sizing 5.5–8d, 0.3 flagged; scope cut to minimum-viable (W3/W6 dropped); nothing dogfooded so slip is contained |
| R6 | Codex-sandbox or ConPTY spike returns negative → daemon spawn model must change | Low-Med | High | 2.1 denial messages; 2.2 ConPTY spawn/resize fails | Both spikes at the front of P2, parallel, before 2.4 commits the spawn shape; IsWindows fallback + 2.13 hardening as a dedicated task |
| R7 | Envelope v0 forward-compat fails P2 (field rename or per-command→per-session change) | Low | High | 1.3b paper-design can't slot `session_id`/`seq`/offsets without a rename | §6 verbatim + 1.3b paper-design + conformance test pinning 11 fields; `id` per-command, `session_id`/`seq` new optional, offsets separate keyed table (additive-only) |
| R8 | Paired task-success benchmark noisy (stochastic CC, live-LLM cost/flakiness) → GO signal at 1.9 unreliable | Medium | Medium | High trial-to-trial variance at N=5; per-class medians unstable | Oracle = exit code only, no LLM judge; N=5 trials/condition; report success rate not single pass/fail; corpus checksum-frozen before tuning |
| R9 | Multi-client keystroke misrouting found late in P3 | Medium | High | 3.4 Playwright isolation test shows B/C receiving A's bytes | 3.3 single-session correctness before 3.4; 3.4 automated isolation test GATES broad intervention |
| R10 | Phase 1 calendar magnitude stalls a side project (motivation) | Medium | Medium | Weeks pass without a shippable milestone | P1 decomposed into pure-function stages + 2-way parallel 1.4a-d (4-way available); the 1.8 installer an early usable artifact; dogfood (1.11) intrinsic motivation |
| R11 | **Rust learning curve (v1.1):** solo dev with no Rust history building the whole core in Rust (owner efficiency directive — accepted, not accidental) | Med-High | Medium | P0 overruns driven by language friction rather than the 0.3 wildcard; borrow-checker fights on the daemon's thread/async bridge | Every hard subsystem is a mature crate (portable-pty/wezterm-term/avt/rmcp — nothing VT-shaped hand-rolled); agent-assisted development; P0 gate axis (e) makes friction an explicit memo line; the researched reader-thread→mpsc bridge pattern is copied, not invented |
| R12 | **`wezterm-term` unpublished (git-dep)** — rev pinning friction, upstream drift, no semver | Medium | Low-Med | Pinned rev fails to build on toolchain bump; needed fix lands only on wezterm main | Pin exact rev; `alacritty_terminal` (crates.io) is the pre-validated drop-in fallback — 2.5 bake-off makes the swap a contained decision; OSC133 scanning sits beside the grid so the crate choice stays reversible |

## Stress-test rulings (from the Opus merge)

1. **Most likely REWORK:** the P1 shaping pipeline (1.4) built against pipe output, re-validated at 2.6 — and it's MORE than one stage (1.4a more escapes; 1.4b barely exercises under pipe since progress redraws are TTY-gated = designed against the wrong input; 1.4e second-order via a different line structure). 2.6 placement is correct for CONTAINMENT (before OSC133/input-state/MCP/UI) but detection ≠ prevention. **Adjustment:** 1.4a/1.4b fixtures MUST include TTY-gated escapes captured via a PTY from Phase 1 (task 1.4-pre) — drops expected rework from "several stages" to "at most a detector re-tune."
2. **Most likely WRONG dependency assumption:** "PowerShell OSC133 descope is safe/costless." The other candidates are sound (input-state reads the rendered grid; the classifier can't leak to PTY input; envelope additive-only is well-mitigated). The PowerShell descope collides with a concrete fact — it's the dev's primary daily shell — so degraded mode concentrates where the dev works most, while high-fidelity work targets bash/zsh (touched mainly THROUGH the CC Bash tool). **Adjustment:** 2.7 spike-then-decide + 2.9a must include PowerShell prompt fixtures.
3. **Biggest SCHEDULING risk:** the open-ended input-state heuristic trickle (2.9) — the only major task with no intrinsic "done", an unbounded adversarial input space, a solo dev with no deadline most exposed to perfectionism. (P0 box bounded; P1 the biggest consumer but planned; parser spike bounded either/or.) **Adjustment:** the 3-wedge cap is a hard phase-exit gate; additional wedges are dogfood-driven one-at-a-time, never speculative; asciicast replay-regression makes later additions cheap+isolated — converting an open-ended leak into a bounded, test-guarded backlog.

## Parallelization verdict table

Verdicts: **Confirmed** / **Confirmed-with-caveat** / **Not-worth-splitting** / **Rejected**. Rejected gate-jumps (A–E) preserved so the reasoning survives.

| # | Opportunity (task IDs) | Verdict | Disjoint-files justification | Est. saving | Risk that breaks independence |
|---|---|---|---|---|---|
| **P0** | | | | | |
| 1 | 0.6-capture ∥ classifier track (0.3→0.4) | Confirmed | `bench/canonical/` vs `crates/mfd/src/hook/{classify,pre}.rs`; capture needs only 0.1 | ~0.5–1d | Over-claiming if measurement (needs 0.4/0.5) reported "done" during capture |
| 2 | 0.7 overhead **harness scaffold** ∥ 0.3→0.4 | Confirmed-with-caveat | `bench/overhead/` vs `crates/mfd/src/hook/*` | ~0.5d (scaffold only) | Measuring the stub is meaningless — real numbers need 0.4's classify+rewrite path |
| 3 | 0.5 L2 backstop built ∥ 0.3→0.4, wired after 0.4 | Confirmed-with-caveat | `hook/post.rs` vs `hook/{pre,classify}.rs`; separate lifecycle | ~0.5–1d hidden | Final acceptance needs 0.4's classifier to define the passthrough set |
| 4 | 0.5 ∥ 0.7 as two dedicated S tracks | Not-worth-splitting | Disjoint but both Size S | ~0.5d nominal | Solo coordination cost > saving |
| **P1** | | | | | |
| 5 | FIXTURE (1.1→1.2) ∥ CORE (1.3→1.4a-d) | Confirmed | `bench/{corpus,injected-errors,benign}` vs `crates/{mfd,shape,protocol}/`; 1.4a-d Deps only 1.3 | ~2d (extended window) | None; convergence only at 1.4e (gated 1.2) |
| 6 | 1.4a-d split — **2-way** after 1.4-pre fixture | Confirmed-with-caveat | `crates/shape/src/stages/*.rs` — one file/stage, none call another until 1.6 | ~2–2.5d (2-way); ~3–4d if 4-way | 1.4a+1.4b share the PTY-escape fixture — capture as ONE pre-step; 1.4e EXCLUDED (last for risk) |
| 7 | 1.5 structured ∥ 1.4 (interface-only dep) | Confirmed-with-caveat | `shape/structured/*` vs `shape/stages/*`; converges only at 1.6 | ~1.5–2.5d | Freeze `ShapedResult` stub first; if profiled `--json` carries ANSI, 1.5 reuses 1.4a (schedule 1.4a early) |
| 8 | 1.9a task-curation ∥ 1.1/1.3 at kickoff | Confirmed | `bench/tasks/` touches no `crates/*` and no corpus | ~0.5–1d free | None — pure authoring; only 1.9b needs 1.6 |
| 9 | 1.7→1.8 (`cli`) ∥ 1.9b→1.10 (`bench/`) after 1.6 | Confirmed | `crates/mfd/` + `dist/` + `npm/` vs `bench/`; 1.9 Deps 1.6,1.1 (NOT 1.7) | ~1–2d | Do NOT let the benchmark harness invoke the 1.8 installer — silently re-introduces the dep |
| 10 | 1.10 as its own dedicated session | Not-worth-splitting | `bench/verify-cc-versions/`, Deps 1.6 | ~0.5d nominal | Size S + recurring — fold into the bench track |
| **P2** | | | | | |
| 11 | 2.1 ∥ 2.2 (spikes) | Confirmed (strong) | `codex-sandbox.md` vs `conpty.md`; unrelated external systems | ~1–2d on critical path | None; both feed 2.3 |
| 12 | 2.7 ∥ 2.9(a/b) ∥ 2.11 — **only after 2.6 clears** | Confirmed-with-caveat | `osc133.rs` / `input_state.rs`+`wedge_detectors/` / `recorder.rs` — read-only consumers of frozen 2.5 grid | ~4–5d, single largest win | MUST run after 2.6 (rejection D); building against a pipeline 2.6 might re-tune wastes the spend (R1) |
| 13 | 2.13 ConPTY hardening ∥ 2.5→2.12, after 2.4 | Confirmed-with-caveat | `pty.rs` internal fallback vs `vt_grid/osc133/input_state/recorder` (which only import it) | ~1–2d absorbed | Runs after 2.4 (shares `pty.rs`); must NOT change 2.4's exported interface (freeze first) |
| 14 | 2.8 tail ∥ 2.9/2.11 tail | Not-worth-splitting | `diff.rs` vs `input_state`/`recorder` | marginal | 2.8 needs 2.7 done; window too small |
| **P2→P3 (cross-phase, leaf artifacts only)** | | | | | |
| 15 | 3.8 asciicast **parsing** started after 2.11 | Confirmed-with-caveat (medium) | `ui/src/replay.ts` parser only needs asciicast-v3 format (frozen at 2.11, downstream of 2.6) | ~0.5–1d | Only the PARSER may overlap; tile wiring stays in P3 |
| 16 | 3.1 transport-schema **draft** during P2 tail | Confirmed-with-caveat (LOW / optional) | `crates/protocol` pure struct authoring (+ ts-rs gen) | ~1–2d | Weakest lever — rework if 2.12 `term_*` signatures shift late; keep FROZEN step in P3 |
| **P3** | | | | | |
| 17 | 3.4a (grid + Playwright scaffold) ∥ 3.3; 3.4b serial | Confirmed-with-caveat | `ui/src/grid.tsx` + `ui/test/isolation.spec.ts` scaffold vs `ui/src/intervene.ts` | ~1–1.5d | Dangerous keystroke-routing stays serial in 3.4b |
| 18 | 3.5→3.6 ∥ 3.7 after 3.4 | Confirmed-with-caveat | `badges.tsx`/`attention.ts` vs `meta.tsx`; 3.6 deps 3.5 not 3.7 | ~1–1.5d | Both need a small mount edit in shared `grid.tsx` — build parallel, quick sequential merge |
| 19 | 3.8 parsing ∥ 3.3-3.7 (wiring serial) | Confirmed (as written) | `replay.ts` vs `intervene/grid/badges/attention/meta` | ~1–1.5d off tail | Tile built once at 3.2; replay mode added to SAME component afterward |
| **P4** | | | | | |
| 20 | 4.4/4.5/4.6 gate-watch anytime | Confirmed (not a lever) | No shared code; periodic external checks | ~0d | None — no coding |
| 21 | 4.1→4.2→4.3 sync chain | Rejected as parallel | Genuine producer→consumer chain | ~0d | Real dependency chain |
| **Rejected gate-jumps (reasoning preserved)** | | | | | |
| A | Start 1.1 corpus/taxonomy during P0 tail | Rejected | 1.1 Deps — (tempting "free") | — | Exactly the spend the P0 GO/NO-GO gate protects; a NO-GO could invalidate taxonomy assumptions |
| B | Start 2.1/2.2 spikes during 1.11 dogfood | Rejected | Both Deps —; 1.11 is calendar burn-in | — | §12 gates P2; 1.11's outcome IS a §12 criterion with escape valve issues→1.4 |
| C | Start real P2 architecture (2.3+) before §12 | Rejected | Committed daemon code | — | Stronger form of B — same §12 gate |
| D | Start 2.7/2.9/2.11 with-or-before 2.6 | Rejected | Deps list only 2.5 (naive scan says parallel) | — | 2.6 gates them in spirit (stress-test #1, R1) — a PTY re-tune would waste the work |
| E | Start P4 items when technically ready (P3 done) | Rejected | 4.1 "self-contained" is tempting | — | Each P4 item gated on EVIDENCE of real pain, not dependency-readiness |

**Total realistic wall-clock saving:** ~11–15 dev-days off the critical path (P0 ~0.5–1d, P1 ~4–5d, P2 ~5–6d, P3 ~2–3d, P4 ~0d), at ~2 concurrent sessions typical, occasionally 3. Already discounted for overlapping windows; it compresses the calendar, not the labor.
