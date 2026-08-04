# Spike 2.1 — Codex sandbox: can a manifoldd-owned process's I/O be read?

Ordered 2026-08-03, P2 Wave 1 (roadmap `docs/roadmap/phase-2-session-daemon.md` task 2.1).
Deliverable: `daemon/spikes/codex-sandbox.md` — a FINDING document, not code. This spike exists so
task 2.3 does not commit to a spawn model that Codex's sandbox forbids.

## The question, precisely

Phase 2's task 2.14 makes Codex CLI a second client of `manifoldd` via MCP. The unknown: when
Codex runs under its sandbox (Seatbelt on macOS, Landlock/seccomp on Linux), can it talk to a
daemon-owned PTY session at all — specifically:
1. Can a sandboxed Codex process connect to a local IPC socket (UDS / named pipe) owned by an
   unsandboxed daemon?
2. Does the sandbox distinguish MCP-spawned child processes (stdio transport — the daemon as an
   MCP server Codex spawns) from a pre-existing daemon Codex connects OUT to?
3. If blocked: what are the ACTUAL denial messages / sandbox profile rules responsible?
4. Which spawn shape survives: daemon-spawns-Codex, Codex-spawns-daemon-as-MCP-server (stdio), or
   Codex-connects-to-socket?

## Hard platform constraint — state it, don't hide it

This machine is Windows 11. Seatbelt and Landlock DO NOT RUN here. So this spike is:
- **Empirical where possible on Windows**: install/run of Codex CLI is permitted ONLY if it needs
  no account, no API key, and no payment. If it requires credentials, do NOT sign up for anything —
  document what the empirical run would need and move on. Codex's sandbox behavior ON WINDOWS
  (does it sandbox at all? many tools disable sandboxing on Windows) is itself a finding worth
  having, since 2.14's dev environment is this machine.
- **Source-derived for macOS/Linux**: the Codex CLI is open source (github.com/openai/codex).
  READ THE ACTUAL SANDBOX CODE — the Seatbelt profile strings, the Landlock ruleset construction —
  and cite file paths + line-anchored permalinks at a pinned commit. Answer questions 1-4 from the
  profile rules themselves (e.g., does the Seatbelt profile allow `network-outbound` to local
  sockets? does the Landlock ruleset cover AF_UNIX connect?).
- **An explicit VALIDATION CHECKLIST**: the exact commands a macOS or Linux machine must run later
  to confirm each source-derived claim, with expected pass/fail per claim.

Label EVERY claim in the finding as MEASURED (ran here), SOURCE-DERIVED (cited code), or INFERRED
(reasoned — keep these to a minimum and mark them loudly). A source-derived claim about sandbox
behavior is a prediction, not a measurement — the checklist is what converts them later. Do not
let the finding read stronger than its evidence.

## Rules

- Work ONLY in your worktree. Deliverable file + nothing else; you own `daemon/spikes/codex-sandbox.md`
  and nothing outside `daemon/spikes/`.
- WebSearch/WebFetch for the Codex repo and docs: allowed and expected. Pin what you cite (commit
  SHA). Prefer reading source over reading blog posts about source.
- NEVER invoke the `claude` CLI. Nothing that spends money or creates accounts. Repo LOCAL-ONLY:
  never push, never add a remote.
- Absolute paths; `git -C <abs>` everywhere; cwd resets between tool calls.
- It is always OK to report BLOCKED with findings. An honest "cannot be answered from Windows,
  here is the exact checklist" beats a confident guess.

## Report

Status; commit SHA; the finding's verdict on each of questions 1-4 with its evidence label;
the recommended spawn shape for 2.3 (or "cannot recommend without the Linux/macOS run" if that is
the truth); the validation checklist; anything that surprised you.
