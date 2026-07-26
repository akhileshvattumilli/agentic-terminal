---
title: "Phase 1 — Headless Shaping Core (MVP), L2-only + MCP"
type: roadmap-phase
phase: 1
revision: v2
status: re-scoped 2026-07-26 per docs/p0-gate.md (NO-GO on L1, GO on L2-only + MCP)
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
  └─ CC's Bash tool executes it itself          ← mfd is NOT in this path any more
       └─ PostToolUse hook fires: mfd hook post
            ├─ reads payload {tool_input.command, tool_response{stdout,stderr,…}, cwd, tool_use_id}
            ├─ WRITES raw stdout/stderr to ~/.manifold/buf/<id>/   (before shaping — always)
            ├─ shapes → returns hookSpecificOutput.updatedToolOutput (whole object, text fields replaced)
            └─ the model sees: pointer header + shaped text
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

**Which envelope v0 fields are obtainable from a PostToolUse payload.** Evidence: the live-captured
fixture `crates/mfd/tests/fixtures/post-payload-sample.json` (CC 2.1.220).

| §6 field | Source | Status |
|---|---|---|
| `v` | constant `0` | ✅ |
| `id` | `tool_use_id` (e.g. `toolu_01PDcvwku5k8Qr47NXWoynDV`) | ✅ present — but `[VERIFY-P6: is tool_use_id unique within a session and stable across /resume? cc-verifier: docs say only that it CORRELATES PreToolUse with PostToolUse; uniqueness and stability are UNDOCUMENTED — settled by probe P6. 1.3's store write is collision-safe either way.]` |
| `cmd` | `tool_input.command` (read-only — allowed; see ruling (f)) | ✅ |
| `cwd` | top-level `cwd` | ✅ |
| **`exit`** | **absent from the payload** | ❌ **not obtainable** |
| `duration_ms` | top-level `duration_ms` (`2354` in the fixture) | ✅ but it is *CC's tool duration*, not the child's — document the difference, do not silently relabel |
| `shaped_output` | computed by `mfd` | ✅ |
| `bytes_raw` / `bytes_shaped` / `truncated` | computed by `mfd` | ✅ |
| `full_ref` | `mfd://buf/<tool_use_id>` | ✅ |

**The `exit` gap is the one real schema casualty, and it is load-bearing** — spec §7 lever 2 is
"exit-code-first envelopes", and P0's own §d oracle was the exit code. The captured fixture is a
*successful* command; whether a **failing** command's payload carries an error signal is unknown.
`[VERIFY-P5: does a non-zero-exit Bash command's PostToolUse payload carry any exit/error field (e.g. error, is_error, exitCode)? cc-verifier Q5: docs do not confirm exit_code in PostToolUse stdin, and the in-repo live fixture (which outranks the docs) shows none — settled by probe P5 in task 1.0.]`
**1.0 answers this with a captured fixture before 1.3 locks the schema.**

