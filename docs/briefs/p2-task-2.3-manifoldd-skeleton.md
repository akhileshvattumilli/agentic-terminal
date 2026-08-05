# Task 2.3 — `manifoldd` skeleton: registry, IPC, stop/kill

Ordered 2026-08-04. Deps 2.1 + 2.2 are MERGED (`f65ff1d`) — read both findings BEFORE designing:
`daemon/spikes/codex-sandbox.md` and `daemon/spikes/conpty.md`. They contradict several roadmap
assumptions; where a finding and the roadmap disagree, the finding wins. Roadmap entry:
`docs/roadmap/phase-2-session-daemon.md` task 2.3.

## 1. What to build

`crates/manifoldd` — a daemon binary with a session REGISTRY and lifecycle commands. NO PTY yet
(that is 2.4): sessions in 2.3 spawn a plain child process behind a narrow spawn interface that
2.4 will swap for the PTY implementation. The value delivered here is the daemon skeleton,
transport, registry, and the teardown discipline — proven against real child processes.

Acceptance (roadmap, amended by the spikes):
1. Local IPC via `interprocess` local sockets + length-prefixed serde framing. New message types
   are ADDITIVE new types (a new module/file) — `crates/protocol`'s `Envelope` is FROZEN and must
   not change; do not touch `envelope.rs` at all.
2. `manifoldd start` persists (daemonizes or runs-until-stopped is fine for skeleton — document
   which); `manifoldd status` exits 0 against a fresh daemon and nonzero with a clear message when
   no daemon is up.
3. `manifoldd stop` graceful-drains: every session child terminated, verified by a process-tree
   check, no orphan.
4. `kill` force-terminates a WEDGED child in <2s (test with a child that ignores graceful
   termination).

## 2. Design constraints from the Wave 1 findings (non-negotiable)

From spike 2.1 (`codex-sandbox.md`):
- **The client model must treat an out-of-process stdio shim as a first-class client.** Codex
  cannot connect to the socket from inside its sandbox; it spawns a shim (2.12/2.14) that
  connects on its behalf. 2.3's protocol/registry design must not assume all clients are
  long-lived socket peers — a connect-per-request or short-lived client must work.
- **Filesystem-path UDS only, never abstract sockets** (netns-scoped, lose to `--unshare-net`).
  On Windows, named pipes via `interprocess`. **No loopback-TCP fallback, ever** (measured
  blocked).
- Transport error diagnostics must not assume one error shape (named pipe EPERM vs TCP
  ECONNREFUSED came from different mechanisms).

From spike 2.2 (`conpty.md`):
- **Windows child lifecycle uses a Job Object created at spawn** (proc-thread attribute list, the
  pattern quoted in `conpty.md` §9 from Codex's `windows-sandbox-rs`). This is what makes
  acceptance 3/4 deterministic — teardown must NOT depend on handles closing cleanly
  (`ClosePseudoConsole` was measured wedging forever; the same discipline applies now so 2.4
  inherits it).
- **Track child (and later console-host) PIDs independently of the spawn library's handles** —
  the no-orphan check reads the process tree, not the library's word.
- **Bound every teardown step with a timeout off the control path.** A wedged drop must degrade
  to force-kill via the Job Object, not hang `stop`.
- **Session liveness comes from `child.wait()`/`try_wait` on a dedicated thread**, never from
  reader EOF (G1) and never from write success (G4 — writes succeed into dead sessions).
- The spawn interface you define is the one 2.4 fills with ConPTY + the pinned-host decision;
  leave an explicit seam (doc comment) for: ConPTY host pinning happens ONCE at process start
  (search-order manipulation before first spawn — see conpty.md §2 as corrected), and PTY resize +
  grid resize will need to be one atomic operation on this interface (contradiction D).

## 3. Files

- YOURS: `crates/manifoldd/**` (new), `Cargo.toml` at the workspace root (adding the member —
  smallest possible diff), `crates/protocol/src/` ONLY for a NEW additive module (e.g.
  `daemon_msg.rs`) + its `lib.rs` one-line `mod`/`pub use`. NOT YOURS: `envelope.rs`, `buf.rs`,
  everything in `crates/mfd`, `crates/shape`, `bench/**`, `daemon/spikes/**`, `docs/**`. Stop and
  report if an item seems to need one.
- Product-diff audit with every report: `git diff <base> --stat` — anything outside YOURS is
  residue.

## 4. Discipline

Per `docs/agent-workflow.md` (read §6-§7): absolute paths, `git -C <abs>` everywhere (cwd resets
between tool calls); bite-check every test that guards a behavior (commit first, mutate on a
scratch clone via `git clone` never `cp -r`, prove the mutation landed, right-reason failure,
restore from snapshot never `git checkout`-family); no verdict through a pipe — file + bare exit
code; kill every child you spawn, paste the process-tree check; NEVER invoke the `claude` CLI;
LOCAL-ONLY — never push. `cargo test --workspace` and clippy `-D warnings` green at every commit
you report; baseline at base: 341 passed / 0 failed / 1 ignored (your new tests add to it).

The no-orphan and kill-<2s acceptances are BEHAVIORS — each needs a test that fails when the
mechanism is removed (e.g., Job Object creation deleted → orphan detected by the test's own
process-tree check). "Does anything conclude from an absence?" applies doubly to process checks:
an empty process-tree grep is only evidence if you prove the check can see a process it should
(positive control).

## 5. Report

Status; commit SHAs (one per coherent step, your judgment on granularity); the message-type
schema you defined; the spawn-interface seam signature 2.4 will fill; per-acceptance verification
with pasted output (including the wedged-child kill timing and the process-tree checks with
positive controls); bite-check table; product-diff audit; concluding-from-absence answer.

It is always OK to stop and escalate with findings. If a constraint above looks wrong once you
are in the code, say so with reasoning rather than implementing something you believe is
incorrect — that override has been right three times in this project's history.
