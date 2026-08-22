# macOS startup capture implementation plan

> **For agentic workers:** Execute task-by-task with the existing orchestrator, sole implementer, and independent review gate. Parent must release the native gate before product edits.

**Goal:** Preserve the first prompt/output in registry-owned macOS PTY sessions for both input-state consumers and the monitor.

**Architecture:** Registry opts into a deferred PTY reader. A mutex/condition-variable gate precedes the first raw read and all publisher locking; the consumer and writer stay live. Registry activates output after subscriptions, monitor observer and map insertion, before starting the exit waiter. Direct raw spawn remains eager.

**Tech Stack:** Existing Rust std threads/channels/condvars, existing Darwin PTY backend, no dependency changes.

**Spec:** docs/briefs/2026-11-09-macos-startup-capture.md

## Global constraints

- macOS is the sole current delivery target. Windows work and Windows-only validation are deferred.
- All project source, Git, worktrees, downloads, dependencies, caches, builds, logs, profiles, history, temporary data and scratch files stay beneath `/Volumes/External 256/Projects/Agentic Terminal/`.
- Use the verified mounted drive, `scripts/external-env.sh`, non-login shells, absolute paths and `git -C`.
- No push, merge, installed tools, containers, paid benchmark, unrelated refactor, manifest or protocol change.
- Preserve per-file line endings. New regressions require baseline proof and compiled assertion-failing mutations in a separate external clone.

## Native gate prerequisite

- [ ] Parent confirms independent saved-native tests and drain witness gap resolved. Transfer only the reviewed deterministic drain test patch if directed; verify and commit it separately before startup changes.

## Task 1: Add an explicit deferred reader with safe cancellation

**Files:** spawn/pty/bridge.rs, spawn/mod.rs, spawn/pty/mod.rs; minimal Binding::spawn parameter plumbing in spawn/pty/{unix,windows}.rs.

**Interfaces:**

```rust
// Existing third-party/test spawners retain prior behavior.
fn spawn_deferred(&self, spec: &SpawnSpec) -> io::Result<Spawned> {
    self.spawn(spec)
}
// Terminal default is compatible with existing mocks.
fn activate_output(&self) {}
// Existing start stays eager; only new registry path opts into this.
pub fn start_deferred(/* same six arguments as start */) -> io::Result<Self>;
pub fn activate_output(&self);
```

- [ ] Add focused Bridge tests with an instrumented RawReader: eager start positively reads; deferred start is live but has not invoked RawReader; activation starts exactly one read stream; shutdown before activation invokes Reader::close and closes the tap without any raw read. A preactivation size/subscribe call must complete while a >CHANNEL_DEPTH scripted burst is pending.
- [ ] Run before-state tests. If compilation requires the new interface, record that as setup only; actual coverage comes from subsequent compiled mutations.
- [ ] Implement one private startup gate containing a boolean readiness state and condition variable, separate from Publisher.seq. Reader waits on it before reading; activation sets ready and notifies; shutdown closes Publisher then wakes the gate so its closed check exits without a read. All paths end in reader.close(). Eager start constructs an already-ready gate.
- [ ] Keep Consumer::run unchanged and draining. This avoids the rejected consumer gate, where a producer could fill its queue holding seq and deadlock InputState::attach at terminal.info().
- [ ] Thread one explicit deferred boolean through Binding::spawn; direct PtySpawner::spawn uses false, new spawn_deferred uses true. Choose Bridge::start or start_deferred inside each backend. No public configuration field.
- [ ] Run focused Bridge tests. Confirm no double-delivery, safe idempotent activation, and stop/drop cancellation independent of publisher lock.

## Task 2: Activate only after registry capture is ready

**Files:** registry.rs, tests/macos_startup.rs; narrowly necessary existing test seams only.

**Interfaces:** Registry::create calls SessionSpawner::spawn_deferred. After InputState::attach, SessionMonitor::attach, session.input_state.set and registry insertion, call terminal.activate_output(). Start waiter only afterward.

- [ ] Add deterministic scripted-spawner tests in registry unit scope. Its eager spawn publishes complete initial OSC133 A/B prompt output and waits for tap observation before returning; deferred spawn constructs a gated Bridge with the same queued reader. Thus reverting registry spawn_deferred to spawn deterministically loses startup data before attachment. Assert detector byte position, rendered grid prompt, and monitor replay capture exactly once without later output.
- [ ] Cover the second window using a terminal wrapper that releases startup on the second subscription in a mutant and positively waits for the detector to consume before observer attachment; the normal deferred path stays silent until registry activation. Avoid timing sleeps as evidence.
- [ ] Add real macOS startup test using a noninteractive zsh command that immediately writes OSC markers/prompt then remains silent, and another that exits immediately. Poll only state/output observations, never issue readiness input to repair capture.
- [ ] Add deferred raw-spawn cancellation/drop and failure-path coverage. Use existing wait-thread-failure seam for registry setup failure after activation; prove owned process gone externally. For cancellation while reader is gated, force kill/release/drop must return boundedly and Reader::close must run.
- [ ] Implement registry wiring and minimal comments. Do not change InputState internals unless test investigation proves the gate insufficient.
- [ ] Run focused tests plus direct raw-spawn/native lifecycle regressions.

## Task 3: Verify, commit and mutation-check the exact snapshot

- [ ] Run through external launcher, sequentially: `cargo test --offline --locked -p manifoldd --lib spawn::pty::bridge::tests:: -- --test-threads=1`; native macos tests; `--test macos_pty`; `--test monitors_2_10`; focused startup tests; scoped Clippy with only documented existing nonminimal_bool allowance.
- [ ] Save full logs with impl-startup-20261109 prefix, capture command exit directly, inspect assertions. Positive event/read/close signals precede negative assertions.
- [ ] Commit only owned product/tests and this plan as user identity, with no AI attribution; send parent exact SHA and file summary. Parent coordinates any separate docs commit.
- [ ] In a unique external clone at that SHA, mutate deferred reader gate to eager, registry spawn_deferred to spawn, activation before observer attachment, activation omission, and shutdown-gate wake omission. Each must compile, execute the intended test, fail its intended assertion and restore bytes exactly; bounded hang detection is a test assertion, shell timeout itself is aborted evidence.
- [ ] Parent dispatches independent quickreview/static/runtime verification from the exact committed clone. Fix findings in the same implementer tree and re-review delta until APPROVE.

## Scope check and decisions

The reader gate solves both attachment races because no event enters Bridge before Registry installs either consumer or observer. Holding only an independent startup mutex avoids terminal.info/resize seq contention. Activation occurs before the waiter so immediate exit cannot trigger the native 250ms drain deadline while capture remains unopened. Wait-thread failure cleanup still stops InputState, kills and releases the session through existing bounded cleanup. Raw eager clients retain their current contract. Very large startup output is backpressured by the kernel PTY before activation; no new replay heap is introduced. Existing post-activation subscriber lag behavior remains explicit and unchanged.

Native drain witness transfer and exact deterministic observer-window seam are pending measurement, not permission to claim coverage. If the observer seam needs more scope, report the concrete conflict before editing.
