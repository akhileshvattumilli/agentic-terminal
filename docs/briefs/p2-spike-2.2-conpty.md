# Spike 2.2 — Windows/ConPTY minimal spike

Ordered 2026-08-03, P2 Wave 1 (roadmap `docs/roadmap/phase-2-session-daemon.md` task 2.2).
Deliverables: `daemon/spikes/conpty.md` (the FINDING) + `daemon/spikes/conpty-spike/` (a
STANDALONE cargo project — do NOT add it to the workspace `Cargo.toml`; it must not affect
`cargo test --workspace` at the repo root). This machine is Windows 11 — the empirical arm runs
fully here; the Win11 floor means winpty is dropped, confirm and record that.

## Acceptance (from the roadmap, expanded)

1. **Spawn + echo**: `portable-pty` ConPTY spawn of a real shell (cmd and PowerShell both), write a
   command in, read output back through the PTY. Record the portable-pty version you pin.
2. **Resize**: `master.resize(PtySize)` — Windows has no SIGWINCH; resize is an API call. Prove the
   child sees the new size (e.g., `mode con` / `$Host.UI.RawUI.WindowSize` after resize).
3. **The load-bearing measurement — resize-triggered conhost buffer reflow.** Resize the PTY while
   scrollback content exists and capture what conhost re-emits. The claim to test: reflow arrives
   as VT sequences that a VT PARSER absorbs correctly while a raw byte-log would double-count or
   corrupt. Feed the captured stream through a real VT implementation (a minimal grid built on
   `wezterm-term`/`termwiz` or `alacritty_terminal` — either is fine for a spike; note which, since
   2.5's bake-off is separate) and show final-screen correctness vs the naive byte-log reading.
4. **In-band resize mode 2048**: query/check whether ConPTY supports mode 2048 in-band resize
   notifications (DECSET 2048), BEFORE the VT grid assumes a resize model. Emit the query, read the
   response, record exactly what came back on this Win11 build (name the OS build number).
5. **Reader/writer shape note**: record any blocking-read/handle-lifetime gotchas hit with
   portable-pty on Windows (dedicated reader thread behavior, EOF on child exit, drop order) — 2.4's
   I/O bridge design consumes this.

Every claim MEASURED with pasted output. If a behavior is flaky, run it three times and say so.
Findings that contradict the roadmap's assumptions are MORE valuable than confirmations — report
them loudly rather than bending the result.

## Rules

- Work ONLY in your worktree. You own `daemon/spikes/conpty.md` and `daemon/spikes/conpty-spike/**`;
  nothing else. The root workspace must be untouched — verify `git diff <base> --stat` shows only
  your paths before each commit.
- The spike crate is throwaway-quality by design, but the FINDING doc is permanent — its claims
  must be reproducible from the spike crate (`cargo run` targets per experiment, named in the doc).
- `cargo test --workspace` at the repo root must still pass 341/0/1 at your tip (you touched
  nothing in the workspace — verify it anyway and paste the totals).
- Absolute paths; `git -C <abs>` everywhere; cwd resets between tool calls. No verdict through a
  pipe — file + bare exit code. NEVER invoke the `claude` CLI. LOCAL-ONLY: never push.
- Spawned shells: kill every child you spawn before finishing; verify no orphaned conhost/cmd/pwsh
  processes remain from your runs (process-tree check, paste it).

## Report

Status; commit SHAs; per-acceptance-item verdict with pasted evidence; the portable-pty version
and OS build; the reader/writer gotcha list for 2.4; the mode-2048 answer; anything that
contradicts the roadmap's assumptions.
