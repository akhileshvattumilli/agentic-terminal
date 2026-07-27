Buildability research — agent-forward terminal. Architecture lane, evidence-backed, done.

> **Note (2026-07-24):** the concrete library picks in this annex (xterm.js `@xterm/headless`, Node path) predate the v1.1 Rust re-decision. The architecture *scoring* (D > C > B > A) still stands; for the current stack evidence see `stack-efficiency-rust.md` and spec §10.

## Options analysis

### Option A — Full new terminal emulator from scratch
**Verdict: multi-year trap. Reject as a starting point.** The blocker isn't rendering, it's VT/xterm compatibility. xterm is the de-facto standard every terminal must emulate, and it's specifically hard to emulate correctly; targeting the old VT100/ANSI specs is insufficient because modern apps depend on things those specs never covered (bracketed paste, 24-bit color, sixel, OSC 8, etc.). Compliance is policed by two brutal test suites — `vttest` (Thomas Dickey) and `esctest` (George Nachman/iTerm, now a freedesktop standard) — that serious terminals lean on heavily.
Time evidence: Ghostty, built by Mitchell Hashimoto (HashiCorp founder, elite systems engineer), was a side project since 2021 and only hit 1.0 in Dec 2024 — roughly 3–4 years, with ~2 years of private beta, to reach parity. Alacritty deliberately ships *no* tabs/splits/plugins to keep scope survivable. WezTerm needed a 19-crate workspace. None of the agent-forward value lives in the pixels, so paying this cost buys almost nothing unique. [Ghostty history, LWN terminal-emulator series, vttest, Alacritty, WezTerm]

**Crucial corollary:** the VT emulation is a *solved, embeddable* problem — nobody needs to write a parser (see Building Blocks below). So "from scratch" is strictly dominated by "embed a proven core."

### Option B — Fork/extend an open-source terminal
Per-terminal buildability:

| Terminal | License | Lang / stack | Embed / extension surface | Community & fit |
|---|---|---|---|---|
| **Wave Terminal** | Apache-2.0 (since 2023) | Electron + Go backend (wavesrv), React 19, WebSocket JSON-RPC | Block-based UI, BYO-key "Wave AI" (chat), open "Wave Agent Mode" issue #2168 | Permissive license = cleanest fork base; Electron weight; AI is bolted-on chat today (the anti-pattern we're avoiding) |
| **Ghostty / libghostty** | MIT | Zig core, platform-native UI | `libghostty-vt` (parse+state) usable now in Zig/C/WASM; embeddable *rendering* still in progress | Best-in-class core, MIT, non-profit-backed; but embed-as-library story is early (see cmux) |
| **WezTerm** | MIT | Rust, 19-crate workspace | `wezterm-term` crate is a real embeddable emulator (you feed bytes via `advance_bytes`, supply your own Write); headless `wezterm-mux-server` + codec RPC; Lua config | Very modular, headless-capable, mature; heavier to bend into a product |
| **kitty** | **GPLv3** | Python + C | "kittens" (Python plugins, overlay windows), remote-control protocol over UNIX socket (ECDH-encrypted) | Great remote-control model, but **GPLv3 is a copyleft trap for a commercial/closed product** |
| **Alacritty** | Apache-2.0 + MIT | Rust | `alacritty_terminal` crate reusable (uses `vte` parser); deliberately minimal — no tabs/splits/plugins | Clean library, but by design gives you the least UI to build on |
| **Tabby** | MIT | TypeScript, Angular + Electron, **npm-package plugin system** (tabby-core/terminal/web) + web build | Most plugin-friendly out of the box, cross-platform, since 2016 | Easiest to *extend* without forking core; Electron/Angular weight |

**Reference realization = cmux** (manaflow-ai, open source): a native macOS terminal that *embeds libghostty as a library* (not a fork — "like apps use WebKit"), adds a vertical agent sidebar (git branch, PR status, ports, notification rings when an agent needs input), and a socket+CLI API to script panes/keystrokes. It already is Option B done well — and it works with any CLI agent (Claude Code, Codex, Aider, Goose…). Downside: macOS-only. This proves B is viable *and* shows the space is occupied.

