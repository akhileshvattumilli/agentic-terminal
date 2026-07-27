---
title: "Phase 1 — Headless Shaping Core (MVP), L2-only + MCP"
type: roadmap-phase
phase: 1
revision: v2.1
status: re-scoped 2026-07-26 per docs/p0-gate.md (NO-GO on L1, GO on L2-only + MCP); task 1.0 probes COMPLETE — outcomes folded in (see docs/l2-payload-contract.md)
supersedes: v1 (assumed L1 PreToolUse command rewriting)
tags: [roadmap, manifold, phase-1]
---

# Phase 1 — Headless Shaping Core (the true MVP) — revision v2

> [!danger] What changed in v2, and why
> P0 returned **NO-GO on L1**: CC 2.1.220 re-matches Bash permission allow/deny rules against
> the **post-hook** command, so a `PreToolUse` `updatedInput` rewrite is a live permission-deny
> bypass (`docs/p0-gate.md` §a). L1 is dead and does not come back in P1.
> **Manifold can never alter a command.** Claude Code runs Bash itself; `mfd` sees the result
> only in `PostToolUse`, as text. Everything below is built on the two mechanisms that are
> *live-proven* on 2.1.220: `updatedToolOutput` (P0 task 0.5, marker round-trip through a real
> session) and an MCP server for recovering what shaping elided.
> This revision carries `docs/p0-gate.md` §Corrections 1–4 explicitly; each is tagged **[C1]**–**[C4]**
> where it lands.

> [!note] v2.1 — task 1.0's live probes are complete, and three findings changed the plan
> Full evidence: `docs/l2-payload-contract.md` (CC 2.1.220).
> 1. **The `exit` gap CLOSED.** `PostToolUse` is success-only and a separate **`PostToolUseFailure`**
>    carries `Exit code N`; together they partition Bash outcomes exactly, so `exit` is *observed* on
>    both paths. Spec §7's exit-code-first lever is alive.
> 2. **The `if` predicate IS honored** (hook-entry placement — P0's negative was a schema-placement
>    error). The unconditional ~139 ms is now the *fallback* world, not the expected one.
> 3. **Above ~30 KB, CC already builds a pointer, a preview and a recoverable buffer.** Manifold's
>    claim there narrows honestly to *a smarter 2 KB* plus a searchable store — and the real inline
>    budget is **~2 KB**, not 30,000 chars. Below 30 KB, Manifold is still the only shaper.
>
> P4's ≥80% corpus-coverage gate is now **measured and passed** (4/4 = 100%), so the success hook
> registers WITH `if` — but note **P4c**: there is no multi-rule `if` syntax, and an array-valued one
> silently invalidates the whole settings file. `mfd init` emits N single-rule entries.

**Goal:** a one-line install (`curl`/`irm` primary; `npx manifold init` on the npm channel) +
`mfd init` turns on **PostToolUse output shaping** for every CC session; everything shaping
removed is recoverable **through MCP tools**, not through a wrapper we control; secrets and
malicious escapes are handled; a locked benchmark proves real task-completion help. All
pipe-based, no PTY.

**Risk rationale:** the enemy is silent regression — error-biased truncation can look good on
average token metrics while dropping the one line the agent needed. So the corpus is frozen +
checksummed and the injected-error / false-positive fixtures are written **before any shaping
stage is coded**. Kill-switch/fail-open/uninstall are hardened to production and re-tested
**before** dogfooding. v2 adds a second silent-regression surface: with L1 gone, *we no longer
own execution*, so the store can only ever hold what the hook was handed. Task 1.0 measures that
boundary before anything is built on top of it.

> [!warning] Hard gate to Phase 2
> Phase 1's §12 exit criteria gate Phase 2. No P2 work (including the 2.1/2.2 spikes) starts
> before §12 clears — and 1.11's dogfood outcome is itself a §12 criterion.

---

## Execution model under L2 (the frame every task below assumes)

```
CC decides to run a command
  └─ CC's Bash tool executes it itself            ← mfd is NOT in this path any more
       │
       ├─ exit 0  → PostToolUse fires: mfd hook post
       │             ├─ reads {tool_input.command, tool_response{stdout, persistedOutputPath?,
       │             │         backgroundTaskId?, …}, cwd, tool_use_id}
       │             ├─ backgroundTaskId present? → passthrough, write NO buffer
       │             ├─ WRITES raw → ~/.manifold/buf/<id>/raw.out    (before shaping — ALWAYS)
       │             │     ingest persistedOutputPath if present, else the handed bytes
       │             ├─ shapes → updatedToolOutput (whole object, stdout replaced)
       │             └─ model sees: pointer header + shaped text   (~2 KB budget above 30 KB)
       │
       └─ exit N  → PostToolUseFailure fires: mfd hook post
                     ├─ NO tool_response — {error: "Exit code N\n…", is_interrupt}
                     ├─ writes a META-ONLY record (exit parsed, no raw.out)
                     └─ emits NOTHING: updatedToolOutput is ignored here, and
                        additionalContext is a net token loss → append-only path,
                        so Manifold can never drop a failing command's error line
  └─ agent wants what was elided → MCP tools (mfd-mcp) read ~/.manifold/buf/<id>/
```

### Ruling (a): the fate of `mfd exec` and envelope v0

**`mfd exec` is removed from the product path.** Nothing can invoke it: L1 was the only mechanism
that could route a command through it, and mfd may never alter a command. It survives **only** as
an out-of-band capture utility for `bench/` (fixture capture with a true exit-code oracle) and as
the ancestor of P2's PTY spawn. It carries **no envelope duty** in P1 and is not installed as a
user-facing workflow. The P0 `cmd_exec` in `crates/mfd/src/main.rs` stays as-is; do not extend it.

**Envelope v0 survives, but it is no longer what the agent reads.** Under L2 the agent reads
*text* (CC renders `tool_response.stdout` as text), so injecting a JSON envelope as stdout would
be hostile. The envelope becomes the **buffer-store record** — `~/.manifold/buf/<id>/meta.json` —
and the return shape of the MCP tools. What the agent sees inline is a one-line pointer header
(ruling below).

**Which envelope v0 fields are obtainable.** **RESOLVED by task 1.0's live probes (CC 2.1.220)** —
full evidence in `docs/l2-payload-contract.md`. Two events, not one: `PostToolUse` is
**success-only**, and failures fire a separate **`PostToolUseFailure`**.

| §6 field | Source | Observed on 2.1.220 |
|---|---|---|
| `v` | constant `0` | ✅ |
| `id` | `tool_use_id` | ✅ **unique within a session, stable across `/resume`** (P6) — a safe store key |
| `cmd` | `tool_input.command` (read-only — allowed; see ruling (f)) | ✅ on both events |
| `cwd` | top-level `cwd` | ✅ |
| **`exit`** | **the event itself, or `error`'s first line** | ✅ **OBSERVED on both paths — the gap is CLOSED** (P5+P7) |
| `duration_ms` | top-level `duration_ms` | ✅ but it is *CC's tool duration*, not the child's — a 21-char `echo` reported 2,107 ms. Document, never silently relabel |
| `shaped_output` / `bytes_raw` / `bytes_shaped` / `truncated` / `full_ref` | computed by `mfd` | ✅ |
| *(new)* `persistedOutputPath` / `persistedOutputSize` | `tool_response`, above the persistence threshold | ⚠️ **undocumented** — presence-check always (P1) |
| *(new)* `backgroundTaskId` | `tool_response`, background launches only | ⚠️ the detection key for background (P3) |
| *(new)* `error` / `is_interrupt` | **`PostToolUseFailure` only** — that event has **no `tool_response` at all** | ⚠️ different payload shape (P7) |

