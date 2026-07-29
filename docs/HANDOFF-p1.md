> [!important] START AT `docs/RESUME-2026-07-29.md` — it supersedes this file for state
> Tip is `p1-l2-mcp` @ `9cead09`; Leg C (`leg/p1-shipping-liveness` @ `a62ea39`) is **fully reviewed,
> APPROVED, and awaiting merge** — that is step 1. §12 criterion 3 is **FAIL**. This file remains
> authoritative for the **frozen-interface list (§6)** and the **platform facts (§5)**; its status
> table and "next action" are stale.

# Phase 1 — Session Handoff

**Read this file first. It is short on purpose.** It carries current state, the next action, and
pointers. Everything else is in a companion doc you load only when you need it.

> [!danger] Repo is LOCAL-ONLY by owner mandate
> No git remotes exist. **Never push, never add a remote, never publish.** Committing to local
> branches is expected and correct.

> [!important] SUPERSEDED IN PART — read `docs/RESUME-2026-07-28.md` FIRST
> A 2026-07-28 session answered all four Step-1 decisions, merged two legs, and found **three**
> gate-blocking defects. §12 criterion 3 has moved from NO EVIDENCE to **FAIL** — contradicted by
> measurement, not merely unproven. The tip is now `p1-l2-mcp` @ **`7de3582`**, not `db2a6ee`, and
> the workspace suite is **332 / 0 / 1**, not 322. **No leg is open; no worktree but master and
> integration remains.** Rulings and gaps 14–21d live in `docs/p1-step1-rulings.md`; the resume
> checklist is `docs/RESUME-2026-07-28.md`. **Next action is the gap-21 fix, which must land before
> task 1.9b runs at scale.** **$0 of paid quota has been spent.**

Last updated: 2026-07-27, after tasks 1.7 + 1.8 merged (merge `db2a6ee`). **All build tasks are
done.** What remains is owner work: the decisions in `docs/p1-open-decisions.md` and the 1.11
dogfood burn-in.

---

## 1. Where things stand

| | |
|---|---|
| Integration worktree | `~/agentic-terminal-p1`, branch **`p1-l2-mcp`** @ **`db2a6ee`** |
| Main worktree | `~/agentic-terminal`, branch `master` @ `b2c9077` (roadmap + docs only) |
| Tree state | clean, no remotes |
| `cargo test --workspace` | **322 passed / 0 failed** |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `bench/harness/selftest.mjs` | 49/49 |
| `bench/verify-cc-versions/selftest.mjs` | 76/76 |
| `bench/injected-errors/harness.mjs` | Generic **9/9 GREEN**; shipping-path **NO EVIDENCE (0/9)**; benign 0/407 |

Build env: `export PATH="$HOME/.cargo/bin:$PATH"` — cargo 1.97.1, node v24.16.0. Claude Code under
test: **2.1.220**. No `jq` on this machine; use `node -e` for JSON. codegraph is not indexed for this
repo — use Grep/Read.

**Before running the injected-errors harness**, build the binary it drives:
`cargo build --release -p mfd`. A missing binary is a hard error, not a red result.

---

## 2. Task status — this table is authoritative

`docs/roadmap/phase-1-headless-shaping-core.md` is authoritative for task **definitions** and
acceptance criteria. Its `- [ ]` checkboxes are **NOT maintained** — use this table for status.

| Task | What | Status |
|---|---|---|
| 1.0 | Live-probe spike (P1–P7, P4c) | ✅ merged |
| 1.0-oh | Overhead harness + baseline | ✅ merged |
| 1.1 | Corpus freeze, 6 classes | ✅ merged |
| 1.2 | Injected-error fixtures + RED harness | ✅ merged |
| 1.3 | Buffer store + envelope v0 + read-time redaction | ✅ merged |
| 1.3f | Interface + manifest freeze | ✅ merged |
| 1.3-mcp | MCP recovery server (4 read-only tools) | ✅ merged |
| 1.4-pre | PTY-escape fixture capture | ✅ merged |
| 1.4a–d | ANSI strip, progress collapse, dedup, monotonic | ✅ merged |
| 1.4e | Error-biased truncation + detector | ✅ merged |
| 1.5 | Read-only tool-class profile selection | ✅ merged |
| 1.6 | Pipeline orchestrator | ✅ merged |
| 1.9a | Benchmark task curation | ✅ merged |
| 1.9b | Benchmark harness (built, **not run at scale**) | ✅ merged |
| 1.10 | Cross-version job (built, 1 of 9 scenarios run) | ✅ merged |
| 1.7 | Kill-switch + fail-open + uninstall hardening | ✅ merged (`db2a6ee`) |
| 1.8 | Production installer + distribution | ✅ merged — **with disclosed gaps**: cargo-dist config unvalidated, npm wrapper partly unrun, macOS/Linux timings unrun, signing config-only (see `p1-open-decisions.md` item 12) |
| 1.11 | Dogfood burn-in | ⏳ **owner only** — 1–2 weeks wall-clock |

All ten leg worktrees (nine Wave legs + `leg/p1-cli`) are merged and their worktrees removed.
The CLI track went through three review rounds (HIGH: uninstall deleted a user settings file it did
not create; MEDIUM: grep-only checksum test — making it executable found a real GNU-tar drive-colon
Windows bug; MEDIUM residual: empty-Bash-group adoption). Final delta review: APPROVE, zero findings.

---

## 3. The next action

**Owner work only.** Full step-by-step plan with recommendations: **`docs/NEXT-STEPS.md`**.

