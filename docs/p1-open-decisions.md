# Phase 1 — open decisions and known gaps

Everything here was found during the Phase 1 build, deliberately **not** resolved by an agent, and
routed to the owner. Items 1–3 block a §12 exit-criteria claim. Items 4–13 are recorded gaps with a
stated position (7 is resolved, kept for history; 11–13 were added when the 1.7/1.8 leg merged,
2026-07-27).

All build tasks (1.0–1.10) are merged. What remains is 1.11 (owner-run dogfood) and these decisions.

---

## Blocks a §12 claim

### 1. The `if` allowlist cannot see the class the detector exists for

The shipping predicate is `{Bash(cargo *), Bash(git *), Bash(docker *), Bash(npm *)}`.

The risk class Phase 1 names — and that task 1.4e's detector was built for — is **error content inside
zero-exit output**: a failing test inside a wrapper script, warnings in a green build, a linter
exiting clean. The commands that produce that are `./ci.sh`, `make`, `pytest`, `tox`, `just`,
`gradlew`, `mvn`, `node run-checks.mjs` — **none of which match the allowlist.**

Also concretely: **`Bash(npm *)` does not match `npx jest`.** So `npx jest`, `npx vitest`,
`npx playwright test` never fire the hook at all. (`profile_of` now classifies `npx`/`bunx` and the
`exec`/`dlx` family correctly, so widening the predicate is a pure win with no follow-up work in
`profile.rs`.)

**Why the coverage gate didn't catch this:** P4's gate measured 4/4 = 100% against *noisy corpus
commands*. That is a different population from *error-hiding commands*. The gate answered a real
question, just not this one.

Three options, none free:

