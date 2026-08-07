# Task 2.10 — Background monitors, notify-don't-poll

**Status: NOT DISPATCHABLE YET.** Written 2026-08-06, ahead of its dependencies, while the 2.7/2.11
gate evidence and the 2.9a spike findings are fresh. **Deps 2.8 and 2.9b are both unsatisfied**: 2.8
is implemented at `ff1d497` on `leg/p2-diff-since-mark` and sitting in its review gate; 2.9b has not
started. Nothing below may be dispatched until both are merged to `p1-l2-mcp`.

**File:** `crates/manifoldd/src/monitors.rs`
**Size:** M (roadmap). **Deps:** 2.8, 2.9b — see `docs/roadmap/phase-2-session-daemon.md` task 2.10.
**Roadmap acceptance, verbatim:** *"event within one event-loop tick; code review confirms no polling
interval (needs both 'changed' 2.8 + 'waiting' 2.9b)."* §1 below explains why the first clause is not
executable against the daemon that exists, and what replaces it.

---

## ORCHESTRATOR DECISIONS — ALL SEVEN RULED 2026-08-06

> [!important] RULINGS. All seven recommendations below are **ADOPTED**, with two amendments (D1, D3).
> The drafter's reasoning is accepted as written and is not restated here; only the deltas and the
> consequences are. The section header below is retained as the record of what was asked.
>
> - **D1 — ADOPTED (a), AMENDED.** In-process event bus + cursor-addressed `GetEvents { since }`;
>   durable log deferred to 2.12. **Amendment: the call MUST support a blocking wait
>   (`GetEvents { since, wait_ms }`) that parks until an event arrives or the timeout expires, and
>   that wait MUST be `Condvar`-driven per D2(b) — not a sleep loop.** Without this the design
>   degenerates into precisely the polling loop the product exists to kill: a non-blocking
>   cursor-addressed pull returning "nothing yet" is a poll wearing a cursor. The drafter's own
>   justification for (a) — *"one call that returns when something actually changed satisfies the
>   product claim; N calls returning 'nothing yet' does not"* — is only true of a call that blocks,
>   so this amendment is what makes the accepted reasoning load-bearing rather than aspirational.
>   **This is an acceptance criterion, not advice**: an implementation whose `GetEvents` can return
>   empty before `wait_ms` has elapsed FAILS the gate.
> - **D2 — ADOPTED (a) + (b); (c) REJECTED.** A tokio migration is not an M-sized task and is not
>   what 2.10 is for. The two pre-existing pollers — `CONSUMER_POLL`
>   (`crates/manifoldd/src/spawn/pty/bridge.rs:75`) and `PUMP_POLL`
>   (`crates/manifoldd/src/vt_grid.rs:73`) — are **named and excluded by this ruling**, and the
>   exclusion belongs in the acceptance list so the reviewer is not left to adjudicate it. A latency
>   bound is measured; "one event-loop tick" is struck as unexecutable (there is no event loop).
> - **D3 — ADOPTED (a), WITH A SEQUENCING ORDER.** 2.9b owns the per-session assembly; 2.10 verifies
>   it exists as a **dispatch precondition** and does not build it. **Amendment: this ruling is
>   binding on 2.9b's brief, which is not yet written — 2.9b's brief MUST explicitly assign the
>   assembly of `VtGrid` + `Osc133Scanner` + input-state per live registry session, fed from
>   `Session::terminal()`.** If it does not, 2.10 silently grows an L-sized job inside an M-sized box.
>   Recorded on the 2.9b task so it cannot be lost between briefs.
> - **D4 — ADOPTED.** Implicit, one monitor per session, no client-supplied predicates in 2.10
>   (a predicate language is a 2.12 API-design question and is speculative here). Coalesce per
>   `(session, kind)` while undelivered, carrying a count; bound retention and disclose overflow as an
>   explicit lagged variant modeled on `GridHealth::Lagged`
>   (`crates/manifoldd/src/vt_grid.rs:90-101`) — a hole is reported, never rendered as if correct.
> - **D5 — ADOPTED (a).** 2.10 is **NOT DISPATCHABLE** until 2.8 and 2.9b are merged. This brief is
>   prep, deliberately written ahead of dispatch. 2.10 may not edit 2.8's files under any circumstance.
> - **D6 — ADOPTED (b).** The event carries `{session, kind, seq, offsets, count}`; the client fetches
>   with `term_output(since)` on 2.8's offsets. An event carrying output re-imports the spam this
>   layer exists to delete, into a surface the agent receives **unprompted** — the worst possible
>   place for it, and directly against the product thesis.
> - **D7 — ADOPTED (a).** Emit heuristic-confidence waiting events tagged with confidence AND
>   instrumentation state. (b) is the silent degradation `docs/p2-open-decisions.md` §1 ruling 3
>   forbids, and on an uninstrumented Windows shell — **the default box** — it yields a monitor that
>   never fires and is indistinguishable from a dead one. That is this task's central hazard; (b)
>   walks straight into it.
>
> **Cross-cutting note carried into the acceptance list:** D1's blocking wait and D7's
> never-silently-quiet requirement are the same hazard viewed from two sides. A monitor that is quiet
> because nothing happened and a monitor that is quiet because it is dead must be **distinguishable
> by the client without reading our source.** Every acceptance criterion that concludes from quiet
> must name the instrument that proves the mechanism was alive.

