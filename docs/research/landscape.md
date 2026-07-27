# Competitive Landscape & Prior Art — Agent-Forward Terminal

Scope: state of play as of mid-2026 (searched July 2026). Every substantive claim is cited at the bottom. Where a fact rests on a vendor's own marketing or a single secondary source, I say so inline and repeat it under Unknowns.

## Table 1 — Terminals & their agent story

| Product | What it does FOR agents | OSS / License | Extensibility surface | Gap vs. agent-forward-host concept |
|---|---|---|---|---|
| **Warp** (rebranded "Agentic Development Environment") | Universal agent support — Claude Code, Codex, Gemini CLI, OpenCode in one client; vertical tabs, status indicators, unified notifications, code review, mobile remote; MCP support; "Oz" cloud orchestrator runs background agents (triage→plan→PR); configurable UI from pure terminal → full ADE; agents can configure Warp programmatically | Core open-sourced 28 Apr 2026; third-party guides say dual MIT/AGPLv3 (not stated on Warp's own page — see Unknowns). Rust, ~98%. Free terminal, metered AI credits | Programmatic settings API for users AND agents; MCP; source now public | Closest commercial fit, but it's an ADE/IDE, not a lean terminal; proprietary heritage + telemetry/login history (see Lessons); Windows still beta; output not token-optimized for agents |
| **Wave Terminal** | "AI-native" block terminal: AI chat as a first-class block type, BYO keys (OpenAI/Claude/Gemini) or local via Ollama/LM Studio; context-aware assistant with access to terminal output, widgets, filesystem; inline graphics; durable SSH sessions | OSS, **Apache-2.0** | Widgets, blocks, workspaces; cross-platform | This is "terminal + AI chat block," i.e. assistant-bolted-on — the category the concept explicitly rejects; no parallel-agent orchestration or agent-programmable control plane |
| **Microsoft Intelligent Terminal** (opt-in fork of Windows Terminal, Build 2026) | Agent pane + agent status bar; shell-output aware; auto error detection + fix suggestions; launches background tasks; 4 modes (run / self-fix / delegate to Copilot·Claude·Codex·Gemini / chat); speaks **Agent Client Protocol** over local stdio | OSS, **MIT** | ACP-compatible agent slot (any ACP agent); local LLM works | Windows-only; a fork/experiment (v0.1), not cross-platform; agent-awareness is presentation + delegation, not a token-efficient data plane |
| **Windows Terminal** (mainline) | Nothing agent-specific; Terminal Chat deprecated, AI Shell archived Jan 2026 — agent work pushed to the fork above | OSS, MIT | Fragments/profiles, JSON config | Deliberately kept agent-free |
| **VS Code integrated terminal** | Shell integration emits OSC sequences → structured model (which command ran, output boundaries, cwd, exit codes) powering decorations, quick-fixes, IntelliSense; Terminal IntelliSense now default; agent tools support post-hoc approval of retrieved data | OSS, MIT | Extension API, shell-integration OSC contract | The richest *structured-terminal-state* model — but it feeds the editor/Copilot, not offered as a terminal-provided API a hosted CLI agent programs against |
| **Zed terminal** | "Terminal Threads" (May 2026): Claude Code / Amp / any CLI agent runs as a persistent sidebar thread with native navigation, notifications, context; parallel agents in one window; Zed authored **ACP** | OSS (GPL family) | ACP (author), extensions | Terminal is a surface inside the editor; agent contract is ACP at the editor layer, not a terminal-as-host layer; users note it lacks live inline agent-command output vs Cursor |
| **Cursor terminal** | Agent-run commands stream live inline in the agent chat (output, highlighted errors, scrollable history) | Proprietary | Limited | Terminal is a subordinate view of the agent chat, not a host the agent runs *inside*; closed |
| **Ghostty** | Nothing built-in by design — "a text grid, that's the whole philosophy"; no AI, no agent awareness. In practice the default *substrate* agents run on (fast, correct, shell integration, native multiplexing). **libghostty** is being extracted as an embeddable rendering lib | OSS (MIT), Zig | Config only; libghostty as embedding surface | Explicitly refuses to be agent-aware — but its renderer is the best base to build ON (cmux proves this) |
| **cmux** | Purpose-built to run many AI agents in parallel: vertical tab sidebar (branch, PR status, cwd, listening ports, latest notification per workspace), blue ring + Cmd+Shift+U jump-to-unread, notifications via CLI/OSC 777/Kitty OSC 99, split panes, scriptable in-app browser (a11y tree snapshot, click, fill, eval JS for agents) | OSS, **AGPL-3.0**; ~4.5k stars, v0.61 | Wraps **libghostty** in Swift/AppKit; reads your Ghostty config; scriptable browser API | macOS-only; no SSH yet; running agents don't resume after restart; young (breaking changes); still presentation-layer awareness, not token/context optimization |
| **agent-terminal** (DaniAkash) | "A terminal that knows the difference between a shell and an agent": detects Claude Code / Codex, agent turn state (idle/in-progress/awaiting/done), model in status bar; project workspaces; live status bar (PID, mem, ports, git, cwd) | OSS, **MIT** | Tauri (TS+Rust), portable-pty | macOS/Zsh only (Win/Linux untested); solo/early; awareness = badges + status, no orchestration or output optimization |
| **Kitty** | None agent-specific; graphics protocol + extensive config used by agents for images | OSS (GPLv3) | kittens (Python), config | No agent awareness |
| **WezTerm** | None agent-specific; broadest graphics-protocol support incl. Windows | OSS (MIT) | Lua config/plugins | No agent awareness |
| **Alacritty** | None; minimal GPU terminal, config-file only, no runtime plugins | OSS (Apache-2.0) | Config only (deliberately closed to runtime extensions) | Explicitly minimal; not a platform |
| **Rio** | None agent-specific; WebGPU renderer; advertises **WebAssembly extensibility** | OSS (MIT/Apache) | WASM extension path (nascent) | No agent features; extension story immature |
| **Tabby** | Most accessible plugin ecosystem; community **AI plugin** (command suggestions) is the most-requested 2026 category | OSS (MIT) | Built-in plugin manager (click-to-install) | AI is a third-party suggestion plugin, not agent hosting/orchestration |
| **Hyper** | None agent-specific; web-tech (Electron), plugin-driven | OSS (MIT) | npm plugin ecosystem, web APIs | Perf cost of Electron; no agent model |
| **iTerm2** | AI as an **external opt-in plugin** (command generator, Codecierge explanations, chat); isolated so nothing goes to network without the plugin | OSS (GPLv2) | Python API, plugins | Assistant-bolted-on; shipped precisely to avoid the "AI in my terminal" backlash (see Lessons) |

## Table 2 — Agent-session managers / orchestration UIs (wrap agents, don't own the terminal)

| Product | What it is | OSS / License | Terminal layer it uses | What it lacks by not owning the terminal |
|---|---|---|---|---|
| **claude-squad** | TUI to run parallel agents (Claude Code, Codex, OpenCode, Aider), each in an isolated workspace | OSS, **AGPL-3.0** | tmux + git worktrees | Bound to tmux semantics; no per-agent output shaping / token control; no shared memory across runs |
| **Crystal** | Desktop app, parallel Claude Code/Codex sessions per worktree, diff/test review | Was MIT; **deprecated Feb 2026 → paid closed-source Nimbalyst** | Electron + worktrees | Churned to paid; proves demand + monetization pressure |
| **Conductor** | Mac app, one isolated worktree per agent, strong diff + PR flow, local | License unverified (see Unknowns) | Mac GUI + worktrees | No memory across sessions; wraps, doesn't host |
| **Vibe Kanban** | Web board to switch/queue agents, parallel/sequential, task status | OSS, **Apache-2.0**; backer **Bloop wound down hosted svc early 2026**, OSS continues | Board over agent CLIs | State only, "not a shared brain"; hosted piece died |
| **Omnara** | Web+mobile "command center": live activity logs, git-diff view, push notifications, one-tap approve / stop runaway agent | License unverified | Rides on Claude Code etc. | Oversight lives *outside* the terminal; remote layer, not host |
| **humanlayer** | Human-in-the-loop approval gates — agent blocks on sensitive tools until confirmed; parallel session mgmt | OSS | Wraps agent sessions | Approval is a bolt-on gate, not terminal-native |
| **Munder Difflin** | Full multi-agent harness: delegated+escalation routing, semantic memory layer | OSS, MIT | Electron desktop | Larger footprint; still doesn't own the emulator |

**Cross-cutting standard — Agent Client Protocol (ACP):** open JSON-RPC 2.0 spec, "the LSP for AI coding agents," published by Zed Aug 2025; JetBrains partnered Oct 2025; ACP Registry launched Jan 2026; Gemini CLI was first external agent; dozens of agents / growing editor list by mid-2026. It decouples *editor* from *agent* — Microsoft's Intelligent Terminal adopts it as a **client**. There is no equivalent "terminal-as-host" contract. This is the single most important interop primitive for the concept.

## Whitespace analysis (what does NOT exist yet)

1. **No cross-platform, agent-first terminal that OWNS the emulator layer.** The only two purpose-built agent terminals — cmux and agent-terminal — are *both macOS-only* and are thin wrappers (cmux on libghostty, agent-terminal on Tauri/portable-pty). Warp is cross-platform-ish but Windows is still beta and it has repositioned as an ADE/IDE; Microsoft's is a Windows-only fork. Evidence: danielvaughan's comparison flags cmux "macOS only" and Warp "Windows still in beta"; agent-terminal's own README says macOS-focused, Win/Linux "untested"; Intelligent Terminal is a Windows Terminal fork. [danielvaughan][agentterm][inteltermforum]

2. **No terminal optimizes its OUTPUT for the agent's token economy.** The "give the agent clean, ANSI-free, compact, complete, structured output" problem is being solved one CLI tool at a time (HuggingFace `hf` agent mode; InfoQ's agent-CLI patterns) — not at the terminal layer. One analysis estimates ~89% of an agent's tokens go to CLI noise. Even the agent-*aware* terminals (Warp, cmux) add tabs/notifications/metadata but none claims to transform scrollback into token-light agent context. Evidence: alies.dev, InfoQ, hf-CLI blog. [alies][infoq][hfcli]

