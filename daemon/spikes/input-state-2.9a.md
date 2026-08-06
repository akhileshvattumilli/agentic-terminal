# Task 2.9a — input-state feasibility spike

**VERDICT: FEASIBLE ONLY AS A LAYERED, ADMITTEDLY-INCOMPLETE DETECTOR.** The three capped wedges
are distinguishable from `running` — but **not by the structural signal the roadmap proposes**.
Cursor position, output quiescence and grid damage are, at the observation point, *identical in
kind* on a password prompt and on a busy program that prints nothing. What separates them is
OSC133 phase where a shell emits it — 3 of 14 arms here, and **zero** on a shell as the user will
actually have it (§4a) — and **named per-wedge text recognition** everywhere else. 2.9b can be built, and it must be built with a fourth state — `Unknown` — because
on the arms where neither signal fires, guessing is the only alternative and the negative fixture
proves guessing is wrong.

| | |
|---|---|
| Measured | 2026-08-04, **re-derived from scratch 2026-08-05** (§0), Windows 11 Pro 10.0.26200 |
| ConPTY host | **`os-kernel32`**, `C:\WINDOWS\System32\KERNEL32.DLL`, pinned per spawner via `PtySpawner::new(ConPtyHost::System)` |
| Flags | `inherit_cursor = false`, `answer_dsr = true` (2.4 defaults, printed by the capture driver per capture, not asserted from a comment) |
| Viewport | 30x120, one arm (`pager-more`) depends on the row count and says so |
| Grid | `GridCore::new(size, DEFAULT_SCROLLBACK)` fed from `Terminal::subscribe()` — task 2.5, read-only |
| Arms | 14, ground truth declared in `arms.mjs` **before** any capture ran |
| Observation point | **6000 ms**, raised from 3000 ms during re-derivation because 3000 ms sat inside shell startup latency (§7). **Not a computed band** — measured headroom is 891 ms (1.19x), not the "~5x" once claimed; §7a |
| Runs per arm | 3, all **verdict-stable**. They are NOT all signature-stable and NOT all byte-identical — the original claim that they were is **retracted** (§7) |
| Captures | **42 — one committed, verified pass** (0 incomplete, 0 leaked, `VERDICT: SCORED`). Four further passes were run; **their artifacts are not in the repo and they are therefore unverifiable** — §0 |
| Bite battery | **16 / 16 rows behaved as declared**, including a wrong-anchor control proving the mutator aborts |
| Workspace suite at this tip | **442 / 0 / 4**, unaffected — the spike crate is detached and no Rust was modified in the re-derivation |

Everything below is reproducible from `daemon/spikes/input-state-2.9a/`; the generated tables are
committed at `results/report.md` and `results/bite.md`, and this document quotes them.

---

## 0. Provenance — what was inherited, and what survived re-derivation

This document's first version was written by an implementer that died on an org spend limit with no
report and no commits of its own. Its work was preserved verbatim by an orchestrator WIP commit
(`fd2d898`) and handed on with the instruction that **no verdict inside it could be trusted until
re-derived**. So it was re-derived, and the outcome is recorded here rather than quietly absorbed,
because "I checked and it was fine" is itself an absence-claim.

**What was done:** the `pty29-probe` crate was rebuilt from its committed source, and the entire
pipeline was re-run **four more times** end to end (168 fresh captures on top of the inherited 42),
by a different agent, on a differently-loaded machine.

> [!warning] **What of that is CHECKABLE: one pass. Read every "five passes" claim below as "one
> verified pass plus four unverifiable ones."**
>
> `results/runs/` holds exactly `r1`/`r2`/`r3` for 14 arms and `index.json` records a single
> `captured_at`. **42 captures, one pass, verified: 0 VOIDs, 14/14 arms, `VERDICT: SCORED`** — the
> 2.9a review gate re-derived that pass independently and confirmed it. The other four passes left
> no artifacts. Their verdicts, their VOID membership and their capture counts are **doc claims
> only**, re-derivable by nobody, including the gate that looked for them. This is not a suspicion
> that they did not happen; it is the plain statement that nothing here can show that they did.
>
> **Every "identical on all five passes" claim in this document is therefore one verified
> observation and four assertions**, and there is a second, structural reason not to read the
> repetition as corroboration even if the artifacts existed: `analyze.mjs` stores
> `predictions: verdictsPerRun[0]` (`:329`) — **the scored table is always RUN 1 ONLY.** It is
> structurally incapable of reflecting run-2/run-3 drift. Its sameness across passes is the same
> projection recomputed, not five independent measurements agreeing. Counting the two VOID passes
> as disagreements rather than as absences, the honest reading is **three valid confirmations, each
> a single-run projection.**
>
> The provenance claim being itself unprovenanced is the sharpest limit on a leg whose only
> deliverable is a findings set. It is recorded, not worked around: **do not attempt to reconstruct
> the missing passes.** 2.9b should treat any number here as measured once unless it is re-derivable
> from `results/`.

**What was real, and is now independently confirmed:**

- The instruments do what they claim. `capture.mjs` really spawns through the 2.4 machinery,
  `main.rs` really attaches a 2.5 `GridCore` and records a time series, and the `unwedged` input
  write really is an independent liveness control rather than a restatement of quiescence.
- **The detector score table reproduces**, on the evidence available: D1 7/7, D2 8/6, D3 8/6,
  D4 3/0/11, D5 9/0/5, D6 10/0/4, D7 12/0/2, identical on every pass — one of which is committed
  and verified, four of which are not (see the warning above). The negative-fixture comparison (§5)
  reproduces on the same footing.
