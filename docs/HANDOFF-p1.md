# Phase 1 Build — Session Handoff (2026-07-27)

This is a durable handoff for resuming the Manifold Phase 1 build in a fresh session.
It was produced mid-run by a `/gocrazy` orchestration that was paused for usage limits.
Read this first, then `docs/roadmap/phase-1-headless-shaping-core.md` (v2, authoritative task defs)
and `docs/l2-payload-contract.md` (the live-probe contract).

**Repo is LOCAL-ONLY by owner mandate: no remotes, never push, never publish.**

---

## 1. Where the work lives (git state as of pause)

Build environment: `export PATH="$HOME/.cargo/bin:$PATH"` — cargo 1.97.1, node v24.16.0. CC under test: 2.1.220.
codegraph is NOT indexed for this repo — use grep/Read.

| Worktree | Dir | Branch | Tip |
|---|---|---|---|
| Main | `~/agentic-terminal` | `master` | `b2c9077` (roadmap + docs only) |
| **Integration** | `~/agentic-terminal-p1` | **`p1-l2-mcp`** | **`5a5ea1f`** ← resume here |
| overhead | `~/agentic-terminal-p1-overhead` | `leg/p1-overhead` | `e96bd4e` — MERGED |
| fixture | `~/agentic-terminal-p1-fixture` | `leg/p1-fixture` | `bba9296` — MERGED |
| probe | `~/agentic-terminal-p1-probe` | `leg/p1-probe-contract` | `18f240b` — MERGED |
| shape-a | `~/agentic-terminal-p1-shape-a` | `leg/p1-shape-a` | `b72fafd` — MERGED |
| shape-b | `~/agentic-terminal-p1-shape-b` | `leg/p1-shape-b` | `edd884c` — MERGED |
| **mcp** | `~/agentic-terminal-p1-mcp` | `leg/p1-mcp` | **`be93977` — UNMERGED, awaiting re-review** |
| **truncate** | `~/agentic-terminal-p1-truncate` | `leg/p1-truncate` | **`6b5eca4` — UNMERGED, awaiting review** |

The roadmap re-scope (v2) is committed on **`master`** (`b2c9077`); all code lands on **`p1-l2-mcp`**.
Nothing has been pushed anywhere (no remotes exist). Integration branch is green
(`cargo test --workspace` passed at last merge; shape crate 62 tests).

---

## 2. What Phase 1 IS (the re-scope that preceded this build)

