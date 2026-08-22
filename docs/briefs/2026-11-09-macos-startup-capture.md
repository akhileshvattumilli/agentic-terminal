# macOS startup capture — 2026-11-09

Score: 8/10. Plan: yes. Ordering spans PTY publication, two InputState consumers and monitor attachment. macOS is the delivery target.

## Gate and sequence

1. Close native verification at 3b3ef06: independent native unit, macos_pty, monitors_2_10, and scoped Clippy; compiled assertion-failing mutations for resize, I/O cancellation, same-session cleanup, drain and retired identity. A surviving/aborted mutation is not a pass. Strengthen a missing witness before declaring the gate closed.
2. Fix startup capture only. Preserve existing eager raw-spawn behavior, while registry-managed sessions defer publication until detector/grid subscriptions, monitor observer and registry bookkeeping are installed. Keep initial output ordered and exactly once; do not accumulate unbounded output. Define stop/drop and failed-create cleanup while capture remains deferred.
3. Review and independently run focused acceptance from the committed snapshot. Reproduce activation-order regressions in a separate external clone, with compiled intended assertion failures and exact restoration. Resolve review findings before moving on.
4. Next task after this gate: daemon input/output/resize IPC and MCP controls, with prompt -> input -> output -> stop, redaction and isolation coverage. Supervisor/UI remain later work.

## Contrarian rulings

There are two races: Bridge output before InputState subscriptions, and InputState pump output before SessionMonitor observer attachment. Subscription-count activation alone is insufficient. Activation must follow complete consumer attachment. An unconditional deferred Bridge would strand existing direct-spawn clients; preserve their eager default and explicitly opt registry-owned creation into deferral. Cancellation and failed setup must close pending capture safely.

## Scope and ownership

Sole implementer owns crates/manifoldd/src/registry.rs, spawn/mod.rs, spawn/pty/{mod.rs,bridge.rs,unix.rs}, focused tests/macos_startup.rs, and narrowly necessary input_state.rs/monitors.rs seams. No IPC, MCP, protocol, manifest, UI or unrelated refactors. Windows-only work is deferred; minimal shared-trait portability is allowed only if necessary. Report architecture-driven scope adjustments before editing unrelated files.

## Acceptance

- Deterministically expose both attachment windows with an initial complete OSC/prompt/output burst followed by silence; no readiness input or later output may repair detection.
- Initial output reaches detector/grid and monitor replay exactly once, in order.
- Initial output from immediate exit is retained.
- Direct eager spawn still works; stop/drop and failed setup during deferral do not hang or leak.
- Each new regression test must fail for its intended assertion with the associated fix disabled in an isolated clone; compile errors/timeouts are aborted checks.
- Focused tests, native safety/macOS PTY, monitor/replay suites and scoped Clippy pass; independently review the final committed snapshot.

## Execution constraints

Read docs/agent-workflow.md, docs/external-storage.md and docs/RESUME-2026-11-07.md. All writes, caches, builds, temp, logs, shell history and scratch clones stay under /Volumes/External 256/Projects/Agentic Terminal. Verify mounted external storage and use scripts/external-env.sh, absolute file paths, git -C and shell login:false. Execute installed tools in place; no installation internally, containers, remote changes, pushes or merges. Preserve per-file EOLs, use source-specific build targets and uniquely prefixed scratches/logs. Do not mutate a live implementer worktree. No paid benchmarks. You are not alone in the codebase; do not revert others' work. Escalate with evidence if a ruling is wrong; bad work is worse than no work.
