# Leg C — close the shipping-path liveness gap (gap 21, 21b, 21d)

**This leg exists because the harness can currently print `GREEN` while the shaper is dead.** Not
"might" — it was demonstrated. Your job is to make that impossible, without introducing a false-ERROR
on behaviour that is deliberate.

Read `docs/p1-step1-rulings.md` gap 21 (and 21b, 21c, 21d) for the full evidence and the
stage-disable matrix before you touch anything. Read `docs/agent-workflow.md` §6 (bite-check) and §7
(absence-evidence) — both are load-bearing for this leg specifically, more than for any leg before it.

---

## 1. The defect, precisely

`crates/mfd/src/hook/post.rs:258` refuses any reply that exceeds budget:

```
if reply.len() > budget { return None; }
```

That is a correct fail-safe. The consequence is that **a dead or broken `fit_to_budget` causes the
hook to emit nothing at all.** And `bench/injected-errors/harness.mjs:460` classifies an empty reply
as:

```
if (out.trim() === "") return { status: "passthrough" }
```

printing *"under its profile's threshold, nothing was shaped"* — which is **false** for a 450-line
fixture measured against `TestRunnerFailure`'s 400-line threshold. The refusal is laundered into a
status that reads as healthy.

Measured today (dead `fit_to_budget`, one-line early return, in a scratch copy):

| scenario | harness exit | verdict |
|---|---|---|
| dead `fit_to_budget`, current thresholds | 1 | Generic INVALID (4 liveness ERRORs); shipping half prints FALSE PASSTHROUGH twice, scores NO EVIDENCE |
| dead `fit_to_budget` + a 1.9b-style retune (Default 500 lines / 32 KiB, JS constants matched in lockstep) | **0** | **`Harness is GREEN (retention: NO EVIDENCE; shipping-path retention: NO EVIDENCE)`** |
| retune only, healthy truncation (control) | 1 | shipping 0/4 FAIL, RED |

The harness survives today **only because of accidental corpus overlap** — those two fixtures happen
to be Generic-eligible at 450 lines > 200, so the Generic half's own budget checks (`harness.mjs:214`,
`:239`) catch the death. **Task 1.9b's retune is scheduled to sever exactly that overlap.** That is
why this leg must land before 1.9b, and why "it is RED today anyway" is not a reason to defer.

---

## 2. What to build

### (i) Gap 21 — the shipping-half liveness check

Two parts, and both are needed:

1. **Pin `TestRunnerFailure`'s thresholds harness-side**, exactly as the three `Generic` constants
   already are, by extending the same Rust pin test
   (`crates/mfd/tests/pipeline_1_6.rs:1123-1140`,
   `the_generic_profile_still_matches_what_the_harness_hardcodes`). The harness cannot judge whether a
   payload is over threshold if it does not know the threshold.
2. **Treat an exit-0 fixture that is over its profile's thresholds and comes back `PASSTHROUGH` as
   `ERROR`**, which must take the affected half to `INVALID` — never to a passing or
   "NO EVIDENCE" verdict. An over-threshold payload producing no shaped output means a stage died;
   that is an instrument failure, not a measurement.

**MANDATORY EXEMPTION — do not skip this.** `post.rs:253` and `:258` make passthrough *legitimate*
for the `MIN_LINES` class: a huge single- or double-line payload passes through truncation by design,
pinned by `a_single_enormous_line_still_passes_through_unshaped`. Your check must exempt payloads of
fewer than 3 lines (`fixtureLines(raw).length >= 3` or equivalent) **with a comment saying why**. No
such fixture exists in the corpus today, so a missing exemption would not fail any test now — it
would fail the day someone adds the fixture that covers the known gap. This is gap 21c; you are
closing it pre-emptively.

### (ii) Gap 21b — make the pin bind both ways

The pin test currently compares `ShapeOpts::for_profile(Generic)` against **Rust-side copies** of the
JS literals; it never opens `harness.mjs`. So the comment at `harness.mjs:180-183` claiming the
constants "are PINNED from the Rust side ... which fails if any of the three moves" is true for
Rust-side moves only. The realistic failure: 1.9b retunes `opts.rs`, the pin fails, the implementer
updates the *failing test's* literals — the natural reading of "the pin" — and the JS silently goes
stale.

Fix: have the test **regex the constants out of `bench/injected-errors/harness.mjs`** and compare
against the Rust values. `every_markers_json_line_count_matches_its_capture` in the same file already
establishes the file-reading pattern — follow it. Correct the overstated comment while you are there.

### (iii) Gap 21d — manifest-vs-disk cross-check

`harness.mjs:207` drives its loop from `markers.json`, so a fixture directory on disk with no
manifest entry is invisible to both halves: no `ERROR`, no `NOT SCORED` line. Add a `readdirSync`
cross-check against `markersManifest.fixtures` that reports loudly on a mismatch in either direction.
Disk and manifest agree 6/6 today, so this must not change any current output.

---

## 3. Files

**YOURS:** `bench/injected-errors/harness.mjs`, `crates/mfd/tests/pipeline_1_6.rs`, and
`bench/injected-errors/markers.json` *only if* you can justify the edit in your report.

