# Subagent workflow for this repo

Read this once at the start of a session, before dispatching anything. It is the method that produced
Phase 1, including the parts that were learned the hard way.

The goal is two things at once: **keep the orchestrator's context small**, and **catch defects before
they merge**. Those pull against each other — reviewing thoroughly means reading a lot — so the whole
design is about pushing reading into fresh, disposable contexts and keeping only conclusions in yours.

---

## 1. Roles

**You are the orchestrator.** You never write product code. You own git, worktrees, merges, rulings,
and the task ledger. Your context holds decisions and verdicts, not file contents.

**Implementers** write code in an isolated worktree. One at a time per worktree. They read the files
they need; you do not.

**Reviewers** read a diff in the same worktree, read-only. They never edit, commit, or push.

The split matters because a reviewer that can edit will fix instead of reporting, and you will never
learn what was wrong.

---

## 2. Isolation: one worktree per leg

```bash
cd ~/agentic-terminal-p1
git worktree add -b leg/<name> ~/agentic-terminal-p1-<name> p1-l2-mcp
```

Every leg branches from the integration branch, never from another leg. Two legs that both need a
shared type or manifest entry are **not** file-disjoint — that is what task 1.3f existed to prevent,
and it worked: three Wave-2 tracks ran concurrently without a single manifest conflict.

**Assign explicit file ownership in the brief.** Name the files the implementer owns and the files it
must not touch, and say who owns the ones it must not touch. Wave 2 stayed conflict-free because
every brief said "these are yours, these belong to a concurrent session, stop and report if you need
one of theirs." Two sessions did stop and report; both were right to.

**Parallelize only on genuine file disjointness.** 1.6 and 1.7 both edit `main.rs` and `post.rs`, so
they are sequential no matter how independent they look. The bench track ran concurrently with two
other legs because `bench/` touches nothing in `crates/`.

**Cleanup.** After a leg merges, `git worktree remove ~/agentic-terminal-p1-<name>`. Verify a merge
landed with `git merge-base --is-ancestor leg/<name> p1-l2-mcp` — **never trust "Already up to
date"**, and always `cd` to the integration worktree (or use `git -C`) before merging.

---

## 3. Context discipline: briefs live in files

The orchestrator's context is the scarce resource. So:

- **Long briefs go in `docs/briefs/<task>.md`.** Hand the subagent the *path*. It reads the file in
  its own fresh window; you never load it. A 400-line brief costs you one line.
- **In the dispatch message, include only what is not in the file**: the current tip, the rulings you
  have made since the file was written, and the specific things you want scrutinized this round.
- **Reviewers get findings, not files.** When you relay a review to a fixer, paste the findings — file
  paths, line numbers, measured numbers, failure scenarios. Never paste the code.
- **Never re-read a file you just had an agent change.** Ask the agent what it changed.

What you keep: verdicts, rulings, measured numbers, open decisions. What you drop: file contents,
diffs, stage internals.

---

## 4. Subagents go idle without reporting — you must ask

This is a harness behavior, not a failure. An agent finishes, emits an idle notification with no
report, and waits. **Every single agent in this build did this.**

When you get an idle notification, `SendMessage` the agent and ask for the report **in a numbered
list of exactly what you want**: status, commit SHAs, per-finding file:line, the commands it ran with
real pasted output, and what it deliberately did not do. Vague requests get vague reports.

Also: you will receive **duplicate** idle notifications carrying a summary of a report you already
have. Recognize them and don't re-ask.

---

## 5. The review gate — no leg merges unreviewed

**The review gate caught a CRITICAL, HIGH, or acceptance-violating defect in 6 of 7 implementation
diffs in this phase.** Not style issues — defects that would have shipped.

Cycle: implement → review → fix → **re-review the delta** → merge on APPROVE. Re-reviews scope to the
new commits only; everything verified below the previous tip stands.

Use the same reviewer agent across rounds where you can — it already has the leg in context, which is
both cheaper and better. Give reviewers:

- The exact diff range, and instructions to derive it with `git merge-base` if the range looks wrong.
- **Read-only, no edits, no commits, no push** — state it explicitly every time.
- The settled platform facts, flagged **"do not re-derive or re-litigate"**. Without this, reviewers
  burn context re-discovering probe results.
- A **known-and-accepted list** so they don't report things you already decided.
- Instructions to **run the tests themselves and report their own numbers**, never the implementer's.

Reviewers on this build reproduced defects over real JSON-RPC, swept 3,888 and 72-million-point
parameter spaces, and ran 79-command hostile batteries. Ask for measurement, not opinion.

---

## 6. Bite-check every new test

**Eight tests in this phase passed with their own fix reverted.** A green suite is not evidence that a
test covers anything.

The discipline: **commit first**, then revert one fix at a time, run only the covering test, confirm it
fails **for the right reason** (read the message), then restore.

