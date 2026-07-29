# Manifold — Next Steps (written 2026-07-27, at Phase 1 build-complete)

**For whoever picks this up next — human or agent, this machine or another.**
State when written: `p1-l2-mcp` @ `3ee6296`, all build tasks 1.0–1.10 merged, 322 tests / 0 failed,
clippy clean. Repo LOCAL-ONLY: never push, never add a remote. A fresh session should read
`docs/HANDOFF-p1.md` first (short, authoritative for status), then this file for what to do.

**Every remaining step is owner-gated. Nothing below is buildable work an agent should start
unprompted** — the code phase is done; what remains is decisions, money, and real-world use.

---

## Step 1 — Owner makes four calls (blocks everything else)

Full context for each: `docs/p1-open-decisions.md`. The calls, with the orchestrator's
recommendations:

| # | Decision | Options | Recommendation |
|---|---|---|---|
| 1 | The `if` allowlist can't see zero-exit wrappers (`npx jest`, `./ci.sh`, `make`, `pytest`) — the exact class the 1.4e detector guards | (a) widen the allowlist + re-measure coverage · (b) drop the predicate, early-exit in-hook · (c) keep it narrow, restate the §12 claim honestly | **(b)** — wrapper names are unbounded, so an allowlist is the wrong shape at any width; ~140 ms/command is the honest price and dogfood will show if it hurts |
| 2 | `TestRunnerFailure` has zero retention evidence (every fixture is passthrough under its own thresholds) | order one small fixture-track leg to grow a fixture past thresholds · or accept NO EVIDENCE into the gate memo | **order the leg** — it is cheap (one agent session, no quota) and unblocks §12 criterion 3 |
| 3 | Fund the 1.9b benchmark sweep? 60 real `claude -p` invocations, ~$26 floor, 1.5–4 h of paid quota | full sweep · `--trials 1` shape-check (~12 invocations) · defer until after dogfood | **`--trials 1` first**, full sweep only if the shape looks sane. NEVER run without explicit owner approval — it spends real money |
| 4 | Ratify item 11: `mfd init`/`uninstall` PRINT the `claude mcp add`/`remove` lines instead of invoking the CLI (roadmap 1.7(ii)/1.8 wording not met as written) | ratify print-only · or order the CLI-invoking version (~15 lines) | **ratify print-only** — one paste at install beats shipping `claude mcp remove` inside an installer |

If decision 1 = (a) or (b), or decision 2 = "order the leg": that is ONE more small implementation
leg. Run it exactly like the others — worktree off `p1-l2-mcp`, brief in `docs/briefs/`, review
gate per `docs/agent-workflow.md`, merge on APPROVE.

## Step 2 — Install Manifold on the dogfood machine (~2 min, owner runs)

```bash
cd <repo>          # the p1-l2-mcp checkout
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release -p mfd -p mfd-mcp
./target/release/mfd init        # registers hooks user-scope; PRINTS one `claude mcp add` line — run it
```

Safety nets: `MANIFOLD_DISABLE=1` = instant no-op; `./target/release/mfd uninstall` = full removal.
If this machine's Claude Code is NOT 2.1.220, run the 1.10 cross-version job
(`bench/verify-cc-versions/`) BEFORE trusting shaping — several load-bearing behaviors are
undocumented and version-specific.

## Step 3 — Dogfood burn-in (task 1.11 — owner only, 1–2 weeks wall-clock)

Use Claude Code normally for real work. Duties (they are §12 evidence, from the roadmap task):
- ≥5 real sessions; note the date any time the kill-switch is needed (that is itself a data point).
- Once, early: confirm hooks fire (run any `git` command in CC; `~/.manifold/buf/` gains a dir).
- Once: eyeball open-decisions item 13 — hooks still fire on a settings file carrying two
  `matcher: "Bash"` groups (the shape `mfd init` leaves when the user had an empty Bash group).
- END of period: measure (i) shaped-command rate, (ii) net session token delta INCLUDING MCP
  recovery calls, (iii) added latency/session. **Denominator MUST come from session transcript
  JSONL, never store counts** (with `if` live the store never sees unmatched commands). This is
  scripted work an agent can do — hand it the transcripts.

## Step 4 — §12 gate memo, then the P2 decision

Write `docs/p1-gate.md` mirroring `docs/p0-gate.md`: each §12 criterion (the standing table at the
bottom of `docs/p1-open-decisions.md` is the checklist), the real numbers beside the overhead cost,
PASS/FAIL each. Rules already committed: the net token delta must be positive to claim the token
thesis; a P2 greenlight without it must state an explicit infrastructure rationale in the memo —
never a silent pass on corpus medians. **No P2 work (including the 2.1/2.2 spikes) before §12
clears.**

> [!note] DONE 2026-08-03 — this step is history; the rule above was honoured, not bypassed
> `docs/p1-gate.md` was written and the owner greenlit Phase 2 with an explicit infrastructure
> rationale, waiving two criteria (§12 3b and 5) rather than silently passing them. **The token
> thesis is therefore still UNPROVEN** — see `docs/p1-open-decisions.md`. Phase 2 is now deep into
> Wave 3, so the "no P2 work" instruction below reads as contradicted if this file is opened on its
> own. It is not: it was lifted by a recorded decision. **Current state lives in the newest
> `docs/RESUME-*.md`, not here.**

## Step 5 — Only after the gate: Phase 2 kickoff

`docs/roadmap/phase-2-session-daemon.md`. First moves per the roadmap: the 2.1 ∥ 2.2 spikes
(disjoint, cheap), then 2.6 PTY re-validation gates everything downstream (2.7/2.9/2.11 fan-out).

## Loose ends parked (do opportunistically, none block the gate)

- cargo-dist config UNVALIDATED — on a machine where `dist` installs, run `dist plan`
  (`dist/README.md` names the keys most likely wrong).
- npm wrapper: no real `npm install` lifecycle ever run; placeholders (package name, release URL)
  need owner naming before any release.
- Windows code signing: prerequisites listed in `dist/README.md`; long pole = Microsoft org
  identity validation (days). Then re-run 1.0-oh arm 3 against the signed binary.
- `crates/mfd/src/hook/store.rs:23-28,:67` — stale "pruning is task 1.7" comments (one-liner).

## Standing rules (repeat them in every brief)

Never push / no remotes. `MANIFOLD_HOME` = scratch dir in every test. No 1.9b sweep without owner
approval. Never `claude mcp remove` (use `/mcp disable`). Restore mangled work from a scratchpad
copy — never any `git checkout` variant. Review-gate every leg; bite-check every new test; ask
"does anything conclude from an absence?"
