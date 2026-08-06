# APPROVE_WITH_CONDITIONS

Gap 20 delta re-review — `6646830..ade3acf`, `leg/p1-gap20-truncate`, one file,
`crates/shape/src/stages/truncate.rs` (+132 / −6).

**All three conditions I raised in round 1 are CLOSED, and every one of them I verified myself
rather than taking the implementer's word.** The one condition attached below is a **one-line
addition to a test** — it is not a defect, not a regression introduced by this delta, and it does
not need another gate round: the lead can verify the fix by eye. I am not holding the merge on it,
which is why this is APPROVE_WITH_CONDITIONS and not REJECT.

Verified from a `git clone` at `ade3acf`, never from the live worktree. Read-only on the leg
throughout: no edits, no commits, no push, no `git checkout` variant of any kind.

---

## 1. Per-condition ruling

| Condition (round 1) | Ruling | How I proved it |
|---|---|---|
| **C1 (CRITICAL)** — Fault 2 half (b), un-gating `expand_anchors`, covered by zero tests; whole workspace green with it reverted | **CLOSED** | Reproduced my own M6 re-gate: truncate module now **33 passed / 2 failed**, full workspace **RED, exit 101**. Also killed by a *differently shaped* revert (M5, delete the call outright), so the coverage is not tuned to my mutation. |
| **C2** — no lower bound on budget utilisation anywhere in a module with 20+ upper bounds | **CLOSED** | Two computed floors added. I independently re-measured **all four states** of the `single-mid` band and **both states** of the synthetic band. Every number in both doc comments reproduces to the byte. |
| **C4** — inverted trim comment at `:449-450`; module doc's "**one** exception" | **CLOSED** | Both now say something true. The trim comment is *better* than a bare correction — see §5. |
| **C3** — the record | Not mine to check on the branch; applied by the lead on trunk at `5c1fd5f`. Not re-examined. |

---

## 2. My own measured numbers

All from `…\scratchpad\revgap20-r2-clone` at `ade3acf`. Every verdict captured as `$?` on the bare
command into a `revgap20-r2-`prefixed log, then grepped — **nothing read through a pipe**.

| Instrument | Claimed | **My measurement** | |
|---|---|---|---|
| `cargo test --workspace` | 506 / 0 / 8, exit 0 | **506 passed / 0 failed / 8 ignored, `WSEXIT=0`** | MATCH (+2 vs the 504 I measured at `6646830`) |
| `cargo test -p manifoldd --features win32-fault-injection` | 157 / 0 / 7, exit 0 | **157 passed / 0 failed / 7 ignored, `FIEXIT=0`** | MATCH (unchanged, as predicted) |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 | **`CLIPPY_WS=0`** | MATCH |
| `cargo clippy -p manifoldd --features win32-fault-injection --all-targets -- -D warnings` | exit 0 | **`CLIPPY_FI=0`** | MATCH |
| `stages::truncate::tests` module | — | **`running 35 tests` … 35 passed; 0 failed** (was 33) | +2 |

Both new tests also run and pass **in isolation** (`running 1 test` each), so neither depends on
sibling state:

```
stages::truncate::tests::anchor_expansion_still_runs_after_a_region_had_to_be_split
  running 1 test / test result: ok. 1 passed; 0 failed          nt1_exit=0
stages::truncate::tests::the_single_mid_fixture_keeps_the_budget_it_reclaimed
  running 1 test / test result: ok. 1 passed; 0 failed          nt2_exit=0
```

