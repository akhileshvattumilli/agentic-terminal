# `cargo-test-workspace-single-mid` — the control

This fixture exists to answer one question about its sibling `cargo-test-workspace-long`, and it is
deliberately as boring as possible.

## The question

The sibling measures `TestRunnerFailure` retention on the shipping path and finds **0 of 3** markers
retained. The strongest attack on that result is:

> You built a fixture designed to fail. Five crates, three failing packages, a flagged-line cluster
> at the tail — which is exactly what `truncate.rs`'s nearest-the-end-first funding rule feeds on.
> Of course the mid marker lost.

This fixture removes that variable. It is
`bench/tasks/repos/task1-cargo-mid-test-failure/` — the layout `docs/p1-step1-rulings.md` ruling 2
clause 5 itself nominated — **unmodified except for the filler counts**. Three crates, one failing
test, in the middle.

| | sibling | **this control** |
|---|---|---|
| crates | 5 | **3** |
| failing packages | 3 (early / mid / late) | **1 (mid)** |
| flagged lines | 25 | **9** |
| …of those, in the tail | 4 | **2** |
| …of those, in the head | 7 | **0** |

Fewer flagged lines at the end, and none at all in the head, means the *least* opportunity for a
tail-heavy payload to crowd out a mid-payload marker.

**A note on the attack as quoted above.** It says "nearest-the-end-first funding rule", which is how
the sibling's cause was originally described here — and that description was **wrong**; see
`../cargo-test-workspace-long/README.md` for the instrumented mechanism. The attack is quoted in its
original form because that is the objection this fixture was built to answer, and the answer does not
depend on which mechanism is correct: whatever the shaper does with a tail-heavy payload, this one is
not tail-heavy and loses its marker anyway. Under the corrected mechanism the control is if anything
sharper — its trailing region is *smaller* than the sibling's and still large enough to trigger the
same `keep_region_tail` → `break` path that abandons every earlier region unevaluated.

## The answer

**It starves it anyway.** `mfd shape` returns **1,026 B against the shipped 2,048 B
`max_shaped_bytes`** — half the budget unspent — and reports:

```
[manifold: 287 lines / 10426 bytes elided, including 8 error lines dropped to fit the budget …]
   Doc-tests zeta_filler
     Running `…\rustdoc.exe --edition=2021 --crate-type lib …`
error: 1 target failed:
    `-p textutils --test generated`
```

What survives names the package. Not which test, not which input, not why. `mfd detect` flags the
marker line (217), so the loss is **funding, not detection**.

So the sibling's 0/3 is not an artifact of three failures or of a tail-heavy flag distribution.

## Exactly what this controls for — and what it does not

Stated narrowly on purpose, because an earlier version of this page overclaimed in two directions.

**What it establishes:** the `TestRunnerFailure` retention loss replicates on an **independently
generated workspace** with a different crate count (3 vs 5) and a single failure instead of three,
with **zero** flagged lines in the head. The loss is therefore not a property of
`cargo-test-workspace-long`'s particular construction.

**What it does NOT establish, #1: it does not control for marker position.** Position is not the
operative variable. The sibling drops markers at **3.8%, 45.3% and 84.9%** of its capture alike — so
preserving a mid-payload position protects something that does not matter, and the sibling already
settles the question on its own.

**What it does NOT establish, #2: it does not show the design is failure-prone in general.** It
*shares* the actual confounder. Its trailing lines merge into one oversized region exactly as the
sibling's do, and it reproduces the loss through the **identical** mechanism — same
`keep_region_tail` path, same ~50% budget utilisation, same ~806 B rustdoc line funded, same output
shape. Two fixtures failing the same way through the same defect is **replication**, not independent
corroboration of the mechanism.

### On the equal filler growth

Both fillers were grown by the same amount (110 → 181), which keeps the single failure bracketed
between them where task1 put it. Measured, for the record:

| | marker line | total | position |
|---|---|---|---|
| task1, unmodified (110 fillers, warm) | 146 | 308 | **47.4%** |
| this control (181 fillers, warm) | 217 | 450 | **48.2%** |

**That is construction hygiene, not the guarantee** — it was mislabelled as the guarantee until
2026-07-28. Pinned by
`crates/mfd/tests/pipeline_1_6.rs::the_control_still_matches_task1s_construction` so it cannot drift
unnoticed, but if it ever does, that is a documentation question rather than a failed control.

## Provenance

Command, pinned by
`crates/mfd/tests/profile_1_5.rs::the_pinned_fixture_capture_command_is_a_test_runner_failure`:

```
cargo test --workspace --no-fail-fast --verbose || true
```

The trailing `|| true` is load-bearing: without it a failing test run exits non-zero, fires
`PostToolUseFailure`, and `crates/mfd/src/hook/post.rs` calls `record_failure`, which commits a
meta-only store record (`meta.json`, no `raw.out`) — no shaping, no replacement, ever.
`exit-code.txt` is `0`.

Capture, run from `workspace/`, the method recorded in `bench/corpus/manifest.json`, no TTY/PTY:

```sh
cargo test --workspace --no-fail-fast --verbose > /dev/null 2>&1 || true   # warm the cache
( cargo test --workspace --no-fail-fast --verbose || true ) > ../raw.stdout.txt 2> ../raw.stderr.txt
echo $? > ../exit-code.txt
```

**The warm cache is a requirement, not a convenience** — see the sibling's README for the measured
reason (`--verbose` prints a ~1 KB `rustc` invocation per compiled unit, so a cold capture overshoots
both the persistence floor and CC's 30,000-char clamp).

One post-processing step, the same as the sibling's: LF → CRLF, matching the other fixtures and this
repo's `core.autocrlf=true` checkout state. Nothing else — no padding, no hand-written lines, no
replicated blocks. The workspace is regenerated by:

```sh
node bench/injected-errors/cargo-test-workspace-single-mid/generate-workspace.mjs
```

`FILLER_TESTS = 181` is the only tuned number and the only difference from task1.

## Measured size

| | value | threshold | comparison |
|---|---|---|---|
| lines | **450** | 400, **strictly greater** → bar is 401 | **450 > 400** |
| bytes (worktree, CRLF) | **15,208** | byte threshold 20,480 | 5,272 under |
| bytes (worktree, CRLF) | **15,208** | `CC_PERSISTENCE_FLOOR_BYTES` 20,833 | **5,625 under** |

stdout 431 lines / 10,931 B; stderr 19 lines / 4,277 B.

Sized on **lines**, for the three reasons in the sibling's README: eligibility is strictly greater,
worktree CRLF and index LF differ by a byte per line, and `--verbose`'s absolute paths move the byte
total by ~30 B per character of directory depth. Only the line count is stable.

## Marker

One marker, because there is one failure — and that is the point of the fixture.

| marker | occurrences |
|---|---|
| `assertion failed: is_palindrome_ignore_case("Racecar")` | **1** |
| `Racecar` anywhere in the capture | **1** |

Eleven of `textutils`' twelve tests pass with the case-folding bug present, so the trailing
`error: 1 target failed:` block names the package and tells you neither which test nor which input.
This line is the only place the failing input exists.

The tail's `error: test failed, to rerun pass …` line was considered as a second marker and
**rejected**: it is restated (the same package name reappears in the `error: 1 target failed:`
block), so scoring it would pad the retention ratio with a marker whose loss costs nothing. See
`markers.json`'s `choosing-a-marker` note.