P0 returned **NO-GO on L1** (PreToolUse command rewriting = a live permission-deny bypass on CC 2.1.220)
and **GO on L2-only + MCP**. The owner ratified this and ordered Phase 1 implemented. The v2 re-scope
(this session's first deliverable) rebuilt `phase-1-headless-shaping-core.md` around:

- **L2 shaping** via PostToolUse `updatedToolOutput` (never rewrites a command — mfd only sees output).
- **MCP recovery server** (`mfd-mcp`) serving the full buffer store back on demand.
- Four gate-memo corrections carried explicitly (bash-wrapper overhead pricing; pipe-mode token
  re-validation; CC-version tracking; `updatedToolOutput` as the shaping vehicle).

It was hardened by a **contrarian pass** (4 URGENT rulings applied: raw store + read-time redaction;
an owned `1.3f` interface/manifest freeze gating Wave 2; a pre-committed anti-vacuous §12 criterion 3b;
a coherent data-driven `if`-predicate rule) + 9 IMPORTANT fixes.

---

## 3. Load-bearing findings from task 1.0 live probes (CC 2.1.220)

Full detail: `docs/l2-payload-contract.md`. These drive every downstream task. **Do not re-litigate.**

- **P1 — CC natively persists >30k-char output.** The hook's inline `stdout` is clamped to exactly
  30,000 chars; CC writes the full output to `persistedOutputPath` (+ `persistedOutputSize`) and shows
  the model only a ~2 KB `<persisted-output>` preview. RULING: the store **ingests CC's persisted file
  during the hook window** (copy, never move), falling back to the handed bytes + `source_truncated_upstream`
  when the field is absent. Single combined stream — **CC folds stderr into stdout**, so the store is
  `~/.manifold/buf/<id>/{raw.out, meta.json}`, no `raw.stderr`.
- **P2/P2v — replacements are re-truncated ~30k; above the persistence threshold the model sees only
  ~2 KB of our replacement.** So `max_shaped_bytes` effective budget is **~2 KB**, not 30k. CC persists
  the raw original (never our replacement). Header-first pointer framing is load-bearing.
- **P3 — background tasks fire immediately, empty, with `backgroundTaskId`.** Out of scope for P1;
  detect on `tool_response.backgroundTaskId` (the poll tool is `TaskOutput`, NOT `BashOutput`) and
  passthrough without writing an empty buffer.
- **P4 — the hook `if` predicate IS honored** (overturns P0, which had a schema-placement error): it
  must sit on the **hook ENTRY**, never the matcher group (silently ignored there). **P4c: there is NO
  multi-rule `if` — an array-valued `if` silently invalidates the whole settings file; a pipe-joined
  string matches nothing.** `mfd init` must emit **N single-rule hook entries**.
- **P5→P7 — `PostToolUse` is success-only BY DESIGN; `PostToolUseFailure` is a separate first-class event.**
  They partition Bash outcomes exactly. Failure payload = `{tool_name, tool_input, tool_use_id, error, is_interrupt}`,
  `error` first line = `Exit code N`, NO `tool_response`. `updatedToolOutput` is IGNORED on failures;
  `additionalContext` honored (but ruled a net token loss — not used). Consequences:
  - **The envelope exit gap CLOSES** — `exit` is Observed on both paths (0 by success-partition;
    parsed from `error` on failures). `ExitSource` = `Observed | Inferred | Unavailable` (**`Implied` was
    removed** — do not reintroduce). Null branch survives for genuinely degraded cases only.
  - Failure events → a **meta-only** store record (no raw.out, no replacement, no additionalContext).
  - **1.4e's production risk INVERTS**: Manifold structurally cannot drop a failing command's line
    (only successful output is ever shaped). §12 criterion 3's "100% injected-error retention" is scoped
    to error content inside SUCCESSFUL output (failing test in a zero-exit wrapper, warnings in green builds).
- **P6 — `tool_use_id` is unique in-session and stable across `/resume`** → it's the store key; writes are
  collision-safe (create-new-or-suffix, never overwrite) regardless.
- **Value-prop honesty:** above ~30 KB CC already gives the model a pointer+preview+recoverable file, so
  Manifold's win there is a *smarter* (error-biased) 2 KB, not "recover what CC dropped." Below 30 KB
  Manifold is the only shaper. **>30 KB FAILING output is unrecoverable by anyone until P2's PTY** (CC
  middle-elides to ~10 KB, persists nothing) — stated honestly in the roadmap, not papered over.
- **Security note:** untrusted workspaces ignore `permissions.allow` but STILL EXECUTE project-local hooks
  (live-verified) — recorded for 1.8's installer docs + risk register.
- **P4 corpus coverage MEASURED: 4/4 noisy corpus commands match the prefix allowlist
  `{Bash(cargo *), Bash(git *), Bash(docker *), Bash(npm *)}` = 100% ≥ 80%** → success hook registers
  WITH `if`; **PostToolUseFailure registers WITHOUT `if`** (keeps failure telemetry complete).

---

## 4. Task status (roadmap §Ordered tasks)

| Task | What | Status |
|---|---|---|
| 1.0 | Live-probe spike (P1–P7 + P4c) | ✅ MERGED (`leg/p1-probe-contract`) |
| 1.0-oh | Overhead harness + arm-1 baseline (~170 ms shaped) | ✅ MERGED (`leg/p1-overhead`) |
| 1.1 | Corpus freeze (6 classes, pipe-mode, checksummed) | ✅ MERGED (`leg/p1-fixture`) |
| 1.2 | Injected-error + benign fixtures + RED harness | ✅ MERGED (`leg/p1-fixture`) |
| 1.3 | Buffer store + envelope v0 + read-time redaction + failure records | ✅ MERGED (`leg/p1-probe-contract`) |
| 1.3f | Interface + manifest freeze (Wave-2 gate) | ✅ MERGED |
| 1.3-mcp | MCP recovery server (4 read-only tools) | 🔧 DONE, UNMERGED — `leg/p1-mcp` @ `be93977`, awaiting re-review |
| 1.4-pre | PTY-escape fixture capture | ✅ MERGED (`leg/p1-fixture`) |
| 1.4a | ANSI/OSC strip (vte) | ✅ MERGED (`leg/p1-shape-a`) |
| 1.4b | CR/progress collapse (avt) | ✅ MERGED (`leg/p1-shape-a`) |
| 1.4c | Dedup with recovery | ✅ MERGED (`leg/p1-shape-b`) |
| 1.4d | Monotonic compression | ✅ MERGED (`leg/p1-shape-b`) |
| 1.4e | Error-biased truncation + detector | 🔧 DONE, UNMERGED — `leg/p1-truncate` @ `6b5eca4`, awaiting review |
| 1.5 | Read-only tool-class profile selection | 🔧 DONE, UNMERGED — on `leg/p1-mcp` (bundled with 1.3-mcp) |
| 1.6 | Pipeline orchestrator (`shape::shape`) | ⏳ NOT STARTED — needs 1.4 + 1.5 + truncate merged |
| 1.7 | Kill-switch + fail-open + uninstall hardening | ⏳ Wave 3 |
| 1.8 | Production installer + distribution (both binaries, both events, single-rule `if`) | ⏳ Wave 3 |
| 1.9a | Benchmark task curation (6 tasks) | ✅ MERGED (`leg/p1-fixture`) |
| 1.9b | Benchmark harness + paired task-success | ⏳ Wave 3 |
| 1.10 | Cross-version recurring job | ⏳ Wave 3 |
| 1.11 | Dogfood LAST (burn-in) | ⏳ final |