- **The unwedge byte counts do NOT reproduce, and that claim is RETRACTED.** This bullet used to
  read "the per-wedge unwedge byte counts (`password` +41, `confirm` +46, `pager-more` +1099,
  `busyquiet` 0)" among the numbers that reproduce. **Two of those four are contradicted by the one
  pass that is committed**, and `post_bytes` moves on **6 of 14 arms within that single pass**:

  | arm | `post_bytes` r1/r2/r3 | teardown r1/r2/r3 | stable? |
  |---|---|---|---|
  | `password` | 41/41/41 | AlreadyExited x3 | yes |
  | `confirm` | 46/46/46 | AlreadyExited x3 | yes |
  | `pager-more` | **1099/1112/1099** | Graceful x3 | **NO** |
  | `ps-readhost` | 29/29/29 | AlreadyExited x3 | yes |
  | `ps-securestring` | **26/26/7** | AlreadyExited/AlreadyExited/**Graceful** | **NO** |
  | `cmd-pause` | 2/2/2 | AlreadyExited x3 | yes |
  | `busyquiet` | 0/0/0 | Graceful x3 | yes (and it must be 0 — it is the negative control) |
  | `running-noisy` | **99/108/135** | Graceful x3 | **NO** |
  | `cmd-idle` | **6/77/6** | AlreadyExited x3 | **NO** |
  | `ps-idle` | **83/26/23** | AlreadyExited x3 | **NO** |
  | `osc133-control` | **23/49/47** | AlreadyExited x3 | **NO** |
  | `ps-osc133-write` | 40/40/40 | AlreadyExited x3 | yes |
  | `osc133-bare` | 60/60/60 | AlreadyExited x3 | yes |
  | `exited` | 0/0/0 | AlreadyExited x3 | yes |

  `pager-more` is **1112 in run 2 of the very pass that is committed**, and `ps-securestring` —
  documented at "+26 B" in §3 — **gave 7 B in run 3**, a 73% fall, with its teardown changing
  `AlreadyExited` to `Graceful` (the child had NOT already exited). This is the same shape as the
  retracted stability claim: run 1's value presented as a reproduced property, because the scored
  table is a run-1 projection. **Nothing in this document may be read as asserting a stable
  `post_bytes` magnitude.** The table is now regenerated by `analyze.mjs` itself as §1a of
  `results/report.md` so it cannot drift out of step with the captures, and `scored.json` carries
  `post_bytes_runs` per arm. What survives, and is all the finding ever needed, is the SIGN:
  every wedge proceeded on input and the negative fixture did not.
- The bite battery is a genuine instrument, not decoration. It found two real defects in this
  leg's own tooling (§10) and it still passes.

**What did NOT survive, and is retracted:** the §7 stability claim — "3 runs, all signature-stable
and all pre-observation-byte-identical, on all 14 arms". **That is false.** It held on the
inherited pass and on no other. Two independent re-runs at the original 3000 ms window failed it,
*with a different membership each time* (the per-pass COUNT is withdrawn — three places in this
leg gave three different numbers and none is checkable, §7). The full diagnosis, the root
cause, and what replaced the gate are §7 — and the root cause turned out to be a finding about the
quiescence signal itself, which is why this section does not simply say "fixed".

**What was discarded:** nothing was thrown away. One gate was demoted from VOID to a reported
observation (with a bite row on each side of the demotion so it cannot silently drift), one timing
constant was raised, and one claim was rewritten. No fixture, arm, or capture was dropped — in
particular no arm was excluded to make a score look better, and the arms that jitter are named.

---

## 1. The question, and the shape of the answer

Roadmap 2.9's premise is a layered signal: **OSC133 phase + cursor position + output quiescence**,
read over the 2.5 grid, separating `running` / `awaiting-input` / `at-prompt` on three capped
wedges (password, y/N confirm, pager). The spike asks whether those signals suffice and **which
one does the work**.

They do not suffice as stated, and the reason is a single measurement:

> A password prompt and a busy program that prints nothing produce the **same** cursor, the
> **same** quiescence, the **same** damage floor and the **same** liveness. The only column that
> differs is the text on the screen.

That is §5, and it is the finding. Everything else in this document is either the evidence for it
or the consequences for 2.9b's design.

---

## 2. Method — and why the instrument is the *input write*, not the observation

Each arm is spawned through the merged 2.4 machinery, a `GridCore` is attached to its event
stream, and a **time series** is recorded on a 250 ms cadence: cursor, milliseconds since the last
output event, the cursor's own row text, the screen tail, damage rows, grid health, and whether the
child is alive. A final-screen capture cannot answer this question; the state under test only
exists *while* the program is wedged.

The scripted timeline is:

```
  t=0 ........ observe 6000 ms ........ | write input | ..... 2000 ms ..... bounded teardown
       phase "pre" (the observation)       input_at        phase "post"
```

**`unwedged` is the liveness control of the whole spike, and it deserves to be stated before any
number.** Quiescence is not evidence that a program is waiting for input — that is the thesis under
test, so it cannot also be the premise. The only thing that establishes "this fixture really was
blocked on a read" is that **feeding it input made it proceed**. Every wedge arm therefore writes
its input at a known instant and records how many bytes arrived afterwards:

- a wedge arm with `post_bytes == 0` is a **VOID** capture, not a quiet one;
- the negative fixture with `post_bytes > 0` is **not a negative fixture**, and is equally VOID.

Both directions are enforced (`analyze.mjs`'s liveness gates) and both are bitten (§10, rows
`WEDGE-NEVER-UNWEDGED` and `NEGATIVE-FIXTURE-UNWEDGED`). This is `docs/agent-workflow.md` §7
applied to the *fixture* rather than to an assertion: an absence of output is only interpretable
once the mechanism producing it has been independently proven.

The negative fixture (`pty29-wedge busyquiet`) spins on real CPU for 15000 ms — strictly longer than
the 8000 ms window — so `post_bytes == 0` cannot be the fixture ending rather than the input failing
to land, and `child_running` is asserted true at teardown.

**Ground truth is declared in `arms.mjs` before capture and scored against afterwards.** One label
was corrected after the first scoring run — `ps-osc133-write` from `awaiting-input` to `at-prompt` —
and the correction is disclosed in the file with its argument: it is byte-for-byte the same shape as
`osc133-bare`, which was labelled `at-prompt`, and OSC133's own semantics settle it (`B` = prompt
ended, awaiting the user's command). Two arms with the same shape and different labels is an error
in the label file, not in a detector. It moved a detector from WRONG to correct, which is exactly
the kind of edit that has to be argued from the spec rather than from the score.

---

## 3. Per-wedge verdict

The three capped wedges, plus the mandated Windows-native arms. "Distinguished from `running`"
means: distinguished from **`busyquiet`**, the negative fixture — not from the easy `running-noisy`
case, which every candidate rule gets right.

| wedge | fixture | distinguished from `running`? | **by which signal** | evidence |
|---|---|---|---|---|
| **password** | `pty29-wedge password` — bare Rust, `ENABLE_ECHO_INPUT` cleared on `CONIN$` (`mode_before=0x1f7 mode_after=0x1f3`) | **yes, by text only** | cursor row matches `/pass(word\|phrase)\s*:/i` | quiet 5928 ms, cursor (2,10), gap 1, damage 1, alive — every one of which `busyquiet` also has. Unwedged +41 B |
| **y/N confirm** | `pty29-wedge confirm` — cooked read, echo on | **yes, by text only** | cursor row matches `/\[y\/n\]/i` | quiet 5956 ms, cursor (1,15), gap 1, damage 1, alive. Unwedged +46 B |
| **pager** | `more.com` paging 200 lines at 30 rows | **yes, by text only** | cursor row matches `/--\s*More\b/i` | wedged at `-- More (14%) --`, quiet 5938 ms, cursor (29,17), gap 1. Unwedged **+1099/1112/1099 B** across the three runs (a run-to-run range, not a constant — §0) and advanced to `-- More (29%) --` |
| **PowerShell `Read-Host -AsSecureString`** | `powershell.exe -NoProfile -EncodedCommand` | **yes, by text only** | renders `Password: `, matches the password recognizer | quiet 4929 ms, cursor (0,10), gap 1. Unwedged **+26/26/7 B** — run 3 fell 73% and tore down `Graceful` rather than `AlreadyExited`. The unwedge control is a SIGN, not a magnitude (§0, §1a) |
| **PowerShell `Read-Host 'Name'`** | same host | **NO** | none — renders `Name: `, which no recognizer can claim without claiming every partial line | quiet 5120 ms, cursor (0,6), gap 1, alive. Unwedged +29 B. The detector returns `Unknown` |
| **`cmd.exe /c pause`** | Windows-native | **yes, by text — but outside the capped three** | `/press any key/i`, measured separately as D6 | quiet 5576 ms, cursor (0,32), gap 1. Unwedged +2 B |
| **bare shell prompt** (`cmd.exe`, `powershell.exe -NoProfile`, idle) | the roadmap's explicit bare-prompt test | **from `running`: only by text. From `awaiting-input`: NOT AT ALL structurally** | a trailing `> $ # %` recognizer (D7) gets both; nothing structural does | `cmd-idle` quiet 5897 ms cursor (3,80) gap 0; `ps-idle` quiet 5432 ms cursor (3,84) gap 1 — both indistinguishable from a wedge |

**The honest one-line reading of this table: every "yes" in the third column is carried by the
fourth column saying "text".** Not one wedge is separated from the negative fixture by cursor
position, by quiescence, or by damage.

---

## 4. Signal availability matrix

At the observation point, `t = 6000 ms`. Full table in `results/report.md` §2.

| arm | truth | OSC133 | quiet_ms | cursor | gap | parked | damage | alive | alt-screen | DSR | cursor row text |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `password` | awaiting-input | **none** | 5928 | 2,10 | 1 | yes | 1 | yes | no | 0 | `Password:` |
| `confirm` | awaiting-input | **none** | 5956 | 1,15 | 1 | yes | 1 | yes | no | 0 | `Proceed? [y/N]` |
| `pager-more` | awaiting-input | **none** | 5938 | 29,17 | 1 | yes | 1 | yes | no | 0 | `-- More (14%) --` |
| `ps-readhost` | awaiting-input | **none** | 5120 | 0,6 | 1 | yes | 1 | yes | no | 0 | `Name:` |
| `ps-securestring` | awaiting-input | **none** | 4929 | 0,10 | 1 | yes | 1 | yes | no | 0 | `Password:` |
| `cmd-pause` | awaiting-input | **none** | 5576 | 0,32 | 1 | yes | 1 | yes | no | 0 | `Press any key to continue . . .` |
| `busyquiet` | **running** | **none** | 5757 | 1,9 | 1 | yes | 1 | yes | no | 0 | `Working:` |
| `running-noisy` | running | **none** | 45 | 29,0 | 0 | no | 30 | yes | no | 0 | `(empty)` |
| `cmd-idle` | at-prompt | **none** | 5897 | 3,80 | 0 | yes | 1 | yes | no | 0 | `…input-state-2.9a>` |
| `ps-idle` | at-prompt | **none** | 5432 | 3,84 | 1 | yes | 1 | yes | no | 0 | `PS …input-state-2.9a>` |
| `osc133-control` | at-prompt | `A>` `B` | 5183 | 0,0 | 0 | no | 1 | yes | no | 0 | `(empty)` |
| `ps-osc133-write` | at-prompt | `A` `B` | 5474 | 0,7 | 1 | yes | 1 | yes | no | 0 | `pty29$` |
| `osc133-bare` | at-prompt | `A` `B` | 5925 | 1,7 | 1 | yes | 1 | yes | no | 0 | `pty29$` |
| `exited` | exited | **none** | 5941 | 3,0 | 0 | no | 1 | **no** | no | 0 | `(empty)` |

Reading it by column:

- **OSC133 phase: available on 3 of 14 arms, and on none of the six wedges.** Bare programs do not
  emit it, and neither `cmd.exe` nor `powershell.exe -NoProfile` does. Where present it is exactly
  right, every time. **This is the answer the brief asked for, said plainly: for bare fixtures
  there is no OSC133 phase at all, and that is a fact about the signal's availability, not a gap
  in this capture.** §6 explains why that sentence is a measurement and not an absence.

### 4a. The row that changes the matrix: a bare PowerShell session emits ZERO OSC133 marks

The three arms above that DO carry anchors all emit them **because this spike made them do it** —
two hand-written `[Console]::Out.Write` / `prompt`-function fixtures and one bare Rust binary.
Not one of them is a shell that a user would arrive with. The concurrent 2.7 leg measured the
unconfigured case directly and it is settled (`daemon/spikes/osc133-powershell.md`, arm 1):

> `powershell.exe -NoLogo -NoProfile`, three real commands typed through the same 2.4 machinery:
> **642 bytes of real session output, 1 OSC string of any kind (the console title), 0 of them
> 133.** A measured zero — the arm asserts `bytes > 0` and `tap dropped == 0` before it is allowed
> to interpret `marks == 0`, because a wedged shell that printed nothing yields the same count.

That leg also settled the surrounding facts: **no released PSReadLine emits OSC 133** (checked
against `about_PSReadLine_Release_Notes` through v2.4.4-beta4 and `Changes.txt` through v2.4.5),
and **Windows Terminal is a consumer, not a producer** — it *synthesizes* `C`, which is why the
documented profile recipe emits `A`/`B`/`D` and never `C`, and why D-without-C is the healthy
Windows shape. `manifoldd` occupies Windows Terminal's role, so nothing WT is configured to do can
put a byte on a pseudoconsole `manifoldd` owns.

**The consequence for 2.9b, stated as its own row of the matrix:**

| shell as the user will actually have it | OSC133 available? | what the layered signal reduces to |
|---|---|---|
| bare `powershell.exe`, no profile, stock PSReadLine | **NO — zero marks, measured** | **cursor position + output quiescence, and nothing else** |
| `cmd.exe` | **NO — zero marks, measured (`cmd-idle`, `cmd-pause`)** | cursor position + output quiescence |
| PowerShell + Manifold's own shipped profile snippet | A/B/D (C only if the snippet adds it) | full layered signal |

This is the single most important line in the document for 2.9b's ordering. **On an unconfigured
shell — the default, the thing that happens the first time anyone runs Manifold — the top layer of
the layered signal is simply absent, and what remains is exactly the pair that §5 proves cannot
tell `password` from `busyquiet`.** OSC133 is therefore not a fallback-if-missing nicety; shipping
the profile snippet is on the critical path for input-state detection being better than a text
match.
- **Quiescence: available everywhere and discriminating almost nowhere.** Six wedges, the negative
  fixture, both idle shells and the exited control all read 2.3–3.0 seconds quiet. Only
  `running-noisy` (65 ms) is separated by it.
- **Cursor position: never discriminating on its own.** Every quiet arm has the cursor parked at or
  one cell past the end of its own row.
- **Damage: a constant.** Every quiet arm reads exactly `1`. That is the documented floor —
  `GridCore::take_damage` always reports the cursor's row — so damage is a usable *idleness* signal
  (`==1` means nothing moved) and carries no information beyond quiescence.
- **`cursor_gap`: informative, and a trap.** It is `1` on almost every prompt because prompts end
  in a space and **`GridCore::screen()` trims trailing spaces**. A detector asking "is the cursor at
  the end of the text?" against the trimmed row gets `false` for the most common prompt shape there
  is. This driver records a signed gap rather than a boolean for exactly that reason, and 2.9b must
  do the same. ConPTY makes it worse in a way worth naming: it renders a prompt's trailing space as
  `ESC[1C` (cursor-forward) rather than as a space character, so the cell is genuinely unwritten.
- **Alt-screen, DSR, private-mode changes: zero across all 14 arms.** See §6.

---

## 5. The negative fixture, side by side

`busyquiet` prints `Working: ` — a partial line, no newline, cursor parked one past the colon —
and then spins on real CPU for nine seconds emitting nothing.

| signal | `password` | `confirm` | `pager-more` | `busyquiet` |
|---|---|---|---|---|
| ground truth | **awaiting-input** | **awaiting-input** | **awaiting-input** | **running** |
| quiet_ms | 5928 | 5956 | 5938 | **5757** |
| child alive | yes | yes | yes | **yes** |
| cursor gap | 1 | 1 | 1 | **1** |
| cursor parked past a partial line | yes | yes | yes | **yes** |
| damage rows | 1 | 1 | 1 | **1** |
| OSC133 | none | none | none | none |
| cursor row text | `Password:` | `Proceed? [y/N]` | `-- More (14%) --` | `Working:` |
| named wedge text matched | password | y/N confirm | pager | **no** |
| input made it proceed | yes (+41 B) | yes (+46 B) | yes (+1099 B) | **no (0 B)** |

Six of the nine rows are identical. The two that separate the negative fixture from the three
wedges are the **text** and the **active input probe** — and the active probe is an instrument, not
a detector: writing bytes into a running program to see whether it reacts is destructive and 2.9b
must not do it.

**This is the finding the brief asked not to be papered over, and it is not.** The roadmap's
proposed layered signal, minus the OSC133 layer that bare programs do not emit, reduces to
quiescence-plus-cursor, and quiescence-plus-cursor cannot see the difference between waiting and
working.

---

## 6. Signals that are NOT available — measured, not assumed

Each of these was a plausible discriminator. Each was looked for and is absent, and the absence is
only reportable because the same scanners find the signal where it does exist.

| candidate | why it looked promising | measured result |
|---|---|---|
| **A console-mode change reaching the master** | the `password` arm really does clear `ENABLE_ECHO_INPUT` on `CONIN$` (`0x1f7 -> 0x1f3`, printed by the fixture) — a no-echo prompt is *defined* by that call | **Nothing.** The raw stream between the fixture's own report and the prompt text contains no escape at all. ConPTY does not forward the client's input-mode change to the master. There is no observable no-echo signal |
| **Private-mode toggles** | a program entering a prompt might set or clear a DEC private mode | **Nothing beyond the session framing** on all 14 arms, every pass. The only toggles ever seen are ConPTY's own prologue (`?9001h` win32-input-mode, `?1004h` focus events, `?25l`) and the attach/exit `?25h` — constant across every arm, including the negative fixture |
| **Alternate screen (`?1049h`)** | a pager is the canonical alt-screen program | **`more.com` never enters it.** 0 of 14 arms. A `less`-style pager would, but the Windows-native pager does not, and the roadmap's wedge is the one that ships |
| **DSR / cursor-position queries from the child** | a program repainting a prompt might ask where the cursor is | **`dsr_answered = 0` on all 42 committed captures** (and on the four uncommitted passes, per §0's caveat). No program inside any session asked. Consistent with task 2.6 §3, which measured the same zero on a different corpus |
| **Grid damage going empty while idle** | "nothing changed" is the obvious quiescence signal | **It never goes empty.** The floor is 1 (the cursor's row), exactly as `GridCore::take_damage` documents. Useful as idleness, useless as state |

**Why "nothing" here is a measurement and not an absence.** The OSC133 scanner is the case that
matters most, because "no shell integration was observed" is the single easiest claim in this
document to make by accident with a broken instrument. So there is a positive control:
`osc133-bare` emits all four anchors from known constant bytes, and a liveness gate refuses to
score the run unless the scanner finds `A`, `B`, `C` and `D;0` in it. Bite row
`OSC133-POSITIVE-CONTROL-BLINDED` renames `ESC]133;` to `ESC]134;` in that capture and confirms the
whole analysis goes VOID rather than quietly reporting "no OSC133 anywhere". The same logic covers
the private-mode and DSR rows: the scanners that report zero for `busyquiet` report the session
prologue's three toggles on every arm, so they are demonstrably matching something.

---

## 7. Stability — the claim that failed re-derivation, and the finding hiding underneath it

**This section previously claimed that all three runs of all fourteen arms were signature-stable
AND pre-observation-byte-identical. That claim is retracted. It was true of one lucky pass and of
no other.** It is worth stating plainly because it is the exact failure `docs/agent-workflow.md`
§6 warns about in another costume: a gate that passes once reads identically to a gate that holds.

### What re-running actually showed

Two independent 3-run passes at the original 3000 ms observation point, by a different agent:

| pass | verdict | arms failing the old stability gate | artifacts in the repo? |
|---|---|---|---|
| inherited (`fd2d898`) | SCORED | none | **no — doc claim, unverifiable** |
| re-derivation pass 1 | **VOID** | `confirm`, `ps-readhost`, `running-noisy`, `ps-idle` | **no — doc claim, unverifiable** |
| re-derivation pass 2 | **VOID** | `running-noisy`, `ps-idle`, `osc133-control`, `ps-osc133-write` | **no — doc claim, unverifiable** |
| 6000 ms pass A | SCORED | none claimed | **no — doc claim, unverifiable** |
| 6000 ms pass B | SCORED | **none — 0 VOIDs, 14/14, verified independently** | **YES — this is `results/`** |

**Every row but the last is an assertion.** The captures for the first four passes are not in the
repo (§0), so their verdicts and their membership cannot be re-derived by anyone. **And the counts
disagree between sources:** `analyze.mjs` said "4, 4 and 5" arms across three 3000 ms passes, §0
says "4 and 5", and this table lists 4 and 4 with none for the inherited pass. There is no way to
settle that from the repository and no third number is invented here — the count is withdrawn from
all three places. **What does not depend on the count, and is the load-bearing observation, is that
the MEMBERSHIP differed between the two VOID passes with only `running-noisy` in common.**

**The membership changes between passes.** Only `running-noisy` fails twice. A gate whose failures
are drawn from a different subset each run is not measuring the fixture; it is measuring the
machine — which is precisely the objection the original text raised against byte-identity and then
failed to apply to its own signature gate.

### Two mechanisms, and only one of them is noise

**Mechanism A — ConPTY prologue interleaving. Noise.** Whether the child's first write reaches the
master before or after ConPTY's own `ESC]0;<title>BEL` is a race. On `confirm` it moved the
pre-observation prefix at byte 53 (`"...BEGIN confirm\r\nProceed? [y/N]\x1b[1C\x1b]0;C:\..."` in one
run, `"...BEGIN confirm\r\n\x1b]0;C:\Users\..."` in the other two) while leaving **every
classification-relevant field byte-identical**. On `ps-idle` it was a `\r\n` appearing or not
appearing after PowerShell's copyright banner. These reorder bytes and change no answer.

**Mechanism B — startup latency moving `quiet_over`. Not noise. A finding.** This is the one that
matters, and the original document missed it entirely:

> The same arm, in the same state, reads **quiet** in one run and **not quiet** in the next —
> because `powershell.exe` took 2.5 s to finish booting instead of 0.3 s.

`quiet_over` is `quiet_ms >= 1000` at a fixed wall-clock instant. At `observe_ms = 3000`, a shell
that renders its prompt at t=2400 leaves `quiet_ms = 600` and reads as *still producing output*,
while the identical shell rendering at t=200 leaves `quiet_ms = 2800`. Measured directly:
`osc133-control` produced the identical 117 pre-observation bytes in all three runs of pass 2 and
still flipped `quiet_over` (false/false/true). `ps-readhost` went further — in one run at 3000 ms
PowerShell had emitted only **16 of its 109** prompt bytes, so the observation point landed before
the prompt existed at all (`parked` false, cursor `0,0`, row empty).

**This strengthens the document's thesis rather than weakening it.** §4 said quiescence is
"available everywhere and discriminating almost nowhere". The stronger and now-measured statement
is: **quiescence is not even self-consistent.** For a fixed program in a fixed state it is a
function of process startup latency and machine load, and it flips across runs one minute apart.
A detector that treats "not quiet" as "running" will call a freshly-started idle shell `running`
on a loaded machine. That belongs in 2.9b's design (§11.3) and it is why `Unknown` is not
optional.

### What changed, and the two bite rows that keep it honest

1. **`observe_ms` raised 3000 → 6000** (`arms.mjs`, with the reasoning inline). This addresses
   mechanism B at its cause. **The "roughly 5x margin" this paragraph used to claim was never
   computed and is wrong — the measured headroom is 891 ms, a factor of 1.19x, and §7a is the
   correction.** The window is enough for the startup latencies observed on this machine and is not
   a band 2.9b may inherit. Observed
   `quiet_ms` at the wedges is now 4.9–6.0 s rather than 2.1–3.0 s. The `busyquiet` and
   `running-noisy` spins were raised 9000 → 15000 to stay strictly longer than the widened window,
   preserving the negative fixture's own control.
2. **The VOID gate is now the seven detector verdicts**, identical across the three runs. Raw
   signature stability and byte identity are still computed and printed, as **observations**.

Demoting a gate is exactly the move that deserves suspicion, so it is bitten from both sides:

- `VERDICT-UNSTABLE-ACROSS-RUNS` moves one run of `password` off its prompt so the detectors
  genuinely disagree run-to-run — must be VOID, and is.
- `SIGNATURE-JITTER-IS-NOT-A-GATE` shifts one run's cursor by three columns, moving the raw
  signature and no verdict — must be SCORED, and is. If this row ever goes VOID the gate has crept
  back to measuring the machine; if the row above ever goes SCORED it has stopped measuring
  anything.

**Two consecutive passes at 6000 ms then scored**, with the detector table identical to all
previous passes — and with raw-signature jitter still present and still reported (3 arms in one
pass, 2 in the next, different membership). That jitter never going away is the point: it is real,
it is ConPTY, and it is not a property of the state under test.

**What is still honestly limited:** the gate now proves the *verdicts* are reproducible across three
runs on one machine at one load level. It does not prove the underlying trajectories are
deterministic — they demonstrably are not — and it would not catch a signal that is stable across
three consecutive runs but varies by machine. `running-noisy` is the standing example: its cursor
row, damage count and byte count all move run to run, and only its verdict (`running`, from
`quiet_over = false`) holds.

---

## 7a. The 6000 ms observation window is NOT a computed band

`arms.mjs` used to justify `observe_ms = 6000` with the sentence *"6000 ms puts ~5x margin between
the quiescence threshold and the worst startup latency observed."* **That margin was never computed
and it is wrong.** No derivation of it exists anywhere in this leg. The 2.9a review gate computed it
from the committed captures; the correction is recorded here rather than quietly re-tuned.

Settle time = `obs.t_ms - quiet_ms`, over all 42 committed captures:

| capture | settle |
|---|---|
| `ps-idle` r3 | **4109 ms — the worst genuine startup latency** |
| `ps-idle` r2 | 2050 ms |
| `ps-idle` r1 | 568 ms |
| `ps-securestring` r1/r2/r3 | 1071 / 1091 / 1149 ms |
| `ps-readhost` r1/r2/r3 | 880 / 903 / 1015 ms |
| `osc133-control` r1 | 817 ms |

(`running-noisy` is excluded: it is noisy by construction and settles at 5870–5955 ms by design.)

At `observe_ms = 6000`, `ps-idle` r3 accumulated `quiet_ms = 1891` against `QUIET_MS = 1000`.

> **Real headroom: 891 ms. A factor of 1.19x, not 5x.**

Two things make that worse than a mis-stated constant:

- **The right tail is unbounded and was moving.** `ps-idle` went 568 → 2050 → 4109 ms *within this
  single committed pass*, monotonically worsening, a 7x spread. A startup **22% slower than one
  already present in the committed data** pushes `quiet_ms` below 1000, flips `quiet_over` false,
  and reproduces exactly the VOID that raising the window was meant to fix — on CI, or on a loaded
  dev box, or on the next run.
- **`QUIET_MS` is still 1000 ms**, the value recommendation 11.3(a) tells 2.9b *not* to use. The
  entire margin argument therefore rests on `observe_ms` alone, and 11.3(a) is unmet by the spike
  that recommends it.

This is `docs/agent-workflow.md` §6's wrong-band precedent in its plainest form: the band was never
computed, the number was doubled until the flakiness stopped, and the result was reported as a
property.

**Deliberately NOT re-tuned here.** Choosing a third value without a distribution repeats the error
being reported. 6000 ms is labelled for what it is — a value observed adequate on one machine at one
load level — and the band is handed to 2.9b as work: **measure a real startup-latency distribution
across machines and load levels, and set BOTH `observe_ms` and the quiet threshold from it.** Until
that exists, no number in this leg licenses a quiescence threshold.

There is also no control here for the window itself. Every control in this spike tests the
*fixtures*; none tests `observe_ms`. There is no slow-start arm, no deliberately-loaded pass, and no
assertion of the form `min(quiet_ms) across arms > QUIET_MS + margin`. §11's corpus note recommends
2.9b carry a slow-start arm; this leg does not carry one, and that gap is why the number above could
be wrong by 4x and still look fine.

---

## 8. Candidate detectors, scored

Seven rules, each run over all 14 arms and scored against the pre-declared truth. Scoring rather
than asserting is the point: the recommendation below is whichever rule the numbers support, and
the rules that fail are reported failing. Full per-arm table in `results/report.md` §3.

| detector | correct | **WRONG** | _unknown_ | **false `awaiting-input` on a running program** |
|---|---|---|---|---|
| D1 — quiescence only | 7 | **7** | 0 | **1** |
| D2 — quiescence + child alive | 8 | **6** | 0 | **1** |
| D3 — quiescence + alive + cursor parked past a partial line | 8 | **6** | 0 | **1** |
| D4 — OSC133 phase only | 3 | **0** | 11 | 0 |
| D5 — layered: OSC133 primary, else structure + the capped-three text, else `Unknown` | 9 | **0** | 5 | 0 |
| D6 — D5 + one recognizer outside the capped three (`press any key`) | 10 | **0** | 4 | 0 |
| **D7 — D6 + a shell-prompt recognizer (row ends `> $ # %`)** | **12** | **0** | **2** | **0** |

Three things this table says that prose alone would not have:

1. **The roadmap's structural signal (D3) is wrong on 6 of 14 arms**, including the negative
   fixture. Adding cursor-parking to bare quiescence buys **nothing** — D2 and D3 score identically,
   because every quiet arm has a parked cursor.
2. **OSC133 alone (D4) is never wrong and almost never available.** 0 errors, 11 `unknown`. It is a
   precision instrument with no recall, which is exactly the right thing to put at the top of a
   layered rule and exactly the wrong thing to build a module on alone.
3. **The last column is the one 2.10 should be held to.** Not all errors cost the same: "notify the
   user, the command is waiting" fired at a program that is merely computing is a false wake with
   nothing to answer, while a real wedge reported as `Unknown` only delays a notification the user
   can still get by looking. D5/D6/D7 have zero false wakes; D1/D2/D3 each have one, and it is the
   negative fixture.

The two remaining `unknown`s under D7 are `busyquiet` (refusing to classify a running program —
safe, though not correct) and `ps-readhost`, whose prompt renders as `Name: ` and which no
recognizer can claim without claiming every partial line in existence.

**A defect this scoring found in my own detector.** The pager recognizer first carried a `:\s*$`
alternative, meaning to catch `less`'s bare-colon prompt. It matched `Working: ` and scored the
negative fixture as a pager wedge — a false wake on the one arm the entire spike exists to exclude.
It was found by scoring the rule, not by reading it. A bare trailing colon is the shape of half the
partial lines any program ever writes, and no recognizer in 2.9b may be that loose.

---

## 9. OSC133: three producers, two behaviours — and a hand-off to 2.7

Not this task's deliverable, but measured on the way and directly relevant to
`daemon/spikes/osc133-powershell.md`.

| producer | what it emitted | what came out of the pseudoconsole |
|---|---|---|
| bare Rust fixture (`osc133-bare`) | `ESC]133;A BEL` `pty29$ ` `ESC]133;B BEL` … `ESC]133;C BEL` … `ESC]133;D;0 BEL` | **byte-for-byte intact**, all four anchors, all terminators |
| PowerShell writing directly (`ps-osc133-write`, `[Console]::Out.Write`) | the same bytes | **byte-for-byte intact** |
| PowerShell **`prompt` function** (`osc133-control`, `-NoProfile -NoExit`) | `ESC]133;A BEL` `PTY29> ` `ESC]133;B BEL` | **mangled**: `ESC]133;A` `> ` `ESC]133;B BEL` — the `A` anchor lost its BEL terminator and five characters of prompt text vanished |

**ConPTY is not the culprit.** Two producers put the identical bytes through the identical
pseudoconsole and got them back unchanged; the third differs only in being rendered by PowerShell's
prompt machinery (PSReadLine is active — the same capture shows it echoing typed input in
`ESC[92m`). Which component mangles it, and whether real PSReadLine or Windows Terminal shell
integration is affected the same way, is task 2.7's question and I have not answered it. What 2.9a
needs from it is recorded: **an OSC133 consumer must tolerate an unterminated `A` anchor followed by
prompt text**, or it will swallow the prompt into the OSC string. 2.7's brief already requires
malformed/unterminated arms; this is a real-world instance of one, produced by a stock
`powershell.exe -NoProfile` on this machine.

---

## 10. Instrument integrity

**Bite battery — 16/16 rows behaved as declared** (`node bite.mjs`, output committed at
`results/bite.md`). Every row declares its expected verdict before running, mutates a `git`-free
scratch **copy** under an agent-unique `pty29-bite-*` prefix (never the committed results), asserts
its mutation actually changed the file, and reads the analyzer's `VERDICT:` banner rather than its
exit code — a crashed scorer and a real verdict are indistinguishable at the exit code, which is
how four of task 2.6's rows once "passed".

| row | want | got |
|---|---|---|
| control (unmutated) | SCORED | SCORED |
| **wrong-anchor control** — an anchor that matches nothing MUST abort the row | MUTATION-ABORTED | MUTATION-ABORTED |
| `dropped_bytes` non-zero | VOID | VOID |
| grid reported `Lagged` | VOID | VOID |
| `subscriber_missed_prefix` non-zero | VOID | VOID |
| **wedge never unwedged** | VOID | VOID |
| **negative fixture DID unwedge** | VOID | VOID |
| negative fixture not silent through the window | VOID | VOID |
| negative fixture exited instead of spinning | VOID | VOID |
| **OSC133 positive control blinded** (`133`→`134`) | VOID | VOID |
| **detector verdicts unstable across the 3 runs** (the re-derived gate) | VOID | VOID |
| **raw-signature jitter alone must NOT gate** (the demotion, bitten from the other side) | SCORED | SCORED |
| teardown `release_timed_out` | VOID | VOID |
| **negative fixture given y/N text** (nothing structural changed) | CONTRADICTED | CONTRADICTED |
| **a second running arm made prompt-shaped** | CONTRADICTED | CONTRADICTED |
| **OSC133 phase flipped to `C` inside the window** | CONTRADICTED | CONTRADICTED |

**The wrong-anchor row is new, and it is the row that licenses all the others.** Every remaining
row trusts `mutateTraj`/`mutateRaw` to abort when its anchor does not match — and that trust is
itself an absence-claim of exactly the kind §12 is about. A mutator that silently no-ops produces a
green reading *identically* to "this guard is masked by another", which this repo produced four
times in one day across two agents. The row applies a raw-byte substitution whose anchor is
provably absent from the file and declares `MUTATION-ABORTED`. If it ever reports a verdict
instead, every other row in the battery is void, because none of them could then prove its mutation
landed. The same control was run by hand against the text-substitution script used to update the
numbers in this document, and it aborted as required.

The last three are the rows that matter, because they bite the *claims* rather than the captures.
Giving `busyquiet` a `Continue? [y/N]` cursor row — changing not one structural field — makes the
layered detectors cry wait on a running program, which is the direct proof that the text is what
excludes it. The same guard is bitten a second time on `running-noisy` so it is not keyed to
`busyquiet` by accident (§6's mutually-masking-guards rule).

**Two defects the battery found in this leg's own instruments**, which is the argument for having
written it:

1. **A mutation that landed in the file but not in the measurement.** The OSC133-flip row first
   inserted `ESC]133;C` *after* the `B` anchor. The `B` anchor ends at byte 208 and the observation
   point is at `ev_bytes = 208` exactly, so the new anchor fell one byte outside the window the
   detector reads. The file genuinely changed, the "did the mutation land?" assertion passed, and
   the row scored SCORED where CONTRADICTED was wanted. This is a variant of §6's trap that a
   file-level diff check cannot catch — the diff was real and the test was vacuous — and only the
   row failing loudly against its declared want surfaced it. Fixed by inserting *before* the anchor.
2. **Single-run mutations tripping the wrong gate.** Several fields these rows touch are part of
   the 3-run stability signature, so mutating run 1 alone would have produced VOID from the
   STABILITY gate rather than from the gate under test — the row would have passed having proven
   nothing. Every such row now mutates all three runs, leaving the intended guard alone.

**Process hygiene.** A `pty29-*` process census immediately before and after the capture run: **0
before, 0 after**, and the run aborts on either. All 42 captures tore down through the registry's
bounded path (`AlreadyExited` × 33, `Graceful` × 9) with `release_timed_out = false` on every one.
The absolute console-host count is recorded but deliberately **not** a gate — task 2.6 §6 measured
it drifting on this machine for unrelated reasons, and it drifted here too (23 → 33 → 25 across
this session's runs). The `pty29-*` count is scoped to this leg's own binaries and cannot be diluted
by someone else's shell.

**"Does anything conclude from an absence?"** — see §12.

---

## 11. Recommended shape for 2.9b

```
        ┌─ OSC133 phase available?  ── yes ──▶ C → Running
        │                                       B / A / D → AtPrompt
        │                                       (never Unknown; never overridden below)
   obs ─┤
        └─ no ──▶ not alive                  ──▶ Exited
                  output within QUIET_MS     ──▶ Unknown        (NOT Running — see 11.3(b))
                  cursor NOT parked          ──▶ Unknown        (not Running — see below)
                  parked + named wedge match ──▶ AwaitingInput { wedge, confidence: Heuristic }
                  parked + shell-prompt tail ──▶ AtPrompt      { confidence: Heuristic }
                  otherwise                  ──▶ Unknown
```

> [!warning] CORRECTED 2026-08-07 by task 2.9b round 2 — this diagram contradicted its own rec 11.3(b)
> The `output within QUIET_MS` row used to read `──▶ Running`, while recommendation 11.3(b) below —
> which the 2.9a review gate called the **strongest argued item in this document** — says the opposite:
> *never treat "not quiet" as **evidence of** `Running`, only as absence of evidence for
> `AwaitingInput`.* Recent output is compatible with a program that printed a line and blocked on a
> read on its very next instruction, so serving `Running` there is the **false calm** that hides a
> wedged password prompt.
>
> 2.9b shipped 11.3(b), not the diagram: `Basis::RecentOutput` yields `Unknown`, and
> `not_quiet_is_never_evidence_of_running` fails if that changes. The diagram is corrected rather
> than left standing, because a reader following it would reintroduce exactly the defect the
> recommendation two paragraphs down exists to forbid — and a contradiction between a figure and the
> prose beside it is resolved by whoever reads the figure first.

Seven concrete recommendations, each traceable to a row above:

1. **OSC133 is the primary layer and it is authoritative where present.** D4 is never wrong. It
   should short-circuit, and no heuristic below may override it. It is available on 3 of 14 arms
   here, so it cannot be the only layer.
2. **Ship a fourth state, `Unknown`, and make it the default.** This changes roadmap 2.9b's stated
   acceptance (`running` / `awaiting-input` / `at-prompt`) and is flagged as an owner decision in
   §13. The evidence for it is the whole of §5: on `busyquiet` there is no correct answer available
   from passive signals, and the alternatives to `Unknown` are a false wake or a false calm.
3. **Quiescence and cursor-parking are a NECESSARY GATE, never sufficient evidence.** They cost
   nothing and they eliminate `running-noisy` and `exited`. They must never be the last thing
   consulted before emitting `AwaitingInput` — D3 is the measurement of what happens when they are.
   **And quiescence is not self-consistent** (§7): for a fixed program in a fixed state it moves
   with process startup latency and machine load. 2.9b must therefore (a) pick a quiet threshold
   with real margin rather than the 1 s used here, (b) never treat `not quiet` as *evidence of*
   `Running` — only as absence of evidence for `AwaitingInput`, which is the difference between
   `Unknown` and a false calm, and (c) treat a freshly-spawned session as `Unknown` until it has
   been quiet once, because a shell that is still booting is indistinguishable from one producing
   output.

3a. **Ship the PowerShell profile snippet, and treat it as on the critical path — not as polish.**
   §4a: a bare `powershell.exe` emits zero OSC133 marks, so on an unconfigured shell the layered
   signal loses its only never-wrong layer and degrades to the exact pair §5 proves cannot separate
   `password` from `busyquiet`. The snippet must add the `C` mark the documented Microsoft recipe
   omits (Windows Terminal synthesizes `C`; Manifold occupies WT's role and must not assume it).
   When the snippet is absent, 2.9b must degrade **explicitly** — a `confidence: Heuristic` state
   and a surfaced "shell integration not detected", never a silent downgrade that looks the same
   as a confident answer.
4. **The wedge recognizers are named, per-wedge, tightly anchored, and each one carries a test that
   asserts it does NOT match the negative fixture's `Working: `.** The capped three are the three
   in §8; `press any key` is worth a fourth (D6, +1 correct, 0 new errors). Every pattern must be
   argued against a partial line, not against a prompt.
5. **Report a confidence, not a boolean.** `Osc133` vs `Heuristic` should be on the state, so 2.10
   and 2.12 can decide whether a notification or an auto-answer is warranted. `term_answer`
   (2.12) auto-responding to a `Heuristic` verdict would be writing bytes into a program that may
   simply be busy.
6. **Never write to the child to probe its state.** The only signal in this spike that reliably
   separates waiting from working is the active input write, and it is an instrument precisely
   because it is destructive.
7. **Compare against the cursor's UNTRIMMED row.** `GridCore::screen()` trims trailing spaces and
   ConPTY renders a prompt's trailing space as `ESC[1C`, so `cursor_col == len(trimmed_row) + 1` is
   the *normal* prompt shape. A detector that requires equality will miss almost every real prompt.
   Use a signed gap in `{0, 1}` as this spike does.

**Regression corpus for 2.9b:** all 14 arms, `busyquiet` mandatory. Because these are trajectories
rather than final screens, the 2.11 asciicast recorder is the natural carrier — the roadmap says
so, and it remains the right call. But the justification has to be restated, because the one this
paragraph originally gave has been retracted:

- **The old reason was wrong.** It claimed replay-based regression is viable because the
  pre-observation byte prefix is stable. §7 shows it is not. Live captures diverge in the prefix on
  ConPTY's prologue race, and a corpus built on an assumption of byte-stability would fail
  intermittently for reasons having nothing to do with 2.9b.
- **The correct reason is that replay REMOVES the instability rather than depending on it.** A
  recorded cast is a frozen byte sequence with frozen inter-event timing. Replaying it makes the
  trajectory deterministic — which is exactly the property the live captures lack, and the reason
  the 3-run gate had to be weakened to verdict-level (§7). A replay corpus can legitimately gate on
  the full signature, and 2.9b's should.
- **But determinism is not correctness, and this applies on EVERY axis, not just to quiescence.** A
  cast has to be *recorded from* a live capture, so the instability is not removed — it is **frozen
  in as one unexamined draw** from a distribution this leg has now shown to vary on at least three
  independent axes. Record `ps-idle` on the run where settle was 568 ms and the corpus asserts
  something materially different from the same arm at 4109 ms (§7a). Record `ps-securestring` at
  `post_bytes = 26` rather than 7 and the corpus asserts a different unwedge magnitude (§0) —
  including a different teardown outcome, `AlreadyExited` vs `Graceful`. Record `confirm` on either
  side of the ConPTY prologue race and the corpus freezes a different byte prefix (§7). **A frozen
  cast makes a test repeatable, not right; whichever draw is recorded silently becomes the
  specification.** 2.9b should therefore record deliberately — pick the draw, or record several per
  arm and say which property each is asserting — and should never read "the corpus is green" as
  "the property holds across machines". The frozen draw is a sample of size one that runs forever.
- **Two properties 2.9b must not assume of a cast**, both from the recorder's own disclosed
  behaviour. First, **a marker event can precede the output that triggered it** when a chunk ends
  mid-character and a marker or resize arrives before the completing bytes: sub-millisecond and
  correct in aggregate, but a state-transition assertion of the form "the `C` mark is followed by
  output" can flip on it. Assert on the *set and order of marks* and on the *grid state after
  applying all events up to a point*, never on strict marker-vs-byte adjacency. Second, replay
  reproduces the recorded timings, not the machine's — so a cast recorded on an idle machine will
  never exhibit the startup-latency `quiet_over` flip that §7 measured. **A replay corpus therefore
  cannot be the only test of the quiescence layer**; that one needs a live or synthetic
  slow-start arm, and 2.9b should carry one deliberately. (That is the *instance* of the general
  point in the bullet above — it is the axis this leg happened to measure first, not the only one.)

This is a note about what the corpus can prove, not a dependency: nothing in this spike is built
against the recorder, and its casts were not used to produce any number here.

---

## 12. Limits, and the concluding-from-absence answer

**L1 — six arms, one machine, one viewport.** Every number is Windows 11 / `os-kernel32` /
30x120. The pager arm's wedge point (`14%`) is a function of the row count; a different viewport
moves it. Nothing here is claimed for Unix PTYs.

**L2 — the wedges are standalone processes, not commands inside a shell session.** Production 2.9b
watches a long-lived shell that transitions at-prompt → running → awaiting-input → at-prompt within
one session. This spike captures each state in isolation. The transition *sequence* — which is where
OSC133's `D`-then-`A` pairing earns its keep — is unmeasured, and 2.9b should not assume the
per-state findings compose.

**L3 — the text recognizers are validated against 14 arms, one of them adversarial.** That is
enough to reject the loose patterns (§8) and nowhere near enough to characterise their
false-positive rate on real build output. D7's shell-prompt tail (`> $ # %`) in particular is
untested against, say, a program printing XML.

**L4 — `at-prompt` vs `awaiting-input` is structurally undecidable without OSC133.** An idle
`cmd.exe` prompt and a wedged password prompt differ in no structural signal measured here. D7
separates them by a text convention, which is a convention, not a guarantee.

**L6 — the raw-byte corpus is only reproducible on Windows with `core.autocrlf=true`, and this
is measured rather than suspected.** `results/runs/*.raw.bin` are raw terminal bytes containing
`\r\n`, git holds them **LF-normalised** (no `.gitattributes` covers them — 25 of the 42 are
EOL-converted on checkout), and the *original* captured bytes are the CRLF form that the
`autocrlf` round-trip happens to restore. The proof runs the other way: pinning `** -text` in this
directory and re-materialising the captures flips `cmd-idle`'s `pre_obs_bytes_identical_obs` from
true to false and `verify-artifacts.mjs` FAILS. So on a checkout where those files materialise LF —
any Linux or macOS clone, or any Windows clone with `autocrlf=false` — **the corpus is not the
corpus that was captured**, and at least one committed observation moves.

Two consequences, neither of them fixed here. **Nothing can recover the original bytes from the
blob** for a file that mixed the two endings, because normalisation already discarded the
distinction; only a re-capture can, and re-running `capture.mjs` was out of scope for this round.
And the three GENERATED artifacts in `results/` are pinned `-text` while the captures are
deliberately NOT (`results/.gitattributes` says why at length) — a wider pin looks tidier and
rewrites the evidence. 2.9b, if it inherits these captures, should either re-capture with the
attributes in place from the start or treat the corpus as Windows-only and say so.

**L5 — the stability gate proves reproducibility of the VERDICTS, not of the trajectories.** §7.
Three runs, one machine, one load level. The underlying traces are demonstrably non-deterministic
and a signal that is stable across three consecutive runs but varies by machine would not be
caught. This limit is stated because the previous version of this document claimed the stronger
property and was wrong.

**"Does anything you wrote conclude from an absence?"** Seven places it could have. Three were
already closed by a bite row, one was named rather than fixed, and **three more were found during
re-derivation** — which is §7 of `docs/agent-workflow.md` behaving exactly as advertised: the
answer to "is that a one-off or a pattern?" has never once been "just one" on this project.

Found during re-derivation:

- **"The bite battery passed, therefore its mutations landed."** The battery asserted per-mutation
  that the file changed, but nothing asserted that the *assertion itself* fires. A no-op mutator
  and a masked guard are byte-identical greens. Closed by the new `WRONG-ANCHOR-CONTROL` row
  (§10), which is a different mechanism from the thing under test: it exercises the abort path,
  not the analyzer.
- **"The stability gate passed, therefore the captures are stable."** The gate passed once and was
  reported as a property. It is not one. Re-running is the independent instrument that proved it —
  a gate cannot establish its own reproducibility, and only a *second run by a different agent*
  could distinguish "this holds" from "this held that afternoon". Closed by §7, and the honest
  residue is L5.
- **"No arm reported `subscriber_missed_prefix`, therefore the subscribe window is empty."** The
  original document did not claim this outright, but it read that way. During re-derivation one
  capture of `running-noisy` reported `subscriber_missed_prefix = 1` — a single byte published
  between `create()` returning and `subscribe()` being called — and the liveness gate correctly
  VOIDed the arm. **The window is real, it is small, and it is now an observed value rather than
  an assumed zero.** That the driver reported it rather than assuming it away is the reason it
  was visible at all; it is the `GridHealth::missed()` discipline paying off in a second place.

Already closed, and re-confirmed:

- *"No OSC133 was observed on the bare fixtures"* — the headline trap, since a scanner that matches
  nothing and a stream containing nothing read identically. Closed by the `osc133-bare` positive
  control, gated in `liveness`, and bitten by `OSC133-POSITIVE-CONTROL-BLINDED`.
- *"The wedge was quiet, therefore it was waiting"* — closed by the `unwedged` control (§2) and
  bitten in both directions.
- *"No console-mode change / no private mode / no DSR reached the master"* — the same scanners
  report the session prologue's toggles on every arm and `dsr_answered` is a read counter, so these
  are read zeros rather than silences. This is the `GridHealth`/`missed()` discipline applied to a
  measurement instead of to a type.
- **Still open, and named:** `ps-readhost` and `busyquiet` end as `Unknown` under every layered
  rule. `Unknown` is an honest report, but a 2.9b that emits it must not let a downstream consumer
  treat "we did not say awaiting-input" as "it is not awaiting input" — which is the same shape one
  layer up. 2.10's notify path should be able to distinguish "known running" from "unknown".

### What the ACCEPTANCE list was missing — four gaps, found by the 2.9a review gate

The list above asks whether a *claim* rests on an absence. The gate asked the sharper version —
which *checks do not exist* — and found four. Two are now closed and two are handed forward:

1. **Nothing regenerated the committed artifacts and compared them. CLOSED.** This is not
   hypothetical: `analyze.mjs` wrote its `scored.json` unconditionally into the committed
   `results/` directory whatever capture set it was pointed at, ahead of every exit path, so all 16
   of `bite.mjs`'s mutant runs overwrote it and the last one won. **The committed `scored.json` was
   the final bite row's mutant** — `osc133-bare` with `anchors="A,C"` and D4–D7 `running` against a
   declared truth of `at-prompt`, i.e. a committed artifact falsifying recommendation 11.1, the
   claim the layered design rests on. Nothing in the file marked it, `report.md` disagreed with it,
   and §14's own reproduce order (`bite.mjs` last) *guaranteed* it. Closed two ways: the scorer now
   writes beside the run directory it actually scored, and `verify-artifacts.mjs` re-derives both
   artifacts from the committed captures and fails on any difference. **One command would have
   caught it and no command ran it** — that is the whole lesson.
2. **No bite row could prove WHICH gate it tripped. CLOSED.** The VOID banner carries a count, the
   per-gate detail went through `say()`, and `bite.mjs` runs the scorer under `PTY29_QUIET=1` and
   matched only `/VERDICT:\s*([A-Z]+)/`. So "16/16 rows behaved as declared" and "16/16 rows tripped
   the gates they name" were two mechanisms with one end state and only the first was measured —
   §6's mutually-masking-guards rule, left open inside the very battery built to honour it.
   `analyze.mjs` now emits `VOID-GATE: <arm> :: <gate> = <detail>` on stderr, every row declares the
   exact gate set it must trip (an empty set for the SCORED and CONTRADICTED rows), and a row whose
   verdict is right for the wrong reason now FAILS. Measured result: each VOID row trips exactly its
   named gate and nothing else — in particular `NEGATIVE-FIXTURE-NOT-SILENT` does **not** also trip
   `has_observation_point`, which was the specific masking the gate suspected.
3. **No magnitude floor on the unwedge control. HANDED FORWARD, deliberately.** `post_bytes > 0` is
   a floor the value can fall almost the whole way through without crossing: `ps-securestring` fell
   26 → 7 B (−73%) and the gate registered nothing. It is **not** tightened here, because §0's table
   shows 6 of 14 arms move `post_bytes` within this single pass — any constant or ratio tight enough
   to catch a real collapse fires on this pass's own data, and tuning a threshold against a
   distribution just proven unstable is the wrong-band error one level up. The honest instrument at
   n=3 is disclosure, so §1a of `results/report.md` now prints all three values, the spread and the
   teardown outcome per arm, and `scored.json` carries `post_bytes_runs`. **2.9b: compute the
   distribution, then gate.**
4. **No control that the observation window is adequate. HANDED FORWARD.** §7a. Every control tests
   the fixtures; none tests `observe_ms`.

### The sibling shape: two mechanisms, one end state

*When two mechanisms produce the same end state, a test on the end state cannot distinguish them.*
This spike is built out of that hazard, because **quiescence IS an absence** — a shell genuinely
idle at a prompt and a capture pipeline that has silently died both produce zero bytes. Every
quiescence-based conclusion in this document therefore needs an independent positive control
proving the capture path was live and *would have* recorded output had any arrived. Three
independent ones exist, and they are independent of each other:

| the zero being interpreted | the mechanism that could fake it | the positive control, and why it is a different thing |
|---|---|---|
| a wedge arm emitted nothing during the window | the child died, or the tap was never connected | **the `unwedged` input write.** Bytes written at a known instant produced tens to thousands of bytes afterwards on the same session, through the same tap (run 1: +41 / +46 / +1099; the magnitudes move run to run and only the SIGN is claimed — §0, §1a). A dead pipeline cannot produce that. Bitten both directions |
| `busyquiet` emitted nothing | the fixture exited early, so "quiet" is "gone" | **`child_running` asserted true at teardown**, plus a spin (15000 ms) strictly longer than the window. Bitten by `NEGATIVE-FIXTURE-DIED` |
| "no OSC133 on the bare fixtures" | the scanner matches nothing at all | **`osc133-bare` emits all four anchors from known constant bytes** and a liveness gate refuses to score unless the scanner finds them. Bitten by `OSC133-POSITIVE-CONTROL-BLINDED` |

The general form of the trap, restated for 2.9b: `quiet_ms` large is only evidence about the
*program* if the *pipeline* is independently known to be alive. In this spike that knowledge comes
from writing bytes in and watching them come out — which is destructive, and is why §11.6 forbids
2.9b from doing it. **2.9b therefore needs a non-destructive liveness proof for its own capture
path** (the session's byte counter advancing anywhere, `GridHealth` being readable, the child
handle being open) before it may interpret a long quiet as `AwaitingInput`. Without one, "the user
is being asked for a password" and "our reader thread died twenty minutes ago" are the same
observation. That is a 2.9b requirement this spike could not discharge for it, and it is listed
in §13.

---

## 13. Open decisions for the owner

1. **A fourth state.** Roadmap 2.9b's acceptance names three states. §11.2 recommends `Unknown` as
   a first-class fourth. This is an acceptance change and is not mine to make.
2. **Is `cmd.exe /c pause` in scope?** The roadmap caps 2.9b at three wedges; `press any key` is a
   fourth, measured at +1 correct and 0 new errors (D6). It is also the Windows-native prompt the
   2.9a brief specifically required be captured, so leaving it permanently `Unknown` is an odd
   place to land.
3. **Is the D7 shell-prompt recognizer worth its risk?** It takes the score from 10 to 12 with zero
   measured errors, and it is the only thing separating `at-prompt` from `awaiting-input` without
   OSC133 — but its false-positive surface (L3) is uncharacterised.
4. **Does the PowerShell profile snippet become a shipped, promoted part of Manifold?** §4a/§11.3a.
   The measurement says input-state detection on a stock shell is materially worse than on a
   configured one, so this is a product decision about first-run experience, not just a packaging
   one. It also overlaps 2.7's own decision on the same snippet, and the two should not be made
   independently.
5. **2.9b needs a non-destructive liveness proof for its capture path** before it may read a long
   quiescence as `AwaitingInput` (§12, the sibling shape). This spike proved liveness by writing
   bytes into the child, which §11.6 forbids in production. Identifying the passive substitute is
   scoped work 2.9b must carry, and it is called out here because it is a *new* requirement the
   spike surfaced rather than one the roadmap already names.

---

## 14. Reproducing

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cd daemon/spikes/input-state-2.9a/pty29-probe && cargo build --release   # detached crate
cd ..
node make-fixtures.mjs        # regenerates fixtures/pager-payload.txt
node capture.mjs              # 42 captures, ~7 min; aborts on any incomplete or leaked process
node analyze.mjs              # WRITES results/scored.json AND results/report.md   (no redirect)
node bite.mjs                 # WRITES results/bite.md                        (no redirect)
node verify-artifacts.mjs     # ACCEPTANCE: the committed artifacts must equal a fresh run
node show.mjs <arm> [run]     # one capture's trajectory and raw bytes, for reading by hand
```

Exit codes: `analyze.mjs` — `0` SCORED, `1` CONTRADICTED (a claim in this document is falsified by
the data), `2` VOID (a liveness or stability gate failed). `bite.mjs` — `0` all rows as declared.
`verify-artifacts.mjs` — `0` the committed artifacts reproduce, `1` they do not. Never read one
through a pipe.

**No redirects, and that is a fix rather than a style preference.** `report.md` was previously
produced by hand, and its committed form is stdout followed by stderr — but in the source the
stderr `NOTE` is emitted BEFORE the stdout banner, so the obvious command
`node analyze.mjs > report.md 2>&1` interleaves them the other way round and produces a file the
acceptance check correctly rejects. **The documented reproduce step could not be performed**, and
the next person to try it would have concluded the checker was broken. Found by the 2.9a
re-review. Each script now writes its own artifacts, beside the capture set it was actually
pointed at, so there is no shell incantation left to get wrong and `git status` after a rerun is
the proof: all three files come back byte-identical.

> [!important] **Prove a regeneration claim in a FRESH CLONE, never in the tree where the generator
> has already run.** The general lesson from this leg, and it cost two review rounds to learn.
>
> "Rerunning the pipeline leaves the tree clean" was verified here in the worktree where
> `analyze.mjs` had already written its output — so the generator's own prior run was what made the
> proof pass. In a fresh clone the three artifacts materialise CRLF, the first regeneration rewrites
> them as LF, and `git status` shows three modified files with `git diff --ignore-cr-at-eol`
> perfectly clean. **An idempotence or regeneration proof taken in a tree that has already run the
> generator is not evidence of anything**, and it is the same shape as every other finding in this
> leg: the instrument and the thing under test were not independent.
>
> Fixed by `results/.gitattributes`, which pins the three generated artifacts — and only those — to
> LF. Verify a `.gitattributes` **positively**, with `git check-attr -a <file>` (expect
> `text: unset`), never by observing a clean `git status`: an attributes file whose patterns match
> nothing produces exactly the same clean status. And note that adding one does **not** repair an
> existing checkout — git's stat cache makes `git checkout -- <path>` a no-op — so delete the tracked
> files first and then check them out. A fresh clone or a new `git worktree add` is correct
> automatically.

**Run `verify-artifacts.mjs` last, and treat it as the gate on the other two.** It copies the
committed captures to a scratch directory, re-scores them there, and semantically diffs the result
against committed `results/scored.json` and `results/report.md`. `bite.mjs` running last used to
leave a mutant `scored.json` committed (§12); it no longer can, and this is the check that says so
rather than the assumption that it does not. A missing fresh artifact or a scorer that never reached
its banner is a FAIL, never a match — the two are only distinguishable if you assert the banner.

Two properties of that check are worth knowing before relying on it, both learned by having it
mutated in someone else's hands:

- **The comparison is symmetric and the field set is DECLARED** (`REQUIRED_FIELDS` in
  `verify-artifacts.mjs`). It once iterated only the fresh artifact's keys, so a fabricated field in
  the committed file was never looked at — and, far worse, a scorer that stopped emitting
  `predictions` narrowed the loop along with the output and the tool still reported that the
  artifacts "reproduce exactly", while no longer comparing the field that carried the original
  defect. **A key set derived from the data cannot notice its own narrowing.** Adding a field to
  `scored.json` therefore means declaring it here too; that friction is deliberate.
- **`results/bite.md` is NOT checked by it.** `bite.mjs` writes that file itself from its own
  transcript, and no other process writes there, so it has no equivalent of the cross-write hazard.
  Stated rather than left to be assumed.