3. **"Agent-aware" today means presentation, not a programmable control/data plane.** The field's own definition of agent-aware is "notifications, parallel orchestration, session metadata" (danielvaughan's 5 features: parallel panes, notifications, Alt-key passthrough, fast rendering, graphics). The one place with a rich *structured* terminal model — VS Code shell integration (command boundaries, cwd, exit codes) — feeds the editor's Copilot, not an API a hosted CLI agent programs against. No terminal exposes itself as a first-class tool the agent drives. Evidence: danielvaughan feature list; VS Code shell-integration docs. [danielvaughan][vscodeshell]

4. **No terminal acts as a security boundary that sanitizes hostile output against the agent.** ANSI-escape prompt-injection against coding agents (and via MCP output) is a documented, largely unaddressed attack class; terminals render escapes, they don't defang them for the agent. Evidence: Embrace The Red "Terminal DiLLMa," Trail of Bits "Deceiving users with ANSI terminal codes in MCP," infosecin. [embracethered][tob][infosecin]

5. **Oversight / human-in-the-loop is bolted on OUTSIDE the terminal.** Omnara (web+mobile command center, push-to-approve, stop-runaway) and humanlayer (approval gates) prove strong demand for supervising agents, but both sit *beside* the terminal the agent runs in rather than being native to it. Evidence: Omnara, humanlayer. [omnara][humanlayer]