---

## 5. IMMEDIATE next steps on resume (in order)

1. **Re-review `leg/p1-mcp` @ `be93977`.** It was BLOCKed (1 CRITICAL redaction bypass — secrets
   straddling a page/tail/context window boundary lost their prefix anchor and reassembled in model
   context; 1 HIGH `limit_bytes:0` infinite paging; 5 MEDIUM, 4 LOW). Implementer reports ALL fixed:
   redact-once-over-buffer-before-windowing (`redacted_view()`), 1 KiB floor on `limit_bytes`, smoke test
   now ASSERTS schemas (was logging), page-concatenation security assertion added, `no_rewrite_in_l2` glob
   widened, `profile_of` corpus coverage = 6/6. **120 tests / 0 failed, clippy clean.** Dispatch a
   `quickreview` scoped to `a2de8ef..be93977` focused on: did redact-before-windowing actually close all
   three sites (fetch_full mid-line, tail front-cut, search context)? does the new page-concat smoke
   assertion bite? Then merge on APPROVE (or route fixes).
2. **Review `leg/p1-truncate` @ `6b5eca4`** (1.4e). Reported: detector precision 100% (0/358 benign false
   positives incl. the `--error-format=json` trap), retention 9/9 at stage level (both P0-dropped mid
   markers proven retained). One decision it surfaced for 1.6: **error regions can push a result ~19%
   over the 2 KB budget — retention beats budget** (cargo-test-long → 2,428 B). `quickreview` scoped to the
   3 commits; focus on detector precision/recall claims + the over-budget behavior. Merge on APPROVE.
