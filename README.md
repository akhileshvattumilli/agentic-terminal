# Agent-Forward Terminal (codename "Manifold") — Project Package

**State: PHASE 0 COMPLETE (2026-07-25) — gate verdict: NO-GO on L1 command rewriting, GO on the L2-only + MCP re-architecture. Next action: owner ratifies the verdict, then re-scope Phase 1 before any P1 work starts.**
Read **`docs/p0-gate.md`** first — it is the authoritative current state: axis-by-axis evidence, what graduates (0.1 scaffold, 0.5 L2 backstop, fixtures/bench), what's archived (the L1 classifier + its 58-test suite), and the corrections any new P1 roadmap must carry. The repo is **local-only by owner mandate: no remotes, never push.** All P0 work is committed (`630d335..`, 36/36 workspace tests green, `cargo test --workspace`).

Packaged 2026-07-22; updated 2026-07-24 (Rust core re-decision, spec v1.1); updated 2026-07-25 (P0 executed + gate memo). (Canonical planning masters also live in the Obsidian vault under `Projects/Agentic Terminal/`; the vault does NOT yet reflect the P0 outcome — this repo is ahead.)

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
   - `architecture-options.md` — build-vs-fork-vs-middleware scoring (D 30 > C 25 > B 23 > A 16); library picks superseded by the Rust re-decision (banner inside)
   - `stack-efficiency-rust.md` — **(v1.1)** the 3-leg evidence base for the Rust re-decision: hook cold-start latency, crate ecosystem (portable-pty / wezterm-term / avt / rmcp), distribution (cargo-dist + npm), Windows signing
6. `docs/review-contrarian.md` — the adversarial review (RETHINK → re-sequenced) + resolution note.

## Load-bearing facts — REVISED BY P0 LIVE EVIDENCE (CC 2.1.220/Windows, 2026-07-25)

Several pre-P0 "verified" facts were falsified live. The corrected list (evidence in `docs/p0-gate.md` + `bench/overhead/early-findings.md`):

- **`updatedInput` rewriting works — but is UNSAFE:** CC 2.1.220 re-matches Bash permission allow/deny rules against the POST-hook (rewritten) command. An L1 rewrite of a denied command bypassed the deny rule and ran (controlled A/B). This — not the prompt display — is what killed L1. ~~"the permission prompt shows the ORIGINAL command"~~ FALSE in substance.
- **`updatedToolOutput` (L2) works and is PROVEN live** — marker round-trip through a real session. `tool_response` is an object `{stdout, stderr, interrupted, isImage, noOutputExpected}`; the hook must return the whole object with only the changed fields replaced. This is the load-bearing mechanism for the re-architecture.
- ~~"CC's Bash tool = one persistent shell"~~ **FALSE on 2.1.220:** cwd and exports do NOT survive across tool calls (verified with kill-switch control arms). The selective-wrapping classifier was built and works (archived), but the state-corruption risk it guards is largely moot on this version.
- ~~"Hooks MUST be registered in exec form (`args`)"~~ **NO true exec form exists on 2.1.220:** `args` is honored but every hook is still wrapped in `/usr/bin/bash -c` (~139 ms/hook on the dev machine; ~300 ms per command with 2 hooks). Hook command paths MUST use forward slashes on Windows or they silently never fire. There is no `if`-predicate schema field.
- **Progress bars are TTY-gated — CONFIRMED and stronger than assumed:** in pipe mode `npm install` emits 546 bytes; only docker-build and git-log were big enough for mechanical shaping to pay (−50% / −44%). The P1 token thesis must be re-validated against pipe-mode reality.
- **Rust core: VALIDATED (axis e).** 34 ms direct hook with a 30 KB payload against a ~30 ms machine spawn floor; zero-dep hand-rolled classifier (see `crates/mfd/spikes/parser-eval.md` — all four parser crates rejected). Keep Rust; do not reopen.
- **Windows gotcha:** bare `npm`/`npx`/`tsc` don't resolve under CreateProcess (PATHEXT) — `mfd exec` retries with extensions.
- **Phase gates are hard:** §0.8 returned NO-GO for L1 → per the roadmap this is a hard stop, no iterating in place. Nothing from Phase 1 starts until P1 is re-scoped around L2-only + MCP and the owner signs off.

## Installing

Manifold ships **two** binaries and needs both. `mfd` is the PostToolUse hook, spawned per Bash
call; `mfd-mcp` is the MCP server that gives back what shaping elided. An install with only the
first shapes output down and cannot recover any of it.

```bash
mfd init        # registers the hooks (user scope), and prints the one `claude mcp add` line
mfd uninstall   # removes them again; never touches your stored output
```

`mfd init` is idempotent — run it as often as you like. It writes to `~/.claude/settings.json` (or
`$CLAUDE_CONFIG_DIR/settings.json`) and to nothing else.

Distribution channels and the release process are in [`dist/README.md`](dist/README.md). The
cargo-dist config there has **not yet been executed**; `dist plan` is the outstanding check.

### Before you install a hook layer: what hooks can do

