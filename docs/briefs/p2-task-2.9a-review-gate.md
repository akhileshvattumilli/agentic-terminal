# Review gate — task 2.9a (input-state spike)

You are the **review gate** for task 2.9a. This gate **has never run**. The implementation is done and
committed; nobody has independently examined it.

This leg is unusual and you must hold the unusual standard it needs: **it touches zero Rust.** Its
deliverable is a *findings set* — a feasibility conclusion and a recommendation list that task **2.9b
will implement**. So a wrong APPROVE here does not ship a defect today; it ships a design tomorrow,
arriving in 2.9b's brief stamped "settled by the 2.9a gate," where nobody re-examines it. **Review it
as a design document that is about to become code, not as a spike that is already over.**

## 0. Hard constraints

- **Repo is LOCAL-ONLY. No remotes exist. NEVER push, never add a remote, never publish.**
- **Read-only with respect to the real repository and every worktree** — `~/agentic-terminal-p1`,
  `~/agentic-terminal-p2-diff`, `~/agentic-terminal-p2-instate`. No edits, no commits, no
  checkout-family commands there.
- Verify from your **own `git clone`** of `~/agentic-terminal-p2-instate` at `9145584`, **never
  `cp -r`** (a copied worktree's `.git` is a file pointing back at the shared admin directory).
  **Prefix every scratch dir and log file `rev29a-`.**
- **`cwd does not persist between tool calls.`** Absolute paths for every file operation, `git -C
  <abs>` for every git command.
- Never run `claude -p` — it spends the owner's paid money. **`bench/harness/run.mjs` is the harness
  that does this; do not invoke it.** (`bench/injected-errors/harness.mjs` is a different, free one.)
- The spike's probes spawn real shells. If you re-run any of them, use a `rev29a-` scratch dir and set
  `MANIFOLD_HOME` to a scratch path.

## 1. What you are reviewing

| | |
|---|---|
| Branch | `leg/p2-input-state-spike`, tip **`9145584`**, worktree `~/agentic-terminal-p2-instate` |
| Base | `fca4c14` (derive it yourself with `git merge-base` against `p1-l2-mcp`) |
| Scope | **157 files, +37,216 lines, zero deletions** |
| Rust touched | **NONE.** Orchestrator verified twice, most recently 2026-08-05: `git diff --stat fca4c14 9145584 -- crates/` is **EMPTY**. The 442/0/4 baseline is untouched by construction — **do not spend budget re-measuring the Rust suites.** |

## 2. Settled facts — do NOT re-derive or re-litigate

1. **The implementer chose FINISH over REDO, and that was ruled correct.** Provenance *was*
   establishable; it rebuilt `pty29-probe` from committed source and re-ran the pipeline four more
   times — 168 fresh captures atop the inherited 42, **five passes total**.
2. **Detector table, identical on every one of the five passes:** D1 7/7, D2 8/6, D3 8/6, D4 3/0/11,
   D5 9/0/5, D6 10/0/4, D7 12/0/2.
3. **HEADLINE FINDING: nothing structural separates a password prompt from a busy silent program —
   only the text does.**
4. **It RETRACTED an inherited claim, and the retraction is sound.** The dead agent's "3 runs,
   signature-stable and byte-identical on all 14 arms" held on that pass and no other. Re-runs at the
   3000 ms window came out VOID on 4 and 5 arms **with different membership each time**. Root cause:
   **quiescence is not self-consistent** — at a fixed observation point, shell startup latency flips
   `quiet_over` for the same arm in the same state (PowerShell booting in 2.5 s instead of 0.3 s), and
   one arm was measured before its prompt had rendered at all. **A detector treating "not quiet" as
   "running" will misread a booting shell.** Fix applied: window 3000→6000, spins 9000→15000, VOID now
   gates the seven detector verdicts, signature/byte stability demoted to *reported observations*
   bitten from both sides. Battery 16/16 including a new wrong-anchor control.
5. **Owner decision 4 is RESOLVED (2026-08-05) and it NARROWS this leg — see
   `docs/p2-open-decisions.md` §1.** Manifold will ship the PowerShell instrumentation snippet, and
   instrumentation state becomes a measured three-valued capability
   (`Uninstrumented` / `PartialNoCommandMark` / `Full`) derived from positive signals, never inferred
   from silence. **Consequence for your review: on a `Full` shell the `C`/`D` marks give a
   non-destructive liveness signal for free, so the §3.1 question below applies to the
   `Uninstrumented` and `PartialNoCommandMark` states — it is narrowed, NOT closed.**

## 3. The four questions this gate exists to answer

§4 of `docs/RESUME-2026-08-05.md` scoped these. They are the gate.

### 3.1 CENTRAL — does the feasibility finding survive without the destructive liveness proof?

The spike proved liveness by **writing bytes into the child.** Recommendation 11.6 **forbids that in
production.** So the leg may have established feasibility using an instrument 2.9b cannot use.

This is the sibling shape at its most dangerous: *"the user is being asked for a password"* and *"our
reader thread died twenty minutes ago"* are **the same observation**. If the only thing that
distinguished them was a write into the child, then the finding is an artifact of the instrument.

**Your answer must be exactly one of:**

- **(a) intact without it** — and say what carries it instead;
- **(b) intact only for some arms** — *name them*, and name the ones it does not carry;
- **(c) dependent on it, and therefore not production-valid.**

Do not return a fourth, hedged answer.

### 3.2 Is 6000 ms a COMPUTED band, or just a bigger number?

The window moved 3000→6000 and the spins 9000→15000 in response to the retraction. **§6's precedent is
exact and it is the reason this question exists:** a test used 4 KB anchor pads to exercise a width
rule, 4 KB overshot into a *different* guard's territory, the fallback caught it, and the rule under
test was never consulted — the discriminating band was ~2,300 B. **Compute the band; don't pick a big
number.**

So: is there an argument that 6000 ms is above the observed startup-latency distribution by a stated
margin, or was it doubled until the flakiness stopped? A number chosen by "it stopped failing" is
tuned to the observations it was tuned on and will flip again on slower hardware.

### 3.3 Is the 5-pass table stability real, or is VOID-gating discarding the runs that would disagree?

VOID now gates the seven detector verdicts. That is a legitimate fix **and** a potential broken
instrument: **a gate that voids the disagreeing runs and then reports the survivors as unanimous is a
textbook masked measurement.** The detector table being byte-identical across five passes is either
strong evidence or an artifact of what VOID removed.

Establish which. Look at what fraction of arms went VOID per pass, whether VOID membership correlates
with the arms that would have disagreed, and whether the identical table survives if you count VOIDs
as disagreements rather than as absences.

### 3.4 Audit the 180-degree argument inversion in `9145584`, and sweep for siblings

`9145584` exists because the retraction invalidated the **justification** for the regression-corpus
recommendation — it had argued replay is viable BECAUSE the prefix is byte-stable. The recommendation
survives with an **inverted** argument: replay REMOVES the instability rather than depending on it.

Audit that inversion on its merits. Then **sweep for any OTHER claim still resting on the retracted
stability** — §7's rule applies: *every time the answer was "one site," the real answer was "a
pattern."* **One sibling was already found this way**, which is why `9145584` exists at all. Assume
there are more until you have swept and can say where you looked.

## 4. Also required

- **The absence question, on the findings themselves:** does any conclusion in this leg treat "X did
  not happen" as evidence without independently proving X was attempted, and is the thing proving it
  different from the thing under test? Look especially at the seven detectors' negative arms and at
  anything reported as a clean zero.
- **Floors.** 2.11 shipped a `>= 10` where the true value was 13. A bound the thing under test can
  fall a long way without crossing is the recurring form of the absence pattern. Sweep the spike's
  thresholds for them.
- **The 16/16 battery**: does it include a control proving its own instrument aborts (the
  wrong-anchor control is claimed — verify it fires), and are any two of its checks mutually masking?
- **Recommendation-by-recommendation triage.** For each recommendation 2.9b would inherit, say
  whether the evidence behind it is (i) measured and reproduced, (ii) measured once, or (iii)
  argued. **2.9b's brief will be written from your triage**, so an unmarked (iii) becomes a settled
  fact by default.

## 5. Report format

1. **VERDICT**: `APPROVE` | `APPROVE_WITH_CONDITIONS` | `REJECT`, with one paragraph of why.
2. **§3.1 answered as (a), (b) or (c)**, unhedged, with what you ran or read to decide.
3. **§3.2, §3.3, §3.4** each answered explicitly, with evidence.
4. **Findings**: severity · `file:line` · one-sentence defect · **concrete failure scenario** · what
   makes it real rather than theoretical.
5. **The recommendation triage table** from §4.
6. **The absence sweep**: sites found, or "swept these N places, found none."
7. **What you deliberately did not do**, and the end-of-run `git status` of the real worktree.

**It is always OK to stop and escalate.** Bad work is worse than no work. Name the questions you could
not answer rather than letting silence imply a pass. If a settled fact in §2 looks wrong once you are
in the material, say so with reasoning — agents have overridden the orchestrator on this build and
been right, three times. A correction to your own earlier claim, mid-report, is a good sign about the
report; include it.
