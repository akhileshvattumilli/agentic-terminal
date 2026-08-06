# Wave 3 record — 2026-08-05: 2.7 and 2.11 merged, 2.9a mechanically verified

Session resumed from `RESUME-2026-08-04.md` (spend limit), hit the spend limit again mid-session,
recovered by dropping to models that still ran, and finished with **two of three Wave 3 legs merged
and verified**.

## Outcome

| | |
|---|---|
| Trunk at start | `p1-l2-mcp`, **442 / 0 / 4** workspace, **98 / 0 / 3** fault-injection (both orchestrator-measured, not inherited) |
| Trunk at end | **501 / 0 / 8** workspace, **157 / 0 / 7** fault-injection, clippy 0 warnings both configs |
| 2.7 OSC133 | **MERGED** at `8b39272`, gate APPROVE |
| 2.11 recorder | **MERGED** at `eccf724`, gate APPROVE |
| 2.9a input-state | Mechanically verified, **judgment half reserved** |

Every added test is accounted for: +17 from 2.11, +42 from 2.7. Both post-merge configs matched
their predicted arithmetic exactly on the first attempt. **The combined run was the first time the
two legs were ever compiled together** — each had only been verified in isolation, on separate
branches, by separate agents.

The `lib.rs` conflict was the pure module-list union the roadmap predicted; resolved alphabetically
to match the file's existing convention. Ancestry for both legs confirmed with
`git merge-base --is-ancestor`, never trusted from merge output.

## What the gates bought

**2.11 took five rounds. It was committed, compiling, and green at round one.** Each later round
found what the previous missed: an unperformed player-replay check; two masked guards; seven
uncovered validator branches; and finally a load-bearing property asserted in prose but enforced by
nothing.

**2.7 took three rounds.** The decisive moment: a reviewer gutted `Provenance::check`'s
required-fields list to `"captured" => &[]` and the full suite still passed 5/0 exit 0. That guard
had never once been observed to fire, despite a commit message claiming per-branch bite-checks. It
now dies under exactly that mutation.

Neither defect was a style issue. Neither would have been caught by running the tests.

## Rulings made

1. **Fix, don't weaken the claim — twice.** 2.11's validator doc-comment said "one case per
   rejecting branch: a branch with no case in it is a guard nobody has proven fires." Seven branches
   had no case; three had two. The reviewer offered "add the cases OR soften the comment." Ruled
   ADD, because that sentence *is* the discipline and editing it down to match a shortfall would
   institutionalize what the discipline exists to prevent. The same ruling was made again when the
   single-complaint property turned out to be unenforced: **an unenforced proof is not a proof.**
2. **Merge order relaxed deliberately.** The roadmap said 2.7 first; that ordering exists for
   conflict convenience, not correctness, and 2.11's recorder has no dependency on 2.7's types
   (`note_marker` takes `&str`, confirmed at its gate). 2.11 merged first rather than being blocked
   behind an unapproved leg. One leg conflicts on `lib.rs` either way.
3. **2.9a's gate was SPLIT rather than downgraded.** With the usual reviewer tier unavailable, a
   Sonnet agent ran everything *checkable* and was explicitly forbidden from rendering a feasibility
   verdict; the four judgment questions were reserved with their evidence pre-gathered. A shallow
   verdict on a finding that shapes 2.9b's design is worse than no verdict.
4. **Carry-reorder accepted** on the reviewer's sharper bound (below), no code change.

## Method findings — several belong in `agent-workflow.md`

1. **Load-flaky teardown tests.** `daemon_2_3`'s drain path produced a bogus
   `3138903 ms [release timed out]` while several agents built concurrently; 10/10 in isolation.
   **Rule: re-run a suspect binary in isolation before reporting a teardown/drain failure.**
2. **A brief can carry an UNEXECUTABLE check.** The inherited 2.7 checklist said "verify no residue
   in the 6 files the fmt incident touched" — that list was never recorded anywhere. The reviewer
   correctly asked; it was replaced with a superset needing no list (sweep the whole leg diff for
   formatting-only hunks). **Rule: a checklist item naming a prior artifact must cite where that
   artifact is written down.**
3. **Agent death is survivable if isolation held.** A reviewer died mid-gate on an API error;
   because it used a prefixed clone and prefixed logs, the leg was untouched AND its four
   measurement logs were readable from disk, recovering a gate item for free.
4. **An implementer can go permanently silent.** 2.7's implementer committed and then idled three
   times across two direct requests without ever reporting. The gate proceeded because reviewers
   measure their own numbers — but the *reasoning* for dropping the dead agent's health API is now
   unrecorded, making the reviewer's independent judgment load-bearing rather than corroborating.
   (It ruled the drop correct.)
5. **Scratch location must be pinned, not just prefixed.** A brief required an agent-unique prefix
   but not a *location*; the implementer wrote a verification clone and four logs directly into the
   TRUNK worktree — five untracked files one `git add -A` from being committed. Mitigated via the
   repo's local exclude. **Rule: briefs must pin the scratch DIRECTORY, not only the prefix.**
   Corollary found while fixing it: `agentic-terminal-p1` is a linked worktree, so its `.git` is a
   FILE — resolve the admin path with `git rev-parse --git-path`, never by assuming `.git/`.