6. **Interop is standardized for editor↔agent (ACP) but not for terminal-as-host↔agent.** ACP spawns the agent as a subprocess from an *editor*; a terminal that is simultaneously an ACP host *and* adds terminal-native affordances (token-shaped output, sanitization, oversight, worktree panes) does not exist — Microsoft's fork only consumes ACP. Evidence: ACP spec/history; Intelligent Terminal as ACP client. [acp][inteltermforum]

7. **The orchestrator category proves the demand but none owns the terminal — and it's churning.** Every orchestrator wraps tmux/worktrees/Electron (claude-squad = tmux+worktrees; Munder Difflin/Crystal = Electron). Two notable exits — Crystal deprecated → paid Nimbalyst (Feb 2026), Vibe Kanban's backer Bloop wound down its hosted service (early 2026) — show real pull plus unsettled monetization, and a gap no incumbent has filled at the terminal layer. Evidence: munderdiffl comparison; Nimbalyst/Crystal note; Bloop shutdown note. [munder][squadmulti][squadmulti]

## Lessons from the field

**Copy:**
- **Warp's multiplexing + oversight UX**: many agents in one client, vertical tabs, per-agent status, unified notifications, mobile remote. This is what users visibly want. [warpnews][betterai]
- **cmux's concrete agent-awareness primitives**: per-workspace status (branch, PR status, ports, last notification), attention ring, jump-to-unread, standardized notifications (OSC 777 / Kitty OSC 99), scriptable browser pane for agent web actions. Directly reusable. [cmux]
- **git-worktree-per-agent** is the settled isolation pattern (claude-squad, Conductor, Crystal all converge on it). [munder][squadmulti]
- **Build on libghostty**, don't reinvent the renderer — cmux already proves the embed path; you inherit correctness + GPU speed and spend your effort on the agent layer. [cmux][libghostty]
- **Adopt ACP** as the agent interop layer so you host any agent; Microsoft made exactly this choice. [acp][inteltermforum]
- **Local-first / BYO-keys** (Wave) neutralizes the privacy objection up front. [wavegh]
- **Dual human/agent output contracts** (hf CLI renders the same command differently for agents) — pull this *into* the terminal instead of leaving it per-tool. [hfcli]

