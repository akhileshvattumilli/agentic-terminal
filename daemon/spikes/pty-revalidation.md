# Task 2.6 — PTY re-validation of the Phase 1 shaping pipeline

**VERDICT: CLEAR**, on both viewport arms, with three named limits stated below rather than buried.
`crates/shape` is UNMODIFIED; the product diff for this leg outside `bench/pty-revalidation/**` is
empty.

| | |
|---|---|
| Measured | 2026-08-04, Windows 11 Pro 10.0.26200 |
| ConPTY host | **`os-kernel32`**, `C:\WINDOWS\System32\KERNEL32.DLL`, pinned per spawner via `PtySpawner::new(ConPtyHost::System)` |
| Flags | `inherit_cursor = false`, `answer_dsr = true` (2.4 defaults, printed by the capture driver per fixture, not asserted from a comment) |
| Arms | **narrow 30x120** (the verdict is read from this one) and **wide 30x2200** (mechanism decomposition) |
| Pipeline binary | `target/release/mfd` — `mfd shape`, `mfd detect`, `mfd hook post`. No scoring logic re-derived from `crates/shape` |
| Units | **bytes**, labelled. No token backend is installed, and this repo's rule is bytes-only over an estimate |
| Runs per fixture per arm | 3, all byte-identical (see stability) |
| Workspace suite at this tip | **442 / 0 / 4**, unchanged |

---

## 1. What was compared

**Pipe arm** = the frozen corpus bytes, read exactly as `bench/injected-errors/harness.mjs` reads
them (`raw.stdout.txt + raw.stderr.txt`). Not re-captured — that is what "frozen" buys.

**PTY arm** = **the same bytes replayed through a real ConPTY** by a bare child (`pty26-emit`) that
writes them to its stdout verbatim, captured off the pseudoconsole master through the merged 2.4
machinery. This task is fully offline: `npm install`, `docker build` and `cargo test` are **not**
re-run. The producing program is held constant and the ConPTY transformation is the single variable.

Deliberately not a shell: `cmd.exe /c type` would add a prompt, a banner, its own EOL handling and a
codepage translation, and all four would be attributed to "the PTY".

**The honest limit of this design**, stated first because it bounds every number below: replaying a
pipe capture cannot reproduce a program's own `isatty`-gated behaviour. Real `npm install` under a
PTY draws a progress bar it never draws into a pipe. This arm measures *ConPTY's transformation of a
known byte stream*, which is what criterion-level regression turns on; it does not measure
*different bytes a program would have produced had it seen a TTY*. That second question is what
`bench/pty-escapes/` (task 1.4-pre) exists for and it is **not** re-answered here.

### All 18 fixtures, not six

The three criteria are three measurements over three directories, and only the first is per-class:

- criterion 1 → `bench/corpus/` (6 classes, the only class-partitioned corpus);
- criterion 2 → `bench/injected-errors/` + `markers.json` (7 fixtures);
- criterion 3 → `bench/benign/` (5 fixtures).

Restricting to `bench/corpus/` would leave criteria 2 and 3 unmeasurable.

---

## 2. Corpus integrity — not drifted, but its asserter is RED

`node bench/corpus/check-checksums.mjs` **exits 1 with 23 sha256 mismatches**, and did so before
this leg existed (identical failure in `~/agentic-terminal-p1`).

**Content has not drifted.** All 23 hash to their manifest `sha256` after CRLF→LF; the other 4 (no
LF to convert) match as-is. **Zero files fail on content.** Cause: `core.autocrlf=true`, no
`.gitattributes` — the manifest was frozen against LF bytes, git writes CRLF on checkout.

Two consequences:

1. **The 1.1 checksum gate cannot pass on any Windows checkout of this repo.** A finding about the
   guard, reported rather than fixed — `bench/corpus/**` is read-only to this task.
2. **The pipe arm is the checked-out CRLF bytes**, because those are the bytes P1 measured. CRLF is
   therefore constant across both arms and cannot source any difference reported here.

`verify-corpus.mjs` is this leg's gate: it separates "a fixture was edited" from "git did what git
does", which the original asserter fires identically for. EOL-ONLY is not a relaxation — the
normalised bytes must hash exactly AND the working/normalised delta must be purely CR-before-LF by
count. **27 checked / 4 as-is / 23 EOL-only / 0 drifted / PASS.**

