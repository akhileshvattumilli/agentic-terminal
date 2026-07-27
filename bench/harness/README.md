# Task 1.9b — paired shaped-vs-raw benchmark harness

Drives the task 1.9a benchmark tasks through real, non-interactive Claude Code runs under the
**exact hook + MCP registration `mfd init` must emit for production**, and reports the five numbers
the §12 phase gate turns on.

**Built and smoke-validated. NOT run at scale.** See "What has actually been run" below — the
distinction is load-bearing and nothing in this directory reports a number that was not measured.

---

## Files

| file | what it is |
|---|---|
| `registration.mjs` | Builds the production hook settings + MCP config, and **asserts the shape**. The three ways to get this wrong on CC 2.1.220 all fail *silently*, so the assertions are the only place they can be caught. Also models CC's allowlist matcher for a pre-flight warning. |
| `classify.mjs` | Command → corpus class, for per-class reporting. Narrow deliberate mirror of the Rust `profile_of`; see the header for why and how the divergence is bounded. |
| `tokens.mjs` | Token counting, with the backend labelled on every number. No backend → **bytes only**, never an estimate. |
| `transcript.mjs` | Reads the session transcript JSONL (the only admissible record of what the model was handed) and the trial's isolated buffer store. |
| `run.mjs` | The sweep driver. Collects; computes nothing. |
| `report.mjs` | The analysis. Computes everything; invokes nothing costly. |
| `selftest.mjs` | Seeded-failure tests. **No model invocations, no quota.** |

Collection and analysis are separate programs on purpose: the expensive half runs once, and the
cheap half can be re-run when the token backend changes or a number is disputed — without spending
quota to re-answer.

---

## Running it

```bash
cargo build --release -p mfd -p mfd-mcp     # both binaries are required
cd bench/harness
npm install                                  # optional: enables token (not just byte) figures

node selftest.mjs                            # free. Run this first; it needs no model.
node run.mjs --dry-run                       # free. Prints the plan, the invocation count, and
                                             # the allowlist pre-flight warnings.

# smallest thing that proves the pipe works end to end — ONE invocation:
node run.mjs --tasks task3-compile-error --conditions shaped --trials 1 --out ./results/smoke

# the full sweep — 60 real `claude -p` runs. Read the cost section first.
node run.mjs

MFD_SHAPING_NOTE="…" node report.mjs ./results/run-<stamp>
```

`MFD_SHAPING_NOTE` is mandatory in practice: it records whether the binaries under test carry task
1.6's composed pipeline or the P0 backstop. Unset, the report says so loudly rather than letting a
backstop measurement be read as a pipeline result.

---

## Cost of a full sweep — read before running

**60 real `claude -p` invocations**: 6 tasks × 2 conditions × 5 trials.

Measured, from the one smoke trial actually run (`task3-compile-error`, the *cheapest* task —
a 3-line crate with a single-line compile error):

| measured on the cheapest task | value |
|---|---|
| `claude -p` wall clock | 32.4 s |
| verification wall clock | 0.25 s |
| CC-reported cost | $0.428 |
| turns | 7 |

Extrapolating that single point across the sweep, **and labelling it as an extrapolation from
n=1 on the cheapest task, not a measurement**: 60 × $0.43 ≈ **$26 is a floor, not an estimate.**
The other five tasks run test suites, a Docker build, or git archaeology, and will take longer
turns and carry larger transcripts. A realistic band is **1.5–4 hours of wall clock**; the dollar
figure could plausibly be several times the floor. The honest summary for a go/no-go: *the owner
should expect a multi-hour run costing tens of dollars, and nobody has measured the real number.*

`--trials 1` cuts it to 12 invocations for a shape-of-the-answer pass.

---

## What has actually been run

| | status |
|---|---|
| `selftest.mjs` — 30 checks | **RUN, 30/30 pass** (28 pure-logic + 2 real-oracle) |
| `run.mjs --dry-run` | **RUN** — 60 invocations planned, 2 allowlist pre-flight warnings raised |
| One smoke trial (task3, shaped, N=1) | **RUN** — PASS, hook fired twice, 2 envelopes committed, transcript parsed, 0 malformed lines |
| `report.mjs` over that smoke run | **RUN** — all five sections rendered; gate correctly reported `UNEVALUATED` rather than a fake PASS |
| The full N=5 sweep | **NOT RUN.** Deliberate: it spends real owner quota, and task 1.6 has not landed, so it would measure the P0 backstop and not the pipeline. |

The gate reporting `UNEVALUATED` on a one-arm run is not a limitation; it is the designed behavior.
A gate that passes because half of it was never run is worse than no gate.

---

## The five numbers, and why each is shaped that way

**1. Gate — shaped pass-rate ≥ raw pass-rate.** Oracle is the 1.9a verification script's exit code
and nothing else. No LLM judge, not as a tiebreak, not as a supplement. `selftest.mjs` case F
proves the oracle discriminates by fixing a task by hand and showing verify flip from non-zero to
zero — without that, every PASS in a sweep could be vacuous.

