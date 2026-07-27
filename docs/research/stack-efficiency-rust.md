# Research annex — Efficiency-First Stack Re-Decision (Rust)

Date: 2026-07-24. Produced by 3 parallel web-research legs after the owner directive re-opening spec §10: *100% priority on runtime efficiency + lightweight footprint; macOS + Windows first-class; lightweight setup*. This annex is the evidence base for Spec v1.1 §10. All claims cited inline.

**Combined verdict:** Rust core is not just viable — every layer has a mature, converged crate, the latency numbers force the hook binary to be native, and direct architectural precedents exist (`wezterm-mux-server`, `shpool`). TypeScript survives only in the P3 browser UI.

---

## Leg 1 — Hook binary latency + distribution (latency-dist)

**Bottom line:** The hard latency gate (≤ max(200ms, 10% of command runtime), paid on *every* Bash tool call, twice — PreToolUse + PostToolUse) rules out Node/Bun/Deno for the hook binary. Ship the hook as a **Rust native binary invoked in Claude Code's "exec form"** (no shell). Distribute primarily via a **cargo-dist-generated dependency-free one-line installer** (mirroring Claude Code's own install UX), with an **npm package (optionalDependencies + postinstall fallback)** as a parallel channel to preserve `npx manifold init`. Code-sign the Windows binary (Azure Trusted Signing, ~$120/yr) to cut Defender/SmartScreen friction *and* reduce per-spawn AV-scan latency.

### Q1 — Process cold-start latency across runtimes

Native binaries have **sub-millisecond runtime init**; managed JS runtimes are 1–2 orders of magnitude slower, and the gap is *worst on Windows*.

**Bare-process runtime init** (Intel i5, Linux) [bdrung/startup-time]: C (gcc): **0.26 ms** · Go: **0.41 ms** · Rust: **0.51 ms** · Python 3: 25.84 ms.

**JS runtime cold start** (2024–2026 benchmarks): **Node.js ~50–120 ms** local hello-world (200–600 ms in Lambda; V8 is "optimized for long-running processes, not startup") [strapi, daily.dev, dev.to/jsgurujobs] · **Bun ~8–15 ms** (JavaScriptCore optimizes startup) [strapi, daily.dev] · **Deno ~40–80 ms** [daily.dev, medium/modexa]. A hyperfine hello-world **Rust** run measured **14.0 ms ± 1.0 ms** end-to-end including spawn/measurement noise [hyperfine docs].

**Windows amplifies the native advantage.** No `fork()`; heavyweight `CreateProcess()`. Process creation on Windows is **>20× slower than Linux** (macOS ~10×), and is "*very* sensitive to background services such as Windows Defender" — a Raspberry Pi 3 out-launches a stock Win10 Ryzen 1800X box [bitsnbites, gitforwindows].

**Verdict:** Rust (or Go) clears the gate with huge margin; Node/Deno risk blowing a 200 ms budget on Windows at 2 spawns/command + possible shell + Defender scan. Bun is the only JS option in the plausible range but still ~15–30× a native binary's init.

### Q2 — Overhead composition of a hook (30 KB JSON payload)

- JSON parse is negligible at 30 KB: serde_json runs ~300–440 MB/s → **~0.08 ms** [serde-rs/json-benchmark, simdjson]. Pipe I/O of 30 KB likewise sub-ms.
- **Process spawn + runtime init is essentially the entire cost.** A Node hook pays 50–120 ms to do ~0.1 ms of work. Optimizing code *inside* the hook is pointless; the only lever is what you spawn and whether a shell spawns with it.

### Q3 — Distribution for a <5-minute install (macOS + Windows)

