# Native macOS backend verification — 2026-11-09

Status: APPROVED — independent runtime/static verification and meaningful native mutation checks complete. Owner resumed implementation on 2026-11-09. Native backend is not the complete application.

## Independently observed snapshot

Commit 3b3ef06d7b29712d4833fe47e86d75d478092fb7, separate external clone .storage/review-macos. Source clean before and after. Independent reviewer observed 5 native safety/lifecycle unit tests, 10 macos_pty integration tests, 13 monitors_2_10 integration tests: 28 passed, 0 failed. All commands exited 0. All-targets Clippy passed with only pre-existing clippy::nonminimal_bool allowed. Static review found no actionable defects. Reviewer verdict APPROVE within documented backend limits.

Logs in external root .storage/logs/rev-mac-runtime-20261109-{unit,pty,monitors,clippy}.log. Commands run sequentially through the clone launcher with --offline --locked and --test-threads=1; Clippy uses -D warnings -A clippy::nonminimal_bool. See RESUME-2026-11-07.md for exact commands.

## Mutation verification in progress

Separate clone .storage/macos-pty-bites. Initial compiled intended failures reported for resize, I/O cancellation, session-job cleanup and retired identity, with byte-exact restoration. Repaired runner is undergoing separate review. Existing immediate-exit tail test passed with the drain wait disabled, so it does not independently discriminate that wait. Minimal deterministic drain unit coverage is being developed in scratch before native gate closure. No false mutation pass is claimed.

## Limits

No containment of deliberate setsid escapes or daemon-crash cleanup. Drain remains bounded. Permanent cleanup failures explicitly report that jobs may remain. Startup monitor delivery and daemon input/output/resize IPC/MCP controls remain unfinished. Windows work and whole-workspace validation are deferred. No pushes or merges.

## Final native gate

Six native mutations compiled and executed exactly one intended test before failing the expected assertion: resize, I/O cancellation, session-job cleanup, retired identity, controlled drain wait and bounded drain deadline. No run timed out. Each mutation was restored byte-exactly. The job-cleanup matcher was tightened and that RED repeated; owned background-job fallback cleanup was positively logged.

The old immediate-exit drain test survived removal of the wait, which exposed a coverage gap. Two controlled-reader native tests now discriminate completion and deadline separately, with reader/writer/tap closure verified before failure. Frozen patch SHA256 ab5fbc560419fdf0467d752917f4417eff40e55bcd45879bb82b8c1103eea5b6; independent clone .storage/rev-mac-drain-20261109 ran both tests: 2 passed, 0 failed, exit 0, reviewer APPROVE. Test-only commit de590b4e1da8b2193d2a87ac9337b024f180dc70 transferred the exact patch to active source; implementer also observed 2/0. Prior 28 independent native tests and lint evidence remain unchanged; 30 independent passing tests cover the native checkpoint plus added test patch.

Runner completed-run assertion evidence is reviewed and accepted. Arbitrary-timeout descendant cleanup is NOT independently approved: a timeout must abort/quarantine the runner and require an owned-process audit, never count as a killed mutation or permit blind continuation. No timeout occurred in the accepted evidence. Native approval does not claim full reusable-runner containment.

Startup implementation released after this gate, using docs/briefs/2026-11-09-macos-startup-capture.md and the reader-gate plan. Native backend approval is distinct from application completion.
