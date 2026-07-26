# P0 Gate Memo — GO/NO-GO (task 0.8)

Date: 2026-07-25. Machine: Windows 11 dev laptop (corporate endpoint protection active).
Claude Code version under test: **2.1.220**. All evidence local; repo has no remotes.

## Verdict

**NO-GO for L1 steering as architected (PreToolUse command rewriting). GO for the
roadmap's prescribed NO-GO path: re-architect around L2-only (PostToolUse shaping) +
MCP-native** — which this spike has *already live-verified as viable* (see axis notes
and §Graduates). This is the spike doing its job: three of the four hard axes fail on
evidence, and two of the failures are properties of Claude Code 2.1.220 itself that no
amount of Manifold engineering can fix from inside a PreToolUse hook.

Per the roadmap, this is a hard stop on L1 — no iterating in place. Phase 1 must be
re-scoped around L2 + MCP before any P1 task starts. **That re-scoping is an owner
decision, not something this memo enacts.**

## The four hard axes

### (a) Fidelity — FAIL (hard, W7)

- W1/W2/W4 static contract: **15/15 Tier-A fixtures + 39 adversarial probes, 0 failures**
  (`cargo test -p mfd --test wrinkles`). The deny-by-default hand-rolled classifier
  (0.3 decision) held up; one live fidelity defect (Windows PATHEXT — bare `npm`
  unresolvable under CreateProcess) was caught live and fixed with a regression test.