1. Decide the items in `docs/p1-open-decisions.md` — 1–3 block any §12 claim; 11 (detect-and-print
   MCP registration/deregistration) needs explicit ratification; 13 adds a 1.10 watch-list entry.
2. Run **1.11 dogfood** (1–2 weeks of real sessions, measurement duties per the roadmap task).
   During it, spend one minute confirming hooks fire on a config carrying the duplicate-Bash-group
   shape (open-decisions item 13).
3. Whoever picks up next: the 1.10 watch list in the roadmap should gain item 13's duplicate-matcher
   entry when it is next edited (the roadmap file is owned by the main worktree's docs).

No P2 work starts before §12 clears — and 1.11's outcome is itself a §12 criterion.

---

## 4. Companion docs — load only what you need

| Doc | Load when |
|---|---|
| `docs/agent-workflow.md` | Before dispatching any subagent. The worktree + review + bite-check discipline, and why each rule exists. **Read this once per session.** |
| `docs/briefs/1.7-1.8-cli-track.md` | Historical — the CLI track is merged. Keep as the template for future briefs. |
| `docs/p1-open-decisions.md` | When the owner is ready to decide, or when writing the §12 gate memo. Ten open items, three of which block a §12 claim. |
| `docs/roadmap/phase-1-headless-shaping-core.md` | For a task's acceptance criteria. Large (680 lines) — Grep it, don't read it whole. |
| `docs/l2-payload-contract.md` | For platform behavior on CC 2.1.220. **Do not re-derive or re-litigate these findings.** Grep for the probe id (P1–P7, P4c). |
| `docs/spec.md`, `docs/p0-gate.md`, `docs/review-contrarian.md` | Background only. Not needed to continue. |

---

## 5. Load-bearing platform facts (CC 2.1.220)

Enough to work without opening `l2-payload-contract.md`. **Settled — do not re-derive.**

- **`PostToolUse` is success-only.** Non-zero exits fire a separate **`PostToolUseFailure`** with
  `{tool_name, tool_input, tool_use_id, error, is_interrupt}`, **no `tool_response`**, and
  `updatedToolOutput` is **ignored** there. The two events partition Bash outcomes exactly, so `exit`
  is Observed on both paths. Consequence: **Manifold structurally cannot drop a failing command's
  output**, and shaping only ever touches zero-exit output.
- **Inline `stdout` is clamped to exactly 30,000 chars.** Above a threshold bracketed at
  **20,833..41,634** (`CC_PERSISTENCE_FLOOR_BYTES = 20_833` is the largest confirmed-inline size —
  **do not "fix" this to 30,000**), CC persists the full output itself and hands the hook
  `persistedOutputPath` + `persistedOutputSize`, showing the model a **content-blind first ~2 KB**
  preview. Hence `max_shaped_bytes ≈ 2 KiB` and **header-first, never a footer**.
- **stderr is folded into stdout.** One stream, `raw.out`. No shaping decision may distinguish them.
- **The hook `if` predicate is honored — at hook-ENTRY placement only.** On the matcher group it is
  silently ignored. **There is no multi-rule `if`:** an array-valued `if` **silently invalidates the
  entire settings file** (every hook stops, nothing reports it) and a pipe-joined string parses but
  matches nothing. `mfd init` must emit **N single-rule entries**.
- **Background launches** fire immediately and empty with `backgroundTaskId`; detect on that field,
  not a tool name (the poll tool is `TaskOutput`, not `BashOutput`).
- **`tool_use_id`** is unique per session and stable across `/resume` — it is the store key.
- **Untrusted workspaces ignore `permissions.allow` but still execute project-local hooks.** 1.8's
  installer docs must carry this warning.

---

## 6. Frozen interfaces — do not change without owner sign-off

- **`crates/protocol`**: `Envelope` (15 required + 3 optional fields), `ExitSource {Observed,
  Inferred, Unavailable}` (**`Implied` was removed — do not reintroduce**), `PersistedSource`;
  `buf::{root, dir_for, is_committed, read_envelope, reserve_dir, commit, list_committed}`,
  `MAX_BUFFER_BYTES` (8 MiB); `redact::read_time_pass`.
- **`crates/shape`**: `ShapeProfile` (6 corpus classes + `Generic`), `ShapeOpts {profile,
  line_threshold, byte_threshold, max_shaped_bytes}`, `ShapedResult {output, truncated}`. Adding a
  field or variant is a freeze change — **ask the owner**.
- **Store layout**: `~/.manifold/buf/<tool_use_id>/{raw.out, meta.json}`, 0700. `meta.json` is the
  commit marker; a directory lacking it is invisible to all readers.
- **MCP**: server name is **`manifold`** (frozen); tools `manifold_fetch_full` /
  `manifold_search_output` / `manifold_tail` / `manifold_list_recent`, all `readOnlyHint`, 16 KiB
  default cap via `MANIFOLD_MCP_MAX_BYTES` with a 512 KiB ceiling and a 1 KiB floor.
- `MANIFOLD_HOME` overrides the store root — **always set it in tests and harnesses** so nothing
  touches the owner's real store.

---

## 7. Two things a fresh session will otherwise get wrong

1. **`docs/roadmap/phase-1-headless-shaping-core.md:482` is wrong.** It says the 1.2 harness "already
   drives the real `mfd` binary, so nothing needs re-plumbing" for 1.4e. That was false — the
   retention half drove the P0 backstop until 1.6 wired the composed pipeline in. Fixed now; noted so
   nobody re-reads it as live guidance.
2. **`probes/results/e2e-1-3-live-validation.json`** carries an `open_gap_for_task_1_6` field that is
   now closed. Left as a historical artifact.
