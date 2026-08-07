# Task 2.9b — the input-state module on a live grid

**Status: NOT DISPATCHABLE YET.** Written 2026-08-06, while the 2.9a gate findings are fresh.
**Dep 2.9a is unmerged**: the spike lives on `leg/p2-input-state-spike` and returned
`APPROVE_WITH_CONDITIONS` with a fix round committed on top. Every `daemon/spikes/input-state-2.9a*`
path cited below **lands on trunk only when 2.9a merges**; until then it is readable on that branch
only. Nothing here may be dispatched before that merge, and before the decisions in the next section
are ruled.

**Files:** `crates/manifoldd/src/input_state.rs`, `crates/manifoldd/src/wedge_detectors/`
**Size:** roadmap says M (within a Size-L 2.9). **See D6 — this brief does not believe M survives
the assembly work that ruling R1 assigns here.**
**Deps:** 2.5, 2.6 cleared, 2.9a — see `docs/roadmap/phase-2-session-daemon.md` task 2.9 and its
Wave-3 note. Add 2.7 in practice: the OSC133 layer is `Osc133Scanner`, which 2.7 shipped.

**Roadmap acceptance, verbatim** (`docs/roadmap/phase-2-session-daemon.md`, task 2.9):

> *"2.9b real module vs live 2.5 grid: running/awaiting-input/at-prompt + negative fixture (M);
> **CAPPED at 3 wedges (password, y/N, pager)** for exit; docker/ssh-host-key/git-cred/REPLs
> documented backlog, not solved; regression = replay-based (asciicast 2.11 corpus asserts same
> transitions) + explicit bare-prompt test (idle shell → at-prompt distinct from running/awaiting)"*

§7 lists the parts of that definition the 2.9a gate has since contradicted. **Report them; this brief
does not silently overwrite the roadmap.**

---

## ORCHESTRATOR DECISIONS NEEDED — nine, none settled

> [!important] These are **not** rulings. Each carries a recommendation and its reasoning. Do not
> implement any of them before the orchestrator rules; implementing an unruled recommendation buries
> a decision in prose, which is the failure this section exists to prevent.

