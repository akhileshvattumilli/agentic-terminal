# Task 1.0 live-probe harness

Measurement scaffolding for the six P1 probes (P1–P6) that settle the L2 payload contract.
Everything here runs against the **installed** Claude Code CLI in throwaway scratch project
directories; nothing in this folder is product code and nothing here is installed for the user.

## Safety rules this harness obeys (from the P0 method)

- Every probe session runs in a **scratch project directory** under `probes/scratch-*/` with a
  **project-local** `.claude/settings.json`. User-scope config (`~/.claude/settings.json`,
  `~/.claude.json`) is never read or written, and `claude mcp add` is never invoked.
- Hook `command` paths use **forward slashes**. A backslash path silently never fires on
  Windows, because CC wraps every hook in `/usr/bin/bash -c` (P0 finding, `bench/overhead/early-findings.md` §3).
- `node.exe` is invoked by absolute quoted path. Bare `npm`/`npx`/`node` are unreliable under
  `CreateProcess` (Windows PATHEXT gotcha, P0 axis (a)).
- Scratch directories are gitignored; only the captured **fixtures** and the written results are
  committed.

## Deterministic oracle

P1, P2 and P5 read the tool_result back out of the **session transcript JSONL**
(`transcript_path`, present in every hook payload) and byte-compare. The model's rendered answer
is never admissible evidence for these — a model may paraphrase or omit a marker for reasons that
have nothing to do with platform truncation.

## Contents

| File | Role |
|---|---|
| `hook-probe.js` | stand-in for `mfd hook post`: captures the raw payload, optionally returns an arbitrary `updatedToolOutput` |
| `run-probe.ps1` | creates a scratch project, registers the project-local hook, runs `claude -p`, collects payloads + transcript |
| `read-transcript.js` | extracts tool_use / tool_result records from a transcript JSONL for byte-comparison |
| `results/` | per-probe written results (committed) |

Captured payloads that become contract fixtures are copied to
`crates/mfd/tests/fixtures/post-payload-*.json` and wired into `crates/mfd/tests/contract.rs`.
