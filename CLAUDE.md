# CLAUDE.md — project rules for this repo

## All documentation lives in this repo

Session logs go in `docs/sessions/`, task briefs in `docs/briefs/`, review-gate records in
`docs/reviews/`. Don't split project documentation across other stores — this repo is the single
source of truth for its own history.

## Contributing

This repo is public. Normal GitHub etiquette applies: branch before committing non-trivial changes,
open a PR, and let review gates run before merging. See `docs/agent-workflow.md` for how review
gates and subagent-driven legs work on this project.

## Where to start

Read the **newest** `docs/RESUME-*.md` (they are date-stamped, so sort by filename). It supersedes
every earlier one and carries the exact per-leg state and the resume sequence.

Read `docs/agent-workflow.md` before dispatching any subagent.

Phase 2 decisions live in `docs/p2-open-decisions.md`; Phase 1's in `docs/p1-open-decisions.md`.

> [!note] Why there is no status summary or version number here
> This section used to name a specific RESUME file and repeat its status inline. Both went stale —
> a docs sweep on 2026-08-05 found it still pointing at a superseded file and still describing two
> merged tasks as in-flight, in the one document loaded first in every session. A RESUME is
> superseded roughly daily, so **duplicating state here guarantees it is wrong.** Point at the
> newest; never restate what it says.
