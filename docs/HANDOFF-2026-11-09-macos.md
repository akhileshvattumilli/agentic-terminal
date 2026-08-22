# Agentic Terminal — macOS handoff

**Status: PAUSED. Resume implementation and validation only when the owner explicitly requests it.**

Checkpoint: **November 9, 2026, 16:51 CST**. This document supersedes the November 7 handoff for current status. The full application is unfinished.

## Read this first

- The native macOS terminal backend has passed independent review, runtime checks, and meaningful mutation checks.
- Startup prompt/output capture is being repaired. Those changes are **uncommitted, unreviewed, and not approved**.
- **Before further validation or a startup commit, remove the implementer’s formatting residue:** `unix.rs` and `windows.rs` were converted from CRLF to LF and contain unrelated formatting changes; `input_state.rs` contains three unrelated formatting hunks. Preserve the actual startup changes and tests. Do not reset or replace whole files.
- All agents and test work stopped at the owner’s pause. No continuation is scheduled. At pause, agents reported no known live test-owned processes.

## Priority and storage

Deliver a working **macOS version first**. Windows implementation, packaging, and validation are deferred.

All project work must remain beneath:

`/Volumes/External 256/Projects/Agentic Terminal/`

This includes source, Git, worktrees, documentation, dependencies, builds, caches, temporary files, logs, shell history, and test data. Verify the external volume is mounted, writable, and has enough space before writing. Never create a replacement directory under an unmounted volume or fall back to internal storage. About 206 GiB was free when this handoff was prepared.

Run project commands through:

`/Volumes/External 256/Projects/Agentic Terminal/.worktrees/mac-alpha/scripts/external-env.sh`

Use a **non-login shell**, absolute file paths, and `git -C` with the explicit checkout. The launcher redirects managed storage externally and separates Rust outputs by checkout. Existing installed tools may execute in place; new tools or downloads must stay external. Tests must use isolated external homes and fixtures, never the owner’s real store.

## Repository checkpoint

| Item | State |
|---|---|
| Active checkout | `/Volumes/External 256/Projects/Agentic Terminal/.worktrees/mac-alpha` |
| Branch | `feature/mac-alpha-foundation` |
| Current HEAD | `de590b4e1da8b2193d2a87ac9337b024f180dc70` |
| Latest commit | `test: prove Mac PTY drain completion and deadline` |
| Native implementation commit | `3b3ef06d7b29712d4833fe47e86d75d478092fb7` |
| Previous pause/documentation commit | `0d6789a195be46dd5b52f049b0d2e920c985843a` |
| Working tree | Dirty: startup implementation and new documentation preserved |

Nothing was pushed or merged. No containers or virtual machines were started. The main checkout remains separate from the active worktree. Use the user’s local Git identity and never add AI co-author attribution.

## Completed and independently approved

### External storage and replay foundation

The external-storage launcher and replay-eviction repair were already approved before this session. Earlier verification recorded 83 relevant tests and eight **replay** mutation checks. Those numbers are separate from the Mac backend checks below.

### Native macOS terminal backend

The backend supports real shell input/output, resizing, exit detection, refusal of input after exit, cooperative and forced termination, same-session foreground/background job cleanup, blocked-I/O cancellation, bounded exit-output draining, and cleanup of dropped unregistered sessions. No new dependency was required for that backend.

Independent verification of clean commit `3b3ef06` in the separate external review clone observed:

| Check | Result |
|---|---:|
| Native safety/lifecycle unit tests | 5 passed, 0 failed |
| Real macOS `macos_pty` integration tests | 10 passed, 0 failed |
| `monitors_2_10` integration tests | 13 passed, 0 failed |
| Clippy, all targets | Passed with the documented existing allowance |
| Static review | APPROVE; no actionable findings |

All commands exited successfully. Clippy allowed only the existing unrelated `clippy::nonminimal_bool` warning.

The original immediate-exit drain test still passed when its drain wait was removed. Two controlled-reader tests were added to close that coverage gap. The exact test patch independently passed **2 tests, 0 failures** and was approved, then committed as `de590b4`.

**Total: 30 independently passing tests across the saved native implementation and exact test-only patch.** This is not a whole-workspace or application-completion claim.

Six **Mac backend** mutations compiled, ran their intended tests, and failed the intended assertions:

1. Resize disabled.
2. I/O cancellation disabled.
3. Same-session job signaling disabled.
4. Retired-identity guard disabled.
5. Drain completion wait disabled.
6. Drain deadline removed.

Every accepted mutation was restored byte-exactly. No accepted run timed out. The native mutation checkout was restored clean at `3b3ef06`, with no known live owned fixture jobs after audit.

The reusable mutation runner’s arbitrary-timeout descendant cleanup is **not independently approved**. A future timeout must abort and quarantine the run for an explicit owned-process audit; it must never count as a successful mutation check. The drain jobs require the frozen test patch to be present.

## Startup capture: unfinished work

Two startup delivery races were confirmed:

1. Bridge output could arrive before InputState’s subscriptions.
2. InputState’s pump could deliver output before SessionMonitor’s observer was attached.

A consumer-side gate was rejected because a full bounded queue could leave the publisher holding a lock needed by attachment, preventing activation.

The current uncommitted implementation instead introduces an opt-in **reader gate before the first raw read and publisher locking**. The consumer keeps draining. Registry activates capture after subscriptions, the actual monitor observer, and registry insertion, but before the exit waiter starts. Direct raw spawning keeps its eager behavior. Shutdown and drop release a pending gate.

