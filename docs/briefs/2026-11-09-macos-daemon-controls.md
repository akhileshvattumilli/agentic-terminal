# macOS daemon control milestone — 2026-11-09

Score: 8/10. Plan: yes. This task follows APPROVED startup capture, not concurrent with changes to Bridge/registry. Do not start source work before startup review gate. The milestone is a usable Mac control flow; full roadmap output cursor recovery and supervisor/UI remain later work.

## Settled decisions and minimal behavior

- Keep P1 crates/mfd-mcp read-only recovery unchanged. Implement `manifoldd mcp` stdio shim under crates/manifoldd/src/mcp using already pinned rmcp family; connect to existing daemon endpoint, never construct a second Registry.
- Reuse ListSessions, GetEvents and KillSession. Add bounded output snapshot, explicit input and resize requests. MCP tools: term_sessions, term_events, term_output, term_answer, term_resize, term_kill. Existing CLI creates sessions and stops daemon. Keep forced single-session operation named kill.
- Output is explicitly a bounded redacted snapshot/tail, without a misleading since cursor. Atomically capture retained tap bytes, eviction count and closed state. Run protocol::redact::read_time_pass on whole retained view before a UTF-8-safe 16KiB response cap. Disclose evicted_bytes, truncated, closed and session state/instrumentation evidence. Preserve raw internal capture. Full since/paging later requires immutable redacted snapshots or correct offset mapping.
- Every targeted operation requires explicit session identity; never current/latest/PID inference. Resolve daemon home once. Protect stale session IDs across daemon restart by daemon generation checked atomically with dispatch (preferred instance identifier validated by daemon, otherwise shim pins exact daemon lifetime and refuses replacement). No silent reconnection into reused IDs. This is local routing protection, not multi-user authorization.
- Blocking daemon IPC must execute off async runtime so pending events cannot prevent answer/resize/kill. Redact model-facing string-bearing metadata/errors as well as output without modifying sent input bytes or internal raw records.

## Ownership

One sole implementer sequentially owns protocol/src/daemon_msg.rs, manifoldd/src/server.rs, spawn/pty/bridge.rs atomic snapshot seam, narrowly necessary registry.rs/session access, manifoldd/src/mcp/, cli.rs, lib.rs, required manifold daemon manifest/lock entries for pinned dependencies, focused Mac IPC/MCP integration tests and this milestone documentation. Existing P1 mfd-mcp, shaping, supervisor and UI excluded. No unrelated cleanup/refactors; Windows deferred.

## Done conditions

1. Real daemon + actual MCP stdio client observes initial prompt without readiness input; answers y/N wedge byte-for-byte; sees computed result; resizes and confirms child-observed size; kills session/stops daemon.
2. Two concurrent sessions with unique markers: input/resize/kill of A leave B state/output unchanged, positively witnessed.
3. Unknown ID, exited session, non-PTY session and daemon replacement give explicit refusals; generation protection closes check/dispatch race.
4. Pending term_events request permits concurrent term_answer.
5. Credentials across PTY chunks and response-cap boundary remain redacted; ordinary output survives; metadata/errors covered.
6. Large output remains capped and discloses retention eviction and response truncation.
7. Targeted protocol/native/startup/monitor tests and scoped Clippy pass; new tests have compiled intended-failure mutation checks in isolated external clone. Independent reviewer runs named final commit.

## Workflow

Read docs/agent-workflow.md and external-storage.md. Use absolute paths, git -C, login:false and scripts/external-env.sh. All files/deps/cache/builds/temp/logs/history/scratches remain under /Volumes/External 256/Projects/Agentic Terminal. No push/merge/install internally/containers/paid benchmarks. Preserve per-file line endings. One product writer at a time; never mutate live tree during review. Commit as local user with no AI attribution. Escalate evidence if source contradicts assumptions; a smaller correct change is preferable to unverified scope.
