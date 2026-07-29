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

> [!danger] "cd there and stay" is NOT sufficient — **cwd does not persist between tool calls**
> A subagent's shell working directory **silently resets between Bash invocations** in this harness. An
> implementer told "cd there and stay" ran one unqualified `grep` and read the **integration**
> worktree instead of its own, noticing only because the line numbers were wrong for a file it had
> just edited. It audited and found no damage — **that time it was a read; a write would not have been
> harmless.**
>
> So every brief must say: **use absolute paths for every file operation, and `git -C <abs-path>` for
> every git command.** Do not rely on a `cd` from an earlier call, and do not rely on a `cd` at the top
> of a multi-command invocation persisting to the next one. This applies to the orchestrator too.
>
> The general shape, and it is the same one as §2's stolen-edit hazard: **an agent can leave its
> assigned worktree without doing anything wrong**, because the isolation was expressed as a state
> (cwd) rather than as a property of each command.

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

**A reviewer asked to reproduce mutations is NOT read-only, and must never share a worktree with a
live implementer.** Learned 2026-07-28, orchestrator error. Reviewers are told "read-only", and
reviewers that only read are safe to point at the implementer's tree. But the moment you ask one to
*reproduce a bite-check* — revert a fix, run the covering test, restore — it is editing files, and
the isolation rule applies to it exactly as it does to an implementer.

What happened: a reviewer was asked to reproduce a mutation that edits `markers.json` while the
implementer was still working in the same tree. The reviewer snapshotted the file, mutated, and
restored — writing back a copy taken *before* an uncommitted edit the implementer had made in the
interim, silently reverting it. The implementer noticed the edit had vanished and could not explain
it. Nothing was permanently lost only because the rest of the work was already committed.

Two rules follow:
- **Sequence it, or clone it — and CLONE, do not `cp -r`.** Either dispatch the mutation-reproducing
  reviewer only after the implementer is parked, or tell it to make its own scratch copy and mutate
  there. **Use `git clone <worktree> <scratch>`, not `cp -r`.** This corrects three briefs of mine
  that specified `cp -r`: a copied worktree inherits a `.git` **file pointing back at the shared
  repository admin directory**, so it is one careless `git checkout` away from reaching into the real
  repo — and a reviewer running even read-only git commands from inside it is operating on the shared
  admin. A clone has its own admin directory and cannot reach back. Its `origin` is a local
  filesystem path, which is harmless: the LOCAL-ONLY mandate is about the real repository, and
  nothing is ever pushed. **A reviewer found this independently and adopted the safer method on its
  own; a later one disclosed running two read-only git commands from inside a `cp -r` scratch before
  noticing.** No harm either time, but the brief was wrong, not the reviewers.
- **Say which kind of read-only you mean.** "Read-only: no edits, no commits" and "read-only, but
  reproduce these three mutations" are different instructions with different isolation requirements.
  The second one is an implementer wearing a reviewer's label.
- **Scratch PATHS need an agent-unique prefix, not just scratch trees.** Learned 2026-08-04: an
  implementer and a reviewer, both correctly using disposable `git clone` scratches, collided in the
  shared scratchpad directory — the implementer's clone failed on the reviewer's `bite3/` leftovers.
  That was the loud version. The silent versions are worse: two agents picking the same clone name
  seconds apart, one mutating and restoring the *other's* tree with a restore that looks byte-exact
  to whoever runs it; and a reused path picking up another agent's `target/`, producing a result
  that looks like a clean build of your own tree. Every brief that permits scratch copies must
  mandate a prefix unique to that agent (e.g. `impl-*`, `rev-*`) on every scratch directory AND log
  file.
- **A leg under review is FROZEN, and freeze-state changes are broadcast to EVERY active reviewer.**
  Learned 2026-08-04, three worktree-mutation incidents in one review cycle. The damaging version:
  a reviewer's clippy/typecheck ran against a tree that corresponded to no commit at all, and only
  an end-of-run `git status` re-check caught it — a reviewer who skipped that would have reported
  clean against a tree that no longer existed, indistinguishable from a real pass. Both failures
  were "reviewer holds a stale belief about the tree": once an implementer bite-checking in the
  worktree instead of a clone, once the orchestrator reopening a leg for a fix round without
  telling the reviewer the freeze had lifted.
