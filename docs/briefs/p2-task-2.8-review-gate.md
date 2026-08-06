# Review gate — task 2.8 (diff-since-mark)

You are the **review gate** for task 2.8. This leg is under a MERGE HOLD: it is new product code in
the diff engine, and the review gate on this build caught a CRITICAL, HIGH, or acceptance-violating
defect in **6 of 7** implementation diffs this phase. You are the reason this leg has not merged.

## 0. Hard constraints

- **Repo is LOCAL-ONLY. No remotes exist. NEVER push, never add a remote, never publish.**
- **You are read-only with respect to the real repository and every worktree.** No edits, no commits,
  no `git checkout --`, no `git checkout-index`, nothing that writes into
  `~/agentic-terminal-p1`, `~/agentic-terminal-p2-diff`, or `~/agentic-terminal-p2-instate`.
- You **are** permitted — and expected — to run mutations, but **only inside your own disposable
  clone**. See §1. That makes you "an implementer wearing a reviewer's label" for that part of the
  job, so the isolation rules apply to you in full.
- Never run `claude -p`. It spends the owner's paid quota.
- Set `MANIFOLD_HOME` to a scratch dir for anything that could read a real store.

## 1. Isolation — clone at the SHA, unique prefix on every path

Do **not** verify from the live worktree. Take your own clone of the committed tree:

```bash
git clone ~/agentic-terminal-p2-diff <scratch>/rev28-clone
git -C <scratch>/rev28-clone checkout ff1d497
```

- `git clone`, **never `cp -r`** — a copied worktree's `.git` is a *file* pointing back at the shared
  repository admin directory, so even read-only git commands run from inside it operate on the real
  repo's admin. A clone has its own.
- **Every scratch directory AND every log file you create must carry the `rev28-` prefix.** Other
  agents share the scratchpad. A reused path silently picks up someone else's `target/` and produces
  what looks like a clean build of your own tree.
- **`cwd does not persist between tool calls` in this harness.** Use absolute paths for every file
  operation and `git -C <abs-path>` for every git command. Do not rely on a `cd` from an earlier call,
  and do not rely on a `cd` at the top of a multi-command invocation carrying to the next one. An
  implementer that trusted `cd` read the wrong worktree and only noticed because the line numbers were
  off.
- End your run with a `git -C ~/agentic-terminal-p2-diff status` re-check and report it. A reviewer
  that skipped this once reported clean numbers against a tree that corresponded to no commit at all.

## 2. What you are reviewing

| | |
|---|---|
| Branch | `leg/p2-diff-since-mark` |
| Tip | **`ff1d497`** |
| Base | **`d9f6f3d`** (derive it yourself: `git merge-base leg/p2-diff-since-mark p1-l2-mcp`) |
| Range | `d9f6f3d..ff1d497` — **two commits**: `3f4d5a0` (implementation), `ff1d497` (module doc) |
| Scope | **3 files, +458 lines, 0 deletions**: `crates/manifoldd/src/diff.rs` (new, +232), `crates/manifoldd/src/diff/tests.rs` (new, +223), `crates/manifoldd/src/lib.rs` (+3) |
| Implementation brief | `docs/briefs/p2-task-2.8-diff-since-mark.md` — read it; it is the acceptance contract |
| Bite-check discipline | `docs/agent-workflow.md` §6 — read it; you must follow it and you must judge the implementer against it |

**Trunk drift, already checked by the orchestrator — do not re-derive.** Trunk `p1-l2-mcp` has moved
from `d9f6f3d` to `e60b8d3` since this leg branched, but `git diff --stat d9f6f3d e60b8d3 -- crates/
bench/` is **empty** — the two intervening commits are docs-only. The trunk baseline below therefore
applies to this leg unchanged, and there is no rebase question to answer.

## 3. Numbers

- **Merged-trunk baseline (orchestrator-measured at `e60b8d3`):** workspace **501 / 0 / 8**;
  fault-injection **157 / 0 / 7**; clippy **0 warnings** both configs.
- **Implementer's claim at `ff1d497`, from its own fresh clone:** workspace **510 / 0 / 8**;
  fault-injection **166 / 0 / 7**; clippy clean both. Exactly **+9** in each config = the 9 new tests.

