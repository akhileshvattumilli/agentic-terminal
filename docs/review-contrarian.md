# Adversarial Review — Agent-Forward Terminal Spec (contrarian, 2026-07-22)

> Verdict: **RETHINK (re-sequence, don't abandon).** All rulings were folded into Spec v1.0 (see its Appendix A decision log). Preserved verbatim below.

## Steelman
The spec correctly identifies a real, unoccupied seam: today's agents run commands through piped child shells with zero terminal cooperation, and every competitor holds only one shard (shaping OR control OR blocks OR supervision). Fusing structured envelopes + deterministic token-shaping + input-state detection + a unified supervision surface into one PTY-owning layer is a defensible synthesis, and the "MCP+hooks first, works today, no upstream changes" wedge is the right way to get value before owning any pixels. The bet: a shaping/steering layer can cut agent token waste enough to matter, using interception surfaces that already exist.

## Objections

### URGENT

**[U1] The entire data plane rests on emergent model behavior with an explicitly-null fallback, and it's validated too late.**
- Target: §11 "PreToolUse hook can hard-block Bash and reply 'use term_run'… measure compliance rate in the benchmark; fall back to wrapper-shell interception as best-effort only."
- Failure: A PreToolUse deny does not *route* anything — it returns a rejection to the model, which then *chooses* what to do. It may call `term_run`, or rephrase-and-retry Bash (→ block loop that burns tokens, the opposite of the goal), or give up. Compliance is a model behavior that varies by Claude Code version and model version; a silent upstream change can tank it overnight. And here's the trap the spec half-hides: given the settled constraint "unmodified Claude Code" **plus** the spec's own observation that CC's Bash tool never traverses the host PTY (that's why architecture C was rejected), MCP-redirect is not the chosen path — it's the *only* path. The declared fallback is "best-effort only / do NOT design around it," i.e. there is no fallback. So an unmeasured emergent behavior is a single point of failure for the whole product.
- Misses because: The spec treats "measure compliance" as a line item *inside* the multi-week Stage 1 build. By the time you learn the rate, you've built the daemon, shaping engine, and UI on top of it.
- Decider must answer: What is the measured `term_run` compliance rate across ≥2 Claude Code versions, and the *net* token effect including block/retry overhead — measured as a standalone Week-1 spike BEFORE anything else is built? What is the actual plan B if it's <95% or unstable?
- Wrong if: a quick spike shows stable >95% compliance with negligible retry overhead → downgrades to IMPORTANT (ongoing monitoring).