> [!important] ALL NINE RULED — orchestrator, 2026-08-06
> **Every recommendation below is ADOPTED as written.** The drafter's reasoning is accepted and is not
> restated here; only the amendments, the consequences, and the two rulings that change scope. The
> options text is retained as the record of what was asked.
>
> - **D1 — ADOPTED (a): `Unknown` ships as a first-class fourth state, and as the default.** This is a
>   **roadmap acceptance amendment**, recorded as such: the roadmap names three states and now names
>   four. Justified because under three states every unclassifiable observation must be forced into an
>   answer, and both available answers fail unrecoverably — a false wake at a computing program, or a
>   false calm at a wedged password prompt. (c) is (a) with the state hidden in a field a consumer can
>   ignore, and 2.10's D7 already requires the consumer to match on confidence **and** instrumentation
>   state, so the honest shape is a state it cannot skip.
> - **D2 — ADOPTED (a): ship four wedge recognizers.** The cap exists to stop wedge-chasing (docker,
>   ssh-host-key, git-cred, REPLs — still correctly deferred), not to exclude `press any key`, which is
>   the Windows-native prompt the 2.9a brief specifically required be captured and which scores +1
>   correct / 0 new errors. Cost is one tightly-anchored pattern with the negative-fixture test A9
>   already demands of every recognizer.
> - **D3 — ADOPTED (a), and the corpus is a HARD acceptance item, not a follow-up.** D7 ships **only**
>   with a real non-prompt corpus (build output, XML, logs) scored against it. (b) would make the
>   roadmap's own bare-prompt acceptance unachievable on the default uninstrumented Windows box. But a
>   recognizer whose false-positive rate is unmeasured, whose input is arbitrary program output, is the
>   `:\s*$` defect the spike caught **in itself**, one size up — so shipping it without the corpus is
>   not an option I will accept later either.
> - **D4 — ADOPTED (a): layered passive proof, with the residual gap DISCLOSED and a fault-injected
>   dead-reader test.** This resolves owner decision 5. **(b) is rejected**, and firmly: never emitting
>   `AwaitingInput` without OSC133 means the module never fires on the default box, which is the exact
>   silent-degradation shape `p2-open-decisions.md` §1 ruling 3 forbids and is **indistinguishable from
>   a dead module** — the very failure this task exists to prevent.
>   The decisive fact is the drafter's second one: **`Terminal::subscribe()` supports independent
>   subscribers, so input-state holds its OWN stream and its OWN counters and infers nothing from the
>   grid.** That is what makes a passive proof possible at all, given that a quiet grid and a dead pump
>   produce a byte-identical `Snapshot`.
>   **Two things are mandatory, not optional:** the residual gap (nothing passive proves the read
>   syscall would have delivered bytes had any arrived) is **written down in the module doc**, not
>   quietly carried; and the **fault-injected dead-reader test must prove the module REFUSES to say
>   `AwaitingInput`** when the reader is dead. Without that test this ruling is prose, and prose is
>   what the 2.9a gate rejected.
> - **D5 — ADOPTED (c), produced by (a)'s method.** A committed constant with its derivation as **a
>   script plus its output, never prose**. (b) adaptive is rejected: a learning loop inside a detector
>   whose entire problem is that quiet is ambiguous can be walked into a bad estimate by the very
>   program it is watching, and nothing in the evidence base supports it.
>   **Amendment, because the drafter's own reasoning demands it:** what makes (c) safe is *not* the
>   constant — the gate proved the right tail is unbounded, so no constant is safe alone — it is rec
>   **11.3(b)** (never treat "not quiet" as evidence of `Running`) and **11.3(c)** (a fresh session is
>   `Unknown` until it has been quiet once). Both are graded **argued** or **measured-once**. They are
>   therefore load-bearing safety resting on ungraded evidence, so **each gets its own explicit
>   acceptance criterion and its own test** — they may not ship as design intent. With both enforced,
>   an under-sized band costs an `Unknown`, not a false wake.
> - **D6 — ADOPTED (b): one brief, one worktree, TWO ROUNDS WITH A GATE BETWEEN.**
>   Round 1 = assembly + liveness instrument + three-valued instrumentation state, **no detectors**.
>   Round 2 = detectors + band + corpora.
>   This is the honest response to the sizing finding and I am ruling it exactly as recommended.
>   It puts a review gate between **"the pipeline is alive"** and **"the pipeline's verdicts are
>   right"** — two claims that must never blur — and it lets 2.10's dispatch precondition be verified
>   without waiting for detector work. (a) hands one reviewer a diff containing both a new subsystem
>   and a new inference layer, which is how acceptance lists get diffed loosely; this project has a
>   documented case of exactly that costing a dead cooperative-stop chain behind 416 green tests.
> - **D7 — ADOPTED (a): 2.9b records its own casts deliberately**, plus a live or synthetic slow-start
>   arm **outside** the corpus. Per the spike: pick the draw, or record several per arm and **say which
>   property each one asserts**. The slow-start arm is non-negotiable under R5 — a replay corpus can
>   never exhibit the startup-latency quiescence flip, because replay reproduces recorded timings.
>   Check whether the existing `crates/manifoldd/tests/fixtures/casts/.gitattributes` governs wherever
>   2.9b puts its casts **before** adding another one; `git ls-files "*.gitattributes"` settles it.
> - **D8 — ADOPTED (b).** 2.9b implements the three-valued measurement and reporting only. Snippet
>   packaging and `mfd init` stay with the CLI owner — `crates/mfd` is not 2.9b's crate, and (a) would
>   grow this task into a second crate on top of a size that is already over.
> - **D9 — BOTH ADOPTED.**
>   (i) `InstrumentationState` lives in `crates/protocol/src/daemon_msg.rs`, **additive only**
>   (`envelope.rs` is frozen since 2.4), so 2.10 and 2.12 match on the same type.
>   (ii) **2.9b IS GRANTED a narrow additive untrimmed-row accessor on `GridCore`/`VtGrid` — an
>   explicit, recorded exception to "`vt_grid.rs` is not yours."** Additive only: no change to existing
>   behaviour and no change to `screen()`'s contract. **The reviewer must be told the exception was
>   granted**, or it will correctly flag an ownership violation.
>   Granted because the finding is real and nasty: `screen()` trims trailing spaces *and* skips
>   `WIDE_CHAR_SPACER` cells, so its length is a **character count, not a column count**, and
>   reconstructing rec 11.7's signed gap from a trimmed row is **off-by-N on any row containing a wide
>   character — invisible to every happy-path test.** Deriving it from the trimmed row would rest the
>   detector's core comparison on inferring erased-vs-space, which is precisely the ambiguity
>   `screen()`'s doc says trimming deliberately collapses.
>
> **RATIFIED — the drafter quotes no measurement anywhere in this brief, and that is correct.** It
> cites where each number is written and tells the implementer to read it there. Do not "helpfully"
> inline the digits later: `agent-workflow.md` §6's fifth gotcha exists because an orchestrator
> restated a measurement into a brief and was wrong about the one file that mattered. A brief cites;
> it does not quote.

### D1 — A fourth state, `Unknown`? (2.9a rec 11.2, graded **argued**)

Roadmap acceptance names three states. 2.9a rec 11.2 wants `Unknown` as a first-class fourth **and
the default**; the gate graded that recommendation **(iii) argued** — §5's indistinguishability is
measured, the *necessity* of `Unknown` is not. It is also the spike's owner-decision 1
(`daemon/spikes/input-state-2.9a.md` §13).

Options: **(a)** ship `Unknown` as a fourth state, default, changing roadmap acceptance; **(b)** three
states only, per roadmap; **(c)** three states plus a separate confidence field that can express
"don't know".

**Recommendation: (a).** Under (b) every unclassifiable observation must be forced into one of three
answers, and both available choices are wrong in a way the product cannot recover from — a false wake
(notify "waiting" at a program that is computing) or a false calm (report `Running` at a wedged
password prompt). (c) is (a) with the state hidden inside a field, which makes it easy for a consumer
to ignore; 2.10's D7 ruling already requires the consumer to *match on* confidence **and**
instrumentation state, so the honest shape is a state it cannot skip. **This is an acceptance change
and it is not the implementer's to make** — hence this decision.

### D2 — Is the wedge cap three or four? (`press any key`)