- **Reviewers verify from a `git clone` at the named SHA, never from the live worktree.** This is
  the rule that actually saved the numbers both times the freeze failed. A clone takes the
  committed tree; the live worktree can mutate mid-run.
- **Prove the mutant COMPILED, not just that it landed in the file.** Learned 2026-08-04, three
  independent occurrences in one leg: a compile error's exit code is byte-indistinguishable from a
  clean test failure, so a bite-check whose mutation did not build reads as coverage. Two agents
  independently added the same guard — require `running 1 test` (or the equivalent) in the output
  before interpreting any exit code — and each then caught a real instance with it. Landing in the
  file is not the same as landing in the binary.
- **Acceptance parity: when a task re-earns a merged task's guarantees, diff which acceptance
  assertions each suite carries.** Learned 2026-08-04: 2.4 re-earned 2.3's no-orphan and
  kill-under-2s acceptances for PTY sessions, but the graceful-drain acceptance was silently
  dropped — every PTY teardown test spawned a wedged child, so a dead cooperative-stop chain passed
  416 green tests. A parity diff of "which `TeardownOutcome` variants does each suite assert" would
  have surfaced it in seconds. The reviewer's own post-mortem: "I validated what was in front of me
  and did not ask what was missing."

The general shape: an instruction can silently revoke an invariant stated elsewhere in the same brief.
Both agents were following their briefs correctly.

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

**Prove the mutation landed before trusting the result.** A bite-check can only conclude from a
mutation it can *prove* it applied. Two mutator attempts in the fixture leg silently no-op'd on a
quoting error and the covering test "passed" — which reads **identically** to "this guard is masked by
another." The real masking (a genuine redundant-guard finding) was only caught once the implementer
started asserting the mutation actually changed the file before running the test, and aborting when it
had not. So: after applying a mutation, assert the file differs in the way you intended; treat a
non-matching mutation as an aborted run, not as evidence.

**Two CRLF traps in this repo, both of which produce a misleading state.** These files are pure CRLF
(`core.autocrlf=true`; see the LF caveat below): `harness.mjs` 956 CRLF / 0 bare LF, `lib.rs` 809/0,
`opts.rs` 412/0, `markers.json` 85/0.

- **An LF-anchored patch silently matches nothing**, and the resulting green reads *identically* to
  "this guard is masked." Match EOL-agnostically (a universal-newline read then a `os.linesep`
  write-back works) and **abort unless the anchor matches exactly once** — a deliberately-wrong-anchor
  control run is what proves the abort fires, and it is the step most agents skip.
- **`git show <rev>:<file> > <file>` writes LF into a CRLF tree**, leaving a **phantom dirty state**: a
  tree that looks modified with no content change. It is a false positive for the
  "someone is live in this worktree" alarm — check with `git diff --quiet --ignore-cr-at-eol` before
  concluding anything. Note the blob is stored LF-normalised while checkout and `git archive` apply
  CRLF on the way out, so `git show HEAD:file` legitimately differs from the working file; `cmp`
  against the clean worktree file is the comparison that means something.

**The inverse trap: some files are pure LF, and the CRLF reflex breaks on them.** Added 2026-08-05,
found by the 2.11 review gate. **THREE** narrowly-scoped `.gitattributes` files now pin byte-evidence
fixtures to LF, so the "assume CRLF" habit is wrong for them:

- `bench/pty-revalidation/.gitattributes` — `results/captures/** -text`, `results/captures.json -text`
  (added by task 2.6, commit `c523b5d`, gate VERDICT CLEAR).