**Ruling — the one ratified widening of envelope v0.** `exit` becomes `integer | null`, and a new
optional `exit_source: "observed" | "unavailable" | "inferred"` is added. This is a *break* of the
"11 required fields" conformance pin, not an extension, so it is done **once, now, explicitly, by
ruling** — while the envelope has zero external consumers (spec §6: "internal v0 — publication
deferred") — and then re-frozen. Rationale: the alternatives are worse. A sentinel `exit: -1` lies
to every consumer; dropping the field breaks P2, which *will* have real exit codes from its own
PTY children. Nulling with a provenance tag keeps one schema across both paths and makes the
degradation self-describing. After 1.3, extend-never-break resumes with no further exceptions.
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
content-first, marker-last: `raw.stdout` and `raw.stderr` first, then `meta.json` via
**temp-file + atomic rename**. A buffer directory is "committed" if and only if it contains a
complete `meta.json`. **All four MCP tools skip directories lacking a committed `meta.json`** — this
is what makes concurrent Bash calls safe, since the reader can otherwise observe a half-written
buffer at any instant. Pruning (1.7) is oldest-first, keeps a floor of the N most-recent buffers,
and never removes an id referenced in the current session.

**Honest degradation `[VERIFY-P1: does PostToolUse receive the FULL command output, or output CC has already middle-truncated at ~30 k chars? cc-verifier: INFERRED YES (pre-truncated), not confirmed — settled by probe P1 in task 1.0.]`** —
spec §4 asserts L2 "sees post-truncation output"; cc-verifier's doc review infers the same but
could not confirm it. Design defensively, both branches stated now (and pre-decided in the 1.0
decision table):
- *If full:* `full_ref` means what it says; §12 criterion 4 is a checksum against the child's real output.
- *If pre-truncated:* the store holds **only what the hook was handed**. Then (i) the envelope gains
  optional `source_truncated_upstream: true`, (ii) the pointer header says "recoverable up to CC's
  own truncation", never "full", and (iii) **the "recover the error CC dropped" value proposition
  is dead for P1 and does not return until P2's PTY ownership.** Say so in the README rather than
  shipping a promise the mechanism cannot keep. The MCP tools work identically over either buffer.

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
Rationale: CC middle-truncates long tool results, so a trailing footer is exactly the part most
likely to be eaten — and a pointer the agent never sees is worse than no pointer, because the text
is already gone. `[VERIFY-P2: is updatedToolOutput itself post-processed/re-truncated by CC after replacement? cc-verifier Q2: UNVERIFIED — settled by probe P2 in task 1.0; header-first is the choice that is correct either way.]`
One header per tool call (not one per stream), placed on `stdout`; if `stdout` is empty and only
`stderr` was shaped, it goes on `stderr`. When nothing was shaped, **no header** — byte-identical
passthrough stays the default and is what makes the kill-switch trustworthy.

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
| Defender exclusion / verdict caching / signed binary | the only *certain* remaining lever (~30 ms of mfd's 34 ms is the machine's spawn floor) |
| Hook **`if`** predicate (`"Bash(git *)"` permission-rule syntax) | **CONTESTED — the single biggest potential win.** Documented for PostToolUse hooks on CC v2.1.210+ (cc-verifier, docs); **P0 observed no `if` honored live on 2.1.220** (`bench/overhead/early-findings.md` §3). Re-probed in 1.0 (probe P4) |

**The `if` predicate is the one thing that could change the overhead story qualitatively**, so it is
promoted from a footnote to a probed, branch-decided item. If it works, the hook never spawns for
commands we would not shape anyway, and the ~139 ms stops being unconditional — it becomes a cost
paid only where shaping pays, which is precisely the shape the gate wants. If it does not, the
number below stands. Because the two worlds differ so much, **do not tune anything against the
unconditional number until probe P4 resolves** — see the 1.0 decision table.

**The honest number if `if` does not work: ~139 ms per Bash command, unconditionally, on every
command including the ones we shape nothing on.** No in-hook optimization can recover it — the bash
wrapper spawns before `mfd` executes an instruction. It is *down* from P0's ~300 ms purely because
L1's hook is gone. Do not write "PostToolUse-only halves the cost for unshaped commands" anywhere:
PostToolUse still fires per command. The fast-exit path is still worth having (it bounds the
*variance* and keeps the p99 near the floor), but it must not be sold as the fix.

Consequently **1.0-oh measures this before the pipeline is built** (both arms: with and without a
working `if`, per P4's outcome) and 1.8 re-measures after signing, so the §12 gate weighs a real
number against a real token win rather than a hope. If the re-measure cannot get below ~80 ms, that
is recorded as a known standing cost and the 1.9b benchmark decides whether the token win justifies
it — not a reason to quietly retune thresholds.

---

## Ordered tasks

Legend: **[NEW]** v2 addition · **[MUT]** survives, materially changed · **[=]** survives ~verbatim ·
**[RS]** re-scoped in place · **[CUT]** removed (recorded below the list).

- [ ] **1.0 — Live-probe spike: settle the architecture-decisive unknowns** **[NEW]** — **first, and the only task that gates a branch decision.** Reuses P0's hook + bench infrastructure (`MFD_HOOK_LOG`, the scratch-CC-project method, the 0.5 marker-round-trip technique) — this is a measurement task, not a build task. Files: `crates/mfd/tests/fixtures/post-payload-{failure,interrupted,large,stderr-only,background}.json`, `crates/mfd/tests/contract.rs`, `docs/l2-payload-contract.md`. Run each probe against the installed CC version and **record the version in every result**.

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

  **P4's pre-committed data rule (so nobody re-plans mid-phase):** if `if` is honored, 1.0 also
  measures **what fraction of the frozen 1.1 corpus (noisy classes) the predicate string-matches**.
  **If that coverage is <80%, register WITHOUT `if`** — the unconditional hook stands and ruling (d)
  is unchanged. Skipping the hook on commands we would have shaped is a worse failure than paying
  139 ms on commands we would not have, and the threshold is fixed now so it cannot be negotiated
  downward once someone is attached to the latency win.

  > [!important] Pre-decided branch table — downstream tasks take the selected branch, they do not re-plan
  > The point of pre-deciding is that no probe outcome should send anyone back to the roadmap. Every
  > branch below is already ruled on; 1.0 only records which one is live.
  >
  > | Probe | Outcome | **Pre-decided branch** |
  > |---|---|---|
  > | **P1** | Full output reaches the hook | `full_ref` means what it says. §12 criterion 4 checksums against the child's real output. No further change. |
  > | **P1** | Pre-truncated (expected) | Envelope gains optional `source_truncated_upstream: true`; the pointer header reads "recoverable up to CC's own truncation", **never "full"**; §12 criterion 4 checksums against *what the hook received*; README states plainly that recovering what CC itself dropped waits for P2's PTY ownership. **1.3 implements this branch by default** and drops the flag if P1 says otherwise — building the optimistic branch first would be the expensive mistake. |
  > | **P2** | Replacement passes through intact | Header-first stays (cheap, still correct); no size ceiling needed on the replacement. |
  > | **P2** | Replacement is re-truncated | Header-first is **load-bearing**, not a precaution. 1.6 additionally caps `shaped_output` below the observed threshold so our own replacement is never the thing that gets cut — shaping that gets truncated again is shaping we cannot reason about. |
  > | **P3** | Fires with usable output | Background tasks shape normally; no special case. |
  > | **P3** | Does not fire / empty output | Background output is **out of scope for P1** — documented as a known gap, deferred to P2's monitors (spec §5). Do not build a polling workaround; that is the failure mode P2 exists to fix. |
  > | **P3** | **Fires immediately with a shell id and no output** (real output arrives later via the separate `BashOutput` tool) | Background shaping is **out of scope for P1**, same as above. The matcher **deliberately excludes `BashOutput` and `KillShell`** (documented in 1.8's registration acceptance) — shaping a poll response would fight P2's notify-don't-poll design. `hook post` must **detect the background-launch payload shape and passthrough WITHOUT writing an empty buffer**: a store full of zero-byte buffers would corrupt `list_recent` and the pruning floor. |
  > | **P4** | `if` is honored **and** predicate coverage ≥80% of the noisy corpus | **Register with `if`.** The predicate is a **named-tool prefix allowlist** derived from 1.5's shapeable classes — `Bash(npm *)`, `Bash(git *)`, `Bash(docker *)`, `Bash(pytest *)`, … — because that is the only syntax the permission-rule matcher speaks. **Acknowledged coverage loss, accepted:** compound commands (`cd x && npm i`), env-prefixed commands (`FOO=bar npm test`), and the whole `generic-noisy-other` class never fire the hook and are never shaped. 1.0-oh reports matched vs unmatched (unmatched ≈0 ms); overhead largely stops being a §12 risk. |
  > | **P4** | `if` is honored but coverage <80% | **Register WITHOUT `if`** (the pre-committed data rule above). The latency win is not worth silently abandoning a fifth of the commands the phase exists to shape. |
  > | **P4** | `if` is ignored (P0's live finding) | The unconditional ~139 ms stands; ruling (d) is unchanged; signing + Defender exclusion become the whole mitigation, and §12 criterion 6 (publish the number) is the honesty valve. 1.10 re-probes `if` on every CC bump — a future CC that honors it is a free win. |
  > | **P5** | An exit/error field exists | `exit` is populated, `exit_source: "observed"`; the ratified widening still lands (P2 and other CC versions may lack it) but is never exercised on this path. |
  > | **P5** | No exit information (expected) | `exit: null`, `exit_source: "unavailable"` exactly as ruling (a) specifies. **Do not infer an exit code from stderr content or text heuristics** — a guessed exit code is worse than a null one, because downstream consumers cannot tell it is a guess. |
  > | **P6** | Unique + stable | `tool_use_id` is the store key and envelope `id` as designed. |
  > | **P6** | Not unique, or unstable across `/resume` | The store key gains a disambiguating suffix and `id` records both. **Either way, 1.3's store write is collision-safe by construction** — create-new-or-suffix, **never overwrite an existing committed buffer**. This is not conditional on the probe: silently overwriting one command's recoverable output with another's is the worst failure the store can have, and it costs nothing to prevent. |
- [ ] **1.0-oh — Overhead re-baseline under PostToolUse-only** **[NEW]** **[C2]**. File: `bench/overhead/postonly-baseline.md`, `bench/overhead/run.ps1`. Acc: hyperfine n≥50 warm, single-hook registration, realistic ~30 KB payload on stdin, three arms — (1) as-is, (2) + Defender exclusion for the binary, (3) + reputation-warmed/signed binary if available; **and, if probe P4 showed `if` is honored, each arm split into matched vs unmatched commands** (the unmatched case should be ~0 ms — no spawn at all — which is the number that decides whether overhead is still a §12 risk); report mean/median/min per arm and the derived per-Bash-command budget; commit the table. No code change gated on it — it is the number the §12 gate argues against. **Size S.** Deps: — (scaffold); probe P4 for the final numbers.
- [ ] **1.1 — Corpus freeze + class taxonomy** **[MUT]** (first of the fixture track — anti-p-hack guard). File: `bench/corpus/manifest.json`. Acc: 6 classes (`package-manager-install`, `container-build`, `test-runner-failure`, `vcs-log`, `compiler-build-verbose`, `generic-noisy-other`); **"noisy" numeric** = redundant-line-ratio ≥30% OR raw tokens ≥2000/invocation; corpus from dev shell history; commit `{file, sha256, class, source-command, captured-date, capture-mode}`; CI asserts checksums before any tuning. **v2 change [C3]:** `capture-mode` (`pipe`|`pty`) is mandatory and the "noisy" threshold must be re-derived against **pipe-mode** captures — P0 axis (b) showed TTY-mode assumptions inflated the expected win (npm install = 546 B in pipe mode). A corpus that is majority-PTY silently re-creates the falsified thesis. **Size S.** Deps: —.
- [ ] **1.2 — Injected-error fixtures + RED assertion harness** **[MUT]** (test-first, committed red). Files: `bench/injected-errors/`, `bench/benign/`, `bench/harness/retention.rs`. Acc: **1.2 delivers fixtures *and* a runnable assertion harness that FAILS with no detector present** — that is the deliverable, and "committed red" is literal. Fixtures: known markers early/mid/late in real failing pytest/npm/docker/git; benign error-free verbose fixtures the detector must NOT flag. Assertions: 100% marker retention, and a precision computation over the benign set. **The ≥95% precision *bar* is 1.4e's acceptance, not 1.2's** — 1.2 makes the number measurable and the harness red; 1.4e turns it green. A task that could pass with no detector written is not a gate. **Size M.** Deps: 1.1.
- [ ] **1.3 — Buffer store + envelope v0 + redaction + ANSI-defang-as-security + pointer framing; 1.3b forward-compat paper-design** **[MUT]** (was `mfd exec` + envelope; now the L2 store). Files: `crates/protocol/src/{lib.rs, envelope.rs, buf.rs}` (new crate — add to workspace members), `crates/mfd/src/hook/{post.rs, store.rs, redact.rs}`. Acc:
  - **store-before-shape**: raw `stdout`/`stderr` → `~/.manifold/buf/<id>/{raw.stdout, raw.stderr, meta.json}` byte-identical to what the hook received (checksum test) **before** any shaping; a failed store write → **shape nothing, passthrough** (dedicated fixture: read-only buf dir, full disk simulated);
  - **commit-marker ordering (I3)**: content files first, then `meta.json` via temp-file + atomic rename; a directory without a complete `meta.json` is uncommitted and invisible to readers;
  - **collision-safe writes (P6)**: create-new-or-suffix, **never overwrite an existing committed buffer** — unconditional, not gated on the probe;
  - **per-buffer size floor**: default **8 MiB** cap, tail-truncated with a marker and recorded in the envelope, plus a cheap global soft-cap check at write time (full quota/pruning policy is 1.7);
  - **directory permissions**: `~/.manifold/buf` created `0700` on Unix; on Windows the default `%USERPROFILE%` ACLs suffice — assert the Unix mode in a test, document the Windows reasoning in a comment;
  - **background-launch passthrough (P3)**: detect the background-launch payload shape and passthrough **without writing an empty buffer**;
  - envelope v0 per ruling (a): 10 populated fields + `exit: null` + `exit_source`, `full_ref = mfd://buf/<tool_use_id>`; conformance test pins the field set **and** pins that `exit_source` is `"observed"` only when 1.0 proved a source exists; **`duration_ms` carries a doc comment in `envelope.rs` stating it is CC's tool duration, not the child process's** (F2);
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
  - [ ] **1.4e** error-biased truncation + detector (L, hardest LAST). **Gate (I6): 1.4e's acceptance is turning 1.2's red harness GREEN — 100% injected-error retention and ≥95% detector precision.** (1.2 delivers the harness red; the precision *bar* lives here, where the detector is actually written.) 1.4a/1.4b fixtures MUST include TTY-gated escapes from 1.4-pre. Deps: 1.3f (interface freeze) + 1.4-pre; 1.4e also 1.2.
  - **v2 note [C3]:** 1.4b's honest expected value dropped — progress redraws are TTY-gated and pipe mode rarely emits them. Build it against the 1.4-pre PTY fixtures so it is *correct* for P2, but do not credit it with pipe-mode token wins it will not deliver. If 1.4b's measured pipe-mode contribution is ~0, that is the expected result, not a failure.
- [ ] **1.5 — Read-only tool-class profile selection** **[RS]** (was: `--json`/`jc` structured profiles — see ruling (c)). Files: `crates/mfd/src/hook/profile.rs`, `crates/shape/src/opts.rs`. Acc: `profile_of(command: &str) -> ShapeProfile` maps a command string to one of the 1.1 classes using the archived tokenizer read-only (ruling (f)); unrecognized → `Generic` (deny-by-default carries over); `ShapeOpts` carries the profile into the pipeline and parameterizes thresholds + per-stage behavior (at minimum: `test-runner-failure` protects the failure-summary region from 1.4e); a table-driven test over ≥30 real command strings from the 1.1 corpus asserts the class; a test asserts no code path in the L2 pipeline constructs a `classify::Decision::Rewrite`. **Size S–M.** Deps: **1.3f** (the `ShapeOpts` freeze).
- [ ] **1.6 — Pipeline orchestrator** **[=]**. File: `crates/shape/src/lib.rs`. Acc: `shape(raw, opts) -> ShapedResult` composes 1.4a–e under the 1.5 profile; per-canonical correct `truncated` flag + under token/byte budget; below-threshold input stays **byte-identical** (the existing P0 passthrough test must keep passing unchanged); **if probe P2 showed the replacement is re-truncated**, cap `shaped_output` below the observed threshold so our own replacement is never the thing CC cuts (see the 1.0 branch table). **Size M.** Deps: 1.4, 1.5, and probe P2's outcome (cap only).
- [ ] **1.7 — Kill-switch + fail-open + uninstall production hardening** **[MUT]** (MUST precede dogfooding). Files: `crates/mfd/src/{main.rs, init.rs}`, `crates/mfd/src/hook/post.rs`, **`crates/mfd-mcp/**`** (I9). Acc: re-verify `MANIFOLD_DISABLE=1` vs the real pipeline (hook returns nothing, **and no buffer is written**); force real failures (disk-full buffer, pathological redaction regex, malformed/unknown payload shape, non-UTF-8 output) → all unmodified passthrough; **v2 additions:** (i) store quota + pruning — **oldest-first, with a floor of the N most-recent buffers, never removing an id referenced in the current session** (I3); the per-buffer 8 MiB floor already shipped in 1.3, this is the global policy, (ii) `mfd uninstall` deregisters **both** the hook and the MCP server and is reversible diff-clean, (iii) with the kill-switch on, `mfd-mcp` degrades to empty results rather than erroring. **Ownership note (I9):** this task edits `crates/mfd-mcp/**`, which Wave 2's TRACK MCP owned. That is a real overlap, and it is why 1.7 is **sequential after Wave 2**, not concurrent with it — acknowledged rather than papered over. **Size S–M.** Deps: 1.6, 1.3-mcp.
- [ ] **1.8 — Production installer + distribution** **[MUT]**. Files: `crates/mfd/src/init.rs`, `dist/` (cargo-dist config), `npm/` (wrapper package). Acc: cargo-dist emits the one-line `curl`/`irm` installers + npm wrapper (optionalDependencies **plus** postinstall fallback — belt-and-suspenders vs npm bug #4828) from ONE config, **shipping both `mfd` and `mfd-mcp`**; `mfd init` OS-detect, idempotent merge that registers (i) **only a PostToolUse hook** with matcher `Bash`, `command` path using **forward slashes** and no reliance on exec form (both P0 live findings — a backslash path silently never fires), **plus an `if` predicate (named-tool prefix allowlist) iff probe P4 showed `if` is honored AND corpus coverage ≥80%** (1.0 branch table; otherwise register without one and let 1.10 re-probe on every CC bump), and **the matcher deliberately excludes `BashOutput` and `KillShell`** — background polling is out of P1 scope (I8), and the exclusion is asserted by a test so a future matcher edit cannot silently widen it; and (ii) the `mfd-mcp` stdio server via **`claude mcp add --scope user`** (→ `~/.claude.json`; project `.mcp.json` rejected — interactive approval + pollutes the user's repos), with **`mfd init` supplying its own idempotence because `claude mcp add` is not idempotent** (re-adding creates numbered duplicates): detect an existing registration via `claude mcp list`/config inspection, then remove-then-add on re-init — with a test that runs `mfd init` twice and asserts exactly one registration; `mfd` on PATH; ships 1.7 uninstall; setup <5 min on macOS/Linux/Windows-PowerShell (3 timed each); uninstall reverts diff-clean; **Windows code-signing (Azure Trusted Signing) wired into the release pipeline** — v2 raises this from "MAY be deferred" to **strongly preferred before dogfood**, because per-spawn Defender latency is now the single largest controllable component of the only remaining hook (§ruling (d)); **re-run 1.0-oh's arm 3 against the signed binary and commit the delta** **[C2]**. **Size M–L.** Deps: 1.7.
- [ ] **1.9 — Benchmark harness + paired task-success** **[MUT]** — split into **1.9a / 1.9b**. Files: `bench/harness/`, `bench/tasks/`.
  - [ ] **1.9a task curation** (pure authoring, zero shaping-code dep): pin 5–8 real coding tasks each `{repo@commit, fixed prompt, automatable verification script}` — NOT output samples. **v2:** ≥2 tasks must be ones where the agent needs detail that shaping elides, so the **MCP recovery path is exercised**, not just the shaping path. Deps: — (start at P1 kickoff). **Size S–M.**
  - [ ] **1.9b harness wiring:** shaped-vs-raw gate pass-rate; per-class median (no vanity aggregate); error-retention 100%; detector precision vs 1.2; driven non-interactive (`claude -p … --permission-mode acceptEdits` or Agent SDK); **oracle = verification exit code only, no LLM judge**; N=5 trials/task/condition; gate shaped pass-rate ≥ raw pass-rate, no regression. **v2 additions:** report **net** token effect including MCP recovery calls (a shaped run that triggers three `fetch_full` calls may be a net loss — measure it, do not assume); report the per-command latency cost from 1.0-oh alongside the token win so the §12 decision sees both; **1.9b MUST run under the identical hook + MCP registration `mfd init` emits for production** (U4) — including the `if` predicate if one is registered, since benchmarking an unconditional hook and shipping a filtered one measures a product that does not exist. Register it **directly**, not by invoking the 1.8 installer (see the standing Wave-3 caveat). **Size L** (minus 1.9a). Deps: 1.6, 1.1, 1.3-mcp (NOT 1.7, NOT 1.8).
- [ ] **1.10 — Cross-version recurring job (ongoing)** **[RS]** **[C4]**. File: `bench/verify-cc-versions/`. **v2 re-scope:** the old acceptance ("100% rewrite fidelity on the wrinkle suite") tested L1 and is meaningless now. The new surface is everything P0 found to be version-dependent: (i) does `updatedToolOutput` still apply and survive to the model (marker round-trip, the 0.5 method); (ii) is the PostToolUse payload field set unchanged (run 1.0's `contract.rs` against each version); (iii) does the hook still fire with a forward-slash path / is there now a true exec form or an `if` predicate (either would reopen the overhead axis); (iv) does the MCP registration still load; (v) **is a persistent shell back** and **are permissions still re-matched post-hook** (both would change whether L1 could ever be revived). Acc: a `verify-cc-versions` runner vs ≥2 pinned CC binaries cached locally (no hosted CI, dev's own local cred), manual trigger on every CC bump + monthly; **registers the hook and MCP server the same way `mfd init` does, directly — never by invoking the 1.8 installer** (I5, same caveat as 1.9b); results committed per version with the CC version recorded in every row. **Size S recurring.** Deps: 1.6, 1.3-mcp.
- [ ] **1.11 — Dogfood LAST (burn-in)** **[MUT]**. Acc: daily CC 1–2 weeks; bar ≥1 messy real command/class organically; no session-breaking (kill-switch usable); issues → 1.4; track how often the agent actually *uses* the MCP recovery tools — near-zero use is a finding (either shaping is well-tuned or the pointer header is invisible to the model, and those need different fixes); W5 background-vs-detached revisited only if dogfood surfaces real pain (known-thin, not silently solved). **v2 measurement duty (feeds §12 criterion 3b, U3):** over **≥5 real sessions**, record (i) **shaped-command rate** — commands where shaping changed bytes / total Bash commands, (ii) **net session-level token delta** including MCP recovery calls (1.9b's method, applied to real sessions), (iii) **total added latency per session**. These are the numbers that decide whether the token thesis survives contact with real use. **Size M.** Deps: 1.7, 1.9.

**Cut from P1 in v2 (recorded, not forgotten):**
- **`mfd exec` as a product path** — unreachable without L1 (ruling (a)). Survives as a bench-only capture utility.
- **Old 1.5 per-tool `--json`/`jc` structured profiles** — the flag-adding mechanism is gone and P0 axis (b) shows the targets are already small in pipe mode (ruling (c)). Moved to **P4 gate-watch**, dogfood-evidence-gated.
- **The L1 classifier's `Decision::Rewrite` path** — stays archived in-tree with its 58 tests (P0 §Graduates); reused read-only for tokenizing only.

**Still cut from MVP (unchanged from v1):** daemon, VT grid, input-state, diff-since-mark, events, Codex, UI, asciicast.

---

## Parallelization (~4–5d saved — the biggest phase; hold to ~2–3 concurrent tracks)

Tracks are file-disjoint by construction; each is sized for one agent implementer session.

> [!important] What 1.0 blocks, and what it deliberately does not
> Only **1.3** (which encodes the store's fidelity ceiling and the envelope's `exit` handling),
> **1.6**'s replacement-size cap, and **1.8**'s hook registration depend on a probe outcome.
> Everything else — the corpus freeze, all the fixture work, every shaping stage, the profile
> selector, the orchestrator's composition logic, the MCP server, task curation — is
> **probe-independent and starts immediately**, in parallel with 1.0. A shaping stage does not
> care whether the buffer it was handed was pre-truncated upstream; it shapes what it is given.
> 1.0 is Size S–M and must not become a serial gate on the whole phase.

> [!tip] Wave 1 (kickoff — 3 tracks)
> - **TRACK PROBE/CONTRACT** (critical path): 1.0 → 1.3 → **1.3f**. Files: `crates/mfd/tests/{fixtures,contract.rs}`, `docs/l2-payload-contract.md`, then `crates/protocol/**`, `crates/mfd/src/hook/{post,store,redact}.rs`, and finally the manifests + stubs in 1.3f. 1.0's probes run first because 1.3 is the one task whose *shape* they change; the session continues straight into 1.3 on the selected branch, and **closes Wave 1 by landing 1.3f**. This session is the **sole owner of every manifest** for the rest of the phase.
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
   task-success regression** on paired runs, with **100% injected-error retention** and detector
   precision ≥95%. **[C3]** **Corpus-level wins alone cannot pass the phase — 3b is the anti-vacuous
   guard.**
3b. **Real-session net effect (U3) — pre-committed now, before any number is known.** Over the ≥5
   dogfood sessions in 1.11: (i) shaped-command rate, (ii) **net session-level token delta including
   MCP recovery calls**, (iii) total added latency per session. **PASS RULE: the net token delta must
   be positive to claim the token thesis.** If it is not, P2 may still be greenlit — but **only** on an
   explicitly-stated *infrastructure* rationale (ANSI sanitization, the buffer store, the `shape`
   crate P2 reuses) written into the §12 gate memo as the acknowledged reason. What this criterion
   forbids is the silent version: quietly passing on corpus medians while the real-session number was
   never computed, or was computed and set aside. A frozen corpus can be made to show almost any
   reduction; five real sessions cannot.
4. **Recovery works end-to-end:** an agent that sees a pointer header can retrieve the elided content
   through `manifold_fetch_full`. **Two distinct assertions, because the store is raw and the MCP path
   is redacted (U1):** (i) **store integrity** — the stored buffer is checksum-identical to what the
   hook received; (ii) **redacted equivalence** — the reassembled MCP output equals the stored buffer
   with the redaction pass applied. Conflating these would either hide a store corruption or demand
   that the recovery path leak secrets. State the store's own fidelity explicitly (full child output,
   or "everything CC handed the hook", per the 1.0 P1 finding).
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
