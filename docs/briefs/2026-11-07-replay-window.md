# Replay-window offset repair — 2026-11-07

Score: 6/10. Plan: yes.

## Scope

Keep retained replay offsets absolute after eviction. Preserve the zero-start API and existing missing, inverted, future, and partial span outcomes. Expose eviction distinctly on the wire. This does not reconstruct discarded VT/parser state; snapshots remain bounded-window approximations.

## Plan and verification

1. Replace the defect-coupled rollover fixture with positive continued-notification coverage; preserve subject-specific coalescing through a direct bus test. Run the rollover regression against the before-state and require a compiled assertion failure.
2. Add offset-aware replay and explicit eviction, track evicted output bytes (resize events consume zero), and wire both monitor walks. Add boundary/API and protocol roundtrip coverage.
3. Run targeted diff, monitor, integration and protocol tests sequentially, then clippy. Bite-check new guarantees with independently applied mutations or before-state evidence, verifying mutation presence and compiled test execution.

## Storage and coordination

All project-generated files, logs, dependencies, caches, builds and temporary directories remain under `/Volumes/External 256/Projects/Agentic Terminal`. Use the external-storage launcher before any build. Existing installed toolchains may be read and executed; do not invoke rustup downloads. No containers, paid benchmarks, remote changes, pushes or merges.

Owned product files: `crates/manifoldd/src/diff.rs`, its tests, `crates/manifoldd/src/monitors.rs`, its tests, `crates/manifoldd/tests/monitors_2_10.rs`, and protocol diff DTO/tests in `crates/protocol/src/daemon_msg.rs`. Storage setup belongs to another worker. Preserve per-file EOL; see `docs/agent-workflow.md` §6. Parent coordinates commits and independent review.

## Verification checkpoint

The rollover regression compiled and failed against the before-state with “no Changed publication reached the final offset after replay rollover” (1 executed test, 1 failure). After the repair: diff 19, bus 16, live monitor integration 13, protocol 29 passed (77 total). Strict clippy finds an unchanged `protocol/src/redact.rs:47` `nonminimal_bool` warning under installed Rust 1.96; with only that existing lint allowed, clippy passed.

One sequential full-workspace run completed at 579 passed / 10 failed / 4 ignored. Failures are in existing Windows-specific server/store fixtures, Unix socket paths exceeding macOS limits under the required external root, and pre-existing bridge ordering/queue tests. The replay-specific suites passed in that run. Logs: external root `.storage/logs/replay-before.log`, `replay-check-*.log`, `replay-clippy-known-lint.log`, and `replay-workspace.log`. No internal temporary-path workaround was used.
