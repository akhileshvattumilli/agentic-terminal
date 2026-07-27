# How coding agents interact with shells/terminals today — and where it hurts

Research leg for the agent-forward terminal. Evidence-first; every substantive claim is cited at the bottom, and anything I could not verify is in **Unknowns**.

---

## 1. Execution models — Claude Code vs Codex CLI

| Dimension | **Claude Code** (Bash tool) | **Codex CLI** (`exec` / unified_exec) |
|---|---|---|
| Language / arch | TS/Node CLI; closed source | Rust CLI; open source (openai/codex) |
| Shell session | **One persistent shell process** kept alive across tool calls; cwd, env, created files persist. Sources `~/.bashrc`/`~/.zshrc`/`~/.profile` at start and applies aliases/functions to every call. [1][2] | Each model-issued command is spawned as a child under the sandbox; sandbox boundaries are inherited by spawned subprocesses (git, package managers, test runners). [5][6] |
| Transport | **Pipes, not a PTY.** Reference implementation is `Popen(stdin=PIPE, stdout=PIPE, stderr=STDOUT)` with a per-command sentinel line to detect completion. No terminal emulator: control sequences are captured literally. [1][4] | Command output captured and returned to the model as tool result; not a user-facing PTY. Exact transport not documented (see Unknowns). [5] |
| ANSI / control chars | **Not interpreted.** `\r` (carriage return) is kept literally, so a 100-step progress bar arrives as 100 concatenated states. Open request #13637 asks them to add a headless emulator (xterm.js) precisely because this doesn't exist today. [4] | Community issues (#14879) propose stripping ANSI before truncation, implying raw ANSI reaches the model today. [7] |
| Output truncation | Default **30,000 chars**, **middle-truncation** (keeps head+tail, drops middle). Raise via `BASH_MAX_OUTPUT_LENGTH` up to a **150,000-char** hard ceiling. Undocumented until users filed #19901. [2][3] | Fixed built-in default fallback when the model omits per-call `max_output_tokens`; described as "large enough that routine commands add a lot of low-value output." Configurable `tool_output_token_limit` truncates/summarizes over budget. A proposal to expose a global `default_max_output_tokens` (#20861) was **closed as not planned**. [7][8][9] |
| Timeouts | Default **2 min**, model can request up to **10 min** (`timeout` param); overridable via `BASH_DEFAULT_TIMEOUT_MS` / `BASH_MAX_TIMEOUT_MS`. On timeout the command is **moved to background** rather than killed. [2] | Timeout enforced by harness; specifics config-dependent (Unknowns). |
| Background tasks | `run_in_background: true`; poll via BashOutput/Monitor; managed with `/tasks`. Intended for dev servers / watch builds. [2] | Not a first-class documented equivalent; long-runners are a known pain point. |
| Sandboxing | API docs push isolation onto the caller ("run in a container/VM, least-privileged user, treat every command as untrusted"). The CLI adds an OS-level sandbox layer, but exact current mechanism/flags are version-dependent (Unknowns). [1] | **Platform-native, first-class:** macOS **Seatbelt** (`sandbox-exec`); Linux/WSL2 **bubblewrap (bwrap) + seccomp**, with **Landlock** as supplement/legacy fallback; Windows Sandbox or the Linux impl under WSL2. Testable via `codex debug seatbelt` / `codex debug landlock`. [5][6][12] |
| Sandbox modes | Permission modes (ask / accept-edits / bypass); not the same OS-level filesystem model as Codex. | **read-only**, **workspace-write** (default; local writes in-workspace, network off by default), **danger-full-access**. [5] |
| Approval model | Interactive permission prompts per tool/command class; `!`-prefix hand-off (below). | **Approval policy** decoupled from sandbox: **untrusted / on-request / on-failure / never**. Sandbox = what's *technically* allowed; approval = *when to ask*. [5] |
| Interactive input | **Cannot** run `vim`, `less`, password prompts, or anything reading stdin — explicitly listed as a limitation. [1] | Same class of limitation; TUI/stdin-driven commands are not driven by the model. [7] |

**The host-terminal split (verified, and central to your product thesis):** When a human runs Claude Code inside their terminal, the commands Claude executes do **not** run in that visible host shell. Claude Code spawns its **own child shell** (on Windows it always spawns its own Git Bash process) and runs commands there; the human sees a rendered summary in the TUI, not live shell I/O. The **only** path that runs in the user's actual interactive shell is the human-typed `!`-prefix (bash mode), whose output is then injected back into the conversation context. [11][14] So today there are effectively **two disjoint execution surfaces** — the agent's piped child shell and the human's PTY — and nothing sits between them to observe, dedupe, or summarize. That gap is exactly where a terminal-layer product would intercept.