6. **When a residue check and the diff disagree, the diff is the authority and the grep is the
   broken instrument.** An implementer's residue grep reported a mutant still present; false alarm,
   because the literal it searched for is a legitimate committed case from an earlier round and the
   real mutant was a *combination*. It caught this only because `git diff --quiet` disagreed. **The
   next reviewer adopted the rule unprompted for its own cleanup check** — the lesson propagated
   between agents without the orchestrator carrying it.
7. **Floors are the recurring form of the absence pattern** — *a bound the thing under test can fall
   a long way without crossing*. An implementer reported three absence-shaped sites closed, then the
   pattern recurred immediately in code it had just written (`ok(events.length >= 10)` in its own
   replay harness). It volunteered this rather than hiding it.
8. **Reviewers can sharpen a bound, not only object to it.** 2.11 disclosed its carry-reorder as
   "sub-millisecond, correct in aggregate". The reviewer proved the stronger claim: **OSC133
   envelope bytes are ASCII escape sequences and are therefore never held in the UTF-8 carry**, so a
   marker can never jump ahead of the output that *semantically* triggered it — only ahead of an
   unrelated in-flight display glyph.
9. **Haiku survived the spend limit that killed Opus/Fable agents; Sonnet did too.** All
   state-preservation and both fix/verification rounds after the limit ran on lower tiers.
   Scope work to the tier, and say so in the brief.
10. **The measuring apparatus fails as success.** A post-merge clippy chain reported exit 1 — from
    its own final `grep -c` finding ZERO warnings, which was the desired result. §9's
    "never read a verdict through a pipe" in another costume, this time in the orchestrator's shell.
11. **MAX_PATH.** A scratch clone's default `target/` path hit 270 chars (Windows limit 260) and
    failed with `LNK1104` on all three dependency build scripts. Fix: a short `CARGO_TARGET_DIR`.
12. **`agent-workflow.md` §6 was stale and is corrected** (commit `fcf3ac2`). It claimed the repo had
    no `.gitattributes`; two scoped ones exist (2.6's pty-revalidation captures, 2.11's cast
    fixtures) pinning byte-evidence files to LF. **There is now an INVERSE trap** — a CRLF-anchored
    patch against those LF files silently matches nothing, the same masked-guard-shaped green,
    mirrored.
13. **An agent can do the work, leave it UNCOMMITTED, and go idle reporting nothing.** A scribe
    applied a correct set of edits to `RESUME-2026-08-05.md` and never committed them; it then
    emitted an idle notification with no report, which is indistinguishable from success. The
    orchestrator caught it only by grepping and finding the file `M` in `git status`.
    **Rule: verify the COMMITTED BLOB (`git show HEAD:<path> | grep ...`), not the working file.**
    A working file can contain content that is not in any commit, and every downstream reader —
    including the next session — sees only the commit.
14. **The phantom-dirty EOL state showed up for real, and it inverts two signals at once.** While
    committing the above, `git status` reported the file MODIFIED while
    `git diff --stat <path>` reported NOTHING. Trusting `git diff` alone would have concluded there
    was nothing to record; trusting the idle notification alone would have concluded it was already
    recorded. **Both signals were individually misleading and pointed opposite ways.** Only
    `git show HEAD:<path>` settled it — the commit was real and added 62 lines. This is §6's
    phantom-dirty trap (`core.autocrlf=true` with LF-written content) observed in the
    orchestrator's own hands rather than an agent's, and it is the reason the rule above is stated
    as *read the blob*, not *read the diff*.

## Three things agents did unprompted, worth imitating

- **2.9a retracted a claim it inherited** (the dead agent's "byte-identical across 3 runs" held on
  one pass and no other), then noticed that a *downstream recommendation's justification* depended
  on the very claim it had just withdrawn, and fixed that too (`9145584`).
- **2.11 factored out `HEADER_LINE`** after realizing three of its new cases replace line 1 wholesale
  and `concat!` cannot be spliced — so the constant and the fixture could silently drift, after which
  those cases would `replacen` nothing and pass for entirely the wrong reason. It added a
  `starts_with` pin. That is the same failure mode the finding was about, one level up in the
  fixture machinery.
- **2.11 verified its new `.gitignore` with `git check-ignore -v`** rather than by observing a clean
  `git status` — explicitly because a clean status is also what a `.gitignore` matching nothing
  produces.

## What remains

2.9a's four reserved judgment questions (see `RESUME-2026-08-05.md` §4 and the task ledger), then
the convergence chain **2.8 → 2.9b → 2.10 → 2.12 → 2.14**. Owner decision 4 (the PowerShell profile
snippet) now gates behavior in TWO tasks, not one: 2.9b's detector loses its top layer without it,
and 2.8's diff-since-mark has no output span to anchor on that shell until it ships.