3. **Then dispatch 1.6 — pipeline orchestrator** (`crates/shape/src/lib.rs`). Composes 1.4a–e under the
   1.5 profile; routes profiled→1.5 / unprofiled→1.4; enforces `max_shaped_bytes` (~2 KB effective cap
   for >30 KB originals — the P2 finding); below-threshold input stays byte-identical (P0 passthrough test
   must keep passing). **1.6 also owns three carried-forward decisions:**
   - over-budget-vs-retention policy (from 1.4e) — retention wins; decide what the composed pipeline does
     when a shaped result exceeds 2 KB given CC re-truncates it.
   - the marker-collision/spoofing convention (deferred from 1.4c/1.4d — crate-wide `[manifold: …]` marker
     format decision).
   - consolidating the duplicated detector logic (1.4e ships it in both Rust `detector.rs` and the JS
     harness; a shared source needs either an `mfd detect` subcommand or `regex` added to shape's manifest).
   - the harness retention goes GREEN only once 1.6 makes `cmd_shape` call the composed pipeline instead
     of the P0 backstop.
4. **Wave 3** (after 1.6): TRACK CLI `1.7 → 1.8` (`crates/mfd/src/{main,init}.rs`, `dist/`, `npm/`) ∥
   TRACK BENCH `1.9b → 1.10` (`bench/`). File-disjoint. 1.8 must: register BOTH events, `if` at hook-ENTRY
   as N single-rule entries (P4c), exclude on `backgroundTaskId`, register `mfd-mcp` via
   `claude mcp add --scope user` with its OWN idempotence (the CLI is not idempotent — detect-then-remove-then-add),
   ship uninstall for both binaries, carry the untrusted-workspace security warning.
5. **1.11 dogfood LAST** — feeds §12 criterion 3b (shaped-command rate, net token delta, added latency —
   denominator from session TRANSCRIPTS since `if` means the store no longer sees every command).
6. **Phase 4 retro** (gated): the run's lessons are already appended to `gocrazy-lessons.md`; the
   `SKILL.md` suggestions table still needs to be presented to the owner for per-row approval.

---

## 6. Frozen interfaces (from 1.3f — do NOT change without owner sign-off)

- **`crates/protocol`** (shared by `mfd` writer + `mfd-mcp` reader):
  - `envelope::Envelope` — 15 required fields (`Envelope::FIELDS`) + optional `persisted_output_size`,
    `error_summary`, `is_interrupt` (`Envelope::OPTIONAL_FIELDS`). `ExitSource {Observed, Inferred, Unavailable}`,
    `PersistedSource {CcPersisted, HookPayload}`. `Envelope::full_ref_for(id)`.
  - `buf` — `root()` (honors `MANIFOLD_HOME`), `dir_for`, `is_committed`, `read_envelope`, `reserve_dir`,
    `commit` (temp+rename, meta.json is the commit marker), `list_committed`. `RAW_OUT`, `META`,
    `MAX_BUFFER_BYTES` (8 MiB), `BUFFER_TRUNCATION_MARKER`.
  - `redact` — `read_time_pass(&str) -> String` (the entry point the MCP tools call), single alternation
    Regex (not RegexSet), `Cow::Borrowed` on no-secret path.
- **`crates/shape`**: `ShapeProfile` (6 corpus classes + `Generic`), `ShapeOpts {profile, line_threshold,
  byte_threshold, max_shaped_bytes}` (+ method extensions from 1.5: `for_profile`, `protect_failure_summary`,
  `as_str`), `ShapedResult {output, truncated}`. `stages/mod.rs` declares all 5 stage modules + `detector`
  (the granted 1.4e addition).
- **Store layout**: `~/.manifold/buf/<tool_use_id>/{raw.out, meta.json}` (0700, single combined stream).
- **MCP tools** (`mfd-mcp`, rmcp `=2.2.0`, stdio): `manifold_fetch_full` / `manifold_search_output` /
  `manifold_tail` / `manifold_list_recent`, all `readOnlyHint`, 16 KiB cap (`MANIFOLD_MCP_MAX_BYTES`,
  512 KiB hard ceiling). Post-fix: redact whole buffer before windowing; offsets index the redacted view
  (`bytes_stored` added alongside `bytes_total`). `anthropic/maxResultSizeChars` CANNOT be emitted (rmcp
  2.2.0 closed `ToolAnnotations`) — our byte cap is the enforcement.

---

## 7. How to resume the orchestration

This was a `/gocrazy` run (gocrazy = manager + orchestrator; never writes code; owns git/merges/reviews).
Charter: **Low sensitivity / mostly autonomous; NO remote/destructive git; isolation always; parallel; done/blocked/decision-only reporting.** All implementer legs carried the standard brief appendix (never-guess,
single-writer, silent-hold reporting, DONE-CHECKLIST).

To resume: re-enter `/gocrazy` (or drive manually as orchestrator). The teammates from the paused session
(probe-impl, truncate-impl, shape-a/b-impl, reviewers) will not persist into a new session — **re-spawn
fresh named implementers pointed at the intact committed branches** with precise `file:line` briefs (the
recipe that works per `gocrazy-lessons.md`). The two unmerged legs need only review→merge, not rebuild.

**Merge recipe (cwd hazard):** always `cd ~/agentic-terminal-p1` (or `git -C`) before `git merge --no-ff
leg/<name>`; verify with `git branch --contains <tip> | grep p1-l2-mcp`; never trust "Already up to date".

**Review gate has caught a CRITICAL or acceptance-violating defect in 5 of 6 implementation diffs** — every
leg goes through `quickreview` before merge, no exceptions.

---

## 8. Usage Ledger (this run)

gcorchestrate uses this run (all full-path, scored ≥3): roadmap re-scope, 1.0/1.3/1.3f (probe), 1.0-oh,
fixture track (1.1/1.2/1.4-pre/1.9a), 1.3-mcp/1.5 (mcp), 1.4a/1.4b (shape-a), 1.4c/1.4d (shape-b), 1.4e
(truncate). gcpatch uses: 0. No under-scoring — every implementation task was genuine multi-file/judgment work.
