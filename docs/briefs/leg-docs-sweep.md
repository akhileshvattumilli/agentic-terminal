# Leg docs-sweep — kill the six surviving copies of a claim the product disproved

Ordered 2026-07-29 from `RESUME-2026-07-29.md` §3, after the Leg C merge (`8da260d`).

## 1. The defect, precisely

The sentence *"calls `record_failure` and returns `None` — no buffer, no shaping, ever"* is **false
against the product**. `crates/mfd/src/hook/post.rs:79-80` routes the failure event to
`record_failure`, which reserves a directory via `store::reserve_meta_only` and then **commits a
meta-only record** via `store::commit` — a `meta.json` with no `raw.out`. Verified empirically against
the release binary during the Leg C session.

What remains TRUE: no shaping happens, no replacement happens. What outran the product: **"no
buffer."** The corrected statement, in whatever local phrasing fits each site, must say:

> the failure path calls `record_failure`, which commits a **meta-only store record** (`meta.json`,
> no `raw.out`) — no shaping, no replacement.

`7f724b0` (now merged) already fixed the two copies in `harness.mjs`. Your job is the rest.

## 2. The copies to fix

Re-verify each one **by content, at the current tip** before editing — line numbers below were
verified 2026-07-29 pre-merge and may have drifted:

| # | file (line as last verified) | treatment |
|---|---|---|
| 1 | `bench/injected-errors/cargo-test-workspace-long/README.md:7` | correct in place. **This copy is LINE-WRAPPED** across `no buffer, no` / `shaping` — a single-line grep for the phrase misses it |
| 2 | `bench/injected-errors/cargo-test-workspace-single-mid/README.md:104` | correct in place |
| 3 | `bench/injected-errors/markers.json:61` — prose inside the `exit-code-is-load-bearing` marker | correct the prose value in place; JSON must stay valid |
| 4 | `crates/mfd/tests/pipeline_1_6.rs:839` — doc comment | correct in place |
| 5 | `docs/briefs/leg-b-testrunner-retention-fixture.md:24` | **frozen brief — do NOT rewrite the line.** Add a dated correction note directly under it: `> [CORRECTION 2026-07-29] The line above is wrong about "no buffer": record_failure reserves a directory via store::reserve_meta_only and then commits a meta-only record (meta.json, no raw.out) via store::commit — see post.rs. "No shaping, no replacement" stands.` This matches the repo's retraction-banner precedent (`p1-step1-rulings.md` keeps refuted text under a banner) |
| 6 | `docs/p1-step1-rulings.md:89` | correct in place (orchestrator authorizes this edit to its rulings doc) |

**Borderline, ruled in scope:** `bench/tasks/manifest.json:5` and `:19` say *"meta-only store record
… no buffer, no recovery"* in one breath — self-contradictory (a meta-only record IS a store/buffer
entry). Fix the phrasing so it reads e.g. *"meta-only store record (no `raw.out`); no recovery"* —
**"no recovery" is true and must survive.** JSON must stay valid; beware backticks inside
double-quoted bash when patching JSON (a prior session silently command-substituted phrases away —
use your editor tools, not shell redirection).

## 3. What you must NOT touch — the TRUE uses

These say "no buffer" and are **correct**; altering any of them is a defect:
hook-never-fired paths, `MANIFOLD_DISABLE`, `mfd shape` (the standalone command), store-failure
passthrough, and `store.rs:129`'s accurate "no buffer FILE". When your sweep grep hits one of these,
leave it and list it in your report as excluded-TRUE.

Sweep method: grep the short fragment `no buffer` (NOT the whole sentence) repo-wide and read each
hit's context — the line-wrapped copy #1 is exactly how the orchestrator under-counted last time.

## 4. Isolation and method

- Worktree: `git -C C:/Users/dev/agentic-terminal-p1 worktree add -b leg/docs-sweep C:/Users/dev/agentic-terminal-p1-docs-sweep p1-l2-mcp`
- **cwd does not persist between tool calls.** Absolute paths for every file op; `git -C <abs>` for
  every git command. Never operate on the integration worktree except the `worktree add` above.
- Repo is LOCAL-ONLY: no remotes. NEVER push. Committing to your branch is expected.
- These files are CRLF (`core.autocrlf=true`, no `.gitattributes`). Use content-anchored edits, not
  byte offsets; check a suspicious dirty state with `git diff --quiet --ignore-cr-at-eol`.
- YOUR files: the eight listed in §2 only. NOT yours: everything else — especially
  `bench/injected-errors/harness.mjs` (already fixed), all of `crates/*/src`, `docs/` beyond the two
  named. Stop and report if a fix seems to require touching anything else.
- **One commit** for the whole sweep.

## 5. Verification (run it yourself, report your own numbers)

Prepend `export PATH="$HOME/.cargo/bin:$PATH"` in each invocation. Never read a verdict through a
pipe — redirect to a file, capture bare `$?`, grep the file. No `jq`; use `node -e`.

1. Before editing: paste the current text of each copy (proves it existed at your tip).
2. `node -e` parse check on both edited JSON files.
3. `cargo build --release -p mfd`, then `cargo test --workspace` — expected UNCHANGED: 335/0/1.
4. The injected-errors harness (invocation per its README; `MANIFOLD_HOME=<your scratch dir>`
   INLINE on the command line) — expected UNCHANGED: exit 1 (correct RED), `retention: 6/10`,
   shipping-path `0/4 scored`, false positives `0/407`. Any changed verdict line means your
   markers.json edit changed behavior — stop and report, do not tinker.
5. Post-sweep residual grep: `git grep -n 'no buffer'` at your tip; classify every remaining hit as
   excluded-TRUE.
6. Never run `claude -p` or the claude CLI in any form.

## 6. Report

Status (DONE | DONE_WITH_CONCERNS | BLOCKED | NEEDS_CONTEXT); commit SHA; per-copy file:line
before→after (pasted, not paraphrased); the excluded-TRUE list; pasted verification output for §5
steps 2-5; anything you noticed but deliberately did not change.

It is always OK to stop and escalate. Bad work is worse than no work. If a ruling above looks wrong
once you are in the files — say a "TRUE use" that is actually false, or a copy that no longer exists
— say so with reasoning rather than implementing something you believe is incorrect.