### Option C — Middleware / PTY-proxy "smart tmux"
Prior art is solid and the protocols exist:
- **tmux control mode (`tmux -CC`)**: a documented text protocol — structured commands + `%`-prefixed async notifications — that lets an external app drive real tmux panes programmatically. This is exactly how iTerm2 renders tmux natively (TmuxGateway/Controller/StateParser). A proven substrate for "smart tmux."
- **zellij**: Rust, MIT, client-server, **WASM plugin sandbox** (wasmi, language-agnostic) — a modern, extensible multiplexer you could build agent-awareness into without touching core.
- **mosh SSP**: both ends keep a screen-state snapshot and sync the *diff* over UDP (+ predictive echo). This is the reference design for "send the agent/human only what changed" — directly relevant to token efficiency and low-bandwidth/SSH supervision.
- **shpool / abduco / dtach**: session-persistence primitives (daemon + UNIX socket). Note the catch: abduco/dtach pipe *raw bytes* and **do not preserve terminal state** across detach; shpool preserves state in memory but single-client. Lesson: persistence/replay requires a VT-parsing layer, not just byte piping.

**The design-wrinkle caveat that reshapes C:** a naive PTY proxy sitting between the human's terminal and the shell sees the *agent's TUI* (the Claude Code UI) but **not the agent's individual command executions** — because Claude Code spawns its own long-lived child bash and runs commands there with sentinel-delimited combined stdout+stderr; those bytes never traverse the host PTY. So C is excellent for the *human-facing* transport (persistence, state-diff, SSH, multi-pane) but weak for *structured command capture*. That job belongs to D.

### Option D — No new terminal: MCP + hooks + wrapper CLI
This is where the agent-forward value actually lives, and it works **today with no upstream changes**:
- **Claude Code hooks** (documented): `PreToolUse` matches the `Bash` tool, receives the command as JSON, and can block (exit 2) or inject context. Handler types include command, HTTP, LLM-prompt, MCP-tool, and subagent. This is the reliable, documented interception point at the *tool boundary* — exactly where the wrinkle says you must sit.
- **MCP execution/observation server**: Claude Code and Codex both consume MCP. Codex reads `~/.codex/config.toml` (project `.codex/config.toml`) and supports stdio + Streamable-HTTP (OAuth/bearer) servers. An agent can be steered to a custom exec/observe tool via CLAUDE.md / config convention.
- **Claude Agent SDK**: if you *build on* the SDK rather than the stock CLI, `createSdkMcpServer`/`create_sdk_mcp_server` gives in-process tools — you can supply the agent's execution substrate directly.
- Documented shell knobs today: `BASH_DEFAULT_TIMEOUT_MS`, `BASH_MAX_TIMEOUT_MS`, `BASH_MAX_OUTPUT_LENGTH` (over-length output is spilled to a file and the model gets a path + preview — a built-in token-saving hook), `CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR`.

D alone is *headless* — it produces a structured feed and structured output but no supervision UX. It needs a companion UI (from B or from an embeddable lib).