### What was asked (retained as the record)

Seven. Each carries the orchestrator's recommendation; none is settled. Recommendations are written
as recommendations deliberately — implementing one before it is ruled buries a decision in prose,
which is what this section exists to prevent.

### D1 — There is no delivery mechanism for an event, and the roadmap does not name one

`server.rs` is a thread-per-connection blocking accept loop where **a connection carries no state and
one request gets one response** (`crates/manifoldd/src/server.rs:12-17`, and the module comment says
this is the *supported* shape, chosen on spike 2.1 §5's finding that Codex reaches the daemon through
a short-lived shim). There is no server-push frame, no subscription, no long-lived connection, and
**no tokio anywhere in the daemon** despite the spec's §10 sketch.

Options: **(a)** 2.10 builds an in-process event bus plus a cursor-addressed pull (`GetEvents { since
}`), and 2.12 does delivery; **(b)** 2.10 adds a streaming/subscription frame to the daemon protocol;
**(c)** (a) plus a durable per-session event log so a client that reconnects can resume from a cursor.

**Recommendation: (a), with (c) deferred to 2.12 unless the owner wants replayable events now.**
Reasoning: `term_events` is an **MCP tool** (roadmap 2.12) — request/response by construction, and
neither the Codex CLI nor a generic MCP client is guaranteed to consume an unsolicited server→client
notification. "Notify-don't-poll" in `docs/spec.md` §1 and §7 is a claim about **the agent's token
spend** — killing the documented ~1M-token background-polling failure class — not a claim about the
daemon's internal threading. One call that returns when something actually changed satisfies the
product claim; N calls returning "nothing yet" does not. Option (b) is a protocol change on the eve
of 2.12 and buys nothing (a) does not.

### D2 — "Within one event-loop tick" is unexecutable as written, and the ban on polling intervals collides with existing code

There is no event loop. The daemon is `std::thread` + `mpsc`, and **the two existing consumers already
poll on a 100 ms timer** because `mpsc` cannot be woken from the receiver's side: `CONSUMER_POLL`
(`crates/manifoldd/src/spawn/pty/bridge.rs:75`) and `PUMP_POLL`
(`crates/manifoldd/src/vt_grid.rs:73`). Both are documented as stop-flag liveness, not as a
notification path — but a reviewer applying "code review confirms no polling interval" literally to
2.10's diff will find a timer on the wire between the PTY and the monitor, and be right.

Options: **(a)** restate as *"the notification is emitted on the same thread turn that applies the
causing event; this task introduces NO new timed wait on the notify path, and the pre-existing two
are named and excluded"*, with a measured latency bound instead of a "tick"; **(b)** additionally
require a `Condvar` wakeup so the monitor never adds a poll of its own; **(c)** convert the daemon to
tokio.

**Recommendation: (a) + (b). Reject (c)** — a runtime migration is not an M-sized task and is not
what 2.10 is for. State the exclusion explicitly in the acceptance list so the reviewer is not left
to adjudicate it. §2 below turns this into a criterion that a timer-driven implementation fails.

### D3 — Nothing assembles the per-session subsystems, and 2.10 is the first task that cannot work without them

Verified on trunk `c12b4d9`: **no `VtGrid`, `Osc133Scanner`, or `Recorder` is ever constructed for a
live registry session.** The only `subscribe()` calls outside `spawn/pty/**` are in that module's own
tests. 2.5, 2.7 and 2.11 shipped as libraries with fixture tests. 2.10 needs a live grid **and** a
live scanner **and** a live input-state per session, all fed from `Session::terminal()`.

Options: **(a)** 2.9b owns the assembly — its roadmap acceptance already reads *"2.9b real module vs
live 2.5 grid"*, so it cannot avoid building it; **(b)** 2.10 owns it; **(c)** a separate wiring task
between them.