**Restore from an in-memory or scratchpad copy — never `git checkout --`.** One session destroyed its
own uncommitted work twice that way and had to rewrite from context. The rule covers **every**
checkout-family command: a later session ran `git checkout-index -f` mid-bite-check and destroyed an
uncommitted fix the same way (it self-reported; rewritten from context, one cycle lost).

Two failure modes worth naming, because both occurred:

- **Wrong band.** A test used 4 KB anchor pads to exercise a width rule, but 4 KB overshoots into a
  *different* guard's territory, so the fallback caught it and the rule under test was never
  consulted. The discriminating band was ~2,300 B. Compute the band; don't pick a big number.
- **Mutually masking guards.** Two new refusals, each passing because the other caught every fixture.
  Deleting either left the suite green. Only mutating each **separately** found it. If you add two
  guards, prove each one alone.

---

## 7. The question that kept paying: "does this conclude from an absence?"

Ask every implementer and reviewer, every round:

> Does anything you wrote treat "X did not happen" as evidence, without independently proving X was
> attempted — and is the thing proving it different from the thing under test?

Instances found in Phase 1: **five** checks in the cross-version runner (including the one guarding
the success/failure partition), the **§12 headline gate** (`0 >= 0` → PASS, so a run where all 60
trials crashed printed GATE: PASS), the net-token figure (both arms measuring zero rendered as "no net
loss"), **four** orchestrator tests, and one fresh instance introduced by the fix for the first.

Every time it was asked, it found something. Every time the answer was "one site", the real answer was
"a pattern" — so always follow up with **"is that a one-off or a pattern? sweep for siblings."**

The general shape: an empty result and a broken instrument look identical. Empty stdout with exit 0 is
what *both* a passthrough and a fail-open produce. Prove the mechanism ran (read the committed
envelope, check the transcript, assert the precondition), then interpret the silence.

---

## 8. Invite pushback, and expect to be wrong

Three times an implementer overrode a ruling of mine and was right:

- A false-positive predicate I specified still admitted 3 of 10 bad cases *and* broke a required
  detection. The implementer bite-checked **my** version, showed it failing, and shipped a better one.
- My fixture re-aim would not have worked: a failing `cargo test` exits non-zero, so `PostToolUse`
  never fires and nothing is shaped. The implementer found the second, independent defect.
- A prose claim I asked a reviewer to assess ("192 B is the only reachable point") was wrong — the
  window was 176–192 B, discovered because I asked for the sweep as an `#[ignore]`d test rather than
  as prose.

So: put in every brief that it is **always OK to stop and escalate**, that **bad work is worse than no
work**, and that if a ruling looks wrong once they are in the code they should **say so with reasoning
rather than implement something they believe is incorrect**. Then actually accept it when they do.

Conversely, when a report contains a correction to *its own* earlier claim, that is a good sign about
the report, not a bad one.

---

## 9. Quota and destructive-action discipline

- The benchmark harness drives **real `claude -p` invocations that spend the owner's paid quota**. A
  full sweep is 60 invocations, ~$26 floor, 1.5–4 hours. **Never let a subagent run one.** Tell it to
  build, smoke-validate at N=1, and report the projected cost. Total spend across all of Phase 1 was
  **3 invocations**.
- Always set `MANIFOLD_HOME` to a scratch dir in tests and harnesses. The bench harness *throws* if a
  config would read the owner's real store — keep that guard.
- Never `push`, never add a remote, never `claude mcp remove` (it deletes config and OAuth tokens —
  use `/mcp disable`).
- Beware bash double-quoted strings containing backticks when patching files: one session silently
  command-substituted three phrases out of a JSON manifest. Use a quoted heredoc, and re-read the
  result rather than trusting the edit.

---

## 10. Dispatch template

```
You are implementing <task>. Work ONLY in the git worktree <path>, branch <branch>, tip <sha>.
cd there and stay. Do NOT touch any other worktree.

Build env: export PATH="$HOME/.cargo/bin:$PATH". Baseline: <N> tests / 0 failed, clippy clean.

Repo is LOCAL-ONLY: no remotes exist. NEVER push. Committing to this branch is expected.

Read docs/briefs/<task>.md for the full brief. Read docs/agent-workflow.md §6 for the
bite-check discipline you must follow.

Rulings made since that brief was written: <...>

YOUR FILES: <...>.  NOT YOURS: <...> (owned by <who>) — stop and report if you need one.

Verify: <exact commands>. Report YOUR observed numbers, never assumed ones.
Bite-check every new test and give me the table.
Answer: does anything you wrote conclude from an absence?

It is always OK to stop and say this is too hard. Bad work is worse than no work and you will
not be penalized for escalating. If a ruling above looks wrong once you are in the code, say so
with reasoning rather than implementing something you believe is incorrect.

Report: Status (DONE | DONE_WITH_CONCERNS | BLOCKED | NEEDS_CONTEXT), commit SHAs, per-item
file:line, pasted verification output, bite-check table, and anything you noticed but
deliberately did not change.
```
