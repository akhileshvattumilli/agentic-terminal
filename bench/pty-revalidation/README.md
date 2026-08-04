# Task 2.6 — PTY re-validation of the Phase 1 shaping pipeline

`crates/shape` is the thing under test and is **UNMODIFIED**. Nothing in this directory edits a
stage, and nothing outside this directory (plus `daemon/spikes/pty-revalidation.md`) is written by
this task.

---

## Checkpoint 1 — what "the FULL frozen checksummed corpus (1.1)" is

**Conclusion: `bench/corpus/` — `manifest.json` plus `fixtures/<class>/`, six fixtures, one per
class.** Reported before anything was built on it, as the brief requires.

Why this and not one of the four other things under `bench/` that could plausibly be called a
corpus:

| candidate | is it "the frozen checksummed corpus (1.1)"? |
|---|---|
| `bench/corpus/` | **YES.** Roadmap task 1.1 names `bench/corpus/manifest.json` by path, and names the six classes this manifest carries. It is the only corpus with per-file `sha256`, a mandatory `capture-mode` field, and a CI-style checksum asserter (`check-checksums.mjs`) — "frozen checksummed" is a description of this directory specifically. |
| `bench/canonical/` | No. Task **0.6**, five commands, a different (overlapping) command set, no class taxonomy. Predates 1.1 and is not what the roadmap's "(1.1)" points at. |
| `bench/injected-errors/` | No — but it is **required by criterion 2**. Task 1.2's retention fixtures + `markers.json`. Not checksummed and not class-partitioned; it is the *retention* corpus, which is a different acceptance clause of the same task. |
| `bench/benign/` | No — but it is **required by criterion 3**. Task 1.2's false-positive fixtures. |
| `bench/tasks/` | No. Task 1.9a benchmark *tasks* (`{repo@commit, prompt, verification script}`), explicitly "NOT output samples". |

The three locked criteria do not all live in `bench/corpus/`, and that is not ambiguity about which
corpus was meant — the criteria name three different measurements:

- **criterion 1** (a class's median drops >10pp) is per-**class**, and `bench/corpus/` is the only
  class-partitioned corpus → measured there;
- **criterion 2** (any retention fixture fails that passed on the pipe path) says *retention
  fixture*, which is `bench/injected-errors/` + `markers.json` → measured there;
- **criterion 3** (precision, honestly relabelled fixture-level specificity) is scored over
  `bench/benign/` by the same 1.2 harness → measured there.

So the PTY arm re-captures **all 18 fixtures across all three directories**. Restricting to
`bench/corpus/` would leave criteria 2 and 3 unmeasurable.

---

## Checkpoint 2 — checksum verification: the corpus has NOT drifted, and the asserter is RED anyway

`node bench/corpus/check-checksums.mjs` exits **1** with **23 sha256 mismatches**.

**The content has not drifted.** All 23 mismatching files hash to exactly their manifest `sha256`
after LF-normalisation; 4 files (those containing no LF at all) match as-is. **0 files fail on
content, in either form.**

```
{ asis: 4, lf_normalized_match: 23, neither: 0 }
```

Mechanism: this repo is `core.autocrlf=true` with **no `.gitattributes`**. The manifest was frozen
against the LF bytes as captured; git stores them LF-normalised and **writes CRLF on checkout**, so
every checked-out text fixture differs from its recorded hash by EOL alone. This reproduces
identically in the integration worktree `~/agentic-terminal-p1` (also exit 1, same 23) — it is
**pre-existing and machine-wide, not introduced by this leg and not a property of this worktree**.

Two consequences, both load-bearing:

1. **The 1.1 checksum gate is currently RED and has been.** `check-checksums.mjs` cannot pass on any
   Windows checkout of this repo. That is a finding about the *guard*, not about the corpus, and it
   is reported rather than fixed: `bench/corpus/**` is read-only to this task.
2. **The pipe arm is the checked-out CRLF bytes**, because those are the bytes P1 actually measured:
   `bench/injected-errors/harness.mjs` reads the working tree, and every Phase 1 number was produced
   on this machine from these files. Using LF bytes as the pipe arm would compare the PTY arm
   against a baseline the project never measured. **CRLF is therefore constant across both arms and
   cannot be the source of any difference reported here.**

Integrity is verified for this run by the EOL-agnostic form of the manifest's own check
(`verify-corpus.mjs`), which is a strictly stronger statement than "the asserter passed" would have
been: it says every byte matches after the one transformation git is known to apply, and names that
transformation.

---

## The harness

| file | what it is |
|---|---|
| `verify-corpus.mjs` | Corpus integrity gate. Separates "a fixture was edited" from "git applied CRLF on checkout", which the project's own asserter fires identically for. |
| `pty-capture/` | **Detached** Cargo crate (empty `[workspace]` stanza — never a workspace member, so `cargo test --workspace` stays 442/0/4). `pty26-emit` replays one fixture's bytes verbatim between two markers; `pty26-capture` runs one fixture through a real ConPTY via the merged 2.4 machinery and reports its own liveness. |
| `capture.mjs` | Drives all 18 fixtures × 2 viewport arms × 3 runs, strips session framing, and commits the regions plus `captures.json`. |
| `score.mjs` | Runs the REAL pipeline binary over both arms and evaluates the three locked criteria. Exit 0 CLEAR / 1 BLOCKED / 2 VOID. |
| `pin.mjs` | Runs the project's own `bench/injected-errors/harness.mjs`, unmodified, in two clones, and asserts `score.mjs` reproduces its pipe-arm verdicts marker for marker. |
| `bite.mjs` | Want/got battery over this harness's own guards. 13 rows. |
| `results/` | Committed data: `captures.json`, the per-fixture raw and stripped captures, `verdict-narrow.json`, `verdict-wide.json`. |

**The verdict, the numbers, the mechanisms and the limits live in
`daemon/spikes/pty-revalidation.md`.** Short form: **CLEAR** on both arms — worst per-class delta
−1.0pp against a −10pp bar, 0 retention regressions over 13 markers, specificity 5/5 on both arms —
with three named limits, the sharpest being that three of six classes produced no shaping in either
arm and are therefore **unmeasured rather than cleared**.

Run order is in that document's §7.
