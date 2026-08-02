# Leg R — recovery liveness guard (ruling 4) + gap 18

Full rationale: `docs/p1-step1-rulings.md` ruling 4. Read it before starting.

## The defect

Manifold has exactly one **fail-closed** path in an otherwise fail-open system: it can shape output
down to ~2 KB while no recovery mechanism exists to get the rest back. In that state the model is
told the full output is recoverable, handed a tool that is not registered, and given no fallback.

Concretely. The header emitted at `crates/mfd/src/hook/post.rs:577-584` reads:

```
[manifold:<id>] shaped 913,137→9,642 B - full output recoverable - recover: manifold_fetch_full(id="…")
```

The buffer's on-disk identity is `full_ref` = `mfd://buf/<id>` (`crates/protocol/src/envelope.rs:195-197`)
— a fake URI scheme that resolves to nothing, lives only in `meta.json`, and is never emitted to the
model. So with no `manifold` MCP server answering, the model reads "full output recoverable", finds no
such tool, has no path to try, and silently loses the output.

Nothing detects this. `init::mcp_state()` (`crates/mfd/src/init.rs:428`) is the only reader of the MCP
registry and its only caller is `init()` (`:503`). At `init.rs:505-508` the absent case prints an
ordinary line — no `WARNING:`, exit 0 — while the adjacent branch for a *missing binary* (`:496-501`)
does warn properly. There is no `mfd doctor`/`status`. A test's own module doc concedes the gap:
`crates/mfd/tests/dist_1_8.rs:11-14`, "nothing at run time notices until a model calls
`manifold_fetch_full` and finds no server."

## Check LIVENESS, not registration

The obvious guard — read `~/.claude.json` and look for the server — is the **wrong** guard, for two
reasons:

1. **Registration ≠ running.** The three realistic triggers are all cases where registration looks
   fine: **`/mcp disable`** (this project's own documented substitute for the prohibited
   `claude mcp remove`, `NEXT-STEPS.md:84` — so following our own instructions reaches the hazard);
   **`McpState::Stale`** (`init.rs:418`, a rebuild into a different target dir leaves registration
   pointing at a dead path); and **registered but failing to start**.
2. **Cost.** It is a per-command JSON parse of a 61 KB file that grows with project history, on a hook
   whose entire budget is ~170 ms of mostly-spawn.

So: `mfd-mcp` publishes a liveness signal into `$MANIFOLD_HOME`; the hook checks it with a `stat`.

**You choose the exact mechanism and justify it.** Options include a startup marker, a refreshed
heartbeat with a freshness window, a marker carrying the server's PID that the hook liveness-checks,
or something better. Whatever you pick, state its failure modes explicitly. Required properties:

- **Must not spuriously report "dead" before the server's first start.** A false positive disables all
  shaping — the token thesis dies silently and looks like Manifold simply not working.
- **Must detect `/mcp disable` within a live session.** That is the primary trigger; a
  write-once-never-updated marker does not detect it.
- **Must not cost a per-command parse of anything large.**
- **Must be testable without running a real MCP server.**

**Platform question you must answer before choosing, and it may need a probe:** does Claude Code start
MCP servers eagerly at session init, or lazily on first use? That decides whether a startup marker can
ever be missing at the time a Bash hook fires. `docs/l2-payload-contract.md` does not cover it. If you
cannot determine it from the docs or a cheap local observation, **stop and report** — do not guess and
do not build a mechanism whose correctness depends on the answer you did not get.

## Degraded behavior: fail OPEN to passthrough. Do not shape.

When the signal says no recovery is available: **pass the output through unchanged**. Do not shape,
do not emit a header.

Rationale, and it is asymmetric: passthrough costs a token optimization; shaping-without-recovery costs
data the model needed to do the task. Every other Manifold failure mode is fail-open; this is the one
exception and the point of the leg is to remove it.

Leave a diagnostic breadcrumb somewhere discoverable (a line under `$MANIFOLD_HOME`, not the model's
output) so the state is diagnosable rather than silent. Do not put a notice in the tool output — that
pollutes the model's context to report our own plumbing.

## Do NOT put the buffer path in the header

This is the obvious cheap fix and it is a **secret leak**. The store is raw by design: `store_raw`
writes bytes straight to disk with no redaction (`crates/mfd/src/hook/store.rs:107-114`), and every
model-facing path goes through `redact::read_time_pass` instead (`post.rs:280`,
`crates/mfd-mcp/src/tools.rs:517`). Pointing the model at `~/.manifold/buf/<id>/raw.out` so it can
`Read` the file bypasses redaction entirely. Recorded here so it is not rediscovered as an improvement.

