# 2026-08-06 — four legs gated and merged; the spend-limit and tier blockers discharged

Orchestrator session (orchestration only — no product code written in the main loop). Agents: 3 review
gates, 2 delta re-reviews (one reviewer reused across both its rounds), 3 fix implementers, 1
implementer, 2 brief drafters. Two Fable dispatches died at their first API call and cost nothing.
Paid quota beyond model usage: **$0** — no `claude -p`, no benchmark sweep. Repo stayed LOCAL-ONLY.

**Start:** trunk `c12b4d9`, 501/0/8, three legs implemented-but-ungated and stalled behind a spend
limit plus an unresolved tier question.
**End:** trunk `ac58b28`, **543/0/8** and **192/0/7**, clippy clean both configs, **four legs merged**,
only the trunk worktree remaining, 49 commits.

## The two blockers, and how they were discharged

**1. The spend limit.** Sessions on 08-04 and 08-05 both died on it; the 2.8 gate died *at dispatch*.
Probed rather than assumed: **Fable still limited, Opus alive.** Note the trap — a spawn succeeding
proves nothing. Two Fable agents spawned fine and died on their first API call, touching nothing.

**2. The tier question, which was the real blocker.** The 2.8 MERGE HOLD forbade gating below "the
tier that caught a CRITICAL, HIGH, or acceptance-violating defect in 6 of 7 implementation diffs." The
08-05 note reserved it for Fable/xhigh, which was dead. Rather than wait, the record was checked:
`p1-step1-rulings.md:1746` says "the standing reviewer, **Opus**", and every gate session log records
Opus/high. **Fable/xhigh appears only as a dedicated unsafe-surface auditor** for the Win32/ConPTY
core. So Opus/high **is** the documented bar, the hold was satisfiable immediately, and an escalation
condition (any `unsafe`/raw-pointer/Win32 FFI → stop, wrong instrument) was carried into every brief.
The 2.8 gate's own diff audit confirmed the condition was negative.

**Lesson: a blocker phrased as a tier name may be a blocker about a capability. Check what the record
actually requires before waiting for what a previous session assumed.**

## Four merges, four gates that each found something

| Leg | Merge | Path | What the gate caught that a green suite did not |
|---|---|---|---|
| Gap 20 | `c208c57` | REJECT → APPROVE_W_C | Half the fix had **zero** coverage; a 33-test module with 20+ upper bounds and **zero** lower bounds on an *under*-utilisation fix; floors asserting bytes while never asserting the marker those bytes carry |
| 2.8 `diff_since_mark` | `b9f0ed7` | REJECT → APPROVE_W_C | Two HIGH: a zero-width region misreported by PTY **chunking**, with the suite's own test3 and test6 unable to both hold; and a documented `.max()` guarantee whose `.min()` mutant left the **entire workspace green** |
| 2.9a spike | `b46fd28` | APPROVE_W_C ×2 | The committed `scored.json` was the output of the **last bite-row mutant**, encoding a verdict that falsified the recommendation the whole design rests on — and the documented reproduce order **guaranteed** it |
| 2.9b round 1 | `ac58b28` | APPROVE_W_C → APPROVE | Nothing pinned the pump's **idle** heartbeat; `ViewIncomplete` permanently outranked a positively-measured `Full`; and a session was reachable before its assembly attached |

**4 for 4.** Every leg's suite was green when it entered its gate.

## The three rulings that changed what shipped