**2. Per-class median token reduction — never blended.** A single cross-class average is forbidden:
task 0.6 found 3 of 5 canonical commands have almost nothing to remove in pipe mode, so a blended
figure is dominated by which classes happened to appear. `selftest.mjs` case E guards the
prohibition against a future edit.

This one is measured *within* the shaped arm, not across arms. The two arms take different
trajectories, so command N of a shaped run and command N of a raw run are different commands and
cannot be paired. Within the shaped arm the pairing is exact: `meta.json` records `bytes_raw` and
`bytes_shaped` for the same `tool_use_id`, and `raw.out` holds the pre-shaping bytes.

**3. NET token effect including MCP recovery.** Every Bash tool_result the model received, plus
every recovery request *and* response. A shaped run that triggers three `fetch_full` calls may be a
net loss; this table finds out rather than assuming. `selftest.mjs` case D seeds exactly that and
requires the words "NET LOSS".

**4. Latency.** Carried from task 1.0-oh (170.5 ms mean per matched Bash command), not re-measured,
with a drift check that fails loudly if the cited figure no longer appears in its source file. The
go/no-go decision must see this next to the token win.

**5. Error retention + the detector figure.** Carried from `bench/injected-errors/harness.mjs`,
which this harness consumes and never modifies. The detector number is **relabelled honestly**: it
is fixture-level *specificity* over a 4-fixture denominator, not precision, and recall is
unmeasured. The report says so inline, and the self-test fails if a future edit launders it.

---

## Conditions: how the raw control is produced

Both arms run the **identical** registration. `raw` adds `MANIFOLD_DISABLE=1` — the shipped
kill-switch. `mfd hook post` becomes a no-op and `mfd-mcp` degrades to empty results with an
explicit "Manifold is disabled" message. There is no second binary and no separate code path.

Two consequences worth stating:

- Anything the arms differ by is Manifold's *effect*, not a difference in how they were built.
- The MCP tool **definitions** are present in both arms, so their prompt cost cancels exactly in
  the comparison instead of contaminating it.

---

## Global state this harness touches

Stated exactly, because "isolated" is a claim that deserves an itemized list.

