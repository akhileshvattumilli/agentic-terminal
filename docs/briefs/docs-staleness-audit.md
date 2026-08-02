# Docs staleness audit — find claims the repo has outgrown

This repo's decisions live in `docs/`, not in code comments. That makes a **stale doc a live hazard**,
and it has already cost this build twice:

- `agent-workflow.md` §6 asserted the repo had **no** `.gitattributes`. Two scoped ones existed. The
  correction (`fcf3ac2`) also had to add an *inverse* trap nobody had considered.
- A task brief carried the checklist item *"verify no residue in the 6 files the fmt incident
  touched"* — **that file list was never recorded anywhere.** Rulings, sessions and briefs were all
  grepped and it did not exist, so the item was unexecutable. The rule that came out of it:
  **a checklist item naming a prior artifact must cite where that artifact is written down.**

You are sweeping for more of both shapes.

## 0. Hard constraints

- **READ-ONLY. You produce a findings report and change NOTHING.** No edits, no commits, no new
  files. The orchestrator decides what gets corrected — several "stale" claims will turn out to be
  deliberate history that must not be rewritten.
- **Do NOT run any build, test, `cargo`, or `node` command.** Another agent is compiling and running
  timing-sensitive suites right now; concurrent compilation has produced false test failures on this
  build. **Your job needs no execution at all.** If you think you need to run something, report that
  as an open question instead.
- Repo is LOCAL-ONLY: no remotes. Never push. Never run `claude -p`.
- **`cwd does not persist between tool calls.`** Use absolute paths and `git -C <abs>`.
- Work from `C:\Users\dev\agentic-terminal-p1` (branch `p1-l2-mcp`). **Do not read from or
  write to** `~/agentic-terminal-p1-gap20`, `~/agentic-terminal-p2-diff`, or
  `~/agentic-terminal-p2-instate` — the last two are FROZEN legs under review.

## 1. Scope

Everything under `docs/`, with these as the highest-value targets:

- `docs/agent-workflow.md`
- `docs/p1-open-decisions.md`, `docs/p2-open-decisions.md`, `docs/p1-step1-rulings.md`
- `docs/briefs/**`
- `docs/roadmap/**` (`phase-2-session-daemon.md` especially — task checkboxes vs reality)
- `docs/p1-gate.md`, `docs/p0-gate.md`, `docs/spec.md`, `docs/HANDOFF-p1.md`, `docs/NEXT-STEPS.md`

`docs/sessions/**` and `docs/RESUME-*.md` are **historical records**. A superseded statement there is
correct-as-history and is **NOT** a finding — unless a *current* document points at it as live
guidance.

## 2. What counts as a finding

**A. Contradicted by the repo as it stands today.** A doc asserts something checkable — a file exists
or doesn't, a count, a SHA, a path, a config value, a test name — and the repo says otherwise. Verify
with `Read`/`Grep`/`git -C ... log`/`git -C ... show`, and **cite what you checked**.

**B. Unexecutable instruction.** A brief or checklist tells someone to verify something against an
artifact that is not written down anywhere, or references a doc/section/path that does not exist.
Grep for the artifact before declaring it missing, and say where you looked.

**C. Internal contradiction.** Two current docs state incompatible things, or one document
contradicts itself across sections. Report both locations.

**D. Stale status.** A task, gap or decision described as open that is in fact resolved and committed,
or vice versa. **Check these specifically — they changed on 2026-08-05 and not every reference was
updated:**
- Tasks **2.7** and **2.11** are **MERGED**.
- Task **2.8** is implemented at `ff1d497`, **not merged**, gate pending.
- Task **2.9a** is implemented at `9145584`, **not merged**, gate never ran.
- **Owner decision 4** (PowerShell snippet) is **RESOLVED** — `docs/p2-open-decisions.md` §1.
- The **`bench/corpus` Windows checksum gate is FIXED** (`e5e33f2`) — a scoped
  `bench/corpus/fixtures/.gitattributes`. Any doc still calling it unpassable, or still describing it
  as an open owner decision, is stale. **`docs/p1-step1-rulings.md` deliberately retains the original
  text under a "RESOLVED" banner — that is intentional, not a finding.**
- **Gap 20** (`truncate.rs:197`) is **still open**, now being worked on branch
  `leg/p1-gap20-truncate`.

**E. Cross-reference rot.** A `§`-reference, file path, line number, or SHA that no longer resolves.
Line numbers drift legitimately — only report one if it points somewhere clearly wrong, and say what
is actually there now.

## 3. What is NOT a finding — do not report these

- Prose style, tone, formatting, heading levels, table alignment, typos.
- Anything in `docs/sessions/**` or `RESUME-*.md` that is simply superseded by later events.
- Text explicitly retained as history under a "superseded", "original text", or "retained as the
  record" banner. **This repo deliberately keeps wrong-at-the-time text visible** so a reader can see
  what was believed and when. Rewriting it would destroy the record.
- Roadmap checkboxes still unticked for work that is implemented-but-unmerged. That is **accurate** —
  nothing merges here unreviewed.
- Anything requiring a build or test run to confirm. Report it as an open question instead.

## 4. Method

Prefer `Grep` over reading whole files; this is a lot of text and you have a budget. When a claim is
checkable in one command, check it — **do not reason from plausibility.** This build's recurring
lesson is that a better-sounding claim deserves *more* scrutiny, not less: two false claims reached a
gate document in one session because the more elegant version went in unverified.

When a check and your expectation disagree, **the repo is the authority.** And when a grep result and
`git diff` disagree, the diff is the authority and the grep is the broken instrument.

## 5. Report

A single ranked table, worst first:

| severity | file:line | class (A–E) | the claim as written | what the repo actually says | what you ran to check |
|---|---|---|---|---|---|

Severity: **HIGH** = would cause someone to do the wrong thing (an unexecutable check, a wrong
merge/branch state, a contradicted rule). **MEDIUM** = misleading but self-correcting on contact.
**LOW** = cosmetic-but-wrong cross-reference.

Then:
1. **Ambiguous cases** — things that look stale but might be deliberate history. **Do not resolve
   these yourself**; list them for the orchestrator with your reasoning both ways.
2. **Open questions you could not settle without running something.**
3. **Where you looked and found nothing** — an explicit list. A silent gap reads as coverage, and on
   this build "swept these N places, found none" is a real result worth reporting.

**It is always OK to stop and escalate.** Bad work is worse than no work. If the scope is larger than
your budget, **say so and report what you covered** rather than thinning the checks across everything.