> **A false green I caught on the way, worth recording.** My first attempt to run the two new tests
> used `-- <name1> <name2> --exact`. It printed `running 0 tests` and **exited 0**. Had I read only
> the exit code I would have reported two passing tests that never ran. This is §6's rule (`require
> "running N tests" before interpreting any exit code`) paying for itself inside this very review.

---

## 3. C1 — my own M6 reproduction

Mutation applied to my scratch pristine copy of `truncate.rs`, EOL-normalised on read and written
back CRLF. Anchors matched EOL-agnostically, **abort unless exactly one match**. Landed-proof read
back **from disk before any test ran**. Restored from my own scratch copy; post-restore md5
`12e2219d7aed60f067d24169ffd364e8` verified every time.

**Wrong-anchor controls, run first, both directions — the abort fires:**

```
ABORT: anchor matched 0 times, expected exactly 1: 'let max_line = cap / NOPE;'      ctlA=2
ABORT: anchor matched 6 times, expected exactly 1: '        continue;'               ctlB=2
file untouched by controls: bytes 86065 CRLF 1777 bareLF 0
```

**Landed-proof (read back from disk, before the run):**

```
  196: let mut exhausted = false; // MUTANT_M6
  209: exhausted = true; // MUTANT_M6
  216: exhausted = true; // MUTANT_M6
  223: if !exhausted { expand_anchors(raw, &lines, &mut keep, &flagged, cap); } // MUTANT_M6
```

**Truncate module under M6:**

```
running 35 tests
test result: FAILED. 33 passed; 2 failed; 0 ignored; 0 measured; 101 filtered out
test stages::truncate::tests::anchor_expansion_still_runs_after_a_region_had_to_be_split ... FAILED
test stages::truncate::tests::the_single_mid_fixture_keeps_the_budget_it_reclaimed ... FAILED
```

**Full workspace under M6 — `M6_WS_EXIT=101`:**

```
WORKSPACE-under-M6 totals: passed 504 failed 2 ignored 5
   test result: FAILED. 133 passed; 2 failed; 1 ignored; 0 measured; 0 filtered out
```

**The implementer's `133/2/1` reproduces exactly.** (The workspace totals read 504/2/5 rather than
506/0/8 because cargo stops after the failing binary — the `133/2/1` line is the `shape` lib binary
itself, which is the figure that was claimed.) Where I measured **504/0/exit 0** at `6646830`, the
same mutation is now **RED**. C1 is closed.

### The coverage is not narrowly tuned to my mutation

`M6` re-gates behind an `exhausted` flag. A future regression might disable expansion some other
way, so I ran a second, differently-shaped revert — **M5, delete the `expand_anchors` call
outright** (landed-proof `220: // MUTANT_M5_expand_anchors_deleted`):

```
running 35 tests
test result: FAILED. 31 passed; 4 failed
  a_generous_budget_reproduces_the_p0_head_tail_shape ... FAILED
  anchor_expansion_still_runs_after_a_region_had_to_be_split ... FAILED     <- new
  marker_states_exact_line_and_byte_counts ... FAILED
  the_single_mid_fixture_keeps_the_budget_it_reclaimed ... FAILED           <- new
```

In round 1 this same M5 killed **neither** new test (only the two pre-existing ones). Both new
tests now fire. The guard catches "expansion did not run", not "this particular flag came back."

---

## 4. C2 — the computed band, verified on both EOL materialisations

### The EOL premise is true, checked by byte count not by grep

Per §6's new per-file rule, I settled EOL by counting bytes, not by a shell census:

```
git ls-files "*.gitattributes"     -> bench/corpus/fixtures, bench/pty-revalidation,
                                      crates/manifoldd/tests/fixtures/casts   (3, none covering the fixture)
git check-attr -a <both fixture files>  -> no output (no attributes apply)

raw.stdout.txt  bytes 10931  CRLF 431  bareLF 0
raw.stderr.txt  bytes  4277  CRLF  19  bareLF 0
concat 15208 B on this Windows checkout;  LF materialisation = 14758 B
```

So the fixture genuinely materialises CRLF here and LF on a POSIX checkout. The premise holds.

### All four states re-measured by me

Method: raise the floor to `>= 999_999` so the assertion fires and prints the real byte count
(`MUTANT_REVEAL`, landed-proof taken from disk first); and for the regressed states, M6 supplies
the number directly through its own failure message. Fixture re-materialised LF/CRLF from my own
scratch snapshot, never by git.

| `cargo-test-workspace-single-mid` | claimed | **measured by me** | |
|---|---|---|---|
| fixed, CRLF checkout | 2043 B | **2043 B** | MATCH |
| fixed, LF checkout | 2026 B | **2026 B** | MATCH |
| step 3 re-gated, CRLF | 1881 B | **1881 B** | MATCH |
| step 3 re-gated, LF | 1847 B | **1847 B** | MATCH |