**[U2] Stage 1 is a "boil-the-ocean" MVP that contradicts the spec's own architecture scoring, and "weeks" is not credible for one person.**
- Target: §4 Stage 1 — a cross-platform PTY-owning daemon + headless VT grid + OSC-133 envelopes + per-stream diff offsets + input-state detection + asciicast recording + 6-stage shaping + Haiku tier + 8-tool MCP server + CC hooks + Codex adapter + an Electron supervisor UI with attention rings/notifications/replay, all in "weeks."
- Failure: This bundles *three separate hypotheses* — (a) shaping saves tokens, (b) steering is reliable, (c) supervision is valuable — into one milestone. §4's own scoring picks **D (MCP+hooks, headless)** as the winner and flags D's headlessness as a *limitation*; but for MVP validation, headless is a *feature* (no UI to build). Stage 1 then re-imports the lower-scoring C (daemon PTY ownership) and B (supervisor UI) scope anyway. The spec's own analysis argues for a leaner first cut than the spec's own Stage 1.
- Decider must answer: Can Stage 1 be cut to the two riskiest bets only — headless `term_run` + deterministic shaping + CC hook + the benchmark harness — with daemon persistence, the supervisor UI, asciicast, diff-since-mark, event background-monitoring, and the Codex adapter pushed to Stage 1b? (Note: needs-input detection scoped to "canonical wedge cases" in §10.4 is tractable; the *general* input-state signal §5 calls "verified unmet" is not — don't let the MVP wander from the former to the latter.)
- Wrong if: the dev has already prototyped these pieces / "weeks" is loose shorthand for a quarter.

### IMPORTANT

**[I1] The ≥70% exit criterion is under-specified, self-graded, and measures the wrong thing.**
- Target: §10.3 "≥70% token reduction on a published benchmark corpus… with zero lost error lines."
- Why it matters: (1) The corpus is author-chosen and includes the noisiest cases (npm install, docker build) where ANSI/CR stripping trivially hits >90% (the 54KB→27B case is 99.9%) — 70% aggregate is an artifact of corpus selection, not a real bar. No weighting, tokenizer, or mean/median/aggregate method is specified → non-falsifiable. (2) "Zero lost error lines" assumes error-line identification is solved — but that's exactly the hard sub-problem the Haiku tier exists for; you can't guarantee "zero lost" for a class you can't reliably detect. (3) Most important: the criterion counts tokens but omits **task success**, which §12 admits is the thing that matters. You can hit 70% by truncating harder while quietly degrading completion.
- Decider must answer: Will the exit criterion be reframed as "≥X% reduction **at no task-success regression** on a frequency-weighted corpus, with the token-counting method and tokenizer fixed"? And who, if anyone besides the author, blesses the corpus?

**[I2] Publishing "ATP" + a conformance suite is premature ceremony for v1, and the "open-protocol moat" doesn't fit a solo project.**
- Target: §5 "Publish the spec + a conformance suite"; §9 "Moat: the open substrate (ATP…) that other UIs adopt."
- Why it matters: A protocol has zero value without adopters, and an open-standard moat requires critical mass a solo side-project will not reach against Warp/VS Code/Microsoft. Standardizing the envelope shape *before* you've shaped real output at scale locks in v1 mistakes and creates a compatibility/conformance burden with no upside. Note the internal tension that actually helps you: §5 elevates ATP as foundational, but §10 (the real MVP gate) never mentions it — so ATP is *already* de facto deferred. The risk is the "moat = protocol" narrative creating pressure to over-invest early. Build the internal envelope; don't brand/publish/conformance-test it until Stage 2, as the roadmap already implies.
- Decider must answer: Is the moat the working product + efficiency data (build now, standardize later) or the protocol itself (in which case, why lock the shape before you have usage data)?

**[I3] Rust-vs-Node is not a deferrable open question — it gates Stage 1's core and is being decided by omission.**
- Target: §12 "Implementation language… Leaning Rust core + TS supervisor, but Node-first MVP is defensible."
- Why it matters: The headless VT library (xterm.js-headless vs wezterm-term/alacritty_terminal) is baked into `manifoldd` — the daemon *is* Stage 1's hard part. "Rust core + TS supervisor" makes it sound splittable, but the core is precisely where the language choice can't be swapped later without a rewrite of the envelope-anchoring/offset/shaping engine. You must pick before line 1; parking it in "open questions for design phases" understates that the roadmap cannot start until it's resolved. Also weight the dev's actual fluency: nothing in the project history suggests Rust is a shipping language for this developer (C#/.NET/VB/COBOL/TS). "Learn Rust while building a PTY-owning VT daemon" is a hidden schedule risk.
- Decider must answer: Decide the core language now, explicitly weighting your own Rust fluency vs. Node speed/distribution — is this a Rust project or a Node project?

**[I4] The "quantified stakes" likely overclaim what an MCP tool can control.**
- Target: §3 principle 3 "Append-only context… enforced by design"; §6 lever 2 "10× on the whole prefix"; §6 stakes "cache-miss lever… lingering-in-context multiplier… attacks all three at once."
- Why it matters: As an MCP tool, Manifold provides tool *results*; it does not make the Anthropic API call or set cache_control breakpoints — Claude Code owns context management, compaction, and cache discipline. Tool results are naturally append-only, but CC already does that; the real cache-miss drivers (compaction, file edits, TODO churn) are host-controlled and untouchable from an MCP tool. So the 10× cache lever is largely not yours, and the "lingering multiplier" is mostly downstream of the *same* size win (lever 1) — presenting them as three independent additive levers double-counts the savings. The dollar stakes should rest on the one lever you genuinely own: raw-output shaping.
- Decider must answer: Which token levers does an MCP-tool-shaped Manifold *actually* control vs. merely benefit from because CC does the work? Restate the $ stakes on owned levers only.

### CONSIDER

**[C1] The real competitive threat is the platform owners, not Warp/cmux.** §9 benchmarks against app-shells, but the redirect *hack* exists only because Claude Code/Codex don't cooperate with the terminal today. Anthropic and Microsoft ("Intelligent Terminal consumes ACP," per §5) are actively moving into exactly this space; first-party structured-terminal support would obviate the whole redirect layer. The positioning section has no answer for "what if the agent vendor ships this natively." Question: what survives if CC adds native structured command I/O in 12 months?

**[C2] Solo maintenance treadmill.** `term_run` must forever shadow CC's Bash tool feature surface (background tasks, timeouts, sandbox contract) across two agents — every CC Bash upgrade is catch-up work or a capability regression for users. Combined with a daemon + VT lib + Electron UI + protocol + conformance suite + benchmark, this is a team's surface area for one person. Reinforces cutting Stage 1 hard (U2).

**[C3] Benchmark-as-moat is self-graded.** Using the same author-published benchmark as (a) your go/no-go gate and (b) your market-framing "moat" invites teaching-to-the-test and is discounted by everyone as vendor marketing. Keep TermEff an internal dev tool; don't oversell "owning the metric."

### FOOD-FOR-THOUGHT

**[F1] Hard-blocking *all* Bash may break CC's legitimate internal Bash use** (git, file inspection, sandboxed exec) that `term_run` doesn't replicate — you may need command *classification*, which reintroduces a leak/coverage problem. Worth a scoping story before committing to "hard-block."

**[F2] "Lossless-for-decision" is an undecidable absolute** — you can't prove you kept every byte the model needed without knowing what it needed. Frame it honestly as a heuristic with a full-buffer fetch fallback (which the spec already has), not a guarantee.

## Strongest Single Objection
**U1.** Given "unmodified Claude Code" + CC's Bash not traversing the host PTY, MCP-redirect via a hard-block hook is the *only* interception path, its reliability is an unmeasured emergent model behavior, and the declared fallback is explicitly null. Everything else in Stage 1 is built on top of it. Measure this compliance rate (and its net token cost including retries) as an isolated Week-1 gate before writing another line — it can kill or redirect the whole project for the cost of a day.

## Verdict
**RETHINK (re-sequence, don't abandon).** The thesis is sound and the wedge is right, but the plan as written commits weeks of daemon/UI/protocol build on top of an unvalidated foundation (U1) inside an over-scoped first milestone that contradicts its own architecture scoring (U2). Reorder: (1) Week-1 steering+shaping spike as a go/no-go gate; (2) cut Stage 1 to headless `term_run` + deterministic shaping + hook + a properly-specified benchmark (I1); (3) decide the core language now (I3); (4) defer ATP branding/conformance (I2) and the supervisor UI to Stage 1b. Answer I1–I4 before this becomes roadmap input.

---

*Resolution note (added by the orchestrator): U1 was subsequently upgraded by direct verification — Claude Code's documented `PreToolUse hookSpecificOutput.updatedInput` (input rewrite, Bash included) and `PostToolUse hookSpecificOutput.updatedToolOutput` (output replacement) make steering deterministic rather than emergent; the risk re-scoped to rewrite fidelity (persistent-shell semantics), gated by the Phase 0 wrinkle suite. All other rulings: see Spec v1.0 Appendix A.*

*Update 2026-07-24 (I3 superseded): the owner re-opened the language decision with an explicit directive — 100% priority on runtime efficiency + lightweight footprint over shipping fluency. Re-researched (3 cited legs); §10 re-decided to a Rust core (hook cold-start dominates the latency gate: ~0.5 ms Rust init vs ~50–120 ms Node, paid twice per command, worst on Windows). I3's fluency-weighting was thus overridden by the decider, and the fluency concern was preserved as a named risk (spec §13 / risk register R11) rather than discarded. See Spec v1.1 §10.*