- `crates/manifoldd/tests/fixtures/casts/.gitattributes` — `*.cast -text` (added by task 2.11).
- `bench/corpus/fixtures/.gitattributes` — `** -text` (added 2026-08-05, commit `e5e33f2`, to fix the
  Windows checksum gate; see `docs/p1-step1-rulings.md`).

These files check out pure LF even though `core.autocrlf=true` and the Rust sources around them
check out CRLF. A **CRLF-anchored patch against one of them silently matches nothing** — the same
masked-guard-shaped green as the LF-on-CRLF trap above, mirrored. So: **match anchors
EOL-agnostically in BOTH directions, and abort unless the anchor matches exactly once.** The
technique itself is correct and now precedented three times — narrowly-scoped `-text` pinning for
byte-evidence fixtures, never a root-level `.gitattributes`. A per-directory attributes file governs
only its own subtree.

> [!warning] This paragraph went stale, and then its COPIES went stale — that is the real lesson
> It previously said "two" files and "neither of these can reach `bench/corpus`" — then `e5e33f2`
> added a third whose subtree **is** `bench/corpus`. **A section warning about stale EOL assumptions
> carried a stale enumeration.** Found by a docs-staleness sweep, not by anyone working in the area.
>
> **The worse half: correcting this paragraph did not correct the five copies of it.** The
> orchestrator had pasted this warning into brief after brief, so the stale count had propagated to
> `p2-task-2.8-review-gate.md`, `p2-task-2.8-mechanical-prepass.md`, `p2-task-2.8-diff-since-mark.md`,
> `p1-gap20-truncate-allocation.md` and `RESUME-2026-08-05.md` §6 — **three of them written the same
> evening, by copying this text before it was fixed.** One was a review-gate brief queued to be handed
> to a real reviewer with the wrong count baked in. Fixing the original silently left every copy
> wrong, and copies carry no signal that they are copies.
>
> **Two rules, and the second is the load-bearing one:**
> 1. Any list of "the N places where X is true" is a maintenance liability. When you add an N+1th,
>    grep for the count.
> 2. **A brief should REFERENCE this file, not restate it.** Restating guidance duplicates its
>    staleness into documents nobody will think to update, and a brief is exactly the kind of document
>    an agent acts on without cross-checking. The five sites above are now count-free pointers back
>    here. **This file is the single source of truth for the EOL trap; `git ls-files "*.gitattributes"`
>    settles the list in one command.**

**A fourth EOL gotcha, learned applying `e5e33f2`: adding a `.gitattributes` does NOT repair an
existing checkout.** `git checkout -- <path>` is a **no-op** — git's stat cache still considers the
files unmodified, so nothing is re-materialized, the worktree stays CRLF, and the gate keeps failing
exactly as before the fix. A **fresh clone or a new `git worktree add` is correct automatically**
(both verified). For an existing worktree: delete the tracked files, then `git checkout -- <path>` to
re-materialize them under the new attributes.

**A fifth EOL gotcha, learned 2026-08-06 on the 2.9a fix round — EOL is a PER-FILE property, and the
instrument most people reach for to measure it is unreliable.** Two failures, one on top of the other:

- **A single directory can hold both.** In `daemon/spikes/input-state-2.9a/`, measured at the byte
  level: `analyze.mjs` is **CRLF 576/0** while `bite.mjs` (**0/361**) and `arms.mjs` (**0/269**) are
  pure LF — no `.gitattributes` involved, and the CRLF file sits beside the LF ones. Any
  per-directory or per-leg assumption is wrong by construction. **Measure the file you are about to
  patch, not its neighbours.**
- **A shell `grep -c $'\r$'` census reported all four files as CRLF, and was WRONG on three of
  them.** The implementer caught it only by re-counting bytes. So the census instrument and the thing
  it measures fail in the same direction: a wrong census produces an anchor that silently matches
  nothing, which reads exactly like a masked guard. **Only a byte-level count settles EOL** — read
  the bytes and count `0x0A` preceded by `0x0D` versus bare. This is §7 wearing yet another hat: the
  measuring apparatus succeeded, so its answer looked trustworthy.

