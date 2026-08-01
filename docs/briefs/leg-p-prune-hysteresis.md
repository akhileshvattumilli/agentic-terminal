# Leg P — prune hysteresis (gap 16) + stale-comment cleanup (gap 19)

Full rationale: `docs/p1-step1-rulings.md` gap 16. Read that section before starting; this brief
gives you the task, not the argument.

## Why this ships before the dogfood burn-in

`docs/NEXT-STEPS.md:50-53` measures added latency at the **END** of the 1–2 week dogfood. If the
degeneration below is still present, 1.11 will measure the degraded steady state and publish it as
"the" per-command overhead of Manifold. The number would be wrong and the mistake would be invisible.
That is the whole reason this is a leg and not a parked cleanup.

## The defect

`over_trigger_count` fires at `>= max_buffers` (`crates/mfd/src/hook/prune.rs:171`) while the eviction
loop's break condition is `count <= max_buffers` (`prune.rs:223`). Once the store holds 500 committed
directories, every subsequent command runs a **full store pass to evict exactly one directory**:
`read_dir`, then `buf::is_committed` per dir — which is a `read_to_string` **plus** a serde parse of
every `meta.json` (`crates/protocol/src/buf.rs:103-110`) — a `metadata()` per dir for mtime, another
`metadata()` on each `raw.out`, a sort, then `prune_session_index` reading every session file.

The module's own doc says this is exactly what the trigger exists to prevent: *"Summing the store's
size means stat-ing every buffer — tens of milliseconds on a store of a few hundred — which is not
affordable per spawn"* (`prune.rs:32-36`).

**The one-character `>=` → `>` fix does NOT work.** It only moves the parking point to 501; the pass
still runs on every command. The degeneration is caused by the trigger and the eviction target being
the **same number**, so aligning the boundary operator cannot fix it. Do not ship that.

## The fix — hysteresis via a low-water mark

Evict below the trigger point so the next N writes do not re-trigger. Roughly:

```rust
let low_water = max_buffers - max_buffers / 10;   // 450 when max is 500
let low_bytes = max_bytes - max_bytes / 10;
// at prune.rs:223
if count <= low_water && total_bytes <= low_bytes { break; }
```

**Use the percentage form, not `max_buffers - 1` or a fixed constant.** Existing prune tests use caps
of 1 and 3, where integer division leaves the value unchanged (`3 - 3/10 == 3`), so the percentage
form keeps them green while a `- 1` form silently breaks
`buffers_from_an_earlier_session_are_evicted_oldest_first` (`crates/mfd/tests/prune_1_7.rs:139-156`,
which asserts exactly 3). If you find a better shape, argue for it — but you must show what it does to
those two caps.

### Invariants you must not break

- **The keep-recent floor's refusal-to-clamp** (`prune.rs:179-182`) is deliberate and documented. Do
  NOT clamp `keep_recent` down to `low_water`; that inverts the documented "the refusal wins" rule.
  The floor is implemented as `.skip(keep_recent)` on a newest-first list (`prune.rs:222`), which is
  independent of the break condition — lowering the target only walks further up the tail.
- **The byte path needs the same treatment** or it degenerates identically at 512 MiB. The break is a
  conjunction; both halves must move together.

  > **CORRECTED 2026-07-28 — this line was wrong when written.** There is no store-total byte trigger,
  > so the byte path does NOT degenerate identically. `maybe_prune` bails with
  > `if just_wrote < LARGE_WRITE_BYTES && !over_trigger_count(...) { return; }` (`prune.rs:162`), where
  > `just_wrote` is the size of the single buffer just stored (`prune.rs:152`);
  > `DEFAULT_MAX_STORE_BYTES` is read at `prune.rs:184` *inside* `prune()` as an eviction target, never
  > as a trigger. So `low_bytes` changes pass **frequency** by exactly zero. It still ships and is
  > still correct, for a narrower reason: without it the store rests exactly at the byte cap whenever
  > bytes bind, so each subsequent ≥1 MiB write evicts ~1 buffer, whereas with it eviction is batched.
  > The implementer disputed this line during the leg and was right; `prune.rs:238-243` states the
  > limitation in the code. Confirmed independently by the reviewer. Full adjudication:
  > `docs/p1-step1-rulings.md` gap 16. Left in place rather than deleted so the correction is legible.
- **Same-session protection** (`prune.rs:226-228`) is untouched.
- **Uncommitted dirs are never evicted** (`prune.rs:196-200`) — deliberate, leave it.

### Residual you must document rather than hide