Changed source under the active checkout:

- `crates/manifoldd/src/input_state.rs`
- `crates/manifoldd/src/registry.rs`
- `crates/manifoldd/src/spawn/mod.rs`
- `crates/manifoldd/src/spawn/pty/bridge.rs`
- `crates/manifoldd/src/spawn/pty/mod.rs`
- `crates/manifoldd/src/spawn/pty/unix.rs`
- `crates/manifoldd/src/spawn/pty/windows.rs`
- New, untracked: `crates/manifoldd/tests/macos_startup.rs`

The Windows edits are shared-backend plumbing, not a Windows delivery or validation effort.

Developer-observed results before pause:

| Check | Result |
|---|---|
| Before-fix startup regression | Compiled and failed for missing initial detector bytes |
| Bridge tests | 18 passed |
| Registry activation-order test | 1 passed |
| Real macOS startup tests | 3 passed |

These **22 focused passes are not independent verification**. The optional failure-injection test, native/monitor regressions against the changed source, Clippy, startup mutation checks, and independent startup review remain pending. No startup commit or final approval exists.

### Preserve the unfinished changes

An exact safety copy was saved under:

`/Volumes/External 256/Projects/Agentic Terminal/.storage/paused-startup-20261109/`

It contains:

- `tracked-startup-work.patch`: binary-capable diff of tracked changes relative to `de590b4`.
- `macos_startup.rs`: exact copy of the untracked startup test.

The live worktree retains the original unfinished files. This backup does not replace the live documentation. Do not apply it over the dirty tree blindly, and do not use a blanket reset/checkout to remove formatting residue.

## First steps when work resumes

1. Verify the external volume, writable space, checkout, branch, HEAD, and preserved dirty files. Read the current resume, startup briefs, and agent workflow.
2. Have one implementer surgically remove only its unrelated formatting changes and restore each file’s original line endings, preserving startup behavior and tests. Review the resulting diff before continuing.
3. Finish the focused startup and optional failed-creation checks. Run native safety, real Mac PTY, monitor/replay regressions, and scoped Clippy against the actual changed source. Resolve failures.
4. Commit the tested startup change, freeze its exact SHA, and independently review and run it from a separate external clone.
5. Run meaningful startup mutations in a separate, uniquely named external checkout. Each must change source, compile, execute the intended test, fail the intended assertion, and restore exactly. A compile failure or timeout is aborted evidence. Never mutate a live implementation checkout.
6. Resolve review findings before approving startup capture. Keep one writer per worktree and broadcast any change to a frozen review snapshot.
7. Only then implement Mac daemon input/output/resize IPC and MCP controls. Verify initial prompt → input → computed output → resize → kill/stop, plus redaction and session isolation. Supervisor/interface work follows.

The prepared next-task daemon-control brief is **planning only**. Its proposed scope is a `manifoldd mcp` shim over the existing daemon, bounded redacted output snapshots, explicit session routing protected across daemon replacement, and blocking IPC kept off the async runtime. Existing P1 recovery tools stay unchanged. None of these new controls is implemented by this checkpoint.

## Evidence and documentation

Authoritative files in the active checkout:

- [Current resume](RESUME-2026-11-09.md)
- [Native verification gate](reviews/2026-11-09-macos-native-gate.md)
- [Startup capture brief](briefs/2026-11-09-macos-startup-capture.md)
- [Startup implementation plan](briefs/2026-11-09-macos-startup-plan.md)
- [Next daemon-control brief](briefs/2026-11-09-macos-daemon-controls.md)
- [Agent workflow](agent-workflow.md)
- [External-storage instructions](external-storage.md)
- [Roadmap](roadmap/_roadmap.md)

External review/check directories:

- `.storage/review-macos`: independent native review at `3b3ef06`.
- `.storage/rev-mac-drain-20261109`: independent drain-test patch verification.
- `.storage/macos-pty-bites`: native mutations, restored clean at `3b3ef06`.
- `.storage/mut-startup-20261109`: reserved for future startup mutations; not created at pause.

All directory paths above are relative to `/Volumes/External 256/Projects/Agentic Terminal/`.

Evidence is retained beneath that root’s `.storage/logs/`:

- `rev-mac-runtime-20261109-{unit,pty,monitors,clippy}.log`
- `rev-mac-drain-20261109-tests.log`
- `mut-mac-20261109-{resize,io-cancellation,session-jobs,retired-identity,drain-wait,drain-bound}.log`
- `mut-mac-20261109-final-audit.json`
- `impl-native-drain-20261109.log`
- `impl-startup-20261109-{before,bridge,ordering,startup}.log`

Frozen drain-test patch:

`/Volumes/External 256/Projects/Agentic Terminal/.storage/mut-mac-20261109-drain-tests.patch`

SHA256: `ab5fbc560419fdf0467d752917f4417eff40e55bcd45879bb82b8c1103eea5b6`.

## Limits and truthful status

Processes that deliberately create a separate session, and cleanup after a daemon crash, remain outside the containment guarantee. Output draining is bounded. Permanent cleanup failures explicitly report that owned jobs may remain.

The current dirty startup tree has not inherited the committed native checkpoint’s approval automatically. Daemon controls and the full interactive application remain unfinished. No paid benchmark or token-savings claim was established. External repository documentation is authoritative; no project notes were written to the internal Obsidian vault.

**Preparing this handoff does not resume the project.**
