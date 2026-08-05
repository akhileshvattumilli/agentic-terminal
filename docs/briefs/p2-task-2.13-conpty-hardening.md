# Task 2.13 — ConPTY hardening: the injectable Win32 seam, failure surfaces, teardown residuals

Ordered 2026-08-04. Base: `p1-l2-mcp` @ `c87be2b`. Roadmap task 2.13, re-scoped twice by
measurement: spike 2.2 §2 (the realistic Windows failure is ConPTY SUBSTITUTED, not absent — and
2.4 already shipped host pinning with a substitution test) and the 2.4 record's standing untested
list. Concurrent leg: 2.5 (VT grid) owns `vt_grid.rs` + workspace `Cargo.toml`/`Cargo.lock` — you
MUST NOT touch those; you own the spawn/teardown surface. **2.4's exported interface is FROZEN —
nothing you do may change `Terminal`, `PtyEvent`, `SessionSpawner`, `Spawned`, `PinnedHost`, or any
`daemon_msg` type.** Internal refactors behind them are the whole point.

Read IN THIS ORDER: (1) `docs/p1-step1-rulings.md` final section "Task 2.4" — especially "The
defect chronology" and "Standing untested list"; (2) `crates/manifoldd/src/spawn/pty/windows.rs`
header (the teardown-order measurements) and the R1/abandon comments; (3) `daemon/spikes/conpty.md`
§1-§3; (4) `docs/agent-workflow.md` in full (the five new rules are yours to live under).

## 1. Item A — the injectable Win32 seam (the meat; everything else consumes it)

Five paths ship as reasoned-not-tested because no Win32 call can be made to fail on demand:
the `create_child` failure arms (attr-list init, UpdateProcThreadAttribute, CreateProcessW),
the ordering INSIDE `release` (job → handles → ClosePseudoConsole), F2's handle-ownership
(only-the-I/O-thread-closes), R1's abandon arms (pid-kill + bounded close), and the HPCON path
(wait-thread-spawn failure). 2.4 explicitly scoped building the seam as its own task. This is it.

Design constraints:
- The seam must NOT change the frozen interface, must NOT slow or complicate the release path
  (zero-cost or compile-time-erased in release builds is the bar — e.g. a `#[cfg(test)]`-gated
  trait/function-table the production path monomorphizes away, or an injection layer behind
  `cfg(feature = "win32-fault-injection")` enabled only by tests), and must not turn the module
  into a mock jungle: inject FAILURES at named points, don't abstract every call.
- With the seam in place, convert the five reasoned arguments into bite-checked tests: each path's
  documented behavior (which handles close, in what order, what is reported) asserted under the
  injected failure, and each test proven to bite (break the cleanup → test fails for the right
  reason, mutant COMPILED — §6's new rule).
- The comments that today say "reasoned, not tested — no injection seam exists" must be updated to
  point at their tests. Sweep for every copy (the claim appears in several files; a stale one is
  how the next session re-derives the wrong state).
- If a fix's reasoning turns out WRONG once testable (the project's record says expect at least
  one), fix the code and report it loudly — that is the seam paying for itself, not a failure.

## 2. Item B — ConPTY-unavailable/failure degrades gracefully (the original roadmap acceptance)

`PtySpawner::new(ConPtyHost::System)` on a machine where binding fails (missing exports, load
failure) — and `CreatePseudoConsole`/`ResizePseudoConsole` failing at runtime (injectable now, per
item A) — must produce a clear error surface: the daemon does not crash, the plain spawner still
works, `session create --pty` returns a `DaemonError` whose message names what failed and what
still works. Win11 floor: there is no winpty path, and the error should not pretend one exists.
Test via the seam.

## 3. Item C — teardown residuals from the 2.4 record

1. `registry.rs`: `force_kill()` runs OUTSIDE `run_bounded` in `teardown` — with a wedged console
   host, a job-handle operation can stall (measured, recorded in the windows.rs header), making
   this a theoretical daemon hang. Bound it. The ordering pin
   (`force_kill_runs_before_release_on_every_path...`) must still pass; extend it if your change
   alters the event shape.
2. `drain_all` budget docs: if item C1 changes the arithmetic, update every quoted number in the
   same commit (the 2.25s sweep precedent — grep, don't remember).
3. The wedged-I/O-thread residual (a thread that never returns leaks its handle for daemon life):
   with the seam, measure whether the job-kill unblock actually reaches a parked WriteFile in the
   wedged-host configuration, or document with a test why it cannot be reached. This is the one
   the withdrawn wedge test was about — if your seam makes a bounded, non-leaking version of that
   test possible, ship it; if not, say why.

## 4. Files

- YOURS: `crates/manifoldd/src/spawn/**` (internal only — frozen surface untouched),
  `crates/manifoldd/src/registry.rs`, `crates/manifoldd/src/server.rs` (only if item B's error
  surface needs it), manifoldd test files, `crates/manifoldd/Cargo.toml` ONLY for a feature flag
  (no new dependencies — coordinate-free because 2.5 owns the WORKSPACE manifest, you own the
  crate manifest's `[features]`; do not add deps).
- NOT YOURS: `vt_grid.rs` and workspace `Cargo.toml`/`Cargo.lock` (2.5's), `crates/protocol/**`
  (frozen), `cli.rs` unless item B's message rendering requires it (justify), `bench/**`,
  `docs/**`, `daemon/spikes/**`.

## 5. Discipline

Everything in `agent-workflow.md`, new rules included: `pty13-*` scratch prefixes; bite-checks on
clones with landed-AND-COMPILED proof; kill everything you spawn incl. console hosts, nonce
process checks with positive controls; acceptance parity — you are touching teardown, so the
Graceful/Forced distinction tests must keep passing and any new teardown behavior needs BOTH
mechanisms' outcomes asserted, not just end states; no verdict through a pipe; never the `claude`
CLI; LOCAL-ONLY. Baseline: 418/0/4, clippy clean, Linux typecheck clean (your `#[cfg(windows)]`
discipline mirrors the existing files').

## 6. Report

Status; SHAs (seam first, then the five converted paths, then B, then C — one coherent commit
each); the seam's design and its release-build cost argument; per-path test + bite row (landed and
compiled proofs); anything the seam revealed the reasoning got WRONG; item B's error surface
transcript; item C's changes with the ordering pin still green; product-diff audit; the
concluding-from-absence answer. Escalate rather than guess.