| Option | Cost |
|---|---|
| Widen the predicate | Latency on more commands; the ≥80% coverage gate must be re-measured and committed (1.1's carried duty) |
| Keep it, narrow the claim | The detector only ever runs on the four listed tools' own zero-exit output — `cargo build` warnings, `npm test` exiting 0 with failures. Real, but narrower than the phase states |
| Drop the predicate; early-exit inside `mfd hook post` | Buys back most of the latency without filtering at registration. Wrapper names are unbounded — every project invents its own — so **an allowlist may be the wrong *shape* of solution at any width.** The predicate's ~170 ms saving looked free when its cost was nothing; it looks different now that its cost is a whole risk class |

Recorded in `bench/harness/README.md` ("Open findings for the §12 gate"), `crates/mfd/src/hook/profile.rs`,
and printed by the injected-errors harness.

### 2. `TestRunnerFailure` has zero retention evidence

Driven through the real hook with each fixture's own capture command, **all four injected-error
fixtures are passthrough under their own profile thresholds**. Shipping-path retention is
**NO EVIDENCE, 0 of 9 markers scored**.

`cargo-test-long` is 287 lines / 8,862 B against `TestRunnerFailure`'s 400-line / 20 KiB thresholds.
(Corrected 2026-07-28: this previously read "288 lines / 8,575 B", which mixed the git-index LF byte
count with a line count one higher than either measurement yields — `raw.stdout.txt` ends in `\n`, so
the stdout+stderr concatenation is 287, not 281+7. `core.autocrlf=true` with no `.gitattributes`
means the worktree is CRLF and the index is LF, and the harness reads the worktree: 8,862 B is what
it sees, 8,575 B is what a Linux checkout would. `markers.json:8` carried the same error.)
`jest-test-long` briefly appeared shaped — but only because `npx` was misclassified as `Generic`;
fixing that moved it from a false positive into an honest blank.

So the profile carrying the **strictest** retention requirement is the one nothing measures. The
Generic-mode 9/9 is true and useful; it is close to vacuous about `TestRunnerFailure`.

**§12 criterion 3 cannot currently claim "retention verified under the shipping configuration."**

Fix is fixture-track work: grow a fixture past its profile's thresholds, or add a fixture whose
profile has lower ones. Note the harness reports **INVALID** rather than NO EVIDENCE if the hook fails
open, so a broken run can't masquerade as this result.

### 3. Whether to fund the 1.9b benchmark sweep

Built and smoke-validated at N=1. **Not run at scale**, deliberately.

A full sweep: **60 invocations** (6 tasks × 2 conditions × 5 trials), **~$26 floor**, honestly
**1.5–4 hours** and tens of dollars — the $26 is measured on the *cheapest* task (32.4 s, $0.428); the
others run test suites, a Docker build, or git archaeology. `--trials 1` gives 12 invocations for a
shape-of-the-answer pass.

§12 criteria 3 and 6 need these numbers. Total quota spent across the entire Phase 1 build was **3
invocations**, so this is the first real cost.

**One thing to settle first:** task1's measurability rests on an assumption nobody has tested —
whether real CC matches `cargo test --workspace --no-fail-fast --verbose 2>&1 | cat` against
`Bash(cargo *)`. Documented P4 semantics say pipes decompose, and the harness's matcher model agrees,
but the only form live-probed was `cd . && git --version`. A check now rides on the
`production-registration` scenario at **no extra invocation**, baseline labelled UNVERIFIED. If it
comes back FAIL, task1 shapes nothing and its recovery measurement is void — remedy recorded in the
check itself (re-aim onto an unpiped allowlisted zero-exit command).

---

## Recorded gaps, position stated

### 4. A real `dotnet test` capture for `bench/`

Task 1.4e's detector was briefly gated on the claim that dotnet emits `Failed TestMethod1` at column
0. The VSTest console logger actually **indents per-test failures two spaces**; only the run summary
(`Failed!  - Failed: 1, …`) is at column 0. The gate was reverted.

**No dotnet fixture exists, so both the claim and its reversal are unfalsifiable in-repo.** Interim
guard: a test asserting `  Failed MyTests.Test1 [4 ms]` **must** flag, so the next person to consider
re-gating has to break an explained test. Needs a dotnet toolchain and a failing project — fixture-track
work.

### 5. `playwright` is absent from 1.5's program table

The launcher half resolves `npx playwright test` → `playwright` correctly; the **table** is the gap, so
it lands on `Generic`. Adding it carries its own `test`-vs-`install` subcommand question and there is
no fixture to test against. Pinned as a test asserting `Generic` with the reason. Declined to keep the
1.6 leg from sprawling.

### 6. Sub-line truncation

**Large single-line output is never shaped.** `MIN_LINES = 3`, so a single enormous line — and any
`n <= 2` payload of any size — passes through unshaped. Bounding it requires tearing a line, which the
composed pipeline cannot do more cheaply than the stage could.

Stated in those words in `fit_to_budget`'s doc and `results-1.4e.md`, and pinned by
`a_single_enormous_line_still_passes_through_unshaped` so it stays a known gap rather than a surprise.
This is the honest user-visible statement now that 1.6 refuses over-budget replies.

### 7. ~~For 1.7: bind markers to the buffer id~~ — RESOLVED by the 1.7/1.8 leg

Shipped 2026-07-27 (merge `db2a6ee`): every marker Manifold emits is stamped `[manifold:<id>: …]`
at all four emitting sites (header, stage markers, failure summary, MCP buffer-cap), stamping shares
one `indent_of` rule with the neutralizer so a forged marker can never acquire a genuine id, and the
reviewer's forgery battery (column-0, ZWSP, ASCII-indent) confirmed the partition. Kept for the
history; no action remains.

### 7-old (superseded text)

`[manifold: …]` markers are forgeable. The neutralizer escapes payload lines whose **body** starts with
the prefix, which closed the column-0, ASCII-indent, SGR-hidden and bare-CR routes — but
`detector::indent_of` counts ASCII space and tab only, so **NBSP, U+3000, U+200E and U+200B all
bypass**, and U+200B renders as nothing, so the forgery appears at column 0.

Chasing Unicode whitespace tables is the wrong trade. The durable fix: the header already carries the
buffer id, so making markers self-identifying (`[manifold:<id>: 572 lines …]`) turns forgery into
something the model can detect by comparison against a line it has already read.

**That also closes a hole the neutralizer structurally cannot reach:** `mfd-mcp`'s read path returns
stored raw bytes through `redact::read_time_pass` and never through the neutralizer, while
`protocol::buf` can add a genuine `[manifold: buffer cap reached …]` marker to the same response.

### 8. Non-English error output

`erreur:`, `Fehler:`, `エラー:` are not detected. Deliberate — localized-toolchain coverage is not a P1
problem and guessing at it would cost precision. Documented as a limitation in `detector.rs`.

### 9. Carried LOWs, all non-blocking

- **`page_window` can stall on multi-byte content** when `MANIFOLD_MCP_MAX_BYTES` ∈ {1,2,3} — the
  window is empty so `next_offset` doesn't advance. Reachable only from a self-evidently broken
  config. One-line fix: advance by at least one character.
- **`ALL_PROFILES` is generated from an exhaustive successor chain**, which closes most of the hole,
  but Rust cannot enumerate variants without a macro or a `strum`-class dependency and the manifest is
  frozen. Documented honestly rather than papered over.
- **Flag values are skipped, not parsed**, in launcher resolution. `npx -p git log jest` → `vcs-log`
  (measured), which is the harmful direction. Nobody writes
  `-p <known-tool> <known-subcommand> <real-program>`, and 1.4e's detector still funds the failure
  lines. Doc fix taken, not code — a partial value-taking-flag table (`-p`, `--package`, `-c`) would
  half-close the class while looking closed, since `--node-arg`, `--userconfig`, `--registry` and
  `--shell` also take values.
- **`bun x jest`** (space form, not `bunx`) is an unhandled launcher. No fixture uses it.

### 10. Phase 4 retro (carried from the original handoff)

Process-improvement notes from the orchestrated build were captured outside this repo and still need
owner per-item approval — nothing from that retro has been applied here.

### 11. MCP registration AND deregistration are detect-and-print, not CLI-invoking (owner ratification)

The 1.7/1.8 leg deviated from the roadmap text in both directions, deliberately:
- `mfd init` inspects `~/.claude.json` read-only and **prints** the exact
  `claude mcp add --scope user manifold <path>` line (stale path → prints the remove+add pair)
  instead of the brief's remove-then-add. Rationale: shipping `claude mcp remove` inside an installer
  violates a standing prohibition (it can delete config/OAuth tokens), and editing `~/.claude.json`
  directly means a full JSON round-trip of the user's entire CC state to add one key. Idempotence —
  the stated reason for remove-then-add — is supplied by detection.
- Symmetrically, `mfd uninstall` **prints** the `claude mcp remove` line rather than running it, so
  roadmap 1.7(ii) "deregisters **both** the hook and the MCP server" is not satisfied as written.

Ratify the detect-and-print posture for both directions, or order the CLI-invoking version (~15
lines, implementer sized it). The init-run-twice acceptance test passes either way.

### 12. 1.8's unvalidated remainder (reported, not faked)

- **cargo-dist config never validated**: the tool is not installed and crates.io returned 403 from
  the dev machine, so `dist init`/`dist plan` never ran. Every key written from documented schema,
  checked against nothing; `dist/README.md` names the keys most likely wrong.
- **npm wrapper partly unrun**: no real `npm install` lifecycle, HTTP download path unreachable
  without a release host, optionalDependencies route never resolved, nothing run on macOS/Linux
  (including the chmod branch). The offline tar/checksum path IS executed by
  `npm/test/install-fallback.mjs` — that harness found the GNU-tar drive-colon Windows bug.
- **Setup timing**: Windows measured (~0.5 s init/uninstall against the 5-min bar); macOS/Linux
  timings and binary-acquisition time on all three platforms unrun — no number given, deliberately.
- **Windows code signing**: config wired (commented block), not attempted; six prerequisites listed
  in `dist/README.md`; long pole is Microsoft org identity validation (days). The 1.0-oh arm-3
  re-measure against a signed binary is blocked on it — do not quote the existing arm-3 figure as a
  signed number.
- **Accepted micro-gap**: a hard crash exactly between a session index's temp-write and rename
  orphans one `.tmp` file the sweeper never reaps (dot-prefix skip is unconditional). Ruled accepted.

### 13. Two `matcher: "Bash"` groups — unprobed shape, add to the 1.10 watch list

Fixing the empty-Bash-group data-loss residual means: when a user's settings file already holds an
EMPTY Bash group, `mfd init` leaves it untouched and appends its own group, so the file ends with two
`matcher: "Bash"` groups under the event. Schema is a list; nothing documents matchers as unique; no
1.0 probe covered duplicates and it cannot be probed without writing to a real CC config. Failure
direction if CC dislikes it: hooks don't fire (Manifold looks uninstalled) — fail-open, strictly
better than deleting user config, and the user's empty group is inert either way. Commented at
`init.rs:255-262`. **Action: add to 1.10's watch list; spend one minute of a dogfood session
eyeballing that hooks fire on a config with the duplicate shape.**

### 14. HARD PREREQUISITE OF 1.9b — the shipping-path liveness gap (gap 21)

Not a decision so much as a sequencing constraint that must not be lost, because the thing that
makes it dangerous is *scheduled*. Round 4 of Leg B demonstrated that a dead `fit_to_budget` plus
1.9b's own threshold retune makes the injected-errors harness print **GREEN and exit 0**, silently
erasing gap 20's known FAIL. The harness is protected today only by accidental corpus overlap, and
**1.9b's retune is the event that severs it.**

Full evidence, the stage-disable matrix, and the ordered fix are in `p1-step1-rulings.md` gap 21
(with 21b/21c/21d as the smaller siblings). **Action: land the gap-21 fix before 1.9b runs at
scale — not after.** If 1.9b is ever run before the fix, treat any GREEN it produces as unproven.

**Status 2026-07-28: the fix is BUILT (Leg C, `fdb50b0`) and under review, not yet merged.** See the
"Leg C rulings" section at the end of `p1-step1-rulings.md`.

**Status 2026-07-29: MERGED** (`8da260d`, two APPROVE_WITH_FINDINGS rounds), recorded under the
narrowed claim — a dead shaper cannot print GREEN **except within a documented reserve blind band
(HIGH-1), and except by starving the single registration site** (routed to Leg D). The second
prerequisite stands unchanged: when 1.9b retunes `max_shaped_bytes`, re-derive the sensitivity floor
and re-run the dead-stage reproduction at the new value.

**A SECOND 1.9b PREREQUISITE came out of building it — the new guard's sensitivity floor.** A dead
shaper is invisible to the liveness check for any payload at or under `maxShaped` (2,048 B today),
**and that floor moves if 1.9b retunes `max_shaped_bytes`.** The exclusion is defensible in itself (a
payload inside budget has no truncation to witness), but gap 21 happened *because a guard was
protected by a constant someone was scheduled to change*, and this reproduces that structure. **When
1.9b retunes `max_shaped_bytes`: re-derive the floor and re-run the dead-stage reproduction at the new
value.** Do not assume the guard's coverage survives the retune.

### 15. RESOLVED 2026-07-29 — owner ruling: `Envelope` gains an OPTIONAL `decline_reason` field

Leg D's harness-truth work (HIGH-1 + MEDIUM-2) was blocked on whether the frozen `crates/protocol`
`Envelope` may gain an optional field so the harness can **read** the product's decline decision
instead of predicting it. Evidence put to the owner: a dead shaper and a legitimate healthy
passthrough are byte-identical across all existing fields (measured — `truncated:false`,
`bytes_shaped == bytes_raw`, empty `shaped_output` in both rows); the three cheaper fix shapes
(harness-side reserve derivation, worst-case bound, documented blind-band width) were each tested
and are dead (`RESUME-2026-07-29.md` §4); precedent exists — `Envelope::OPTIONAL_FIELDS` grew twice
before, pinned by a conformance test.

**Ruling: APPROVED.** Optional field only (absent = legal, old envelopes stay valid), pinned by a
conformance test exactly like the prior extensions, no version bump. Ordered as Leg D
(`docs/briefs/leg-d-read-the-product.md`).

**Status 2026-08-03: SHIPPED AND MERGED** — Leg D merged `79282e0` (APPROVE_WITH_FINDINGS, zero
blocking), its review findings closed by Leg E, merged `00d0be6` (three rounds, final APPROVE).
Exactly one optional field landed; the reviewer confirmed no version bump, no `pub` widening, no
behaviour change on any decision path. Full record: `docs/p1-step1-rulings.md` "Leg D and Leg E".

---

## §12 exit criteria — current standing

| # | Criterion | Standing |
|---|---|---|
| 1 | One-line installer + `mfd init` < 5 min on 3 OS | ⏳ built+merged; Windows measured ~0.5 s, macOS/Linux + acquisition unrun, cargo-dist unvalidated (item 12) |
| 2 | L2 + MCP re-verified on ≥2 CC versions, 0 failures | ⏳ runner built; 1 of 9 scenarios on 1 of 7 cached versions |
| 3 | Per-class token reduction, zero task-success regression, 100% retention in successful output, detector precision ≥95% | ❌ **FAIL** — not merely unmeasured. Gap 20: `TestRunnerFailure` does not retain; 4 markers dropped at ~45% of budget unspent, replicated on a second workspace, mechanism established. The 100%-retention clause is **contradicted by measurement**, so this criterion cannot be claimed until the shaper is repaired. Also still true: retention proven for `Generic` only, and the "precision" figure is honestly relabelled **fixture-level specificity over a 4-fixture denominator, recall UNMEASURED** |
| 3b | Real-session net effect over ≥5 dogfood sessions | ⏳ 1.11, owner |
| 4 | Recovery end-to-end, both ingest branches | ⏳ needs the sweep |
| 5 | Dogfooded 1–2 weeks, no session-breaking | ⏳ 1.11, owner |
| 6 | Overhead number published alongside the token win | ⏳ 1.0-oh baseline exists; signed-binary re-measure blocked on signing (item 12) |

**Nothing in Phase 1 is provably complete against §12 yet.** The code is built and reviewed; the
*evidence* is what remains, and most of it is gated on decisions 1–3.

**Status 2026-08-03: gate memo written (`docs/p1-gate.md`).** Owner waived 3b and 5 (dogfood) for
time and greenlit Phase 2 on an explicit infrastructure rationale, per the standing rule. Criterion
3 remains FAIL (gap 20, contradicted by measurement, not waived). The token thesis is UNPROVEN and
recorded as such; task 2.6 remains the hard blocker protecting the pipeline in P2.
