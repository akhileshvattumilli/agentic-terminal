# `cargo-test-workspace-long`

The corpus's only **shipping-path** retention fixture, and the only one that exits **0**.

Every other fixture in `bench/injected-errors/` is a *failing* command (`exit-code.txt` =
101 / 1 / 1 / 1). In production a non-zero exit fires `PostToolUseFailure`, where
`crates/mfd/src/hook/post.rs:79-82` calls `record_failure`, which commits a meta-only
store record (`meta.json`, no `raw.out`) — no shaping, no replacement, ever.
`harness.mjs` used to hardcode `hook_event_name: "PostToolUse"` for all of them and never
read `exit-code.txt`, so it was shaping and scoring payloads under an event that
structurally cannot occur. It now routes on exit code and prints those four as
`INELIGIBLE`.

## What it measures, and what it found

**It found that `TestRunnerFailure` does not retain.** At the shipped 2 KiB `max_shaped_bytes`, all
three markers are dropped. That is the honest result of the experiment, not a broken fixture.

It is **not** a detector gap: `mfd detect` flags all three marker lines (17, 204, 382), pinned by
`crates/mfd/tests/pipeline_1_6.rs::the_detector_flags_every_marker_in_the_workspace_fixtures`. Every
marker was seen and then not funded.

### The mechanism, measured

Instrumented 2026-07-28. This **corrects** an earlier description here that was wrong in both of its
clauses — see the correction note below, which is kept because the wrong version was quoted
downstream.

1. The four trailing `error: test failed` lines merge into **one 6,070 B region** (342..368), over
   the 2,560 B ceiling, so it goes to `keep_region_tail`
   (`crates/shape/src/stages/truncate.rs:384-413`).
2. That function walks the region backward with only a **cumulative** budget check and **no per-line
   width check**, so it funds an **810 B rustdoc line** as the 5th line it takes.
3. Control then hits `exhausted = true; break;` (`truncate.rs:197`), which skips `expand_anchors`
   (gated on `!exhausted`, `truncate.rs:201`) and **abandons regions #1–#18 — every panic block in
   the payload — without ever evaluating them.**
4. The run ends **928 B / 45% under budget**. Simulation reproduces `keep[362..368]` exactly,
   matching the observed output.

### The same result without `--verbose` — the most robust number in this fixture

The pinned capture command carries `--verbose`, which is the one genuinely unusual thing about this
fixture and the thing it had to be defended for twice. So the run was repeated on the **same
workspace** with it dropped — plain `cargo test --workspace --no-fail-fast || true`:

| | value |
|---|---|
| capture | **440 lines / 12,065 B**, exit 0, eligible |
| shaped | **1,644 B of 2,048 = 80% utilisation** |
| markers retained | **none of the three** |

This is stronger evidence than the 17,749 B figure, for two independent reasons.

**It is machine-independent, and that is proven rather than argued.** Without `--verbose` cargo
prints **relative** paths — verified, the capture contains **zero** occurrences of an absolute path
— so the depth-dependence documented below simply does not apply. The reviewer measured this in a
scratch directory and it was re-measured at this fixture's own home, two substantially different
path depths: **both give 440 lines / 12,065 B / 1,644 B shaped, byte-for-byte.** (Binary names still
carry content hashes, e.g. `generated-5afcde9892c1df5b.exe`, so a different toolchain could shift
the bytes. Path depth cannot.)

**It isolates the defect from "the budget was wasted on wide lines."** Utilisation rises from ~55%
to **80%** — so here the budget was mostly *not* squandered on an over-wide line — and the outcome
is identical. The 810 B rustdoc line is incidental, not causal.

Stated precisely rather than oversold: **one bare test name does survive here** —
`the_sum_to_four_is_ten`, in the `failures:` list of the last binary's block — where the `--verbose`
capture retained nothing at all. Still absent: every `panicked at` line, every assertion, all
expected-vs-actual values, and anything whatsoever about the **early** and **mid** failures. An agent
reading this output learns that one named test in one package failed, and nothing about the other
two failures or about why any of them failed.

### This is a defect, not a budget-tuning input