**Measure these yourself and report YOUR numbers, never the implementer's.** If your arithmetic
disagrees with +9, that discrepancy is a finding, not a rounding error.

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --workspace
cargo test -p manifoldd --features win32-fault-injection
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p manifoldd --features win32-fault-injection --all-targets -- -D warnings
```

**Never read a verdict through a pipe.** `cmd | tail -N` reports the *pipe's* exit status and
truncates the evidence; both bit this build. Redirect to a `rev28-`prefixed file, capture `$?` on the
bare command, then grep the file.

**Re-run a suspect binary in isolation before reporting a teardown/drain failure.** `daemon_2_3`'s
drain path produced a bogus multi-second timeout while several agents compiled concurrently; it ran
10/10 in isolation.

## 4. Settled facts — do NOT re-derive or re-litigate

These were established by the 2.7 gate and by orchestrator ruling. Spending context re-discovering
them is the failure mode this section exists to prevent.

1. **`CommandEnvelope` is a sound anchor for this leg.** Spans are absolute offsets into the same
   concatenated byte sequence `GridCore::feed` consumes; half-open, markup-excluded; ids monotonic and
   stable. `open_envelope()` gives a live anchor without waiting for close.
2. **Caveat 1 — a command span is NOT a command string.** The module must never read a span's bytes as
   text and never compare spans by content.
3. **Caveat 2 — `spans_resize` means the span contains a ConPTY repaint.** Once parsed, those bytes are
   indistinguishable from program output.
4. **Caveat 3 — under the documented bare-PowerShell profile `envelope.output` is `None`,** so
   diff-since-mark on that shell has no output span to anchor until the Enter-handler snippet ships.
   This is a product-level open decision for the owner, **not** a defect in this leg.
5. **No released PSReadLine emits OSC 133.** Do not re-open the PowerShell question.
6. **Orchestrator ruling: `MarkNotReached` and `Partial` STAY.** The implementer flagged them as
   possibly unreachable in the same-scanner-same-stream call pattern and offered to collapse them into
   a `debug_assert!`-guarded panic. Ruled KEEP: task **2.12** builds an MCP `term_output(since)` tool
   on these exact offsets and **2.14** puts the Codex CLI behind it, so the caller becomes an external
   client passing an offset we did not produce — routine untrusted input, not a caller bug. And
   `debug_assert!` compiles out of release, which would silently reintroduce the exact
   "empty diff indistinguishable from nothing changed" failure this module exists to prevent.
   **You may challenge this ruling with reasoning if the code shows it is wrong, but do not report the
   variants as dead code on the theory that nothing calls them today.**

## 5. Known and accepted — do not report these as findings

- The leg adds no `src/` changes outside `crates/manifoldd/src/diff.rs`, `diff/tests.rs`, `lib.rs`.
  The orchestrator's ownership audit against `osc133.rs`, `recorder.rs`, `vt_grid.rs`, `pty.rs`,
  `crates/mfd*`, `shape`, `protocol`, `daemon/` is **empty**. Confirm it independently if you like, but
  a clean result there is expected, not a finding.
- `DiffOutcome` having four variants where `Option<GridDiff>` would compile is deliberate (§4.6).
- No MCP tool surface exists yet; 2.12 builds it. "This isn't wired to anything" is not a finding.

## 6. What this gate must actually decide

Work through all of these. For each, say what you **ran**, not what you concluded from reading.

### 6.1 The absence question — the one that keeps paying

> Does anything in this leg treat "X did not happen" as evidence, without independently proving X was
> attempted — and is the thing proving it different from the thing under test?

Every time this was asked on this build it found something, and **every time the answer was "one site"
the real answer was "a pattern" — so sweep for siblings.** Note the specific sibling shape that makes
this module dangerous: `Applied(GridDiff)` with empty `changed_rows`, `NoOutputSpan`,
`MarkNotReached`, and `Partial` are four different reasons a caller sees "nothing." The whole design
claim is that they cannot be confused. **Test that claim, do not accept it from the module doc.**

Also look for **floors** — the recurring form of the absence pattern is a bound the thing under test
can fall a long way without crossing (2.11's harness shipped a `>= 10` where the true value was 13).

### 6.2 Bite-check every one of the 9 tests, yourself

> [!important] A MECHANICAL PRE-PASS HAS ALREADY RUN — read `docs/sessions/2026-08-05-2.8-mechanical-prepass.md` first
> Sonnet-tier agent `mech28-bitecheck`, in its own clone at `ff1d497`, with the frozen leg verified
> untouched afterwards. It produced its **own** mutations rather than replaying the implementer's
> (bite-checks on this build are ephemeral and none are committed), so it is independent evidence,
> not a re-run. **Spot-check it; do not accept it wholesale.** Its table is not a verdict and the
> verdict was explicitly reserved for you.
>
> What it banked, so you need not redo it:
> - **8 of 9 tests have clean single-purpose isolating mutations**, each with landed-proof and
>   compiled-proof (`running 9 tests`) taken before any exit code was read, restored from a scratch
>   pristine copy and md5-verified.
> - **The mutation instrument is controlled in BOTH directions** — 0-match and >1-match aborts both
>   observed through one `!== 1` comparison, file unwritten, md5 identical.
> - **`MarkNotReached` ↔ `Partial` corroborated independently**: always-`Some` kills only test2,
>   always-`None` kills only test3. Two disjoint kills, no mutual masking.
>
> **Two things it hands you that need YOUR judgment:**
>
> 1. **Test9 could not be isolated from test6** — both ride the identical before-phase byte-clamp
>    path (`bound = mark` when `before.is_none()`). The leg's record (`RESUME-2026-08-05.md` §9)
>    claims *"all 9 tests individually proven."* **NOT REPRODUCED is not FALSE** — the implementer may
>    have found a mutation this pass did not. But the record asserts a property independent
>    reproduction does not support. The agent found a candidate discriminator
>    (`rest.len() == end.saturating_sub(mark)` holds for test9's chunk and not test6's) and
>    **deliberately refused it as curve-fitting to the fixture's arithmetic**. Judge: is the coupling
>    acceptable given `diff.rs:48-52` says `region_bytes == 0` is "left alone rather than
>    special-cased" — or did acceptance expect these independent? Compare 2.11's M1 ruling (FIX, do
>    not weaken the sentence; an unenforced proof is not a proof).
> 2. **Test5's independent guard is narrower than its name.** It is isolated by the `changed_rows`
>    helper, not the clamp logic — so only `changed_rows == vec![0]` is independently guarded, while
>    its before/after row-text assertions stay entangled with the shared mechanism tests 4/6/9 ride.
>    For a test named `applied_diffs_exactly_the_declared_region_and_nothing_past_end`, decide whether
>    that is sufficient.

The implementer reports that the first round ran ONE mutation killing 6 of 9 tests — which **cannot
distinguish six independent guards from one guard with five bystanders** — and that it then added five
further single-purpose mutations each killing exactly one test. It reports the
`MarkNotReached` ↔ `Partial` discrimination was mutated in **both directions**, killing two disjoint
tests, and that no mutually-masking pair was found.

**Reproduce enough of this to know whether it is true, in your own clone.** Specifically:

- **Prove each mutation LANDED and COMPILED before interpreting any exit code.** A compile error's exit
  code is byte-indistinguishable from a clean test failure, so a mutation that did not build reads as
  coverage. Require `running 1 test` (or equivalent) in the output first. Three independent instances
  of this occurred in one leg on this build.
- **A checksum match after restoring is NOT proof the mutation ran.** If the mutation never landed, the
  post-restore checksum matches *for exactly that reason*. Only a positive assertion taken **before**
  the test runs distinguishes "mutated, tested, restored" from "never mutated at all."
- **Restore from your own scratch copy, never `git checkout --`** (or any checkout-family command).
  Two sessions destroyed uncommitted work that way.
- **EOL traps, both directions.** Most Rust sources here check out CRLF (`core.autocrlf=true`), but
  several narrowly-scoped `.gitattributes` files pin byte-evidence fixtures to pure LF. **For the
  current list, read `docs/agent-workflow.md` §6 — do not trust a count restated anywhere else,
  including here** (`git ls-files "*.gitattributes"` settles it in one command). An anchor with the
  wrong EOL
  **silently matches nothing**, and that green reads *identically* to "this guard is masked by
  another." Match EOL-agnostically in both directions and **abort unless the anchor matches exactly
  once** — and run a deliberately-wrong-anchor control to prove your abort actually fires. That control
  is the step most agents skip.
- **Compute the discriminating band; don't pick a big number.** A 4 KB pad once overshot into a
  different guard's territory so the rule under test was never consulted; the real band was ~2,300 B.
- **If you add or check two guards, prove each one ALONE.** Mutually masking guards each pass because
  the other catches every fixture.

### 6.3 Offset and slicing correctness — the highest-risk surface in the diff

This module replays `PtyEvent`s against a fresh `GridCore`, **splitting `Output` payloads at byte
offsets, never at event boundaries.** Interrogate that hard:

- What happens when a split lands **mid-UTF-8-sequence**, or mid-escape-sequence? Is the boundary
  handling proven by a test, or only asserted? Can any path panic on a non-char-boundary slice?
- Are the spans genuinely treated as **half-open** everywhere, including the empty-span and
  span-at-end-of-stream cases? Off-by-one here is silent.
- Any arithmetic that can overflow, underflow, or slice out of range given a `mark`/`end` pair that did
  not come from this scanner — which §4.6 says is the *expected* 2.12/2.14 input.
- `changed_rows` is said to size to the longer of before/after so a resize inside the region cannot
  panic. **Prove that, don't read it.**
- `contains_repaint` carries `spans_resize` straight through and deliberately does not subtract the
  ConPTY repaint. Is the flag actually reachable and asserted, or is it wired but never exercised?
- Memory: is the replay bounded, or can a large span or a long stream blow up?

### 6.4 Acceptance parity against the brief

Diff **which acceptance assertions the brief requires against which the suite actually carries.** On
this build, 2.4 re-earned two of 2.3's acceptances and silently dropped a third; every teardown test
spawned a wedged child and a completely dead cooperative-stop chain passed 416 green tests. The
reviewer's own post-mortem was *"I validated what was in front of me and did not ask what was
missing."* Ask what is missing.

Also check the three `CommandEnvelope` caveats (§4.2–4.4) are honoured **in code**, not only in the
module doc — the doc claims caveat 1 is honoured by the module never reading span bytes as text. Verify
that is structurally true.

### 6.5 Docs vs. code

`ff1d497` is a docs-only commit on top of the implementation. Check its claims are true of the code as
committed, and that nothing in the module doc is aspirational. **A prose claim that is unenforced is
not a proof** — that ruling closed a MEDIUM on 2.11 last round.

## 7. Standards for your report

- **Measurement, not opinion.** Reviewers on this build reproduced defects over real JSON-RPC and swept
  72-million-point parameter spaces. Say what you ran and paste real output.
- **It is always OK to stop and escalate.** Bad work is worse than no work; you will not be penalized
  for saying a question is beyond what you could verify. Say which questions you could not answer and
  why, explicitly, rather than letting silence imply a pass.
- **If a ruling in §4 or an item in §5 looks wrong once you are in the code, say so with reasoning.**
  Three times on this build an agent overrode an orchestrator ruling and was right.
- A correction to your **own** earlier claim, mid-report, is a good sign about the report. Include it.
- **When a residue check and `git diff` disagree, the diff is the authority and the grep is the broken
  instrument.** A grep for a literal reported a mutant still present that was actually a legitimate
  committed case from an earlier round.

### Report format

1. **VERDICT**: `APPROVE` | `APPROVE_WITH_CONDITIONS` | `REJECT`, one paragraph of why.
2. **Your measured numbers**, all four commands, pasted, with the arithmetic against 501/0/8 and
   157/0/7 spelled out.
3. **Findings**, each as: severity (CRITICAL/HIGH/MEDIUM/LOW) · `file:line` · one-sentence defect ·
   **concrete failure scenario** (inputs/state → wrong output) · what you ran that proves it is real
   rather than theoretical.
4. **Bite-check table**: one row per test — mutation applied, proof it landed AND compiled, which tests
   died, verdict. Flag any test you could not kill.
5. **The absence sweep**: sites found, or an explicit "swept these N places, found none."
6. **Acceptance parity table**: brief requirement → assertion that carries it → present/absent.
7. **What you deliberately did not do**, and the end-of-run `git status` of the real worktree.
