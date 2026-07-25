---
title: "Phase 1 — Headless Shaping Core (MVP)"
type: roadmap-phase
phase: 1
tags: [roadmap, manifold, phase-1]
---

# Phase 1 — Headless Shaping Core (the true MVP)

**Goal:** a one-line install (`curl`/`irm` primary; `npx manifold init` on the npm channel) + `mfd init` turns on output shaping for every CC session; the full raw buffer is always recoverable; secrets and malicious escapes are handled; a locked benchmark proves real task-completion help. All pipe-based, no PTY.

**Risk rationale:** the enemy is silent regression — error-biased truncation can look good on average token metrics while dropping the one line the agent needed. So the corpus is frozen + checksummed and the injected-error / false-positive fixtures are written **before any shaping stage is coded**. Kill-switch/fail-open/uninstall are hardened to production and re-tested **before** dogfooding.

> [!warning] Hard gate to Phase 2
> Phase 1's §12 exit criteria gate Phase 2. No P2 work (including the 2.1/2.2 spikes) starts before §12 clears — and 1.11's dogfood outcome is itself a §12 criterion.

## Ordered tasks
- [ ] **1.1 — Corpus freeze + class taxonomy** (first — anti-p-hack guard). File: `bench/corpus/manifest.json`. Acc: 6 classes (`package-manager-install`, `container-build`, `test-runner-failure`, `vcs-log`, `compiler-build-verbose`, `generic-noisy-other`); **"noisy" numeric** = redundant-line-ratio ≥30% OR raw tokens ≥2000/invocation; corpus from dev shell history; commit `{file, sha256, class, source-command, captured-date}`; CI asserts checksums before any tuning. **Size S.** Deps: —.
- [ ] **1.2 — Injected-error-retention + detector false-positive fixtures** (test-first, committed red). Files: `bench/injected-errors/`, `bench/benign/`. Acc: known markers early/mid/late in real failing pytest/npm/docker/git → retained verbatim 100%; benign error-free verbose fixtures the detector must NOT flag; precision target ≥95%. **Size M.** Deps: 1.1.
- [ ] **1.3 — `mfd exec` + envelope v0 + secret redaction + ANSI-defang-as-security; 1.3b forward-compat paper-design** (same task, before locking). Files: `crates/mfd/src/exec/{child.rs, buffer_store.rs, redact.rs}`, `crates/protocol/src/envelope.rs`. Redaction = curated ~20–40 patterns (secrets-patterns-db/gitleaks-sourced) compiled into ONE `RegexSet` — never the full 1,600-pattern DB on the hot path. Acc: pipe spawn (`std::process`, no tokio); raw → `~/.manifold/buf/<id>` byte-identical checksum; envelope = **11 §6 fields + optional `redactions_applied`**; conformance test pins all 11 required + types; planted secret redacted on **both** buffer + envelope (opt-out `MANIFOLD_NO_REDACT=1`, default ON); malicious OSC-8/title-exfil neutralized (own fixture); **1.3b** sketch P2 `session_id`/`seq`/offsets against the field list, confirm no rename. **Size L.** Deps: — (parallel w/ 1.1).
- [ ] **1.4-pre — PTY-escape-fixture capture (shared pre-step).** After 1.3, before the 1.4 split: capture TTY-gated escapes (progress bars/spinners/CR-redraws) **via a real PTY** into the committed fixture location that 1.4a and 1.4b both read. Makes the stress-test #1 rider an explicit atomic step so the two stages never collide writing it. **Size S.**
- [ ] **1.4 — Shaping pipeline, staged risk order** (mechanical first, hardest last). Files: `crates/shape/src/stages/*.rs` (`vte` events for the cheap passes; `memchr` scanning; bounded `VecDeque`/ring windows for truncation).
  - [ ] **1.4a** ANSI/OSC strip (dual-purpose shaping+security, S; `vte` `Perform` — NOT bare `strip-ansi-escapes`, which leaves `\r`/cursor semantics unresolved) →
  - [ ] **1.4b** CR/progress collapse via **`avt`** (feed affected region → read back resolved visible text; never hand-reimplement cursor semantics) (M) →
  - [ ] **1.4c** dedup w/ recovery (500 identical → 1+count, M) →
  - [ ] **1.4d** monotonic-compression (increasing → first/last/step; non-monotonic asserted NOT compressed, M) →
  - [ ] **1.4e** error-biased truncation + detector (L, hardest LAST, gated on 1.2 green: 100% retention + ≥95% precision). 1.4a/1.4b fixtures MUST include TTY-gated escapes from 1.4-pre. Deps: 1.3 (1.4-pre); 1.4e also 1.2.