**And the orchestrator-facing half, which is the more embarrassing one:** the brief that dispatched
that fix round asserted "this leg's files are largely **LF**" — a restatement of EOL state, made by
the orchestrator, that was **wrong for the one file the implementer had to patch most heavily**. Had
the implementer trusted it instead of measuring, the anchors would have no-op'd and the round would
have produced a confident green having changed nothing. This is precisely the failure this section
already warns about one level up: **a brief must REFERENCE this file, not restate it** — and
restating a *measurement* is worse than restating guidance, because a measurement is per-file, and
per-file facts go stale the moment the brief is reused. The correct brief sentence is "measure EOL
per file before anchoring; see `agent-workflow.md` §6." Nothing more specific is safe to write down.

**A sixth EOL gotcha, and this one is the TOOLING, not the repo — learned 2026-08-06 on the 2.8 fix
round.** The harness `Edit` tool **can silently rewrite a CRLF file to pure LF.** No warning, no
failure; the edit you asked for is applied correctly and every other line in the file is changed
underneath it.

> [!warning] CORRECTED the same day — this paragraph said "silently rewrites", and that OVERCLAIMED
> It was written from one real occurrence (`diff.rs` and `diff/tests.rs`, caught and reverted by the
> implementer). Later the same day the orchestrator edited `docs/p1-step1-rulings.md` — **pure CRLF,
> 2111/0** — with the same tool and measured it afterwards: **still 2111/0, CRLF preserved.** So the
> conversion is real but **NOT universal**, and a rule phrased as "the tool always converts" would
> have been falsified the first time anyone checked. The behaviour is not predictable from the tool
> alone.
>
> **The rule that survives is the one that does not depend on knowing when it happens: measure the
> EOL at the byte level AFTER every edit, on every file, and convert back if it moved.** That rule
> was what caught both the occurrence and this correction. Recorded rather than quietly fixed,
> because a §6 entry that overclaims is exactly the failure §6 exists to catch — and this file has
> now gone stale about itself twice (see the `.gitattributes` count warning above). The implementer caught it, converted both files back, and verified — `diff.rs` and
`diff/tests.rs` are pure CRLF (287/0 and 367/0) at the leg tip, with
`git diff --quiet --ignore-cr-at-eol` clean.

Two consequences, and the second is the nastier one:

- **A one-line edit becomes a whole-file diff.** Review scope explodes, and a genuine one-line change
  hides inside hundreds of EOL-only hunks — the same camouflage the fmt-residue incident produced.
- **Checksums stop being comparable across a tool boundary.** The 2.8 reviewer's `diff.rs` md5 did
  NOT match the implementer's at the same SHA `ff1d497`, purely from this. **That is not tampering
  and must not be read as tampering** — but a future round comparing checksums across a clone
  boundary, which §6 otherwise encourages as a restore-verification, would conclude exactly that. If
  two agents' checksums disagree at an identical SHA, **check EOL before alleging anything**; the
  authority is `git diff --quiet --ignore-cr-at-eol`, not the hash.

**A seventh, and it is a rule about WHERE a proof is run, not about EOL as such — found 2026-08-06 by
the orchestrator verifying a merge-blocking claim instead of trusting it.** An implementer closed a
condition requiring committed artifacts to be regenerable, and proved it with `git status` empty after
running the generators. The proof was **true in its worktree and false in every fresh checkout.** Its
generators write pure LF; the artifacts check out CRLF under `core.autocrlf=true` with no
`.gitattributes` governing them. In the implementer's tree the generators had *already* written the LF
versions before the status was taken, so it was legitimately clean **there**. In a fresh clone the
first regeneration dirties all three files — and a fresh clone is what every new agent, new machine
and CI run starts from. Content was flawless: `git diff --quiet --ignore-cr-at-eol` exited 0.