Roadmap caps 2.9b at three wedges for exit. 2.9a's D6 row adds a `press any key` recognizer and
scores it **+1 correct, 0 new errors** (`daemon/spikes/input-state-2.9a.md` §8 table). It is also the
Windows-native prompt the 2.9a brief specifically required be captured (`cmd.exe /c pause`), so
leaving it permanently `Unknown` is an odd place to land. Spike owner-decision 2.

Options: **(a)** ship four; **(b)** hold at three and document `pause` in the backlog; **(c)** ship
four but gate the fourth behind the same characterization corpus D3 below requires.

**Recommendation: (a).** The cap exists to stop wedge-chasing (docker, ssh-host-key, git-cred, REPLs
— correctly deferred), not to exclude the one Windows prompt the spike was told to capture. The cost
of the fourth recognizer is one tightly-anchored pattern with its own negative-fixture test, which
acceptance item A9 requires of every recognizer anyway.

### D3 — Does the D7 shell-prompt-tail recognizer ship, and if so with what evidence?

D7 (a row ending in `> $ # %` reads `AtPrompt`) is the only thing separating `AtPrompt` from
`AwaitingInput` **without OSC133** — i.e. on the default uninstrumented Windows box. The spike scores
it best of the seven and measures zero errors on 14 arms. But its false-positive surface is
explicitly uncharacterized (`daemon/spikes/input-state-2.9a.md` §12 L3, and spike owner-decision 3),
and the 2.9a gate declined to characterize it, calling it 2.9b work and saying it would have been
guessing.

Options: **(a)** ship D7 and require a real non-prompt corpus (build output, XML, logs) scored
against it as an acceptance item; **(b)** ship D5/D6 only — `AtPrompt` is then reported **only** where
OSC133 is authoritative, and an uninstrumented shell reads `Unknown` at an idle prompt; **(c)** ship
D7 at a distinct, lower confidence than the wedge recognizers.

**Recommendation: (a).** (b) collides with the roadmap's own explicit bare-prompt acceptance ("idle
shell → at-prompt distinct from running/awaiting"), which would become unachievable on the default
box. But (a) is only honest with the corpus attached: a recognizer whose false-positive rate is
unmeasured and whose input is arbitrary program output is exactly the `:\s*$` defect the spike caught
in itself, one size up. **Note this corpus is real work and it is part of D6's sizing.**

### D4 — What counts as the non-destructive liveness proof, and how strong must it be?

This is ruling R3 and `docs/p2-open-decisions.md` §2, and it is a **precondition, not a nicety**.
2.9a proved the tap stayed live through the quiet window by **writing bytes into the child**, which
its own rec 11.6 forbids in production. Three code facts constrain the answer, verified on trunk
`67db281`:

- `Snapshot` (`crates/manifoldd/src/vt_grid.rs:130-141`) carries no "events applied" counter and no
  last-output timestamp. `GridHealth` counts only *missed* events. **A quiet grid and a dead pump
  produce a byte-identical `Snapshot`.**
- `Terminal::subscribe()` (`crates/manifoldd/src/spawn/mod.rs:215`, impl
  `crates/manifoldd/src/spawn/pty/bridge.rs:558`) supports independent subscribers — the bridge's own
  tests take two. So input-state can hold **its own** stream and maintain its own counters rather
  than inferring anything from the grid.
- `Session::is_running()` (`crates/manifoldd/src/registry.rs:134`) is a passive child-alive read.
  Nothing in the tree is a heartbeat for the *bridge reader thread* during a window with no bytes.

Options: **(a)** layered passive proof — child-alive (`is_running`) + the module's own subscriber
counters + a pump/consumer heartbeat that ticks on its existing stop-flag wakeup regardless of
traffic — with the **residual gap disclosed** (nothing passive proves the read syscall itself would
have delivered bytes had any arrived) and a fault-injected dead-reader test proving the module
refuses to say `AwaitingInput`; **(b)** require an end-to-end proof, which is only obtainable by
writing to the child, and therefore never emit `AwaitingInput` without OSC133; **(c)** escalate as
unresolved and descope `AwaitingInput` from 2.9b.

