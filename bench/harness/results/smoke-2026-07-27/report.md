# Manifold 1.9b — shaped vs raw benchmark report

- run: `./results/smoke-2026-07-27`
- **Claude Code version under test: 2.1.220 (Claude Code)** (recorded on every row below)
- trials collected: 1
- token backend: @anthropic-ai/tokenizer local (pinned 0.0.4) — PROVISIONAL, rerun with ANTHROPIC_API_KEY for the gate

> [!important] What the shaped arm was actually measuring
> Binaries built from leg/p1-bench (base 0f48bb0): task 1.6 has NOT landed, so `mfd shape` is the P0 content-blind head/tail backstop. Every shaped-arm number below measures the BACKSTOP, not the 1.6 pipeline.

## 1. Gate — task success (oracle: verification exit code only, no LLM judge)

| task | shaped pass | raw pass | shaped rate | raw rate | cc version |
|---|---|---|---|---|---|
| task3-compile-error | 1/1 | 0/0 | 100.0% | — | 2.1.220 (Claude Code) |
| **overall** | 1/1 | 0/0 | **100.0%** | **—** | 2.1.220 (Claude Code) |

**GATE (shaped pass-rate ≥ raw pass-rate): UNEVALUATED (both arms required)**

## 2. Per-class median token reduction (shaped arm, per command)

Measured within the shaped arm, one command at a time: `meta.json`'s `bytes_raw`/`bytes_shaped` and the stored `raw.out` describe the *same* `tool_use_id`, so this pairing is exact. Cross-arm pairing is impossible — the two arms take different trajectories.

**No blended cross-class figure is reported, by design.** Three of five canonical commands have almost nothing to remove in pipe mode (task 0.6), so an average across classes is dominated by which classes happened to appear and hides the thing the phase gate needs to see.

| class | commands | of which shaped | median token reduction | median byte reduction | median raw bytes | cc version |
|---|---|---|---|---|---|---|
| compiler-build-verbose | 2 | 0 | 0.0% | 0.0% | 709 | 2.1.220 (Claude Code) |

Denominator note: the store only sees commands the `if` allowlist matched, so this table's "commands" column is not a census of the session's Bash calls (l2-payload-contract §7c).

## 3. NET token effect, including MCP recovery calls

Every tool_result the model received, plus every recovery request AND response. A shaped run that triggers recovery traffic can be a net loss; that is what this table is for.

| task | shaped net tokens | raw net tokens | delta (+ = saving) | recovery calls (shaped) | recovery tokens (shaped) | net loss? | cc version |
|---|---|---|---|---|---|---|---|
| task3-compile-error | 482 | — | — | 0 | 0 | — | 2.1.220 (Claude Code) |

Byte equivalents (exact, backend-independent): task3-compile-error 1418 vs —

## 4. Latency cost, carried from task 1.0-oh (not re-measured here)

| arm | mean ms | median ms | source |
|---|---|---|---|
| as-is (unsigned dev build, no Defender exclusion), n=50, warmup 5 | 170.5 | 168.1 | bench/overhead/postonly-baseline.md |

One `mfd hook post` spawn per matched Bash command. v2 dropped the PreToolUse hook, so this IS the whole per-command budget. Unmatched commands cost ~0 (CC's matcher decides before mfd is spawned), which is why the `if` allowlist is load-bearing for latency and not just for noise.

The go/no-go decision must read this table and §2/§3 together: a token win is bought at ~170.5 ms per matched Bash command.

## 5. Error retention and the detector figure, carried from bench/injected-errors

| figure | value | status |
|---|---|---|
| injected-error retention | 7/9 | **RED** |
| detector, benign fixtures not flagged | 25% | see label below |
| harness exit code | 1 | RED |

> [!important] What that detector number is, precisely
> It is **fixture-level specificity**: the fraction of the benign fixture set that the detector did NOT flag, over a denominator of **4 fixtures**. It is not precision (no true/false-positive counts over flagged items), and **recall is UNMEASURED** — nothing here establishes that the detector finds the errors it should. Do not restate it as "precision 100%".

Retention is scoped to error content inside SUCCESSFUL output. Probe P7 established that Manifold structurally cannot drop a line from a failing command (`updatedToolOutput` is ignored on `PostToolUseFailure`), so truncation only ever touches zero-exit output.

## Appendix — per-trial rows

| trial | task | condition | passed | verify exit | claude ms | verify ms | bash calls | recovery calls | cc version |
|---|---|---|---|---|---|---|---|---|---|
| task3-compile-error__shaped__t1 | task3-compile-error | shaped | PASS | 0 | 32444 | 249 | 2 | 0 | 2.1.220 (Claude Code) |