**2.8 F1 — the discriminator is POSITION, not the presence of a further event.** A zero-width region
(a silent command, which the module's own doc names as legitimate) was reported `Partial`/"truncated"
whenever no further `Output` event followed, so **byte-identical input produced different variants
depending on chunking.** Ruled `Applied` when `pos >= end`, derived from the existing contract rather
than invented: `mark == end == 5` on a 3-byte stream genuinely never reached the mark and stays
`MarkNotReached`. It also made test3 and test6 jointly satisfiable for the first time. The implementer
checked rather than obeyed, and sharpened it — after the inverted-span guard the tail is reachable
**only** for `mark == end`.

**2.9b C5 — a positively-observed signal cannot be retracted by a later absence.** The reviewer filed
this as a design question for 2.10; overruled and required in round 1, because `InstrumentationState`
is round 1's own deliverable and 2.10's D7 consumes it. `lagged` is a monotone `fetch_max`, so **one**
queue overflow made `instrumentation()` return `ViewIncomplete` for the session's life — even after
`Full` was established from an observed `C` mark. The caution is sound for `Uninstrumented`, which is
**absence-derived**, and does not transfer to `Full`, which rests on a signal that **was observed**.

**2.9b D6 — split the task rather than accept an honest over-size.** The brief drafter reported 2.9b
was an L, not an M, once the per-session assembly was included. Ruled two gated rounds in one
worktree: round 1 = assembly + liveness + instrumentation state, no detectors; round 2 = detectors +
band + corpora. **It puts a review gate between "the pipeline is alive" and "the pipeline's verdicts
are right"** — two claims that must not blur, and this build has a documented case of one diff
carrying both letting a dead cooperative-stop chain pass 416 green tests.

## The crux-first pattern, three times, and it inverted twice

Three times a strong-sounding claim was refused until the crux was measured. **Twice the measurement
confirmed the decision and refuted the reasoning behind it.**

- **2.9b C7.** The offered fix was a two-line reorder moving the registry insert after the assembly
  attaches. Refused pending one measurement: does a panic between spawn and insert leak a child, since
  no-orphan is a *merged hard acceptance*? Expected `Session::Drop` to be the protection. **`Session`
  has no `Drop` at all** — the Windows job object is created with `KILL_ON_JOB_CLOSE` and the PTY path
  **adopts the console host into the same job**, so dropping the locals makes the OS reap the tree
  without the registry map. The reorder was safe for a reason neither party named. Measured by reading
  the **OS process table** rather than our own handles — because a documented prior orphan outlived
  every handle involved — keyed on `Name|CreationDate.Ticks` since Windows reuses pids.
- **2.9b teardown.** "Bounded by construction (≈0.1 s)" was not accepted; the gate measured it.
  **True: 104.1964 ms, one poll not two**, because `stop()` stores its own flag before joining the grid
  pump so the waits overlap. The gate searched for a serialising ordering and found none.
- **2.9a regeneration.** A `git status`-empty proof was re-run in a fresh clone and **failed** — see
  below.

## The flake arc — five instruments, five different answers, and none of them wrong

2.9b's C2 took four rounds and is the most instructive thread of the day:

1. **Gate:** ~4% over 45 unloaded full-suite runs, 2 sites.
2. **Implementer:** built a *harsher* instrument — the binary against **8 concurrent
   `cargo test --workspace` loops** — on the explicit reasoning that verifying a load-dependent fix
   needs **more** load, not the same. Found **four more**, including **one its own fix had not
   closed** and one in a test it had never touched.
3. **Implementer, again:** declined to treat 0-in-50 as proof — at ~4% that happens by chance ~13% of
   the time — and named the **structural** claim as primary: *no precondition in the file infers a
   state from an elapsed interval.*
4. **Re-review:** audited that structural claim site by site and found it **literally false** at one
   site, then proved that site **dead weight** (the test passes 5/5 with it deleted) and ruled the
   substance sound. APPROVE.
5. **Orchestrator:** hit a **sixth** flake on the first verification run, isolated 3/3 clean.

The sixth flake's root cause is the lesson: a helper waited on the **grid** while every caller
asserted the **input-state pump's** counters — and `pump_ticks: 0` showed the pump had never been
scheduled at all. **That helper was the exemplar quoted as the model when the cross-pump races were
fixed.** It explains one half of its own lesson and violates the other. Three sweeps missed it because
they searched the *tests* and it was in the *helper*.

The fix was then **reproduced deterministically** — a 2 s pump delay yields a panic **byte-identical**
to the one observed in the wild — which is stronger than any number of green repetitions and is
checkable by the next reader. Final: 3/3 workspace and 2/2 fault-injection green on the machine that
had failed twice.

## The through-line

An implementer named it better than the orchestrator could, and it covers every defect across three
legs: **the instrument must be older, or elsewhere, or declared — never downstream of the thing under
test.**

- a comparator keyed off the data it checks (2.9a R1)
- cleanliness proved in the tree the generator wrote (2.9a R2)
- a pin proved by a status a no-op also produces (2.9a L6)
- a floor asserting bytes while never asserting the marker those bytes carry (Gap 20)
- a "sweep was performed" claim in prose with an incomplete sweep behind it (2.8 F7)

## Where the tidy fix would have destroyed evidence

2.9a's LF pin: the obvious `** -text` would have re-materialised **25 of 42** `raw.bin` captures and
flipped `cmd-idle.pre_obs_bytes_identical_obs` from true to false, **silently rewriting the evidence
in a leg whose entire deliverable is evidence.** The implementer measured that in a throwaway clone
with a reverse control instead of reasoning about it, scoped the pin per file
(`/scored.json /report.md /bite.md`), and **recorded the portability limit** — the raw corpus is
reproducible only on Windows with `core.autocrlf=true`, pre-existing, fixable only by re-capture —
rather than papering over it.

## Method findings banked

Twelve, all written into `docs/agent-workflow.md` (three new §6 gotchas) or `RESUME-2026-08-06.md` §5.
The two most reusable: **the cheapest sibling sweep is syntactic, not semantic** (found a real defect
pre-commit on its first use), and **a surviving mutation is a claim about the suite, never by itself
about the code** (2.8's implementer read a survival as a bad isolator when the mutation was in fact
the fix).

One entry was **corrected for overclaiming the same day it was written**: §6's sixth gotcha said the
harness `Edit` tool "silently rewrites" CRLF→LF; a later edit of a pure-CRLF 2111-line file preserved
CRLF. Softened to "can," both measurements recorded, correction left visible. **A §6 entry that
overclaims is exactly the failure §6 exists to catch** — and that file has now gone stale about itself
twice.

## Orchestrator errors, recorded

Six, listed in `RESUME-2026-08-06.md` §6. The sharpest: **a bound was accepted twice on a distribution
that was assumed rather than measured**, and the implementer caught its own unsoundness by biting it —
after a day of the orchestrator demanding computed bands from everyone else. Also: grepping a gate
report for `C1`–`C6` because the summary said "six conditions", which lost a `C7` that explicitly
needed a ruling.

**Every one was caught by a subagent or by an orchestrator verification run — never by re-reading own
work. Seven subagents overrode a ruling today and all seven were right.** That calibration is stated
in every dispatch brief on purpose, and it is why the pushback happened.

## Process change

**Setting `owner` on a task delivers its description to that agent as an assignment.** Ledger
histories were being written into descriptions and then assigned to fix agents; **four agents received
stale instructions and all four refused rather than acting** — one specifically because acting would
have meant gating its own code. Fixed structurally: descriptions marked `LEDGER — NOT AN ASSIGNMENT`,
`owner` left unset, all dispatch through direct messages.

Also: subagent chat replies were unreliable this session. **Reports were redirected to files in the
scratchpad and then read on the orchestrator's terms** — which also produced durable artifacts, and
all eight gate reports are now committed under `docs/reviews/` rather than living in chat. The 08-05
session lost three reviewers' work to a volatile scratchpad; that did not recur.