**NOT YOURS:** everything under `crates/mfd/src/` — in particular **do not "fix" `post.rs`**. The
over-budget refusal at `:258` is correct behaviour and is not what is broken; the harness's
interpretation of its silence is. Also not yours: `docs/p1-open-decisions.md`,
`docs/NEXT-STEPS.md`, `docs/HANDOFF-p1.md`, `docs/RESUME-2026-07-28.md`, `docs/p1-step1-rulings.md`
— all orchestrator-owned. You may add to `docs/briefs/` and to fixture `README.md` files.

**The gap-20 shaper repair is NOT in scope.** Do not touch the allocator, `truncate.rs`, or the
profiles. The harness must still be RED when you are done — see §5.

---

## 4. Bite-check requirements specific to this leg

Generic bite-checking is not sufficient here, because the failure mode this leg guards against
*is* a false PASS. Three things are mandatory:

1. **Your covering test must fail with the STAGE DISABLED, not merely with the constants retuned.**
   A retune alone correctly leaves the harness RED (the control row above). The property under test is
   "a dead stage cannot produce GREEN", so the mutation must kill the stage. If your test only
   exercises the retune, you have tested the wrong thing.
2. **Reproduce the GREEN before you fix it.** Apply the dead-`fit_to_budget` mutation plus a
   1.9b-style retune in a scratch copy, confirm you observe `exit 0` / `GREEN`, and paste it. Then
   show the same mutation yields `INVALID` / non-zero after your change. **Prove the before-state;
   do not infer it** — this is `agent-workflow.md` §8's rule, and the last implementer who skipped it
   produced a fix aimed at a rule that does not exist.
3. **Mutate each new guard separately.** You are adding more than one check. Two guards that each
   catch every fixture mask each other and deleting either leaves the suite green — this has already
   happened once in this build.

Also, non-negotiably, from §6: **prove every mutation landed before you trust its result.** Assert the
file changed the way you intended — print the line, diff it, grep the new literal — and treat a
non-matching mutation as an *aborted run*, not as evidence. A post-restore checksum match is **not**
that proof: if the mutation never landed, the checksum matches for exactly that reason. Four silent
no-op mutations occurred in a single day across two agents in this build, and every one produced a
green that reads identically to "this guard is masked by another."

Restore from a scratch copy. **Never `git checkout --`, never `git checkout-index`** — two sessions
destroyed uncommitted work that way.

---

## 5. Verification

```
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --workspace                                  # baseline 332 / 0 / 1
cargo clippy --workspace --all-targets -- -D warnings    # clean
cargo build --release -p mfd                             # required before the harness
export MANIFOLD_HOME=<a scratch dir>                     # never the real store
node bench/injected-errors/harness.mjs                   # capture bare $?, do NOT pipe
```

**The harness must still be RED (exit 1) with unchanged numbers** — `retention: 6/10`,
`shipping-path 0/4 scored`, `false positives 0/407`. Your change adds an instrument check; it must
not alter a single measurement. If any number moves, stop and report rather than adjusting the
number.

**Never read a verdict through a pipe.** `cmd | tail -N` reports the *pipe's* exit status and
truncates the evidence. This bit the orchestrator twice in one session, once making a genuinely
failing harness print `EXIT=0`. Redirect to a file, capture `$?` from the bare command, then grep.

Set `MANIFOLD_HOME` to a scratch dir for anything touching the buffer store — never the owner's real
`~/.manifold`.

---

## 6. Hard limits

- **Repo is LOCAL-ONLY. No remotes exist. NEVER push, never add a remote.** Committing to your leg
  branch is expected and correct.
- **Never run a paid `claude -p` benchmark invocation.** A full sweep is ~$26 / 60 invocations. Total
  spend across all of Phase 1 is 3 invocations. Nothing in this leg needs one. If you think it does,
  stop and report instead of spending.
- Never `claude mcp remove` (it deletes config and OAuth tokens).
- Beware bash double-quoted strings and heredocs containing backticks or apostrophes when patching
  files — one session silently command-substituted three phrases out of a JSON manifest, and a doc
  append broke on apostrophes in this very session. Write via a file and re-read the result rather
  than trusting the edit.

---

## 7. Report

Status (`DONE` | `DONE_WITH_CONCERNS` | `BLOCKED` | `NEEDS_CONTEXT`), commit SHAs, per-item
`file:line`, and:

1. **The before/after GREEN reproduction**, pasted — the mutation, the proof it landed, `exit 0` /
   `GREEN` before, `INVALID` / non-zero after.
2. **Your bite-check table**, one row per new guard, each mutated *separately*, each with its proof
   of landing and the failure message you read.
3. Your own `cargo test` tally, clippy result, and the harness's true exit code and verdict lines
   obtained without a pipe.
4. **Does anything you wrote conclude from an absence** — treating "X did not happen" as evidence
   without independently proving X was attempted, where the thing proving it differs from the thing
   under test? If you find one site, sweep for siblings; in this build "one site" has always turned
   out to be a pattern.
5. Anything you noticed and deliberately did not change.

**It is always OK to stop and say this is too hard, or that a ruling above is wrong.** Bad work is
worse than no work and you will not be penalised for escalating. Three implementers in this build
overrode an orchestrator ruling and were right every time — including one who proved the
orchestrator's own predicate admitted 3 of 10 bad cases. If §2's design looks wrong once you are in
the code, **say so with reasoning rather than implementing something you believe is incorrect.**