**The general rule: an idempotence, regeneration or round-trip proof MUST be run in a fresh checkout,
never in the tree where the generator has already run** — otherwise the generator's own prior output
is what makes the proof pass. This is §7 again, in its purest form: the thing proving the property is
not independent of the thing under test, it *is* a leftover of the thing under test. And note which
side caught it — the claim was checked by re-running it in a clone, which is the same
verify-from-a-clone rule reviewers already follow, applied to a claim rather than to a tree.

Two consequences worth stating, because the damage is not the dirty status itself:
- A dirty tree after the documented flow is a **false positive on the "someone is live in this
  worktree" alarm** this section already warns about.
- The next agent follows the documented steps, sees modified artifacts, runs `git add -A`, and commits
  a whole-file EOL flip — the same camouflage the fmt-residue incident produced.

The fix is the precedented one: a **narrowly-scoped** `.gitattributes` pinning byte-evidence artifacts
to LF, never a root-level one. And verify it **positively** with `git check-attr -a` on each file — a
clean `git status` is also what a `.gitattributes` matching nothing produces.

So: after any `Edit` on a CRLF file, re-measure the EOL at the byte level and convert back before
committing. Prefer a patcher that reads universal-newline and writes back in the file's original EOL
(the 2.9a round's did this per file and aborted unless its anchor matched exactly once). And note the
grim symmetry with the fifth gotcha: there, the *census instrument* lied about EOL; here, the *edit
instrument* changes it. The file's line endings cannot be trusted from either end of the operation —
measure bytes before, measure bytes after.

**A checksum match after restoring is NOT that proof.** This is the trap, and it is a good one: if the
mutation never landed, the post-restore checksum matches the original *for exactly that reason*. The
two cases — "mutated, tested, restored cleanly" and "never mutated at all" — produce byte-identical
evidence at the end. Only a **positive assertion taken before the test runs** distinguishes them:
print the changed line, diff the file, or grep for the new literal, and abort if it does not match.

This is not a rare slip. **Four instances occurred in one day across two independent agents** — a
path-mangled write (`/c/Users/…` → `C:\c\Users\…`, ENOENT, test green), an anchor matching the wrong
occurrence of a literal (`opts.rs:98`, the name mapping, instead of `:130`, the threshold — test
green), and two quoting failures in the other agent's mutator. Every one produced a green that reads
exactly like "this guard is masked by another."

This is §7's question wearing another hat — an empty result and a broken instrument look identical.
It applies with double force to a *reviewer* reproducing someone else's bite-check: reproducing from a
stale or mis-quoted snapshot yields the same green, and the reviewer would report the implementer's
bite-check as unreproducible when the mutation simply never landed.

**The worse concurrency hazard is not a lost edit — it is a stolen one.** A lost uncommitted edit is
visible; someone notices it missing. The reverse is silent: a second agent mutating a file while the
first is staging means the mutation lands in the *first* agent's commit and ships as if they wrote it.
`git add -A <dir>` makes this a matter of timing alone. The cheap audit, if an implementer has a
category of file it never intentionally touched (here: no `src/` edits all leg), is
`git diff <base> --stat -- <those paths>` — any residue shows immediately. Empty means no mutation
leaked into any commit.

**A mutation's failure mode can be a HANG, not a red test.** Added 2026-08-05, found by the 2.8
mechanical pre-pass. Every other trap in this section produces *a green that should be red*; this one
produces neither colour. Removing a `return` from inside `diff_since_mark`'s replay loop left
`pos`/`rest` unadvanced with no `break`/`continue`, and `cargo test` **hung** rather than failing. The
agent killed it, confirmed no orphaned `cargo`/test processes, restored from its pristine copy and
checksum-verified.

So: **when mutating a loop, removing a `return`/`break`/`continue` is a control-flow change, not a
value change.** Expect a hang, bound it with a timeout you set deliberately, and interpret the timeout
as an aborted run — not as a kill and not as a pass. This compounds with §6.1's load-flaky rule: a
hang is already something this build has learned to mistrust for unrelated reasons, so an unbounded
mutation hang is ambiguous in both directions at once.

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

A sibling shape, learned 2026-08-04 (the 2.4 consumer-exit leak): **when two mechanisms produce the
same end state, a test on the end state cannot distinguish them, and the weaker mechanism can rot
silently.** Force-kill and cooperative-exit both leave zero processes, so "no orphan" stayed green
while cooperative stop was completely dead and every PTY session rode the grace window. The
instrument has to distinguish *which* mechanism ran (assert `Graceful` vs `Forced`, not just "gone").
Pairs with the acceptance-parity rule in §2.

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

**Verify before REVERTING to a claim, as much as before adopting one.** The orchestrator handed an
implementer a wrong framing (that two stages enforced per-line width discipline, when only one does —
the other is a paragraph-boundary rule) and told it this beat its own wording. It aligned without
opening the function. When the reviewer refuted the framing, the implementer did **not** simply flip
back to its original text; it read the source first, and then said why:

> "My original wording was right by *instinct*; I had not verified `block_start`'s conditions either.
> When you offered a better-sounding version I aligned to it without opening the function — the same
> 'plausible mechanism, no measurement' move that produced the original wrong root cause. **Being right
> for an unverified reason is not a defence.**"

That is the correct standard, and note the stakes were not cosmetic: an implementer told there were
two *width* precedents would plausibly mirror the wrong one and add a blank-stop rule, which in the
payload at issue would not have excluded the offending line at all. **The fix would not have worked.**

A corollary for the orchestrator: a framing that feels more elegant than the one it replaces deserves
*more* scrutiny, not less. Two false claims reached a gate document this way in a single session, both
because the better-sounding version went in unverified.

**Prove the before-state; don't read it off the `if`-chain.** After adding a guard, it is not enough to
show the guard fires. Disable **only the new guard**, keep the triggering condition, and confirm the
old behaviour actually was what you claimed it was. One implementer did exactly this after adding a
zero-scored branch — mutation A retuned the constants (the guard's *loud* path fired, never reaching
the new branch), B proved the new branch fires on the genuinely silent case, and C disabled only the
branch to show the prior state really was a bare `PASS`. Its own note: *"I would not have run C a week
ago"* — added only after an anchor mixup had produced a false negative the round before.

---

## 9. Cost and destructive-action discipline

- The benchmark harness drives **real `claude -p` invocations, which cost real money.** A full sweep
  is dozens of invocations over multiple hours. **Never let a subagent run one.** Tell it to build,
  smoke-validate at N=1, and report the projected cost before anyone funds a full run.
- Always set `MANIFOLD_HOME` to a scratch dir in tests and harnesses. The bench harness *throws* if a
  config would read the owner's real store — keep that guard.
- Never `push`, never add a remote, never `claude mcp remove` (it deletes config and OAuth tokens —
  use `/mcp disable`).
- Beware bash double-quoted strings containing backticks when patching files: one session silently
  command-substituted three phrases out of a JSON manifest. Use a quoted heredoc, and re-read the
  result rather than trusting the edit.
- **Never read a verdict through a pipe.** `cmd | tail -N` reports the *pipe's* exit status, not the
  command's, and truncates the evidence besides. Both bit the orchestrator in one session: a
  `cargo test --workspace | tail -30` that appeared to show 129 tests instead of 322 (only the last
  binary's line survived), and a `node harness.mjs | tail -30` that reported `EXIT=0` for a harness
  that genuinely exits 1 — which would have contradicted a ruling made three hours earlier. Redirect
  to a file, capture `$?` on the bare command, then grep the file. This is §7 again in shell clothing:
  the instrument reported success because the *measuring apparatus* succeeded.

---

## 10. Dispatch template

```
You are implementing <task>. Work ONLY in the git worktree <path>, branch <branch>, tip <sha>.
cd there and stay. Do NOT touch any other worktree.

Build env: export PATH="$HOME/.cargo/bin:$PATH". Baseline: <N> tests / 0 failed, clippy clean.

Committing to this branch is expected. Do not push or merge — that's the orchestrator's job.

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