- [ ] **1.5 — Structured-form `--json`/`jc` as N per-tool profiles** (multiplier, not one task). Files: `crates/shape/src/structured/*.rs`. Acc: scope 5 canonical tools first (npm/docker/pytest/git + one more); each profiled tool's structured output smaller; unprofiled falls through 1.4. **Size M/tool.** Deps: the `ShapedResult` interface (see below), NOT 1.4's implementation.
- [ ] **1.6 — Pipeline orchestrator.** File: `crates/shape/src/lib.rs`. Acc: `shape(raw, opts) -> ShapedResult` composes 1.4a-e + 1.5 (profiled→1.5 / unprofiled→1.4 routing lives here); per-canonical correct `truncated` flag + under token/byte budget. **Size M.** Deps: 1.4, 1.5.
- [ ] **1.7 — Kill-switch + fail-open + uninstall production hardening** (MUST precede dogfooding). Files: `crates/mfd/src/{main.rs, hook/wrapper.rs}`. Acc: re-verify `MANIFOLD_DISABLE=1` vs the real pipeline; force real failures (disk-full buffer, pathological redaction regex, malformed envelope) → all unmodified passthrough; add `mfd uninstall` (reversible). **Size S.** Deps: 1.6.
- [ ] **1.8 — Production installer + distribution.** Files: `crates/mfd/src/init.rs`, `dist/` (cargo-dist config), `npm/` (wrapper package). Acc: cargo-dist emits the one-line `curl`/`irm` installers + npm wrapper (optionalDependencies **plus** postinstall fallback — belt-and-suspenders vs npm bug #4828) from ONE config; `mfd init` OS-detect, idempotent `settings.json` merge registering hooks in **exec form** with matcher+`if`, `mfd` on PATH, ships 1.7 uninstall; setup <5 min on macOS/Linux/Windows-PowerShell (3 timed each); uninstall reverts `settings.json` diff-clean; Windows code-signing (Azure Trusted Signing) wired into the release pipeline — MAY be deferred to first public release, but the decision is logged, since unsigned binaries also cost per-spawn Defender latency. **Size M–L.** Deps: 1.7.
- [ ] **1.9 — Benchmark harness + paired task-success** — split into **1.9a / 1.9b**. Files: `bench/harness/`, `bench/tasks/`.
  - [ ] **1.9a task curation** (pure authoring, zero shaping-code dep): pin 5–8 real coding tasks each `{repo@commit, fixed prompt, automatable verification script}` — NOT output samples. Deps: — (start at P1 kickoff). Size ~S–M.
  - [ ] **1.9b harness wiring:** shaped-vs-raw gate pass-rate; per-class median (no vanity aggregate); error-retention 100%; detector precision vs 1.2; driven non-interactive (`claude -p … --permission-mode acceptEdits` or Agent SDK); **oracle = verification exit code only, no LLM judge**; N=5 trials/task/condition; gate shaped pass-rate ≥ raw pass-rate, no regression. Size L (minus 1.9a). Deps: 1.6, 1.1 (NOT 1.7).
- [ ] **1.10 — Cross-version recurring job (ongoing).** File: `bench/verify-cc-versions/`. Acc: reuse P0 wrinkle runner (small Tier-B set, live-LLM cost budgeted) vs ≥2 pinned CC binaries cached locally (no hosted CI, dev's own local cred); a `verify-cc-versions` runner script, manual trigger on every CC bump + monthly; 100% fidelity on both versions. **Size S recurring.** Deps: 1.6.
- [ ] **1.11 — Dogfood LAST (burn-in).** Acc: daily CC 1–2 weeks; bar ≥1 messy real command/class organically; no session-breaking (kill-switch usable); issues → 1.4; W5 background-vs-detached revisited only if dogfood surfaces real pain (known-thin, not silently solved). **Size M.** Deps: 1.7, 1.9.

**Cut from MVP:** daemon, VT grid, input-state, diff-since-mark, events, Codex, UI, asciicast.

## Parallelization (~4–5d saved — the biggest phase; hold to ~2–3 concurrent tracks)
> [!tip] Wave 1 (kickoff)
> - **TRACK CORE:** 1.3 (`crates/mfd/src/exec/` + `crates/protocol/`).
> - **TRACK FIXTURE:** 1.1 → 1.2 (`bench/corpus`, `injected-errors`, `benign`) — disjoint from CORE; 1.4a-d Deps only 1.3 (not 1.2), so this track runs its full runway in parallel and converges only at 1.4e (gated on 1.2 green).
> - **1.9a** task curation slots into the FIXTURE track — pure authoring, ~0.5–1d free.

> [!tip] Wave 2 (after 1.3 + `ShapedResult` stub frozen + 1.4-pre captured)
> - **TRACK CORE:** 1.4a-d as a **2-way split** — TRACK A: 1.4a + 1.4b (kept together so the shared PTY-escape fixture stays in one session); TRACK B: 1.4c + 1.4d. (4-way saves ~1–1.5d more but 4 diffs exceed solo review budget — **2-way is the committed default**.) 1.4e EXCLUDED (gated on 1.2, hardest, last).
> - **TRACK STRUCTURED:** 1.5 concurrent with the 1.4 track (interface-only dependency). Do all 5 tools sequentially in this one session — don't fan out 5 sub-tracks on top of the 1.4 split.
> - Convergence: 1.4e → 1.6 orchestrator (needs 1.4 + 1.5).

> [!tip] Wave 3 (after 1.6)
> - **TRACK CLI:** 1.7 → 1.8 (`crates/mfd/`, `dist/`, `npm/`) ∥ **TRACK BENCH:** 1.9b → 1.10 (`bench/`). Disjoint files. **Caveat:** never let 1.9b invoke the 1.8 installer for convenience — keep it on its own direct hook-wiring or the dependency silently returns. 1.10 folds into this track (not its own session).
> - Then 1.11 dogfood (needs 1.7 AND 1.9). No P2 work starts during the burn-in.

**1.5 gating ruling (interface-only):** 1.5 is gated on the `ShapedResult` type, not 1.4's implementation. `structured/` is a different directory (no file conflict); "unprofiled falls through 1.4" makes 1.5 an alternate path; routing composes at 1.6 (hence 1.6 Deps 1.4,1.5). Freeze the `ShapedResult` (+ per-tool structured-output) struct stub before fan-out; if a profiled `--json` stream carries ANSI, 1.5 reuses 1.4a, so schedule 1.4a's ANSI-strip as an early shared primitive.

## Rollback
`MANIFOLD_DISABLE=1` (graduated from P0, re-verified vs the real pipeline at 1.7) bypasses all hooks verbatim; fail-open tested vs real failures; `mfd uninstall` clean-reversible; full raw buffer recoverable regardless of shaping bugs (data net ≠ control net, both required). Systemic issue → kill-switch first (immediate), uninstall second (permanent).

## Done / runnable (§12 exit criteria — hard gate to P2)
1. One-line installer (or `npx manifold init` on the npm channel) + `mfd init` <5 min on 3 OS (Windows = native PowerShell, no Git Bash).
2. P0 gate re-verified on ≥2 CC versions, 0 failures.
3. >80% median reduction on noisy classes, zero task-success regression, 100% error retention, detector precision in target.
4. Full-buffer fetch checksum-identical.
5. Dogfooded 1–2 wk, no session-breaking.

Plus: envelope conformance test green; kill-switch/fail-open/uninstall verified; redaction + ANSI-defang fixtures pass.
