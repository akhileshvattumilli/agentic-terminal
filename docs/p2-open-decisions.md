# Phase 2 — open decisions and owner rulings

Phase 2's owner-level decisions previously lived only in §5 of whichever `RESUME-*.md` was current.
That file is superseded roughly daily, which is how a decision quietly stops being tracked. They live
here now. Format follows `docs/p1-open-decisions.md`.

---

## 1. RESOLVED 2026-08-05 — Owner decision 4: Manifold SHIPS the PowerShell instrumentation snippet, and instrumentation state is a REPORTED capability, never inferred

Supersedes the framing in `RESUME-2026-08-05.md` §5, which posed this as a binary: *either* ship a
profile snippet *or* input-state detection does not work on unconfigured PowerShell. **Measurement
shows there is a third option, and it is the correct one.**

### The measurement

Re-ran task 2.7's three `#[ignore]`d spike arms on 2026-08-05, on this machine, against installed
PSReadLine — `cargo test -p manifoldd --test osc133_powershell_spike -- --ignored --nocapture`,
**3 passed / 0 failed**, exit 0. Full capture: `docs/research/2026-08-05-powershell-osc133-rerun.log`.

| Arm | Marks | Finished envelopes | Anomalies | `envelope.output` |
|---|---|---|---|---|
| 1 — bare `powershell.exe -NoLogo -NoProfile` | **0** (977 bytes captured, 0 tap-dropped) | 0 | 0 | — |
| 2 — documented WT profile | 11 | 3 | **3 × `FinishWithoutExecute`** | **`<absent>` on all 4** |
| 3 — WT profile **+ the 5-line PSReadLine Enter handler** | **19** | 4 | **0** | **populated** |

This reproduces 2.7's recorded arm-3 numbers exactly (19 marks / 4 envelopes / 0 anomalies / `D;-1`,
here at offset 1759) on a second day and a separate run, so that result is no longer inherited from a
dead agent — it is independently confirmed.

### Why this is critical path, now with a mechanism rather than an argument

Look at the `output` column, not the mark count. Task 2.8's `diff_since_mark` returns `NoOutputSpan`
when `envelope.output` is `None` (caveat 3). **Arm 2 has no output span on any envelope; arm 3 has one
on every envelope.** The missing `C` mark is therefore not a 2.7 completeness detail — it is exactly
what makes **diff-since-mark return `NoOutputSpan` for every PowerShell command ever run**. §5 said
the 2.7 snippet decision and the 2.9b snippet decision "overlap"; they are in fact the **same
decision**, and this item closes both.

### The ruling

1. **Manifold ships the instrumentation snippet as a first-class, versioned artifact** — the 5-line
   PSReadLine Enter handler plus the WT profile lines it depends on — not as prose in a README.
2. **Instrumentation state is a three-valued capability that Manifold MEASURES and REPORTS**, derived
   from positive signals rather than from silence:
   - `Uninstrumented` — zero OSC 133 marks, **and** proof that bytes flowed and nothing was
     tap-dropped (arm 1 already asserts exactly this before reading `marks == 0`).
   - `PartialNoCommandMark` — `FinishWithoutExecute` anomalies present, `output` absent. **A positive
     signal**, not an inference: arm 2 announces itself in the anomaly counter.
   - `Full` — zero anomalies, `output` spans present.
3. **No consumer may silently degrade.** A consumer that cannot answer under the current state must
   say which state it is in, not return a plausible answer computed without the evidence. This is
   `agent-workflow.md` §7 applied at the product boundary: on an uninstrumented shell, "no marks
   arrived" and "this shell has no marks to send" are the same observation, and only a positive
   capability reading distinguishes them.
4. **`mfd init` must NOT write the user's `$PROFILE` implicitly.** It prints the snippet and reports
   the detected state; an explicit opt-in flag (e.g. `--install-shell-integration`) performs the edit,
   and only with a backup. Editing a user's shell profile as a side effect of an unrelated command is
   exactly the class of action this repo requires consent for.

### Consequences per task — read before writing the briefs

- **2.8 — NO CHANGE REQUIRED, and this strengthens a standing ruling.** `NoOutputSpan` is already the
  correct product surface for states 1 and 2: an explicit variant the caller must match on, never a
  silent empty diff. The orchestrator's KEEP ruling on the `DiffOutcome` variants now has a second,
  independent justification — the bare-PowerShell path is not a hypothetical, it is the *default*
  path on an uninstrumented Windows box. **The leg stays frozen at `ff1d497`; nothing here reopens
  it.**
- **2.9b — may not read long quiet as `AwaitingInput` in state 1 or 2.** Under those states the
  cursor+quiescence pair is all that remains, and 2.9a's headline finding is that nothing structural
  separates a password prompt from a busy silent program. Report the state instead.
- **2.12 — `term_output(since)` must return the instrumentation state alongside the payload**, so an
  external MCP client can distinguish "no output" from "this shell cannot tell you."
- **2.14 — the Codex adapter inherits that contract.**

### What this ruling does NOT decide

Whether the snippet ships enabled-by-default for shells Manifold spawns *itself* (as opposed to the
user's own interactive shell) is a separate question, because a spawned shell's profile is Manifold's
to control. Left open deliberately — it interacts with the V4 authenticated-session validation that
gates 2.14.

---

## 2. OPEN — Owner decision 5: 2.9b needs a NON-DESTRUCTIVE liveness proof

Carried unchanged from `RESUME-2026-08-05.md` §5. The 2.9a spike proved liveness by **writing bytes
into the child**, which recommendation 11.6 forbids in production, so it may have established
feasibility with an instrument 2.9b cannot use. **Not closable from the orchestrator's chair** — it
needs a measurement 2.9b must design. It is also the central question of the 2.9a gate (see
`RESUME-2026-08-05.md` §4), so it should not be answered before that gate runs.

Ruling 1 above **narrows** this but does not close it: on a `Full` shell the `C`/`D` marks give a
non-destructive liveness signal for free. On `Uninstrumented` and `PartialNoCommandMark` shells the
question stands exactly as posed.

---

## 3. OPEN — a replay corpus can never exhibit the startup-latency quiescence flip

Carried from `RESUME-2026-08-05.md` §5. Replay reproduces recorded timings, so the corpus cannot be
the only test of the quiescence layer; 2.9b needs a deliberate slow-start arm, live or synthetic.