---

## 2. Failure-mode catalog (terminal-origin token/time burn)

Measured byte→token ratio for ASCII shell output is a remarkably stable **~4.0 chars/token** (from the benchmarks in [15]), which anchors all estimates below.

| # | Failure mode | What happens | Evidence | Token/time cost |
|---|---|---|---|---|
| F1 | **Progress bars / `\r` redraws** (npm, pip, docker pull, buildkit) | Agent captures every redraw frame instead of the final line, because `\r` isn't interpreted | Claude Code #13637 (xterm.js request); [16] | Measured: ANSI+progress spam **54,000 B → 27 B** after cleanup ≈ **13,477 tokens** wasted on one command [15] |
| F2 | **Repeated / monotonic log spam** | Duplicate lines and counters (e.g. `seq`, retry loops, verbose installers) copied verbatim | [15] | `seq 1 20000`: **108,894 B ≈ 27,197 tokens** for zero signal; repeated logs **145,000 B ≈ 36,224 tokens** [15] |
| F3 | **Pagers** (`git log`, `git diff`, `less`, `man`) | Command opens an interactive pager expecting a TTY → **hangs forever** (no sentinel/EOF), or dumps full buffer | Zed #42943 ("git commands with pager hang forever"); Copilot-IntelliJ #1364 (GIT_PAGER=cat leak); git core.pager [17][18][19] | Full timeout burned (up to 2–10 min in CC) + a wasted turn; or a full-buffer dump truncated at 30k |
| F4 | **Interactive prompts** (password, `y/N`, `git rebase -i`, `npm init`, `gh auth`) | Reads stdin the agent can't supply → **session wedges with no timeout**, invisible to remote users | Claude Code #70294, #27294, #33313; docs limitation [1][a][b][c] | "Single biggest reliability cliff running Claude Code remotely" [a]; whole session stalls |
| F5 | **Watch modes / dev servers** (`npm run dev`, `vite`, `tsc -w`) | Never returns → blocks the one persistent shell; sentinel never arrives | Docs: "a command that waits for input blocks the session forever"; mitigated only by remembering `run_in_background` [1][2] | Blocks entire agent until timeout unless agent pre-emptively backgrounds it |
| F6 | **REPLs** (`python`, `node`, `psql`, `mysql`) | Waits for stdin; same wedge as F4 | Docs limitation [1] | Session stall |
| F7 | **Huge build/test logs** | Full webpack/tsc/pytest/CI logs blow past 30k-char cap; **middle-truncation can hide the actual error line** | #19901; docs "Handle large outputs" [1][3] | Est. a 6,000-line failing build ≈ **~90k tokens raw**; truncated to ~7.5k tokens of possibly-wrong slice → forces re-runs |
| F8 | **Colored / ANSI-decorated output** (`git status`, `ls --color`, jest) | Escape codes consume tokens and add zero signal; sometimes defeat the model's parsing | Codex #14879 (`git status`, `ls -l` called out); [16] | Part of the 54k→27 B class in F1; #15718 estimates **50–80%** of some formatted MCP/tool output is display-only |
| F9 | **Lost / buried exit codes** | stdout+stderr interleaved into one text blob; success/failure must be inferred from prose, not read from a status field | Reference impl merges stderr into stdout; no structured result [1] | Extra reasoning + occasional wrong success/fail calls |
| F10 | **TTY-conditional behavior** | Tools branch on `isatty()`: piped, they drop color/progress (quieter) but also change formatting, page size, or refuse to run — so the agent sees output that differs from what the human debugging alongside sees | git pager behavior [17][19]; general isatty behavior | Divergence between agent view and human view; reproduction confusion |