```
fixed   CRLF: "under-utilisation regression: 2043 bytes of a 2048 B budget, below the 1953 B floor"
fixed   LF  : "under-utilisation regression: 2026 bytes of a 2048 B budget, below the 1953 B floor"
regated CRLF: "under-utilisation regression: 1881 bytes of a 2048 B budget, below the 1953 B floor"
regated LF  : "under-utilisation regression: 1847 bytes of a 2048 B budget, below the 1953 B floor"
```

**Arithmetic, checked:** discriminating band = `(max regression, min fix]` = `(1881, 2026]`.
`1953 − 1881 = 72`; `2026 − 1953 = 73`. Both margins as stated. And the claim that **matters** —
that the floor discriminates on *both* materialisations — holds: `1953 > 1881` and `1953 > 1847`
(regression fails on both), `2043 ≥ 1953` and `2026 ≥ 1953` (fix passes on both). A rounder 2000
would indeed stop discriminating on the LF checkout (`2000 > 2026` is false → the fix itself would
red). **The band was computed, not chosen.** C2's headline claim is correct.

### The synthetic band, also verified

| `anchor_expansion_still_runs_after_a_region_had_to_be_split` | claimed | **measured by me** |
|---|---|---|
| fixed | 673 B | **673 B** |
| step 3 re-gated | 407 B | **407 B** |

`(407 + 673) / 2 = 540`; margins `540 − 407 = 133` and `673 − 540 = 133`. Correct. This fixture
writes `\n` from source, so it is EOL-invariant — no second materialisation needed.

---

## 5. The new test's internal design — the lead's specific questions

**Is the precondition doing the work it claims?** *Yes, and I have direct evidence rather than an
argument.* The test asserts the split marker (`"error lines dropped to fit the budget"`) **first**,
labelled as deliberately non-discriminating. Under M6 the test failed on the **`HEAD_TAG_00`**
assertion — meaning it got *past* the precondition. So the split really is reached in the regressed
state, the precondition really is present in both states, and a failure of the next assertion really
does mean "expansion did not run" rather than "the payload never reached a split." That is the
precondition working exactly as documented.

**Does the payload separate the three funding mechanisms?** *Yes, and M6 is itself the proof —
which is stronger than the doc comment's reasoning.* Line 0 is the command echo (step 1); index 340,
`filler line 299`, is the region's lead-in (step 2); the `HEAD_TAG_*` lines sit at indices 1..41,
inside `HEAD_LINES` reach and outside every error region. Step 1 and step 2 **still run under M6** —
so if anything but head expansion could fund `HEAD_TAG_00`, it would have survived M6. It did not.
The separation is empirically established, not asserted.

I also checked the one way this could pass for the wrong reason: **is `HEAD_TAG_00` a weak probe,
since it sits at index 1 — the very first expansion candidate?** On its own, yes: an expansion that
ran and closed after one line would still satisfy it. But it is paired with the `>= 540` floor, and
one `HEAD_TAG` line is ~30 B, so a one-step expansion lands near 437 B and the floor fires. The two
assertions together demand roughly five expansion steps. **The pairing is what makes it sound** —
worth knowing, because dropping either would leave a degenerate test.

**C4, both comments now say something true:**

- `truncate.rs:451-458` — the corrected trim comment is right: `kept` is built by `(from..to).rev()`,
  so its **first** element is nearest `to` and its **last** is farthest, and `kept.iter().rev()`
  therefore surrenders the farthest-from-`to` lines first. It goes further than a correction and
  names the `.rev()` as **load-bearing and not a redundant re-reversal**, with the silent failure
  mode spelled out (trimming the assertion or verdict first, on a still-non-empty region). That is
  the version that actually prevents the failure I described in round 1.
- `truncate.rs:34-42` — now "one **kind** of exception", with the per-region semantics, the measured
  regression from the one-shot token, and a "do not reintroduce it" pointing at the site. The doc and
  the implementation comment no longer contradict each other.

