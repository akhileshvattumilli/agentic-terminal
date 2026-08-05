# Task 2.6 — PTY re-validation of the Phase 1 shaping pipeline (THE HARD BLOCKER)

Ordered 2026-08-04. Base: `p1-l2-mcp` @ `5a959f0` (Wave 2 merged). Roadmap task 2.6, Size M —
**the hard blocker**: 2.7, 2.9 and 2.11 do not start until this clears or the pipeline is patched.
Runs FIRST and ALONE — no concurrent leg this time.

## 1. The question, precisely

Phase 1's shaping pipeline (the 1.4 classifier + 1.6 stages in `crates/shape`) was tuned against
PIPE-captured output. Phase 2 sessions capture through ConPTY, which transforms the byte stream
(VT sequences, CRLF handling, viewport repaints, win32-input-mode negotiation — see
`daemon/spikes/conpty.md`). The question: **does the pipeline's measured performance survive
PTY-captured payloads?** Acceptance criteria from the roadmap, verbatim thresholds:
- re-run the FULL frozen checksummed corpus through the pipeline, PTY-captured vs pipe-captured,
  **with `crates/shape` UNMODIFIED** — you may not touch a stage;
- REGRESSION = any of: a class's retention median drops **>10 percentage points**; **any**
  retention fixture fails that passed on the pipe path; precision (as the project honestly
  relabels it — fixture-level specificity) **<95%**;
- on regression: your deliverable is the MEASUREMENT AND THE MECHANISM (which stage, which byte
  transformation, reproduced minimally), not a patch. Patching the stage is a separate,
  owner-visible decision — gap 20's precedent: a FAIL stated plainly beats a quiet absorption.

## 2. How (design constraints, learned the hard way in this repo)

- **Corpus first.** Locate the frozen checksummed corpus (`bench/` — read `bench/tasks/`,
  `bench/injected-errors/`, and the 1.1/1.9 harness docs to find which corpus "the FULL frozen
  checksummed corpus (1.1)" means; report what you conclude it is BEFORE building on it, as a
  checkpoint in your first commit message). Verify its checksums before use — a corpus that
  drifted invalidates every number downstream.
- **The PTY arm re-captures each corpus command's output through a real ConPTY session** using
  the merged 2.4 machinery (`PtySpawner::new(ConPtyHost::System)` — pin the host, record host AND
  flags per fixture, `inherit_cursor=false`, per the Wave 2 rules). The pipe arm is the original
  corpus bytes (that's what "frozen" gives you) — do NOT re-capture the pipe arm unless you find
  the corpus stores something else; if so, stop and report.
- **Determinism honesty:** PTY capture includes timing-dependent bytes (prompt paints, cursor
  queries answered by the DSR responder). Run each capture 3× and diff — if a fixture's PTY bytes
  are not stable, that instability is itself a finding to report with its mechanism, and your
  comparison must state how you handled it (e.g., strip the session preamble to the command's
  output region using a marker protocol — document exactly what you strip and why it cannot hide
  a shaping-relevant difference).
- **The comparison runs the REAL pipeline binary** (`mfd shape` or the crate API — say which and
  why) on both arms' bytes, same thresholds, and scores retention/specificity exactly as the P1
  harness does — reuse its scoring code if importable, and if you must reimplement any scoring,
  pin it against the original with a test (predict-don't-read is this project's cardinal sin).
- `MANIFOLDD`/`mfd` invocations carry `MANIFOLD_HOME=<scratch>` INLINE. Never the `claude` CLI —
  this task is fully offline. Kill every session/console host; nonce process checks with positive
  controls.
- Deliverables: `bench/pty-revalidation/` (harness + per-fixture results as committed data) and
  the verdict table in the finding doc `daemon/spikes/pty-revalidation.md` — per-class medians
  both arms, per-fixture pass/fail both arms, the three criteria evaluated with numbers, VERDICT:
  CLEAR or BLOCKED(mechanism).

## 3. Files

- YOURS: `bench/pty-revalidation/**` (new), `daemon/spikes/pty-revalidation.md` (new). NOT YOURS:
  `crates/shape/**` (the thing under test — UNMODIFIED is the whole point), `crates/mfd/**`,
  `crates/manifoldd/**` (consumer only), `crates/protocol/**`, existing `bench/**` corpora
  (read-only — verify checksums, change nothing), `docs/**`. If the harness needs a helper the
  daemon doesn't expose, report the seam — do not add it.
- Workspace untouched: if your harness is Rust, it is a DETACHED crate (empty `[workspace]`
  stanza) like conpty-spike; Node is also fine (no jq; node -e). `cargo test --workspace` stays
  442/0/4 at your tip.

## 4. Discipline

Everything in `docs/agent-workflow.md` (all Wave 1/2 additions included: `pty26-*` scratch
prefixes, landed-AND-compiled mutation proofs, want/got batteries, clone-at-SHA, no verdicts
through pipes, freeze-under-review when the gate opens). "Does anything conclude from an
absence?" applies doubly to a comparison harness: an arm that silently captured nothing produces
a beautiful zero-regression result — every per-fixture row needs a liveness control (bytes > 0
AND the command's marker present in both arms before any comparison is scored).

## 5. Report

Status; SHAs; what the frozen corpus turned out to be and its checksum verification; the capture
protocol (host, flags, stability findings, what is stripped and why); per-class median table both
arms; the three criteria with numbers; VERDICT: CLEAR or BLOCKED with mechanism; bite rows for
the harness's own guards; product-diff audit; concluding-from-absence answer. If the corpus
cannot be located or its meaning is ambiguous, STOP AND REPORT — do not guess which corpus the
roadmap meant.
