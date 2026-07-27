# Task 1.10 — cross-version CC contract verification

Re-checks the Claude Code behaviors Manifold depends on, against **≥2 locally cached CC binaries**.
Manual trigger: on every CC bump, and monthly. Results are committed per version, with the CC
version recorded in every row.

This job **re-checks; it does not re-discover**. The evidence for every baseline is in
`docs/l2-payload-contract.md` and is not re-derived here.

**Built and partially validated live.** One scenario has been run against one version; the rest is
built, self-tested against real captures, and not yet run. See "What has actually been run".

---

## Why it exists

Almost the entire watch list is **undocumented** behavior that task 1.0 discovered by probing.
Several items are string or numeric contracts the shipping code parses, and *every* one of them
would change behavior **silently** on a CC bump:

| watch-list item | what breaks silently if it changes |
|---|---|
| `persistedOutputPath` / `persistedOutputSize` present | the store's full-fidelity ingest; absence must fall back, not break |
| the 30,000-char inline clamp | everything reasoning about what the hook can see inline |
| the ~30 KB persistence trigger, the 2 KB preview cap | 1.6's effective shaping budget is derived from these |
| stderr still folded into stdout | the single-`raw.out` layout stops representing the payload |
| `PostToolUse` success-only, `PostToolUseFailure` firing | `exit` stops being observable; the envelope's `exit: 0`-by-partition becomes wrong with no field changing |
| the `Exit code N` first-line format | a string contract the envelope parses |
| `updatedToolOutput` ignored on `PostToolUseFailure` | the "Manifold cannot drop a failure line" guarantee ends, and 1.4e's production risk inverts back |
| `if` honored at hook-ENTRY, ignored on the matcher group | the allowlist becomes inert; every Bash command pays the hook cost |
| no multi-rule `if`; array-valued `if` invalidates the whole file | what `mfd init` is allowed to emit |
| `backgroundTaskId`, and the poll tool's name (`TaskOutput`, not `BashOutput`) | the background passthrough guard |
| persisted-file retention | any design that reads CC's own persisted file |
| standing P0: forward-slash paths, true exec form, persistent shell, permissions re-matched post-hook | the last two decide whether L1 could ever be revived |

---

## Design: collection and judgment are separate

`run.mjs` **collects** (costly: one `claude -p` per scenario per version). `checks.mjs` **judges**
(pure functions over captured artifacts — no spawning, no network, no clock).

That split is what makes `selftest.mjs` possible: it replays **real committed 2.1.220 captures**
(`crates/mfd/tests/fixtures/*.json`) through the same checkers, then mutates them one at a time to
describe a platform that changed, and requires the corresponding verdict to flip. A checker that
could only be exercised by spending quota is a checker nobody re-validates.

It also means `--rerender` can re-decide old evidence with improved checkers for free.

### Verdicts

| verdict | meaning |
|---|---|
| `PASS` | matches the CC 2.1.220 baseline |
| `FAIL` | **differs from the baseline** — a behavior CHANGE, which may well be an improvement |
| `INCONCLUSIVE` | the evidence supports neither. A first-class outcome, never softened to PASS |
| `SKIPPED` | a scenario it needs was not run. Still printed, so a shortened run reads as shortened |

