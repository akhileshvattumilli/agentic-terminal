# Agent-Forward Terminal — Token & Time Savings (research leg)

Scope: techniques and existing tooling that make terminal I/O cheap for LLM coding agents. Pricing/caching math uses **current (July 2026) Claude rates**, verified against Anthropic's own reference: Opus 4.8 $5/$25 per 1M in/out, Sonnet 5 $3/$15 (intro $2/$10 through 2026‑08‑31), Haiku 4.5 $1/$5; cache **read ≈ 0.1× input**, cache **write 1.25× (5‑min TTL) / 2× (1‑hr TTL)** [1].

---

## Technique catalog

Each technique: what it is → **Impact** (token/time) / **Feasibility**.

### 1. Output-shaping (transform bytes before they hit context)

**a. ANSI/control-code stripping + normalization.** Strip SGR color codes, cursor-movement, terminal-paint sequences. Impact: **High** on interactive tools (git, npm, next build emit codes the model can't use). Feasibility: **Trivial** — pure regex/rule-based, free, deterministic. Also a *security* win: ANSI escape sequences in tool output are a known prompt-injection / DNS-exfil vector, so stripping them is dual-purpose [6].

**b. Carriage-return / progress-bar collapse.** Progress bars repaint one line via `\r`; keep only the final state. Impact: **Very High** on `docker build`, `next build`, downloaders, test runners. Measured: ANSI+progress spam **54,000 bytes → 27 bytes** [5][7]. Feasibility: **Trivial** (rule-based).

**c. Duplicate/repeated-line dedup + collapse.** Fold runs of identical lines into `[×150 "PASS"]`; collapse repeated stack-trace frames with a count. Impact: **Very High** on test suites and log spew — **5,000 repeated log lines: 145,000 bytes → 38 bytes** [7]. Feasibility: **Trivial**.

**d. Monotonic/sequence compression.** `seq 1 20000` → `[20000 sequential integers 1..20000]`: **108,894 bytes → 37 bytes** [7]. Impact: **High** on the pathological cases; niche otherwise. Feasibility: **Trivial**.

**e. Smart head/tail truncation with error-biased middle.** Cap output but preserve first N lines (context), last N lines (where errors land), and any lines matching error/warn/traceback patterns. Impact: **High** — this is what prevents the agent from re-running a command because the answer scrolled off. Feasibility: **Easy** (the "keep errors/paths/numeric results, drop decorative" heuristic is a few rules) [7].

**f. Exit-code-first / final-state reporting.** Lead every result with exit code + duration + a compact summary, full transcript on demand only. This is the single most agent-legible framing change. Impact: **High** (the exit code is often the only bit the agent needs). Feasibility: **Trivial** to **Medium** depending on whether the terminal owns the PTY. Warp already models every command as a *block* = `{command, output, exit code, duration, stable ID}` — the right primitive to build on [3].

**g. Structured (JSON) output modes + `jc` wrapping.** Emit machine-parseable output so the agent skips text parsing. `jc` JSONifies ~200 classic commands (`jc --meta-out` attaches exit code + timestamp; streaming parsers emit NDJSON) [2]. A growing set of CLIs ship native `--json` (gh, npm, `cargo --message-format=json` — Cargo returns JSON for every response), and a 2026 wave of "agent-friendly" flags: Vercel `--json`, Ramp `--agent`, Meta Astryx `manifest --json` [4]. Impact: **Medium‑High** (structured data cuts both tokens *and* parse errors). Feasibility: **High** — `jc` + native flags already exist; the terminal just has to prefer them.

**h. Conditional small-model summarization (two-stage).** Deterministic cleanup first (free); only if the cleaned output still exceeds a threshold (~8 KB) escalate to Haiku with a focused extract prompt ("keep errors, warnings, stack traces, file paths, numeric results; drop boilerplate") [7]. Impact: **Medium** — most large outputs never need it (3 of 4 benchmarked cases were fully handled by free cleanup). Feasibility: **Medium** (adds an LLM call + threshold tuning; only pays off on genuinely *varied* large output like `ps auxww`).

**i. Command result caching.** Dedupe identical read-only commands (same cmd+cwd+env → cached result). Impact: **Medium** (agents re-run `ls`, `git status`, `cat` a lot). Feasibility: **Medium** (needs an invalidation model — safe only for read-only commands).

**j. Screen-snapshot vs scrollback-dump semantics.** For TUIs/long-running processes, return the *final rendered screen* (what a human would see), not every intermediate frame in scrollback. Impact: **Medium‑High** for TUIs, watchers, REPLs. Feasibility: **Medium** (needs a terminal emulator/grid model — tmux `capture-pane` is the existing analog).

### 2. Interaction-pattern savings

**k. Notify-on-change / completion notifications instead of polling.** Today agents *poll* background tasks — repeatedly `cat`/`tail`/Read the output file, pulling the same (growing) blob into context each time. Claude Code has documented this as a real failure mode: agents poll in a tight loop even when told to stop (#44957), re-read identical output (#16958), and in one report **10 background tasks burned ~1M tokens** running unattended (#75314); the fix is event-driven completion notifications + a `TaskOutput`/`BashOutput` tool instead of file polling (#21191, #61568) [8][9]. Impact: **Very High** (removes an entire class of repeated-read waste and wall-clock stalls). Feasibility: **Medium** — the terminal must own process lifecycle + an event channel back to the agent.

**l. Diff / incremental output ("what's new since offset/mark N").** Instead of re-dumping a whole log, return only bytes appended since the last read mark. Impact: **High** for dev servers, tail-follows, long builds. Feasibility: **Medium** (needs per-stream offset bookkeeping — cheap once the terminal owns the PTY).

**m. Out-of-band long-running dev servers.** Keep `npm run dev`/`vite` monitored by the terminal; surface only state transitions (started, port, compile error, crash) to the agent, not the streaming log. Warp's Cloud Agents + block model point at this [3]. Impact: **High** (dev servers are the worst polling offenders). Feasibility: **Medium**.

**n. Batching.** Let the agent submit several independent read-only commands and get one consolidated, shaped result. Impact: **Medium** (fewer round-trips = fewer prefix re-sends). Feasibility: **Easy**.

**o. Append-only, prompt-cache-friendly context — the biggest structural lever.** Anthropic prompt caching is a **prefix match**: any byte change anywhere in the prefix invalidates the cache from that point on; cache reads cost ~0.1× and writes 1.25×/2× [1]. So an agent-forward terminal must **never rewrite screen state into the context prefix** — no re-injecting a full screen snapshot that changes each turn, no volatile timestamps/IDs near the front. Keep terminal I/O strictly append-only at the tail. Impact: **Very High** (10× on the whole cached prefix — see math below). Feasibility: **High as a design discipline**, but it's a constraint the terminal + harness must *enforce*, not a bolt-on.

---

## Existing tools survey

| Tool / project | What it exposes | Shaping it does | Adoption | Gap for an agent-forward terminal |
|---|---|---|---|---|
| **RTK "Rust Token Killer"** [5] | Transparent Bash proxy; injects a `PreToolUse` hook in Claude Code | ANSI strip, CR/progress collapse, repeated-line grouping, error-biased truncation, stack-frame dedup; 100+ command profiles; `rtk gain` reports cumulative savings | New (2026), single-binary | Proves the shaping thesis but is a *hook bolted onto* an existing terminal; doesn't own PTY, lifecycle, caching, or notifications. Exactly the layer an agent-forward terminal should absorb natively. |
| **Two-stage AWK + Haiku pattern** [7] | DIY script, not a product | Deterministic cleanup → conditional Haiku extract above 8 KB | Reference pattern | No packaging; every team reinvents it. Bake it in. |
| **`jc` (JSON Convert)** [2] | CLI + Python lib; JSONifies ~200 commands; NDJSON streaming; `--meta-out` = exit code+timestamp | Structuring (text→JSON) | Mature, widely known | Doesn't dedup/truncate/collapse; only helps commands it has parsers for. Complementary to shaping, not a substitute. |
| **tmux MCP servers** (lox/tmux-mcp-server, tmux-mcp) [10] | List sessions/windows/panes, `capture-pane`, send keys, run commands | Snapshot (capture-pane grabs rendered screen) vs scrollback | Popular in 2025‑26; works w/ Claude Code, Cursor, Cline, Codex, etc. | Exposes raw pane content — **no token shaping**. Gives snapshot semantics but dumps everything. |
| **Desktop Commander MCP** [11] | Terminal exec, process mgmt, filesystem, diff-edit; output streaming, timeouts, background exec | Streaming + timeouts; minimal shaping | High — 5.3k★, MIT, cross-platform | Broad capability, **little output compression**; background exec exists but polling/notification story is thin. |
| **iTerm2 MCP / tmux+iTerm2 orchestration skills** [10] | Drive iTerm2 panes, color-coded agent roles | Layout/visibility, not tokens | Niche, macOS | Human-ergonomics focus; not built to minimize model tokens. |
| **Warp (Agentic Development Environment)** [3] | Block model `{cmd, output, exit code, duration, stable ID}`; universal agent support (Claude Code/Codex/Gemini/OpenCode as first-class); Oz cloud orchestrator; MCP; open-sourced Apr 2026 | Block structure + exit codes; Active AI wired to history+exit codes | Major, well-funded, open source | Closest thing to the target concept. The **block primitive is the right foundation**, but Warp's shaping is aimed at humans reading blocks, not at minimizing tokens fed to the hosted agent — the token-compression layer is still open space. |
| **Terminal-Bench 2.0** (Stanford + Laude) [12] | Benchmark, not a tool — 89 hard tasks, 16 categories, Dockerized, human solutions + tests | — | Gold-standard eval; frontier agents <65% | Measures whether agents *succeed* at terminal tasks, not their token/time *efficiency*. **No standard efficiency benchmark exists** — a gap worth owning. |

**Cross-cutting gap:** every existing terminal MCP exposes raw or lightly-processed output; RTK is the only one built specifically to compress for tokens, and it's a hook, not a terminal. Nobody combines *native block/exit-code semantics + aggressive deterministic shaping + append-only cache discipline + event-driven notifications* in one PTY-owning layer. That combination is the product.

---

## Token math (worked examples)

**Assumptions (labeled):** ~4 bytes/token for mixed log/code output (Opus-4.7+ tokenizer runs a bit denser and symbol-heavy terminal output tokenizes worse, so these are *conservative* — real savings likely higher) [1]. Output read into context counts as **input tokens**. Costs at Opus 4.8 ($5/1M in) unless noted; Sonnet 5 figures in parentheses ($3/1M).

**A. npm install (measured, RTK) [5]:** 1,843 → ~280 tokens = **1,563 tokens saved/command**. Value: $0.0078 (Opus) / $0.0047 (Sonnet). **Per 1,000 commands: ~$7.80 (Opus) / $4.69 (Sonnet).**

**B. ANSI + progress spam (measured) [7]:** 54,000 B → 27 B ≈ **13,500 → ~7 tokens**, ~13,490 saved. $0.067/command. **Per 1,000: ~$67 (Opus) / $40 (Sonnet).**

**C. Test/log spew, 5,000 repeated lines (measured) [7]:** 145,000 B → 38 B ≈ **36,250 → ~10 tokens**, ~36,240 saved. $0.181/command. **Per 1,000: ~$181 (Opus) / $109 (Sonnet).**

**D. cargo test / pytest failure dump (cited estimate):** a medium Rust `cargo test` emits **8,000–15,000 tokens, mostly compile noise** [source snippet, meshworld]; pytest tracebacks are analogous. Shape to exit-code + failing tests + tracebacks ≈ 500–1,500 tokens. Saves ~7,000–13,000 tokens. **Per 1,000: ~$35–65 (Opus).** (pytest/docker-build/git-log exact counts are *estimates* — see Unknowns.)

**E. The multiplier that dominates — lingering output × turns.** A 36,000-token blob (case C) read at turn 3 is **re-sent on every later turn** unless shaped or cleared. Over 10 subsequent turns at full input price that's 360,000 token-reads ≈ **$1.80 (Opus)** from one un-shaped command. Shaping at the source removes it from *all* future turns. This is why source-shaping beats after-the-fact context editing.

**F. Append-only cache discipline (structural).** Session with a 20,000-token stable prefix re-sent each turn:
- **Append-only + byte-stable prefix** → cache hit: 20,000 × $0.50/1M (Opus cache-read) = **$0.010/turn**.
- **Terminal rewrites screen state into the prefix** → cache miss: 20,000 × $5/1M = **$0.100/turn** — **10×**.
- Over a 50-turn session: **$0.50 vs $5.00**. **Per 1,000 sessions: $500 vs $5,000.**
This lever is free (it's a discipline) and larger than any single output-shaping win.

**Order-of-magnitude takeaway:** a mixed workload of ~1,000 agent commands with a realistic share of noisy builds/tests/logs plausibly wastes **$50–200 (Opus) / $30–120 (Sonnet)** in raw output tokens *before* the lingering-in-context multiplier (E) and the cache-discipline lever (F), which each add a similar-or-larger amount again. Numbers are estimates built on the cited measured cases; treat as directional.

---

## Time savings (where agents waste wall-clock today)

- **Polling loops:** agents `cat`/`tail` background output on an interval, adding latency + tokens per poll and sometimes never stopping; documented as burning ~1M tokens and running unattended for hours (Claude Code #75314, #44957, #16958, #61568) [8][9]. Event-driven completion notifications remove the poll interval entirely.
- **Re-running commands because output was truncated/scrolled off:** naive truncation drops the tail (where errors are), forcing a re-run — error-biased truncation (1e) fixes this.
- **Hung interactive prompts:** commands that block on a TTY prompt stall until timeout; an agent-forward terminal should detect prompt-wait and surface it immediately rather than let the agent burn its timeout.
- **Dev-server restarts:** agents restart long-running servers to "check" them because they can't subscribe to state; out-of-band monitoring (1m) + diff output (1l) avoid the restart.
- **Cache-miss latency:** a broken prefix means the whole context is re-prefilled (not just re-billed) — slower TTFT every turn; append-only (1o) keeps it a cache read.

Evidence is primarily the Claude Code issue tracker + practitioner writeups; **no published benchmark isolates agent terminal *time* efficiency** (Terminal-Bench measures success, not efficiency) — a gap.

---

## Top 10 techniques ranked by (token impact × feasibility)

1. **Deterministic output cleanup at source** (ANSI strip + CR/progress collapse + repeated-line dedup) — biggest measured wins (54k→27 B), free, rule-based, RTK-proven. The floor everything else builds on.
2. **Append-only / cache-friendly context (never rewrite screen state into prefix)** — 10× on the entire cached prefix; free discipline, but must be enforced by the terminal.
3. **Exit-code-first + final-state reporting** (Warp-style blocks) — the exit code is often all the agent needs; trivial and reframes every result.
4. **Error-biased head/tail truncation** — stops re-runs from lost tails; near-trivial rules.
5. **Notify-on-change / completion notifications instead of polling** — kills a whole waste class (up to ~1M tokens/session in the wild); needs lifecycle+event plumbing.
6. **Structured/JSON output + `jc`/native `--json` preference** — cuts tokens *and* parse errors; tooling already exists.
7. **Diff / incremental "what's new since mark N"** — huge for dev servers/tails; cheap once the terminal owns offsets.
8. **Screen-snapshot semantics for TUIs/long processes** — return final rendered screen, not every frame; tmux `capture-pane` is the proof-of-concept.
9. **Conditional Haiku summarization above a threshold** — only for genuinely varied large output; medium effort, medium payoff.
10. **Read-only command result caching** — dedupes repeated `ls`/`git status`/`cat`; needs a safe invalidation model.

---

## Unknowns (could not verify — do not treat as settled)

- **Exact raw token counts for docker build, git log, and pytest** — I have a *measured* npm-install figure (RTK) and *measured byte* figures for synthetic ANSI/log/seq cases, plus a *cited* "cargo test 8k–15k tokens" snippet. docker/git-log/pytest specifics are my estimates from the byte→token ratio; a quick `count_tokens` pass on real captures would firm these up.
- **Bytes-per-token ratio for terminal output** — I used ~4 B/tok; symbol/ANSI-heavy output tokenizes denser, so real savings are likely *higher*. Not independently measured here.
- **RTK's independent verification** — the 60–90% / 85%-npm figures are the tool author's own; not third-party reproduced. Directionally consistent with the two-stage benchmark, but treat exact percentages as vendor claims.
- **Adoption/quality of iTerm2 MCP specifically** — confirmed it exists in the ecosystem; couldn't pin a maintained canonical repo or star count the way I could for tmux-mcp and Desktop Commander.
- **Warp's internal token-shaping for its hosted agents** — Warp's *human-facing* block model is documented; whether/how it compresses output fed to the agent model is not public. I'm inferring the gap, not confirming it.
- **No standard agent-terminal *efficiency* benchmark exists** (as opposed to Terminal-Bench's success benchmark) — verified by absence; worth treating as a build/own opportunity, not a settled fact.
- **Prompt-cache minimum-prefix + TTL specifics** are authoritative from Anthropic's reference [1] (4,096-token min on Opus; 1.25×/2× writes); the *session-shape* assumptions in math F (20k prefix, 50 turns) are illustrative, not measured from a real agent trace.

## Sources
[1] Anthropic Claude pricing & prompt-caching reference (model rates; cache read 0.1×, write 1.25×/2×; prefix-match invalidation) — https://www.cloudzero.com/blog/claude-api-pricing/ , https://www.finout.io/blog/anthropic-api-pricing (cross-checked against Anthropic's own caching guidance)
[2] `jc` JSON Convert — https://github.com/kellyjonbrazil/jc , https://kellyjonbrazil.github.io/jc/
[3] Warp Agentic Development Environment — https://www.warp.dev/newsroom/2026/4/28/warp-open-sources-its-agentic-development-environment , https://www.deployhq.com/guides/warp
[4] Agent-friendly CLI `--json`/`--agent` flags trend — https://www.firecrawl.dev/blog/best-cli-tools , https://www.deployhq.com/blog/6-developer-clis-ai-coding-agents-use-well , https://dev.to/uenyioha/writing-cli-tools-that-ai-agents-actually-want-to-use-39no
[5] RTK "Rust Token Killer" (four shaping techniques, npm 1843→280, PreToolUse hook, `rtk gain`) — https://meshworld.in/blog/ai/claude/rust-token-killer-rtk/
[6] ANSI-escape prompt-injection / terminal hijack (dual-purpose stripping) — https://embracethered.com/blog/posts/2024/terminal-dillmas-prompt-injection-ansi-sequences/ , https://embracethered.com/blog/posts/2026/macos-terminal-dillma-dns-exfil-ansi-escape-code-fix/
[7] Two-stage deterministic-cleanup + conditional-Haiku pattern (byte reductions, break-even math) — https://dev.to/marcosomma/claude-stop-burning-tokens-on-your-agents-tool-output-1cpl
[8] Claude Code background-polling waste — issues #16958 (polls output files), #44957 (won't stop polling), #75314 (~1M tokens burned) — https://github.com/anthropics/claude-code/issues/16958 , https://github.com/anthropics/claude-code/issues/44957 , https://github.com/anthropics/claude-code/issues/75314
[9] Claude Code completion-notification / background-visibility — issues #21191, #61568, #18544 — https://github.com/anthropics/claude-code/issues/21191 , https://github.com/anthropics/claude-code/issues/61568
[10] tmux / iTerm2 MCP servers — https://github.com/lox/tmux-mcp-server , https://mcp.so/server/tmux-mcp , https://mcpmarket.com/tools/skills/tmux-iterm2-agent-orchestration
[11] Desktop Commander MCP (5.3k★) — https://github.com/wonderwhy-er/DesktopCommanderMCP
[12] Terminal-Bench 2.0 (Stanford + Laude; 89 tasks, 16 categories) — https://snorkel.ai/blog/terminal-bench-2-0-raising-the-bar-for-ai-agent-evaluation/ , https://arxiv.org/abs/2601.11868