**Avoid:**
- **Forced login + default telemetry.** Warp's login wall and on-device metrics to Segment triggered sustained backlash; they had to drop the login requirement (Nov 2024) and make telemetry opt-out (still on by default). Developers treat forced accounts/telemetry as near-disqualifying. [warplift][warphn][warpseg]
- **On-by-default network AI.** iTerm2's benign, off-by-default AI was still received as if the app were "infected"; it moved AI into an isolated opt-in plugin. Ship agent networking clearly opt-in, isolated, and inspectable. [iterm2hn][iterm2plugin]
- **Alienating the "no AI in my terminal" base.** Ghostty's popularity ("a text grid, that's the whole philosophy") is evidence a large cohort wants zero AI in the core. Agent features must be strictly additive/opt-in and must not slow or complicate the plain-terminal path. [ghosttyphil][ghosttyminimal]
- **Identity creep into "ADE/IDE."** Warp's rebrand blurs "is it a terminal?" and invites direct IDE competition (Zed, Cursor, VS Code). Be explicit about owning the *terminal/host* layer, not becoming an editor. [warpnews]
- **Betting the moat on hosted services.** Crystal and Vibe Kanban's hosted offerings were wound down; the OSS/local cores survived. Local-first + OSS is the durable base. [squadmulti]

## Unknowns (could not verify)

- **Warp's exact OSS license.** Third-party guides (DeployHQ) state dual MIT/AGPLv3, but Warp's own 28 Apr 2026 newsroom page does not name a license. Unverified on a primary source. [deployhq][warpnews]
- **Warp "Oz" availability/pricing** — whether GA or waitlisted, and cost model beyond "metered AI credits." Not found.
- **Conductor and Omnara license / OSS status** — not stated in any source I found.
- **Adoption / market-share numbers** for any product — no hard figures surfaced; all "popularity" claims are qualitative.
- **MOLTamp** appears as a "most Claude-aware terminal" but every mention traces to moltamp.com's own marketing blog. I could not independently verify it exists as a real, widely-used product — treat as vendor self-promotion until confirmed.
- **Stealth/unreleased efforts.** Searches for a from-scratch agent-first terminal surfaced only cmux, agent-terminal, Warp, and Microsoft's fork. I cannot prove no stealth startup is building the exact concept.
- **medevel's "17 Open-Source Terminals for the AI-Agent Workflow"** returned HTTP 403; I could not read the full inventory, so there may be additional niche terminals not captured here.

## Citations