> [!WARNING]
> **A project-local `.claude/settings.json` executes its hooks without waiting for the trust
> dialog.** Live-verified on Claude Code 2.1.220, across every probe in `docs/l2-payload-contract.md`:
> opening an untrusted workspace causes Claude Code to ignore that file's `permissions.allow` — and
> to run its hooks anyway. The permission half of the file is gated on trust; the code-execution
> half is not.
>
> So cloning a repository and opening it is enough for a hook it ships to run on your machine. This
> is a property of the platform, not of Manifold, and it is true whether or not Manifold is
> installed — but you deserve to hear it from the project asking you to install a hook layer.
>
> **What Manifold does about it:** `mfd init` registers at **user scope only**. It never writes a
> project-local settings file and never adds a `.mcp.json` to a repository you are working in —
> both because Manifold should not add another such file to the world, and because a terminal
> *layer* has no business editing the projects it observes or showing up in your diffs.
> `init_never_writes_project_local_config` asserts it.
>
> **What you should do about it:** treat `.claude/settings.json` in a cloned repository the way you
> would treat a `Makefile` you are about to run — read it before you open the project.

## Local data: what Manifold keeps on your machine

Manifold's PostToolUse hook writes the **raw, unredacted** output of every Bash command it sees to
`~/.manifold/buf/<tool_use_id>/` before it shapes anything. That store is what makes shaping safe:
nothing is removed from the model's view that has not first been made recoverable. It is worth
stating plainly rather than burying:

- **The store is raw on purpose.** Redaction is applied on the way *out* — to the replacement the
  model reads, and to every MCP recovery response — never on the way in. A store that were both
  byte-identical to its source and redacted cannot exist, and a lossy forensic record is not a
  forensic record. The one guarantee redaction makes is precise: Manifold never re-introduces a
  secret through a path of its own making.
- **This is not a new exposure class.** Claude Code already persists full, unredacted tool output
  to disk in the same trust domain: every hook payload carries a `transcript_path`, and above
  ~30 KB CC writes the complete output to its own `tool-results/` file. Manifold is duplicating an
  existing local record, not creating the first one. That is a reason to be unsurprised, not a
  reason to be careless — so it is disclosed here rather than implied.
- **Bounds.** 8 MiB per buffer, tail-truncated with a marker when exceeded. The store as a whole is
  bounded too (task 1.7): oldest-first eviction above 500 buffers or 512 MiB, behind a floor of the
  100 most recent, and **never evicting a buffer written during the session doing the pruning** —
  a pointer header the model has been handed must not stop resolving while it is still on screen.
  Tune with `MANIFOLD_MAX_BUFFERS`, `MANIFOLD_KEEP_RECENT`, `MANIFOLD_MAX_STORE_BYTES`. On Unix the
  store is created `0700`; on Windows the default `%USERPROFILE%` ACLs already restrict it to your
  account.
- **Controls.** `MANIFOLD_DISABLE=1` turns the hook into a no-op and writes no buffer at all.
  `MANIFOLD_NO_REDACT=1` disables redaction of the model-facing text. `MANIFOLD_HOME` relocates
  the store.
- **Uninstall does not delete it.** Removing your local record is not a decision an uninstaller
  gets to make silently; `mfd uninstall` prints the path and the command to remove it.

## Next action

1. **Owner ratifies the P0 gate verdict** (`docs/p0-gate.md`): NO-GO on L1 PreToolUse command rewriting; GO on the L2-only (PostToolUse shaping) + MCP-native re-architecture. This is an owner decision — the memo presents evidence, it does not enact the re-scope.
2. **Re-scope Phase 1**: `docs/roadmap/phase-1-headless-shaping-core.md` assumes L1 exists and is now partially invalid. Rewrite it around L2 + MCP, carrying the four corrections in `docs/p0-gate.md` §Corrections (bash-wrapper overhead pricing, pipe-mode token re-validation, CC-version behavior tracking, `updatedToolOutput` as the shaping vehicle with an MCP server for full-buffer recovery).
3. Then execute the revised Phase 1.

Open loose ends: no `ANTHROPIC_API_KEY` on the dev machine (token numbers are from the pinned local tokenizer, flagged PROVISIONAL — `bench/canonical/measure/measure-tokens.mjs` auto-upgrades to the real `count_tokens` API when a key is set); the literal interactive permission-prompt UI was never observed (headless `permission_denials` evidence only — needs a human at an interactive session if it ever matters).

## Kickoff prompt for a fresh agent session

> Read README.md, then docs/p0-gate.md (authoritative current state), then docs/spec.md and docs/roadmap/_roadmap.md. Phase 0 is COMPLETE with a NO-GO on L1 command rewriting and a GO on the L2-only + MCP re-architecture; do not re-litigate settled decisions (spec Appendix A, the 2026-07-24 Rust re-decision, or the P0 gate evidence). The repo is local-only: never push, never add remotes. If the owner has ratified the gate verdict, the next task is re-scoping docs/roadmap/phase-1-headless-shaping-core.md around L2-only + MCP per docs/p0-gate.md §Corrections; produce the revised P1 roadmap for owner review before writing any Phase 1 code. Build/test: `export PATH="$HOME/.cargo/bin:$PATH"; cargo test --workspace` (36 tests, all green as of 2026-07-25).

## Provenance

Produced 2026-07-22 by a /gocrazy run: 5 parallel research legs (web-sourced, citation-backed) → synthesized spec → adversarial contrarian review (all 11 objections ruled on; see Appendix A) → independent verification of the hook capabilities → multi-agent roadmap pipeline (4 drafts → 4 critiques → 2 syntheses → Opus stress-test merge → parallelization pass).
Updated 2026-07-24: owner directive re-opened the stack decision (efficiency > shipping fluency) → 3 new parallel research legs (Rust core ecosystem, hook latency + distribution, MCP/text-processing) → spec v1.1 §10 re-decided to Rust; roadmap re-mapped to a cargo workspace; risks R11/R12 added. Personal project — not GSS work; keep off shared company stores.
