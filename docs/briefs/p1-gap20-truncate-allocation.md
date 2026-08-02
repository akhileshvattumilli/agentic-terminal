# Gap 20 — `truncate.rs` abandons earlier regions when one oversized region exhausts the budget

You are implementing the fix for **Gap 20**, a diagnosed structural defect in shaping allocation. It
is the reason `bench/injected-errors/harness.mjs` is RED and the reason §12 criterion 3 is FAIL rather
than waived.

**This is a REAL DEFECT with a KNOWN MECHANISM, not a tuning problem.** Do not "fix" it by raising a
budget or widening a threshold. The harness already proves that approach is wrong: markers do not
return until **8,192 B — four times the budget** — because the waste is *structural*, not a shortage
of bytes. A fix that only works with more bytes has not fixed anything.

## 0. Hard constraints

- **Repo is LOCAL-ONLY. No remotes exist. NEVER push, never add a remote.** Committing to your branch
  is expected and correct.
- **Never run `claude -p`, and never run `bench/harness/run.mjs`** — that harness drives real paid
  invocations (~$26 a sweep). `bench/injected-errors/harness.mjs` is a *different*, free harness that
  only shells out to the local `mfd` binary; that one is your acceptance instrument and you should run
  it constantly.
- Set `MANIFOLD_HOME` to a scratch dir for anything that could read a real store.
- **`cwd does not persist between tool calls.`** Absolute paths for every file operation and
  `git -C <abs-path>` for every git command. An implementer that trusted a `cd` read the wrong
  worktree and only noticed because the line numbers were off.

## 1. Your workspace

| | |
|---|---|
| Worktree | `C:\Users\dev\agentic-terminal-p1-gap20` — **work only here** |
| Branch | `leg/p1-gap20-truncate`, based on `p1-l2-mcp` @ `e5e33f2` |
| YOURS | `crates/shape/src/stages/truncate.rs` (1,372 lines, inline tests at the bottom) |
| NOT YOURS | every other stage — `detector.rs`, `dedup.rs`, `monotonic.rs`, `ansi.rs`, `progress.rs`, `mod.rs`. Also `crates/manifoldd/**` (frozen legs 2.8 and 2.9a live there) and all of `bench/`. **Stop and report if you believe you need one of these** — do not edit it |

Do not touch any other worktree: `~/agentic-terminal-p1`, `~/agentic-terminal-p2-diff`,
`~/agentic-terminal-p2-instate` are off limits.

## 2. The mechanism, as already measured by instrumentation

Do not re-derive this. It is the harness's own diagnosis, produced with instrumentation:

> The trailing `error: test failed` lines merge into **ONE oversized region** → `keep_region_tail`
> (`truncate.rs:384-413`) walks it backward with a **cumulative check and NO per-line width check**,
> funding an **810 B rustdoc line** → `exhausted = true; break;` (`truncate.rs:197`) skips
> `expand_anchors` **AND abandons every earlier region, panic blocks included, UNEVALUATED.**
> Ends **~45% under budget.**

Two separate faults are described there and you should decide whether both need fixing:

1. **`keep_region_tail` has no per-line width check**, so a single very wide line (810 B) can consume
   the tail allocation that many smaller, more valuable lines would have shared.
2. **`exhausted = true; break;` is a global abort.** One region exhausting the budget abandons *every
   earlier region* — including panic blocks that were never evaluated. Ending 45% under budget is the
   tell: the allocator gave up while it still had room.

**The 45%-under-budget figure is your sharpest instrument.** A correct fix should consume
substantially more of the available budget, because the bytes were always there.

## 3. Acceptance — this is measurable, so measure it

> [!warning] CORRECTION 2026-08-05 — the "0 markers dropped" bar below was WRONG when written
> `bench/injected-errors/markers.json`, written **2026-07-28 and therefore predating this brief**,
> says: *"Two repairs, EITHER of which alone would have funded **at least one panic block** in this
> payload."* The correct bar was therefore **at least one panic block recovered per payload**, with
> more as upside — not full retention. The delivered result (`single-mid` 1/1, `-long` 1/3, budget
> utilisation 61.3% → 84.5%) **meets the record's prediction.**
>
> This is an orchestrator error, recorded rather than quietly relaxed: I asserted an acceptance bar
> without reading the file that already contained the prediction. **An acceptance bar asserted
> without checking the artifact that answers it is a claim, not a criterion.**
>
> Full retention on `-long` needs a **separate, scoped leg** — value-aware/knapsack allocation
> instead of strict last-first-greedy. See `docs/sessions/2026-08-05-gap20-truncate-allocation.md`,
> including why this does not contradict markers.json's "it is NOT re-ranking regions."

**Current state, orchestrator-measured on trunk `e5e33f2` (2026-08-05):**

