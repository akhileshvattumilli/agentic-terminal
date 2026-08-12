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

One sequential full-workspace run completed at 579 passed / 10 failed / 4 ignored. An unchanged-baseline clone at 016f3ea reproduced 8 failures: the cmd.exe server fixture, both Windows-path store fixtures, and all 5 Unix-socket path failures beneath the required external root. Its library suite was 136 passed / 1 failed; daemon suite 1 passed / 5 failed; store suite 22 passed / 2 failed. The repaired full run also observed 2 failures in unchanged bridge queue/ordering tests; neither reproduced in the baseline run, so those remain intermittent observed failures rather than established baseline reproductions. The replay-specific suites passed in that run. Logs: external root `.storage/logs/replay-before.log`, `replay-check-*.log`, `replay-clippy-known-lint.log`, and `replay-workspace.log`. No internal temporary-path workaround was used.

## Mutation evidence

Eight independent mutations were applied only in an external scratch clone and restored byte-exactly. Each log positively shows compilation of the mutated package, executed tests, and the intended assertion failure.

| Mutation | Covering result |
|---|---|
| Reset replay position to zero | All 3 new API tests fail |
| Suppress eviction-byte accounting | Rollover integration fails |
| Reset envelope walk to zero | Retained-envelope integration fails |
| Reset raw walk to zero | Final-offset integration fails |
| Disable eviction guard | Before-window boundary test fails |
| Misproject evicted envelope as future mark | Long-command disclosure test fails |
| Rename evicted wire tag | Protocol JSON assertion fails |
| Drop coalescing subject | Direct bus event-count assertion fails |

Logs are external root `.storage/logs/replay-bite-*.log`. An initial shared-target attempt failed compilation and was explicitly rejected as evidence. Successful mutation checks used `.storage/target-replay-bites`; the launcher now uses a stable checkout-specific target by default.

## External-path fixture follow-up

The required temporary prefix is 49 bytes. Old daemon test home names produced 109–112 byte Unix-socket paths including NUL with a 5-digit PID, exceeding macOS’s 104-byte limit. Test-only names now use `d23-{pid}-{seq}` (94 bytes including NUL at that PID width), retaining PID/sequence isolation. Production IPC is unchanged. The daemon integration suite then passed all 6 tests, removing the 5 path failures. Log: `.storage/logs/replay-daemon-short-path.log`.

One focused retry of each intermittent bridge failure found the queue-precondition test passed; the subscriber-order test still failed at bridge.rs:902 on the repaired tree. Both are in untouched bridge code and neither failed in the baseline library run; no claim of a clean workspace or proven baseline reproduction is made for them. Logs: `.storage/logs/replay-bridge-{queue,order}-retry.log`.