- [warpnews] Warp open-sources its ADE: https://www.warp.dev/newsroom/2026/4/28/warp-open-sources-its-agentic-development-environment
- [deployhq] Warp guide (license claim): https://www.deployhq.com/guides/warp
- [betterai] Warp runs multiple agents: https://betterai.dev/warp-terminal
- [warplift] Warp lifting login requirement: https://www.warp.dev/blog/lifting-login-requirement
- [warphn] Warp no-login (HN): https://news.ycombinator.com/item?id=42247583
- [warpseg] Warp telemetry→Segment issue: https://github.com/warpdotdev/Warp/issues/1346
- [wavegh] Wave Terminal (Apache-2.0), repo: https://github.com/wavetermdev/waveterm ; docs: https://docs.waveterm.dev/
- [inteltermforum] Microsoft Intelligent Terminal 0.1 (Windows Terminal fork, ACP): https://windowsforum.com/threads/microsoft-intelligent-terminal-0-1-ai-agents-via-an-opt-in-windows-terminal-fork.421898/ ; recap: https://www.techtimes.com/articles/317761/20260604/microsoft-intelligent-terminal-ships-build-2026-ai-agent-fork-leaves-mainline-terminal-alone.htm
- [vscodeshell] VS Code shell integration / terminal IntelliSense: https://code.visualstudio.com/docs/terminal/shell-integration ; https://deepwiki.com/microsoft/vscode/6.3-terminal-shell-integration-and-suggestions
- Zed Terminal Threads / parallel agents: https://chatforest.com/reviews/zed-1-0-ai-code-editor-parallel-agents-rust-review/ ; live-output discussion: https://github.com/zed-industries/zed/discussions/51326
- [ghosttyphil] Ghostty philosophy / no AI: https://moltamp.com/blog/best-terminal-for-ai-agents-2026/ ; [ghosttyminimal] Terminal Trove interview: https://terminaltrove.com/blog/terminal-trove-talks-with-mitchell-hashimoto-ghostty/
- [libghostty] Libghostty extraction: https://mitchellh.com/writing/libghostty-is-coming
- [cmux] cmux (AGPL-3.0, built on libghostty): https://dev.to/arshtechpro/cmux-the-native-macos-terminal-built-for-running-ai-coding-agents-in-parallel-52il
- [agentterm] agent-terminal (MIT, Tauri): https://github.com/DaniAkash/agent-terminal
- [danielvaughan] Agent-aware terminals framework (Warp/cmux/Ghostty/Kitty/WezTerm): https://codex.danielvaughan.com/2026/04/29/agent-aware-terminals-codex-cli-warp-cmux-ghostty-choosing-terminal-emulator/
- Tabby/Hyper/Rio extensibility: https://moltamp.com/blog/best-tabby-terminal-plugins-2026/ ; https://terminaltrove.com/compare/terminals/
- [iterm2hn] iTerm2 AI backlash: https://news.ycombinator.com/item?id=40458135 ; [iterm2plugin] AI plugin page: https://iterm2.com/ai-plugin.html
- [acp] Agent Client Protocol: https://github.com/agentclientprotocol/agent-client-protocol ; overview: https://blog.marcnuri.com/agent-client-protocol-acp-introduction
- [munder] Orchestration tools compared: https://munderdiffl.in/blog/claude-code-orchestration-tools-compared/
- [squadmulti] Best tools to run multiple Claude Code agents (Crystal→Nimbalyst, Bloop shutdown): https://munderdiffl.in/blog/best-claude-code-multi-agent-tools/
- claude-squad license (AGPL-3.0): https://github.com/smtg-ai/claude-squad/blob/main/LICENSE.md
- Vibe Kanban (Apache-2.0): https://github.com/BloopAI/vibe-kanban
- [omnara] Omnara command center: https://www.producthunt.com/products/omnara ; stop runaway agent: https://omnaradocs.com/task/blog/stop-runaway-claude-code-agent-omnara-app
- [humanlayer] HumanLayer HITL: https://deepwiki.com/humanlayer/humanlayer
- [alies] "Stop wasting 89% of tokens on CLI noise": https://alies.dev/articles/cli-output-for-ai/
- [infoq] Patterns for AI-agent-driven CLIs: https://www.infoq.com/articles/ai-agent-cli/
- [hfcli] hf CLI agent-optimized output: https://huggingface.co/blog/hf-cli-for-agents
- [embracethered] Terminal DiLLMa (ANSI prompt injection): https://embracethered.com/blog/posts/2024/terminal-dillmas-prompt-injection-ansi-sequences/
- [tob] ANSI codes in MCP: https://blog.trailofbits.com/2025/04/29/deceiving-users-with-ansi-terminal-codes-in-mcp/
- [infosecin] ANSI escape sequences undermine AI coding agents: https://infosecin.com/?p=62