`INCONCLUSIVE` carries real weight here. Many checks conclude from a **negative** ("the hook did not
fire"), which is indistinguishable from a broken harness unless a positive control fired in the
same settings file. Where the control cannot live in the same file — the array-valued `if`
invalidates it — the dependency is declared and `checks.mjs` enforces it rather than assuming.
`selftest.mjs` §3 proves this: with the control silenced, four checks go INCONCLUSIVE instead of
reporting a comfortable PASS.

---

## Running it

```bash
node discover-versions.mjs     # free — what is cached on this machine
node selftest.mjs              # free — 62 checks, replays real captures
node run.mjs --dry-run         # free — the plan and the invocation count

node run.mjs                                              # installed + 1 prior (policy F1)
node run.mjs --versions 2.1.220,2.1.218
node run.mjs --scenarios small-misc                       # one scenario, for a spot check
node run.mjs --include-optional                           # adds the L1-revival probe
node run.mjs --rerender results/2.1.220.json              # free — re-judge saved evidence
```

Exit code is non-zero if any check FAILs, so a scheduled run is noticeable without being read.

### Cost

One `claude -p` invocation **per scenario per version**. Nine non-optional scenarios × the default
two-version set = **18 real runs**.

The only measurement is `small-misc`: **~22–24 s**, and it is one of the cheaper scenarios (three
trivial commands). Multiplying that out gives ~7 minutes for a full default run, but that is
**arithmetic on a single cheap datapoint, not a measurement** — `large-output` alone moves 104 KB
through a turn. Expect longer; nobody has measured it. `--all-cached` (7 versions here) would be
63 invocations.

### Versions available

Nothing needs downloading. The native installer leaves every superseded binary behind, and
`discover-versions.mjs` found **7** on this machine (2.1.214 – 2.1.220) by executing each with
`--version` — a filename is a claim, the binary's own answer is an observation. **The ≥2-version
acceptance criterion is satisfiable here.**

---

## What has actually been run

| | status |
|---|---|
| `discover-versions.mjs` | **RUN** — 7 cached versions found, 2.1.214 through 2.1.220 |
| `selftest.mjs` | **RUN, 62/62 pass** — baseline all-PASS, 23 seeded platform changes each flip their check, 7 broken-instrument cases go INCONCLUSIVE, SKIPPED propagation, retention honesty |
| `run.mjs --dry-run` | **RUN** — 18 invocations planned for the default set |
| `run.mjs --versions 2.1.220 --scenarios small-misc` | **RUN twice** (2 real invocations) — results in `results/2.1.220.partial.md` |
| The other 8 scenarios, and 2.1.219 | **NOT RUN.** Deliberate: quota. |

### What the live run found

Three checks got real verdicts on 2.1.220:

- `stderr-folded` — **PASS**. Still folded; the single-`raw.out` layout holds.
- `persistent-shell-absent` — **PASS**. `cd /tmp` in one call did not carry into the next; CC even
  reported "Shell cwd was reset to …".
- `persisted-file-retention` — **PASS**. 124 files across 44 session directories, oldest 28 days,
  no pruning apparent. Consistent with 1.0's ~4-week observation.

And it **refined a documented finding**, which is the whole point of this job:

> `forward-slash-hook-path-required` initially came back **FAIL** — a backslash hook path *fired*.
> The contract records that "a backslash path silently never fires". The probe was then split into
> the three forms that are actually distinct, and the answer is precise: a **quoted** backslash path
> **does** fire (inside double quotes, bash preserves a backslash before an ordinary character),
> while an **unquoted** one still does not. `hooks/settings-example.json` emits its command
> *unquoted*, so **the rule `mfd init` depends on still holds** — but the contract's blanket wording
> is wrong, and a future reader who quotes the path would draw the wrong conclusion from it.
>
> **`docs/l2-payload-contract.md` is not this track's file, so it has not been edited.** This is
> reported for its owner. The corrected, form-by-form baseline lives in `checks.mjs`.

The first run also caught two harness bugs before they could produce bad data: the structural
validator refused to spend an invocation on a scenario with a backslash path (correct — the
exemption needed narrowing, not the rule loosening), and the persistent-shell check's `/tmp`
substring test would have misread the correct answer, because the scratch project lives *under* the
OS temp dir. It now compares against the recorded project directory instead.

---

## Global state this job touches

- Scratch CC projects under the OS temp dir, deleted after each scenario unless `--keep`.
- **Never** `~/.claude/settings.json`, `~/.claude.json`, or `claude mcp add`. The MCP server is
  registered with `--mcp-config` carrying the same spec `mfd init` uses; the hook is registered as a
  project-local `.claude/settings.json`, and `--setting-sources project` keeps the owner's
  user-scope settings out of the probe.
- **Task 1.8's installer is never invoked** (roadmap I5) — the same standing caveat as 1.9b.
- Each `claude -p` writes a session transcript under `~/.claude/projects/<slug>/`. Unavoidable
  without relocating credentials, and the transcript is the admissible oracle.
- `retentionScan()` **reads** `~/.claude/projects/*/*/tool-results/` metadata. Read-only, names and
  mtimes only.
- The `permissions-rematched-post-hook` scenario is **opt-in** (`--include-optional`): it
  deliberately exercises a permission-bypass shape. It does so with a harmless `echo` in a
  throwaway project, but opt-in is the right default for a job that may run unattended.

---

## Known limitations

- **The ≥2-version criterion is satisfiable but not yet exercised.** 7 versions are cached; only
  2.1.220 has been run, and only one of its nine scenarios. Nothing here reports a second version's
  results, and no second version's numbers have been invented.
- **`exec-form` may be inconclusive by construction.** An unknown hook `type` may invalidate the
  whole settings file the way an array `if` does, in which case neither entry fires and the checker
  correctly says so rather than guessing.
- **Scenario prompts depend on the model following instructions.** Each prompt says "run exactly
  these commands and nothing else"; a model that improvises produces INCONCLUSIVE rather than a
  wrong verdict, but it costs an invocation. Check `claude_stdout` in the JSON before re-running.