Fields present on **every** capture, and therefore the only ones `mfd` may rely on
unconditionally: `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `tool_name`,
`tool_input`, `tool_use_id`, and — on the success event — `tool_response.{stdout, stderr,
interrupted, isImage, noOutputExpected}`. **Everything else is presence-checked.**

**The `exit` gap is CLOSED, and this is the single best outcome of the probes.** Spec §7 lever 2
("exit-code-first envelopes") is alive after all. The two events **partition Bash outcomes
exactly** — five failures across three shapes fired zero `PostToolUse` events, and every zero-exit
command in the same sessions fired normally — so:
- a `PostToolUse` arrival *means* `exit == 0` (the event's existence is the evidence);
- `PostToolUseFailure` carries `Exit code N` as the literal first line of `error` (codes 1, 3, 4, 5,
  6 all observed).
Both populate `exit` with `exit_source: "observed"`.

**Ruling — the ratified widening survives, but only for degraded cases.** `exit` is still
`integer | null` with `exit_source: "observed" | "unavailable" | "inferred"`, because a future CC
version, a malformed payload, or a P2 path may not supply one. On 2.1.220 the `"unavailable"` case
should **never** be exercised in practice, and a test asserts that across the probe fixtures. The
widening is kept rather than reverted because reverting it would be a *second* schema break to undo
the first, and the null case is genuine insurance rather than dead weight. The `Exit code N` prefix
is a **string contract we now parse** — it goes on the 1.10 watch list, and a parse failure must
degrade to `exit: null` / `"unavailable"`, never to a guess.
*(This amends cross-phase invariant 1 in `_roadmap.md`.)*

### Ruling (b): full-buffer store + the MCP recovery path

**Store-before-shape is an ordering invariant, not an implementation detail.** `mfd hook post`
persists raw `stdout`/`stderr` to `~/.manifold/buf/<id>/` **before** it shapes anything. If the
write fails for any reason, the hook **fails open and shapes nothing** — Manifold never removes
text it has not first made recoverable. This is the L2 replacement for the "we own execution, we
own the buffer" property L1 provided, and it is the only thing standing between error-biased
truncation and permanent data loss.

**The store is RAW; redaction happens at READ time.** This resolves a genuine contradiction: a
store that is both "byte-identical to what the hook received" and "redacted" cannot exist. The
cross-phase invariant already states the rule — *redaction protects LLM context, not local
forensics* — so redaction is applied to (i) the `updatedToolOutput` replacement and (ii) **every
`mfd-mcp` tool response**, at the moment text is about to re-enter the model's context. It is never
applied to the stored bytes. A secret that shaping would have hidden must not be resurrectable
through `manifold_fetch_full`; that is why the read-time pass covers the MCP path too, not just the
hook. Mitigations for the raw local record, all in scope for 1.3:
- `~/.manifold/buf` is created **user-only**: `0700` on Unix; on Windows the default `%USERPROFILE%`
  ACLs already restrict to the user — note that explicitly rather than adding redundant ACL code.
- The README **discloses** that a raw local record exists. The honest framing: this is the same
  trust domain as Claude Code's own transcripts, which already persist full, unredacted tool output
  to disk (`transcript_path` in every hook payload points at one). Manifold is not introducing a new
  exposure class; it is duplicating an existing one, and says so rather than implying otherwise.
- A **per-buffer size floor** belongs here, not in 1.7: default cap **8 MiB** per buffer,
  tail-truncated with a marker and noted in the envelope, plus a cheap global soft-cap check at
  write time. Full quota and pruning policy stay in 1.7 — but an unbounded single write is a
  first-command bug, not a burn-in bug, so the floor ships with the store itself.

**Store concurrency contract — `meta.json` is the commit marker.** Buffers are written
content-first, marker-last: `raw.out` first (a single combined stream — see below), then `meta.json` via
**temp-file + atomic rename**. A buffer directory is "committed" if and only if it contains a
complete `meta.json`. **All four MCP tools skip directories lacking a committed `meta.json`** — this
is what makes concurrent Bash calls safe, since the reader can otherwise observe a half-written
buffer at any instant. Pruning (1.7) is oldest-first, keeps a floor of the N most-recent buffers,
and never removes an id referenced in the current session.

**RESOLVED (P1) — and the answer was off the table entirely.** The hook's inline
`tool_response.stdout` is clamped at **exactly 30,000 chars**, head-truncated (not middle-elided).
But above the same threshold **CC separately persists the complete output to its own file** and
hands the hook `persistedOutputPath` + `persistedOutputSize` (104,036 bytes, verified byte-exact
against disk). Neither branch the roadmap pre-decided was right: the output is both pre-truncated
*and* fully recoverable.

**Ruling (orchestrator, 2026-07-26) — ingest with graceful fallback:**
- `persistedOutputPath` present and readable → **copy** it (never move, never modify) into
  `~/.manifold/buf/<id>/`. `full_ref` then genuinely means *full*. Envelope records
  `persisted_source: "cc_persisted"` and the observed `persistedOutputSize`.
- Absent or unreadable — including a future CC that drops this undocumented field → store exactly
  what the hook was handed, with `source_truncated_upstream: true` and
  `persisted_source: "hook_payload"`. **This fallback is what makes depending on an undocumented
  field acceptable at all**, and it is the branch the roadmap already ratified.
- Safe by evidence (P2v): on a large original the persisted file holds the **raw pre-hook output**,
  and our replacement never clobbers it.
- Lifetime is *partially* settled: no pruning observed (39 `tool-results` dirs, files ~4 weeks old,
  this probe's file intact after six later sessions). Not a guarantee — hence the present-check,
  the fallback, and a 1.10 re-check per version.

**Buffer layout is a SINGLE combined stream: `~/.manifold/buf/<id>/{raw.out, meta.json}`.**
`tool_response.stderr` was **empty on every capture** — CC folds stderr into `stdout` (a command
writing exclusively to stderr arrived in `stdout`, and `persistedOutputSize` counted the combined
total). The failure event has no streams at all. So the planned `{raw.stdout, raw.stderr}` split has
no second stream to hold: **1.3 must not assume `raw.stderr` exists, and no shaping decision may
depend on distinguishing the streams.**

> [!warning] What Manifold's value proposition actually is, now that P1 is known
> Above ~30 KB **Claude Code already builds a pointer header, a 2 KB preview, and a recoverable
> full buffer** — the same three artifacts Phase 1 was scoped to build. Stating the honest claim,
> per band, so nothing downstream oversells:
> - **Below ~30 KB: Manifold is the only shaper.** CC does nothing here. This is the uncontested
>   territory and it is where most commands live.
> - **Above ~30 KB: the claim is a *smarter* 2 KB.** CC's preview is a blind `first 2KB`; ours is
>   error-biased, deduped and progress-collapsed — same budget, better content. Plus a store that
>   ingests CC's own persisted raw file, giving recovery over *what shaping elided* with search and
>   tail, which CC's bare path does not offer.
> - **Failing output above ~10 KB is lost to everyone.** The failure `error` is middle-elided with
>   an explicit `... [N characters truncated] ...` marker and is **never persisted**. Manifold
>   cannot recover it — but neither does it lose anything, since it can only store what it was
>   handed. **This is the honest P2 boundary:** PTY ownership is what fixes it, and nothing in P1
>   should imply otherwise.

**Where the MCP server lives — decision: a separate binary, `crates/mfd-mcp`, using `rmcp`.**
The tension is real: `rmcp` requires tokio, and `crates/mfd` is deliberately no-tokio with a size
profile (`opt-level="z"`, LTO, `panic="abort"`) *because it is spawned twice per Bash call*.
Rationale for the split:
1. **The reason mfd is no-tokio does not apply to the MCP server.** `mfd-mcp` is a long-lived stdio
   child, spawned **once per CC session**, not per command. Tokio init and binary size are paid
   once and are irrelevant at that frequency; `opt-level=3` is correct there.
2. **Rejected: `mfd` feature flag.** A cargo feature does not stop tokio landing in the same
   binary for the build that ships, and the per-spawn profile is a measured product property
   (`docs/p0-gate.md` §c: mfd's own contribution is already near the machine's spawn floor).
3. **Rejected: hand-rolled stdio JSON-RPC in `mfd`.** Tempting (research notes it is "a few hundred
   lines"), and it would keep one binary — but it trades a real, recurring MCP-spec-drift
   correctness risk for a saving on an axis (spawn cost) that does not bind here. Wrong trade.
4. **Bonus:** `mfd-mcp` pre-stages P2's L3 surface (`term_events`/`term_sessions`/…), which
   `manifoldd` either absorbs or proxies.
Cost, accepted and tracked: distribution now ships **two** binaries (1.8 acceptance covers it) and
`mfd init` must register an MCP server as well as a hook.

**Registration mechanism — decided (cc-verifier, docs-confirmed):** `claude mcp add --scope user`,
landing in `~/.claude.json`. **Project-scoped `.mcp.json` is rejected**: it requires interactive
per-project approval and it pollutes the user's own repositories with a Manifold entry that shows
up in their diffs — a terminal *layer* has no business editing the projects it observes.
**Known hazard, and `mfd init` must handle it:** `claude mcp add` is **not idempotent** — re-adding
creates numbered duplicates. So `mfd init` implements its own idempotence: detect an existing
registration (`claude mcp list` / config inspection), and **remove-then-add** on re-init.

**Shared code:** the store layout and envelope live in `crates/protocol/` (`envelope.rs` + `buf.rs`)
— created in 1.3 — because both binaries need exactly that pair and `full_ref` is a protocol field.
`crates/shape/` stays pure and syntax-agnostic.

**Pointer framing — decision: a HEADER line, not a footer.** The pointer goes **first**, before the
shaped text:
```
[manifold] shaped 96,412→4,180 B · 1,284 lines elided · recover: manifold_fetch_full(id="toolu_01PDcv…")
```
**VINDICATED ON EVIDENCE (P2), not chosen as a precaution.** An oversized replacement came back to
the model wrapped and previewed: the **head marker survived; middle and tail did not**. A trailing
footer is eaten in full. Header-first is now load-bearing.

Two further consequences from P2v, both affecting the header's wording and budget:
- **The real inline budget is ~2 KB, not 30,000 chars** (see ruling (d) and 1.6). The header is
  spending a meaningful share of a very small budget — keep it to one line and make every character
  earn its place.
- **Above ~30 KB our header renders *nested inside* CC's own `<persisted-output>` wrapper**, which
  already announces a size and a recovery path — and the size CC announces is the **original's**,
  which will not match what Manifold reports it shaped to. **Word the header so the two numbers do
  not read as a contradiction**: name what Manifold did (`shaped to N B`) rather than restating a
  total, and label the id as Manifold's own. A model reading two different byte counts with no
  explanation will distrust both.

One header per tool call, placed on `stdout` — there is no second stream (stderr is folded). When
nothing was shaped, **no header**: byte-identical passthrough stays the default and is what makes
the kill-switch trustworthy.

### Ruling (c): task 1.5 is re-imagined, and the old version is cut

Old 1.5 ("prefer `--json`/`jc` structured forms per tool profile") **relied on L1 to add flags to
the command**. That mechanism does not exist. Three options were considered:

| Option | Verdict |
|---|---|
| Parse the *natural* output of N tools into compact summaries | **Cut from P1** |
| Parse `--json` only when the agent happened to pass it already | Cut — rare, near-zero coverage |
| Read-only **tool-class detection** to parameterize the generic pipeline | **Adopted as the new 1.5** |

**Cut rationale for per-tool output parsers:** P0 axis (b) is the evidence. In pipe mode — exactly
what CC's Bash tool sees — `npm install` emits **546 bytes**; 3 of 5 canonical fixtures are under
5 KB raw. Per-tool parsers are the largest maintenance surface in P1 (N tools × M output-format
versions, each drifting with upstream releases) aimed at the outputs where there is least to win.
**[C3]** The measured wins are large-output commands and the generic pipeline stages, not
tool-specific summarization. Full structured profiles move to **P4 gate-watch**: built only on
dogfood evidence that the generic pipeline demonstrably loses signal on a *specific named* tool.

**New 1.5** keeps the part that is cheap and buys the most quality: classify `tool_input.command`
(read-only) into the 6 corpus classes from 1.1 and use it to select **thresholds and stage
parameters** — e.g. `test-runner-failure` never truncates through the failure-summary region;
`vcs-log` tolerates aggressive tail-dropping. Size drops from M/tool to S–M total.

### Ruling (f): reading `tool_input.command` is allowed; the archived tokenizer is reused

A PostToolUse hook **reads** `tool_input.command` — this is inspection, not rewriting, and carries
none of the W7 permission-rebinding risk that killed L1 (permissions were already evaluated and the
command has already run). Classification for shaping-profile selection is therefore legitimate.

**Decision: reuse the archived P0 tokenizer, read-only; delete nothing, resurrect nothing.**
`crates/mfd/src/hook/classify.rs` contains a hand-rolled, quote-aware, zero-dependency tokenizer
that scored 15/15 Tier-A + 25/25 adversarial probes — the best artifact of P0. 1.5 uses its
tokenizing half to extract the leaf program name safely (quoting, assignments, pipelines are all
already handled). The `Decision::Rewrite` half stays archived and unreferenced; a test asserts
nothing in the shipped L2 path constructs a `Rewrite`. Profile selection lives in
`crates/mfd/src/hook/` (which has `tool_input`), and passes a `ShapeProfile` into
`shape::shape(raw, ShapeOpts)` — so `crates/shape` never learns shell syntax.

### Ruling (d): the overhead budget, honestly **[C2]**

| lever | effect |
|---|---|
| Drop the PreToolUse hook (L1 is dead) | **−~139 ms −~25 ms** per Bash command — 2 hooks → 1 |
| In-hook fast-exit below threshold | saves ~4 ms of *work*; **saves none of the spawn** |
| Defender exclusion / verdict caching / signed binary | still useful, but no longer the only lever (~30 ms of mfd's 34 ms is the machine's spawn floor) |
| Hook **`if`** predicate (`"Bash(git *)"` permission-rule syntax) | ✅ **HONORED — RESOLVED by probe P4. This is the lever, and it is live.** |

**P4 overturned P0's finding, and the cause was placement, not the platform.** With a
no-predicate control proving the instrument, three registrations in one settings file:

| `if` placement | matching cmd | non-matching cmd | verdict |
|---|---|---|---|
| absent (control) | fired | fired | instrument works |
| on the **matcher group** object | fired | **fired** | silently **ignored** ← P0's error |
| on the **hook entry** | fired | **did not fire** | **honored** |

P0 registered `if` on the group and correctly observed that nothing happened; the inference that CC
has no `if` was wrong. **`if` goes on the hook entry.**

**Matching is also more generous than ruling (d) assumed.** Against `Bash(git *)`, all of
`git --version`, `cd . && git --version`, `GIT_PAGER=cat git --version` and `git --version | cat`
fired, while `echo …` did not. The permission-rule matcher **decomposes compound, env-prefixed and
piped commands** and matches any constituent invocation. **The coverage loss this ruling previously
booked as accepted does not occur on this version** — which materially improves the ≥80% corpus
gate's odds — and the gate has since been measured at 4/4 (100%); see below.

**So the overhead story inverts: the unconditional ~139 ms is now the *fallback* world, not the
expected one.** With `if` registered, the hook does not spawn at all for non-matching commands —
the cost is paid only where shaping pays, which is exactly the shape the §12 gate wants. Recorded
for the fallback case (a CC version that stops honoring `if`, or a corpus-coverage failure): ~139 ms
per Bash command unconditionally, unrecoverable by any in-hook optimization because the bash wrapper
spawns before `mfd` executes an instruction. In that world, do not write "PostToolUse-only halves
the cost for unshaped commands" anywhere — PostToolUse still fires per command — and the fast-exit
path bounds variance without being the fix.

**RESOLVED — the coverage gate passed.** The prefix allowlist
`{Bash(cargo *), Bash(git *), Bash(docker *), Bash(npm *)}` matches **4/4 noisy-corpus commands
(100%)**, comfortably clearing the pre-committed ≥80% bar. **The success hook registers WITH `if`.**

**But `PostToolUseFailure` registers WITHOUT `if`** — a deliberate asymmetry. Failures are rare, so
the latency argument that justifies filtering the success hook barely applies; and an allowlist on
the failure event would **silently drop failure telemetry for every unlisted tool**, which is
exactly the class of invisible gap the phase is supposed to eliminate. Paying an unfiltered hook
spawn on the rare failing command is the cheaper mistake.

⚠️ **There is no multi-rule `if` syntax on 2.1.220 (live finding P4c), and both wrong shapes fail
badly.** An **array-valued `if` invalidates the entire settings file silently** — every hook stops
firing, shaping *and* the store are lost, and nothing reports it. A pipe-joined string parses but
matches nothing. So **`mfd init` MUST emit N single-rule hook entries, one per prefix**, and 1.8
carries a test asserting the emitted shape. This is the single most dangerous misconfiguration in
the phase: it fails open in the worst possible way, looking exactly like "Manifold isn't installed."

Consequently **1.0-oh runs the matched/unmatched split arms** and 1.8 re-measures after signing, so
the §12 gate weighs real numbers against a real token win. If the fallback world materializes and
the re-measure cannot get below ~80 ms, that is a known standing cost and 1.9b decides whether the
token win justifies it — not a reason to quietly retune thresholds.

---

## Ordered tasks

Legend: **[NEW]** v2 addition · **[MUT]** survives, materially changed · **[=]** survives ~verbatim ·
**[RS]** re-scoped in place · **[CUT]** removed (recorded below the list).

- [x] **1.0 — Live-probe spike: settle the architecture-decisive unknowns** **[NEW]** — ✅ **COMPLETE 2026-07-26 (CC 2.1.220). Outcomes in `docs/l2-payload-contract.md`; every downstream branch is selected in the table below.** Reuses P0's hook + bench infrastructure (`MFD_HOOK_LOG`, the scratch-CC-project method, the 0.5 marker-round-trip technique) — this is a measurement task, not a build task. Files: `crates/mfd/tests/fixtures/post-payload-{failure,interrupted,large,stderr-only,background}.json`, `crates/mfd/tests/contract.rs`, `docs/l2-payload-contract.md`. Run each probe against the installed CC version and **record the version in every result**.

  > [!important] Deterministic oracle — never the model's rendered answer
  > P1, P2 and P5 read the tool_result back from the **session transcript JSONL** (`transcript_path`
  > is in every hook payload) and **byte-compare**. P0's 0.5 marker technique checked the model's
  > final answer, which is fine for a yes/no "did the replacement apply at all" but useless here: a
  > model may paraphrase, omit or summarize a marker for reasons that have nothing to do with
  > truncation, and we would record a platform behavior that does not exist. The transcript is the
  > platform's own record and is the only admissible evidence for these three.

  | # | Probe | Method | Settles |
  |---|---|---|---|
  | **P1** | Is `tool_response` pre-truncated before the hook? | run a command emitting ~100 k chars; compare `stdout.len()` seen by the hook against the child's true byte count; confirm against the transcript entry | cc-verifier Q1 (INFERRED yes, ~30 k) — **the store's fidelity ceiling** |
  | **P2** | Is `updatedToolOutput` re-truncated *after* the hook returns? | return a replacement well over the truncation threshold carrying unique markers at head, middle and tail; **read the stored tool_result out of the transcript JSONL and byte-compare** — which markers survive, and where the cut lands | cc-verifier Q2 — **whether the pointer header survives, and where it must sit** |
  | **P3** | Does PostToolUse fire for `run_in_background` Bash, and with what `tool_response`? | launch a background task, capture any hook fire and its payload shape | cc-verifier Q6 — whether background output is in scope at all |
  | **P4** | Is the hook **`if`** field honored on this version? | register `PostToolUse` with `"if": "Bash(git *)"`; run a matching and a non-matching command; `MFD_HOOK_LOG` shows whether the hook spawned. **Then measure the data rule below.** | docs say yes (v2.1.210+), P0 live says no on 2.1.220 — **the overhead strategy** |
  | **P5** | Does a **non-zero-exit** command carry any exit/error field? | run a failing command; diff the transcript payload against the captured success fixture | the `exit` gap in ruling (a) — the only remaining hope of a real exit code |
  | **P6** | Is `tool_use_id` unique within a session and stable across `/resume`? | transcript diff: collect all `tool_use_id`s in one session and assert uniqueness; resume the session and assert prior ids are unchanged | cc-verifier: docs say only that it *correlates* Pre/Post — uniqueness and stability are **UNDOCUMENTED**, and it is our store key |

  Acc: one committed fixture per probe; a written field-availability table in `docs/l2-payload-contract.md` extending the ruling-(a) table with observed evidence; every fixture wired into `contract.rs` so a CC bump breaks a test rather than production; **the decision table below filled in with the selected branch for each probe**. **Size S–M.** Deps: —.

  > [!success] P4's coverage gate — MEASURED AND PASSED
  > `{Bash(cargo *), Bash(git *), Bash(docker *), Bash(npm *)}` matches **4/4 noisy-corpus commands
  > (100%)** ≥ the pre-committed 80% bar. **Success hook registers WITH `if`; `PostToolUseFailure`
  > registers WITHOUT it** (failures are rare, and allowlisting them would silently drop failure
  > telemetry for unlisted tools). **No array-valued or pipe-joined `if`** — see P4c above: N
  > single-rule entries, one per prefix.
  > Worth noting the bar was set before the number was known, which is the only reason a 100% result
  > means anything here.

  > [!important] RESOLVED outcomes — downstream tasks take the selected branch, they do not re-plan
  > Pre-deciding worked: five of seven landed on a branch already ruled on. **P1 went off-table** and
  > was ruled by the orchestrator; **P5 was superseded by P7**, a probe that did not exist when the table was
  > written. Both are recorded as such rather than retrofitted, because a table that always claims to
  > have predicted the outcome teaches nothing.
  >
  > | Probe | **Observed outcome (2.1.220)** | **Selected branch** |
  > |---|---|---|
  > | **P1** | **OFF-TABLE.** Inline `stdout` clamped to exactly 30,000 chars (head-truncated), **and** CC separately persists the full output, handing the hook `persistedOutputPath` + `persistedOutputSize`. Neither pre-decided branch was right — it is pre-truncated *and* fully recoverable. | **Ruled (orchestrator): ingest-with-fallback.** Copy the persisted file into the store → `persisted_source: "cc_persisted"`, `full_ref` genuinely means full. Absent/unreadable → store the handed bytes, `source_truncated_upstream: true`, `persisted_source: "hook_payload"`. Single combined stream `raw.out` — **there is no `raw.stderr`** (stderr is folded into stdout on every capture). |
  > | **P2** | Replacement **is** re-processed: persisted + 2 KB preview; **head marker survived, middle and tail did not.** | On-table branch *"replacement is re-truncated"*: **header-first is load-bearing, now on evidence.** 1.6 caps `shaped_output`. |
  > | **P2v** | On a **>30 KB original**, our replacement **applies** and becomes the preview; CC persists the **raw original** (never our replacement); persistence is decided by the **original's pre-hook size**. | **Shaping above 30 KB is alive** — our text is what the model reads. **1.6's real cap is ~2 KB**, not 30,000 chars. Ingest is safe: the persisted file is the raw pre-hook output and is never clobbered. |
  > | **P3** | Third branch confirmed: fires immediately, empty output, **`backgroundTaskId`** present. | Background **out of scope for P1**; detect and passthrough **without writing an empty buffer**. **Correction: the poll tool is `TaskOutput`, not `BashOutput`.** More robustly, **key detection on `tool_response.backgroundTaskId`, not a tool name** — a field cannot drift when upstream renames a tool. |
  > | **P4** | **`if` IS honored** — at **hook-entry** placement; group placement is silently ignored (P0's finding was a schema-placement error). Matching **decomposes** compound, env-prefixed and piped commands. | **Provisionally register WITH `if`.** The accepted coverage loss booked earlier **does not occur** on this version. ⚠️ **The ≥80% corpus-coverage gate is still UNMEASURED** — it needs the frozen 1.1 corpus. Count a compound command as matching if **any** constituent invocation matches. |
  > | **P5** | Non-zero-exit commands **never fire `PostToolUse`** — it is success-only. | **Superseded by P7.** Not "no exit information": the partition is exact, so exit is observable on both paths. |
  > | **P6** | Unique within a session, **stable across `/resume`** (resumed turns append to the same transcript). | `tool_use_id` is the store key and envelope `id`. **Does not relax** 1.3's unconditional collision-safe write rule. |
  > | **P7** *(new)* | **`PostToolUseFailure` fires** with `{tool_name, tool_input, tool_use_id, error, is_interrupt}` and **no `tool_response`**. `updatedToolOutput` **ignored**; `additionalContext` honored. | The failure path is reachable but **append-only** — see the ruling below. **The `exit` gap closes.** |

  > [!important] The P7 consequence that changes the phase's risk profile
  > **Manifold structurally cannot drop a line from a failing command.** The only mutation channel on
  > the failure path *adds*; it cannot remove. Truncation therefore only ever touches **successful**
  > output, and the exact failure mode 1.2 and 1.4e exist to prevent — losing the error line the agent
  > needed from a failing command — **is now impossible by construction rather than by test.**
  >
  > The detector still earns its place, but for a narrower and correctly-named class: **error content
  > inside SUCCESSFUL output** — a failing test inside a zero-exit wrapper, warnings in a build that
  > returned 0, a linter that reports problems and exits clean. §12 criterion 3 is restated to name
  > that class instead of the one that can no longer occur.
  >
  > **`additionalContext` on failures is a net token loss and is NOT used** (1.3). Failures cannot be
  > shrunk (no `updatedToolOutput`) and are already capped at ~10 KB, so a Manifold pointer there
  > strictly adds tokens with no offsetting reduction. Ruled out unless the pointer earns its keep on
  > its own evidence later.
- [ ] **1.0-oh — Overhead re-baseline under PostToolUse-only** **[NEW]** **[C2]**. File: `bench/overhead/postonly-baseline.md`, `bench/overhead/run.ps1`. Acc: hyperfine n≥50 warm, single-hook registration, realistic ~30 KB payload on stdin, three arms — (1) as-is, (2) + Defender exclusion for the binary, (3) + reputation-warmed/signed binary if available; **each arm split into matched vs unmatched commands, since P4 resolved that `if` IS honored** (the unmatched case should be ~0 ms — no spawn at all — and that is the number deciding whether overhead is still a §12 risk); **register both `PostToolUse` and `PostToolUseFailure`, `if` at hook-entry placement**, so the measurement reflects the shipping registration; report mean/median/min per arm and the derived per-Bash-command budget; commit the table. No code change gated on it — it is the number the §12 gate argues against. **Size S.** Deps: —.
- [ ] **1.1 — Corpus freeze + class taxonomy** **[MUT]** (first of the fixture track — anti-p-hack guard). File: `bench/corpus/manifest.json`. Acc: 6 classes (`package-manager-install`, `container-build`, `test-runner-failure`, `vcs-log`, `compiler-build-verbose`, `generic-noisy-other`); **"noisy" numeric** = redundant-line-ratio ≥30% OR raw tokens ≥2000/invocation; corpus from dev shell history; commit `{file, sha256, class, source-command, captured-date, capture-mode}`; CI asserts checksums before any tuning. **v2 change [C3]:** `capture-mode` (`pipe`|`pty`) is mandatory and the "noisy" threshold must be re-derived against **pipe-mode** captures — P0 axis (b) showed TTY-mode assumptions inflated the expected win (npm install = 546 B in pipe mode). A corpus that is majority-PTY silently re-creates the falsified thesis. **v2.1 — P4's coverage gate is already measured and PASSED** (`{cargo, git, docker, npm}` = 4/4 noisy-corpus commands, 100%), so 1.8 registers the success hook WITH `if`. **1.1's remaining duty:** if the corpus grows beyond the four commands measured, **re-run the coverage check and commit the number** — a corpus that expands into unlisted tools quietly drops them below the `if` predicate, and the 80% bar must be re-cleared rather than assumed. **Size S.** Deps: —.
- [ ] **1.2 — Injected-error fixtures + RED assertion harness** **[MUT]** (test-first, committed red). Files: `bench/injected-errors/`, `bench/injected-errors/harness.mjs`, `bench/benign/`. **Harness location corrected: it is `bench/injected-errors/harness.mjs` — Node, driving the real `mfd` binary end-to-end — NOT the `bench/harness/retention.rs` path this task previously named.** Acc: **1.2 delivers fixtures *and* a runnable assertion harness that FAILS with no detector present** — that is the deliverable, and "committed red" is literal. The harness carries a **marked placeholder** where 1.4e plugs the detector in. **Fixture class RE-AIMED by P7:** the failing-command case is now impossible by construction (Manifold cannot remove a line from a `PostToolUseFailure` — the only mutation channel there *adds*), so fixtures built around "a failing pytest whose error must survive" would test a path that cannot break. Aim them at the class that **can** still break: **error content inside SUCCESSFUL (zero-exit) output** — a failing test inside a zero-exit wrapper script, compiler warnings in a build that returned 0, a linter reporting problems and exiting clean, a retry loop whose first attempts failed. Markers early/mid/late in each; benign error-free verbose fixtures the detector must NOT flag. Assertions: 100% marker retention, and a precision computation over the benign set. **The ≥95% precision *bar* is 1.4e's acceptance, not 1.2's** — 1.2 makes the number measurable and the harness red; 1.4e turns it green. A task that could pass with no detector written is not a gate. **Size M.** Deps: 1.1.
- [ ] **1.3 — Buffer store + envelope v0 + redaction + ANSI-defang-as-security + pointer framing; 1.3b forward-compat paper-design** **[MUT]** (was `mfd exec` + envelope; now the L2 store). Files: `crates/protocol/src/{lib.rs, envelope.rs, buf.rs}` (new crate — add to workspace members), `crates/mfd/src/hook/{post.rs, store.rs, redact.rs}`. Acc:
  - **store-before-shape**: raw output → `~/.manifold/buf/<id>/{raw.out, meta.json}` — **a SINGLE combined stream**, because CC folds stderr into stdout and `tool_response.stderr` was empty on every capture (P1/obs.2). Do not create `raw.stderr`; no shaping decision may depend on distinguishing streams. Byte-identical to the stored source (checksum test) **before** any shaping; a failed store write → **shape nothing, passthrough** (dedicated fixture: read-only buf dir, full disk simulated);
  - **persisted-output ingest with fallback (P1 ruling)**: if `tool_response.persistedOutputPath` is present and readable, **copy** it (never move, never modify) into the buffer → `persisted_source: "cc_persisted"`, record the observed `persistedOutputSize`, and `full_ref` genuinely means full; if absent or unreadable, store the handed bytes → `source_truncated_upstream: true`, `persisted_source: "hook_payload"`. **Both branches need tests** — the fallback is what makes depending on an undocumented field acceptable, so it must not be the untested path;
  - **commit-marker ordering (I3)**: content files first, then `meta.json` via temp-file + atomic rename; a directory without a complete `meta.json` is uncommitted and invisible to readers;
  - **collision-safe writes (P6)**: create-new-or-suffix, **never overwrite an existing committed buffer** — unconditional, not gated on the probe;
  - **per-buffer size floor**: default **8 MiB** cap, tail-truncated with a marker and recorded in the envelope, plus a cheap global soft-cap check at write time (full quota/pruning policy is 1.7);
  - **directory permissions**: `~/.manifold/buf` created `0700` on Unix; on Windows the default `%USERPROFILE%` ACLs suffice — assert the Unix mode in a test, document the Windows reasoning in a comment;
  - **background-launch passthrough (P3)**: detect on **`tool_response.backgroundTaskId` presence** — not on a tool name, which can drift — and passthrough **without writing an empty buffer**;
  - **`PostToolUseFailure` handling (P7) — +S on this task**: the failure event has **no `tool_response`**, so there is nothing to shape and nothing to buffer. Write a **META-ONLY store record** (`meta.json`, no `raw.out`) carrying `cmd`, `cwd`, `exit` parsed from `error`'s `Exit code N` first line, `exit_source: "observed"`, and `is_interrupt`. **Emit no replacement** (`updatedToolOutput` is ignored on this event anyway) and **emit no `additionalContext`** — ruled a net token loss, since failures cannot be shrunk and are already capped at ~10 KB. A parse failure on the `Exit code N` string → `exit: null` / `exit_source: "unavailable"`, **never a guess**;
  - envelope v0 per ruling (a): **all 11 fields populated with `exit` OBSERVED on both paths** (success event ⇒ `exit == 0`; failure event ⇒ parsed from `error`), `exit_source: "observed"`, plus optional `persisted_source` / `source_truncated_upstream`, `full_ref = mfd://buf/<tool_use_id>`; conformance test pins the field set and asserts `exit_source == "unavailable"` **never occurs** across the 1.0 probe fixtures; **`duration_ms` carries a doc comment in `envelope.rs` stating it is CC's tool duration, not the child process's** (F2);
  - pointer **header** framing per ruling (b), emitted only when something was shaped;
  - **redaction is READ-time, not write-time (U1)**: curated ~20–40 patterns (secrets-patterns-db/gitleaks-sourced) compiled into ONE `RegexSet` — never the full 1,600-pattern DB on the hot path — applied to the **`updatedToolOutput` replacement**; the stored buffer stays **raw**. Opt-out `MANIFOLD_NO_REDACT=1`, default ON. **Planted-secret fixture asserts all three**: secret ABSENT from the replacement, ABSENT from `manifold_fetch_full` output (1.3-mcp's half), and PRESENT in the stored buffer. The third assertion is deliberate and load-bearing — it is what proves the store is a forensic record and not a second, quieter leak path;
  - README disclosure of the raw local record, with the CC-transcript rationale from ruling (b);
  - malicious OSC-8/title-exfil neutralized (own fixture) — note this now matters *more*, not less: L2 is the only sanitization point left;
  - **1.3b**: sketch P2 `session_id`/`seq`/offsets against the field list, confirm no rename, and confirm the ratified `exit`-widening is the last break.
  **Size L.** Deps: 1.0.
- [ ] **1.3f — Interface + manifest freeze** **[NEW]** — **the gate to Wave 2 dispatch.** Owner: the TRACK PROBE/CONTRACT session, as its **last** step in Wave 1. This task exists because the Wave-2 tracks are only file-disjoint *after* somebody has written the shared scaffolding; without it, three parallel sessions each discover they need to edit the same two manifests. Files: root `Cargo.toml`, `crates/protocol/src/{envelope.rs, buf.rs}`, `crates/shape/{Cargo.toml, src/opts.rs, src/stages/mod.rs}`. Acc, all in **one** commit:
  - root `Cargo.toml` gains `crates/protocol` + `crates/mfd-mcp` as members and `[profile.release.package.mfd-mcp] opt-level = 3`;
  - `crates/protocol/src/{envelope.rs, buf.rs}` — **compiling stubs**: the `Envelope` struct per ruling (a), and `buf` path helpers (directory layout, commit-marker predicate);
  - `crates/shape/src/opts.rs` — `ShapeOpts` / `ShapeProfile` / `ShapedResult` stubs;
  - `crates/shape/src/stages/mod.rs` — declares **all five** stage modules against empty stubs, so no Wave-2 session has to touch it;
  - `crates/shape/Cargo.toml` gains `vte` + `avt` + `memchr` **at freeze time**, not per-stage;
  - `cargo test --workspace` green with the stubs in place.
  **After 1.3f, nobody but the named owner edits any manifest.** Wave-2 tracks touch only their own module files. **Size S.** Deps: 1.3 (envelope shape), 1.0 (P1/P5 branches).
- [ ] **1.3-mcp — MCP recovery server (`mfd-mcp`)** **[NEW]**. Files: `crates/mfd-mcp/{Cargo.toml, src/main.rs, src/tools.rs}`, workspace `[profile.release.package.mfd-mcp] opt-level = 3`. Acc:
  - **`rmcp` pin is task-time evidence, not a roadmap guess:** check the **current major version on crates.io before writing the pin** — the "2.x" figure comes from a research annex and is unconfirmed. Pin an exact version, features `server,macros,transport-io`; stdio transport (`serve(stdio())`); tokio current-thread flavor is sufficient — do not pull the multi-thread runtime;
  - four **read-only** tools over `crates/protocol::buf`: `manifold_fetch_full(id, stream?, offset?, limit_bytes?)`, `manifold_search_output(id, pattern, context_lines?, max_matches?)`, `manifold_tail(id, stream?, lines?)`, `manifold_list_recent(limit?)`;
  - **every tool response is capped in BYTES and paginated.** Default cap **16 KiB** per response (≈4,000 tokens at the ~4 chars/token rule of thumb — state the ratio, don't pretend to count tokens in a no-tokenizer binary), override `MANIFOLD_MCP_MAX_BYTES`, and an explicit `next_offset` continuation hint on every truncated response. Context: CC's own MCP tool-result limit is 25,000 tokens by default (warning at 10,000), configurable via `MAX_MCP_OUTPUT_TOKENS` (cc-verifier: CONFIRMED from docs). **Manifold's cap must sit far below that ceiling** — the platform limit stops a catastrophe, it does not protect the token thesis: a single 25 k-token `fetch_full` would re-inject roughly everything shaping removed and undo the phase. Also set `anthropic/maxResultSizeChars` per tool, but treat it as **best-effort only** — it is a vendor extension and rmcp's support for emitting it is unverified; our own byte cap is the enforcement mechanism;
  - **read-time redaction (U1)**: every tool response passes through the same `RegexSet` as the hook replacement before it leaves the process. The store is raw; nothing raw reaches the model through this server;
  - **commit-marker discipline (I3)**: all four tools skip buffer directories lacking a committed `meta.json`;
  - unknown/expired id → a structured "not found" result, never an error that blocks the agent; the server **never writes** to the store;
  - integration test: shape a >64 KB fixture through `hook post`, then recover it through `manifold_fetch_full` paging and assert byte-identity with the stored buffer (modulo redaction — assert **redacted equivalence**, not raw equality);
  - **concurrent-writer fixture (I3)**: `manifold_list_recent` run against a store containing a simulated half-written buffer directory (content files present, no `meta.json`) returns the committed buffers only, and does not error.
  **Size L.** Deps: **1.3f** (the frozen `crates/protocol::buf` layout + manifests), NOT 1.3's implementation — see the 1.3-mcp gating ruling.
- [ ] **1.4-pre — PTY-escape-fixture capture (shared pre-step)** **[MUT]**. Capture TTY-gated escapes (progress bars/spinners/CR-redraws) **via a real PTY** into the committed fixture location that 1.4a and 1.4b both read. Makes the stress-test #1 rider an explicit atomic step so the two stages never collide writing it. Files: `bench/pty-escapes/`, `bench/pty-escapes/capture/`. **Mechanism, named so this is not a wish (I7):** a throwaway capture script in `bench/pty-escapes/capture/` using **`node-pty`** (node 24 is on the machine); if `node-pty`'s native build is problematic on Windows, fall back to **WSL `script(1)`** capture. Either way the **fixtures are committed** — the script is scaffolding, the bytes are the deliverable. This is **not** `mfd` code and does not touch `mfd exec`, which stays frozen per ruling (a). **Size M** (raised from S: a native-module build with a documented fallback is not an S). Deps: 1.1 (fixture-location convention only — v2 drops the old dep on 1.3).
- [ ] **1.4 — Shaping pipeline, staged risk order** **[=]** (mechanical first, hardest last). Files: `crates/shape/src/stages/*.rs` (`vte` events for the cheap passes; `memchr` scanning; bounded `VecDeque`/ring windows for truncation).
  - [ ] **1.4a** ANSI/OSC strip (dual-purpose shaping+security, S; `vte` `Perform` — NOT bare `strip-ansi-escapes`, which leaves `\r`/cursor semantics unresolved) →
  - [ ] **1.4b** CR/progress collapse via **`avt`** (feed affected region → read back resolved visible text; never hand-reimplement cursor semantics) (M) →
  - [ ] **1.4c** dedup w/ recovery (500 identical → 1+count, M) →
  - [ ] **1.4d** monotonic-compression (increasing → first/last/step; non-monotonic asserted NOT compressed, M) →
  - [ ] **1.4e** error-biased truncation + detector (L, hardest LAST). **Gate: 1.4e's acceptance is turning `bench/injected-errors/harness.mjs` GREEN — 100% retention of error content in SUCCESSFUL output, and ≥95% detector precision.** Concretely: plug the detector into that file's **marked placeholder** (the harness already drives the real `mfd` binary, so nothing needs re-plumbing). (1.2 delivers the harness red; the precision *bar* lives here, where the detector is written.) **P7 lowered this task's production risk substantially**: truncation can only ever touch successful output, so a mistake here cannot swallow a failing command's error. It can still swallow the failing test inside a zero-exit wrapper — which is exactly what the re-aimed 1.2 fixtures now cover. Size stays L: the detector is unchanged, only the blast radius shrank. 1.4a/1.4b fixtures MUST include TTY-gated escapes from 1.4-pre. Deps: 1.3f (interface freeze) + 1.4-pre; 1.4e also 1.2.
  - **v2 note [C3]:** 1.4b's honest expected value dropped — progress redraws are TTY-gated and pipe mode rarely emits them. Build it against the 1.4-pre PTY fixtures so it is *correct* for P2, but do not credit it with pipe-mode token wins it will not deliver. If 1.4b's measured pipe-mode contribution is ~0, that is the expected result, not a failure.
- [ ] **1.5 — Read-only tool-class profile selection** **[RS]** (was: `--json`/`jc` structured profiles — see ruling (c)). Files: `crates/mfd/src/hook/profile.rs`, `crates/shape/src/opts.rs`. Acc: `profile_of(command: &str) -> ShapeProfile` maps a command string to one of the 1.1 classes using the archived tokenizer read-only (ruling (f)); unrecognized → `Generic` (deny-by-default carries over); `ShapeOpts` carries the profile into the pipeline and parameterizes thresholds + per-stage behavior (at minimum: `test-runner-failure` protects the failure-summary region from 1.4e); a table-driven test over ≥30 real command strings from the 1.1 corpus asserts the class; a test asserts no code path in the L2 pipeline constructs a `classify::Decision::Rewrite`. **Size S–M.** Deps: **1.3f** (the `ShapeOpts` freeze).
- [ ] **1.6 — Pipeline orchestrator** **[=]**. File: `crates/shape/src/lib.rs`. Acc: `shape(raw, opts) -> ShapedResult` composes 1.4a–e under the 1.5 profile; per-canonical correct `truncated` flag + under token/byte budget; below-threshold input stays **byte-identical** (the existing P0 passthrough test must keep passing unchanged); **RESOLVED cap (P2/P2v): `shaped_output` is capped at an effective ~2 KB budget for originals above the ~30 KB persistence threshold** — not 30,000 chars. Above that threshold CC wraps our replacement in `<persisted-output>` and shows only `Preview (first 2KB)`, so anything past ~2 KB is cut regardless of what we emit, and the pointer header is already spending part of it. Below the threshold the budget is the normal token/byte budget. A test asserts the cap for both bands.
  **Why this task is not optional — the live gap, measured:** a real `git log -p` session produced `bytes_shaped = 9,642` while the model actually saw **~2 KB** inside CC's wrapper (`probes/results/e2e-1-3-live-validation.json`). Roughly 79% of what the shaper emitted was discarded downstream, and — worse — *the shaper did not know it*, so `bytes_shaped` was reporting a number the model never received. **Enforcing `max_shaped_bytes = 2 KiB` (frozen in `ShapeOpts` at 1.3f) is what closes that gap**, both by making the emitted text fit and by making the reported metric true. An unenforced cap means every token measurement above 30 KB is overstated.
  **`ExitSource` final semantics (fold into the shared types):** `Observed` on **both** paths — success by event partition (a `PostToolUse` arrival *means* exit 0), failure by parsing `Exit code N`. Use **observed-by-partition** phrasing in the doc comment; the `Implied` variant considered earlier is **removed** — it described the same certainty as `Observed` and a second name for one meaning invites drift. `Unavailable` survives for genuinely degraded cases only. **Size M.** Deps: 1.4, 1.5.
- [ ] **1.7 — Kill-switch + fail-open + uninstall production hardening** **[MUT]** (MUST precede dogfooding). Files: `crates/mfd/src/{main.rs, init.rs}`, `crates/mfd/src/hook/post.rs`, **`crates/mfd-mcp/**`** (I9). Acc: re-verify `MANIFOLD_DISABLE=1` vs the real pipeline (hook returns nothing, **and no buffer is written**); force real failures (disk-full buffer, pathological redaction regex, malformed/unknown payload shape, non-UTF-8 output) → all unmodified passthrough; **v2 additions:** (i) store quota + pruning — **oldest-first, with a floor of the N most-recent buffers, never removing an id referenced in the current session** (I3); the per-buffer 8 MiB floor already shipped in 1.3, this is the global policy, (ii) `mfd uninstall` deregisters **both** the hook and the MCP server and is reversible diff-clean, (iii) with the kill-switch on, `mfd-mcp` degrades to empty results rather than erroring. **Ownership note (I9):** this task edits `crates/mfd-mcp/**`, which Wave 2's TRACK MCP owned. That is a real overlap, and it is why 1.7 is **sequential after Wave 2**, not concurrent with it — acknowledged rather than papered over. **Size S–M.** Deps: 1.6, 1.3-mcp.
- [ ] **1.8 — Production installer + distribution** **[MUT]**. Files: `crates/mfd/src/init.rs`, `dist/` (cargo-dist config), `npm/` (wrapper package). Acc: cargo-dist emits the one-line `curl`/`irm` installers + npm wrapper (optionalDependencies **plus** postinstall fallback — belt-and-suspenders vs npm bug #4828) from ONE config, **shipping both `mfd` and `mfd-mcp`**; `mfd init` OS-detect, idempotent merge that registers (i) **BOTH `PostToolUse` and `PostToolUseFailure`** (P7 — they partition Bash outcomes exactly; registering only the first silently loses every failing command) with matcher `Bash`, `command` path using **forward slashes** and no reliance on exec form (P0 live findings — a backslash path silently never fires), **with the `if` predicate at HOOK-ENTRY placement — never on the matcher group, where it is silently ignored** (P4; a test asserts the placement, since the failure mode is invisible). **Coverage RESOLVED: `{Bash(cargo *), Bash(git *), Bash(docker *), Bash(npm *)}` = 4/4 (100%) ≥ 80%, so the success hook ships WITH `if`; `PostToolUseFailure` ships WITHOUT it** (rare events, and an allowlist there would silently drop failure telemetry for unlisted tools). **P4c — emit N SINGLE-RULE hook entries, one per prefix. There is no multi-rule `if` on 2.1.220: an array-valued `if` silently invalidates the ENTIRE settings file (every hook stops, shaping and store both lost, nothing reports it) and a pipe-joined string parses but matches nothing. A test asserts the emitted shape** — this misconfiguration is indistinguishable from "Manifold isn't installed", so it must be caught at build time, not in the field; **background exclusion is keyed on `tool_response.backgroundTaskId`, not on tool names** (P3 — the poll tool on 2.1.220 is `TaskOutput`, not `BashOutput`, and a field cannot drift when upstream renames a tool), asserted by a test so a future edit cannot silently widen the surface; and (ii) the `mfd-mcp` stdio server via **`claude mcp add --scope user`** (→ `~/.claude.json`; project `.mcp.json` rejected — interactive approval + pollutes the user's repos), with **`mfd init` supplying its own idempotence because `claude mcp add` is not idempotent** (re-adding creates numbered duplicates): detect an existing registration via `claude mcp list`/config inspection, then remove-then-add on re-init — with a test that runs `mfd init` twice and asserts exactly one registration; `mfd` on PATH; ships 1.7 uninstall; setup <5 min on macOS/Linux/Windows-PowerShell (3 timed each); uninstall reverts diff-clean; **Windows code-signing (Azure Trusted Signing) wired into the release pipeline** — v2 raises this from "MAY be deferred" to **strongly preferred before dogfood**, because per-spawn Defender latency is now the single largest controllable component of the only remaining hook (§ruling (d)); **re-run 1.0-oh's arm 3 against the signed binary and commit the delta** **[C2]**; **installer documentation MUST carry the untrusted-workspace warning** (see the security note below) — a user installing a hook layer deserves to know that project-local hooks execute before the trust dialog does anything. **Size M–L.** Deps: 1.7.
- [ ] **1.9 — Benchmark harness + paired task-success** **[MUT]** — split into **1.9a / 1.9b**. Files: `bench/harness/`, `bench/tasks/`.
  - [ ] **1.9a task curation** (pure authoring, zero shaping-code dep): pin 5–8 real coding tasks each `{repo@commit, fixed prompt, automatable verification script}` — NOT output samples. **v2:** ≥2 tasks must be ones where the agent needs detail that shaping elides, so the **MCP recovery path is exercised**, not just the shaping path. Deps: — (start at P1 kickoff). **Size S–M.**
  - [ ] **1.9b harness wiring:** shaped-vs-raw gate pass-rate; per-class median (no vanity aggregate); error-retention 100%; detector precision vs 1.2; driven non-interactive (`claude -p … --permission-mode acceptEdits` or Agent SDK); **oracle = verification exit code only, no LLM judge**; N=5 trials/task/condition; gate shaped pass-rate ≥ raw pass-rate, no regression. **v2 additions:** report **net** token effect including MCP recovery calls (a shaped run that triggers three `fetch_full` calls may be a net loss — measure it, do not assume); report the per-command latency cost from 1.0-oh alongside the token win so the §12 decision sees both; **1.9b MUST run under the identical hook + MCP registration `mfd init` emits for production** (U4) — including the `if` predicate if one is registered, since benchmarking an unconditional hook and shipping a filtered one measures a product that does not exist. Register it **directly**, not by invoking the 1.8 installer (see the standing Wave-3 caveat). **Size L** (minus 1.9a). Deps: 1.6, 1.1, 1.3-mcp (NOT 1.7, NOT 1.8).
- [ ] **1.10 — Cross-version recurring job (ongoing)** **[RS]** **[C4]**. File: `bench/verify-cc-versions/`. **v2 re-scope:** the old acceptance ("100% rewrite fidelity on the wrinkle suite") tested L1 and is meaningless now. **The watch list is now largely a list of UNDOCUMENTED behaviors task 1.0 discovered — each would change behavior silently on a CC bump, and several are string or numeric contracts we parse:**
  - `persistedOutputPath` / `persistedOutputSize` still present (the store's `full_ref` fidelity depends on it; absence must fall back, not break)
  - the **30,000-char** inline clamp on `tool_response.stdout`
  - the **~30 KB** persistence trigger and the **2 KB** preview cap inside `<persisted-output>` (1.6's cap is derived from these)
  - **stderr still folded into stdout** (a real second stream would invalidate the single-`raw.out` layout)
  - **`PostToolUse` still success-only**, and **`PostToolUseFailure` still firing** (if the partition breaks, `exit` silently stops being observable)
  - the **`Exit code N`** first-line format in `error` — a string contract the envelope parses
  - **`updatedToolOutput` still ignored on `PostToolUseFailure`** (if it starts being honored, shaping failures becomes possible — and the P7 "cannot drop a failure line" guarantee ends)
  - the **`if` predicate still honored at hook-entry placement** (and still ignored on the group)
  - **still no multi-rule `if` syntax** — specifically, whether an **array-valued `if` still silently invalidates the whole settings file** (the catastrophic mode: all hooks stop, nothing reports it) and whether a **pipe-joined string still parses-but-matches-nothing** (the silent-no-op mode). If a real multi-rule syntax ever lands, `mfd init` can collapse its N single-rule entries into one
  - **`backgroundTaskId`** remaining the background-launch marker, and the poll tool's name
  - persisted-file **retention** (no pruning observed over ~4 weeks, but undocumented — re-check per version)
  - plus the standing P0 items: forward-slash hook paths, whether a true exec form appeared, **is a persistent shell back**, and **are permissions still re-matched post-hook** (the last two would change whether L1 could ever be revived).
  Acc: a `verify-cc-versions` runner vs ≥2 pinned CC binaries cached locally (no hosted CI, dev's own local cred), manual trigger on every CC bump + monthly; **registers the hook and MCP server the same way `mfd init` does, directly — never by invoking the 1.8 installer** (I5, same caveat as 1.9b); results committed per version with the CC version recorded in every row. **Size S recurring.** Deps: 1.6, 1.3-mcp.
- [ ] **1.11 — Dogfood LAST (burn-in)** **[MUT]**. Acc: daily CC 1–2 weeks; bar ≥1 messy real command/class organically; no session-breaking (kill-switch usable); issues → 1.4; track how often the agent actually *uses* the MCP recovery tools — near-zero use is a finding (either shaping is well-tuned or the pointer header is invisible to the model, and those need different fixes); W5 background-vs-detached revisited only if dogfood surfaces real pain (known-thin, not silently solved). **v2 measurement duty (feeds §12 criterion 3b, U3):** over **≥5 real sessions**, record (i) **shaped-command rate** — commands where shaping changed bytes / total Bash commands, (ii) **net session-level token delta** including MCP recovery calls (1.9b's method, applied to real sessions), (iii) **total added latency per session**. **The denominator MUST be read from the session transcript JSONL, never from store buffer counts:** with `if` live the hook never fires for non-allowlisted commands, so the store cannot see them and a store-derived rate would flatter itself toward 100% while most of the session went unshaped. These are the numbers that decide whether the token thesis survives contact with real use, so the one that can be gamed by accident is the one to pin down. **Size M.** Deps: 1.7, 1.9.

**Cut from P1 in v2 (recorded, not forgotten):**
- **`mfd exec` as a product path** — unreachable without L1 (ruling (a)). Survives as a bench-only capture utility.
- **Old 1.5 per-tool `--json`/`jc` structured profiles** — the flag-adding mechanism is gone and P0 axis (b) shows the targets are already small in pipe mode (ruling (c)). Moved to **P4 gate-watch**, dogfood-evidence-gated.
- **The L1 classifier's `Decision::Rewrite` path** — stays archived in-tree with its 58 tests (P0 §Graduates); reused read-only for tokenizing only.

**Still cut from MVP (unchanged from v1):** daemon, VT grid, input-state, diff-since-mark, events, Codex, UI, asciicast.

---

## Parallelization (~4–5d saved — the biggest phase; hold to ~2–3 concurrent tracks)

Tracks are file-disjoint by construction; each is sized for one agent implementer session.

> [!important] 1.0 is DONE — every branch is selected, so nothing below is blocked on a probe
> The tasks that depended on a probe outcome (1.3's store fidelity and `exit` handling, 1.6's
> replacement cap, 1.8's registration, 1.2's fixture class) now have their answers written into
> their acceptance criteria — **including P4's coverage gate, now measured and passed (4/4)**.
> Nothing in the phase is blocked on an unresolved probe. 1.1's only carried-forward duty is to
> re-run the coverage check *if the corpus grows past the four commands measured*.
> Wave 1 therefore starts with the CONTRACT track going straight into 1.3 → 1.3f.

> [!tip] Wave 1 (kickoff — 3 tracks)
> - **TRACK CONTRACT** (critical path): ~~1.0~~ ✅ done → 1.3 → **1.3f**. Files: `crates/protocol/**`, `crates/mfd/src/hook/{post,store,redact}.rs`, then the manifests + stubs in 1.3f. Starts from the selected branches in 1.0's outcome table; the probe fixtures, `contract.rs` and `docs/l2-payload-contract.md` already exist in the probe leg and must be **carried into the main tree** as this track's first act. This session is the **sole owner of every manifest** for the rest of the phase, and **closes Wave 1 by landing 1.3f**.
> - **TRACK FIXTURE:** 1.1 → 1.2 → 1.4-pre, plus 1.9a. Files: `bench/{corpus,injected-errors,benign,tasks,pty-escapes}/`. Fully probe-independent — **starts at the same moment as 1.0, waits for nothing**. Converges only at 1.4e/1.9b.
> - **TRACK OVERHEAD:** 1.0-oh. Files: `bench/overhead/`. Size S. **Ordering note:** the harness scaffold is probe-independent and can be built immediately, but the *reported numbers* depend on probe **P4** — if `if` is honored, the measurement needs both a matched and an unmatched arm. Build the scaffold in parallel; take the final measurements once P4 lands. **If only two sessions are available, fold OVERHEAD into the FIXTURE track**; never into PROBE (it must not compete with the critical path).
> - `bench/pty-escapes/` is disjoint from everything in Wave 2 except 1.4a/1.4b, which *read* it.

> [!tip] Wave 2 (3 tracks) — **dispatch blocks on 1.3f merged**
> **Wave 2 dispatch blocks on 1.3f merged.** Not on 1.3f "in progress", not on a verbal agreement about
> the interface — merged. The tracks below are file-disjoint *only because* 1.3f already created every
> manifest entry, dependency, and stub they would otherwise each have to add. Dispatching early
> re-creates exactly the three-way `Cargo.toml` conflict 1.3f exists to prevent. 1.4-pre must also be
> captured before SHAPE-A starts.
> - **TRACK MCP:** 1.3-mcp, then 1.5. Files: `crates/mfd-mcp/**`, then `crates/mfd/src/hook/profile.rs` + `crates/shape/src/opts.rs`. (1.5 is S–M and touches neither `stages/` nor `mfd-mcp/` — pairing them keeps the track count at three.)
> - **TRACK SHAPE-A:** 1.4a + 1.4b. Files: `crates/shape/src/stages/{ansi.rs, progress.rs}`. Kept together so the shared PTY-escape fixture stays in one session.
> - **TRACK SHAPE-B:** 1.4c + 1.4d. Files: `crates/shape/src/stages/{dedup.rs, monotonic.rs}`.
> - A 4-way 1.4 split saves ~1–1.5d more but four concurrent diffs exceed a solo review budget — **the 2-way split remains the committed default**. 1.4e is EXCLUDED from the fan-out (gated on 1.2, hardest, last).
> - Convergence: 1.4e (serial, alone) → 1.6 orchestrator (needs 1.4 + 1.5).

> [!tip] Wave 3 (after 1.6 — 2 tracks)
> - **TRACK CLI:** 1.7 → 1.8. Files: `crates/mfd/src/{main.rs, init.rs}`, `dist/`, `npm/`.
> - **TRACK BENCH:** 1.9b → 1.10. Files: `bench/harness/`, `bench/verify-cc-versions/`.
> - **Caveat (unchanged, still live):** never let 1.9b invoke the 1.8 installer for convenience — keep it on its own direct hook-wiring, or the dependency silently returns. 1.10 folds into the BENCH track, not its own session.
> - Then 1.11 dogfood (needs 1.7 AND 1.9). No P2 work starts during the burn-in.

**1.3-mcp gating ruling (interface-only — the v2 analogue of v1's 1.5 ruling):** 1.3-mcp is gated on
the **`crates/protocol::buf` layout** (directory shape, file names, `meta.json` = envelope v0), not on
1.3's implementation. `crates/mfd-mcp/` is a different crate (no file conflict) and the server is a
pure *reader* of a layout 1.3 *writes* — a genuine producer/consumer split across a frozen
interface. **The freeze vehicle is task 1.3f** — `buf.rs`'s path helpers + the `Envelope` struct ship
as compiling stubs there, owned by one session, before any fan-out. Then both sides can be developed
and unit-tested against fixture directories independently; the byte-identity integration test at the
end of 1.3-mcp is the convergence point. If the layout must change after the freeze, **1.3f's owner**
changes it and 1.3-mcp re-runs its integration test — do not let the reader shape the writer
mid-flight, and do not let a Wave-2 track edit the frozen crate itself.

**1.5 gating ruling (v2):** 1.5 is gated on the `ShapeOpts` type, not 1.4's implementation, and its
files are disjoint from `stages/`. `ShapeOpts` + `ShapeProfile` + `ShapedResult` are frozen as stubs
**in 1.3f**, which is what lets Wave 2 open at all; routing composes at 1.6 (hence 1.6 Deps 1.4, 1.5).
1.4a's ANSI strip stays scheduled first as a shared primitive.

---

## Security note — untrusted-workspace hooks still execute (found by task 1.0)

**Live-verified on 2.1.220, incidentally, across every probe:** in a workspace the user has **not
trusted**, Claude Code **ignores** `permissions.allow` from a project-local `.claude/settings.json`
— and says so on stderr — **but still executes that same file's hooks.** Every probe ran in an
untrusted scratch project; the permission entries were rejected and the hooks fired anyway.

Whatever the intent, the practical shape is that **a project-local settings file is a
code-execution vector that does not wait for the trust dialog, while the *permission* half of the
same file does.** This is not Manifold's bug and not Manifold's to fix, but it is directly relevant
to a tool whose install story is "register a hook":

- **1.8 acceptance:** installer documentation carries this warning explicitly.
- **`mfd init` never writes project-local config** — the MCP registration is already user-scope
  (`claude mcp add --scope user`), and the hook registration should follow the same rule. Manifold
  must not add one more project-local settings file to the world.

> [!warning] Handoff — needs a risk-register entry, which is outside this file's write scope
> This belongs in `docs/roadmap/risk-register.md` as a new **R13** (upstream trust-boundary
> behavior; likelihood: standing, impact: medium — it shapes the install story and the spec's threat
> model). Recorded here so it is not lost; **someone with write access to the risk register should
> lift it.** Also note that `risk-register.md`'s R1/R7 rows and parallelization entries 5–10 still
> describe v1 task shapes and read stale against v2.

---

## Rollback

`MANIFOLD_DISABLE=1` (graduated from P0, re-verified vs the real pipeline at 1.7) makes the
PostToolUse hook a no-op — no replacement **and no buffer write**. Fail-open is tested against real
failures. `mfd uninstall` removes the hook registration **and** the MCP server registration,
reversible and diff-clean. The full **raw** buffer is recoverable regardless of shaping bugs — a
**data** net distinct from the kill-switch **control** net; both are required, and the data net is
bounded by whatever CC handed the hook (see ruling (b)). The store being raw is deliberate: it is a
local forensic record, and redaction is applied on the way *out* to the model, never on the way in.
Uninstall does not delete `~/.manifold/buf` — removing a user's local record is not a decision an
uninstaller gets to make silently; it prints the path and the command to remove it.

Systemic issue → kill-switch first (immediate), uninstall second (permanent). If the MCP server alone
misbehaves, it can be deregistered without touching the hook: shaping continues, recovery degrades to
"read `~/.manifold/buf/<id>/` by hand" — the two halves are independently disableable **by design**.

---

## Done / runnable (§12 exit criteria — hard gate to P2)

Revised from spec §12 for the L2-only architecture; criterion 2 is rewritten because the thing it
verified (L1 rewrite fidelity) no longer exists.

1. One-line installer (or `npx manifold init` on the npm channel) installs **`mfd` + `mfd-mcp`** and
   `mfd init` completes in <5 min on 3 OS (Windows = native PowerShell, no Git Bash **requirement** —
   noting that CC itself still wraps hooks in bash on Windows, which is CC's dependency, not ours).
2. **L2 + MCP surface re-verified on ≥2 CC versions, 0 failures** (1.10): `updatedToolOutput` applies
   and reaches the model; the PostToolUse payload contract test passes on both; the MCP server
   registers and its tools resolve; the version of each result is recorded. **[C4]**
   **Version policy (F1):** the gate is *the installed version + ≥1 prior pinned version*. A **newer**
   CC release that breaks something mid-phase is recorded as a known gap plus a 1.10 entry — **not a
   gate failure.** Otherwise the phase can never close: upstream ships faster than the gate can be
   re-run, and an unclosable gate is a broken gate, not a rigorous one.
3. Material per-class median token reduction on the **pipe-mode** corpus (report honestly per class —
   v1's blanket ">80% on noisy classes" is retained as the target for genuinely noisy classes only,
   after P0 showed 3 of 5 canonical commands have almost nothing to remove in pipe mode), at **zero
   task-success regression** on paired runs, with **100% retention of error content inside
   SUCCESSFUL output** and detector precision ≥95%. **[C3]**
   **Retention class restated (P7).** The old wording — "100% injected-error retention" — implied
   Manifold might drop a failing command's error. It cannot: failures arrive on `PostToolUseFailure`,
   whose only mutation channel *adds*, so error-biased truncation never touches them. The class that
   remains genuinely at risk, and that this criterion now names, is **error content inside zero-exit
   output**: a failing test in a wrapper script, warnings in a green build, a clean-exiting linter
   reporting problems. Guarding the impossible case while leaving the real one unnamed is how a gate
   passes without protecting anything.
   **Corpus-level wins alone cannot pass the phase — 3b is the anti-vacuous guard.**
3b. **Real-session net effect (U3) — pre-committed now, before any number is known.** Over the ≥5
   dogfood sessions in 1.11: (i) shaped-command rate, (ii) **net session-level token delta including
   MCP recovery calls**, (iii) total added latency per session.
   **Denominator rule — the total-command count MUST come from the session transcripts, not from
   store counts.** With `if` live, the hook does not fire for non-allowlisted commands, so the store
   never sees them; counting buffers would divide by only the commands Manifold already handled and
   report a shaped-command rate approaching 100% no matter how little of the session was actually
   shaped. That is precisely the vacuous pass 3b exists to prevent, so the measurement must read the
   transcript JSONL for the true Bash-command total. **PASS RULE: the net token delta must
   be positive to claim the token thesis.** If it is not, P2 may still be greenlit — but **only** on an
   explicitly-stated *infrastructure* rationale (ANSI sanitization, the buffer store, the `shape`
   crate P2 reuses) written into the §12 gate memo as the acknowledged reason. What this criterion
   forbids is the silent version: quietly passing on corpus medians while the real-session number was
   never computed, or was computed and set aside. A frozen corpus can be made to show almost any
   reduction; five real sessions cannot.
4. **Recovery works end-to-end:** an agent that sees a pointer header can retrieve the elided content
   through `manifold_fetch_full`. **Two distinct assertions, because the store is raw and the MCP path
   is redacted (U1):** (i) **store integrity** — the stored buffer is checksum-identical to its
   source; (ii) **redacted equivalence** — the reassembled MCP output equals the stored buffer with
   the redaction pass applied. Conflating these would either hide a store corruption or demand that
   the recovery path leak secrets. **Both ingest branches must be exercised (P1 ruling):** the
   `cc_persisted` path checksums against CC's persisted file (`full_ref` genuinely full), the
   `hook_payload` fallback checksums against the 30,000-char clamped bytes with
   `source_truncated_upstream: true`. The envelope states which one applied — a recovery guarantee
   whose fidelity varies silently by band is not a guarantee.
5. Dogfooded 1–2 weeks on the developer's real sessions, no session-breaking, kill-switch usable.
6. **The overhead number is published, not hidden** (1.0-oh + 1.8 re-measure): the per-Bash-command
   added latency is committed to the repo alongside the token win from criterion 3, and the go/no-go
   into P2 is taken with both numbers visible. **[C2]**

Plus: envelope conformance test green (including the ratified `exit: null` + `exit_source` widening,
with 1.3b confirming it is the last break); kill-switch / fail-open / uninstall verified for **both**
binaries; store-before-shape and commit-marker ordering tests green; the three-way planted-secret
assertion passes (absent from the replacement, absent from MCP output, **present in the raw store**);
ANSI-defang fixtures pass; store quota, per-buffer floor and pruning verified; `mfd init` run twice
leaves exactly one hook and one MCP registration.