**Recommendation: (a), and 2.10 verifies the assembly exists as a dispatch precondition rather than
building it.** If 2.9b's brief does not assign this explicitly, 2.10 silently grows an L-sized job
inside an M-sized box — which is the shape of estimate failure this roadmap's sizes are supposed to
prevent. **This decision must be made before 2.9b's brief is written, not before 2.10's dispatch.**

### D4 — "Monitor" is undefined: implicit per session, or registered by a client with a predicate?

The roadmap names only the two inputs. Unspecified: registration, coalescing, retention, and whether
a client can express *what* to watch for.

**Recommendation: implicit, one monitor per session, no client-supplied predicates in 2.10.** A
predicate language is a 2.12 API-design question and is speculative here. Coalesce per
`(session, kind)` while undelivered and carry a count; bound retention and disclose overflow as an
explicit lagged variant modeled on `GridHealth::Lagged` (`crates/manifoldd/src/vt_grid.rs:90-101`),
whose doc comment states the reason: a hole must be reported, never rendered as if it were correct.

### D5 — 2.8's API is not final, and 2.10 consumes it

2.8 is frozen at `ff1d497` **pending its gate**, not merged. Options: **(a)** dispatch 2.10 only
after 2.8 and 2.9b merge; **(b)** let 2.10 define a narrow internal trait and adapt.

**Recommendation: (a).** It is already the roadmap's ordering and the resume sequence's
(`docs/RESUME-2026-08-05.md` §7.6), it costs nothing, and it removes a whole class of rework. 2.10
must not edit 2.8's files under any circumstance — see §4.

### D6 — Does an event carry the output, or a pointer to it?

Options: **(a)** the event carries the changed text; **(b)** the event carries
`{session, kind, seq, offsets, count}` and the client fetches with `term_output(since)`.

**Recommendation: (b).** The product thesis is token thrift (`docs/spec.md` §7); an event that
carries output re-imports the spam the layer exists to delete, and pushes it into a surface an agent
receives *unprompted*. `term_output(since)` on 2.8's offsets is already the fetch path in the roadmap
(2.12).

### D7 — Must a monitor emit "waiting" when the verdict is heuristic?

`docs/p2-open-decisions.md` §1 ruling 3 forbids any consumer from silently degrading. On
`Uninstrumented` and `PartialNoCommandMark` shells the waiting signal is heuristic-only; 2.9a
recommendation 5 (`daemon/spikes/input-state-2.9a.md` §11, currently on `leg/p2-input-state-spike`,
lands when 2.9a merges) says confidence rides on the state **specifically so 2.10 and 2.12 can decide
whether a notification is warranted**.

Options: **(a)** emit heuristic-confidence waiting events, tagged with confidence and instrumentation
state; **(b)** emit only where OSC133 makes the verdict authoritative.

**Recommendation: (a).** (b) is exactly the silent degradation ruling 3 forbids — on an
uninstrumented Windows shell, which is the *default* box, it produces a monitor that never fires and
is indistinguishable from a dead one. That is this task's central hazard (§2), and (b) walks into it.

---

## 1. What to build

A per-session monitor that turns two existing signals into **events a client is told about, rather
than events a client discovers by asking repeatedly**:

- **"changed"** — from 2.8's diff engine, on new output since the client's mark.
- **"waiting"** — from 2.9b's input-state module, on a transition into an awaiting-input state.

Plus the surface a client reads them from, per D1's ruling. Nothing else. Every event crosses a
boundary where the caller is an **external MCP client** (2.12 consumes these; 2.14 puts the Codex CLI
behind that) — so **the same reasoning that made 2.8 KEEP explicit error variants applies here:
failure and degradation modes are named variants the caller matches on, never `debug_assert!` (which
compiles out of release) and never a plausible-looking default.** An external client cannot read our
source to find out what an empty result meant.

## 2. The central design constraint — design the instrument first

**"No poll happened" and "the notifier is dead" produce identical observations.** So does "the session
was genuinely quiet" versus "the monitor thread panicked at startup". A test that asserts *no event
arrived* is, by default, also passed by a monitor that can never emit anything at all.

This is `docs/agent-workflow.md` §7 and its sibling shape (two mechanisms, one end state) landing on a
feature whose entire value proposition is an absence. Read that section before designing a single
test. Three requirements follow, and they are acceptance criteria, not advice:

