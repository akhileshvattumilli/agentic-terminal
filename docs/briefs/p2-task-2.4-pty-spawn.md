# Task 2.4 — PTY-owning session spawn

Ordered 2026-08-04. Base: `p1-l2-mcp` @ `1c1be63` (2.3 merged). Roadmap:
`docs/roadmap/phase-2-session-daemon.md` task 2.4, Size L. **The interface you ship freezes at
merge** — 2.5 (VT grid), 2.7/2.9/2.11 (grid consumers) and 2.13 (hardening) all build against it.

Read IN THIS ORDER before designing: (1) `crates/manifoldd/src/spawn/mod.rs` — the four seam doc
comments are your spec, each carries the measurement behind it; (2) `daemon/spikes/conpty.md` in
full — every G-number below refers to it; (3) `daemon/spikes/codex-sandbox.md` §5 (client shapes);
(4) `docs/agent-workflow.md` §2 (scratch-path prefixes are now mandatory), §6, §7;
(5) `crates/manifoldd/src/spawn/windows.rs` and `registry.rs` — the lifecycle you are extending,
whose acceptance tests must keep passing unmodified unless a change is forced (justify any edit).

## 1. What to build

A `PtySpawner` implementing the existing `SessionSpawner` trait (extended as the seams describe),
so a session is a real ConPTY-backed PTY child instead of a pipe-exec child. The plain spawner
stays — `CreateSession` grows a way to choose (protocol change is additive; `envelope.rs` remains
FROZEN and untouched).

Non-negotiables, each traceable to a measurement:

1. **Spawn via a proc-thread attribute list carrying BOTH the pseudoconsole and the Job Object**
   (the Codex pattern quoted in `conpty.md` §9). This retires 2.3's CREATE_SUSPENDED dance for PTY
   sessions — the attribute list closes the same grandchild window at spawn time. Keep
   `KILL_ON_JOB_CLOSE`. The 2.3 no-orphan and kill-<2s acceptances must hold for PTY sessions too,
   with equivalent tests.
2. **Pin the ConPTY host at construction**: `PtySpawner::new(...)` decides ONCE, before the first
   PTY exists, and returns/records a `PinnedHost` (which DLL, which path) that `SessionInfo` or
   logs can surface. portable-pty 0.9 memoizes `load_conpty()` per process with no override — so
   either (a) control the DLL search order process-wide before first spawn (and PROVE which host
   you got, e.g. by enumerating loaded modules), or (b) do your own ConPTY binding. Choose,
   document why, and make the choice testable: a test must FAIL if the host is silently
   substituted (the realistic Windows failure per `conpty.md` §2).
3. **Answer the startup DSR/CPR query** (`ESC[6n` → `ESC[1;1R` as the 2.3 seam records) from the
   daemon's write path — synthesized bytes, not user input. Without it the shell deadlocks at ~20
   bytes (measured). When 2.5's grid exists it will own the real reply; leave that seam.
4. **`resize(&self, size: TermSize)` changes the PTY size and the recorded grid size under one
   lock with no output processed in between** — there must be NO way to resize one side only
   (contradiction D: a real VT parser not resized in step double-counted 9/11 markers). 2.4 has no
   VT grid yet: the "grid side" today is the session's recorded size + a resize-epoch marker in
   the output stream that 2.5 will consume — design it so 2.5 can slot the real grid under the
   same lock. Clamp sizes to ≥1 (G5).
5. **I/O bridge**: dedicated blocking reader thread → bounded channel → per-session consumer;
   writer via channel → writer thread. Reader EOF means MASTER DROPPED, not child exit (G1);
   liveness stays `ExitWaiter::wait` only (G4: writes succeed into dead sessions; surface that as
   an error from the session layer by checking liveness explicitly). `try_clone_reader` steals
   bytes — exactly one reader, structurally (G3).
6. **`release()` is where `ClosePseudoConsole` goes and it MAY NEVER RETURN** (measured). It runs
   only under `bounded::run_bounded`; a timeout sets `release_timed_out = true` in the `Teardown`
   report (the field exists, always-false today — make it real, and test the wedged case: an
   unanswered-CPR session is the known reproducer).
7. **Acceptance (roadmap)**: `session create` of a real shell shows REAL TTY behavior vs
   pipe-exec. Concretely, on this machine: a program that detects a console when run under the
   PTY spawner and detects a pipe under the plain spawner (same program, both spawners, both
   asserted); plus interactive echo through the PTY (write a command in, read its output back)
   for cmd AND powershell.
8. **Every PTY fixture/test records which host produced it** (PinnedHost in the assertion or its
   name) — a fixture that doesn't name its host measures the developer's PATH (`conpty.md` §2).

## 2. Files

- YOURS: `crates/manifoldd/**` (new `spawn/pty*.rs` or module of your choosing, tests, minimal
  edits to registry/server/cli where the session-type choice threads through),
  `crates/protocol/src/daemon_msg.rs` (additive fields/variants only — bump nothing), workspace
  `Cargo.toml`/`Cargo.lock` for the `portable-pty` dep (or your own binding — say which).
- NOT YOURS: `crates/protocol/src/envelope.rs` (FROZEN), `buf.rs`, `crates/mfd`, `crates/shape`,
  `bench/**`, `daemon/spikes/**` (evidence — read-only), `docs/**`. Stop and report if needed.
- Product-diff audit with every report: `git diff <base> --stat`; anything outside YOURS is
  residue.

## 3. Discipline

All of `agent-workflow.md` §6-§7, plus, specific to this task:
- **Scratch paths carry your agent-unique prefix** (e.g. `pty-*`) — dirs AND logs. §2 rule, new.
- Bite-check the load-bearing guards separately: the host-substitution test, the atomic-resize
  guard, the release-timeout path, the DSR-reply necessity (suppress it → assert the wedge is
  DETECTED, bounded, and reported — not that it doesn't happen). Prove every mutation landed.
- Kill everything you spawn INCLUDING console hosts; paste process-tree checks with positive
  controls (nonce identity, not PIDs — the 2.3 tests show the pattern; `OpenConsole.exe`
  instances now belong in the check).
- Test fixtures that must exist as processes are `[[bin]]`s with `CARGO_BIN_EXE_*` paths —
  `cargo test` does not emit example binaries (learned in 2.3 the hard way).
- `cargo test --workspace` (baseline 375/0/3) and clippy `-D warnings` green at every reported
  commit; keep the Linux typecheck clean (`cargo check -p manifoldd --target
  x86_64-unknown-linux-gnu --all-targets`) — the Unix PTY path may stay honestly unimplemented
  (`unimplemented!` with the same disclosure discipline as `spawn/unix.rs`, not a fake).
- No verdict through a pipe; absolute paths; `git -C <abs>`; NEVER the `claude` CLI; LOCAL-ONLY.

## 4. Report

Status; commit SHAs; the frozen interface (signatures) with a note per seam saying how it was
satisfied; the PinnedHost mechanism and its substitution test; per-acceptance verification pasted
(TTY-vs-pipe both spawners, echo both shells, no-orphan + kill-<2s for PTY sessions, the wedged
release with release_timed_out=true); bite-check table incl. controls; product-diff audit;
concluding-from-absence answer; anything noticed but deliberately not changed.

It is always OK to stop and escalate with findings. If a constraint above fights the code, say so
with reasoning — the project's record shows implementer pushback has been right repeatedly.
