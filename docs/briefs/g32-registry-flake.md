# Leg g32 — fix the pre-existing trunk flake in registry teardown test

**Task ID #32.** Written 2026-08-07 by the orchestrator. Read `docs/agent-workflow.md` first (§2 isolation, §6 bite-check + EOL, §7 absence), then this.

## The defect

`registry::tests::tearing_down_an_already_exited_session_still_reaps_the_tree`
(`crates/manifoldd/src/registry.rs:932`) asserts `seen.contains(&"force_kill")` over a
**non-blocking** `try_iter()`, so it reads "absent from what I drained" as "never happened."
Fails under load, passes 3/3 isolated. Verified pre-existing on trunk 2026-08-06 (see
`docs/RESUME-2026-08-06.md` §3.4, item #32) — not introduced by any merged leg.

This is exactly the shape `agent-workflow.md` §7 warns about: the test concludes from an absence
(nothing more in the channel *right now*) instead of from a proven event.

## Scope

- You own: the test(s) in `crates/manifoldd/src/registry.rs` (and only what a correct fix to this
  flake strictly requires — if the fix turns out to need a change to non-test registry code, STOP
  and escalate with findings first).
- NOT yours: everything else. `input_state.rs` and its corpora belong to a concurrent leg;
  `crates/mfd/**` and `bench/**` belong to another. Stop and report if you need any of them.

## Requirements

1. **Reproduce deterministically before fixing** (per the banked method finding: prefer a
   deterministic reproduction to a run count; a loaded instrument found what unloaded runs did
   not). A bounded-blocking drain (e.g. `recv_timeout` loop until the expected event or a
   deliberate timeout) is the expected shape; do not simply enlarge a sleep.
2. The fixed test must still assert the *mechanism* (`force_kill` observed), not merely the end
   state — see §7's "two mechanisms produce the same end state" trap.
3. Bite-check the fixed test (revert the fix essence, prove it fails for the right reason, restore
   from a scratch copy — never any `git checkout` variant).
4. Run it under load (loaded stress instrument / high `--test-threads` alongside the suite) and
   isolated; report both.
5. Full verification per `docs/RESUME-2026-08-06.md` §8 (both cargo test configs + both clippy
   configs), your own observed numbers.