1. **Every negative assertion is preceded by a positive liveness assertion from a DIFFERENT
   mechanism than the one under test.** A monotone counter the monitor advances for each input it
   consumed — regardless of whether that input warranted an event — is the cheap version. Assert the
   counter moved, *then* assert no event fired. An assertion on the count is a read number; an
   assertion on silence is not.
2. **The instrument must distinguish "event caused by the signal" from "event caused by a timer."**
   Both produce an event and the same final state. The discriminator that works here: deliver the
   signal at a moment uncorrelated with any interval and assert the delivery latency is bounded **far
   below the smallest existing interval constant** in this daemon (100 ms — D2 names both). An
   implementation that piggybacks on `PUMP_POLL` cannot pass a single-digit-millisecond bound, and no
   amount of test-passing hides it. Report max latency over many transitions, never the mean.
3. **Prove the emitter can be killed and that the tests notice.** Disable only the emit call, keep
   everything else, and confirm the suite goes red — the §6 bite-check discipline applied to the one
   guard whose failure mode is silence. If the suite stays green, the coverage is decorative.

## 3. Acceptance criteria — a reviewer must be able to diff against this list

Each item is independently checkable, and each names where its prior artifact is written down.

1. **No new timed wait on the notify path.** The diff introduces no `sleep`, `recv_timeout`,
   interval constant, or equivalent between the causing signal and the emitted event. The two
   pre-existing timed waits are excluded by name and location — `CONSUMER_POLL`
   (`crates/manifoldd/src/spawn/pty/bridge.rs:75`) and `PUMP_POLL`
   (`crates/manifoldd/src/vt_grid.rs:73`) — and the report states, per file, that neither was moved
   onto the notify path. *Evidence:* the diff, plus §2.2's latency bound.
2. **Latency bound measured, not asserted.** Max end-to-end signal→event latency over ≥100
   transitions, reported as a number with the max, and bounded well under 100 ms. *Evidence:* pasted
   run output.
3. **Liveness is proven independently for every negative test.** Each test asserting "no event"
   first asserts the monitor consumed the triggering input, via a mechanism that is not the event
   itself. *Evidence:* the reviewer can point at the positive assertion preceding each negative one.
4. **Killing the emitter turns the suite red.** A mutation disabling only the emit path fails ≥1
   named test for the right reason. *Evidence:* the bite-check table, with proof the mutation landed
   AND compiled (`docs/agent-workflow.md` §6 — do not skip the compiled half).
5. **"changed" events come from 2.8's engine and are absent-safe.** When `diff_since_mark` yields its
   no-output-span outcome the monitor surfaces that state as a distinct variant. It never emits a
   silent quiet and never emits a "changed" that was computed without a diff having run. *Cited:*
   `docs/p2-open-decisions.md` §1 ruling 3, and `docs/briefs/p2-task-2.8-diff-since-mark.md` caveat 3.
6. **"waiting" events carry confidence and instrumentation state.** Per D7's ruling and 2.9a
   recommendation 5, written at `daemon/spikes/input-state-2.9a.md` §11. A client can tell an
   OSC133-authoritative waiting event from a heuristic one without reading our source.
7. **Every failure and degradation mode is a named variant reachable by an external client** — no
   `debug_assert!`, no silent default. *Rationale recorded here:* 2.12/2.14 make the caller external.
8. **Overflow is disclosed, and the healthy path asserts a read number.** Bounded queues; an overflow
   surfaces a lagged variant carrying a count, modeled on `GridHealth::Lagged`
   (`crates/manifoldd/src/vt_grid.rs:90-101`). A test asserts `dropped == 0` on the healthy path, not
   merely the absence of a complaint.
9. **Coalescing is observable and counted.** N rapid changes while undelivered produce one event
   carrying N, and the test asserts N — not "at least one".
10. **Teardown parity.** Monitors stop bounded, join, and leak no thread; the report **diffs which
    teardown assertions the existing suites carry** (`crates/manifoldd/tests/daemon_2_3.rs`,
    `crates/manifoldd/tests/daemon_2_4.rs`) against which ones now apply to monitors, and states
    explicitly which are re-earned and which do not apply. *Cited:* `docs/agent-workflow.md` §2,
    acceptance-parity rule.
11. **At least one PowerShell arm.** Windows/ConPTY is the primary platform and PowerShell is the
    shell most likely to behave differently — and under an uninstrumented profile it is the shell
    where a dead monitor is hardest to distinguish from a quiet one.
12. **`MANIFOLD_HOME` is set to a scratch directory in every test and harness run.** The bench
    harness throws if a config would read the owner's real store; that guard stays.