**(a) npm optionalDependencies pattern (esbuild/Biome/Turborepo/swc/Rollup):** per-platform packages with `os`/`cpu` fields; wrapper package + JS shim preserves `npx manifold init`. Real gotchas: npm lockfile bug (#4828 lineage) omits platform optional deps → `npm ci` on another arch silently skips them (bit Rollup/Vite/swc) [npm/cli#8320, vitejs/vite#16656]; `--no-optional` disables silently; executable bit lost via GitHub artifact upload. **Industry mitigation: ship BOTH optionalDependencies and a postinstall download fallback** [Sentry].

**(b) cargo-dist / cargo-binstall:** cargo-dist generates shell + PowerShell one-line installers, npm, Homebrew, MSI from one config + release CI [axodotdev]. cargo-binstall requires the user to have cargo — wrong audience.

**(c) Homebrew tap + Scoop/winget:** trivial to self-publish; good secondary channels.

**Audience reality check:** Claude Code's **recommended install is now its own dependency-free native installer** (`curl …/install.sh | bash` / `irm …/install.ps1 | iex`); npm is a legacy channel — **you cannot assume `npx` exists** [code.claude.com/docs/setup]. CC itself is a native binary distributed via the same optionalDependencies pattern on npm — proof the pattern works for this audience [note.com].

### Q4 — Windows Defender / SmartScreen

Unsigned new binaries get "Windows protected your PC" prompts; reputation resets each update; rustup itself has triggered SmartScreen [rust-lang/rust#56815]. Defender real-time scanning adds per-spawn latency exactly where the gate lives [bitsnbites]. **Azure Trusted Signing ~$9.99/mo (~$120/yr)**, no USB token; EV certs $400–900/yr [gdgsoft, textslashplain].

### Q5 — Claude Code hook execution details

From the official hooks reference [code.claude.com/docs/en/hooks]:
- Default command-hook timeout 600 s (a ceiling — a slow hook silently taxes every command).
- **Shell form vs exec form (the key lever):** without `args`, the command string is run via a shell — "sh -c on macOS/Linux, **Git Bash on Windows, or PowerShell when Git Bash isn't installed**" → an extra slow shell spawn per invocation. With `args` set (**exec form**), "Claude Code resolves `command` as an executable on PATH and spawns it directly … There is no shell."
- You pay it **twice per command** (PreToolUse + PostToolUse both matching Bash).
- The **`if` field skips the spawn entirely** when its predicate doesn't match — docs explicitly note "avoiding the process spawn overhead."
- Hooks run in parallel; identical handlers deduplicated; input arrives as JSON on stdin.

---

## Leg 2 — Rust terminal core (rust-core)

**BLUF:** A headless PTY-owning session daemon with per-session VT grids is a *solved architecture* — WezTerm's `wezterm-mux-server` and Google's `shpool` are direct precedents. Two non-obvious calls: (a) the "obvious" headless VT crate (`vt100`) is wrong for a lightweight footprint; (b) bridge blocking PTY readers into tokio with a dedicated thread.

### Q1 — Cross-platform PTY

**`portable-pty` (WezTerm's crate) is the maintained standard**: `PtySystem`/`native_pty_system()`/`PtyPair`/`CommandBuilder`/`PtySize`; ConPTY on Windows, `openpty` on Unix [docs.rs/portable-pty]. Alternatives lose: `pty-process` is Unix-only; `winpty-rs`/raw conpty are Windows-only building blocks; `pseudoterminal` is unproven.

**Gotcha:** `portable-pty` returns a **blocking** reader (`Box<dyn Read + Send>`) — bridge via dedicated OS thread → `tokio::mpsc` (the accepted pattern) [users.rust-lang.org, wezterm #3739].

**ConPTY quirks:** no SIGWINCH on Windows — resize is `master.resize(PtySize)` (ResizePseudoConsole) [microsoft/terminal #14975, #1156]; resize triggers conhost buffer reflow (a VT grid absorbs it; a byte-log shows artifacts) [vscode #247385]; historical reordering largely mitigated on modern Windows; **Win11 floor → drop winpty entirely** [node-pty DeepWiki].

### Q2 — Headless VT grid (highest-leverage decision)

| Crate | Headless fit | Damage tracking | crates.io | Caveat |
|---|---|---|---|---|
| **`wezterm-term`** | Excellent (designed for it) | Yes (`termwiz` `Surface`/`Change`) | **No** (git-dep; [publish issue #6663]) | Powers a real headless mux server |
| **`alacritty_terminal`** | Good | **First-class** | Yes | Heavier deps ("wontfix" [#8523]); no API-stability promise |
| **`vt100`/`shpool_vt100`** | OK | Partial | Yes | **AVOID — shpool is abandoning it** ("bugs we don't know how to fix and a structural issue with memory usage") [shpool-vterm] |
| **`vte`** (parser only) | Build-your-own | You build it | Yes | Lightest, most work (zellij's path) |

`wezterm-term` + `termwiz` is the best architectural fit: `advance_bytes` feed, cells+scrollback, and `Surface`'s `Change` log = damage tracking AND the daemon→client delta protocol from one primitive. Consume as pinned git dep (`tattoy-wezterm-term` is a 3rd-party republish). `alacritty_terminal` is the pragmatic crates.io fallback. **OSC 133 envelopes don't need the VT crate** — scan A/B/C/D (FTCS, de-facto standard: iTerm2/WezTerm/Kitty/Ghostty/VS Code) straight from the byte stream, keeping the VT choice reversible [semantic-prompts spec, ghostty].

### Q3 — Async runtime + IPC

**tokio multi-thread** (only mature x-plat async IPC). Per-session pattern: PTY spawn → dedicated reader thread (blocking read) → mpsc → grid task (`advance_bytes`, asciicast append, OSC133 scan, `broadcast` deltas) → writes via mpsc → writer thread. **IPC: `interprocess`** (unified local socket: UDS + Windows named pipes, tokio support) [github/kotauskas]; `parity-tokio-ipc` thinner alternative; length-prefixed serde framing (shpool-protocol precedent). **Awaiting-input detection: no portable syscall** — layer OSC 133 phase + cursor-at-prompt + output-quiescence over the grid.

### Q4 — Supervisor UI pairing

**Tauri v2 + xterm.js** if a native shell is wanted: ~600 KB core, 3–15 MB installers, ~20–100 MB idle RAM vs Electron's 80–150 MB installers / 150–300 MB RAM (~96% smaller, ~75% less RAM; Hoppscotch 165→8 MB) [pkgpulse, rustify, digitalapplied]. Direct precedents: Terax (7 MB, Tauri+React+xterm.js+portable-pty), tauri-terminal, tauri-plugin-pty, Terminon. **Even lighter legit option: `manifoldd` serves a localhost web app (browser as client) — zero native UI binary.** Electron off the table.

### Q5 — Exemplars

- **WezTerm** — the blueprint: portable-pty + wezterm-term/termwiz + mux + `wezterm-mux-server` (headless emulation server, GUI hot-attach). Copy the emulation-core-independent-of-GUI split.
- **shpool** — the *lightweight* blueprint: daemon-owned subshells, in-memory VT render, no steady-state rendering, replay on reattach. Copy the model, avoid its VT crate.
- **Zellij** — own `Grid` on `vte`: proof build-your-own works, at real cost. **Rio** — GPU rendering, avoid pulling wgpu. **Warp** — custom GPU grid, opposite of lightweight.

### Q6 — Binary size & startup

```toml
[profile.release]
opt-level = "z"      # or "s" if "z" regresses the hot path
lto = true
codegen-units = 1
panic = "abort"
strip = true
```
Real results: 18→7 MB, 14→<4 MB, ~40% cold-start improvement [min-sized-rust, Perf Book, shane-o.dev]. Keep hook binaries `regex`/`tokio`-free where possible. **Daemon uses `opt-level = 3`** (throughput) — the size profile is for the many-small-spawn layer.

---

## Leg 3 — Rust MCP + shaping engine (rust-mcp)

**BLUF:** `rmcp` is mature and official; `vte`/`avt` cover shaping; `memchr`/`serde_json`/ring buffers are best-in-class. No blockers.

### MCP SDK
**`rmcp` (modelcontextprotocol/rust-sdk) — the official Rust MCP SDK.** v2.2.0 stable (2026-07), 3.0 beta in flight; ~3.45M downloads/month, used by 2,096 crates; stdio first-class (`serve(stdio())`); macro-driven tools (`#[tool]`/`#[tool_router]`/`#[tool_handler]`, typed params via schemars); requires tokio. Pin the version (fast-moving, breaking changes across majors); feature-gate to `server,macros,transport-io` [lib.rs/crates/rmcp, github/modelcontextprotocol/rust-sdk, shuttle.dev guide]. Alternatives (rust-mcp-sdk, mcp-protocol-sdk, pmcp) far behind. Hand-rolling stdio JSON-RPC is a few hundred lines if ever needed — unnecessary.

### ANSI/VT shaping — two honest layers, both needed
- **`vte` 0.15** (Alacritty's Paul-Williams state machine): structured `Perform` callbacks for CSI/OSC/DCS — right engine for the cheap deterministic passes [docs.rs/vte].
- **`strip-ansi-escapes` is insufficient alone** — it removes sequences but does NOT resolve `\r` overwrite or cursor-movement progress redraws [docs.rs].
- **"Final visible text" honestly requires a minimal grid: `avt` (asciinema's virtual terminal, v0.18, Apache-2.0)** — `Vt::feed_str()` → `text()`/`lines()`/`dump()`; parse-and-buffer only, exactly the shaping use case; shares lineage with asciicast [docs.rs/avt]. `vt100` is the alternative but avt is purpose-matched. Never hand-reimplement CR/cursor semantics.

### Stream processing
`memchr` 2.7 (SIMD scanning, >10× naive) [BurntSushi/memchr]; `VecDeque`/`circular-buffer` for bounded head/tail truncation windows; hand-rolled adjacent-run dedup (last-line + run-count); `ahash`/`rustc-hash` only if non-adjacent dedup ever needed.

### asciicast v3
Spec published & stable (asciinema 3.0) [docs.asciinema.org/manual/asciicast/v3]. NDJSON: header line (`{"version":3,"term":{...}}`) + `[interval, code, data]` events (`o`/`i`/`r`/`m`/`x`; **interval = delta seconds**). **No v3 Rust crate exists** (the `asciicast` crate is v2-only) — hand-roll a ~30-line writer over serde_json; use error diffusion on deltas per spec guidance.

### JSON perf
**serde_json wins at 30 KB payloads** — ~1.6× *faster* than simd-json on small docs; simd-json needs mutable padded buffers; 26,916 vs 66 dependents [AnnikaCodes benchmarks, ecton.dev]. `sonic-rs` only if a profiler ever says otherwise.

### Secret redaction
`redaction` crate's policy model (mask, keep-first/last-N) + a **curated ~20–40 pattern subset** from secrets-patterns-db (1,600+ gitleaks-compatible regexes) compiled into ONE `regex::RegexSet` — never the full DB on the hot path [github/sformisano/redaction, mazen160/secrets-patterns-db].

---

## Committed stack table (feeds spec §10)

| Layer | Choice |
|---|---|
| Hook + CLI binary (`mfd`) | Rust, no tokio, size profile; exec-form registration + matcher/`if` |
| Shaping lib (`crates/shape`) | `vte` (cheap passes) + `avt` (progress collapse) + `memchr` + bounded ring windows + `RegexSet` redaction |
| Envelope/types (`crates/protocol`) | serde structs, `ts-rs` → TS types for the UI |
| Daemon (`manifoldd`) | tokio multi-thread; `portable-pty` (ConPTY-only Win11); reader-thread→mpsc bridge; VT grid `wezterm-term`+`termwiz` (pin rev) w/ `alacritty_terminal` fallback (2.5 bake-off); OSC133 scanned beside the grid; `interprocess` IPC; hand-rolled asciicast-v3 writer; `rmcp` MCP (pinned, `server,macros,transport-io`); `opt-level=3` |
| Supervisor UI (P3) | Browser app (TS + xterm.js) served by `manifoldd` over localhost; Tauri v2 = optional later gate; no Electron |
| Distribution | cargo-dist: one-line `curl`/`irm` installer (primary), npm wrapper (optionalDeps + postinstall fallback, parallel), Homebrew/Scoop/winget (convenience); Azure Trusted Signing on Windows |

## Sources (merged)

Latency/startup: github.com/bdrung/startup-time · strapi.io/blog/bun-vs-nodejs-performance-comparison-guide · daily.dev/blog/javascript-runtimes-bun-vs-node-js-vs-deno-comparison · dev.to/jsgurujobs (2026 runtime benchmarks) · medium.com/@Modexa (runtime race) · github.com/sharkdp/hyperfine · bitsnbites.eu/benchmarking-os-primitives · gitforwindows.org/windows-vs-linux-fork-and-exec-semantics · tech-insider.org/python-vs-rust-2026 · dev.to/aws/cold-starts-are-dead-5fod
Hooks/install: code.claude.com/docs/en/hooks · code.claude.com/docs/en/setup · note.com/ai__worker/n62363d3d3414 · nxcode.io (install guide 2026)
npm/binaries: blog.sentry.io/publishing-binaries-on-npm · deepwiki.com/evanw/esbuild/6.2-platform-specific-binaries · github.com/npm/cli/issues/8320 · github.com/vitejs/vite/issues/16656
Rust dist/signing: axodotdev.github.io/cargo-dist · github.com/cargo-bins/cargo-binstall · github.com/volks73/cargo-wix · ivaniscoding.github.io/posts/rustpackaging2 · github.com/rust-lang/rust/issues/56815 · learn.microsoft.com (SmartScreen reputation) · gdgsoft.com (Azure Trusted Signing cost) · textslashplain.com (Authenticode 2025)
PTY/VT: docs.rs/portable-pty · docs.rs/pty-process · github.com/andfoy/winpty-rs · github.com/michaelvanstraten/pseudoterminal · users.rust-lang.org (portable-pty blocking reader) · github.com/wezterm/wezterm/discussions/3739 · devblogs.microsoft.com (ConPTY intro) · github.com/microsoft/terminal/issues/1156 · github.com/microsoft/terminal/discussions/14975 · github.com/microsoft/vscode/issues/247385 · deepwiki.com/microsoft/node-pty (ConPTY/winpty) · github.com/wezterm/wezterm (termwiz, #6663) · crates.io/crates/termwiz · lib.rs/crates/tattoy-wezterm-term · crates.io/crates/alacritty_terminal · github.com/alacritty/alacritty/issues/8523 · github.com/alacritty/vte · github.com/shell-pool/shpool · github.com/shell-pool/shpool-vterm · deepwiki.com/zellij-org/zellij · github.com/raphamorim/rio
IPC/async: github.com/kotauskas/interprocess · github.com/paritytech/parity-tokio-ipc · docs.rs/tokio (named_pipe) · docs.rs/shpool-protocol · docs.rs/tokio-anon-pipe
UI: pkgpulse.com/guides/electron-vs-tauri-2026 · rustify.rs/articles/rust-tauri-vs-electron-2026 · digitalapplied.com (desktop apps 2026) · github.com/emee-dev/terax-ai-tauri-terminal · github.com/marc2332/tauri-terminal · crates.io/crates/tauri-plugin-pty · github.com/Shabari-K-S/terminon
OSC133/recording: deepwiki.com/ghostty-org/ghostty (OSC 133) · gitlab.freedesktop.org/Per_Bothner/specifications (semantic-prompts) · wezterm.org/shell-integration · docs.asciinema.org/manual/asciicast/v3 · blog.asciinema.org/post/three-point-o · crates.io/crates/asciinema · github.com/LegNeato/asciicast-rs
MCP/shaping/JSON/redaction: lib.rs/crates/rmcp · docs.rs/crate/rmcp · github.com/modelcontextprotocol/rust-sdk · shuttle.dev (stdio MCP in Rust) · mcp-find.org (protocol handbook) · docs.rs/vte · docs.rs/strip-ansi-escapes · docs.rs/vt100 · docs.rs/avt · github.com/asciinema/avt · github.com/mmastrac/vt-push-parser · docs.rs/crate/memchr · docs.rs/circular-buffer · docs.rs/ringbuffer · github.com/AnnikaCodes/rust-json-parsing-benchmarks · ecton.dev/rust-json-ecosystem · docs.rs/simd-json · docs.rs/sonic-rs · github.com/sformisano/redaction · crates.io/crates/secretscan · github.com/mazen160/secrets-patterns-db · github.com/gitleaks/gitleaks
Binary size: github.com/johnthagen/min-sized-rust · nnethercote.github.io/perf-book · shane-o.dev/articles/rust-binary-size
