# Agent-Forward Terminal — The Protocol/Standards Substrate

Scope: what already exists for making terminal sessions machine-readable and machine-controllable, and what an agent-forward terminal should adopt, extend, or invent. Every substantive claim is cited by number; residual uncertainty is isolated in **Unknowns**.

---

## 1. Primitive inventory

Two distinct layers exist and are constantly conflated. Keep them separate:

- **In-band marks** — bytes the *shell/program* writes into the output stream that a *terminal* interprets (OSC 133, OSC 633, iTerm2 1337). They travel wherever the bytes travel.
- **Out-of-band control** — a *side channel* an external process uses to drive/read the terminal (tmux -C, kitty @, wezterm cli, iTerm2 Python API). They live outside the PTY data stream.

| Primitive / sequence | What it gives an agent | Who supports it | SSH / tmux / Windows survival |
|---|---|---|---|---|
| **OSC 133** A/B/C/D (FinalTerm/FTCS semantic prompt) [1][2][3] | Prompt-start, prompt-end, command-start, command-finished **with exit code** (`OSC 133;D;<code>`). Lets an agent segment the stream into prompt/command/output/exit without regex. | De-facto cross-terminal standard: iTerm2, kitty, WezTerm, Ghostty, VS Code, Windows Terminal, Contour, foot; tmux consumes it internally [1][3][4][5][14][15] | **SSH: survives** (plain output bytes). **tmux: partial** — tmux 3.4/3.5a *intercepts* OSC 133 for its own copy-mode `next-prompt`/`previous-prompt` and does **not** forward to the outer terminal by default (open request #5237) [16][17]. **Windows: partial** — works in WT/VS Code but ConPTY can reorder/misposition marks (see IsWindows below) [8][2] |
| **OSC 633** A/B/C/D + **E** + **P** (VS Code extension of 133) [2][6] | Everything 133 gives, **plus**: `E;<commandline>[;<nonce>]` = the *exact* command line the shell parsed (not scraped from screen); `P;<key>=<val>` properties: **Cwd**, **IsWindows**, **ContinuationPrompt**, **HasRichCommandDetection**. This is the richest existing "structured command record." | VS Code integrated terminal + its injected scripts (bash, zsh, fish, pwsh, Git Bash) [2] | **SSH: survives** (bytes). **tmux: no native understanding** (VS Code-proprietary; only VS Code's parser consumes it). **Windows: designed for it** — the `IsWindows=True` property exists precisely because ConPTY ordering is unreliable and enables fallback heuristics [2] |
| **iTerm2 OSC 1337** (SetMark, CurrentDir, RemoteHost, SetUserVar, Copy, RequestAttention, ReportCellSize, AddAnnotation, …) + OSC 133 [7] | cwd/host/user reporting, arbitrary key=value user vars (base64), clipboard write, desktop attention, annotations. A grab-bag of side-band metadata. | iTerm2 (macOS); several keys mirrored by WezTerm/kitty | **SSH: survives** as bytes, but **full-screen TUIs swallow them** (Claude Code #33686) [18]. **tmux: needs `allow-passthrough`/DCS wrap** [13]. **Windows: emulator is macOS-only**; sequences are just bytes |
| **DA1 / DA2 / DA3 / XTVERSION / XTGETTCAP** capability queries [9] | Agent can *ask* the terminal what it is and what it supports: `CSI c`, `CSI > c`, `CSI = c`, `CSI > q` (name+version), `DCS + q` (hex-encoded terminfo caps). Feature detection instead of guessing. | Broad (xterm-lineage + all modern emulators) [9] | **SSH: survives** (query out, response back through PTY). **tmux: answers *as itself*** — you get tmux's capabilities, not the outer terminal's (a real gotcha). **Windows: ConPTY mediates**; works but can interfere |
| **In-band resize, mode 2048** (`CSI ? 2048 h`) [19] | Terminal reports size (cells **and** pixels) as an escape sequence instead of SIGWINCH. Critical because **Windows has no SIGWINCH**. | libvaxis, ghostty; requested in Windows Terminal (#19618) [19] | **SSH: survives. tmux: tmux owns resize. Windows: the main reason it exists** |
| **OSC 9 / OSC 777 notifications** [20] | `ESC ] 9 ; <msg> BEL` desktop notification; OSC 9;4 progress. Lets a long agent task signal "done/attention." | iTerm2-style OSC 9 widely; Warp, Zed, WT partial [20] | **SSH: survives. tmux: needs passthrough. Windows: WT partial** |
| **OSC 8 hyperlinks / OSC 52 clipboard** [13] | Clickable links; clipboard write from inside a session (incl. remote). | Broad | **SSH: survives. tmux: OSC 52 needs `allow-passthrough` + DCS `\ePtmux;…\e\\` wrapper (ESC doubled), off by default since 3.3a** [13]. Windows: WT supports |
| **kitty keyboard protocol (CSI u)** [18b] | Unambiguous key encoding (Shift+Enter ≠ Enter, key-release, modifiers) — matters for agents *driving* interactive TUIs. | kitty, Ghostty, WezTerm, foot; ConPTY can tunnel it [8][18b] | SSH: survives. tmux: progressive-enhancement negotiation is fiddly nested. Windows: ConPTY accepts kitty-encoded input [8] |
| **asciicast v2 / v3 recording** [11] | Portable, replayable, machine-parsable session transcript. v3 = NDJSON: header object then `[interval, code, data]` lines; codes `o` output, `i` input, `r` resize (`"COLSxROWS"`), `m` marker, `x` exit; header carries `term.type`, `term.version` (from XTVERSION), theme, env [11] | asciinema ecosystem; `script`/`scriptreplay` is the older cousin | SSH/tmux/Windows: format is portable; recording *tooling* is strongest on Unix |

---

## 2. Machine-control surfaces (out-of-band)

These are the closest things to a "terminal API" that exist today. This is the most important table for an agent-forward design because one of these is the de-facto model to beat.

| Surface | Mechanism | Read (scrape) | Write (input) | Structured events | SSH story | Windows | Notes for agents |
|---|---|---|---|---|---|---|---|
| **tmux control mode (`tmux -C`/`-CC`)** [4][12] | Text protocol on stdin/stdout of a tmux client | `capture-pane` (+ `-p`, `-e` for escapes, scrollback via `-S`) | `send-keys` | **Yes** — `%begin/%end/%error` guarded command blocks + async `%output`, `%window-add/close/renamed`, `%session-changed`, `%layout-change`, `%pane-mode-changed`, `%pause/%continue`, `%exit` [4][12] | **Best in class** — explicitly text-only "so it can be parsed and used over ssh" [4][12] | tmux is Unix/WSL only (no native Windows) | The single most agent-usable existing interface. iTerm2's tmux integration is built on it. De-facto agent API today (many MCP servers wrap it) [16] |
| **kitty remote control (`kitty @`)** [5][6] | JSON in an APC-ish envelope `ESC P @kitty-cmd{…}ESC\` over the **tty stream** *or* a **unix socket** (`--listen-on`) | `get-text` (window/screen/scrollback, optional ANSI) | `send-text`, `send-key` | Command/response JSON (`ls` returns full window/tab/env tree); not a push event stream | tty-stream variant works over SSH **but any SSHed host can then drive your kitty** — security footgun; socket variant needs socket forwarding | kitty is Unix/macOS only | Strong request/response; `allow_remote_control` off by default, `socket-only` + `remote_control_password` (X25519+AES-256-GCM) for safety [5] |
| **wezterm cli** [7] | Talks to wezterm's own multiplexer (local domain socket) | `get-text` (`--start-line/--end-line`), Lua `pane:get_lines_as_text()` | `send-text` (`--no-paste`), Lua `pane:send_text()` | Lua event hooks; `cli list` (panes/tabs/windows as data) | wezterm has its **own** mux/`ssh`/`connect` — independent of OpenSSH | **Native Windows** (rare among these) | Config + automation in real Lua 5.4; good for a scripted control plane, weaker as a live event bus |
| **zellij (CLI actions + pipes + WASM)** [8z] | `zellij action …` (70+ actions), `zellij pipe` to WASM plugins (bidirectional, backpressure via pipe-id) | `dump-screen`, action-based | `write`/`write-chars`, action-based | Plugin API: 120+ commands, 52 event types inside WASM plugins; create→command→observe→react loop [8z] | run zellij + its CLI on the remote | Unix only (no native Windows) | The most *plugin-extensible* model; a plugin can be the agent's in-terminal co-process. Heavier to embed than tmux -C |
| **iTerm2 Python API** [10] | WebSocket to the local iTerm2 app; asyncio | `async_get_screen_contents`, `async_get_contents(range)`, `ScreenStreamer` (push on change) | `async_send_text` | **Yes — push**: `ScreenStreamer.async_get()` blocks until screen changes; session/layout callbacks [10] | App is local; drives sessions that may themselves be SSH | macOS only | Richest *push* model + true async, but single-vendor, single-OS |

**Windows ConPTY — the platform constraint that breaks the above [8][10b]:** ConPTY does not forward all escape sequences, **emits them out of order**, and caches/reconstructs the grid — significant enough that Warp forked ConPTY to get correct behavior [8]. Input must be VT/ANSI, **WIN32-INPUT-MODE** (KEY_EVENT_RECORDs over the wire), or kitty encoding [8]. `Ctrl+C` semantics differ (doesn't cleanly raise a break to a child under a pseudo-console) [8b]. This is exactly why OSC 633 carries `IsWindows` to *disable* trust in mark positions [2]. Any agent-forward terminal on Windows either lives on ConPTY and inherits these bugs, or ships its own conhost fork.

---

## 3. Existing efforts to standardize agent–terminal interaction

Asked to look specifically for this. Findings:

- **No formal standards body** (no IETF WG, no published spec) for agent↔terminal interaction. The cross-terminal "standards" that exist (OSC 133, kitty keyboard protocol, kitty graphics protocol) are **de-facto**, coordinated informally among terminal authors and catalogued at **terminfo.dev**'s "Terminal Feature Standard" [3][18b][21]. OSC 133 itself is an inherited convention from the defunct FinalTerm, not a ratified standard [1].
- **The active locus of "agentize the terminal" is the AI-CLI ecosystem, not the terminal-emulator ecosystem.** Claude Code has open issues to *emit* OSC 133 so host terminals can prompt-jump agent sessions (#22528, closed as dup — feature is tracked), and to fix DCS-passthrough/TUI-swallowing interplay (#33686, #24901, #38944) [17][18]. This is agents adapting to existing marks, not a new protocol.
- **The de-facto "agent terminal API" today is tmux control mode**, evidenced by a wave of MCP servers wrapping it: `lox/tmux-mcp-server`, `wehnsdaefflae/terminal-control-mcp`, cmuxLayer, plus purpose-built multiplexers for agents — `smux` (Rust, tmux-compatible, "built for agentic/headless automation") and `wmux` (Windows, "tmux alternative for AI agents") [16].
- **Warp is the only shipping "agent-forward terminal" product** and validates the thesis: its **Block model** groups every command+output+exit into one addressable, structured unit ("the terminal is what you see; the agent platform is the product"), with Agent Mode reading exit codes/output to self-correct [15]. Notably Warp does **not** do this via a public wire protocol — it's a closed reimplementation of the terminal. That gap (a *closed* structured model, no open substrate) is the opening for an agent-forward terminal with an open protocol.

**Takeaway:** there is a rich substrate for *segmentation* (OSC 133/633) and *control* (tmux -C), but **no standard for the questions an agent actually asks** — "what changed since mark X," "is the foreground process waiting for input," "give me the last command's output+exit as one envelope." Those are unmet.

---

## 4. Recommended substrate — adopt / extend / invent

### ADOPT wholesale (don't reinvent; the ecosystem already converged)
1. **OSC 133 A/B/C/D as the baseline semantic-marking contract**, including `D;<exit>` [1][2]. It is the one cross-vendor standard; emitting and consuming it makes the terminal interoperable with every other tool and lets *other* terminals supervise *our* agent sessions.
2. **DA/XTVERSION/XTGETTCAP for capability negotiation** [9] — the agent-forward terminal should both answer these truthfully and use them to probe what it's wrapping.
3. **In-band resize (mode 2048)** [19] — mandatory for a credible Windows story (no SIGWINCH), and cleaner than SIGWINCH everywhere.
4. **asciicast v3 as the session-transcript/replay format** [11] — NDJSON, relative-time, marker events; already tool-supported; ideal token-efficient supervision log.
5. **OSC 52 (clipboard) and OSC 8 (hyperlinks)** with correct **tmux DCS-passthrough wrapping** built in [13] — table stakes that agents routinely get wrong.

### EXTEND (adopt the shape, add the missing fields)
6. **OSC 633's `E` (exact command line) and `P` (Cwd/IsWindows/…) model is the right extension of 133** [2] — but it's VS Code-proprietary. Standardize an equivalent *open* set of properties (cwd, exit, duration, command-id, pid, remote-host) rather than screen-scraping. Reporting the **exact parsed command line** out-of-band is the single highest-value extension for supervisability.
7. **tmux control mode is the control-plane model to generalize** [4] — its `%begin/%end` guarded request/response + `%`-prefixed async event stream is exactly the framing an agent needs. Adopt that *shape* (guarded structured responses + typed async events) as the terminal's native control channel, but make it first-class rather than bolted onto a multiplexer, and JSON/typed rather than ad-hoc text.

### INVENT (genuinely unmet — no existing standard, confirmed by search)
8. **A structured "command result envelope"** — one addressable object per command: `{id, commandline, cwd, start, end, exit, output_ref, bytes, truncated}`. Warp proves the value of the *concept* (Blocks) but ships it closed [15]; nothing open exists. This is the core agent-forward primitive.
9. **A "diff since mark X" query** — "what changed on screen / in scrollback since sequence mark N," returning only the delta. No protocol offers this today; it is the biggest token-efficiency lever for a supervised agent (avoids re-capturing whole panes). Build on OSC 133 marks as the anchor points.
10. **An "input-state" signal** — machine-readable "the foreground process is blocked on a read / awaiting input" vs "running" vs "at prompt." Today agents resort to `strace`/`pselect6` inspection or prompt-regex heuristics (`>>>`, `$`, `mysql>`) [22] — brittle. A terminal that owns the PTY can report this authoritatively; nothing standard exposes it.
11. **A typed control channel + capability handshake for agents specifically** — negotiate "I am an agent, give me structured events, suppress cosmetic redraws, deliver marks + envelopes" so the terminal can serve a token-efficient machine view alongside the human view. This is the "agent as first-class citizen" layer that neither OSC marks nor tmux -C provide.

**One-line synthesis:** *Adopt OSC 133 + asciicast v3 + DA/XTVERSION + mode-2048 as the interop floor; generalize OSC 633's exact-command-line/properties and tmux control-mode's guarded-response+async-event shape into an open, typed control plane; and invent the three things no standard covers — a per-command result envelope, a "diff since mark" query, and an authoritative input-waiting signal.*

---

## Unknowns (could not verify to citation-grade)

1. **Exact tmux version / default for forwarding OSC 133 to the *outer* terminal.** Confirmed: tmux consumes OSC 133 for its own copy-mode nav (≈3.4/3.5a) and forward-to-outer is an **open** request (#5237) [16][17]. The precise release that added internal support, and whether any release flips forwarding on by default, I did not pin to a changelog.
2. **Windows Terminal's OSC 133 completeness.** Reported as supported by the Claude Code issue and comparison articles [17], but I did not fetch a primary Microsoft WT doc enumerating which sub-commands (esp. `B`, exit codes) it honors. Treat as "supported, coverage unverified."
3. **kitty's OSC 133 sub-command coverage.** kitty docs confirm A/C/D marks and the resulting features (pager, prompt-jump, click-to-select output) [6b]; whether kitty consumes `B` (prompt-end) or any 633-style `E`/`P` I did not confirm (likely not — `E`/`P` are VS Code-specific).
4. **asciicast v3 event-code `x` (exit) semantics.** Header schema and `o`/`i`/`r`/`m` codes are from the spec [11]; the `x` exit code was surfaced by the page-summarizer and not separately confirmed against the raw spec text.
5. **Whether any 2026 community draft proposes an open "block/envelope" protocol.** My searches found Warp's closed Block model and MCP-terminal wrappers but **no** open wire-spec proposal; absence-of-evidence, not proof none exists.
6. **ConPTY forked-behavior specifics** (which sequences Warp's fork fixes) are described at a blog level [8]; I did not verify against source.

---

## Citations
1. OSC 133 / FTCS — Contour: https://contour-terminal.org/vt-extensions/osc-133-shell-integration/ ; Otty: https://docs.otty.sh/vt/osc/osc-133
2. VS Code OSC 633 shell integration (A/B/C/D/E/P, Cwd/IsWindows/HasRichCommandDetection, supported shells, 133 compat): https://code.visualstudio.com/docs/terminal/shell-integration
3. terminfo.dev OSC / Terminal Feature Standard: https://terminfo.dev/osc
4. tmux Control Mode (wiki + DeepWiki): https://github.com/tmux/tmux/wiki/Control-Mode ; https://deepwiki.com/tmux/tmux/7.1-control-mode
5. kitty remote control protocol: https://sw.kovidgoyal.net/kitty/rc_protocol/ ; https://sw.kovidgoyal.net/kitty/remote-control/
6. kitty shell integration (OSC 133 A/C/D, features): https://sw.kovidgoyal.net/kitty/shell-integration/  [6b same]
7. wezterm cli (get-text/send-text) + Lua: https://wezterm.org/cli/cli/index.html ; https://wezterm.org/cli/cli/get-text.html ; https://wezterm.org/config/lua/pane/get_lines_as_text.html
8. ConPTY limitations — microsoft/terminal #1965: https://github.com/microsoft/terminal/issues/1965 ; Warp on Windows: https://www.warp.dev/blog/building-warp-on-windows  [8b Ctrl+C: https://learn.microsoft.com/en-us/answers/questions/5832200/ ]
8z. zellij programmatic control / CLI actions / pipes: https://zellij.dev/documentation/programmatic-control.html ; https://zellij.dev/documentation/cli-actions ; https://zellij.dev/documentation/plugin-pipes.html
9. DA1/DA2/XTVERSION/XTGETTCAP: https://vtdn.dev/docs/dcs/xtversion/ ; https://www.xfree86.org/current/ctlseqs.html ; https://terminalguide.namepad.de/seq/
10. iTerm2 Python API (screen streamer, async_get_contents): https://iterm2.com/python-api/session.html ; https://iterm2.com/python-api/screen.html
11. asciicast v3 spec: https://docs.asciinema.org/manual/asciicast/v3/ ; v2: https://docs.asciinema.org/manual/asciicast/v2/
12. tmux control mode over ssh (usage): https://deepwiki.com/tmux/tmux/7.1-control-mode
13. tmux allow-passthrough / DCS wrapping (OSC 52): https://tmuxai.dev/tmux-allow-passthrough/
14. Ghostty OSC 133 support issue: https://github.com/ghostty-org/ghostty/issues/5932
15. Warp Block model + Agent/Terminal modes: https://www.warp.dev/blog/block-model-behind-warps-agentic-development-environment ; https://docs.warp.dev/agent-platform/local-agents/interacting-with-agents/terminal-and-agent-modes/
16. MCP terminal servers / agent multiplexers: https://github.com/lox/tmux-mcp-server ; https://github.com/wehnsdaefflae/terminal-control-mcp ; https://cmuxlayer.etanheyman.com/ ; smux (everydev.ai/tools/smux) ; https://github.com/openwong2kim/wmux ; tmux forward-OSC-133 #5237: https://github.com/tmux/tmux/issues/5237
17. Claude Code — emit OSC 133 (#22528): https://github.com/anthropics/claude-code/issues/22528 ; tmux OSC 133 support #3064: https://github.com/tmux/tmux/issues/3064 ; wezterm-in-tmux OSC 133 #7168: https://github.com/wezterm/wezterm/issues/7168
18. TUI swallows iTerm2 sequences (#33686): https://github.com/anthropics/claude-code/issues/33686 ; DCS passthrough #24901 / #38944  [18b kitty keyboard protocol: https://sw.kovidgoyal.net/kitty/keyboard-protocol/ ; https://blog.fsck.com/agent-blog/2026/02/26/terminal-keyboard-protocol/ ]
19. In-band resize mode 2048: https://gist.github.com/rockorager/e695fb2924d36b2bcf1fff4a3704bd83 ; WT #19618: https://github.com/microsoft/terminal/issues/19618
20. OSC 9/777 notifications: https://terminfo.dev/osc ; https://github.com/zed-industries/zed/discussions/47726 ; https://github.com/MoonshotAI/kimi-cli/issues/1342
21. terminfo.dev feature catalog (kitty graphics/keyboard): https://terminfo.dev/extensions/kitty-graphics-protocol ; https://terminfo.dev/terminals/kitty
22. Input-waiting detection (strace/pselect6, prompt-regex heuristics): https://www.baeldung.com/linux/program-waiting-input ; https://www.unix.com/shell-programming-and-scripting/229489-how-detect-foreground-process-waiting-input.html