The distinction decides who fixes it. **The markers do not return until `max_shaped_bytes` reaches
8,192 B — four times the current budget** — because the waste is *structural*: a whole region
abandoned unevaluated, plus anchor expansion skipped. Raising the budget in 1.9b will not fix this.

### What the earlier version got wrong

Recorded rather than deleted, because it was quoted downstream and because both readings would have
aimed a fix at the wrong place.

- It said regions are funded "nearest-the-end-first" and therefore **"win the budget"** over the
  panic blocks. There is no competition — the loop breaks before those regions are ever considered.
- It blamed a region's `CONTEXT_BEFORE` lead-in escaping the `ANCHOR_MAX_SHARE_DEN` width rule. The
  lead-in is idx 342 at **175 B**, well under the 512 B anchor limit, and the 810 B line is idx
  **363 — interior** to the region, not the lead-in.

Either reading would have pointed a fix at re-ranking regions or at an anchor-width rule. Neither
would fix this.

**The second mistake was wrong in an informative way** — the `CONTEXT_BEFORE` path was blamed
because it *looks* like where an over-wide line sneaks in, but it had already been hardened against
a related hazard. `block_start` (`truncate.rs:291-299`) stops at a blank line, and its doc comment
names the same kind of line:

> "the line before the blank above the verdict is an 800-byte rustc invocation, and hauling it in as
> 'context' for the verdict spends a third of the budget on the one line nobody asked for"

### One width precedent, not two — and this correction is load-bearing

An earlier revision of this section claimed the stage enforces per-line **width** discipline in two
places and framed repair (i) as closing the one gap in a rule applied twice. **That is false, and
mirroring it would have produced a fix that does not work.**

`block_start` has **no width term at all**. It stops on start-of-buffer, the `CONTEXT_BEFORE`
*line-count* limit, or a **blank line** — it never inspects length. It is a paragraph-boundary rule
whose motivating example happens to be a wide line.

The only genuine width precedent is `anchor_is_affordable` (`truncate.rs:468-470`):
`lines[i].1 - lines[i].0 <= cap / ANCHOR_MAX_SHARE_DEN`, an explicit byte-length comparison.

Why the distinction decides the repair: an implementer told there were two width precedents would
plausibly mirror `block_start` and add a **blank-stop** rule to `keep_region_tail`. Post-dedup lines
362 / 363 / 364 here are `Doc-tests zz_tail_failure`, the 810 B `Running \`…rustdoc…\``, and
`error: 3 targets failed:` — **all non-blank, with no paragraph break between the wide line and the
flagged one.** A blank-stop rule would not have excluded the 810 B line.

The two supports agree only on the narrow observation that ~800 B rustc/rustdoc lines are a known
budget hazard in cargo output. On mechanism they differ: *no width check* versus *no paragraph
crossing*.

## Provenance

**Command** — exactly this, and it is pinned by
`crates/mfd/tests/profile_1_5.rs::the_pinned_fixture_capture_command_is_a_test_runner_failure`:

```
cargo test --workspace --no-fail-fast --verbose || true
```

`|| true` is load-bearing: it is what makes a genuinely failing test run exit 0 at the shell, which
is the only way a test-runner failure ever reaches the shaping path. Do **not** substitute the
`2>&1 | cat` form used by `bench/tasks/manifest.json` task1 — `split_segments`
(`crates/mfd/src/hook/profile.rs:341-390`) splits on `&` as well as `|`, the surviving `2>` makes
`crates/mfd/src/hook/classify.rs:168` refuse, and the command lands on `Generic`.

**Capture** — the method recorded in `bench/corpus/manifest.json`'s `capture-method` field, no
TTY/PTY, run from `workspace/`:

```sh
cd bench/injected-errors/cargo-test-workspace-long/workspace
cargo test --workspace --no-fail-fast --verbose > /dev/null 2>&1 || true   # warm the cache first
( cargo test --workspace --no-fail-fast --verbose || true ) > ../raw.stdout.txt 2> ../raw.stderr.txt
echo $? > ../exit-code.txt
```