**Isolated (nothing of the owner's is read or written):**

- `MANIFOLD_HOME` is redirected to a per-trial scratch directory. The owner's `~/.manifold` is
  never read or written, by the hook or by the MCP server.
- Hook registration is a `.claude/settings.json` inside the throwaway task workdir.
  `~/.claude/settings.json` is never touched.
- MCP registration is a per-trial `--mcp-config` file. **`~/.claude.json` is never written and
  `claude mcp add` is never invoked.** (Production `mfd init` registers user-scope; the harness
  passes the same server spec — same binary, same args, same env — through a flag instead. What
  the model sees is identical; only the file it was read from differs.)
- `--setting-sources project` keeps the owner's user-scope settings, and any hooks in them, out of
  the measurement.
- Task workdirs are clones into the OS temp dir, deleted after each trial unless `--keep`.
- Task 1.8's installer is **never** invoked. This is a standing roadmap caveat, not a preference.

**NOT isolated, disclosed rather than suppressed:**

- Every `claude -p` run writes a session transcript under `~/.claude/projects/<slug>/<uuid>.jsonl`
  and a project entry for the scratch cwd. That is unavoidable without `CLAUDE_CONFIG_DIR`, which
  would also relocate credentials, and the transcript is the harness's oracle.
- A run consumes the owner's real Claude usage quota. That is the point of the cost section above.
- `npm install` here creates `node_modules/` (gitignored).

---

## Open findings for the §12 gate

Things this harness discovered about **the product**, not about itself. Recorded here because they
are decisions for the owner; none is resolved inside the benchmark.

### Finding 1 — the shipped `if` allowlist structurally cannot see zero-exit wrapper scripts

**OPEN DECISION. Deliberately not resolved here.**

Task 1.4e's detector exists for one named risk class, as re-scoped after probe P7:

> error content inside **SUCCESSFUL** output — a failing test inside a zero-exit wrapper, warnings
> in a build that succeeded

The scoping is that narrow for a good reason: `updatedToolOutput` is ignored on
`PostToolUseFailure`, so Manifold structurally cannot drop a line from a *failing* command.
**Truncation only ever touches zero-exit output.** The zero-exit case is the detector's whole
reason to exist.

But the shipped predicate is `{Bash(cargo *), Bash(git *), Bash(docker *), Bash(npm *)}`, and CC
matches the **top-level command string** — not the children a script spawns. So the canonical
zero-exit wrappers, the ones that hide a failing test behind a passing exit code, are exactly what
the hook never fires for:

| wrapper | allowlisted? |
|---|---|
| `node run-checks.mjs` | no |
| `./ci.sh`, `./scripts/test.sh` | no |
| `make`, `make test`, `make check` | no |
| `pytest`, `tox`, `nox` | no |
| `just test`, `task test` | no |
| `./gradlew test`, `mvn verify` | no |

**The class the detector was built for is largely the class the predicate filters out.**

*Why the 4/4 coverage gate did not catch it.* The gate was real and measured — 4/4 against the
frozen corpus, clearing the ≥80% bar. But the corpus's population is **noisy commands**
(`cargo build --verbose`, `git log --stat -n 30`, `cargo clippy --all-targets`, `docker build …`).
That is a different population from **commands that hide errors behind a zero exit**. A predicate
can score 100% on the first and near-0% on the second. The gate is not wrong; it answered a
different question than the detector's risk class asks.

*What is left inside the allowlist* — real, but narrower than the stated class: `cargo build`
warnings in a succeeding build (largest by volume), `npm test` exiting 0 while reporting failures,
`npm install` peer-dep/deprecation warnings, `docker build` layer warnings. `git log`/`git diff`
have no error content by nature.

*The decision, which belongs to the owner and 1.8:*

1. **Widen the allowlist.** Costs ~170 ms per command (`bench/overhead/postonly-baseline.md`) across
   a much larger share of traffic, and needs the coverage gate re-measured against a population of
   *error-hiding* commands rather than noisy ones. Note the tail is long and unbounded — every
   project invents its own wrapper name — so an allowlist may be the wrong *shape* of solution no
   matter how wide it is drawn.
2. **Accept the narrower scope** and re-state §12 criterion 3 to name what the product actually
   guards: error content in the zero-exit output *of the four allowlisted tools*.

A third possibility worth naming rather than assuming away: the `if` predicate may be the wrong
mechanism here, and an early exit inside `mfd hook post` may be a better way to buy back the latency
than filtering at registration time. That trade was struck when the predicate's saving looked free;
it looks less free now that its cost is a whole risk class.

### Finding 2 — success-only `PostToolUse` made both recovery tasks unmeasurable, independently of the allowlist

**FIXED in the fixtures (2026-07-27, authorized). Recorded because the reasoning generalizes.**

`run-checks.mjs` exits 1 on the buggy state — correctly, it is the oracle. But the prompts also told
the *agent* to run it, and `PostToolUse` is success-only, so the agent's command fired
`PostToolUseFailure`: no `tool_response`, a meta-only store record (`meta.json`, no `raw.out`),
`updatedToolOutput` ignored. **No shaping, no replacement, no recovery.**

This is independent of the allowlist defect, and each would have survived a fix to the other:
widening the allowlist would not help a command that still exits non-zero, and making it exit zero
would not help a command that still does not match.

**The generalizable point:** any future benchmark task, dogfood measurement, or demo that wants to
observe shaping must use a command that **exits zero**. "Run the failing thing and watch Manifold
shape it" is not a reachable scenario on this platform. `selftest.mjs` §B2 guards the allowlist half;
the exit-code half cannot be checked without running the command, so it lives in each task's
`why-this-command-and-not-a-wrapper` manifest field.

### Finding 3 — the forward-slash rule in the contract was stated too broadly

**FIXED in `docs/l2-payload-contract.md` (2026-07-27, authorized).** A **quoted** backslash hook path
fires on 2.1.220; an **unquoted** one does not. `hooks/settings-example.json` emits unquoted, so the
rule `mfd init` depends on holds — but the previous blanket wording would mislead anyone who quotes
the path. Found by the 1.10 job on its first live run, which is exactly what that job is for. Detail
in `bench/verify-cc-versions/README.md`.

---

## Known limitations, stated plainly

- **Pending task 1.6.** `shape::shape` is still the P0 content-blind head/tail backstop. A shaped
  run today measures the backstop. The harness does not work around this and does not pretend
  otherwise; `MFD_SHAPING_NOTE` exists to keep the distinction attached to the numbers.
- **The two MCP-recovery tasks were unmeasurable and have been re-aimed** (2026-07-27, authorized).
  See Finding 2 above. `task1` now drives `cargo test --workspace --no-fail-fast --verbose 2>&1 | cat`
  and `task2` drives `npm test` — both allowlisted, both zero-exit, both still eliding the failure
  detail (verified by grepping real shaped output, not by line arithmetic). The pre-flight check now
  reads each task's declared `agent-command` rather than its `verify-command`, since the re-aim made
  those deliberately different; `selftest.mjs` §B2 fails if any task's agent command stops matching
  the allowlist.
- **Token backend.** Without `ANTHROPIC_API_KEY` the count comes from the pinned local tokenizer
  and is labelled PROVISIONAL. Without either, only byte figures are reported.
- **Class attribution is a mirror, not the authority.** See `classify.mjs`'s header. An
  `mfd classify` subcommand or a `profile` field in the envelope would delete that file.