## The design constraint that will bite you

**Every existing test drives the hook with no MCP server running.** A naive liveness guard turns the
entire suite into passthrough and hundreds of assertions collapse at once.

You need a test-visible way to assert liveness — and **that override must not be the thing under
test**. If tests set the same flag that production reads, and the guard is broken, tests still pass.
Design it so at least one test exercises the *real* signal path.

## Secondary: gap 18 — persisted output with empty inline stdout

`post.rs:108-110` bails on `combined.is_empty()` **before** `store_raw`. If a payload arrives with
empty inline `stdout` but a valid `persistedOutputPath`, the hook returns `None` and never ingests the
persisted file — losing exactly the largest outputs. No probe covers that combination
(`docs/l2-payload-contract.md:63-89` records only the clamped-to-30,000 cases) so it is unproven either
way, but the bail is unconditional and the fix is one condition.

`persistedOutputPath` handling lives inside `store_raw` today (`store.rs:81-98`), i.e. after the bail.
Treat this as a **separate commit** from the liveness work so it can be reviewed and reverted on its
own. If it turns out to be entangled, say so and leave it out — the liveness guard is the leg.

## File ownership

**YOURS:** `crates/mfd/src/hook/post.rs`, `crates/mfd-mcp/src/**` (startup signal only),
`crates/mfd/src/init.rs` (the `mcp_state` reporting at `:496-513` — make the absent case warn like its
neighbour), and whatever tests you add or must repair.

**NOT YOURS — stop and report if you need one:**
- `crates/mfd/src/hook/prune.rs`, `crates/mfd/tests/prune_1_7.rs` — just merged, leave alone.
- `bench/**` — out of scope for this leg entirely.
- `docs/p1-open-decisions.md`, `docs/NEXT-STEPS.md`, `docs/HANDOFF-p1.md`,
  `docs/p1-step1-rulings.md` — orchestrator-owned. Report; do not edit.
- `probes/**`, `bench/*/results/**`, `bench/corpus/**` — frozen records.

**Frozen interfaces — changing any of these needs owner sign-off, so ask first:** `Envelope`'s field
set, `ExitSource` (`Implied` was removed — do not reintroduce), the store layout
`~/.manifold/buf/<tool_use_id>/{raw.out,meta.json}`, the MCP server name `manifold`, and the four tool
names. A liveness marker is a NEW file under `$MANIFOLD_HOME`, not under `buf/` — keep it out of the
frozen buffer layout, the same way the session index did (`prune.rs` sessions dir is a sibling of
`buf/`, deliberately).

## Verification

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MANIFOLD_HOME=<a scratch dir>          # MANDATORY in every test and manual run
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Baseline on the tip you branch from: **325 passed / 0 failed / 1 ignored**, clippy clean (measured by
the orchestrator post-merge of Leg P).

## Discipline

Read `docs/agent-workflow.md` §6. **Bite-check every new test**: commit first, revert one fix at a
time, run only the covering test, confirm it fails **for the right reason**, restore **from a
scratchpad copy — never any `git checkout` variant**, including `git checkout-index`. Give me the
table. If you add more than one guard, prove each **alone**.

**Answer explicitly: does anything you wrote conclude from an absence?** This leg is *made of* absence
reasoning — "no marker" is being read as "no server". So be rigorous: what independently proves the
signal mechanism itself works, and is that proof different from the thing under test? Then say whether
it is a one-off or a pattern and sweep for siblings.

Repo is **LOCAL-ONLY**: no remotes exist. **NEVER push, never add a remote.** Never run
`claude mcp remove` — it deletes config and OAuth tokens; `/mcp disable` is the sanctioned equivalent.
Never run `bench/harness/run.mjs` without `--dry-run`; it spends real money.

It is always OK to stop and say this is too hard, or that a ruling above looks wrong once you are in
the code — say so with reasoning rather than implementing something you believe is incorrect. Bad work
is worse than no work. Four implementers in this phase have overridden the orchestrator and been right.

## Report

Status (DONE | DONE_WITH_CONCERNS | BLOCKED | NEEDS_CONTEXT), commit SHAs, per-item `file:line`, the
mechanism you chose **and its failure modes**, your answer to the eager-vs-lazy MCP startup question
and how you established it, pasted verification output, the bite-check table, how a test exercises the
real signal path rather than only the override, and anything you noticed but deliberately did not
change.