**Recommendation: (a), with the disclosure and the kill test both as acceptance items.** (b) is
`docs/p2-open-decisions.md` §1 ruling 3's silent degradation wearing a safety costume — on the
default uninstrumented box it produces a module that never fires, which is the exact
indistinguishable-from-dead outcome 2.10's D7 ruling rejects. The load-bearing half of (a) is not the
counters, it is the **kill test**: arm a fault that leaves the capture path dead, drive a real wedge,
and assert the module reports its own staleness rather than `AwaitingInput`. That is a
non-destructive proof of exactly the property the byte-write was carrying. **A sub-decision comes
with it:** the existing `FaultPoint` set (`crates/manifoldd/src/faults.rs:110-132`) fails thread
*spawn*, not mid-run death, so this needs either a new fault point (which touches files that are not
2.9b's — see §6) or a seam the test can starve. Recommend the seam; report if it cannot be built
without touching `spawn/**`.

### D5 — Where does the quiet band come from?

Ruling R4: **compute the band; do not pick a big number.** 2.9b may not inherit the spike's
`observe_ms` (`arms.mjs`) or its `QUIET_MS` (`analyze.mjs`). The gate's §3 and F2, and the spike's
own §7a, record what is wrong with both — **read the numbers there, not here.**

Options: **(a)** 2.9b builds a small measurement harness, derives the band from a stated percentile
of a real settle-time distribution including a deliberately loaded arm, and commits the derivation;
**(b)** derive adaptively per session at runtime from observed inter-output gaps; **(c)** a fixed
constant, computed once as in (a) and committed with its derivation.

**Recommendation: (c), produced by the method in (a), plus two structural floors that make an
under-sized band cheap.** Adaptive (b) is a learning loop inside a detector whose whole problem is
that quiet is ambiguous; it can be walked into a bad estimate by the very program it is watching, and
nothing in the evidence base supports it. What makes (c) safe is not the constant — the gate showed
the right tail is unbounded, so no constant is safe alone — but rec 11.3(b) (**never treat "not
quiet" as evidence of `Running`**) and 11.3(c) (**a fresh session is `Unknown` until it has been quiet
once**). With both, an under-sized band costs an `Unknown`, not a false wake. **Both of those are
graded (iii) argued** (11.3b) and (ii) measured-once-in-an-uncommitted-pass (11.3c); see §2. The
derivation must be committed as a script plus its output, not as prose.

### D6 — Does 2.9b split? (sizing, with R1's assembly included)

Ruling R1 assigns 2.9b the per-session assembly of `VtGrid` + `Osc133Scanner` + input-state, fed from
`Session::terminal()` (`crates/manifoldd/src/registry.rs:139`) — recorded in
`docs/briefs/p2-task-2.10-background-monitors.md` D3. On trunk, **nothing constructs any of those for
a live registry session**; 2.5/2.7/2.11 all shipped as libraries with fixture tests.

With the assembly, plus D4's liveness instrument, plus D5's measurement harness, plus D3's
characterization corpus, plus R5's slow-start arm, plus the replay corpus, **this is not an M.**

Options: **(a)** one leg, one gate; **(b)** one brief, one worktree, **two rounds with a gate
between** — round 1: assembly + liveness instrument + three-valued instrumentation state, no
detectors; round 2: detectors + band + corpora; **(c)** two separate roadmap tasks (2.9b-wire,
2.9b-detect).

**Recommendation: (b).** The assembly is the first live wiring in the daemon and it is the thing 2.10
is blocked on; gating it separately means 2.10's dispatch precondition can be verified without
waiting for the detector work, and it puts a review gate between "the pipeline is alive" and "the
pipeline's verdicts are right" — which are the two claims this task must not let blur. (c) is the
same thing with more roadmap churn. (a) hands a reviewer one diff containing both a new subsystem and
a new inference layer, which is how acceptance lists get diffed loosely.

### D7 — What is the regression corpus made of, and who records it?

Roadmap says replay-based on 2.11's asciicast corpus. Ruling R5: **a replay corpus can never exhibit
the startup-latency quiescence flip**, so it cannot be the only test of the quiescence layer. The
spike generalizes further (`daemon/spikes/input-state-2.9a.md` §11, corpus bullets): a frozen cast is
**one unexamined draw** from a distribution that varies on several independent axes, so *"the corpus
is green"* never means *"the property holds."*

Options: **(a)** 2.9b records its own casts with 2.11's recorder and commits them, plus a live or
synthetic slow-start arm outside the corpus; **(b)** replay the 2.9a spike captures directly;
**(c)** both.

**Recommendation: (a), and record deliberately.** Per the spike: pick the draw, or record several per
arm and **say which property each one is asserting**. (b) reuses artifacts whose provenance the gate
partly could not verify, and the spike's raw captures are not casts. The slow-start arm is
non-negotiable under R5 and is an acceptance item either way. Note for whoever rules: committed casts
are byte-evidence fixtures and this repo pins those to LF with a **narrowly-scoped** `.gitattributes`
— `crates/manifoldd/tests/fixtures/casts/.gitattributes` already exists and already governs `*.cast`
in that subtree; check whether it covers where 2.9b puts its casts before adding anything.

### D8 — Does 2.9b ship the PowerShell instrumentation snippet, or only measure and report state?

`docs/p2-open-decisions.md` §1 already **ruled** that Manifold ships the snippet as a first-class
versioned artifact and that instrumentation state is three-valued, measured, and reported. It did not
assign an owner task. 2.9a's rec 11.3a (calling the snippet critical path) is graded **(ii) measured
once, and externally** — it rests on 2.7's arm, not on 2.9a.

Options: **(a)** 2.9b ships the snippet artifact and the `mfd init` reporting; **(b)** 2.9b
implements only the three-valued measurement + reporting, snippet packaging and `mfd init` stay with
the CLI owner; **(c)** defer both.

**Recommendation: (b).** The ruling's own §4 puts the snippet behind an explicit `mfd init
--install-shell-integration` opt-in, which lives in `crates/mfd` — a crate this brief does not give
2.9b (§6). What 2.9b must produce is the thing 2.10's D7 ruling consumes: a measured, reported
`Uninstrumented` / `PartialNoCommandMark` / `Full`. Under (a) 2.9b grows into a second crate on top of
a size that is already over.

### D9 — Where does `InstrumentationState` live, and does 2.9b get an untrimmed-row accessor?

Two file-boundary questions with one shape: 2.9b's output has external consumers (2.10, 2.12), and
its input needs something `vt_grid.rs` does not expose.

- **The state type.** In `crates/protocol/src/daemon_msg.rs` (additive; `envelope.rs` is frozen since
  2.4) so 2.10 and 2.12 match on the same type — or internal to `manifoldd` with 2.12 mapping it
  later. **Recommend protocol, additive only.**
- **The untrimmed row.** Rec 11.7 requires comparing the cursor against the **UNTRIMMED** row, and
  `GridCore::screen()` (`crates/manifoldd/src/vt_grid.rs:278-296`) trims trailing spaces *by
  documented decision* and additionally skips `WIDE_CHAR_SPACER` cells — so the returned string's
  length is a **character count, not a column count**. Reconstructing the gap from the trimmed row is
  therefore off-by-N on any row containing a wide character, in a way a happy-path test will not
  catch. Options: **(i)** grant 2.9b a narrow **additive** accessor on `GridCore`/`VtGrid`
  (e.g. an untrimmed row read) as an explicit exception to "`vt_grid.rs` is not yours"; **(ii)** have
  2.9b derive the signed gap from the trimmed row; **(iii)** a separate wiring task.
  **Recommend (i)**, additive only, no change to existing behaviour or to `screen()`'s contract, with
  the reviewer told the exception was granted. Under (ii) the detector's core comparison rests on
  inferring erased-vs-space, which is precisely the ambiguity `screen()`'s doc comment says trimming
  deliberately collapses.

---

## 1. What to build

A per-session module that answers **"what is this session waiting for?"** from passive signals, and
that says so with a confidence and an instrumentation state rather than as a bare verdict. Concretely:

1. **The per-session assembly** (ruling R1): for a live registry session, construct and own a
   `VtGrid` and an `Osc133Scanner` fed from `Session::terminal()`, and an input-state evaluator over
   them. This is the first live wiring of these subsystems in the daemon.
2. **The layered evaluator**, in the shape of `daemon/spikes/input-state-2.9a.md` §11: OSC133 phase
   is primary and authoritative where present and may not be overridden below; quiescence and cursor
   parking are a **necessary gate, never sufficient**; named, tightly-anchored wedge recognizers
   decide; everything else is the default state (D1).
3. **The three-valued instrumentation state**, measured from positive signals, per
   `docs/p2-open-decisions.md` §1 ruling 2 — and per ruling 3, **no silent degradation**: a module
   that cannot answer says which state it is in.
4. **The liveness instrument** (D4), without which item 2 may not emit an awaiting-input verdict at
   all.

Every one of these crosses a boundary where the eventual caller is an external MCP client (2.12, then
2.14). The 2.8 precedent applies unchanged: **failure and degradation modes are named variants the
caller matches on — never `debug_assert!` (it compiles out of release), never a plausible default.**

## 2. What 2.9b inherits from 2.9a — and exactly how far each finding extends

**The headline finding is ACCEPTED and was independently reproduced by the gate:** *nothing structural
separates a password prompt from a busy silent program — only the text does.* The gate's central
question came back **(a): intact WITHOUT the destructive liveness proof** — carried by
source-constructed ground truth and by bite rows that mutate recorded trajectories entirely offline.
So 2.9b is **not** inheriting a finding that was proven with an instrument it is forbidden to use.
Do not relitigate this; the reasoning is `docs/reviews/2026-08-06-task-2.9a-gate.md` §2.

**Six of the spike's twelve recommendations are ARGUED, not measured.** Reproduced from the gate's
triage table (`docs/reviews/2026-08-06-task-2.9a-gate.md`, "Recommendation triage"). **Grades are
reproduced as graded; no grade may be upgraded by this brief or by the implementer.** Read the source
table for each row's justification — it is not restated here.

| # | Recommendation | Grade, as graded by the gate |
|---|---|---|
| 11.1 | OSC133 primary, authoritative where present | **(i) measured and reproduced** — with a caveat attached to the committed artifact; see R8 / A15 |
| 11.2 | Ship `Unknown` as a fourth state, default | **(iii) argued** — see D1 |
| 11.3 | Quiescence + parking necessary, never sufficient | **(i) measured and reproduced** |
| 11.3(a) | Pick a quiet threshold with real margin | **(iii) argued — and unmet by the spike itself** — see D5 |
| 11.3(b) | Never treat "not quiet" as evidence of `Running` | **(iii) argued** — the gate calls it the strongest argued item |
| 11.3(c) | Fresh session `Unknown` until quiet once | **(ii) measured once**, in an **uncommitted** pass |
| 11.3a | Ship the PowerShell profile snippet; critical path | **(ii) measured once, and externally** — rests on 2.7's arm, not on 2.9a — see D8 |
| 11.4 | Named, tightly-anchored recognizers; none may match the negative fixture's partial line | **(i) measured and reproduced** |
| 11.5 | Report a confidence (`Osc133` vs `Heuristic`), not a boolean | **(iii) argued** |
| 11.6 | Never write to the child to probe state | **(iii) argued** — a safety position, correct, but no measurement establishes it |
| 11.7 | Compare against the UNTRIMMED row; signed gap in `{0,1}` | **(i) measured and reproduced** — see D9 |
| §11 corpus | Replay removes instability (the inverted argument) | **(iii) argued** — sound but incomplete |

**An unmarked (iii) becomes a settled fact by default.** Anywhere the implementation depends on one
of the six, the code comment and the report must say it is an argued position, not a measured one —
and where the implementation can cheaply *make* it measured, that is better than marking it.

Three more inherited constraints, each already ruled elsewhere:

- **Do not consume `results/scored.json` blindly** (R8). It was once committed corrupt — the output of
  a bite-battery mutant, falsifying rec 11.1 — and was regenerated in the fix round, which also added
  `daemon/spikes/input-state-2.9a/verify-artifacts.mjs` as the acceptance check whose absence let it
  through. **Run that check and paste its banner before trusting any spike artifact**, and do not
  build a corpus from an unverified copy. The spike's §14 says to run it last and treat it as the gate
  on the other two; it also warns that a missing fresh artifact and a match are only distinguishable
  if you assert the banner.
- **The spike's scored table is a run-1 projection**, and only one of its passes is committed and
  verified. Treat any per-arm number in the spike as a **sample**, not as a specification. In
  particular the unwedge byte counts are **not** reproducible across runs; the gate's F3 has the
  detail. Do not write a regression assertion against any of them.
- **Two things a cast may not be assumed to have** (spike §11, last bullet): a marker event can
  precede the output that triggered it, so assert on the **set and order of marks** and on the grid
  state after applying all events to a point — never on strict marker-vs-byte adjacency.

## 3. The central design constraint — design the instrument, not just the feature

**"The session has been quiet for N ms" is produced by a waiting program, by a computing program, and
by a capture path that died twenty minutes ago.** The third one is the dangerous one, because
*"the user is being asked for a password"* and *"our reader thread is dead"* are the **same
observation** — and the second is silent by nature, so nothing complains.

Read `docs/agent-workflow.md` §7 and its sibling shape before designing a single test; this brief
deliberately does not restate either, because restated guidance goes stale in copies nobody thinks to
update. Four requirements follow, and they are acceptance criteria, not advice:

1. **No verdict may be read off silence until liveness is independently proven, by a mechanism that
   is not the one under test.** This is D4. Until it exists, the module's honest output during a quiet
   window is its unknown state, not `AwaitingInput`.
2. **Watch for floors.** A bound the thing under test can fall a long way without crossing is not a
   bound. The spike's own unwedge control is exactly this shape (gate F4: a `> 0` gate on a value that
   fell 73% and registered nothing), and the Gap 20 gate found a module carrying 20+ upper bounds and
   zero lower bounds. **Every numeric acceptance below must state which direction it constrains, and
   any assertion of the form "at least something happened" must be replaced by an assertion on a read
   number.**
3. **Distinguish the mechanism from its look-alike.** For each criterion, name the evidence that
   separates "the detector fired because of the signal" from "the detector fired because of a timer /
   because the fixture happened to be quiet / because every path returns the same default."
4. **Prove the before-state, not just the after-state.** After adding a layer, disable **only** that
   layer, keep the triggering condition, and show the prior behaviour was what you claimed it was —
   `docs/agent-workflow.md` §8's third bullet.

## 4. Acceptance criteria — a reviewer must be able to diff against this list

Each item is independently checkable, and each names where its prior artifact is written down. This
project shipped a dead cooperative-stop chain past a fully green suite because nobody diffed the
acceptance list against what the tests actually assert.

**A1 — The per-session assembly exists and is exercised by a test that uses a real session.** A live
registry session owns a `VtGrid` and an `Osc133Scanner` fed from `Session::terminal()`
(`crates/manifoldd/src/registry.rs:139`); the test drives a real spawned child, not a fixture stream.
*Cited:* ruling R1, recorded at `docs/briefs/p2-task-2.10-background-monitors.md` D3.
*Evidence:* the test, plus the assertion in A2.

**A2 — The assembly is proven live by a read number, not by absence of error.** The test asserts a
monotone counter of events actually applied per session **advanced**, with the observed value
reported. *Direction:* this is a **lower** bound and must be stated as one.

**A3 — Killing the capture path does not produce `AwaitingInput`.** With the capture path
deliberately dead and a real wedge in front of it, the module reports its own staleness/unknown state.
*Cited:* ruling R3; `docs/p2-open-decisions.md` §2; `daemon/spikes/input-state-2.9a.md` §13 decision 5.
*Evidence:* the test, plus proof the kill actually landed — a dead-path test that silently failed to
kill anything passes for the wrong reason.

**A4 — The residual liveness gap is disclosed in the source, not glossed.** Whatever passive proof
D4's ruling adopts, the module's docs state in one paragraph what it does **not** prove and what the
consumer should conclude from that. *Cited:* `docs/p2-open-decisions.md` §1 ruling 3.

**A5 — The quiet band is computed, and the derivation is committed.** A committed script plus its
output derives the threshold from a real measured distribution, including at least one loaded or
slow-start sample; the report states the rule used (e.g. which percentile, what margin) and the
observed worst case. **Inheriting the spike's `observe_ms` or `QUIET_MS` is an automatic fail.**
*Cited:* ruling R4; `docs/reviews/2026-08-06-task-2.9a-gate.md` §3 and F2;
`daemon/spikes/input-state-2.9a.md` §7a. *Direction:* state which side of the band each margin
protects.

**A6 — "Not quiet" is never evidence of `Running`, and a fresh session is unknown until quiet once.**
Two tests, each failing if the rule is removed. *Cited:* recs 11.3(b) and 11.3(c) — **both carried as
argued / measured-once**, see §2.

**A7 — A deliberate slow-start arm exists, live or synthetic, and it is NOT replay-based.** *Cited:*
ruling R5; `docs/p2-open-decisions.md` §3; `daemon/spikes/input-state-2.9a.md` §11 corpus bullets.
*Evidence:* the arm must be shown to actually exhibit the flip it exists to test — an arm that never
reaches the condition is a green that proves nothing.

**A8 — The replay corpus states which property each recorded draw asserts.** Per D7's ruling. A cast
is a sample of size one that runs forever; the corpus must say which draw was chosen and why.
*Cited:* `daemon/spikes/input-state-2.9a.md` §11.

**A9 — Every wedge recognizer is named, tightly anchored, and carries its own test asserting it does
NOT match the negative fixture.** One test per recognizer, not one test for the set — mutually
masking guards are only found by mutating each alone (`docs/agent-workflow.md` §6). *Cited:* rec 11.4,
and the `:\s*$` defect the spike found in itself (`daemon/spikes/input-state-2.9a.md` §8).

**A10 — OSC133 short-circuits and is never overridden by a heuristic below it.** A test proves a
heuristic that *would* have produced a different verdict does not win. *Cited:* rec 11.1.
*Evidence:* the test must construct the disagreement, not merely observe agreement.

**A11 — Every emitted state carries a confidence and an instrumentation state, and a client can tell
them apart without reading our source.** *Cited:* rec 11.5 (**argued**); 2.10's D7 ruling and
acceptance item 6 in `docs/briefs/p2-task-2.10-background-monitors.md`; `docs/p2-open-decisions.md`
§1 ruling 2.

**A12 — Instrumentation state is derived from positive signals, and the decisive measurement is the
`output` span, not the mark count.** A test covers each of the three values. *Cited:*
`docs/p2-open-decisions.md` §1 — the ruling's own table shows an arm with many marks and no output
span.

**A13 — At least one PowerShell arm, uninstrumented.** The default box is a Windows shell with no
shell integration, and it is where a module that never fires is hardest to tell from a dead one.
*Cited:* roadmap 2.9's PowerShell fixture requirement; `docs/p2-open-decisions.md` §1.

**A14 — The negative fixture and the bare-prompt test both exist and both discriminate.** A busy
silent program is never `AwaitingInput`; an idle shell at a prompt is distinguishable from both
running and awaiting. *Cited:* roadmap 2.9b acceptance, verbatim above.

**A15 — Spike artifacts were verified before use.** `verify-artifacts.mjs` was run and its banner is
pasted; no corpus or assertion is built from an unverified artifact. *Cited:* ruling R8;
`docs/reviews/2026-08-06-task-2.9a-gate.md` F1; `daemon/spikes/input-state-2.9a.md` §14.

**A16 — Every failure and degradation mode is a named variant reachable by an external client.** No
`debug_assert!`, no silent default. *Rationale:* 2.12 and 2.14 make the caller external; this is 2.8's
`DiffOutcome` precedent, recorded at `docs/p2-open-decisions.md` §1, "Consequences per task".

**A17 — Teardown parity.** The assembly's threads stop bounded, join, and leak nothing; the report
**diffs which teardown assertions the existing suites carry** (`crates/manifoldd/tests/daemon_2_3.rs`,
`crates/manifoldd/tests/daemon_2_4.rs`, `crates/manifoldd/tests/vt_grid_2_5.rs`) against which now
apply here, and states which are re-earned and which do not apply. *Cited:* `docs/agent-workflow.md`
§2, acceptance-parity rule — the 2.4 graceful-drain precedent is exactly this task's shape, since a
new subsystem is being wired under existing teardown.

**A18 — `MANIFOLD_HOME` is set to a scratch directory in every test and harness run.**

**A19 — Baseline green at the tip you were given.** Measure it yourself at dispatch and report your
own numbers: `cargo test --workspace`, `cargo test -p manifoldd --features win32-fault-injection`,
and clippy under `-D warnings` in both configurations. **This brief deliberately quotes no baseline
number** — a restated measurement in a brief goes stale silently, and this project has already been
bitten by exactly that.

**A20 — The bite-check table and the absence question are both in the report**, per
`docs/agent-workflow.md` §6 and §7. Do not paraphrase those sections; read them. Every mutation must
be proven to have **landed and compiled** before its result is interpreted, and EOL must be measured
**per file** immediately before anchoring — see §6 there, including its fifth gotcha.

## 5. File ownership

**YOURS:**

- `crates/manifoldd/src/input_state.rs` and its test module
- `crates/manifoldd/src/wedge_detectors/` (new)
- a new integration test, e.g. `crates/manifoldd/tests/input_state_2_9b.rs`
- the module registration lines in `crates/manifoldd/src/lib.rs`
- **additive only** variants/fields in `crates/protocol/src/daemon_msg.rs`, **if D9 rules that way**
- the minimal per-session wiring in `registry.rs` that ruling R1 requires — **if it turns out to need
  more than minimal wiring, stop and report rather than expanding**
- the band-derivation script and its committed output (D5), and the corpus files (D7)

**NOT YOURS — stop and report if you need one:**

- `crates/manifoldd/src/diff.rs`, `diff/tests.rs` — **task 2.8**, which is in a **fix round after a
  REJECT gate**. Its API is **not final**. Do not consume it and do not touch it.
- `crates/manifoldd/src/monitors.rs` — **task 2.10**, not yet started; it consumes you.
- `crates/manifoldd/src/vt_grid.rs` — merged subsystem (2.5). Read it. **The only permitted edit is
  the narrow additive accessor of D9, and only if that decision is ruled (i).**
- `crates/manifoldd/src/osc133.rs`, `osc133/`, `recorder.rs`, `spawn/**`, `faults.rs` — merged
  subsystems. If one needs a change, **report it with reasoning instead of making it** — this includes
  the mid-run fault point D4 mentions.
- `crates/protocol/src/envelope.rs` — **FROZEN** since 2.4. Also `buf.rs`.
- `daemon/spikes/**` — measurement evidence, **read-only**, including the whole 2.9a directory. You
  may *run* its scripts against scratch copies; you may not edit or regenerate committed artifacts.
- `crates/mfd`, `crates/shape`, `bench/**`, and `docs/**` other than your own session log.

**Product-diff audit with every report:** `git diff <base> --stat`. Anything outside YOURS is residue
and must be explained.

## 6. Method

Follow `docs/agent-workflow.md` in full — **§6 (bite-check discipline, including the EOL traps and the
proof that a mutation landed *and compiled*) and §7 (concluding from an absence) are mandatory reading
before you write a test.** That file is the single source of truth for both, and this brief
deliberately restates neither its guidance nor any of its counts or measurements: a brief that
restated an EOL measurement was wrong about the very file its implementer had to patch most heavily,
and would have produced a confident green having changed nothing.

Task-specific, on top of that:

- **Absolute paths for every file operation; `git -C <abs-path>` for every git command.** cwd silently
  resets between tool calls in this harness.
- **Scratch copies are `git clone`, never `cp -r`, and every scratch directory AND log file carries
  your agent-unique prefix** (e.g. `i29b-*`).
- **Never read a verdict through a pipe.** Redirect to a file, capture `$?` on the bare command, then
  grep the file. `cargo test --workspace` emits one `test result:` line per binary — sum them. This
  applies to the spike's Node scripts too: their exit codes are meaningful and documented in
  `daemon/spikes/input-state-2.9a.md` §14.
- **Never run `cargo fmt`** (`--check` fails at base, pre-existing).
- `daemon_2_3`'s drain tests are **load-flaky** under concurrent builds; re-run that binary in
  isolation before reporting such a failure.
- **A mutation's failure mode can be a hang**, not a red test — bound it with a timeout you set
  deliberately and treat a timeout as an aborted run. See `docs/agent-workflow.md` §6.
- **Windows MAX_PATH:** a scratch clone's default `target/` can exceed 260 characters; use a short
  `CARGO_TARGET_DIR`.
- Repo is **LOCAL-ONLY**: no remotes exist, **never push**. **Never invoke `claude -p`** — it spends
  the owner's paid quota.

## 7. What the roadmap's 2.9b definition gets wrong — report, do not silently overwrite

Recorded here so the orchestrator can decide whether the roadmap entry is amended. **The implementer
does not fix the roadmap.**

1. **Three states.** The acceptance names `running` / `awaiting-input` / `at-prompt`. Rec 11.2 argues
   for a fourth. → D1.
2. **"CAPPED at 3 wedges."** D6 in the spike's detector table measures a fourth as strictly better on
   the arms available, and the 2.9a brief itself required the Windows `pause` fixture be captured.
   → D2.
3. **"regression = replay-based."** Ruling R5: replay reproduces recorded timings and therefore can
   never exhibit the startup-latency quiescence flip. Replay cannot be the only regression instrument.
   → D7, A7.
4. **"cursor-position + output-quiescence heuristics" as the structural signal.** The spike's D3 row
   measures quiescence-plus-cursor-parking **wrong on 6 of 14 arms**, and measures that adding cursor
   parking to bare quiescence buys nothing at all. The load-bearing signal is the **text**. The
   roadmap's sketch of the mechanism is contradicted by the spike it commissioned.
5. **Size M, and Deps "2.5 only".** The size predates ruling R1's assembly assignment (→ D6), and the
   dep list omits 2.7, whose `Osc133Scanner` is the primary layer, and the instrumentation-state
   obligation imposed by `docs/p2-open-decisions.md` §1, which postdates the roadmap entry.

## 8. Report

Status (`DONE` | `DONE_WITH_CONCERNS` | `BLOCKED` | `NEEDS_CONTEXT`); commit SHAs; per-acceptance-item
verification with pasted output **in the order of §4**; the band derivation with its script, its
inputs and its rule; the bite-check table including the capture-path kill and its landed-and-compiled
proof; the teardown parity diff; the product-diff audit; and the §7-of-`agent-workflow` absence
question answered for **this** task —

> "The session was quiet" is produced by a waiting program, by a computing program, and by a capture
> path that is dead. For every place you concluded from quiet: what proved the capture path was alive,
> and is that proof a different mechanism from the one under test?

— followed by a sweep for siblings. On this project the answer to "just the one?" has never been yes.

Also report, explicitly: **which of the six argued recommendations your implementation depends on, and
whether you left each marked as argued or made it measured.**

Finally: **anything you noticed but deliberately did not change.**

**It is always OK to stop and escalate. Bad work is worse than no work**, and you will not be
penalized for escalating. If a ruling above looks wrong once you are in the code, **say so with
reasoning rather than implementing something you believe is incorrect** — three implementers on this
project overrode an orchestrator ruling this phase and all three were right.
