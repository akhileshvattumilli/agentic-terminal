# Session checkpoint — 2026-08-05: Wave 3 resumed

Supersedes nothing; `RESUME-2026-08-04.md` remains the state-of-record until the Wave 3 record
is written. This is a mid-flight checkpoint so the session is recoverable if it dies again.

## Trunk verified independently

`p1-l2-mcp` @ `1651989`: **442 passed / 0 failed / 4 ignored** across 29 test binaries
(orchestrator ran `cargo test --workspace`, redirected to file, totals summed from
`test result:` lines). This matches `RESUME-2026-08-04.md` exactly — that document is trustworthy.

All three Wave 3 leg worktrees were clean and on their documented tips at resume. Nothing was
lost when the org spend limit killed the 2026-08-04 session.

## Three legs dispatched in parallel, file-disjoint by ownership

| Leg | Worktree | Tip at dispatch | Agent | Charge |
|---|---|---|---|---|
| 2.7 OSC133 | `~/agentic-terminal-p2-osc` | `b97f6f8` | `osc-impl` (opus/high) | Resolve the ~193-line unreviewed post-report delta `ec5d56c..b97f6f8`: keep / amend / drop with reasoning per hunk |
| 2.11 recorder | `~/agentic-terminal-p2-rec` | `e052737` | `rec-impl` (opus/high) | Score the dead agent's commit against every acceptance item in the brief; finish what is missing |
| 2.9a input-state | `~/agentic-terminal-p2-instate` | `fd2d898` | `instate-impl` (opus/high) | Assess inherited work; **no verdict inside `fd2d898` may be trusted until re-derived**; state finish-or-redo explicitly |

Every brief carried: absolute paths only (cwd resets between tool calls), `git clone` not `cp -r`
for scratch, agent-unique scratch prefixes (`osc-impl-` / `rec-impl-` / `instate-impl-`),
prove-the-mutant-COMPILED on every bite-check, never read a verdict through a pipe, never run
`cargo fmt`, LOCAL-ONLY / never push, never invoke `claude -p`, and the standing invitation to
escalate rather than do bad work.

## Cross-leg routing done at dispatch

- Into 2.9a: **a bare PowerShell session emits ZERO OSC133 marks** (2.7 measurement, arm 1 of
  `daemon/spikes/osc133-powershell.md`). On an unconfigured shell the layered signal reduces to
  cursor-position + output-quiescence alone. The feasibility matrix must carry that row.
- Held for 2.8's brief: the OSC133 command span is a **byte-range anchor, NOT a command string**
  (PSReadLine render traffic lives inside it). Also: assess `CommandEnvelope` as 2.8's anchor.

## Progress observed

- **2.7**: committed `98ff8e3` — "resolve the post-report delta — keep the capture, drop the
  health API". Net vs `b97f6f8`: `osc133.rs` -43, `powershell-wt-profile.json` +3/-1,
  `osc133_2_7.rs` +214 (tests), `osc133-powershell.md` +43. Worktree clean. Report requested;
  review gate deliberately NOT dispatched until the report lands and the leg is frozen — a
  reviewer pointed at a tree a live implementer may still edit is the exact failure this repo
  logged three times in one cycle on 2026-08-04.
- **2.11**, **2.9a**: in flight, no report yet.

## Merge order (unchanged)

2.7 first, then 2.11, then 2.9a. Expect a mechanical `lib.rs` module-list union conflict on the
second and third. Verify every merge with
`git merge-base --is-ancestor leg/<name> p1-l2-mcp` — never trust "Already up to date".

## After Wave 3

Record into `docs/p1-step1-rulings.md` + supersede `RESUME-2026-08-04.md`, then the convergence
chain: **2.8** (diff-since-mark) -> **2.9b** (on the 2.9a finding) -> **2.10** -> **2.12**
(L3 MCP) -> **2.14** (Codex adapter, owner-gated on V4 authenticated-session validation).

## Owner-only items, unchanged and accumulating

V4 Codex validation; Gap 20 (`truncate.rs:197`, why §12 criterion 3 is FAIL rather than waived);
1.9b funding (~$26, and its tuner must read 2.6's threshold-crossing mechanism first); the token
thesis UNPROVEN (§12 3b and 5 both waived 2026-08-03); the `bench/corpus` Windows checksum gate;
Leg R probe.