---

## 6. New-floor / new-absence sweep

The lead's warning is the right one and I treated it as the main job of this round: *the fix for a
floor defect is exactly where a fresh one gets introduced.* I did not stop at one.

**Every `>=` size assertion in the tests module at `ade3acf` — exactly two, both new, both computed:**

```
crates/shape/src/stages/truncate.rs:1142    shaped.output.len() >= 540,
crates/shape/src/stages/truncate.rs:1579    shaped.output.len() >= 1953,
```

No third floor was introduced, and no `>=` was smuggled in anywhere else.

### FINDING — the new floor measures the proxy, not the goal

`the_single_mid_fixture_keeps_the_budget_it_reclaimed` (`truncate.rs:1573-1589`) asserts
`truncated`, `>= 1953`, `<= 2048`. **It makes no assertion about content at all.**

That matters specifically on *this* fixture. I measured the stage's output directly at `ade3acf`:

```
REVGAP20_PROBE cargo-test-workspace-single-mid raw=15208 stage_direct=2043 truncated=true racecar=true
REVGAP20_PROBE cargo-test-workspace-long       raw=17749 stage_direct=2489 truncated=true left6=true
```

`racecar=true` — the fixture's one marker, `is_palindrome_ignore_case("Racecar")`, **is present in
the fixed output**, and was absent pre-fix (`racecar=false` at `e5e33f2`). The strongest possible
discriminator was sitting right there and was not asserted. A future change that emits 2000 B of
filler while dropping the marker passes this test. That is §7's own shape — two mechanisms producing
the same end state, with the instrument unable to say which one ran — reappearing in the fix for it.

**Sibling sweep — it is a pattern of two, not a one-off:**

1. `cargo-test-workspace-single-mid` — byte-only assertion (above).
2. **`cargo-test-workspace-long` has no content assertion anywhere in the module.** It is absent from
   `every_injected_marker_survives_truncation` (`:828`, which covers only `cargo-test-long`,
   `jest-test-long`, `docker-build-fail`, `git-fail`), absent from
   `the_real_injected_fixtures_fit_the_budget` (`:1535`), and absent from both new tests. Yet its
   `[late]` marker is newly retained by this leg — `left6=true` at `ade3acf`, `false` at `e5e33f2`.

So the two fixtures that are the entire reason Gap 20 exists carry **zero** content assertions in the
unit suite, and the fix round added a byte-only test on one and nothing on the other. The gap
pre-dates this delta — it is not a regression the delta caused — but the delta is the moment it
became closable, because the markers only started surviving with this fix.

**This is the condition on my approval**, and it is genuinely one line each:

```rust
// in the_single_mid_fixture_keeps_the_budget_it_reclaimed
let text = String::from_utf8_lossy(&shaped.output);
assert!(text.contains("is_palindrome_ignore_case(\"Racecar\")"),
        "the reclaimed budget must carry the fixture's one marker, not just bytes");
```

Both values are confirmed present today, so neither assertion can fail on landing.

**Other absence checks, all clean:**

- `anchor_expansion_still_runs_after_a_region_had_to_be_split` — two positive-presence assertions
  plus a two-sided size window. No negative assertion, nothing concluding from silence. Clean.
- `read_fixture` (`:811`) **panics** on a missing fixture (`unwrap_or_else(|e| panic!(...))`), so a
  vanished fixture is a loud failure, not a silent empty read that would sail through a floor. I
  checked this specifically because a fixture-reading test is the classic place for a fail-open.
- The step-2 comment at `:180-182` still argues (correctly) that continuing costs nothing on an
  exhausted budget, with no test behind it. Unchanged from round 1; I still rate it INFO, not a
  finding — the claim is verifiable by reading and the failure mode is benign.

---

## 7. The implementer's volunteered reconciliation — correct, and I verified it

Measured directly through the stage in my idle round-1 clones (`e5e33f2` and `6646830`):