### Token-waste worked estimates (assumptions stated)
- **Ratio anchor:** ~4.0 chars/token, measured across four real command outputs [15].
- **`npm install` (cold, verbose):** *Estimate* — when it emits progress + deprecation warnings, ~50–90 KB → **~12k–22k tokens** raw. Ideal semantic result ("added 214 packages, 3 deprecations, 0 vulnerabilities, 8.1s") ≈ **30–50 tokens**. → **~99.7% reduction.** (Caveat: npm suppresses its animated bar when `isatty` is false, so under pipe-capture it's often quieter than under a naive PTY — a design signal, see §3.)
- **Failing CI-style build (~6,000 lines @ ~60 chars):** *Estimate* — ~360 KB → **~90k tokens** raw; Claude Code middle-truncates to 30k chars (**~7.5k tokens**) but the failing line may sit in the dropped middle → re-run. Ideal summary (error class + `file:line` + message + failing test names) ≈ **200–600 tokens.** → **>99% reduction** and removes the re-run.
- **Real deterministic-cleanup benchmarks [15]:** `ps auxww` **213,230 B → 1,008 B** (~53k tokens saved); three of four cases needed **zero LLM calls** to clean; net **+$0.74 saved** on the one case that used a Haiku extraction pass ($0.055 cost).

---

## 3. What harnesses already do — and what they can't fix alone

**Already doing (in-harness):** persistent session + sentinel completion detection [1]; middle-truncation at 30k with env overrides [2][3]; per-command timeouts that background the process [2]; `run_in_background`/`/tasks` [2]; OS sandboxing (Codex Seatbelt/bwrap; CC sandbox layer) [5][6]; approval/permission gating [5][10]; the `!`-prefix human hand-off for interactive commands [11]. An **external ecosystem** has sprung up to paper over the rest — RTK, tokf, token-goat (strip ANSI/`\r`, collapse dup lines, compress runs; claimed 70–90% savings) [15][20][21] — which is itself evidence the harness layer is insufficient.

**Cannot be fixed without terminal/PTY cooperation:**
1. **Correct progress-bar/`\r` collapse** requires interpreting the stream through a real terminal grid (a headless emulator). A harness reading a pipe has already lost the cursor semantics — it can only heuristically strip, not faithfully render final screen state. This is the open ask in #13637; it needs the terminal layer to own the emulation. [4][16]
2. **Interactive-prompt detection.** A pipe gives no signal that the far process is *blocked on stdin* vs. *slow*. Only the PTY/kernel knows the foreground process is waiting for input. Harnesses "solve" this by forbidding interactive commands and timing out — a blunt instrument that still wedges sessions (#70294). A terminal layer can expose "foreground process is awaiting input" as a first-class signal. [1][a]
3. **Exit-code-first, structured results.** Merging stderr into stdout as text is a harness choice, but a terminal layer could hand back `{exit_code, stdout, stderr, duration, screen_state}` separately so the agent never infers success from prose. [1]
4. **"What changed since I last looked"** for backgrounded processes (dev servers, watchers). Today the agent re-reads whole buffers; the terminal layer could diff. [2]
5. **One shared, observable surface.** The agent's piped child shell and the human's PTY are disjoint (§1). Neither harness can unify them; a terminal *is* the natural place to host both and let the human supervise the agent's actual I/O. [11][14]
6. **Semantic summarization at the source.** External tools truncate blindly (risking F7's hidden-error problem). A terminal that understands the command (git, npm, pytest) can summarize *losslessly for the decision* — keep the error, drop the 5,900 passing lines. [7][14][15]

---

## 4. Agent-side requirements (prioritized)

What an agent would ideally be able to *ask of* an agent-forward terminal:

1. **Exit-code-first structured result.** Every command returns `{exit_code, stdout, stderr, duration_ms, truncated:bool}` as fields, not a merged text blob. *(Removes F9; cheapest highest-value win.)*
2. **Faithful final-screen state, not redraw history.** Terminal interprets `\r`/ANSI/cursor moves and returns the rendered final buffer. *(Kills F1/F8 at the source — the #13637 ask.)*
3. **"Is the foreground process waiting for input?" signal** + the ability to answer a prompt programmatically or cleanly abort. *(Kills F4/F6 wedges — the reliability cliff.)*
4. **Command-aware semantic summarization with lossless-for-decision guarantee** (keep errors/diffs, collapse dup/progress/passing noise), with a handle to fetch the full buffer on demand. *(Attacks F2/F7/F8; avoids blind-truncation hidden-error trap.)*
5. **Native, non-blocking long-runners** (dev servers, watchers) that never occupy the main shell, plus a **"what changed since last check" diff** on their output. *(Kills F5; upgrades background tasks.)*
6. **Pager/TUI neutralization by default** (auto `--no-pager`, `PAGER=cat`, `TERM=dumb`/allocation policy) or, better, the ability to *drive* a TUI headlessly and report its screen. *(Kills F3; optionally unlocks TUI apps.)*
7. **One shared, supervisable surface** where the human sees exactly the agent's real command I/O (unifying the split in §1) with scrollback and intervention.
8. **Per-command budget/limits the agent sets** (max tokens/lines/time), with truncation that is *head+tail+"middle available on request"* rather than silent middle-drop. *(Generalizes Codex #20861 / CC `BASH_MAX_OUTPUT_LENGTH`.)*
9. **Deterministic environment normalization** (stable `TERM`, `COLUMNS`, `NO_COLOR`, `CI=1`, locale) so agent-view == human-view and output is reproducible. *(Kills F10 divergence.)*
10. **Snapshot/replay + cheap re-query of prior output** so the agent doesn't re-run a command just to re-read part of its result.

---

## Unknowns (could not verify with confidence)
- **Claude Code CLI's exact internal transport.** The *public API Bash-tool* reference uses pipes (no PTY) [1], and the CLI's observable behavior (literal `\r`, no color, #13637) is fully consistent with pipe capture — but I could not find a source confirming the closed-source CLI never allocates a PTY. Treated as strongly-inferred, not documented.
- **Claude Code CLI's current OS-sandbox mechanism/flags.** The API docs delegate isolation to the caller [1]; the CLI has added a sandbox layer, but exact current implementation (sandbox-exec vs bwrap, default on/off, flag names) is version-dependent and I did not pin it to a current primary source.
- **Codex output-truncation shape and default number.** #20861 confirms a fixed built-in default exists and was left non-configurable ("closed as not planned") [9], but the exact numeric default and whether it truncates head+tail vs middle vs summarize is not stated in the sources I read.
- **Codex default/max command timeout values** — not pinned to a primary source.
- **npm install / build-log token figures in §2** are labeled estimates anchored to the ~4.0 chars/token ratio and the one measured ANSI/progress datapoint [15]; I did not capture a raw measured `npm install` token count.
- **`on-failure` approval mode:** the sandboxing doc I fetched listed untrusted/on-request/never [5]; `on-failure` is documented in Codex's approvals material [10] but I did not see all four enumerated in a single primary source.

---

## Citations
1. Claude Bash tool (API) — https://platform.claude.com/docs/en/agents-and-tools/tool-use/bash-tool
2. Claude Code Tools reference — https://code.claude.com/docs/en/tools-reference
3. CC issue #19901 (undocumented 30k limit/truncation) — https://github.com/anthropics/claude-code/issues/19901
4. CC issue #13637 (headless terminal emulator / `\r` handling) — https://github.com/anthropics/claude-code/issues/13637
5. Codex Sandboxing — https://developers.openai.com/codex/concepts/sandboxing (redirects to learn.chatgpt.com/docs/sandboxing)
6. Codex sandbox platform impl (bwrap/seccomp/Landlock) — https://codex.danielvaughan.com/2026/04/08/codex-sandbox-platform-implementation/
7. Codex issue #14879 (reduce tokens for verbose exec; git status/ls) — https://github.com/openai/codex/issues/14879
8. Codex CLI output control / token budgets — https://codex.danielvaughan.com/2026/05/02/codex-cli-output-control-verbosity-reasoning-summaries-token-budgets/
9. Codex issue #20861 (configurable default output token limit; closed not planned) — https://github.com/openai/codex/issues/20861
10. Codex agent approvals & security — https://developers.openai.com/codex/agent-approvals-security
11. CC issue #31274 (`!` inline shell execution) — https://github.com/anthropics/claude-code/issues/31274
12. Codex Sandboxing implementation (DeepWiki) — https://deepwiki.com/openai/codex/5.6-sandboxing-implementation
13. Codex CLI performance/token overhead — https://codex.danielvaughan.com/2026/04/08/codex-cli-performance-optimization/
14. CC issue #15718 (display/context separation, 50–80% token savings) — https://github.com/anthropics/claude-code/issues/15718
15. "Claude! Stop Burning Tokens on Your Agent's Tool Output" (measured byte→token benchmarks) — https://dev.to/marcosomma/claude-stop-burning-tokens-on-your-agents-tool-output-1cpl
16. "ANSI Spinners, Progress Bars, Decorations — All Gone" — https://dev.to/ji_ai/ansi-spinners-progress-bars-decorations-all-gone-2p0j
17. Zed issue #42943 (git pager hangs forever) — https://github.com/zed-industries/zed/issues/42943
18. Copilot-IntelliJ #1364 (GIT_PAGER=cat leak) — https://github.com/microsoft/copilot-intellij-feedback/issues/1364
19. Git core.pager wrangling — https://medium.com/pragmatic-programmers/git-config-core-pager-807e17d64243
20. token-goat (multi-agent token-burn reducer) — https://github.com/DFKHelper/token-goat
21. RTK CLI token reduction — https://meshworld.in/blog/ai/claude/rust-token-killer-rtk/
a. CC issue #70294 (interactive prompts hang session, no timeout, remote) — https://github.com/anthropics/claude-code/issues/70294
b. CC issue #27294 (surface interactive CLI prompts) — https://github.com/anthropics/claude-code/issues/27294
c. CC issue #33313 (permission prompts not displayed → hang) — https://github.com/anthropics/claude-code/issues/33313