| Instrument | Now | Required after your fix |
|---|---|---|
| `node bench/injected-errors/harness.mjs` | **RED, exit 1**, 4 markers dropped | ~~**exit 0**, 0 markers dropped~~ **SEE CORRECTION BELOW** |
| — the 4 drops | `cargo-test-workspace-long` [early] [mid] [late]; `cargo-test-workspace-single-mid` [mid] | all retained **at the normal budget**, not a raised one |
| benign false positives | **0 / 407** (0 / 5 fixtures) | **still 0 / 407** — a fix that retains markers by flagging more is not a fix |
| `cargo test --workspace` | **501 / 0 / 8** | ≥ 501 passing, **0 failed**, plus your new tests |
| `cargo test -p manifoldd --features win32-fault-injection` | **157 / 0 / 7** | ≥ 157 passing, **0 failed** |
| `cargo clippy` both configs, `-D warnings` | **exit 0** | **exit 0** |

Build env: `export PATH="$HOME/.cargo/bin:$PATH"`. The harness needs a release binary:
`cargo build --release -p mfd`.

**Never read a verdict through a pipe.** `cmd | tail -N` reports the *pipe's* exit status and
truncates the evidence; both bit this build. Redirect to a file, capture `$?` on the bare command,
then grep the file. Note also that in PowerShell 5.1, redirecting a native command's stderr wraps each
line in a `NativeCommandError` — don't do it.

**Re-run a suspect binary in isolation before reporting a teardown/drain failure** — `daemon_2_3`
produced a bogus multi-second timeout under concurrent compilation and ran 10/10 alone.

## 4. Required discipline

Read `docs/agent-workflow.md` §6 in full and follow it. The parts that have actually bitten agents:

- **Bite-check every new test.** Eight tests in this phase passed with their own fix reverted. Commit
  first, then revert one fix at a time, run only the covering test, confirm it fails **for the right
  reason** (read the message), restore.
- **Prove each mutation LANDED before running anything** — a positive assertion taken *before* the
  test runs. A silent no-op reads exactly like "this guard is masked by another."
- **Prove it COMPILED** — require `running 1 test` (or equivalent) before interpreting any exit code.
  A compile error's exit status is indistinguishable from a clean test failure.
- **A post-restore checksum match is NOT proof the mutation ran.** If it never landed, the checksum
  matches for exactly that reason.
- **Restore from your own scratch copy — NEVER `git checkout --`** or any checkout-family command.
  Two sessions destroyed their own uncommitted work that way.
- **EOL, both directions.** `truncate.rs` is CRLF (`core.autocrlf=true`), but several scoped
  `.gitattributes` files pin some fixture trees to pure LF — current list in
  `docs/agent-workflow.md` §6. Match anchors EOL-agnostically and **abort
  unless the anchor matches exactly once**; run a deliberately-wrong-anchor control to prove the abort
  fires.
- **NEW, and it applies directly to your code**: a mutation that removes a `return`/`break`/`continue`
  from inside a loop is a **control-flow** change, not a value change — expect a **hang**, not a red
  test. `truncate.rs`'s allocation loop is exactly this shape. Bound such mutations with a timeout you
  set deliberately and treat a timeout as an **aborted run**, not as a kill.
- **If you add two guards, prove each one ALONE.** Mutually masking guards each pass because the other
  catches every fixture.
- **Compute the discriminating band; don't pick a big number.** This repo already has the scar: a 4 KB
  pad overshot into a different guard's territory so the rule under test was never consulted — the
  real band was ~2,300 B. **You are working on the allocator that produced that scar.**

## 5. The question to answer explicitly

> Does anything you wrote treat "X did not happen" as evidence, without independently proving X was
> attempted — and is the thing proving it different from the thing under test?

Every time this was asked on this build it found something, and **every time the answer was "one
site," the real answer was "a pattern" — sweep for siblings.** For this leg specifically: a region
that is *skipped* and a region that is *evaluated and legitimately not funded* produce the same
absence in the output. Your tests must distinguish them, or they cannot tell a fixed allocator from
the broken one.

Watch for **floors** too — a bound the thing under test can fall a long way without crossing. Prefer
exact assertions to `>=`.

## 6. Report

Status (`DONE` | `DONE_WITH_CONCERNS` | `BLOCKED` | `NEEDS_CONTEXT`), commit SHAs, per-item
`file:line`, **pasted** verification output for every row of the §3 table with your own numbers, the
bite-check table, the absence-sweep answer, and anything you noticed but deliberately did not change.
Also report **what fraction of the budget the allocator now uses** — the 45%-under figure is the
headline and I want the after-number.

**It is always OK to stop and say this is too hard.** Bad work is worse than no work and you will not
be penalized for escalating. **If a ruling above looks wrong once you are in the code, say so with
reasoning rather than implementing something you believe is incorrect** — three implementers overrode
the orchestrator on this build and were right every time.

> **Merge expectation, so you are not surprised:** this leg will NOT merge on your report. Review-tier
> models are currently unavailable (spend limit), and no leg in this repo merges unreviewed. Your work
> will sit on its branch until a full-tier gate runs, exactly like tasks 2.8 and 2.9a. Optimise for
> leaving evidence a reviewer can check, not for speed.
