# Task 2.8 — MECHANICAL PRE-PASS (bite-check reproduction only)

> [!important] YOU ARE NOT THE GATE. You do not issue a verdict.
> Task 2.8 is under a MERGE HOLD requiring a full-tier reviewer that is currently unavailable. You are
> running the **mechanical half** of that gate so the full-tier reviewer can spend its budget on
> judgment instead of on `cargo`. This split is precedented in this repo — task 2.9a's gate recorded
> "mechanical half PASSED, the four judgment questions RESERVED."
>
> **Explicitly RESERVED for the full-tier gate — do not attempt, do not opine on:** the absence sweep,
> the byte-offset / mid-UTF-8 slicing interrogation, acceptance parity against the brief,
> docs-vs-code, and any APPROVE/REJECT judgment. If you notice something in those areas, **record it
> as an observation for the gate** and keep going. Do not let it change your table.
>
> Your output is **evidence**, and it will be spot-checked, not trusted wholesale.

## 0. Hard constraints

- **Repo is LOCAL-ONLY. No remotes exist. NEVER push, never add a remote.**
- Never run `claude -p` — it spends the owner's paid money.
- **Never write into the real repository or any worktree**: not
  `~/agentic-terminal-p1`, not `~/agentic-terminal-p2-diff`, not `~/agentic-terminal-p2-instate`.
  **The leg is FROZEN at `ff1d497`.** All your mutation work happens in your own clone.
- `cwd does NOT persist between tool calls` in this harness. Use absolute paths for every file
  operation and `git -C <abs-path>` for every git command. Do not rely on a `cd` from an earlier call,
  or on a `cd` at the top of a multi-command invocation carrying to the next one.

## 1. Your clone

```bash
git clone ~/agentic-terminal-p2-diff <scratch>/mech28-clone
git -C <scratch>/mech28-clone checkout ff1d497
```

`git clone`, **never `cp -r`** — a copied worktree's `.git` is a file pointing back at the shared
repository admin directory. **Every scratch dir and log file you create carries the `mech28-`
prefix**; other agents share the scratchpad, and a reused path silently picks up another agent's
`target/`, producing what looks like a clean build of your own tree.

Build env: `export PATH="$HOME/.cargo/bin:$PATH"`.

## 2. Numbers are already measured — do NOT re-measure the full suites

The orchestrator measured this leg at `ff1d497` from its own clone:
**workspace 510 / 0 / 8**, **fault-injection 166 / 0 / 7**, both exit 0, **clippy exit 0 on both
configs** under `-D warnings`. Exactly +9/+9 over the merged-trunk 501/0/8 and 157/0/7.

Run **single tests** for bite-checks (`cargo test -p manifoldd <testname>`), not the workspace suite.
One full-suite confirmation at the end is fine; nine of them is waste.

## 3. The job

The subject is the 9 tests in `crates/manifoldd/src/diff/tests.rs`, covering
`crates/manifoldd/src/diff.rs`.

The implementer reports that its first round ran **one** mutation that killed **6 of 9** tests —
which **cannot distinguish six independent guards from one guard with five bystanders** — and that it
then added five further single-purpose mutations each killing exactly one test. It also reports the
`MarkNotReached` ↔ `Partial` discrimination was mutated in **both directions**, killing two disjoint
tests, and that no mutually-masking pair was found.

**Reproduce this independently.** For each of the 9 tests, produce a single-purpose mutation in the
product code that kills **exactly that test**, and record the result. Where a test resists a
single-purpose mutation, say so — that is a finding, not a failure on your part.

### The traps you must actively defend against (`agent-workflow.md` §6)

Read §6 in full. These are the ones that have actually bitten agents on this build:

1. **Prove the mutation LANDED before running anything.** Assert the file changed in the way you
   intended — print the changed line or diff it — and treat a non-matching mutation as an **aborted
   run**, not as evidence. A mutation that silently no-ops produces a green that reads *identically*
   to "this guard is masked by another." Four such instances occurred in one day across two agents.
2. **Prove the mutation COMPILED.** A compile error's exit code is byte-indistinguishable from a clean
   test failure. Require `running 1 test` (or equivalent) in the output **before** you interpret any
   exit code. Three independent occurrences in one leg.
3. **A post-restore checksum match is NOT proof the mutation ran.** If the mutation never landed, the
   checksum matches *for exactly that reason*. Only a positive assertion taken **before** the test
   runs distinguishes "mutated, tested, restored" from "never mutated at all."
4. **EOL, both directions.** Most Rust sources here are CRLF (`core.autocrlf=true`), but several
   scoped `.gitattributes` files pin byte-evidence fixtures to pure LF — current list in
   `docs/agent-workflow.md` §6, or `git ls-files "*.gitattributes"`. An anchor with the wrong EOL matches
   nothing and reads as a masked guard. Match **EOL-agnostically**, and **abort unless the anchor
   matches exactly once**. **Run a deliberately-wrong-anchor control to prove your abort actually
   fires** — this is the step most agents skip, and skipping it invalidates the whole table.
5. **Restore from your own scratch copy. NEVER `git checkout --`**, and never any checkout-family
   command (`git checkout-index -f` destroyed an uncommitted fix on this build). You are in a
   disposable clone, so a fresh `git -C <clone> stash`-free approach is simplest: keep a pristine copy
   of the file and copy it back.
6. **Compute the discriminating band; don't pick a big number.** A 4 KB pad once overshot into a
   different guard's territory, so the rule under test was never consulted; the real band was ~2,300 B.
7. **If two guards could mask each other, mutate each ALONE.**
8. **Never read a verdict through a pipe.** Redirect to a `mech28-`prefixed file, capture `$?` on the
   bare command, then grep the file.
9. **When a residue check and `git diff` disagree, the diff is the authority and the grep is the
   broken instrument.**

## 4. Report

1. **Bite-check table**, one row per test: test name · the mutation applied (exact) · proof it landed
   (the assertion you took before running) · proof it compiled (`running 1 test`) · which tests died ·
   verdict for that row.
2. **Any test you could NOT kill with a single-purpose mutation**, and what you tried.
3. **The wrong-anchor control**: what you mutated with a deliberately-bad anchor, and the pasted
   output showing your abort fired. Without this the table is not evidence.
4. **Mutually-masking check**: whether any pair of guards each pass because the other catches every
   fixture, and how you established it.
5. **Observations reserved for the gate** — anything you noticed in the reserved areas (§0), clearly
   labelled as observations you did **not** act on.
6. **End-of-run `git -C ~/agentic-terminal-p2-diff status`**, to confirm the frozen leg is untouched.

**It is always OK to stop and escalate.** Bad work is worse than no work and you will not be penalized
for saying a step was beyond what you could verify. Say explicitly which rows you could not complete
rather than letting a silent gap read as coverage. If something in this brief looks wrong once you are
in the code, say so with reasoning — agents have overridden the orchestrator on this build and been
right.