---

## 3. Capture protocol

### Stability — 3 runs per fixture per arm, 108 captures, zero instability

Every fixture's stripped region was **byte-identical across all three runs**, in both arms. The
determinism the brief warned about did not have to be handled: with `inherit_cursor=false` there is
no startup cursor-position handshake, the DSR responder answered nothing (`dsr_answered=0` on every
capture — no program inside the session asked), and a bare emitter draws no prompt. `dropped_bytes`
was 0 on all 108; the tap never overflowed.

### What is stripped, and why it cannot hide a shaping-relevant difference

A ConPTY session emits bytes belonging to the *session*, not the command. Measured on every capture
without exception:

```
prologue : ESC[?9001h ESC[?1004h ESC[?25l ESC[2J ESC[m ESC[H
epilogue : ESC]0;<the child's exe path>BEL  ESC[?25h
```

In production those occur **once per session**, at spawn and exit — never inside the output of the
Nth command, which is what the pipeline is handed. Leaving them in would charge a fixed ~60-byte
session cost to every command, unequally (a larger share of a small fixture), biasing the PTY arm
*worse* than the product will be.

Four properties make the strip safe:

1. It is anchored on markers **the child wrote**, so only bytes outside the child's own output region
   can be removed. Nothing the fixture contains can be inside the stripped span.
2. The prologue span is asserted against a **literal allowlist**. Any other byte before the begin
   marker **rejects the capture** rather than being stripped quietly. Without that, "strip the
   preamble" is a licence to delete evidence.
3. The epilogue is likewise checked to be only OSC-title plus show-cursor.
4. **Everything between the markers is kept byte for byte** — every CUP, every inserted wrap CRLF,
   every collapsed blank line. The strip removes session framing; it normalises nothing.

Exactly **one CRLF is removed at the front** (the one the emitter wrote after the begin marker) and
**nothing at the back**. Getting that right took two wrong versions, both recorded at `emit.rs`
because each looked correct:

- *conditional trailing separator* — every fixture ends in CRLF, so no separator was written and the
  CRLF the strip removed was **the payload's own final terminator**. Every capture came back two
  bytes short with its last line unterminated, in the arm under test only, in the dimension (line
  splitting) the comparison turns on. **Found by the bite battery, not by reading the code.**
- *unconditional trailing separator* — payload CRLF plus separator CRLF is a blank line, and ConPTY
  renders a blank line as a `ESC[N;NH` jump rather than as bytes, so no region ended in CRLF and
  every strip failed loudly.

The fix is to write no trailing separator and **refuse any payload not ending in a newline**, so the
end marker cannot fuse onto a real line.

**The instrument's strongest control:** `git-fail` and `git-log-clean` — the two fixtures with no
blank lines and no line wider than the viewport — come back through ConPTY **byte-identical to the
pipe arm** (105/105 and 943/943), in both arms. An instrument that mangled or truncated could not
produce that.

### What ConPTY actually does to the byte stream

| transformation | evidence |
|---|---|
| **Blank lines are deleted and replaced by absolute cursor moves.** A run of blank lines becomes one `ESC[N;NH`, so the blank line is not in the byte stream at all | `compiler-build-verbose`: 148 `ESC[N;NH` in the PTY bytes, 0 escapes in the pipe bytes |
| **Lines wider than the viewport are hard-wrapped**, an extra CRLF plus a CUP inserted at the wrap | `cargo-build-clean` (max line 2,115 cols): 60 lines → 290 at 120 cols, 59 at 2,200 cols |
| **SGR is re-rendered, not passed through** | `jest-test-long`: 360 `ESC[Nm` become 180 `ESC[Nm` + 147 `ESC[m` + 21 `ESC[K`; net **smaller**, 7,578 → 7,177 B |
| **Runs of spaces may become `ESC[NC`** | 6 in `jest-test-long`; only 1 in 23,376 B of `compiler-build-verbose`, whose 3- and 5-space indents survived intact |
| `ESC[?9001h` (win32-input-mode) and `ESC[?1004h` (focus events) are enabled at session start | prologue, every capture |

Net size effect is **not** uniformly inflationary: +9.0% (`compiler-build-verbose`, wrap-dominated),
−5.3% (`jest-test-long`, SGR-dominated), −0.4% (`vcs-log`, blank-collapse-dominated), 0.0%
(`git-fail`).