```
e5e33f2   cargo-test-workspace-long        raw=17749  stage_direct=1120
e5e33f2   cargo-test-workspace-single-mid  raw=15208  stage_direct=1026
6646830   cargo-test-workspace-long        raw=17749  stage_direct=2489
6646830   cargo-test-workspace-single-mid  raw=15208  stage_direct=2043
```

- My round-1 generic "before" figures were **1120** and **1026**. The pre-fix stage called directly
  reproduces both **to the byte**. Confirmed.
- The apparent post-fix discrepancy is fully explained: `single-mid` agrees exactly (2043 = 2043,
  under the 2048 cap so `fit_to_budget` never retries), while `workspace-long` returns **2489 B**
  from the stage — above the 2048 cap, below the 2560 ceiling — and `fit_to_budget` retries it down
  to the **2015 B** my harness reported. The reconciliation is right, and the mechanism it proposes
  is the one the numbers actually show.

**One correction to the framing, offered as fact rather than defence:** this did not correct my
figures. My round-1 report named `cargo-test-workspace-long` throughout and never referred to
`cargo-test-long` for these measurements, so there was no `-long` ambiguity to settle on my side. What
the reconciliation *does* settle — usefully — is that **the generic harness is not the raw stage**,
which is a distinction neither of us had stated explicitly and which would have made 2489 vs 2015
look like an inconsistency to the next reader. Volunteering it was right.

---

## 8. Findings

| Sev | `file:line` | Finding | Concrete failure scenario |
|---|---|---|---|
| **MEDIUM** | `truncate.rs:1573-1589` | The new floor asserts **bytes only** on `cargo-test-workspace-single-mid`; no content assertion, though the fixture's one marker is confirmed present (`racecar=true`) and was absent pre-fix. | A future allocation change emits 2043 B of doc-test tail and package names while dropping `is_palindrome_ignore_case("Racecar")`. Floor passes, cap passes, `truncated` passes — the suite reports the budget was "kept" while the only fact the fixture carries is gone. Exactly the loss Gap 20 exists to prevent. |
| **MEDIUM** | (sibling) `truncate.rs:828`, `:1535`, and both new tests | `cargo-test-workspace-long` has **no content assertion anywhere** in the module, despite its `[late]` marker being newly retained (`left6=true`). | Same scenario on the other workspace fixture, with nothing at all watching. Pre-dates this delta; became closable only with this fix. |
| **LOW** | `truncate.rs:1584-1588` | The upper bound is `<= max_shaped_bytes` (2048), **not** `<= ceiling` (2560). The module contract explicitly permits an overrun to the ceiling when a region would otherwise be split. | A legitimate future change that overruns to, say, 2100 B on this fixture — permitted by the documented contract — reds this test as a cap violation. At 2043 B the margin is 5 bytes. Deliberate tightening is fine; it is just not stated as such. |
| **LOW / INFO** | `truncate.rs:1579` | The floor pins a **proxy** (bytes) for the goal (the fact survived). The named follow-up — value-aware/knapsack allocation — could legitimately retain *more* markers using *fewer* bytes. | The knapsack leg lands, retention improves, and this floor reds it. Whoever hits that should know the floor was calibrated against greedy allocation, not treat the red as a regression. Closing the MEDIUM above largely defuses this too, since a content assertion survives an allocator change that a byte floor does not. |
| **AGREE** | `truncate.rs:433` | The `cap/4` width rule excluding wide error-region lines from split-path funding, recorded KNOWN / ACCEPTED / UNTESTED. | **I agree with the lead's ruling.** It is a behavioural narrowing with no measured cost (benign FPs still 0/407, retention up), and pinning a band edge is design work with a real chance of over-fitting to the current constant. Correct to defer; correct to have written it down rather than let it pass silently. |

Nothing in the delta regressed anything: 506/0/8, 157/0/7, clippy clean on both configs.

---

## 9. Bite-check / mutation table, round 2

Every mutation: EOL-agnostic anchor, **abort unless exactly one match**, landed-proof read back from
disk **before** the run, `running N tests` required before interpreting any exit code, restore from
my own scratch copy (md5 `12e2219d7aed60f067d24169ffd364e8` re-verified after each), **never a
`git checkout` variant**, each bounded by `timeout`.