### Building blocks for a supervision UI (eval point 5)
All verified and usable — you never write a VT parser:
- **xterm.js + `@xterm/headless`** (Node) + **serialize addon**: render in-browser/Electron *and* keep authoritative headless state server-side, serialize framebuffer → string/HTML for reconnect/replay. Ideal for a web/Electron multi-agent supervisor. Mature.
- **libghostty-vt**: zero-dependency parse+state core, Zig/C/**WASM**, SIMD text streaming — the strongest native/cross-platform embed for the future.
- **wezterm-term** (Rust): full emulator-as-library (bytes in via `advance_bytes`). **alacritty_terminal** + **vte** (Rust): lighter, library-first. **pyte** (Python): in-memory VTXXX emulator built for screen-scraping — perfect if the supervisor/brain is Python.

### Prior art / competition (differentiation reality)
The concept is already being built — differentiation must be deliberate:
- **Warp** (open-sourced 2026, dual MIT/AGPLv3, Rust): the incumbent "agentic development environment," first-class MCP, Agent Mode, can orchestrate Claude Code/Codex, cloud "Oz" orchestrator. Monolithic; agent-forwardness largely serves *its own* agents; AGPL side blocks closed reuse.
- **cmux** (MIT, libghostty, macOS-only): the native multi-agent terminal shell.
- **Pane / runpane** (open source, **agent-agnostic, cross-OS mac/win/linux**, git-worktree isolation, local or self-hosted "Remote Pane" to supervise from phone): the sharpest direct competitor and the clearest proof the market exists.
Moat is **not** the pixels. It's cross-agent + cross-OS + over-SSH *structured observability* and a *token-efficient state protocol* — a substrate other UIs can adopt, not another opinionated app.

## Scoring matrix
1–5, higher is better. Judgment calls, but anchored to the evidence above.

| Axis | A: scratch | B: fork/extend | C: middleware/PTY | D: MCP+hooks |
|---|---|---|---|---|
| Time-to-useful-MVP | 1 | 3 | 3 | **5** |
| Works w/ Claude Code+Codex TODAY (no upstream) | 3 | 4 | 4 | **5** |
| Token-saving leverage | 2 | 3 | 3 | **5** |
| Human-supervision UX ceiling | **5** | **5** | 4 | 3 |
| Portability (mac/linux/win/SSH) | 2 | 3 | **5** | **5** |
| Maintenance burden (5 = lowest) | 1 | 2 | 3 | 4 |
| Differentiation defensibility | 2 | 3 | 3 | 3 |
| **Total** | **16** | **23** | **25** | **30** |

Reading: **D wins on buildability, leverage, and works-today; C wins portability; B wins UX ceiling.** No single option is complete — D is headless, B is heavy/crowded, C misses the agent's command layer. This directly implies a fused, staged shape.

## Recommended shape (committed)
**Fuse D+C as the product core now; grow a B-class native face later. Build the brain before the pixels.**

- **Stage 1 (weeks) — the agent-forward "brain," headless, works today:** a cross-platform daemon exposing (a) an **MCP exec/observe tool** the agent routes through, plus (b) a **Claude Code hooks package** (`PreToolUse` on Bash) + shell-integration and a Codex `config.toml` MCP entry. This is where token efficiency + agent-observable state actually live (compact machine-readable results, output capping/summarization, dedupe, per-command structured events). Ship a thin **xterm.js/`@xterm/headless`** supervisor (web or Electron) that attaches to sessions and renders a live multi-agent state feed — the "watch N agents, jump to the one that needs input" UX, cmux-style but cross-platform.
- **Stage 2 (months) — the C transport layer:** harden multiplexing/persistence with a control-mode-style protocol (model it on `tmux -CC`), shpool-like session persistence, and a **mosh-SSP-style state-diff** so supervision (incl. over SSH / from a phone, à la Pane) sends only what changed.
- **Stage 3 (later, gated) — the B-class native face:** grow the supervisor into a first-class native app **embedding `libghostty-vt`** (embed, never fork), reusing the exact same daemon + protocol. Only when the brain has proven value and libghostty's embeddable rendering matures cross-platform.

**Why not start at B (fork Wave/cmux):** cmux/Warp/Pane already occupy "nice multi-agent terminal shell," and forking inherits their rendering scope + platform baggage (cmux macOS-only; Wave/Tabby Electron weight; Warp AGPL side unusable closed) without delivering the differentiator. Start where the defensible value is and where you ship in weeks.

**Risks:** (1) the shell-wrapper interception path is fragile/undocumented — mitigate by leaning on *documented* hooks+MCP, treating shell-binary override as best-effort; (2) Pane already ships the cross-OS agent-agnostic supervisor — differentiate hard on token-efficiency/machine-readable-output/substrate-for-others, not on being another app; (3) hooks/MCP config surfaces in Claude Code/Codex can change under you — small, trackable surface but real.

**What would change the recommendation:** if Claude Code/Codex ship a first-class *execution-provider* plugin API (beyond hooks), Stage 1's fragility vanishes and D gets even stronger; if libghostty ships stable cross-platform embeddable *rendering* sooner than expected, pull Stage 3 forward; if Warp/cmux/Pane expose a stable public API to build *on*, extending one of them (B-by-extension) could beat building our own UI.

## Unknowns (could not verify — flagged rather than guessed)
- **`CLAUDE_CODE_SHELL` / `CLAUDE_CODE_SHELL_PREFIX`:** surfaced only in GitHub issue titles + a third-party wiki, and are **NOT in the official env-vars docs**. `CLAUDE_CODE_SHELL` appears in bug reports and an *open feature request* (#35104) to allow configuring the Bash-tool shell on Windows → shell-binary override is **undocumented/partial/platform-limited; do not depend on it.** `CLAUDE_CODE_SHELL_PREFIX` (transparent command wrapping) is **entirely unverified** — I initially thought this was the killer lever for D-(b); it is not confirmed. Verify against a current Claude Code build before designing around it.
- **libghostty embeddable *rendering* GA + cross-platform (esp. Windows/Linux) timeline:** only `libghostty-vt` (parse+state) is usable now; rendering embed is in progress, cmux is the first shipping consumer and is macOS-only. GA date unknown.
- **Whether a Claude Code hook can *rewrite* a Bash command's returned output** (vs only block/inject) — needed for aggressive token-shrinking; PreToolUse block/inject is confirmed, output-rewriting is not.
- **Codex MCP maturity/version specifics:** setup mechanics (config.toml, stdio + Streamable-HTTP/OAuth) are corroborated across 2026 guides, but exact version/date claims (e.g., a "GPT-5.5 / April 2026" tie-in) are third-party and unverified.
- **Public/stable API surface of cmux (socket+CLI), Pane, and Warp for third-party supervisors** — claimed but stability unverified; determines whether "extend" beats "build."
- **A mature Rust parse-only `vt100` crate** — not confirmed in search; the verified Rust options are `wezterm-term`, `alacritty_terminal`, `vte`; `pyte` is the verified Python option.

## Citations
Option A / VT burden: github.com/ghostty-org/ghostty • mitchellh.com/writing/ghostty-is-coming • lwn.net/Articles/1004377 (Ghostty 1.0) • lwn.net/Articles/750578 (terminal emulators pt.1) • invisible-island.net/vttest • github.com/migueldeicaza/SwiftTerm • en.wikipedia.org/wiki/Alacritty • linuxiac.com/ghostty-terminal-emulator-transitions-to-non-profit-status
libghostty: mitchellh.com/writing/libghostty-is-coming • mpr.crossjam.net/wp/mpr/2026/03/awesome-libghostty • bytes.dev/archives/427
Option B: github.com/wavetermdev/waveterm • github.com/wavetermdev/waveterm/issues/2168 • github.com/wezterm/wezterm • github.com/wezterm/wezterm/blob/main/term/README.md • raw.githubusercontent.com/wezterm/wezterm/main/LICENSE.md (MIT) • wezterm.org/multiplexing.html • github.com/kovidgoyal/kitty/blob/master/LICENSE • sw.kovidgoyal.net/kitty/rc_protocol • github.com/alacritty/alacritty • docs.rs/alacritty_terminal • github.com/alacritty/vte • github.com/Eugeny/tabby • github.com/Eugeny/tabby/blob/master/LICENSE (MIT) • deepwiki.com/Eugeny/tabby/9.2-plugin-development • github.com/manaflow-ai/cmux • cmux.com
Warp: github.com/warpdotdev/warp • deployhq.com/guides/warp
Option C: github.com/tmux/tmux/wiki/Control-Mode • iterm2.com/documentation-tmux-integration.html • zellij.dev/news/new-plugin-system • mosh.org/mosh-paper.pdf • usenix.org/conference/atc12/technical-sessions/presentation/winstein • github.com/shell-pool/shpool • github.com/martanne/abduco/issues/32 • github.com/dcouple/Pane • runpane.com
Option D: code.claude.com/docs/en/hooks • docs.claude.com/en/docs/agents-and-tools/tool-use/bash-tool • github.com/anthropics/claude-code/issues/31437 • code.claude.com/docs/en/env-vars • github.com/anthropics/claude-code/issues/35104 • github.com/anthropics/claude-code/issues/24573 • platform.claude.com/docs/en/agent-sdk/custom-tools • docs.claude.com/en/docs/agent-sdk/mcp • github.com/anthropics/claude-agent-sdk-python • composio.dev/content/how-to-mcp-with-codex
Embeddable libs: npmjs.com/package/@xterm/headless • github.com/xtermjs/xterm.js/tree/master/addons/addon-serialize • github.com/selectel/pyte • pyte.readthedocs.io
