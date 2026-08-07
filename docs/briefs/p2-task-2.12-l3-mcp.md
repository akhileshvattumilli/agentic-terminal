# Task 2.12 — L3 MCP server (last build task in P2)

Written 2026-08-07 by the orchestrator. Dispatch only AFTER 2.10 merges (term_events reads the
monitors surface). Read `docs/agent-workflow.md` first (§2, §6, §7, §9), then the roadmap line
(`docs/roadmap/phase-2-session-daemon.md`, task 2.12), then `docs/p2-open-decisions.md`, then the
MERGED `crates/manifoldd/src/monitors.rs` (or wherever 2.10 landed GetEvents) — reference the real
merged surface, never this brief's paraphrase of it.

## Scope

`crates/manifoldd/src/mcp/` (new): `rmcp` pinned 2.x, features `server,macros,transport-io`,
stdio transport. Long-lived — tokio and `opt-level=3` are correct here (workspace layout note in
`docs/roadmap/_roadmap.md`). Wiring in `lib.rs`/`main.rs`/`server.rs` as needed.

## Tools + acceptance (roadmap, verbatim intent)

- `term_sessions` — reads the registry.
- `term_events` — reads 2.10's monitor surface. Honor 2.10's ordering contract EXACTLY as its
  merged docs state it (registry guarantees no cross-step channel-arrival order once a bounded
  teardown step times out — g32's measured fact; whatever `seq` semantics 2.10 shipped are the
  contract).
- `term_output { since }` — 2.8 offsets. **`since` is UNTRUSTED here**: this is the boundary
  where `DiffOutcome::InvertedSpan` (added by 2.8) must be handled — a malformed or stale offset
  must produce a typed refusal, never a panic, never silently-empty output.
- `term_answer` — raw write via 2.4, UNSHAPED. This is the keystroke-injection surface: state
  explicitly in code docs which sessions are writable and why raw (an answer must arrive
  byte-exact); no shaping, no redaction on the WRITE path (redaction protects LLM context, not
  the child's stdin).
- `term_screen` — reads the 2.5 grid.

Acceptance: each tool callable from a local MCP client over stdio; `term_answer` unblocks a stuck
y/N END-TO-END (spawn a real wedged session — `cmd /c pause` or a y/N prompt per 2.9b's wedge
corpus — observe AwaitingInput via the instrumentation, answer, observe the unblock).

## Inherited obligations (RESUME-2026-08-06 §3.3 — both MUST land in this leg)

1. **A11/A16**: `SessionActivity`, `Confidence`, `Basis`, `Liveness` are `manifoldd`-internal;
   an external MCP client cannot match on them. 2.12 owns exposing them. 2.9b round 1's serde
   round trip closed the ENCODING half for the instrumentation types only — the exposure/contract
   half is yours. Note `Basis` gained `PhaseUnanchored { missed, phase }` in 2.9b r3 — a consumer
   must be able to distinguish "phase refused across a hole (will re-anchor)" from "no phase."
2. **`DiffOutcome::InvertedSpan`** handled at this boundary (above).

## Standing rulings that bind this leg

- `docs/p2-open-decisions.md` ruling: **`term_output(since)` must return the instrumentation
  state alongside the payload**, so an external client can distinguish "no output" from "this
  shell cannot tell you." (2.14's Codex adapter inherits this contract.)
- Cross-phase invariant (`docs/roadmap/_roadmap.md`): **redaction is applied at READ time to
  every MCP tool response** — never to stored bytes, and never skipped on a new read path.
- `Anomaly` has EIGHT variants — take any tally/match from the type, never from prose.
- Envelope v0 is extend-never-break.

## Verification

Full §8 battery (RESUME) + your suites + the E2E wedge unblock with captured transcript.
Bite-check every new test (§6). §7: a tool returning an empty result must be distinguishable
from a tool that never ran — the instrumentation-state-alongside-payload ruling is the mechanism;
test it as such.