| # | Mutation | Landed-proof | Compiled? | Result |
|---|---|---|---|---|
| ctlA | anchor that exists nowhere | — | — | `ABORT: matched 0 times` (exit 2), file byte-identical |
| ctlB | anchor matching 6 sites | — | — | `ABORT: matched 6 times` (exit 2), file byte-identical |
| M6 | re-gate `expand_anchors` behind `exhausted`, loop still continuing | 4 `MUTANT_M6` lines from disk | `running 35 tests` | **KILLS both new tests**; full workspace RED, exit 101, shape lib `133/2/1` |
| M6+LF | as above, fixture materialised LF | same + `14758 concatenated bytes` | `running 1 test` | 1847 B — regression discriminated on the LF checkout too |
| REVEAL | floors raised to `>= 999_999` on fixed code | 2 `MUTANT_REVEAL` lines from disk | `running 35 tests` | prints 673 B (synthetic) and 2043 B (CRLF) |
| REVEAL+LF | as above, LF fixture | same | `running 1 test` | 2026 B |
| M6+REVEAL | re-gate + neutralise the `HEAD_TAG_00` assert + raise the synthetic floor | 6 marker lines from disk | `running 1 test` | 407 B — completes the synthetic band |
| M5 | delete the `expand_anchors` call outright | `220: // MUTANT_M5_expand_anchors_deleted` | `running 35 tests` | **KILLS both new tests** (killed neither in round 1) |
| PROBE ×3 | disposable printing test in `revgap20-base`, `revgap20-clone`, `revgap20-r2-clone` | probe fn line number from disk | `running 1 test` each | stage-direct byte counts + marker presence (§7) |

No load-flakiness appeared. No test needed an isolation re-run; the only suspicious result of the
round (`running 0 tests`, exit 0) was a filter error I caught and corrected, not a flake.

---

## 10. What I deliberately did **not** do

- **Did not re-gate anything at or below `6646830`.** Scope was the delta; round 1 stands.
- **Did not re-examine C3 / the session record.** It lives on trunk at `5c1fd5f`, outside this branch,
  and the lead applied it.
- **Did not run the injected-errors harness this round.** The delta touches only tests, doc comments,
  and the module doc — no algorithm byte changed — so retention and false-positive numbers cannot
  have moved from the ones I measured in round 1 (generic 8/10, shipping 0/4, FP 0/407). I confirmed
  the algorithm is untouched by reading the whole diff rather than by re-running.
- **Did not re-litigate the shipping-vs-generic ~300 B gap.** It lives in `crates/mfd/src/hook/post.rs`,
  is now tracked as task #30, and I did not trace it further.
- **Did not evaluate the `cap/4` band edge or the knapsack follow-up.** Deferred by ruling; I agree.
- **Never ran `claude -p` or `bench/harness/run.mjs`.** `MANIFOLD_HOME` was pointed at a scratch dir
  for anything that could read a real store.
- **Made no edit to the leg.** The only files I mutated were inside my own disposable clones
  (`revgap20-r2-clone`, and the idle round-1 `revgap20-base` / `revgap20-clone`), each restored from
  my own scratch snapshot. All three verify clean.

---

## 11. End-of-run clean check

```
$ git -C C:\Users\dev\agentic-terminal-p1-gap20 status --porcelain=v1
(no output)                                        porcelain_exit=0
$ git -C ... diff --quiet --ignore-cr-at-eol   ->  exit 0        <- the authority, per the new §6 rule
$ git -C ... rev-parse HEAD                    ->  ade3acf85d6dc5a295fa6747f003cf3ea478ea24
$ git -C ... rev-parse --abbrev-ref HEAD       ->  leg/p1-gap20-truncate
```

**The frozen worktree is clean, at `ade3acf`, on `leg/p1-gap20-truncate` — unchanged from when I
started.** My verification clone also verifies clean (`git status --porcelain` empty,
`git diff --quiet --ignore-cr-at-eol` exit 0). All scratch directories and logs carry the
`revgap20-r2-` prefix and are separate from my round-1 artifacts, which remain on disk untouched.