- **W7 FAILS, in a stronger form than specified.** CC 2.1.220 evaluates Bash
  permission rules against the **post-hook (rewritten) command**. Controlled A/B
  (deny rule `Bash(hostname:*)`): with the kill-switch on, `hostname` is DENIED;
  with L1 active, the rewrite to `mfd exec -- hostname` **bypasses the deny rule and
  runs** (`permission_denials: []`, output produced, exec-log confirms). Adding
  `Bash(*mfd.exe*)` to deny catches the rewritten string, proving permissions are
  re-matched against the rewrite. Consequence: every existing user allow/deny rule
  silently stops applying under L1 — a live permission-deny bypass, not a cosmetic
  prompt issue. Axis (a) is hard-binary; **this alone decides the gate.**
  - Honest limit: observed via `permission_denials[].tool_input.command` in headless
    sessions (the permission system's own record). The rendered interactive prompt UI
    was not observed (needs a human at an interactive session); it cannot change the
    rule-matching finding.
- **Premise finding:** CC 2.1.220's Bash tool does **not** maintain a persistent shell
  across tool calls (cwd and exports do not survive, verified with kill-switch control
  arms). The W1/W2 Tier-B oracles have invalid premises on this CC version. The
  builtin denylist stays (costless insurance, and CC versions/platforms may differ),
  but the "persistent shell corruption" risk the classifier was hardened against is
  largely moot here.

### (b) Net token — FAIL as measured (PROVISIONAL backend)

Pinned-tokenizer counts over the 5 canonical fixtures, shaped = the real `mfd shape`
path (P0 mechanical head/tail backstop, thresholds >200 lines / >16 KiB):

| command | raw tokens | shaped tokens | reduced |
|---|---|---|---|
| npm-install | 131 | 131 | NO |
| pytest-verbose | 796 | 796 | NO |
| docker-build | 11,487 | 5,791 (−50%) | YES |
| git-log-stat | 3,188 | 1,797 (−44%) | YES |
| tsc-build-verbose | 1,144 | 1,144 | NO |

- Backend: local pinned `@anthropic-ai/tokenizer` (no `ANTHROPIC_API_KEY` on this
  machine). PROVISIONAL for absolute values; the pass/fail pattern is threshold-driven
  and would not change under the API tokenizer.
- **Why, honestly:** in pipe mode — which is exactly what CC's Bash tool sees — npm,
  pytest (small suites) and tsc suppress or simply don't produce the TTY progress
  noise the canonical-command selection assumed. 3 of 5 fixtures are under 5 KB raw.
  The thresholds were **not** tuned down to force a pass: truncating a 50-line pytest
  output risks dropping the one failing-test line the agent needed — the exact silent
  regression P1's corpus-freeze discipline exists to prevent.
- Real signal: mechanical shaping pays only on genuinely large outputs; the
  interesting token wins live in the P1 pipeline (dedup, progress-collapse,
  error-biased truncation) and in PTY-mode capture (P2), where the TTY-gated noise
  actually exists.

### (c) Overhead — FAIL for fast commands

hyperfine, n=50, warm, this machine (all mean; medians within noise):

| component | cost |
|---|---|
| process-spawn floor (`cmd /c exit`) | ~39 ms |
| `mfd hook pre` direct, 30 KB payload | **34 ms** (min 26) |
| bash wrapper floor (`bash -c 'exit 0'`) | ~79 ms |
| **hook as CC actually runs it** (`bash -c 'mfd hook pre < 30k'`) | **139 ms** (min 119) |
| `mfd exec` wrap delta on a rewrite | ~25 ms |

Per Bash command: 2 hooks × ~139 ms + ~25 ms ≈ **~300 ms**, vs gate
`≤ max(200 ms, 10 % of raw median)`: passes for npm-install (~5 s) and docker-build,
**fails for git-log / pytest / tsc-class commands**.

- Root cause is a 0.1 live finding: **CC 2.1.220 has no true exec-form hooks** — the
  `args` field is honored but the hook is still wrapped in `/usr/bin/bash -c`
  (probe: `$0` = `/usr/bin/bash`; backslash paths die in bash). The spec v1.1
  assumption that exec-form registration avoids the shell spawn is FALSE on this CC
  version, and the bash spawn (~79–105 ms on this machine) dominates — Manifold's own
  contribution (34 ms direct, of which ~30 ms is the unavoidable Windows spawn floor)
  is already near-optimal. There is no `if`-predicate schema field to skip the spawn.
- Mitigations that could reopen this axis later: Defender verdict caching / repo
  exclusion / signed binary (early-findings items), a future CC exec-form or
  in-process hook mechanism, or hooks firing only where shaping pays (matcher is
  tool-level only today).

### (d) No broken runs — NOT RUN IN FULL (superseded), partial evidence clean

The full protocol (n=5 scratch-CC sessions × 5 commands, manual exit-code oracle) was
not executed: axis (a)'s hard failure already decides the gate, and 25 live sessions
cannot change a hard-binary axis. Partial live evidence, all clean — no crashes,
hangs, or corrupted sessions in any live run: leaf rewrite correct (`git log`,
`npm --version` via PATHEXT), cd-compound and piped commands byte-identical
passthrough, W2-b2 env scoping correct, kill-switch and fail-open verified live, 0.5's
`updatedToolOutput` marker round-trip intact. If L1 is ever revived, run (d) in full.

### (e) Rust feasibility (soft memo axis) — POSITIVE, no overruns

No language-friction overrun occurred anywhere in P0; the 0.3 wildcard closed with a
*zero-dependency* solution (hand-rolled tokenizer, +8 KB, 15/15 + 25/25 on the spike
scoreboard). Rust is empirically validated for this workload: 34 ms direct hook with a
30 KB payload against a ~30 ms machine spawn floor — a Node hook would add ~50–120 ms
V8 init per spawn on top of the same floor and could not have met even the direct-path
budget. Binary: 266,752 B with classifier + backstop. Keep Rust.

## What graduates (per roadmap: 0.1/0.5 graduate; 0.4 archived)

- **0.1 scaffold** — kill-switch, fail-open, hook plumbing, live-verified registration
  patterns (forward slashes; no exec form). Graduates unchanged.
- **0.5 L2 backstop + `shape` crate** — `updatedToolOutput` **verified working live on
  2.1.220** (marker round-trip through a real session), fail-open on all malformed
  inputs, real PostToolUse schema captured as a fixture
  (`tool_response = {stdout, stderr, interrupted, isImage, noOutputExpected}`).
  **This is the load-bearing artifact for the L2-only re-architecture.**
- **Fixtures & bench infra** — wrinkle suite (18 cases), 5 canonical fixtures +
  manifest, token-measure runner (dual backend), spawn-bench harness. All reusable.
- **0.3/0.4 classifier** — archived in-tree with its 58-test suite. Not deleted: the
  tokenizer is the best artifact of the phase and would serve any future L1 revival
  (e.g. if CC ever matches permissions pre-hook or adds exec-form hooks); but it ships
  nowhere in the L2-only architecture.

## Corrections the re-architecture must carry into any new P1 roadmap

1. L2 shaping via `updatedToolOutput` + an MCP server for recoverable full buffers —
   both mechanisms now have live evidence on 2.1.220.
2. Overhead budget must price the bash wrapper (~139 ms/hook on this machine); a
   PostToolUse-only registration halves the hook count for unshaped commands is false —
   PostToolUse still fires per command; consider matcher/threshold strategies and
   re-measure with a signed binary + Defender exclusion.
3. The token thesis must be re-validated against pipe-mode reality: the big wins are
   large-output commands and the P1 pipeline stages, not blanket truncation.
4. Track CC version behavior explicitly (persistent-shell absence, permission-rebind,
   hook wrapping are all 2.1.220 observations — the 1.10 cross-version job exists for
   exactly this).
