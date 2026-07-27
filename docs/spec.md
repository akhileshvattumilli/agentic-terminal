# Agent-Forward Terminal — Product Spec v1.1

Codename: **Manifold** (placeholder — a layer many agent sessions flow through and get shaped by).
Date: 2026-07-22. Synthesized from 5 parallel research legs (landscape, agent-mechanics, protocols, efficiency, architecture), stress-tested by an adversarial review (verdict: re-sequence, don't abandon — all rulings folded in; see Appendix A), with the load-bearing hook capability independently verified against current Claude Code docs.
**v1.1 (2026-07-24):** tech stack re-decided to a **Rust core** under an owner efficiency mandate (100% priority on runtime efficiency + lightweight footprint, macOS + Windows first-class), backed by 3 new cited research legs (core stack, latency/distribution, MCP/text-processing). Changed: §5 (stack callouts), §10 (rewritten), §12.1, §13 (2 new risks), §14, Appendix A I3. Roadmap file paths re-mapped to a cargo workspace.

---

## 1. Vision & thesis

Build the terminal layer that treats the AI coding agent as its **primary user** — not a terminal with an AI chat bolted on. Today's agents (Claude Code, Codex CLI) run commands through **piped child shells with no terminal cooperation**: raw ANSI/`\r` redraw spam reaches the model, exit codes are inferred from prose, interactive prompts wedge sessions with no signal, background tasks are polled wastefully, and the human's terminal never sees the agent's real command I/O.

**The verified whitespace (nobody occupies this):** one layer that combines —
1. **Structured command-result envelopes** (Warp's Block concept, but open — Warp ships it closed),
2. **Deterministic token shaping at the source** (measured: 54 KB progress spam → 27 bytes; ~89% of agent tokens are CLI noise),
3. **Event-driven lifecycle** (notify-on-change; kills the documented ~1M-token background-polling failure class),
4. **Authoritative "process is awaiting input" detection** (the #1 reliability cliff for remote/unattended agents),
5. **A unified supervision surface** (the human finally sees the agent's actual command I/O, live, across N parallel agents),
6. **Security sanitization** (defang ANSI prompt-injection against agents — documented, unaddressed attack class).

Existing players each hold one shard: RTK (shaping, but a bolt-on hook with no session model), tmux MCPs (control, no shaping), Warp (blocks, closed + ADE identity + accounts), cmux/agent-terminal (supervision presentation, macOS-only, no data plane), VS Code OSC 633 (structured state, feeds only its own editor). **No one owns the combination. The combination is the product.**

## 2. What it is NOT
- Not an AI chat in a terminal (Wave, iTerm2-AI — explicitly rejected category).
- Not an IDE/ADE (Warp's identity creep invited IDE competition; we own the terminal/host layer).
- Not a fork of anyone's emulator (embed libraries; never fork).
- Not cloud-first: local-first, BYO agent, no accounts, telemetry opt-in only (Warp/iTerm2 backlash lessons).
- Not a replacement for Claude Code's Bash tool — we **wrap and shape** it, we don't fight it (see §5).

## 3. Product principles
1. **The agent is a first-class client.** Every capability is designed machine-first, then rendered for humans.
2. **Never send the model a byte it doesn't need; never lose a byte it does.** Shaping is a *heuristic with a guarantee-shaped escape hatch*: the full transcript is always retained on disk and fetchable by handle; the default view is compact. ("Lossless-for-decision" is aspirational, not provable — the fetch fallback is the honest contract.)
3. **Own your levers; don't claim the host's.** We control output shaping at the source. Prompt-cache health and context hygiene belong to the agent harness — our results are naturally append-only and small, which *helps* the host's caching, but we do not claim that lever as ours.
4. **Works today with unmodified Claude Code and Codex CLI.** Documented surfaces only: hooks, MCP, config. Nothing undocumented is load-bearing.
5. **Internal schema first, protocol later.** The envelope is a versioned internal JSON schema from day 1; public spec/branding/conformance only when there is external adoption interest (explicit gate).
6. **Agent features strictly additive.** A human using the eventual terminal as a plain terminal pays zero cost.

## 4. Steering & interception — the verified foundation

How commands actually flow through Manifold, using **documented, verified** Claude Code hook capabilities (no dependence on emergent model behavior):

- **L1 — Selective command rewrite (primary).** A `PreToolUse` hook on Bash returns `hookSpecificOutput.updatedInput`, rewriting shapeable leaf commands (npm/pip/cargo/docker/pytest/git/…, per command profiles) to route through our executor: `npm install` → `mfd exec -- npm install`. Verified documented; works for Bash; the modified input is what executes; RTK proves the pattern in production. **Deterministic — the model makes no routing choice.**
- **L2 — Output replacement (coverage backstop).** A `PostToolUse` hook returns `hookSpecificOutput.updatedToolOutput`, shaping the output of anything L1 didn't wrap. Verified documented. Limitation: it sees post-truncation output, so it can't recover errors CC's 30k middle-truncation already dropped — which is why L1 (owning execution, full-buffer retention) is primary.
- **L3 — MCP tools (net-new capabilities only).** `term_events`, `term_sessions`, `term_output(since)`, `term_answer`, `term_screen` — capabilities Bash can't express. Additive; never a Bash replacement; no hard-blocking.

**Known wrinkles (Phase 0 spike must clear these):**
- CC's Bash tool runs a **persistent shell** (cwd/env persist across calls). Wrapping must be selective: shell built-ins, `cd`, `export`, compound state-changing commands pass through untouched; only shapeable leaf commands get rewritten. Alternative rewrite shape to evaluate: `<cmd> 2>&1 | mfd shape --exit ${PIPESTATUS[0]}` (execution stays in the persistent shell).
- Permission prompts show the user's **original** command; the rewrite applies after approval. Fine for a transparent wrapper, but it's a trust obligation on `mfd` itself — document it.
- Hook `if`-condition parsing for Bash is best-effort — routing logic lives in our hook script, not in hook config conditions.
- Codex CLI has no hooks equivalent → Codex support arrives at Phase 2 via MCP + config.toml, with L2-style shaping only where its surfaces allow.

## 5. Architecture — re-sequenced phases (post-stress-test)

Research scoring picked **D (MCP+hooks, 30) > C (middleware, 25) > B (fork, 23) > A (scratch, 16)** — and the stress-test correctly noted that for validation, D's headlessness is a *feature*. Phases are cut so each validates one hypothesis before the next spends on it:

### Phase 0 — Steering + shaping spike (≈1 week) — GO/NO-GO GATE
Minimal `mfd` CLI + PreToolUse rewrite hook + PostToolUse backstop. No daemon, no VT lib, no UI.
**Measures:** rewrite fidelity across the wrinkle cases (cd/env persistence, pipes, quoting, background flags, timeouts); net token effect on 5 canonical commands (npm install, pytest failure, docker build, git log, verbose build); overhead added per command.
**Gate:** fidelity failures = 0 on the wrinkle suite; net token reduction clearly positive; no broken agent runs. If the gate fails → re-architect around L2-only + MCP-native tools before any further spend.

### Phase 1 — Headless shaping core (the true MVP)
- `mfd exec`: owns child execution (pipe-based; PTY comes later), retains full buffer to disk, emits **envelope v0** `{id, cmd, cwd, exit, duration_ms, shaped_output, truncated, full_ref}`.
- **Deterministic shaping pipeline:** ANSI strip → CR/progress collapse → repeated-line dedup → monotonic-sequence compression → error-biased head/tail truncation → prefer `--json`/`jc` structured forms where profiled. (No LLM tier in MVP — 3 of 4 benchmarked classes need zero LLM.)
- Hook package + installer: one command, <5 min. Primary: dependency-free one-line installer (`curl`/`irm`, cargo-dist-generated — mirrors Claude Code's own native install; Node/npx can no longer be assumed present). Parallel npm channel preserves `npx manifold init` (esbuild-pattern platform binaries: optionalDependencies + postinstall fallback). Hooks registered in **exec form** (`args` set — no per-command shell spawn on Windows) with matcher + `if` predicates so the binary only spawns on shapeable commands.
- **Benchmark harness (internal gate, not marketing):** pre-registered, frequency-weighted corpus; fixed tokenizer (Anthropic count_tokens); per-class medians (no vanity aggregate); paired task-success runs (agent completes the same task with/without Manifold); error-retention verified by fixtures with injected known errors that must survive shaping.
- Cut from MVP (deliberately): daemon persistence, VT grid, input-state detection, diff-since-mark, events, Codex, UI, asciicast.

### Phase 2 — Session daemon (PTY ownership begins)
- `manifoldd`: PTY-owning sessions (`portable-pty`; ConPTY-only on Win11); headless VT grid (**`wezterm-term` + `termwiz`** primary, `alacritty_terminal` crates.io fallback — 1-day bake-off decides at task 2.5; see §10); OSC 133-anchored envelopes; per-stream offsets → **diff-since-mark** reads; **input-state signal** (running / awaiting-input / at-prompt) — the canonical wedge cases first (password, y/N, pager), generalized later; background process monitors with **event notifications** (notify-don't-poll) via L3 MCP tools; asciicast v3 transcripts; **Codex adapter** (config.toml MCP).

### Phase 3 — Supervisor UI
- Browser app served by `manifoldd` over localhost (TypeScript + xterm.js — the one place TS remains; **no Electron**; a Tauri v2 native wrapper is an optional later gate, ~3–15 MB installers vs Electron's 80–150 MB): N-session grid, per-session state (running / needs-input / done / failed), branch/cwd/ports, attention rings, jump-to-unread (cmux-validated primitives); live view of the agent's REAL I/O with human intervention (type into the PTY, answer the stuck prompt, kill); replay from asciicast; worktree-per-agent awareness.

### Phase 4 — Transport, remote, protocol (each gated)
- Session persistence (VT-state-based, not byte piping); multi-client attach; mosh-SSP-style state-diff sync for SSH/phone supervision.
- **Protocol publication gate:** publish "ATP" (spec + conformance) only on evidence of external adoption interest; otherwise the schema stays internal and versioned.
- **Native face gate (former Stage 3):** libghostty-vt embed (embed like WebKit, never fork) only when the brain has proven adoption AND libghostty embeddable rendering matures cross-platform.

## 6. Envelope schema (internal v0 — publication deferred)
```json
{
  "v": 0,
  "id": "cmd_01H...",
  "cmd": "npm install",
  "cwd": "/repo",
  "exit": 0,
  "duration_ms": 8100,
  "shaped_output": "added 214 packages, 3 deprecations, 0 vulnerabilities",
  "bytes_raw": 54000,
  "bytes_shaped": 61,
  "truncated": false,
  "full_ref": "mfd://buf/cmd_01H..."
}
```
Substrate alignment (so Phase 2+ interoperates instead of reinventing): anchor on **OSC 133 A/B/C/D**; adopt **DA/XTVERSION** capability queries, **in-band resize mode 2048** (Windows has no SIGWINCH), **asciicast v3** transcripts, OSC 52/8 with correct tmux DCS passthrough. Open-standardize OSC 633's `E`/`P` semantics (exact command line, cwd/props) *if/when* the protocol gate opens. The three genuinely-new primitives remain: result envelope, diff-since-mark, input-state signal.

## 7. Token-efficiency levers — owned vs downstream
**Owned (we control):**
1. Deterministic cleanup at source (ANSI/CR/dedup/seq) — measured 54 KB→27 B class wins; free.
2. Exit-code-first envelopes — often the only bit the agent needs.
3. Error-biased truncation with full-buffer fetch — kills re-runs from lost error lines (CC's middle-truncation provably drops errors).
4. Structured/JSON preference (`jc`, native `--json`) per command profile.
5. (Phase 2) Diff-since-mark reads; notify-don't-poll events; screen-snapshot semantics for TUIs.
6. (Later, gated) Conditional small-model summarization above threshold; read-only command caching.

**Downstream (host realizes them because our results are smaller/append-only — we don't claim them):** prompt-cache health, lingering-context multiplier relief, compaction pressure. Honest stakes: raw-output shaping alone is worth **$50–200 per ~1,000 mixed Opus commands** (research estimate, conservative); downstream effects add more but belong to the host's accounting.

## 8. Supervision UX (Phase 3 — summarized)
The human's questions, answered at a glance: *Which of my N agents needs me? What is it stuck on? What did it actually run?* Grid + attention states + one-click drill-in to real I/O + replay. Intervention is first-class: answer the prompt, type into the session, kill the process.

## 9. Security
- **Sanitize by default:** strip/defang ANSI escapes in anything surfaced to the agent (documented prompt-injection + DNS-exfil vector; dual-purpose with shaping).
- Secret-redaction pass on envelopes (opt-out), leveraging L2 `updatedToolOutput` for non-wrapped commands.
- Wrapper trust: `mfd` executes what the user approved — rewrite is transparency-preserving by policy (never alters the command semantics, only the transport); transcript shows the actual executed command.
- Approval gates pluggable at the envelope layer (humanlayer-style, terminal-native) — later phase.
- No network by default; BYO keys for any optional LLM tier.

## 10. Tech stack — DECIDED (re-decided 2026-07-24, owner efficiency mandate)
**Rust core; TypeScript survives only in the browser UI.** The v1.0 Node/TS decision weighted the developer's shipping fluency (Appendix A, I3); the owner overrode it on 2026-07-24 — *100% priority on runtime efficiency and lightweight footprint, macOS + Windows first-class, lightweight setup*. Re-researched with 3 cited legs (core stack, latency/distribution, MCP/text-processing — see research annexes). The measured case:

- **Hook cold-start IS the overhead budget.** Hooks spawn a new process on **every** Bash call, twice (PreToolUse + PostToolUse). The work inside (~30 KB JSON parse + string transform) is ~0.1 ms; process spawn + runtime init is essentially the entire cost. Rust runtime init ≈0.5 ms (~1–16 ms end-to-end) vs Node ≈50–120 ms — and Windows process creation is >20× slower than Linux and Defender-sensitive, so the interpreter penalty lands hardest on the primary dev machine. Two documented amplifiers, both mandatory: hooks registered in **exec form** (`args` set — otherwise CC spawns Git Bash/PowerShell per invocation on Windows) and **matcher + `if` predicates** so non-shapeable commands never spawn the hook at all.
- **The Rust ecosystem is verified ready at every layer:** `portable-pty` (WezTerm's cross-platform PTY crate; ConPTY-only on Win11, winpty dropped); `wezterm-term`+`termwiz` for the headless VT grid (git-dep, pin a rev; `alacritty_terminal` is the crates.io fallback — final pick via a 1-day bake-off at P2 task 2.5; **avoid `vt100`** — shpool is abandoning it over structural memory usage); asciinema's `avt` for progress-collapse/final-visible-text in the shaper; `vte` + `memchr` for the cheap deterministic passes; official `rmcp` MCP SDK (v2.x pinned; ~3.45M dl/mo; stdio first-class, macro tool defs); `interprocess` for daemon↔client IPC (UDS + Windows named pipes); `tokio` in the daemon only. Direct architectural precedents: `wezterm-mux-server` (headless emulation server) and `shpool` (lightweight daemon-owned sessions).
- **Two binaries.** `mfd` (CLI + hooks + shaping pipeline; **no tokio**; size profile `opt-level="z", lto=true, codegen-units=1, panic="abort", strip=true` → single-digit-MB binary, sub-ms init) and `manifoldd` (Phase 2 daemon; tokio multi-thread; `opt-level=3` for throughput). Shaping lives in a shared `shape` lib crate — a pure `shape(buffer) -> ShapedResult` function both binaries call.
- **Shaping stays engine-consistent across phases:** the pipeline uses `avt` for CR/cursor-collapse in *all* phases; the P2 daemon's VT grid serves screen/input-state/replay, never replaces the shaper — preserving the cross-phase invariant that `shape(buffer)` re-runs unmodified.
- **Distribution (lightweight-first):** one cargo-dist config emits everything. Primary: dependency-free one-line installer (`curl … | bash` / `irm … | iex`) — the same gesture Claude Code's own recommended native install uses (npx no longer assumable). Parallel: npm wrapper package (optionalDependencies **plus** postinstall fallback — the Sentry/esbuild belt-and-suspenders against npm bug #4828) keeping `npx manifold init`. Convenience: Homebrew tap + Scoop/winget. Windows binaries code-signed (Azure Trusted Signing, ~$120/yr) — removes SmartScreen friction *and* reduces per-spawn Defender scan latency exactly where the gate lives.
- **UI:** the P3 supervisor is a browser app (TS + xterm.js) served by `manifoldd` over localhost — zero additional native binary. Tauri v2 is the optional native wrapper if dogfooding demands one; Electron is off the table.
- **Named cost (honest, accepted by owner directive):** the developer has no Rust history. Mitigations (§13, R11): every hard subsystem is a mature crate (nothing VT-shaped is hand-rolled); development is agent-assisted; and Phase 0 doubles as the Rust-feasibility gate — if the spike can't ship in Rust inside its box for language reasons, that is NO-GO signal, not something to push through.

## 11. Competitive positioning & the platform-owner risk
- **vs Warp:** open + local-first + terminal-layer identity vs closed blocks + ADE + accounts.
- **vs cmux/agent-terminal/Pane:** cross-platform data plane (shaping, envelopes, input-state), not just presentation.
- **vs RTK/tmux-MCPs:** owns execution + lifecycle + (later) sessions, not a stateless bolt-on or a raw pane dump.
- **Platform-owner risk (named, accepted):** Anthropic or Microsoft may ship native structured terminal I/O, obviating the rewrite layer. What survives: the supervision surface, cross-agent portability, the shaping profiles, and the benchmark data — and as a solo, local-first project the worst case is "remains an excellent personal tool while the ecosystem catches up to the thesis." This risk is a reason to ship the wedge fast, not to not build.
- **Benchmark stance:** the corpus/harness is an internal go/no-go instrument first; publish results as data/blog material, not as a claimed industry metric.

## 12. MVP exit criteria (Phase 1 gate, post-stress-test)
1. One-line installer (`irm`/`curl`) — or `npx manifold init` on the npm channel — installs `mfd` + hooks in <5 min on macOS/Linux/Windows (native PowerShell; no Git Bash requirement — hooks run in exec form).
2. Phase 0 spike gate passed and re-verified on ≥2 Claude Code versions (rewrite fidelity = 100% on wrinkle suite).
3. Benchmark: **material per-class median token reduction** (expect >80% on noisy classes, report honestly per class) at **zero task-success regression** on paired runs, with **100% injected-error retention**.
4. Full-buffer fetch works (agent can always recover the raw output by handle).
5. Dogfooded: the developer's own daily Claude Code sessions run through it.

## 13. Risks & mitigations (updated)
- **Rewrite fidelity** (was: steering risk): persistent-shell semantics, quoting, exotic commands. → Phase 0 wrinkle suite as hard gate; selective profiles; pipe-through-shaper variant as alternative; L2 backstop for the unwrapped tail.
- **Upstream surface drift** (hooks/MCP fields): pin CC versions in CI; the load-bearing fields (`updatedInput`, `updatedToolOutput`) are documented API, not internals.
- **Windows/ConPTY** (Phase 2+): resize-triggered conhost buffer reflow + historical reordering at the ConPTY boundary (Warp forked ConPTY over this). `portable-pty`, ConPTY-only on Win11 (winpty dropped); the VT grid absorbs reflow artifacts; daemon-owned PTY path controls both ends; native Windows terminal hosting deferred.
- **Rust learning curve (new in v1.1, accepted):** solo dev with no Rust history, building in Rust by owner directive. → Mature crates carry every hard subsystem; agent-assisted development; Phase 0 doubles as the feasibility gate — a P0 overrun driven by language friction (rather than the 0.3 parser wildcard) is gate signal, not a reason to push through.
- **`wezterm-term` is unpublished (git-dep):** pin a specific rev; `alacritty_terminal` (crates.io) is the decided fallback via the P2 bake-off; OSC 133 scanning deliberately sits *beside* the grid, keeping the VT-crate choice reversible.
- **Solo maintenance surface:** wrap-don't-replace keeps CC's Bash feature surface CC's problem; phases gate spend behind validation; UI/protocol/native-face all deferrable.
- **Crowding (Pane/cmux/Warp velocity):** differentiate on data plane + honesty of measurement; don't compete on app-shell polish.
- **Scope creep toward IDE:** principles §2/§3.6 + non-goals guard.
- **Codex sandbox interplay** (Seatbelt/Landlock vs MCP-spawned processes): validation spike early in Phase 2.

## 14. Open questions (honest residue)
- Exact rewrite shape for L1 (subprocess `mfd exec` vs in-shell pipe `| mfd shape`) — Phase 0 decides with data.
- VT-grid crate final pick (`wezterm-term` vs `alacritty_terminal`) — 1-day bake-off at P2 task 2.5 decides; both paths pre-validated by research.
- How aggressive can shaping defaults be before agents miss needed signal? Benchmark's paired task-success runs answer this empirically per class.
- Naming ("Manifold" is a placeholder).
- Whether the LLM summarization tier ever earns its complexity (evidence says rarely needed).

---

## Appendix A — Adversarial review decision log
| Objection | Ruling | Where |
|---|---|---|
| U1: steering = unvalidated emergent behavior, validated too late | ACCEPTED + design upgraded: verified `updatedInput`/`updatedToolOutput` make steering deterministic; Phase 0 week-1 spike is a hard go/no-go gate; risk re-scoped to rewrite fidelity | §4, §5-P0, §13 |
| U2: Stage 1 boil-the-ocean | ACCEPTED: MVP cut to headless shaping core; daemon/UI/Codex/asciicast/diff/events pushed to Phases 2–3 | §5 |
| I1: 70% criterion self-graded/gameable | ACCEPTED: pre-registered frequency-weighted corpus, fixed tokenizer, per-class medians, paired task-success, injected-error fixtures; no vanity aggregate | §5-P1, §12 |
| I2: ATP premature | ACCEPTED: internal versioned schema; publication behind explicit adoption gate | §3.5, §5-P4, §6 |
| I3: language decided by omission | ACCEPTED: Node/TS decided at v1.0 — **superseded 2026-07-24**: owner directive re-prioritized runtime efficiency over shipping fluency → Rust core, re-researched (3 cited legs) with rationale + named fluency risk recorded | §10, §13-R11 |
| I4: cache-lever overclaim / double-counting | ACCEPTED: owned-vs-downstream split; stakes restated on owned lever only | §3.3, §7 |
| C1: platform-owner threat unanswered | ACCEPTED: named, accepted, survival story stated | §11 |
| C2: solo maintenance treadmill | ADDRESSED by wrap-don't-replace (no Bash-surface shadowing) + phase gating | §4, §13 |
| C3: benchmark-as-moat self-graded | ACCEPTED: internal instrument first, data-not-metric publicly | §11 |
| F1: hard-block breaks legit Bash | RESOLVED by design change: selective rewrite, no blocking | §4 |
| F2: "lossless" undecidable | ACCEPTED: reframed as heuristic + fetch fallback | §3.2 |