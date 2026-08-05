# Task 2.5 — headless VT grid + crate bake-off

Ordered 2026-08-04. Base: `p1-l2-mcp` @ `c87be2b` (2.4 merged, PTY interface FROZEN). Roadmap:
`docs/roadmap/phase-2-session-daemon.md` task 2.5, Size L, critical path — 2.6/2.7/2.9/2.11 all
read what you build. Concurrent leg: 2.13 (ConPTY hardening) owns `spawn/pty/**`, `spawn/windows.rs`
and `registry.rs` — you MUST NOT touch those; stop and report if you need one.

Read IN THIS ORDER: (1) `docs/p1-step1-rulings.md`, final section "Task 2.4", subsection
**"For 2.5 (read before designing the grid)"** — the amended constraints; (2)
`crates/manifoldd/src/spawn/mod.rs` — the frozen `Terminal`/`PtyEvent` surface and the
INHERIT_CURSOR amendment ("2.4 amends constraint 3"); (3) `daemon/spikes/conpty.md` §5 (the reflow
measurement — your acid-test fixture) and §4 (mode 2048/2026 absent); (4) `docs/agent-workflow.md`
in full — §2's new rules (agent-unique scratch prefixes; you will be under freeze-under-review
discipline at gate time) and §6's mutant-must-COMPILE rule are new since older briefs.

## 1. Phase A — the bake-off (do this FIRST, commit its record before writing the real module)

`wezterm-term` + `termwiz` (git dependency, PIN THE REV — lean pick; `Surface`/`Change` deltas
double as damage tracking and a future client delta protocol) versus `alacritty_terminal`
(crates.io; first-class damage tracking, heavier deps). **NEVER `vt100`/`shpool_vt100`** (being
abandoned by shpool over structural memory usage — roadmap mandate).

Same fixture streams through both, asserting the same final screens:
1. A plain multi-line output stream (banner + commands, CRLF).
2. **The spike-2.2 reflow stream**: reproduce it live — spawn via the frozen 2.4 API
   (`PtySpawner::new(ConPtyHost::System)`), fill scrollback, resize through `Terminal::resize`,
   capture the `PtyEvent` stream. This is the acid test: the OS host re-emits an unwrapped repaint
   that a byte-log double-counts; the grid must land the correct final screen. Record host AND
   flags in the fixture (rulings mandate).
3. A resize-epoch stream: interleaved Output/Resized events — the grid must apply the size change
   at the marker position, not before/after.
4. SGR/attribute soup + cursor-movement heavy stream (a real full-screen-ish burst; note spike 2.2
   found no mode-2048/2026 support — do not build fixtures assuming them).

Decision criteria, logged in `daemon/spikes/vt-grid-bakeoff.md` (a finding doc like the spike
docs): correctness on the four fixtures (disqualifying), then dependency weight/build impact,
damage-tracking fit for 2.7/2.9's read patterns, API fit for the epoch/resize model, maintenance
posture. The DECISION IS YOURS — make it, log the evidence, don't present a menu. If both fail a
fixture, that is a finding to escalate, not absorb.

## 2. Phase B — `crates/manifoldd/src/vt_grid.rs`

A per-session headless grid consuming the frozen event stream:
- Input: `pty::EventStream` from `Terminal::subscribe()`. `PtyEvent::Output(bytes)` feeds the
  parser; `PtyEvent::Resized{epoch, size}` resizes the grid AT that stream position (this is what
  makes 2.4's atomic-resize guarantee land end-to-end — contradiction D's double-count is the bug
  class you must have a test against, using the reflow fixture).
- `lagged()` (a counted event hole) must SURFACE: the grid marks itself lossy/desynced (an explicit
  state readable by consumers, e.g. `GridHealth::Lagged{missed}`) rather than rendering silent
  corruption. A test proves a forced lag is visible. Do not conclude health from an absence of lag
  — assert the counter is readable and zero on the healthy path (acceptance-parity discipline).
- Reads for 2.7/2.9: final screen text, cursor position, per-row damage/change tracking as the
  chosen crate exposes it. Keep the read API minimal — those tasks will extend it; freeze nothing
  beyond what your tests need.
- The pipe-buffer ordering boundary (bytes produced at the old size may follow the marker) is a
  DOCUMENTED reality — your grid must tolerate it (no panic, bounded weirdness confined to the
  pre-resize tail), and your doc must restate it for 2.7/2.9 readers.
- In-session DSR queries: 2.4's responder answers `ESC[1;1R` today. Your grid KNOWS the real cursor
  position. Wire the seam no further than a doc note + a readable cursor accessor — actually moving
  the responder into the grid is NOT ordered (it changes bridge behavior, 2.13's files). Report the
  seam shape you'd want instead.
- Roadmap: "fixture stream → correct final screen (hand-verified)" — at least one fixture's
  expected screen must be derived by hand and committed as data with the derivation noted, not
  captured from the implementation (a capture-then-assert test proves only determinism).

## 3. Files

- YOURS: `crates/manifoldd/src/vt_grid.rs` (+ submodules if needed under `src/vt_grid/`),
  `crates/manifoldd/src/lib.rs` (one `pub mod` line), workspace `Cargo.toml`/`Cargo.lock` (the
  chosen crate dep — pin git revs), `daemon/spikes/vt-grid-bakeoff.md`, test files for the grid.
- NOT YOURS: `spawn/**`, `registry.rs`, `server.rs`, `cli.rs` (2.13 or frozen), `crates/protocol/**`
  (FROZEN — the grid is a consumer, not a protocol change), `bench/**`, `docs/**`, existing spike
  docs. If wiring seems to require them, the answer is a reported seam, not an edit.

## 4. Discipline

Everything in `agent-workflow.md` — specifically: `pty25-*` (or similar unique) prefixes on ALL
scratch dirs and logs; bite-check every guard with landed-AND-COMPILED proof; kill every child
including console hosts (your reflow capture spawns real PTYs), nonce-based process checks with
positive controls; no verdict through a pipe; never the `claude` CLI; LOCAL-ONLY. Baseline at base:
418/0/4, clippy `-D warnings` clean, Linux typecheck clean — keep all three green (the grid itself
should be platform-neutral; your fixtures' CAPTURE is Windows-only, the committed fixture data is
not). `cargo test --workspace` may not touch 2.13's concurrent worktree — you never share state
with it; any Cargo.toml merge conflict at integration time is the orchestrator's problem, not
grounds to coordinate directly.

## 5. Report

Status; commit SHAs (bake-off record FIRST as its own commit); the bake-off decision + evidence
summary; the grid's read API; per-fixture verification incl. the hand-derived screen; the lag test;
bite-check table; product-diff audit (`git diff <base> --stat`); concluding-from-absence answer;
the DSR-seam shape you'd propose for the responder move. Escalate rather than guess; measured
pushback against this brief has been upheld three times in this project.