If `keep_recent >= low_water` the store can never reach the mark and the pathology returns. Defaults
(100 vs 450) are safe; `MANIFOLD_KEEP_RECENT=500` with `MANIFOLD_MAX_BUFFERS=500` reopens it. State
this in a comment. Closing it properly needs "did the last pass evict anything" state that this module
does not have — do not add that state; just document the edge.

## The test that must fail today

There is no instrumentation counting prune passes (`MFD_HOOK_LOG` records only "hook fired",
`crates/mfd/src/main.rs:229-236`), so assert the observable consequence: **after a pass the store must
sit strictly below the cap**, which is the property guaranteeing the next write does not re-trigger.

Sketch — adapt to the file's existing helpers, and note a cap ≥ 10 is required to observe hysteresis
at all under the percentage form:

```rust
#[test]
fn a_pass_leaves_headroom_so_the_next_write_does_not_re_trigger() {
    // cap 10, floor 2; seed 12 buffers from an EARLIER session so same-session
    // protection does not mask the result (pattern: prune_1_7.rs:139-156)
    // ... then one more write, then:
    assert!(n < 10, "prune left the store at the cap ({n}); the next write re-triggers a full pass");
}
```

Today it lands on exactly 10 and fails. With the fix it lands at or below 9.

**Also add a test pinning the trigger-vs-pass relationship itself.** No existing test drives
`maybe_prune`'s trigger — all 7 tests call the full pass directly, which `prune.rs:176-177` says is
deliberate. That is why this defect survived. Your new coverage should close that specific hole.

## Secondary: gap 19 + the parked stale comments

Three comments claim "pruning is task 1.7" as future work. 1.7 shipped. Fix all three:
`crates/mfd/src/hook/store.rs:23-28`, `store.rs:67`, and `crates/protocol/src/buf.rs:30-32` (this
third one is NOT on the `NEXT-STEPS.md:77` list — it was found during investigation). Comment text
only. If either file needs a real code change to make a comment true, stop and report instead.

## File ownership

**YOURS:** `crates/mfd/src/hook/prune.rs`, `crates/mfd/tests/prune_1_7.rs`,
`crates/mfd/src/hook/store.rs` (comments only), `crates/protocol/src/buf.rs` (comment only), and this
brief.

**NOT YOURS — stop and report if you need one:**
- `bench/**`, `crates/shape/**`, `crates/mfd/tests/pipeline_1_6.rs`, `crates/shape/src/stages/**` —
  owned by a **concurrent** leg (leg/p1-fixture-tr). Do not touch them for any reason.
- `crates/mfd/src/hook/post.rs` — owned by a later leg. If your fix genuinely requires changing the
  `housekeep` call site at `post.rs:131` / `:436` / `:450-457`, **stop and report** rather than edit.
- `docs/p1-open-decisions.md`, `docs/NEXT-STEPS.md`, `docs/HANDOFF-p1.md`,
  `docs/p1-step1-rulings.md` — orchestrator-owned. Report what should change; do not edit them.
- `probes/**` and `bench/*/results/**` are frozen records. Never edit.

## Verification

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MANIFOLD_HOME=<a scratch dir>          # MANDATORY in every test and manual run
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Baseline measured by the orchestrator on this tip: **322 passed / 0 failed / 1 ignored**, clippy
clean. Report YOUR observed numbers, never assumed ones.

## Discipline

Read `docs/agent-workflow.md` §6 and follow it. **Bite-check every new test**: commit first, then
revert one fix at a time, run only the covering test, confirm it fails **for the right reason** (read
the message), then restore **from a scratchpad copy — never any `git checkout` variant**, including
`git checkout-index`. Two sessions destroyed their own uncommitted work that way. Give me the
bite-check table.

If you add more than one guard, prove each one **alone** — two new guards that mask each other both
pass while either is broken. That happened in this phase.

Answer explicitly: **does anything you wrote conclude from an absence?** i.e. does any check treat "X
did not happen" as evidence without independently proving X was attempted, using something other than
the thing under test? Then: is that a one-off or a pattern — sweep for siblings.

Repo is **LOCAL-ONLY**: no remotes exist. **NEVER push, never add a remote.** Committing to
`leg/p1-prune` is expected and correct.

It is always OK to stop and say this is too hard, or that a ruling above looks wrong once you are in
the code — say so with reasoning rather than implementing something you believe is incorrect. Bad work
is worse than no work and you will not be penalized for escalating. Three implementers in this phase
overrode the orchestrator and were right.

## Report

Status (DONE | DONE_WITH_CONCERNS | BLOCKED | NEEDS_CONTEXT), commit SHAs, per-item `file:line`,
pasted verification output, the bite-check table, the measured steady-state improvement (passes per N
writes, before and after), and anything you noticed but deliberately did not change.