---

## 4. The three criteria, with numbers

### Criterion 1 — a class's median drops >10 percentage points

The roadmap defines the per-class median as **reduction** (task 1.9b, "per-class median token
reduction … never blended"); the brief's wording says **retention**. Those are different quantities,
so both are computed and the criterion is evaluated against both. Units are bytes. One fixture per
class, so a class's median is its single value — a property of the frozen corpus, not a shortcut.

**Narrow arm (30x120) — `mfd shape`, Generic profile:**

| class | reduction pipe | reduction pty | Δ pp | retention pipe | retention pty | Δ pp | evidence |
|---|---|---|---|---|---|---|---|
| package-manager-install | 0.0% | 0.0% | 0.0 | 100.0% | 100.0% | 0.0 | **NO EVIDENCE** |
| compiler-build-verbose | 92.9% | 91.9% | **−1.0** | 7.1% | 8.1% | +1.0 | yes |
| test-runner-failure | 0.0% | 0.0% | 0.0 | 100.0% | 100.0% | 0.0 | **NO EVIDENCE** |
| vcs-log | 89.5% | 89.4% | −0.1 | 10.5% | 10.6% | +0.1 | yes |
| generic-noisy-other | 0.0% | 0.0% | 0.0 | 100.0% | 100.0% | 0.0 | **NO EVIDENCE** |
| container-build | 0.0% | 0.0% | 0.0 | 100.0% | 100.0% | 0.0 | **NO EVIDENCE** |

**NO EVIDENCE is not a pass, and this is the most dangerous row in the leg.** Four classes are under
both Generic thresholds (200 lines / 16,384 B), so `mfd shape` returned them **unchanged in both
arms**. Their 0.0pp delta is the pipeline doing nothing, twice. They are excluded from the criterion
rather than counted toward it.

**Shipping path (`mfd hook post`, real profile from the real command)** recovers one of them, because
a class under Generic's thresholds can be well over its own:

| class | pipe | pty | Δ pp |
|---|---|---|---|
| compiler-build-verbose | 92.3% shaped | 91.3% shaped | **−1.0** |
| vcs-log | 89.4% shaped | 89.2% shaped | −0.2 |
| container-build | 72.4% shaped | 73.0% shaped | **+0.6** |
| package-manager-install | passthrough (549 B) | passthrough (553 B) | no evidence |
| generic-noisy-other | passthrough | passthrough | no evidence |
| test-runner-failure | ineligible (exit 101 → `PostToolUseFailure`) | ineligible | no evidence, structurally |

**Union: 3 of 6 classes bear evidence. Worst delta anywhere: −1.0pp, against a −10pp bar.**
`package-manager-install`, `generic-noisy-other` and `test-runner-failure` are **unmeasured** by this
criterion on either path — see limit L1.

**Wide arm (30x2200)** — worst delta **−0.1pp**; `compiler-build-verbose` recovers to +0.1pp. So the
narrow arm's −1.0pp is **attributable to the viewport hard-wrap**, not to anything else ConPTY does.
That is the whole purpose of the second arm, and it says the only measurable PTY cost to per-class
reduction is line wrapping, worth 1 percentage point on the worst class.

**Criterion 1: PASS** (both arms, both readings).

### Criterion 2 — any retention fixture that passed on the pipe path now fails

**No.** 13 markers scored across 6 marker-carrying fixtures; **0 regressions** in either arm.

Scored independently by `score.mjs` and **pinned against the project's own authority** — the
unmodified `bench/injected-errors/harness.mjs`, run in two `git clone` scratches (pipe = pristine,
pty = fixtures swapped for their captures). **10/10 marker verdicts agree on the pipe arm.**

| | pipe arm | PTY arm (narrow) |
|---|---|---|
| `retention:` over markers genuinely at risk | **6/10 (60.0%)** | **8/10 (80.0%)** |
| markers dropped | 4 | 2 |
| bare exit | 1 (RED) | 1 (RED) |

**The pipe arm was already RED, and that is the documented Phase 1 standing invariant, not a
discovery**: gap 20, §12 criterion 3 FAIL, `retention: 6/10` recorded in `docs/p1-gate.md`,
`docs/p1-open-decisions.md` and `docs/RESUME-2026-08-03.md` ("RED at exit 1 — CORRECT while gap 20
stands, not a defect"). The four dropped markers are `cargo-test-workspace-long` × 3 and
`cargo-test-workspace-single-mid` × 1, whose mechanism (`truncate.rs:197` abandoning earlier regions
after `keep_region_tail` funds an 810 B rustdoc line) is already established.

So the criterion's baseline is 6 at-risk markers passing on pipe, and **all 6 still pass on PTY**.
The PTY arm additionally *recovers* 2 of gap 20's 4 casualties (both `mid` markers). That is not a
pipeline improvement — it is the wrap shifting truncation boundaries; the wide arm, where nothing
wraps, reproduces the pipe arm's 4 drops exactly.

**Criterion 2: PASS.**

### Criterion 3 — precision (fixture-level specificity) below 95%

| | pipe arm | PTY arm (narrow) |
|---|---|---|
| fixture-level specificity | **5/5 = 100.0%** | **5/5 = 100.0%** |
| line-level false positives | 0 / 407 | 0 / 650 |

The PTY arm gives the detector **60% more lines** to be wrong about (wrapping splits long lines) and
it flagged none of them. Note the metric quantises in 20-point steps over 5 fixtures, so "≥95%"
means 5/5 and nothing else.

**Criterion 3: PASS.**

---

## 5. VERDICT: CLEAR

No criterion regressed, on either arm. Wave 3 (2.7 ∥ 2.9 ∥ 2.11) is not blocked by 2.6.

The result is not "PTY looks like pipe" — ConPTY changes the byte stream substantially, as §3
documents. It is that **the 1.4/1.6 pipeline absorbs those changes**: the escape-handling stages eat
the SGR re-rendering and the CUP jumps, the detector does not false-positive on wrapped lines, and
the truncation budget lands within a percentage point of where it landed on pipe bytes.

### Three limits on that verdict

**L1 — three of six classes are unmeasured, not cleared.** `package-manager-install` (549 B — nothing
any pipeline could reduce), `generic-noisy-other` (under Generic and under its own profile's
thresholds) and `test-runner-failure` (exit 101, so `PostToolUseFailure` means no shaping can ever
occur) produced no shaping in either arm. Nothing here says their per-class median survives PTY,
because no per-class median exists to survive. Only a corpus with over-threshold fixtures in those
classes could answer it.

**L2 — the replay cannot see TTY-gated output.** §1. A program that behaves differently under a TTY
is out of scope for this arm by construction.

**L3 — n=1 per class.** The frozen corpus has one fixture per class, so every "median" is a single
observation.

### The mechanism by which a future regression would arrive — measured, not hypothesised

**ConPTY moves payloads across eligibility thresholds, in both directions**, and that is the sharp
edge Wave 3 should know about:

- **Downward (the dangerous direction).** Blank-line collapse *removes lines*. `container-build` went
  **139 → 129 lines** against its profile's **120-line** threshold — **9 lines of margin**. Had it
  crossed, its shipping-path reduction would have gone 72.4% → 0.0%, a **−72pp** regression, from
  nothing but ConPTY deleting blank lines. Today it does not cross. Nothing guarantees the next
  fixture, or a slightly taller viewport, will not.
- **Upward, observed live.** `probe-reserve-band` grew 1,985 → 2,107 B and crossed the **2,048 B**
  body budget, changing its adjudication from `nothing-to-cut` to `scored`. The project's own
  expected-adjudication pin caught it and printed
  `FIXTURE ADJUDICATION: FAIL … expected nothing-to-cut, landed scored`. Harmless here (that fixture
  carries no markers, and crossing *into* shaping is the safe direction) but it is the same mechanism
  firing, in the same run, on real bytes.

A one-line summary for whoever tunes thresholds next: **PTY payloads have different line counts and
different byte counts from the pipe payloads the thresholds were derived against, and the line count
usually goes DOWN while the byte count usually goes UP.**

---

## 6. Instrument integrity

**Bite battery — 13/13 rows behaved as declared** (`node bench/pty-revalidation/bite.mjs`). Every row
declares its expected verdict before running and proves its mutation landed; a row producing CLEAR
where BITE was wanted fails.

| row | want | got |
|---|---|---|
| control (unmutated) | CLEAR | CLEAR |
| empty PTY arm | VOID | VOID |
| probe absent from PTY arm | VOID | VOID |
| region edited, recorded hash not updated | VOID | VOID |
| `dropped_bytes` non-zero | VOID | VOID |
| end marker never seen | VOID | VOID |
| unstable across the 3 runs | VOID | VOID |
| host not the OS implementation | VOID | VOID |
| `inherit_cursor` on | VOID | VOID |
| a marker that passes on pipe removed from PTY | BLOCKED | BLOCKED |
| an evidence class's PTY reduction collapsed | BLOCKED | BLOCKED |
| a benign PTY fixture gains an error-shaped line | BLOCKED | BLOCKED |
| every class made passthrough (NO EVIDENCE) | BLOCKED | BLOCKED |

**The battery found two real defects in this leg's own instruments**, which is the argument for
having written it:

1. **`score.mjs` mishandled an absolute `--out`** (`path.join(HERE, "C:\…")`), threw ENOENT and exited
   1 — so **every** row read as BLOCKED and four rows "passed" because BLOCKED was what they wanted.
   A crash and a real verdict were indistinguishable at the exit code. Fixed in both places: the path
   bug, and the classifier, which now requires the verdict banner in the output before it will
   interpret any exit code. This is §6's "prove the mutant compiled" one instrument over.
2. **The two-byte terminator truncation** described in §3, surfaced by the criterion-3 row failing for
   a reason that turned out to be the harness, not the guard.

**Liveness, per row, before any number is computed:** report complete; end marker seen; zero dropped
bytes; byte-stable across 3 runs; OS host pinned; `inherit_cursor` off; strip succeeded; committed
region still matches its recorded sha256; **both arms non-empty**; and **a content probe taken from
the fixture present in BOTH arms**. The probe is selected from the pipe text alone — never from what
turned up in the capture, which would pass by construction — and excludes escapes, multi-space runs,
blank lines and lines over 110 columns, each because ConPTY was *measured* rewriting that thing.

**Process hygiene:** console-host census immediately before and after each capture run — **23 before,
23 after**, both runs — and zero stray `pty26-emit` / `pty26-capture` at every check. Every session
was torn down through the registry's bounded path; all 108 reported `AlreadyExited` with
`release_timed_out=false`.

*Positive control, and a caveat that weakens the census.* The census is a live instrument: spawning
a console-owning process and not reaping it moved the count 23 → 25, so a clean reading is not clean
by construction. But the **absolute** count drifts on this machine for reasons unrelated to this leg
— other work in this session spawns consoles, and it was later observed at 30 with nothing of this
leg running. So the census is only meaningful **back-to-back around a run**, which is how both
readings were taken, and it is the weaker of the two hygiene instruments. The stronger one is
per-session and does not depend on a machine-wide count: `AlreadyExited` +
`release_timed_out=false` on all 108 sessions, plus a `pty26-*` process count of zero, which is
scoped to this leg's own binaries and cannot be diluted by someone else's shell.

**"Does anything conclude from an absence?"** Three places it could have, all closed and all proven
closed by a bite row: an empty PTY capture (the headline trap — `empty-pty-arm`), a passthrough-vs-
passthrough class rendering as a 0.0pp pass (`all-classes-passthrough`, plus the NO EVIDENCE column
that makes it visible in the normal table), and a crashed scorer reading as a verdict (found the
hard way, now `classify` demands the banner). The one place it *still* concludes from an absence is
named rather than fixed: L1's three unmeasured classes are reported as unmeasured, and the verdict
does not claim them.

---

## 7. Reproducing

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release -p mfd
cd bench/pty-revalidation/pty-capture && cargo build --release   # detached crate, not a workspace member
cd ../../..
node bench/pty-revalidation/verify-corpus.mjs      # corpus integrity gate
node bench/pty-revalidation/capture.mjs            # 108 captures, ~4 min, both arms, 3 runs each
node bench/pty-revalidation/score.mjs --arm narrow # the verdict
node bench/pty-revalidation/score.mjs --arm wide   # the decomposition
node bench/pty-revalidation/pin.mjs                # agreement with the project's own harness
node bench/pty-revalidation/bite.mjs               # the guards
```

Exit codes: `0` CLEAR, `1` BLOCKED (a criterion failed), `2` VOID (a liveness control failed). Never
read one through a pipe.