13. **Baseline green at the reported commit.** `cargo test --workspace` and
    `cargo test -p manifoldd --features win32-fault-injection`, plus clippy under `-D warnings` in
    both configurations. Trunk baseline at the time this brief was written: **501 / 0 / 8** workspace,
    **157 / 0 / 7** fault-injection, clippy exit 0 both — orchestrator-measured after the 2.7 and 2.11
    merges. **Re-measure at dispatch**; 2.8 and 2.9b will have moved these numbers.
14. **The bite-check table and the absence question are both present in the report** — per
    `docs/agent-workflow.md` §6 and §7. Do not paraphrase those sections; read them.

## 4. File ownership

**YOURS:** `crates/manifoldd/src/monitors.rs` and its test module; a new integration test
(`crates/manifoldd/tests/monitors_2_10.rs`); the module registration line in
`crates/manifoldd/src/lib.rs`; **additive only** variants/fields in
`crates/protocol/src/daemon_msg.rs`; and the minimal wiring in `server.rs` / `registry.rs` that D1's
ruling requires — if the ruling turns out to need more than minimal wiring, **stop and report** rather
than expanding.

**NOT YOURS — stop and report if you need one:**

- `crates/manifoldd/src/diff.rs` and `diff/tests.rs` — **task 2.8**, frozen at `ff1d497` under its
  review gate. Consume it; do not touch it, and do not assume its API is final until it merges.
- `crates/manifoldd/src/input_state.rs`, `wedge_detectors/` — **task 2.9b**.
- `daemon/spikes/**` — measurement evidence, **read-only**, including the 2.9a spike directory.
- `crates/protocol/src/envelope.rs` — **FROZEN** since 2.4. Also `buf.rs`.
- `crates/manifoldd/src/vt_grid.rs`, `osc133.rs`, `recorder.rs`, `spawn/**` — merged subsystems.
  Read them; if one needs a change, report it with reasoning instead of making it.
- `crates/mfd`, `crates/shape`, `bench/**`, and `docs/**` other than your own session log.

**Product-diff audit with every report:** `git diff <base> --stat`. Anything outside YOURS is residue
and must be explained.

## 5. Method

Follow `docs/agent-workflow.md` in full — **§6 (bite-check discipline, including the EOL traps and the
proof that a mutation landed and compiled) and §7 (concluding from an absence) are mandatory reading
before you write a test.** That file is the single source of truth for both; this brief deliberately
does not restate them, because restated guidance goes stale in copies nobody thinks to update.

Task-specific, on top of that:

- **Absolute paths for every file operation; `git -C <abs-path>` for every git command.** cwd silently
  resets between tool calls in this harness.
- **Scratch copies are `git clone`, never `cp -r`, and every scratch directory AND log file carries
  your agent-unique prefix** (e.g. `mon-*`).
- **Never read a verdict through a pipe.** Redirect to a file, capture `$?` on the bare command, then
  grep it. `cargo test --workspace` emits one `test result:` line per binary — sum them.
- **Never run `cargo fmt`** (`--check` fails at base, pre-existing).
- `daemon_2_3`'s drain tests are **load-flaky** under concurrent builds; re-run that binary in
  isolation before reporting such a failure.
- **Windows MAX_PATH:** a scratch clone's default `target/` can exceed 260 characters; use a short
  `CARGO_TARGET_DIR`.
- Repo is **LOCAL-ONLY**: no remotes exist, never push. **Never invoke `claude -p`** — it spends the
  owner's paid quota.

## 6. Report

Status (`DONE` | `DONE_WITH_CONCERNS` | `BLOCKED` | `NEEDS_CONTEXT`); commit SHAs; per-acceptance-item
verification with pasted output in the order of §3; the measured latency table (max, not mean); the
bite-check table including the emitter-kill mutation and its landed-and-compiled proof; the teardown
parity diff; the product-diff audit; and the §7 absence question answered for **this** task —

> "No event fired" is produced both by a correctly-quiet session and by a monitor that is dead,
> mis-wired, or never started. For every place you concluded from silence: what proved the mechanism
> ran, and is that proof a different mechanism from the one under test?

— followed by a sweep for siblings. On this project the answer to "just the one?" has never been yes.

Finally: **anything you noticed but deliberately did not change.**

**It is always OK to stop and escalate. Bad work is worse than no work**, and you will not be
penalized for escalating. If a ruling above looks wrong once you are in the code, **say so with
reasoning rather than implementing something you believe is incorrect** — three implementers on this
project overrode an orchestrator ruling and all three were right.