**The cache must be warm, and that is a measured requirement rather than a convenience.** A
cold-cache capture of *this* workspace, run from this same directory, is **465 lines / 31,988 B** —
11,155 B above `CC_PERSISTENCE_FLOOR_BYTES` and 1,988 B above CC's 30,000-char inline clamp, because
`--verbose` prints a full `rustc` invocation (~1 KB) per compiled unit. There is no filler count that
fixes it: the compile lines alone overshoot. Re-running an already-built workspace is an ordinary and
very common thing to do — it is what an agent does after reading a failure — and it is the only
variant of this command that lands in the band.

### Why the byte route is not just CRLF-fragile but DEPTH-fragile

`--verbose` prints the workspace's **absolute path** many times, so the byte total is a function of
where the directory sits on disk. Measured by counting path occurrences in the captures:

| capture | path occurrences | bytes per extra character of path depth |
|---|---|---|
| this fixture, warm (shipped) | 30 | **30 B/char** |
| unmodified task1, cold | 48 | **48 B/char** |

This fixture has 3,084 B of headroom under the floor, so it survives **102 more characters** of path
depth. That is what makes the line route safe here.

`docs/p1-step1-rulings.md` ruling 2 clause 5 sizes the whole strategy against a **353 B** band
(the gap between the 20,480 B threshold and the 20,833 B floor). At 48 B/char that band is **about
seven characters of directory depth** — it is not a band a fixture can be aimed at.

Concretely, for the *unmodified* task1 workspace captured cold: **317 lines**, and the byte figure
depends on where you run it.

| capture location | path length | bytes (LF) | bytes (CRLF, corpus form) | vs 20,833 floor |
|---|---|---|---|---|
| a 128-char scratch dir (as first measured) | 128 | 20,653 | **20,970** | **137 B OVER** |
| its real repo home | 98 | ~19,213 | ~19,530 | ~1,303 under |

So the earlier "inside the band by 180 B" reading was wrong twice over: it compared the **LF** figure
against the floor when the corpus stores CRLF, and it was taken at a path 30 characters deeper than
task1's actual home. The line count (317) is the only part of that measurement that is stable.

**Post-processing** — one thing only: `raw.*.txt` were converted LF → CRLF. Git Bash redirection
writes LF; the other four fixtures are CRLF in the working tree, and with this repo's
`core.autocrlf=true` and no `.gitattributes`, a fresh checkout produces CRLF regardless. Converting
now makes the working tree match the checkout state, so the numbers below are the numbers everyone
sees. It adds exactly one byte per line (+450 B). Nothing else was edited: no padding, no
hand-written lines, no replicated blocks.

## Measured numbers

Combined `raw.stdout.txt` + `raw.stderr.txt`, as `harness.mjs` concatenates them:

| | value | threshold | margin |
|---|---|---|---|
| lines | **450** | `line_threshold` 400, **strictly greater** → bar is 401 | **450 > 400, +50 over** |
| bytes (worktree) | **17,749** | `byte_threshold` 20,480 | 2,731 under |
| bytes (worktree) | **17,749** | `CC_PERSISTENCE_FLOOR_BYTES` 20,833 | **3,084 under** |
| bytes (git index) | **17,299** | same | 3,534 under |

stdout is 417 lines / 10,625 B; stderr is 33 lines / 7,124 B.

Eligibility is lines **OR** bytes and **strictly greater** on both
(`crates/shape/src/lib.rs:122-124`: `raw.len() > byte_threshold || line_count(raw) > line_threshold`),
so the line bar is 401, not 400. `line_count` (`lib.rs:127-134`) is the newline count plus one only
if the last byte is not a newline; both raw files end in a newline, so 417 + 33 = 450.

**The margin is spent on lines, not bytes, and that is deliberate.** The repo has
`core.autocrlf=true` and no `.gitattributes`, so the worktree is CRLF and the git index is LF —
a one-byte-per-line difference, 450 B for this fixture. `harness.mjs` `readFileSync`s the worktree,
so it sees 17,749; a Linux checkout would see 17,299. A fixture sized to just clear the 20,480 B
byte threshold could therefore clear it on Windows and fail on Linux. Line counts are identical
under both. Both edges are pinned by
`crates/mfd/tests/pipeline_1_6.rs::the_workspace_fixture_sits_in_the_only_band_that_yields_shipping_path_evidence`,
which reads the thresholds from `ShapeOpts::for_profile` rather than hardcoding them.

## The workspace

`workspace/` is generated by `generate-workspace.mjs` and committed. Regenerate with:

```sh
node bench/injected-errors/cargo-test-workspace-long/generate-workspace.mjs
```

Grown from `bench/tasks/repos/task1-cargo-mid-test-failure/` (treated as read-only; `textutils` and
both fillers are inherited, `textutils` verbatim). Two crates were added so that genuine error
content exists at all three positions rather than only in the middle.

**How the filler was sized.** `FILLER_TESTS = 143` per filler crate, 286 passing tests total, and it
is the only tuned number in the fixture. Short test names are the whole reason task1 was the right
starting point: `test test_001_ok ... ok` is 24 B with CRLF, so volume is cheap in bytes. It was
tuned *down* from 176 — which captured at 516 lines / 18,883 B, only 1,950 B clear of the floor —
trading surplus line margin for byte margin, because the floor is the edge that breaks the harness's
model while the line threshold merely makes the fixture passthrough.

**Crate names decide marker positions.** `cargo test --workspace` runs test binaries in alphabetical
order by *package* name, not in `members` order:

| crate | role | marker |
|---|---|---|
| `aa-head-failure` | off-by-one in `fits_within` (`<` should be `<=`) | **early**, line 17 |
| `alpha-filler` | 143 passing tests | — |
| `textutils` | task1's case-folding bug, verbatim | **mid**, line 204 |
| `zeta-filler` | 143 passing tests | — |
| `zz-tail-failure` | off-by-one in `sum_to` (`1..n` should be `1..=n`) | **late**, line 382 |

Renaming any of them silently moves a marker to a different position.

Every failure is a real bug in a real function caught by a real assertion — the construction task1
uses for `textutils`, not an `assert!(false)` and not an injected marker string. In each crate the
*other* tests pass with the bug present, so the trailing `error: 3 targets failed:` block names the
package and tells you nothing about which test failed or on what input.

## Marker uniqueness, and why it matters here more than anywhere else

This is the first fixture in the corpus whose markers are **actually scored** — the other four are
passthrough under their own profiles, so their marker choice never mattered. Two ways a marker can
be worthless while still scoring a green tick, and both are closed:

- **Restated.** If the fact also appears elsewhere in the capture, retention proves nothing: the
  shaper could drop this copy and the information would survive via the duplicate. Three of the
  four older fixtures are entirely `restated` for this reason.
- **Factless.** A marker can be unique and still carry nothing. ``assertion `left == right` failed``
  on its own says only that *an* equality check failed; the values are on the next two lines, and
  shaping could keep the heading and cut them while scoring RETAINED. So the `late` marker is the
  **three-line block**, not the heading.

Measured occurrence counts in the concatenated capture, pinned by
`crates/mfd/tests/pipeline_1_6.rs::each_marker_carries_a_fact_that_appears_exactly_once`:

| marker | occurrences |
|---|---|
| `assertion failed: fits_within(80, 80)` | **1** |
| `assertion failed: is_palindrome_ignore_case("Racecar")` | **1** |
| ``assertion `left == right` failed`` + `  left: 6` + ` right: 10` (contiguous) | **1** |
| `  left: 6` alone | 1 |
| ` right: 10` alone | 1 |

Multi-line matching is safe: `mfd shape` preserves CRLF byte-for-byte (checked — shaped
`cargo-test-long` has 58 CR to 58 LF, and a multi-line CRLF probe matches its shaped output).

**Test names are NOT unique, and that is fine.** Each appears 4 times — the `---- … stdout ----`
heading, the `failures:` list, the announcement line, and cargo's trailing per-package summary. A
name tells you *that* a test failed; every marker above tells you *what* failed and *on what input*,
and that appears once. Recorded so the distinction is a decision rather than an oversight.

## Not reproducible byte-for-byte, and why that is fine

Three things vary between runs or machines: PIDs in `thread '<name>' (12345) panicked`, the timing in
`finished in 0.02s`, and the absolute paths in `--verbose`'s `Running \`...\`` lines. A re-capture
will differ in bytes. Nothing asserted against this fixture depends on exact bytes: the band test
uses inequalities, and the markers are asserted by substring. A re-capture in a much deeper
directory would push the byte total up — the 22 long lines carry the path — and the 3,084 B margin
is what absorbs that.
