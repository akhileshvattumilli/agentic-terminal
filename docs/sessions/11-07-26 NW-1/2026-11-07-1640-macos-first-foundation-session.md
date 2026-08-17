---
project: Agentic Terminal
date: 2026-11-07
time: '16:40'
type: session
topic: macos-first-foundation
status: paused
tags: [session, agentic-terminal]
---

# Session — macOS-first foundation (2026-11-07 16:40 CST)

## Summary

The owner required all project work and generated storage on the external drive, then made macOS the sole current delivery target. The external environment and long-session replay repair passed independent review. A native macOS PTY backend is now committed and passes the developer's focused checks, but its final independent runtime review and Mac mutation checks have not run. Work stopped immediately at the owner's pause request.

## Goals / intent

- Resume from repository and Obsidian context, identify the next work, and begin implementation.
- Keep source, Git history, worktrees, caches, builds, logs, shell state, and temporary files external.
- Deliver macOS first; defer Windows.

## Active state

- Project root: `/Volumes/External 256/Projects/Agentic Terminal/`.
- Worktree: `/Volumes/External 256/Projects/Agentic Terminal/.worktrees/mac-alpha/`.
- Branch: `feature/mac-alpha-foundation`.
- Current code snapshot: `3b3ef06d7b29712d4833fe47e86d75d478092fb7`.
- Worktree and Mac mutation scratch were clean at pause. No tests, probes, or mutation commands remain running; no known live fixture children.
- Main remains unchanged. No push, PR, merge, container, VM, or paid benchmark was performed.

## What changed

- Added `scripts/external-env.sh`: mount/path/free-space/symlink guards, external caches and temporary paths, installed Rust toolchain reuse, and per-checkout build isolation. Added external zsh configuration/history defaults, independently smoke-tested with macOS shell/session helpers.
- Repaired replay rollover in `crates/manifoldd/src/diff.rs`, `monitors.rs`, and protocol messages: absolute retained-window origin, explicit evicted-mark reason, both monitor paths, and regressions replacing a test coupled to the old defect.
- Shortened daemon socket fixture directories to fit macOS path limits under the mandatory external root.
- Added native Mac PTY support in `crates/manifoldd/src/spawn/pty/unix.rs` with minimal `pty/mod.rs` portability changes and `tests/macos_pty.rs`.
- Native implementation uses atomic close-on-exec/nonblocking allocation, a controlling-terminal child hook, cancellable I/O, non-reaping exit observation, and bounded same-session job cleanup before final reap.
- Fixed a review-discovered cleanup defect: one transient process-list error could retire signaling and leave a background job alive. A real-job regression compiled and failed before the fix; bounded retries now pass. Exceptional failure is diagnosed and returned as an error, with future signaling retired before reap.

## Verification — distinguish completed from pending

### Completed foundation gate

Independent review approved the external setup/replay work through `4ba045f`: 83 tests passed. Eight replay mutations compiled and failed intended assertions. Storage followups `5bf0573` and `0924f95` passed independent review. See `docs/reviews/2026-11-07-mac-foundation-gate.md`.

### Current native Mac snapshot

Developer-observed results at `3b3ef06`: 5 native safety/lifecycle tests + 10 real Mac integration tests + 13 monitor/replay tests = 28 passed. A fresh scratch acceptance run by the same implementer also passed 10/0; this is not independent reviewer verification.

The real Mac cases cover tty stdin/stdout/stderr, computed command output distinct from echo, child-observed size and resize events, exit status and late-input refusal, cooperative/forced foreground and background cleanup, natural exit with a background job, abandoned-spawn cleanup, failed-spawn descriptor cleanup, blocked I/O cancellation while the child remains alive, and about 92 KiB of final output with a computed tail before immediate exit and zero tap drops.

Static review of `3b3ef06` found no remaining issue. **Independent Mac runtime verification: 0 tests run; final approval is pending.** Two before-fix Mac regressions compiled and failed correctly (unsupported stub and transient-cleanup survivor). **Mac mutation checks: none started or completed.** A prepared runner is unexecuted/unvalidated and needs its escaping reviewed before use. Do not confuse this with the eight completed replay mutations from the earlier gate.

Clippy passed with only the existing `clippy::nonminimal_bool` allowance for unchanged `crates/protocol/src/redact.rs:47`; strict-clean is not claimed. The broad workspace still has historical Windows fixtures and bridge scheduling-test failures; Windows-only failures do not gate Mac delivery.

## Limits / open items

- Backend support is not complete interactive CLI/MCP/UI support: daemon input/output/resize wire controls and MCP integration are still missing.
- Bridge reading starts before registry detector/monitor attachment; initial prompt/OSC output may be missed. Preserve or gate startup events before claiming MCP startup-prompt readiness.
- Cleanup scope covers processes remaining in the owned terminal session. Deliberate session escapes and daemon-crash containment are outside this milestone. Exceptional process-enumeration failure is diagnosed rather than represented as successful cleanup.
- Replay offset correctness does not reconstruct discarded historical VT/parser state.
- Real-world token savings remain unproven; no paid benchmark was run.

## Storage checkpoint

Git is under external-root `.git/`; active source is `.worktrees/mac-alpha/`. Registry/cache is `.storage/cargo/`; compiled outputs are `.storage/target/<checkout-hash>/`; logs are `.storage/logs/`; temporary files are `t/`. Shell defaults are `.storage/shell/zsh/` and its `.zsh_history`. Native active/scratch targets include `129eed06e7bd` and `cf62f7933914`. Mac mutation scratch is `.storage/macos-pty-bites/`; independent review clone is `.storage/review-macos/`. About 207 GiB remained free at pause. All new project artifacts stayed external.

Obsidian MCP was consulted earlier. Its three relevant notes are July planning records that identify the repository as canonical. The connected vault is internal, so no project checkpoint was written there under the external-only rule. These external Markdown notes are the durable handoff and are Obsidian-friendly.

## Resume sequence — only when the owner resumes

1. Read `docs/RESUME-2026-11-07.md`, this card/record, and `docs/briefs/2026-11-07-macos-pty.md`; verify the mounted external drive and guarded environment.
2. Inspect and repair the unvalidated mutation runner before executing it. Run targeted resize, cleanup, cancellation, drain, and retired-identity mutations in an isolated external scratch; require compiled intended failures, restore exactly, and clean only test-owned processes.
3. Independently verify the named code snapshot in `.storage/review-macos/` with its own target. Run native unit tests, `macos_pty`, `monitors_2_10`, and clippy sequentially under the launcher. Record reviewer-observed counts and final verdict.
4. Resolve any findings and re-review before declaring the native backend gate complete.
5. Then address startup detector replay and daemon IPC/MCP control on macOS, followed by the supervisor schema/UI. Keep Windows deferred.

## Links and commands

Prepared runner: external-root `.storage/macos-pty-bite-checks.py` (**unexecuted/unvalidated; review its escaping before use**). See the latest resume for exact commands. Logs are external-root `.storage/logs/macos-pty-*.log`; source/evidence brief is `docs/briefs/2026-11-07-macos-pty.md`. No continuation is scheduled or running.

## Decisions

See [[2026-11-07-1640-macos-first-foundation-decisions]].
