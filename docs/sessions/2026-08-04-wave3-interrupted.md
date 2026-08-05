# Session 2026-08-04 (cont.) — Wave 3 dispatched, interrupted by the org spend limit

Orchestrator session (Fable). Three concurrent implementers on 2.7 / 2.9a / 2.11; the session
halted when the org's monthly Claude spend limit killed the reviewer mid-gate and two
implementers mid-task. **All state preserved; `docs/RESUME-2026-08-04.md` is the continuation
document.**

## What completed before the halt

- **2.7 OSC133: DONE at `ec5d56c`** with a delivered report (full summary in the RESUME §3):
  hardened acceptance, 14/14 bite battery, split-at-any-offset, and the PowerShell decision
  promoted to SUPPORT NOW on measured evidence. Gate was dispatched and died mid-run.
- **2.11 recorder: implementation self-committed at `e052737`**, no report — completeness unknown.
- **2.9a input-state spike: partial, unreported** — work preserved by an orchestrator WIP commit.

## Incidents worth the record

1. **A redundant-dispatch collision on 2.7**: a previously-released agent was pulled into the
   lane, found the live implementer's 39 KB of uncommitted work, and stopped ONE tool call short
   of overwriting it — the §2 stolen-edit hazard defeated by the read-before-write discipline. It
   snapshotted the files, disclosed its one target/ write, produced transferable spec findings
   (the synthesized-C fact, negative exit codes, the leading-orphan-D arithmetic — all absorbed
   into 2.7's implementation), and stood down on order. Lesson: **task ownership must be explicit
   at creation; released agents + open task entries can produce redundant dispatches.**
2. **Uncommitted-work exposure**: the collision and the spend-limit deaths both showed the same
   surface — long-running implementers holding large uncommitted diffs. The RESUME's WIP commits
   (`b97f6f8`, `fd2d898`) are labeled UNREVIEWED and attribute exactly what is known about each.
   Candidate rule for the workflow doc: **implementers commit WIP at least at every report
   boundary.**
3. **`cargo fmt` hazards** (from the 2.7 report): the baseline is not fmt-clean (`ipc.rs:194`,
   pre-existing), and rustfmt on `lib.rs` follows submodules into unowned files — an implementer
   told to "run cargo fmt" is being told to edit outside its ownership. Never instruct it;
   format individual files and check `git status` after.

## Resume

`docs/RESUME-2026-08-04.md` §4 is the ordered sequence. Nothing below the spend limit blocks it.
