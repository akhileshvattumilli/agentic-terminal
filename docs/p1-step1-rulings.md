# Phase 1 — Step-1 rulings (decided 2026-07-28)

Rulings on the four owner decisions in `docs/NEXT-STEPS.md` Step 1. Each records what was decided,
why, and what it costs. Where a ruling **reverses** the orchestrator recommendation carried in
`NEXT-STEPS.md`, it says so explicitly and gives the argument that changed it.

Process: draft rulings were written, then attacked by an adversarial reviewer and checked by two
read-only investigators against the code. Three draft positions did not survive. Contradictions
between agents were resolved by the ruling author reading the code directly; those are marked
**[verified directly]**.

---

## Ruling 1 — Do NOT drop the `if` predicate yet. Dogfood under the shipping config; decide the
## predicate afterward from measured data.

**This reverses `NEXT-STEPS.md:20`, which recommended option (b).** It is not a vote for the
allowlist. On product correctness (b) is still right — wrapper names are unbounded, so an allowlist
is the wrong *shape* at any width, and the risk class Phase 1 names (`./ci.sh`, `make`, `pytest`,
`npx jest`) is unguarded. The reversal is about **sequencing**, not about which end state is correct.

**What changed my mind.** The draft's strongest argument was that with the predicate live the store
never sees unmatched commands, so dogfood measures a pre-filtered population and the real
distribution is unrecoverable. Two findings killed it:

1. **The size gate deletes that argument.** Investigation showed the store write at `post.rs:113`
   precedes the passthrough decision at `post.rs:135` with no size threshold between, so dropping
   the predicate multiplies *stored buffers*, not just invocations. The fix is a size gate before
   `store_raw` — but then the store only ever sees large payloads and the distribution is invisible
   again. The revision deleted its own justification.
2. **The data is already collectable.** `NEXT-STEPS.md:52` already mandates that the dogfood
   denominator come from transcript JSONL, never store counts. The transcript records every Bash
   `tool_use` with its command string and the `tool_result` the model received — so command
   distribution, would-have-matched rate against any candidate predicate, and the share of commands
   producing large output are all derivable **today, under the current config, at zero risk**. What
   only the store adds is the exact shaped/raw byte pair. That is one column, not a lost dataset.

**And the resource actually at stake is not recoverable.** §12 criterion 5 is a one-shot: "dogfooded
1–2 weeks, no session-breaking." Changing the shipping configuration immediately before the burn-in
spends that one-shot certifying a config we might abandon, at ~170.5 ms × every Bash command in
every session (~17 s per 100-call session). The draft's own principle — decide in the direction that
keeps options open — argues against the draft.

**A draft argument that was simply wrong.** The draft claimed dropping the predicate dissolves the
unverified matcher question behind decision 3. It does not; it converts a *loud* UNVERIFIED into a
*silent mislabel*. **[verified directly]** `split_segments` (`profile.rs:341-390`) splits on `&` as
well as `|`, so `cargo test … 2>&1 | cat` yields `["cargo test … 2>", "1", "cat"]`, and segment 1
still contains `>`, which `classify.rs:168` refuses (`'<' | '>' => return Err("redirection")`). It
lands on `Generic`, pinned by `profile_1_5.rs:312-327`. Meanwhile `bench/harness/classify.mjs`
classifies the same string `test-runner-failure`. See the new gap 14.

**Attribution correction [measured 2026-07-28].** The conclusion above is right; the mechanism cited
is incomplete. `>` is refused **twice** — by the named `'<' | '>'` arm at `classify.rs:168` AND by
`safe_bare`'s deny-by-default fallthrough — and **neither guard is individually load-bearing**. Full
four-cell truth table measured: removing either alone leaves all 17 `profile_1_5` tests green,
including `commands_the_tokenizer_refuses_degrade_to_generic`; only removing both changes the outcome.
The two arms differ solely in the error *string*, and that string is discarded at every call site in
the shipped binary (`profile.rs:56` discards it; `pre.rs:26` discards it; and `init.rs` registers only
`PostToolUse`/`PostToolUseFailure`, so `pre.rs` never fires in production at all). The named arm is
therefore documentation with `match`-arm syntax. Cite `safe_bare`'s deny-by-default as the actual
backstop, or cite both — do not assert `classify.rs:168` is load-bearing, because the behaviour would
survive deleting it.

**Also weighing:** `docs/roadmap/phase-2-session-daemon.md` puts Manifold in charge of execution via
a PTY, at which point the predicate question does not narrow — it disappears. Spending the single
certifying burn-in on a mechanism the next phase replaces is a poor trade.

**Decided.**
- Keep the four-prefix predicate for the 1.11 burn-in. Ship and certify the config that ships.
- A **transcript-derived coverage analysis is a required 1.11 deliverable**, not optional: real
  command distribution, and the would-have-fired rate for each candidate predicate width.
- Revisit the predicate with that data in hand. The §12 memo states the narrow claim honestly: the
  detector runs only on the four listed tools' own zero-exit output.
- The size gate is **deferred with the predicate** — it exists to make (b) affordable and has no
  independent justification. Its design work is preserved in gap 15 so it is not re-derived.

**Cost accepted.** The §12 claim is narrower than the phase text. 3b's net token effect is measured
over a thin slice. We delay learning whether shaping arbitrary output is safe.

## Ruling 2 — Order the fixture leg, with four constraints that close two evidence-manufacturing routes.

`TestRunnerFailure` carries the strictest retention requirement and has zero shipping-path evidence.
Ordering it is cheap and unblocks §12 criterion 3. But "grow a fixture past its thresholds" is
satisfiable by manufacturing, so the order is constrained:

1. **Exit 0 is mandatory.** All four existing fixtures are *failing* commands (`exit-code.txt` =
   101/1/1/1) while `bench/injected-errors/harness.mjs:207` hardcodes `hook_event_name:
   "PostToolUse"` for every fixture and never reads `exit-code.txt`. A non-zero exit fires
   `PostToolUseFailure`, where `post.rs:79-82` commits a meta-only store record (`meta.json`, no
   `raw.out`) via `record_failure` — no shaping, no replacement, ever. Growing a fixture there
   would flip the verdict to PASS **for an event that cannot occur in production.** Any fixture
   driven through `PostToolUse` must carry `exit-code.txt == 0`, and the harness must assert
   that routing.
2. **Accept that this makes the current standing look worse.** The assertion will re-report the
   existing four as structurally ineligible. That is the honest result and it is the point.
3. **The capture command is pinned:** `cargo test --workspace --no-fail-fast --verbose || true`.
   NOT the `2>&1 | cat` form — see ruling 1, that lands on `Generic`. The implementer must prove
   `profile_of(...) == TestRunnerFailure` with a test, and escalate rather than improvise if it does
   not hold. The draft's "bonus structural point" — that a wrapper script could serve both this and
   the predicate risk class — is **withdrawn**: `profile_of("./ci.sh")` → `Generic`, so a wrapper
   capture proves Generic retention, which is already 9/9 and vacuous here.
4. **ADD a fixture; do not GROW one.** Growing invalidates every hardcoded line-number table
   (`detector.rs:934-968`, `truncate.rs:773-806`, `pipeline_1_6.rs:495-535`), `markers.json`'s
   `expected_line_in_raw` fields, and `truncate.rs:817-830`'s mid-marker position precondition.
5. **[SUPERSEDED 2026-07-28 — the byte projection below was wrong twice. Keep the conclusion, discard
   the numbers.]** The "~450 lines at ~16 KB" figure was a **warm-cache** measurement presented as if
   unconditional, and it was aimed at a byte band that is not a stable property of any fixture (see
   constraint 7's path-depth finding). Measured on the delivered fixture: **warm 450 lines / 17,749 B;
   cold 465 lines / 31,988 B**, the cold figure being over CC's 30,000-char inline clamp as well as
   the persistence floor. **A warm cache is therefore a load-bearing precondition of the capture, not
   a convenience** — `--verbose` prints a ~1 KB `rustc` invocation per compiled unit, and no filler
   count fixes that. The clean-band advice below still holds; size on lines and ignore the byte
   arithmetic.

   **Capture from `bench/tasks/repos/task1-cargo-mid-test-failure/`, not from this repo.**
   `CC_PERSISTENCE_FLOOR_BYTES = 20_833` (`opts.rs:32`) sits only 353 B above `TestRunnerFailure`'s
   20,480 B threshold. This repo's 323 test-name lines alone are ~24.5 KB in real-run form, so any
   full-workspace capture here lands *above* the floor, where real CC clamps inline stdout to 30,000
   and supplies `persistedOutputPath` — a payload shape the harness does not model. The task1
   workspace has short test names (~35 B/line), putting ~450 lines at ~16 KB: over the line
   threshold, under the floor. That is the only clean band.

6. **Markers must be `unique`, not `restated` — the third manufacturing route.** The new fixture is
   the first that actually exceeds its thresholds, so it is the first whose markers are genuinely
   scored by the shipping-path half of the harness; the four incumbents are passthrough, so their
   marker choice never mattered. If a marker's text is restated elsewhere in the same capture,
   retaining it proves nothing — the shaper could drop it and the information would survive via the
   duplicate. That is exactly as vacuous as the Generic 9/9 that `markers.json:3` already warns
   about, and it passes every other check in this ruling. `markers.json`'s `information-class` field
   records the judgement; **three of the four existing fixtures are entirely `restated`.** Each new
   marker must occur exactly once in the capture, proven by count.
7. **Size on LINES, not bytes.** Three independent reasons, the third of which makes byte-based
   sizing unsound *in principle* rather than merely fragile:
   - **CRLF.** `core.autocrlf=true` with no `.gitattributes` means the worktree is CRLF and the index
     is LF — cargo-test-long is 8,862 B in the worktree the harness reads and 8,575 B in the index.
     A fixture tuned to just clear 20,480 B could pass here and fail on a Linux checkout.
   - **Strictly greater.** Eligibility is `>` not `>=` (`lib.rs:123`), so the bar is 401 lines.
   - **Path depth. [measured]** `cargo --verbose` prints the workspace absolute path 30–48 times per
     capture, so the byte total is a function of *where the capture was run* — ~30 B per character of
     directory depth for the new fixture, ~48 B/char for task1. The 353 B gap between
     `TestRunnerFailure`'s 20,480 B threshold and the 20,833 B persistence floor is therefore about
     **seven characters of directory depth**. The unmodified task1 workspace measures 137 B *over* the
     floor from a deep scratch dir and ~1,303 B *under* it at its real home — same workspace, same
     command. **Byte figures are not stable properties of a fixture. Only the line count is.**

   **Why the unmodified task1 workspace cannot serve as the fixture — mechanism, not assertion.** At
   its real home it has ~1,303 B of headroom below the floor. A filler test line is
   `test test_001_ok ... ok` + CRLF = 25 B, and adding filler tests adds no compile lines because the
   crate count is unchanged. So at most **52 lines** can be added before the floor is breached:
   317 → **369 lines**, against the **401** needed for line-eligibility. It cannot reach eligibility
   cold from either end. Hence the leg's generated 5-crate workspace, which is why constraint 5's
   "capture from task1" advice needed the generator rather than the original.

### The four ways to manufacture a passing fixture — standing caveat on ALL fixture evidence

Constraints 1–7 close three. The fourth cannot be closed by a constraint and must be defended by
process. State this beside any retention claim in the gate memo.

1. **Padding** — synthesize content to cross a threshold. Closed by requiring a real execution.
2. **Wrong event** — drive a non-zero-exit fixture through `PostToolUse`, which production never does.
   Closed by constraint 1 and the harness's exit-code routing.
3. **Vacuous markers.** Two sub-forms, and only the first was known when this ruling was written:
   **restated** (the fact appears elsewhere, so retaining the marker proves nothing) and **factless**
   (the marker is unique but carries no fact *alone*, because the fact sits on adjacent lines —
   libtest prints ``assertion `left == right` failed`` and puts the values on the next two lines, so a
   single-line marker scores RETAINED while the agent learns only that *some* equality check failed).
   Closed by constraint 6 plus multi-line contiguous markers. The rule of thumb now recorded in
   `markers.json`: read the candidate marker alone, with no surrounding lines, and ask what an agent
   could act on; if the answer is "nothing", widen it until the answer is the fact.
4. **Choosing which honest capture to freeze.** Every constraint above polices how a fixture is
   *made*; none polices *which* real capture is selected. One could produce a green fixture by picking
   a payload whose error content happens to be small and near the end — every byte real, every
   constraint satisfied, the answer chosen in advance. **The only defences are procedural**: the
   capture command is pinned in the ruling, the workspace is built by a committed generator, and the
   generator has exactly one tuned constant with its reasoning documented. **Any fixture whose sizing
   cannot be traced to one stated constant should be treated as unaudited, however real its bytes.**
   This route is the hardest to detect precisely because nothing in the artifact is false.

   **This caveat is retrospective and applies beyond this leg: `bench/corpus/` and `bench/tasks/` were
   built before any of the three defences existed.** Their fixtures may be entirely sound — nobody has
   alleged otherwise — but they are unaudited against route 4, and the gate memo should not imply
   otherwise when it cites them.

A fifth route was proposed and rejected during this leg: **softening a red harness** once the evidence
came back negative. It arrives disguised as housekeeping ("the finding is real but inconvenient, so
stop it being loud") and is the most dangerous of the five precisely because it feels like tidying.
The harness stays RED. See gap 20.

**On the N=1 objection:** one fixture will never measure recall, and the memo must not pretend
otherwise. But it moves criterion 3 from "the strictest-retention profile is exercised by nothing" to
"driven end to end through the shipping pipeline once." That is a categorical change. The 4-fixture
denominator and UNMEASURED recall stay stated.

## Ruling 3 — Defer the sweep. Spend nothing. Free diagnostics run today.

Unchanged from the draft, and now better supported. Ruling 1 means the shipping config is not
changing, which removes the draft's own reason for deferral — but three stronger ones replace it:

- **The benchmark has a validity defect that must be fixed before it is worth funding.** Gap 14: the
  Rust product and the JS harness disagree on task1's profile. 60 invocations would produce a
  per-class table that mislabels a task, under the one class with zero evidence.
- §12 criteria 3, 4 and 6 all need the sweep, so the gate is **2 weeks + 1.5–4 h serialized**, not
  `max(...)`. Recorded here so it is not discovered at gate time.
- Dogfood is free and its result informs whether the sweep measures the right thing.

**Free diagnostics, run 2026-07-28, zero invocations** (`--dry-run` returns at `run.mjs:357` before
any `claude -p`; the only `claude` call is `--version`):
- `bench/harness/selftest.mjs` → **49/49 passed**.
- `node run.mjs --dry-run` → 60 planned invocations, `cc_version: 2.1.220`, and **zero allowlist
  pre-flight warnings** — all 6 tasks match the harness's matcher model. (An adversarial report
  claimed 2 warnings; it did not reproduce.)

**Order when funded:** dogfood → fix gap 14 → `--trials 1` (12 invocations) → full sweep only if the
shape holds. No agent runs it. Owner-approved and owner-run, explicitly.

## Ruling 4 — Ratify detect-and-print, both directions. Re-aim the guard at liveness, not registration.

Ratified. `claude mcp remove` is under a standing prohibition (it deletes config and OAuth tokens),
and this track already shipped-then-caught a HIGH where uninstall deleted a user settings file it did
not create. Editing `~/.claude.json` directly means a full JSON round-trip of the user's entire CC
state. Shelling out to another tool's CLI version-couples the installer to CC's flag surface.
Symmetric print-only is also easier to document than "adds itself, but you remove it by hand."

**The hazard the ratification is conditional on is real and unguarded.** No code anywhere detects
"shaping active, no recovery available." The header reads
`full output recoverable - recover: manifold_fetch_full(id="…")` (`post.rs:566-584`) while the
buffer's on-disk identity `mfd://buf/<id>` (`envelope.rs:195-197`) is a fake scheme never shown to
the model. `init.rs:505-508` prints an ordinary line, no `WARNING:`, exit 0 — while the adjacent
branch for a *missing binary* warns properly. A test's own module doc concedes the gap
(`dist_1_8.rs:11-14`). This is the only fail-**closed** path in an otherwise fail-open system.

**Three corrections to the draft's version of the guard:**

- **"User ignores the printed line" is the weakest trigger.** Stronger: **`/mcp disable`** — this
  project's own documented substitute for the prohibited `claude mcp remove` (`NEXT-STEPS.md:84`),
  so following our own instructions reaches the hazard; **`McpState::Stale`** (`init.rs:418`) — a
  rebuild into a different target dir leaves registration pointing at a dead path; and **registered
  but failing to start.**
- **Therefore check liveness, not registration.** Registration ≠ running, and a `~/.claude.json`
  check costs a per-command parse of a 61 KB file that grows with project history. A marker written
  by `mfd-mcp` at startup into `$MANIFOLD_HOME` and `stat`'d by the hook is one syscall.
- **Do NOT put `raw.out`'s path in the header.** It is the obvious cheap fix and it is a secret leak:
  the store is raw by design and every model-facing path goes through `redact::read_time_pass`
  (`post.rs:280`, `tools.rs:517`). Pointing the model at the file bypasses redaction entirely.
  Recorded so nobody rediscovers it as an improvement.

**Degraded behavior when the marker is absent: fail open to passthrough — do not shape.** Every other
Manifold failure mode is fail-open; the costs are asymmetric. Passthrough loses a token optimization;
shaping-without-recovery loses data the model needed. Take the safe side, and leave a diagnostic
breadcrumb so the state is discoverable rather than silent.

**Design constraint for the implementer:** every existing test drives the hook with no MCP server
running, so a naive liveness guard turns the whole suite into passthrough. The guard needs a
test-visible override, and that override must not be the thing under test.

### Ruling 4 addendum — MCP startup settled EAGER; **Leg R is BLOCKED on an unverified premise**

**Q settled: Claude Code starts MCP servers EAGERLY**, on three independent lines of evidence, two
first-party: CC 2.1.220's own startup log (`[STARTUP] Loading MCP configs…` → per-server
`Starting connection` → `Successfully connected (transport: stdio)`, all before any tool call, version
pinned in the same log); direct observation of 11 live sessions on this machine, including a server
whose tool schema was never even loaded; and changelog entries showing *lazy* connection was a **bug**
that got fixed. The trap that could have produced a wrong LAZY answer: MCP **tool-search deferral**
(descriptions withheld from context) is not lazy server startup — this very session has ~270 deferred
tools with all servers running.

**Refinement: eager but ASYNC and STAGGERED.** Measured on the fastest realistic path: all stdio
connected at +6.0s, first `PreToolUse:Bash` at +9.9s, `PostToolUse` window at +12.0s — roughly 4–6s of
margin, not infinite, and CC throttles concurrent stdio startups so a server queued behind slow ones
starts late. **This is fine, and settling the question is what makes it fine:** a missing marker means
passthrough, the safe direction, so a startup race costs shaping on the first command or two and
costs no data. **No grace-period machinery is needed** — a conclusion unavailable while the question
was open, and it deletes a whole subsystem from the leg.

**Recommended signal: single-file mtime heartbeat** (`$MANIFOLD_HOME/mcp-alive`, refresh 15s, window
60s), chosen over a PID marker because a heartbeat's worst case fails **safe** (stale → expires →
passthrough) while PID reuse gives a silent false-**ALIVE** — failing closed, the one direction this
leg exists to eliminate. It also needs no platform process code in a hot-path binary that is
deliberately no-tokio and size-profiled. Cost is exactly one `stat` against a ~170.5 ms
spawn-dominated budget.

**Two hazards found, and the second one blocks the leg.**

1. **`$MANIFOLD_HOME` divergence between writer and reader.** `mfd-mcp` inherits CC's environment
   directly, while the hook's `mfd` runs inside `bash -c` (P0 finding) which can source a profile. If
   one sets `MANIFOLD_HOME` and the other does not, the two resolve **different** marker paths, the
   hook never sees a heartbeat, and Manifold degrades to **permanent passthrough for the entire
   install** — silent, total, and indistinguishable from "Manifold isn't working." Compounds gap 17
   (`mfd init` writes no env block at all).

2. **`/mcp disable`'s process behavior is UNVERIFIED, and it is the mechanism's load-bearing
   assumption.** The design assumes disabling kills or disconnects the server so the heartbeat stops.
   **If CC merely stops routing tools and leaves the child alive, the heartbeat keeps beating and the
   guard never fires against its own primary trigger.** Nothing in the debug log, the changelog, or
   the repo settles it.

**Therefore Leg R is NOT dispatched.** Building a guard whose primary trigger may not fire is the
error this whole round has been catching in other forms. Settle hazard 2 first.

**The probe, and it must not touch the owner's config:** a throwaway scratch project using
`--mcp-config` with `--strict-mcp-config` (the pattern `bench/verify-cc-versions/README.md:148-149`
already sanctions), pointing at any dummy stdio server; run `/mcp disable <name>` there and watch
whether the child PID dies. **Do NOT test by disabling one of the owner's real servers** — `/mcp
disable` persists to `disabledMcpServers` in `~/.claude.json`, i.e. it writes user config. Add to the
1.11 duties alongside item 13 and gap 17; it is a two-minute observation during a dogfood session.

**A limitation to record rather than solve: `mfd-mcp` cannot know CC's `session_id`.** It is a stdio
child and never sees a hook payload, so the per-session keying `prune.rs` uses for its session index
is unavailable to the *writer*. That forces a **global** marker — and with `$MANIFOLD_HOME` defaulting
to one `~/.manifold`, **N concurrent CC sessions share it**. There were 11 live on this machine while
investigating. Session A's healthy server therefore makes session B read ALIVE even when B has
disabled its own. The fail-closed hazard survives in exactly the multi-session case that is the
owner's normal state. Cheap fixes do not reach it; state it in the gate memo rather than implying the
guard is total.

**Candidate follow-up, not ordered:** an `mfd fetch <id>` CLI recovery path would route through the
same read-time redaction and work whether or not the MCP server is up — eliminating the fail-closed
state structurally instead of detecting it. Wrinkle: the model would invoke it via Bash, so its own
output is shapeable and needs a self-recognition guard against recursion.

---

## New gaps recorded (continuing `p1-open-decisions.md`'s numbering)

### 14. The Rust product and the JS benchmark harness disagree on task1's profile
**[verified directly]** `profile_of("cargo test --workspace --no-fail-fast --verbose 2>&1 | cat")` →
`Generic`: `split_segments` (`profile.rs:341-390`) cuts on `&`, and the surviving `2>` makes
`classify.rs:168` refuse. Pinned by `profile_1_5.rs:312-327`. `bench/harness/classify.mjs` classifies
the same command `test-runner-failure`. So a funded sweep would report task1 under the one class with
zero retention evidence, while the product shapes it under `Generic` thresholds with
`protects_failure_summary() == false`. **Blocks funding the sweep** (ruling 3).

### 15. Size-gate design, deferred with ruling 1 — preserved so it is not re-derived
If the predicate is later dropped, the in-hook early exit must be:

```rust
if response.get("persistedOutputPath").is_none()
   && combined.len() <= 8192
   && line_count(&combined) <= 120 { return None; }
```

- Shaping eligibility is an **OR** (`shape/src/lib.rs:122-124`), so the gate must be the conjunction
  of both under-minimums. Minimums across all 7 profiles are **8 KiB / 120 lines** (VcsLog,
  ContainerBuild — `opts.rs:117-154`). A byte-only gate would silently stop shaping a ~250 B,
  121-line payload.
- **Never gate out a payload carrying `persistedOutputPath`.** `combined` is built purely from inline
  `stdout`+`stderr` (`post.rs:100-104`); the persisted file is read only inside `store_raw`, after
  the gate point. On CC 2.1.220 persistence implies inline stdout ≈ 30,000 chars
  (`l2-payload-contract.md:63-89`) so the inversion is unreachable today — but that coupling is
  undocumented and version-specific, exactly the class flagged for cross-version watch.
- Call `shape::is_eligible`, do not reimplement it. It is private (`lib.rs:122,128`); exposing it is
  a freeze-adjacent change needing sign-off. Reimplementing creates a mirrored predicate that can
  drift — this repo already has that bug live, as gap 14.
- `profile_of` must move above the gate (currently `post.rs:118-122`, after the store write).
- Blast radius measured: `pipeline_1_6.rs:325-338` retires; all 7 `prune_1_7.rs` tests re-fixture
  (they use a 12-byte payload); `pipeline_1_6.rs:425-448` clears the line gate by only 11 lines and
  needs a comment before someone "simplifies" it.
- `manifold_list_recent`'s semantics narrow from "what is recoverable" to "what was large enough to
  store" — a doc fix, but a real semantic change.
- **Survivorship bias warning:** `bench/harness/report.mjs` builds its per-class table from committed
  envelopes. A size gate removes small commands, which are exactly the passthrough rows where
  `bytes_shaped == bytes_raw`. Dropping the zero-reduction rows **inflates the median reduction**.
  The transcript-denominator rule must extend to `report.mjs`.

### 16. Prune degenerates into a full store pass on every command at steady state
**[verified directly]** `over_trigger_count` fires at `>= max_buffers` (`prune.rs:171`) while the
eviction loop breaks at `count <= max_buffers` (`prune.rs:223`). At 500 buffers every subsequent
command runs a full pass to evict exactly one: `read_dir`, a `read_to_string` + serde parse of every
`meta.json` (`buf.rs:103-110`), a `metadata()` per dir, a sort, then `prune_session_index`. The
module's own doc says this is precisely what the trigger exists to avoid (`prune.rs:32-36`).

**The `>=` → `>` one-character fix does not work** — the degeneration comes from the trigger and the
target being the same number, so aligning the boundary just moves the parking point. Fix is
hysteresis: evict to a low-water mark. **Use the percentage form** (`max - max/10`): existing prune
tests use caps of 1 and 3 where integer division leaves them intact, whereas a `max - 1` form breaks
them. Residual to state, not hide: if `keep_recent >= low_water` the pathology returns; defaults
(100 vs 450) are safe, `MANIFOLD_KEEP_RECENT=500` with `MANIFOLD_MAX_BUFFERS=500` reopens it.

**Why it ships before dogfood:** `NEXT-STEPS.md:50-53` measures latency at the END of the period.
Unfixed, 1.11 measures the degraded steady state and reports it as "the" per-command overhead.

**Measured** (Leg P, `leg/p1-prune`): seeded to the real steady state — 499 committed buffers from an
earlier session, production defaults — **100 full passes per 100 writes → 2 per 100 writes**, about
**89 ms of full-pass work removed per command**, on top of the 170.5 ms spawn cost. An empty scratch
`MANIFOLD_HOME` never reaches the cap, which is exactly why the original overhead benchmark could not
see this.

**Byte-path correction — the brief was wrong and the implementer was right.** `docs/briefs/leg-p-prune-hysteresis.md`
claimed the byte path "needs the same treatment or it degenerates identically at 512 MiB." It does
not degenerate *identically*, and there is no per-command byte trigger. **[verified directly]**
`maybe_prune` bails with `if just_wrote < LARGE_WRITE_BYTES && !over_trigger_count(&root, max_buffers) { return; }`
(`prune.rs:162`) — i.e. it prunes when the write is ≥1 MiB **or** the count trigger fires; quoted in
the source's own De Morgan form so a reader grepping for the literal line finds it. `just_wrote` is
"the size of the buffer this invocation stored"
(`prune.rs:152`) — a single write, not the store total. `DEFAULT_MAX_STORE_BYTES` (512 MiB) is read
at `prune.rs:184`, *inside* `prune()`: it is an eviction target, never a trigger.

Shipping `low_bytes` is still **correct**, for a narrower reason than the brief gave: without it, once
the store total exceeds the byte cap the eviction loop rests the store exactly at that cap, so every
subsequent ≥1 MiB write — which triggers unconditionally — runs a pass to evict back to it. Real, but
gated on large writes rather than on every command. Fixing the byte path's *frequency* would need a
state-dependent byte trigger; that is a different change and was deliberately not made.

### 20. **GATE-BLOCKING — `TestRunnerFailure` does not retain. Confirmed, mechanism established.**

The profile carrying the strictest retention requirement drops error content on the shipping path.
**§12 criterion 3 moves from "NO EVIDENCE" to FAIL** — measured, reproducible, and independently
reviewed. This is the most consequential finding of the Step-1 work and none of the four decisions
predicted it.

**The evidence.** An honest fixture (`cargo-test-workspace-long`) — real capture, exit 0, 450 lines
clearing the 400 bar strictly, three markers each occurring exactly once — loses **all three markers**
through the real hook. Shaped 17,749 → ~1,256 B against a **2,048 B budget: 45% unspent**, while the
emitted marker claims "24 error lines dropped to fit the budget."

**Six independent attempts to break the result all failed.** The strongest, and the number to quote:
re-run with `--verbose` **dropped entirely** — `cargo test --workspace --no-fail-fast || true`,
**440 lines / 12,065 B, shaped to 1,644 B = 80% utilisation, all three markers still gone.** That
figure is *more* robust than the headline one: without `--verbose` cargo prints relative paths, so it
is near machine-independent where 17,749 B is depth-dependent; and at 80% utilisation the defect is
isolated from any "the budget was wasted on wide lines" explanation. Stated precisely: one bare test
name survives there (`the_sum_to_four_is_ten`, in the last binary's `failures:` list); every panic
line, every assertion, all expected-vs-actual values, and **everything about the other two failures**
do not. An agent reading that output learns one named test in one package failed, and nothing about
why, and nothing about the other two at all.

**Depth-independence is proven, not argued:** the capture contains **zero** absolute paths (without
`--verbose` cargo prints relative ones), and two measurements taken at substantially different path
depths — a scratch directory and the fixture's home — agree **byte-for-byte**. The one real residual
is that binary names carry content hashes (`generated-5afcde9892c1df5b.exe`), so a different
toolchain could shift the byte total; path depth cannot.

**Independently replicated** by a control fixture (`cargo-test-workspace-single-mid`) — a different
generated workspace, 3 crates not 5, one failure not three, **zero** flagged lines in the head. Same
loss. So it is not a property of the first fixture's construction.

**The mechanism — established by instrumentation and simulation, replacing two wrong hypotheses.**
The first diagnosis (regions "outbidding" each other; an over-wide lead-in caught by
`ANCHOR_MAX_SHARE_DEN`) was **refuted**. What actually happens:

1. Four trailing `error: test failed` lines merge into ONE 6,070 B region (342..368) by plain
   span-touching — **not** the `protect_failure_summary` bridge.
2. 6,070 B > the 2,560 B ceiling, so `truncate.rs:194` calls `keep_region_tail`.
3. `keep_region_tail` (`truncate.rs:384-413`) walks **backward taking whole lines with no per-line
   width rule**, funding an 810 B rustdoc `Running` line as its 5th line. Yields `keep[362..368]`,
   which reproduces the observed output exactly.
4. `truncate.rs:196-197` sets `exhausted = true` and **breaks unconditionally**.
5. That skips `expand_anchors` (`truncate.rs:201-203`), so 928 B — 45% — is never spent.
6. **Regions #1–#18, containing every panic block, are never evaluated.**

There is no competition the panic blocks lose. The loop body runs **once**.

**It is a defect, not a tuning input.** Markers do not return until **8,192 B — 4× the current
budget** — because the waste is structural. This closes the open question of whether 1.9b's scheduled
`max_shaped_bytes` tuning would absorb it. It would not.

**The repair, so the memo routes it correctly.** NOT re-ranking regions — nothing after the first is
reached under any ranking. Either of these alone would have funded at least one panic block:
**(i)** a per-line width rule in `keep_region_tail`'s reverse walk; **(ii)** not abandoning the pass on
the first unaffordable region — continue to smaller regions, or spend the residual through
`expand_anchors` rather than skipping it.

**Corroboration from the opposite direction, and it sharpens repair (i).** The `CONTEXT_BEFORE` path
originally blamed for this was **already hardened against exactly this hazard, and has been all
along.** `block_start` (`truncate.rs:291-297`) stops at a blank line, and its own doc comment names
the case:

> "the line before the blank above the verdict is an 800-byte rustc invocation, and hauling it in as
> 'context' for the verdict spends a third of the budget on the one line nobody asked for"

So the stage's author anticipated this precise failure and closed it there. The wrong hypothesis was
wrong in an informative way: it blamed a path that had already been fixed. The 810 B line entered
through `keep_region_tail`, **the one path lacking discipline that both the anchor path and the
context path already enforce.**

**CORRECTED 2026-07-28 — I overreached here, and the overreach would have broken the repair.** I wrote
that this gives repair (i) a *second* width precedent and reframed it as "give `keep_region_tail` the
width discipline the other two paths already have." **`block_start` has no width term at all.**
`truncate.rs:291-299` stops on start-of-buffer, the `CONTEXT_BEFORE` limit, or a **blank line** — it
never inspects length. It is a *paragraph-boundary* rule whose motivation happens to be a wide line,
which is why its doc comment mentions the rustc invocation.

**Why the overreach matters concretely:** an implementer told there are two width precedents would
plausibly mirror `block_start` and add a **blank-stop** rule to `keep_region_tail`. In this payload the
post-dedup lines 362/363/364 are `Doc-tests zz_tail_failure` / the 810 B `Running` line / `error: 3
targets failed:` — **all non-blank, with no paragraph break anywhere between the wide line and the
flagged one.** A blank-stop rule would not have excluded the 810 B line. **The fix would not work.**

**There is exactly ONE width precedent: `ANCHOR_MAX_SHARE_DEN`.** Repair (i) is still worth framing as
extending an existing discipline rather than inventing one — just not as closing a gap in a rule
applied twice. The two supports agree only on the narrow observation that ~800 B rustc/rustdoc lines
are a known budget hazard in cargo output; on *mechanism* they differ ("no width check" versus "no
paragraph crossing").

Also verified in source rather than assumed: the four trailing lines merge by plain span-touching —
`bridgeable` (`truncate.rs:272-283`) returns `true` immediately on `next <= end`, so the
`protect_failure_summary` bridge allowance is never consulted. There is no gap for it to bridge.

### 20b. The Generic `9/9` was structurally incapable of detecting a dead shaper

Found while fixing a LOW in the fixture leg, and it is not a LOW. **Two defects that turn out to be
one defect seen from two angles.**

**(i) The ratio counted passthrough as retention.** `docker-build-fail` (45 lines / 2,231 B) and
`git-fail` (1 line / 105 B) are **under both Generic thresholds** (200 lines / 16 KiB), so nothing was
ever cut from them and their markers were never at risk. Three of the nine "retained" markers were
passthrough. Corrected to **6/10 over markers genuinely at risk**, with the excluded ones named in a
`NOT SCORED` block — the same treatment the shipping-path half already gives INELIGIBLE, rather than a
silent drop. The prior `9/9` is annotated in place, not rewritten: it is accurate as 1.6-era history,
and retconning it to a later denominator would be its own small dishonesty.

**(ii) The harness could not tell a working shaper from a switched-off one.** A liveness check added
in the same round computes expected shaping *from the fixture* — under Generic thresholds an eligible
payload must come back changed and an ineligible one byte-identical; either surprise yields `ERROR`
and the verdict becomes **INVALID**, not FAIL. **[measured]** forcing `is_eligible` to `false` and
rebuilding: without the check the harness prints **`retention: 3/3 (100.0%)`** for a shaper doing
nothing at all. Not a marginal false pass — a **perfect score** from a dead instrument.

**~~The identity that makes these one finding~~ — RETRACTED 2026-07-28, it was false.** I claimed the
three markers that would still print `ok` under a dead shaper were *exactly* the three now excluded as
passthrough, and therefore that these were one defect seen from two angles with "fixing either alone
would have left the other." **[measured]** against the committed harness with the exclusion present
and liveness removed: under a fully disabled shaper **all thirteen markers print `ok`** — 10/10 at
risk, `RETENTION: PASS`, GREEN, exit 0. Not three.

The "three" is an **artifact of the liveness fix being installed**, not a property of the original
defect: liveness errors out the four eligible fixtures, leaving only the passthrough ones able to
print anything at all.

So the two are **independent**, and my causal attribution was backwards. The old number's blindness
was not caused by the passthrough fixtures — it was caused by the **absence of a liveness check**.
**Liveness does all of the dead-shaper work; the exclusion does none of it.** Fixing the exclusion
alone leaves a dead shaper reporting 100%, PASS, GREEN, exit 0.

What survives, and it is still the important half: **the pre-existing Generic `9/9` was structurally
incapable of detecting a dead shaper.** That belongs in the memo. The "same defect" framing does not.

So the phase's one quotable retention number was not merely inflated — it was structurally blind to
the failure it existed to detect. It is the §7 pattern ("an empty result and a broken instrument look
identical") sitting directly beneath the headline metric, undetected for the whole build. Any §12
claim resting on the old figure must be restated.

**(iii) And the check that fixed (ii) had the same defect one level down.** The liveness check asserted
`changed = shaped !== raw` — which proves **some** stage altered the bytes, not that **truncation**
ran. Dedup and monotonic run earlier and alter every eligible fixture in the corpus (the workspace
fixture goes 450 → 368 lines post-dedup). **[measured]** disabling `fit_to_budget` alone, with every
other stage alive, produced:

```
retention: 10/10 (100.0%) over markers that were GENUINELY AT RISK
RETENTION: PASS      Harness is GREEN.      exit 0
```

**Both known-RED workspace fixtures flip green and the entire gate-blocking finding disappears.** Not
contrived: `fit_to_budget`'s early return is `if buf.len() <= budget`, so a single inverted comparison
reproduces it.

Closed by asserting the property only truncation can deliver — `eligible ⇒ shaped ≤ max_shaped_bytes`
— **gated on eligibility**, because `docker-build-fail` legitimately passes through at 2,231 B above
the budget and an ungated form false-ERRORs on it.

**The pattern worth carrying out of this, because it is the one that nearly shipped three times:**
each honest correction made the false claim *more* credible. The flat `9/9` became
`6/10 over markers that were GENUINELY AT RISK` — better wording, truer denominator, and a **stronger-
sounding** headline for a harness that would still print `100.0%` with truncation switched off. **A
metric's phrasing improving is not evidence its instrument works.** Every layer here was found by
asking what a *dead* component would print, never by reading the number.

**Consequences.** This is a **third blocker on funding the 1.9b sweep**, alongside gap 14: measuring
token reduction is meaningless while the reduction destroys the diagnostic the model needs. The
harness stays **RED, exit 1** — see the fifth manufacturing route above. And the shaper fix is a leg
that has **not** been ordered; it is allocator surgery touching all seven profiles, the corpus numbers
and the benchmark.

**Review scope, stated honestly:** 3 of 14 bite-check mutations were independently reproduced (the
three requested); the other 11, and the cold-capture figure, were not.

### 16b. Test-design note: which hardcoded literals are dangerous

Found while fixing gap 16's review findings, and it generalizes past this repo. Two tests in
`prune_1_7.rs` both hardcoded a bound against a quota literal declared a few lines above. One was a
silent-coverage hazard and the other was not, and the difference is the comparison operator:

- **A hardcoded *inequality* bound can go silently vacuous when its parameter moves.** `assert!(n < 10)`
  against a cap of 10 keeps passing when the cap drops to 9 — because a store sitting at its own cap of
  9 still satisfies `< 10`. The test goes green while measuring nothing. **[measured]** the reviewer hit
  this for real: its first cap-9 probe edited the quota alone and the test passed.
- **A hardcoded *equality* bound generally cannot.** `assert_eq!(n, 4)` against a floor of 4 tracks the
  floor one-for-one — floor 3 leaves 3, floor 5 leaves 5 — so **no floor value other than 4 yields 4**,
  and every floor-only edit fails loudly. **[measured]** the predicted "fails after the fix where it
  passed before" probe came out *backwards*: the pre-fix bound already failed on every floor-only edit.

So deriving the equality bound removed no vacuity; what it bought was that the test stays *meaningful*
after an edit (it re-aims at the new value) rather than merely failing and demanding a hand-updated
literal. Worth having, but not the same defect.

**REFINED — the first draft of this rule was too broad, and the hole below is its own counterexample.**
"Equality bounds cannot go silently vacuous" holds only **when the asserted quantity tracks that
parameter one-for-one.** It stops holding the moment a *different* parameter can move the result onto
the same value. `assert_eq!(n, 4)` was perfectly safe against **floor** edits and completely blind to
**cap** edits.

So the screen is per **(bound, parameter) pair**, not per bound: *an equality is safe against the
parameter it tracks, and says nothing about any other input that can reach the same number.* Stated as
"equalities are fine", the rule would have licensed exactly the hole described next.

**Two questions, in this order, for every hardcoded bound:**
1. **Which parameter does it track one-for-one?**
2. **What else can drive the result onto that same value?**

Inequalities usually fail question 1 — an inequality is the common case of *tracking nothing*, which is
the real reason `< 10` was dangerous, not the operator itself. Equalities usually pass question 1 and
still owe an answer to question 2, **which is exactly where this suite failed**: `== 4` was unbreakable
against floor edits (no floor but 4 leaves 4 buffers) and completely blind to cap edits (cap 4 also
leaves 4).

The real vacuity in the floor test turned out to be on the *other* literal — `Quota("4","4")` lets the
cap alone bring the store to 4, so the floor does no work and the test's named premise goes entirely
unexercised, passing under both the old and derived bounds. Closed with a
`assert!(cap < floor, …)` precondition. **A test whose premise can be silently switched off by an
unrelated literal is the shape to hunt for.**

### 17. `MANIFOLD_DISABLE=1` is not verified to be an instant no-op
`NEXT-STEPS.md:38` calls it one, but the hook reads it from the environment CC hands it
(`main.rs:223`), and `mfd init` writes no `env` block — so a variable exported in a shell *after* CC
started may never reach it. The difference between "I turned it off" and "I have to restart Claude
Code" is the whole value of a kill switch, and 1.11 depends on it. **One minute at install settles
it**; belongs beside the item-13 eyeball duty in Step 3.

### 18. Empty inline `stdout` with a valid `persistedOutputPath` is never ingested
`post.rs:108-110` bails on `combined.is_empty()` before `store_raw`, so such a payload is dropped
entirely. No probe covers the combination (`l2-payload-contract.md:63-89` records only the
clamped-to-30,000 cases), so it is unproven either way. Closed for free by gap 15's `persisted`
guard if that ever lands; until then it is an open hole.

### 19. A third stale "pruning is task 1.7" comment
`crates/protocol/src/buf.rs:30-32` carries the same dead claim as `store.rs:23-28,:67` and is not on
the `NEXT-STEPS.md:77` cleanup list.

---

## Work ordered by these rulings

| Leg | Scope | Ships before dogfood? | Why |
|---|---|---|---|
| **P** | Prune hysteresis (gap 16) | **Yes** | Protects 1.11's latency measurement from being taken in the degraded state |
| **B** | `TestRunnerFailure` retention fixture (ruling 2) | Yes | Cheap, unblocks §12 criterion 3, no quota |
| **R** | Liveness guard + fail-open passthrough (ruling 4) | **Yes** | `/mcp disable` reaches the fail-closed state during dogfood |
| — | Predicate drop + size gate | **No — deferred** | Ruling 1; revisit with transcript data |

P and B are file-disjoint and run concurrently. R follows: it touches `post.rs` and broadly perturbs
test fixtures, and it must not land while B is editing the same test files.

**Docs are orchestrator-owned.** No leg edits `p1-open-decisions.md`, `NEXT-STEPS.md`,
`HANDOFF-p1.md`, or this file — that is where the two legs would otherwise collide.

---

# Round-4 review of Leg B — MERGED, and the layer four it found

Leg B (`leg/p1-fixture-tr`) was reviewed a fourth time by a fresh reviewer over `ea93855..ef129ee`
after the previous round-4 reviewer's session died before reporting. Verdict
**APPROVE_WITH_FINDINGS**; merged `--no-ff` as `7de3582`, ancestry confirmed with
`git merge-base --is-ancestor`, worktree removed. Post-merge, independently re-measured by the
orchestrator: `cargo test --workspace` **332 passed / 0 failed / 1 ignored** (325 integration + 7
from the leg; the leg's own tip measured 329 against its older 322-test base), clippy clean, harness
**RED at a bare `$?` of 1** with `retention: 6/10 GENUINELY AT RISK`, `shipping-path 0/4 scored`,
`false positives 0/407`.

Attack targets 1, 4 and 5 were **cleared with measurement**, target 2 partially. Target 3 — "is
there a layer four?" — **found one.**

### 21. Blocks 1.9b — the shipping-path half has no truncation-liveness check.

`bench/injected-errors/harness.mjs:460` classifies an empty hook reply as `passthrough`, printing
"under its profile's threshold, nothing was shaped". But `crates/mfd/src/hook/post.rs:258` refuses
any reply over budget (`if reply.len() > budget { return None; }`) — so **a dead `fit_to_budget`
emits nothing, and that refusal is laundered into a legitimate-looking PASSTHROUGH.** The printed
reason is simply false for a 450-line fixture against `TestRunnerFailure`'s 400-line threshold.

This is gap 20b's mechanism in a new form. Layers 1-3 were found by asking *what a dead component
would print*; this one requires asking **which refusal converts a dead component's silence into a
legitimate-looking status.**

**Why it is latent today and lethal after 1.9b.** The Generic half's new budget check (`:214`,
`:239`) covers those two fixtures only because they happen to be Generic-eligible at 450 lines >
200 — *accidental corpus overlap*, and 1.9b's retune is the event that severs it. Measured in a
scratch copy, one-line early return in `fit_to_budget`:

| scenario | harness exit | verdict |
|---|---|---|
| dead `fit_to_budget`, today's thresholds | 1 | Generic INVALID (4 liveness ERRORs); shipping half prints FALSE PASSTHROUGH x2 |
| dead `fit_to_budget` + 1.9b-style retune (Default 500 lines / 32 KiB, JS constants matched in lockstep as the pin test's own failure message instructs) | **0** | **`Harness is GREEN (retention: NO EVIDENCE; shipping-path retention: NO EVIDENCE)`** |
| retune only, healthy truncation (control) | 1 | shipping 0/4 FAIL, RED |

Killing the stage flips the verdict **RED to GREEN** — the definitive dead-instrument signature —
and silently erases gap 20's known FAIL. The control row proves the retune alone does not do it.

**Fix (ordered, must land BEFORE 1.9b):** pin `TestRunnerFailure`'s thresholds harness-side exactly
as the three Generic constants now are, extending the same Rust pin test; and treat an exit-0
fixture that is over its profile's thresholds returning PASSTHROUGH as `ERROR`, hence `INVALID`.
**Caveat for the implementer:** `post.rs:253` and `:258` make passthrough *legitimate* for the
`MIN_LINES` class (huge single- or double-line payloads), so the check must exempt payloads under
3 lines. No such fixture exists in the corpus today — see gap 21c.

### 21b. The pin test binds one way only; the harness comment overstates it.

`crates/mfd/tests/pipeline_1_6.rs:1123-1140` compares `ShapeOpts::for_profile(Generic)` against
**Rust-side copies** of the JS literals — it never reads `harness.mjs`. The comment at
`harness.mjs:180-183` claims the three constants "are PINNED from the Rust side ... which fails if
any of the three moves"; that holds for Rust-side moves only. Failure scenario: 1.9b retunes
`opts.rs`, the pin fails, and the implementer updates the *failing test's* literals — the natural
reading of "the pin" — while the JS goes stale. Fix: have the test regex the three constants out of
`harness.mjs`; `every_markers_json_line_count_matches_its_capture` already establishes the
file-reading pattern in the same file. The pin as shipped does bite: mutating default
`max_shaped_bytes` 2048 to 3000 fails it with the right message (exit 101).

### 21c. The Generic liveness model is false for the documented `MIN_LINES` gap class.

`harness.mjs:214` and `:239`: an eligible (>16 KiB) payload of fewer than 3 lines passes through
truncation *by design*, pinned by `a_single_enormous_line_still_passes_through_unshaped`. If no
earlier stage changes a byte, `eligible !== changed` false-ERRORs; if ansi/CR does change one (the
measured 26,637 B case in `post.rs`'s own comment), the budget check false-ERRORs with "TRUNCATION
did not run" — for pinned, deliberate behaviour, and `INVALID` would take the whole harness RED with
a misdirecting message. Latent: no such fixture exists today. Two-line
`fixtureLines(raw).length >= 3` exemption plus comment when one is added.

### 21d. Fixture directories absent from `markers.json` are silently unscanned.

`harness.mjs:207` — the loop is manifest-driven, so a new fixture directory on disk with no manifest
entry is invisible to both halves: no `ERROR`, no `NOT SCORED` line. Disk and manifest agree 6/6
today. A `readdirSync` cross-check against `markersManifest.fixtures` closes it.

### Target 1 is CLEARED — the near-cap landings are arithmetic, not coincidence

The budget assertion `eligible implies shaped <= 2048` asserts a real property of the shaper. The
two fixtures landing within 14 B of the cap sit exactly at the retry ceiling:
`2047 = floor(floor(2048*4/5)*5/4)`, measured `cargo-test-long shaped=2047`,
`jest-test-long shaped=2034`. For any 3-line-or-longer payload every retry return path is bounded
(`truncate.rs:206` ceiling = 2,047 at the retry cap; `keep_region_tail`'s repair loop and
`bounded_tail_fallback` are `rendered_len`-guarded at or below the cap), so whenever `first > 2048`
then `retry <= 2047 < first` and is always adopted — **the "retry fails to converge" branch in
`fit_to_budget` is unreachable for this payload class.** The sole escape is the `MIN_LINES` class,
which is gap 21c. The implementer's own request for a second opinion on this assertion was the right
call, and the answer is that it holds.

### The absence-evidence answer: one site, and it is a PATTERN

This range fixed the absence-conclusion on assertion 1 (the liveness checks) but **not on its
structurally identical sibling, assertion 1b.** The shipping half concludes "under its profile's
threshold" from an empty reply — an absence — where the envelope proves only that the hook *read*
the payload (`bytes_raw` match), never that declining to shape was correct. By contrast the
`ineligible` status on the failure event *is* proven positively (`bytes_raw=0` plus `error_summary`
plus cmd match), so the implementer knew the discipline; it simply was not swept across both halves.
Rest of the range swept clean: Generic `NOT SCORED` is cross-checked by `changed === false`, exit
codes are parsed strictly with no default (throws on absence), and both zero-scored branches now
refuse to pass on 0/0.

**Method note, again:** "if you find one site, sweep for siblings" found the sibling *of the fix
itself*. The guard was correct; its coverage was half the surface.

### Also verified in passing

The four compression stages (ansi, progress, dedup, monotonic) die **invisibly** —
baseline-identical numbers. Accepted: no printed claim becomes false and no verdict flips. Disabling
the detector (`is_error_line` forced false) drops Generic to 1/10 and shipping to 1/4, still RED.
Round 3's "one width precedent not two" correction was verified against source and is accurate:
`block_start:291-299` has no width term (blank-stop via `body_of(...).is_empty()`), and
`anchor_is_affordable:468-470` is the sole width comparison — so the load-bearing reasoning that a
blank-stop rule would not have excluded the offending 810 B line holds.

**Spend: $0.** No paid `claude -p` invocation; nothing in the range required one.

---

# Leg C rulings (2026-07-28) — the gap-21 fix, and a correction against my own brief

Leg C (`leg/p1-shipping-liveness` @ `fdb50b0`) implements gaps 21, 21b, 21c and 21d. Under
independent review at time of writing; these rulings stand regardless of its verdict because they
concern scope and mechanism, not code quality.

Orchestrator-measured at `fdb50b0`: `cargo test --workspace` **334 / 0 / 1** (+2 over the 332
baseline), clippy clean, harness **RED at a bare `$?` of 1**, and the three headline numbers
(`retention: 6/10`, `shipping-path 0/4 scored`, `false positives 0/407`) **unchanged**. The
implementer went further and captured baseline stdout *and* stderr at `40bfcdb` before touching
anything: both streams diff **byte-identical** post-fix. Ownership audit clean —
`git diff 40bfcdb --stat -- 'crates/*/src'` is empty, so `post.rs` and the shaper were untouched and
no mutation leaked into the commit.

## Ruling — the 21c extension to the Generic half is ACCEPTED

The brief said "*your* check must exempt payloads of fewer than 3 lines", scoping 21c to the new
shipping guard. The implementer extended it to the **Generic half** as well and asked for a decision.
**Accepted; keep it.** Gap 21c is *recorded* against `harness.mjs:214`/`:239` — the Generic half — so
a fix confined to the shipping guard would have closed 21c everywhere except where it was written
down. `NOT SCORED` rather than a bare exemption is also the correct semantic: truncation cannot cut a
sub-3-line payload, so a marker surviving it is passthrough, not retention — the same sentence
already used for under-threshold fixtures. Bite-check B9 proves it fires; the byte-identical diff
proves it moved no measurement.

## Correction — MY BRIEF'S MECHANISM FOR THE SUB-BUDGET BAND WAS WRONG

The brief attributed the sub-budget passthrough band to `post.rs:250`'s "never make it worse"
refusal. **That is false, and measurement caught it:** a synthetic 130-line / 1,183 B payload is
*shaped*, 1,183 → 410 B, which disproves the attribution outright. The real mechanism, measured
against the release binary: at 121 distinct 8-char hex lines / 1,089 B the payload is **already
inside budget**, so `fit_to_budget` early-returns *by design*, no earlier stage changes a byte, and
`post.rs` declines at `if !shaped.truncated` — a wholly legitimate passthrough from a wholly healthy
shaper. Comment corrected to the measured mechanism at `harness.mjs:674-684`.

**This is the seventh implementer override of an orchestrator ruling in this build, and the seventh
that was correct.** It is also the second instance of the *same* orchestrator failure mode: handing
an implementer a plausible mechanism with no measurement behind it. Had the first draft shipped, the
guard's comment would have been confidently false about why its own condition has three terms.
`agent-workflow.md` §8 already records the rule this violates — *being right for an unverified reason
is not a defence* — and it applies to the orchestrator at least as much as to an implementer.

## PROMOTED TO A 1.9b PREREQUISITE — the guard's sensitivity floor

Raised by the implementer under "noticed, not changed"; promoted here because it is the *same shape
of coupling that produced gap 21*.

**A dead shaper is invisible to the new liveness check for any payload at or under `maxShaped`
(2,048 B today) — and that floor MOVES IF 1.9b RETUNES `max_shaped_bytes`.**

The exclusion is defensible on its own terms: a payload inside budget has no truncation to witness
and could never have been retention evidence either way. But gap 21 happened *because a guard was
protected by a constant that someone was scheduled to change*, and this reproduces that structure in
a new place. **Action: when 1.9b retunes `max_shaped_bytes`, re-derive this floor and re-run the
dead-stage reproduction at the new value.** Do not assume the guard's coverage survives the retune.

## Known LOW — 21d's reverse direction does not reach its own verdict

The manifest-vs-disk cross-check fires in both directions, but for "manifest entry with no directory"
the `ERROR` line prints and then the pre-existing `readFixtureText` throws `ENOENT` before the verdict
block runs — so that direction never reaches `FIXTURE MANIFEST: FAIL`. **Accepted as-is:** the
diagnosis still arrives as a legible sentence first, which is what the gap asked for, and making it
fatal at the check would discard the rest of the report. Documented in the comment. A check that
reports and then dies before its own verdict is a weaker guarantee than one that reports and fails
cleanly — recorded so nobody later reads the two directions as equally strong.

## Method note worth carrying — a bite that fails for the WRONG reason is an aborted run

Bite-check B3 first panicked with "cannot parse PROFILE_THRESHOLDS entry ... // BITE_B3": the strict
table parser rejected the *mutation marker* rather than reporting the mismatch under test. The
implementer discarded that run, made the parser strip a trailing comment, and re-ran — at which point
it failed with the intended mismatch message. **Correct practice.** A bite that fails for a reason
other than the one under test is not evidence, and banking it would have been indistinguishable from
a real pass. It also surfaced a genuine usability trap: any reader annotating a table entry would hit
the same misdirection.

Also worth keeping: the mutator **aborted** on its first attempt with "M1 anchor not unique/found"
because these files are CRLF. An abort-on-non-unique-anchor mutator is what converts the four
silent no-op mutations of the previous session into a loud failure.

## Leg C review — APPROVE_WITH_FINDINGS, and the property is PROVEN

An independent reviewer, given deliberately **no** access to the implementer's report (it had not
arrived when the review was dispatched), reproduced the whole thing from scratch:

| | |
|---|---|
| At `40bfcdb` (parent), dead `fit_to_budget` + 1.9b-style retune | `Harness is GREEN (retention: NO EVIDENCE; shipping-path retention: NO EVIDENCE)`, **bare exit 0** |
| At `fdb50b0`, identical mutations | 2 truncation-liveness ERRORs, `SHIPPING-PATH RETENTION: INVALID`, **exit 1** |
| At `fdb50b0`, same mutations, **new guard alone disabled** | **GREEN, exit 0** — the guard is uniquely load-bearing and unmasked |
| Control: retune only, healthy shaper | exit 1 via `FAIL (4 markers dropped)` — no false-fire on a healthy shaper |

Every mutation's landing was grep-proven before its run; all work in a scratch copy; real worktree
audited clean; `cargo test` 334/0/1 and the three headline numbers matched the orchestrator's
independent measurements. **No layer five found** — every new early-exit is fail-closed (guard
ERROR→INVALID, `profileThresholds` throws, manifest check fails hard). The 21b pin was verified to
bind in **both** directions across five separate mutations (JS-side and Rust-side, plus a deleted
table row). $0 spent, zero paid invocations.

### THE PATTERN — CORRECTED after review: two sibling classes, not one

> The heading below originally read "a guard protected by a constant nobody pinned." A second
> reviewer showed that framing is too narrow and that it would have absorbed a case pinning cannot
> fix. The corrected two-part rule is at the end of this section. **Preferring accuracy over a tidier
> pattern was the right call — a pattern that swallows a case it cannot repair is worse than two
> rules.**

#### Class A — a guard protected by a constant nobody pinned

This is the generalisation worth carrying out of Phase 1, because it has now produced the same defect
three times in three different places:

1. **Gap 21 itself** — the shipping half was protected only by *accidental corpus overlap* with the
   Generic thresholds, and 1.9b's retune was scheduled to sever it.
2. **The sensitivity floor** — the new guard is blind to a dead shaper at or under `maxShaped`, and
   that boundary moves when 1.9b retunes `max_shaped_bytes`.
3. **MEDIUM-1** — `harness.mjs:271`'s `MIN_LINES = 3` was the one JS-side constant the leg left
   unpinned against `truncate.rs:106`'s private `const MIN_LINES: usize = 3`. Lower the product
   constant to 2 and a dead shaper on a 2-line over-threshold fixture — *exactly the fixture class
   gap 21c anticipates someone adding* — is exempted and printed as "passthrough is by design." The
   same laundering shape this leg exists to close, one constant over.

Ordered fix for MEDIUM-1: regex the constant out of `truncate.rs` source, the same way 21b regexes
`harness.mjs`. **Explicitly ruled: do NOT make the product const `pub`** — `crates/*/src` stays
untouched, and a source-regex pin needs no product change at all.

#### Class B — a claim whose precondition is enforced NON-LOCALLY

Found by a second reviewer, and **pinning cannot fix this one — there is no constant involved.**

4. **`harness.mjs:718`** (at clean `fdb50b0`) — the third branch of the shipping half's `reason`
   ternary asserts unconditionally that `<rawBytes> B is already within the <maxShaped> B budget`.
   Nothing local establishes it. It is true *only* because the guard 20-plus lines above already
   `continue`d on `rawBytes > th.maxShaped`. Sever it by narrowing that term, or by adding any
   exemption path that reaches the ternary without passing through the guard, and the sentence prints
   a falsehood. **Measured, not inferred:** with the guard excised the harness printed
   `17749 B is already within the 2048 B budget`.

Correctly scored **LOW**, and the reasoning is worth preserving so it is not second-guessed: the
counters (`hookPassthroughFixtures++`, marker accumulation) sit *outside* the ternary, so no ratio,
verdict or exit code moves — it can only produce a wrong *explanation*. MEDIUM-1 by contrast flips an
ERROR into a PASSTHROUGH and therefore moves the verdict. Different severities, correctly drawn.

It also **survived the fix round that was open at the time**: that round correctly retracted the
unproven compression claim in the same expression's tail while leaving the budget assertion resting on
the distant guard — so the round fixing two unproven sentences was about to ship a third one, in the
same ternary. Ordered fixed in-flight: derive the branch from `rawBytes <= th.maxShaped` or assert it,
so a future narrowing fails loudly instead of printing a falsehood.

#### THE CORRECTED STANDING RULE — both halves

**A. Pin every product constant a harness check reads — bidirectionally, in the same commit.** The
harness's correctness is coupled to product constants, and every such coupling is a latent gap 21
until pinned. One-way pins invite the next session to update the failing side and let the other drift;
that was gap 21b.

**B. Any sentence whose truth depends on a non-local condition must derive or assert that condition
locally.** A guard's terms are load-bearing for every downstream sentence that assumes them. Pinning
is no defence here — only computing the claim from its own condition is.

Class A is repaired by pinning; class B only by locality. Conflating them was the original error.

### Two false sentences, ordered fixed — gap 21's original sin in miniature

Both print a claim that is not proven, which is precisely what gap 21 was:

- `harness.mjs:715-716` prints "…and no earlier stage changed a byte", concluded from the empty reply
  rather than proven. A dead *compression* stage in the ≤ 2,048 B band gets that sentence printed as
  legitimate. Ruling: **say only what is proven** — do not build machinery to prove the compression
  claim, since the "compression stages die invisibly" class is already accepted and truncation
  genuinely cannot hide in that band (`fit_to_budget` early-returns under budget by design, so there
  is nothing to witness). This is LOW, not HIGH, for exactly that reason.
- `harness.mjs:404-410`'s aggregate summary labels every `notScored` fixture "under both Generic
  thresholds, so nothing was cut", but the new 21c branch pushes MIN_LINES-class fixtures — which are
  **over** threshold — into that list. Per-fixture line correct, aggregate sentence false. Measured
  with a synthetic 1-line / 20,000 B fixture.

Left alone deliberately: the unreachable `notes.push` at `harness.mjs:954` is pre-existing at the
parent, defensive, and not this leg's.

### Refinement to gap 20/21's description — the parent was NOT wholly blind

Established during the Leg C review and worth correcting in place, because gap 21's write-up could be
read as saying the parent commit could not detect a dead shaper at all:

**At `40bfcdb`, a dead `fit_to_budget` ALONE still went RED at exit 1**, caught by the *retention*
half's budget guard. The 1.9b-style retune was required to silence that second guard before GREEN
became reachable at all. So gap 21's hole was in the **shipping half only** — the Generic/retention
half was already protected, and the danger was always the *combination* of a dead stage with the
scheduled retune, never the dead stage by itself.

This makes the "1.9b is the severing event" framing sharper rather than weaker: the retune is not
merely what removes accidental corpus overlap, it is what disables the one guard that was still
catching the failure.

### Method — the strongest mutation-landing proof in the build, recorded as a brief upgrade

From the same reviewer, and better than what the briefs have been specifying:

- **`git clone` beats `cp -r` for reviewer isolation.** A `cp -r` copy carries a `.git` *file*
  pointing back at the shared admin directory; a clone does not. The clone's local-path `origin` is
  benign — the LOCAL-ONLY mandate is about the real repository, which has no remotes.
- **Mutation-landing proof, four independent layers:** universal-newline read so LF anchors match pure
  CRLF files, `os.linesep` write-back so CRLF is preserved (measured 0 bare LF after write),
  `assert count(anchor) == 1` **before** writing so a non-match cannot silently no-op, and
  `git diff --stat` showing `1 insertion / 1 deletion` rather than a whole-file rewrite.
- **The part most agents skip: a control run with a deliberately wrong anchor**, proving the abort
  actually fires (`AssertionError: anchor matched 0 times`) instead of assuming it would. Without the
  control, "my mutator aborts on bad anchors" is itself an unproven claim — which is this section's
  own class-B rule applied to the tooling.

Measured facts for anyone reproducing: `harness.mjs` 956 CRLF / 0 bare LF, `lib.rs` 809/0,
`opts.rs` 412/0, `markers.json` 85/0; `core.autocrlf=true`, no `.gitattributes`.

---

# HIGH-1 — the guard's exemption is too wide by the pointer-header reserve

Found by the Leg C reviewer answering target 9 ("what is the guard's sensitivity floor, and does it
move when 1.9b retunes `max_shaped_bytes`?"). **This is the answer to target 7 arriving from a
different direction: the refusal that launders a dead component's silence is the guard's OWN third
term.**

## The defect

`harness.mjs:689` exempts any payload with `rawBytes <= th.maxShaped` (2,048 B). But the hook shapes
the body against **`budget − reserve`** (`post.rs:198-204`, where `reserve` is the rendered
`pointer_header`, `post.rs:565`, ~95-140 B). **So the hook's real obligation boundary is ≈1,900-1,950 B,
not 2,048 B, and the guard exempts the difference.**

Measured, with a synthetic fixture of 250 unique 7-char hex lines at exactly 2,000 B, exit 0, profile
`generic` (over the 200-line threshold, under 2,048 B):

| binary | shipping half prints |
|---|---|
| **healthy** | `shaped band-under-2000: 2000 -> 1514 B` — the hook WAS obliged to shape it, and did |
| **dead `fit_to_budget`** (landing grep-proven) | `PASSTHROUGH … 2000 B is already within the 2048 B budget, so truncation had nothing to cut and no earlier stage changed a byte` |

**Every clause of that sentence is false for this payload** — a healthy shaper measurably cut 486 B.
The dead shaper's silence is laundered into a legitimate-looking status by the guard that exists to
prevent exactly that.

**Bracketed, so it is a band and not a claim:** an identical fixture at **1,880 B** is passthrough
under a *healthy* hook too — below `budget − reserve`, `fit_to_budget`'s early return at `lib.rs:177`
fires by design. So below the reserve line the exemption is genuinely free, exactly as the
implementer's comment argues. **The discriminating band is ≈1,900-2,048 B.**

**Why nothing caught it:** the both-way pin keeps `maxShaped` in lockstep with
`ShapeOpts.max_shaped_bytes` — but lockstep at the **wrong boundary**. The pin guarantees the guard
moves when 1.9b retunes; it does not guarantee the guard sits where `post.rs` actually refuses.
Nothing models the reserve.

### Method note — "compute the band" in REVERSE

The implementer's own calibration probes were at **1,089 B and 1,183 B — both *below* the band**, so
the discriminating region was never probed. Phase 1 already recorded the overshoot version of this
error (4 KB pads overshooting into a different guard's territory when the real band was ~2,300 B).
**This is the undershoot version: probing below the interesting region rather than above it.** The
rule is unchanged and now has both failure directions attached — *compute the band; do not pick a
number on either side of it.*

## Ruling — HIGH, not blocking; the LEG'S CLAIM gets narrowed instead

The band is **corpus-empty today** (450-line fixtures sit at 15-17 KB), so no current number or
verdict is wrong, and the leg remains a large proven improvement. It merges.

**But it does NOT merge under the headline "a dead shaper can no longer print GREEN," because HIGH-1
shows that is false inside the reserve band.** The claim is narrowed to: *a dead shaper cannot print
GREEN except within a documented reserve-width blind band of ≈1,900-2,048 B.* An overstated claim in
a gate document is precisely how gap 20 sat at "NO EVIDENCE" for three weeks before turning out to be
a FAIL.

## Ordered fix (Leg D) — with a constraint that is NOT optional

**Naively tightening the term to `rawBytes > budget − reserve` will FALSE-ERROR part of the band**,
because `post.rs:253`'s "never make it worse" refusal makes passthrough *legitimate* for payloads
whose shaped-plus-header result is not smaller than the original. The fix must model **both the
reserve and the not-smaller semantics — or pin a documented blind-band width.** Ruled: **an honest
documented blind band is preferable to a clever boundary that false-ERRORs.**

## MEDIUM-2 — the same payload class, laundered on one side and false-ERRORed on the other

The Generic half's liveness check (`eligible !== changed`, pre-existing from Leg B) has **no
under-budget exemption** — the leg added the `bytes > maxShaped` term to the *shipping* guard only.
Measured: both synthetic fixtures (1,880 B and 2,000 B, over the 200-line threshold) produce
`ERROR … shaping is eligible but returned the payload unchanged` **under a healthy binary**, taking
the half to INVALID with a misdirecting message for pinned, deliberate behaviour.

**The two halves now disagree about one payload class in opposite directions: Generic false-ERRORs it,
shipping launders it.** Pre-existing rather than introduced, but it is the implementer's own exemption
not swept across both halves — this build's signature shape yet again, where *the fix for an
absence-conclusion carried its own sibling into the other half.* Ordered together with HIGH-1, since
they are one payload class seen from two sides.

## Third 1.9b prerequisite

`max_shaped_bytes < CC_PERSISTENCE_FLOOR_BYTES` is **not pinned** the way `byte_threshold` is, while
`effective_max_shaped_bytes` (`opts.rs:178-184`) clamps to `CC_PREVIEW_BYTES` (2,048) for payloads at
or above the 20,833 B persistence floor and the guard uses the **unclamped** table value. Inert today
(`maxShaped` = `CC_PREVIEW` exactly) and inert for any sane retune — but a pathological retune widens
the blind band to the clamp gap. **Add to the 1.9b checklist.**

## Correction to my own earlier note on 21d's reverse direction

I recorded that the reverse direction "arrives as a legible sentence first." The measurement is more
precise and less flattering: the sentence arrives **in addition to** the ENOENT stack, not instead of
it, and the run **dies mid-scoring** — grep of the full log shows **zero** occurrences of
`FIXTURE MANIFEST`, `RETENTION:`, or `Harness is`. The verdict block is **unreachable** in that
direction. The guarantee is "legible sentence **plus** non-zero exit", **not** "clean verdict", and it
is weaker than the forward direction, which does reach `FIXTURE MANIFEST: FAIL`. Still LOW — loud and
non-zero, so not a laundering risk.

## HIGH-1 REFINED — ⚠️ THE BAND FORMULA IN THIS SECTION IS RETRACTED — see the RETRACTION section below

> **Do not read this section standalone.** Its *mechanism* is correct and its *id-dependence in
> direction* is correct. Its **band formula, band width, and the `1916` figure are WRONG** and were
> retracted after a definitive re-measurement — the band is **not** a function of the reserve, and the
> `1916` came from a sweep whose `tool_use_id` length varied across it. The measured table, the
> two-composing-mechanisms explanation, and the fix-shape feasibility results are in the **RETRACTION**
> section at the end of this document. Kept unedited as the record of what was believed and why.

A second reviewer replicated HIGH-1 on its own clone against the real release binary, because a HIGH
warranted independent confirmation. It is confirmed, and it is **worse in production than either
first measurement**.

**Swept in 1 B steps:** first shaped at **1,916 B**; still exempted at **2,048 B**; guard correctly
ERRORs at **2,050 B**. End-to-end on both halves: a healthy hook shapes a 2,000 B / 201-line payload
to 1,959 B, while a dead `fit_to_budget` on the identical payload emits nothing and is exempted —
laundered as a legitimate PASSTHROUGH.

### The reserve scales with the id, so NO FIXED CONSTANT CAN FIX THIS

`post.rs:571-577` renders the `tool_use_id` **twice** in the pointer header, deliberately. So the
reserve grows at **2 bytes per id character**:

| `tool_use_id` length | measured reserve |
|---|---|
| 16 | 129 B |
| 28 | 153 B |
| 32 | 161 B |

**Real Claude Code ids are ~28-32 characters, so the shipping band is ~153-161 B wide** — the earlier
133 B figure was measured with a short synthetic id. The band is

    [ 2048 − reserve(id_len) + 1 , 2048 ]

and it **breathes with the id**. **This retracts half of an earlier ruling:** "pin a documented
blind-band width" is acceptable ONLY if the width is expressed as a function of `reserve(id_len)` or
as a worst-case bound. **A fixed byte constant is wrong for some ids by construction.** Any fix must
derive from the same header the product actually renders.

### THIRD instance of "lockstep at the WRONG boundary" — and it means Leg D must fix two sites, not one

This shape has now appeared three times in one leg:

1. The both-way `MIN_LINES`/`maxShaped` pin keeps the harness in lockstep with `ShapeOpts` — but not
   with where `post.rs` actually refuses.
2. The guard's exemption term at `harness.mjs:689` sits at 2,048 B rather than `budget − reserve`.
3. **`41adebc`'s new derivation** (`rawBytes <= th.maxShaped`) sits at **the same 2,048 B boundary the
   guard uses.** Guard and sentence now *agree with each other and are both wrong inside the band.*

**Consequence: Leg D must fix the guard term AND the derived condition together.** Fixing only the
guard leaves the sentence false; fixing only the sentence is precisely the approach the second
reviewer **withdrew** — see below. Two sites, one boundary.

### `41adebc` is NOT reverted, and is not wasted

It made the claim's precondition **local** and added a loud abort naming the narrowed term — a real
improvement independent of the boundary being wrong — and its added clause genuinely insulates the
compression-only case, narrowing the false-sentence surface. What it does **not** do is make the
sentence true in the band. `416d4d9` likewise does not fix HIGH-1: verified, its diff leaves the
exemption term untouched.

### A withdrawal worth preserving for its reasoning, not just its outcome

The second reviewer **withdrew its own earlier LOW** (the `:761` budget assertion) as subsumed by
HIGH-1: *"My proposed fix would have made the sentence consistent with the guard while leaving it
false against the product — the wrong boundary is the guard's, not the ternary's. I was treating a
downstream symptom as the defect."* That is the correct read, and it is the second time in this build
that a reviewer's self-correction was more valuable than its original finding.

### MEASUREMENT TRAP — a naive generator overstates this band by an order of magnitude

The second reviewer's **first** sweep appeared to show shaping down to **1,750 B** — roughly ten times
the real band. Cause: sequential line names, collapsed by the **`monotonic`** stage. That is
*compression*, not truncation. Re-running with **shuffled, non-monotonic, non-duplicate** lines, so
only 1.4e can act, collapsed the band to the reserve width.

**It errs in the ALARMING direction**, which is what makes it dangerous — a reviewer stopping at the
first sweep would have escalated a HIGH to a CRITICAL on a generator artefact. Record alongside
"compute the band, don't pick a number on either side of it": **when measuring a truncation boundary,
the fixture must defeat every compression stage, or you are measuring the wrong stage.**

### Leg D scoping — three candidate fix shapes, feasibility being assessed

1. Derive `reserve(id_len)` in the harness and pin it against `post.rs:571-577`, the way `MIN_LINES`
   is now pinned against `truncate.rs`.
2. Have the product **expose** the reserve (envelope/meta) so the harness reads a measured number
   rather than modelling one — but `crates/protocol`'s `Envelope` is a **frozen interface**, so this
   needs owner sign-off.
3. Worst-case bound plus a documented band, accepting that some slice of the band false-ERRORs.

Open question carried with it: whether `effective_max_shaped_bytes`'s clamp to `CC_PREVIEW_BYTES` at
the 20,833 B persistence floor is a fourth interaction or genuinely inert. **`post.rs:253`'s
never-make-it-worse refusal makes passthrough legitimate for part of the band, so a naive
`rawBytes > budget − reserve` tightening WILL false-ERROR.** That constraint is not optional.

### HIGH-1 fix scope is THREE sites, not two — a stale comment asserts the disproved premise

The Leg C delta review found that `416d4d9`'s new comment above the ternary asserts:

    truncation cannot hide in this band (a payload inside the budget has nothing to cut either way)

**That premise is exactly what HIGH-1 disproves.** So Leg D must correct all three together:

1. the guard's exemption term (`harness.mjs:689`),
2. the third-arm sentence's derived condition (`41adebc`, same 2,048 B boundary),
3. **the prose premise in the comment above them.**

A stale comment asserting a disproved mechanism is how the next session re-derives the wrong
conclusion — the same failure mode as the orchestrator brief retracted earlier today, where a
plausible-sounding mechanism with no measurement behind it would have aimed a fix at a rule that does
not exist. Prose is not exempt from the pinning discipline just because it cannot be executed.

Also confirmed at the tip: **MEDIUM-2 reproduces verbatim** — `ERROR band-under-2000: shaping is
eligible but returned the payload unchanged`, under a **healthy** shaper.

### Delta review of `fdb50b0..41adebc` — APPROVE_WITH_FINDINGS, closed

All five checks verified independently: the `MIN_LINES` pin bites in both directions and reads both
sources (`truncate.rs:106` still **private**, no `pub`); the two retracted sentences now print two
correctly-separated groups, with the under-threshold wording verbatim, which is what preserves
byte-identity; the fourth arm throws loudly when the guard's term is narrowed, naming fixture, numbers
and suspected cause; and **byte-identity was re-measured at the final tree with stdout and stderr as
separate streams — both diffs empty.** `crates/*/src` empty across the range. The only carried finding
is HIGH-1, which predates the range. This range is closed and will not be re-reviewed.

### RULING — the byte-identical invariant is NARROWED, not retired

Site 2 corrected a sentence printed **four times per run**, so fixing it necessarily changed stdout.
Two constraints I had issued were therefore **mutually exclusive**: "the byte-identical stdout/stderr
diff must still hold" and "fix Site 2". The implementer did the fix, reported the breach with
measurements, and recommended retiring the invariant on the grounds that it caught nothing across four
changes and will fight every future prose correction.

**Ruling: the fix was right and the invariant is narrowed rather than retired.** A text-preserving fix
to a false sentence is not a fix. But the invariant caught nothing *because nothing was wrong* — that
is what a good invariant does — and dropping it entirely would remove the only thing standing between
an "instrument fix" and a silent measurement drift. The replacement:

1. **stderr byte-identical** against the `40bfcdb` baseline.
2. **No verdict line and no number changes** — `retention: 6/10`, `shipping-path 0/4 scored`,
   `false positives 0/407`, both `FAIL` lines, `Harness is RED.`, bare exit 1.
3. **Any stdout delta must be enumerable and consist ONLY of intentionally-corrected prose lines.**
   Measured here: 8 diff lines (4 changed, before+after), and `grep -cv INELIGIBLE` over the changed
   lines = **0**. Re-derived by the reviewer from scratch, never inherited.

Recognising that two orders could not both be obeyed, and reporting the breach precisely instead of
papering over it or quietly skipping the fix, is the behaviour the briefs ask for. **Eighth
implementer override in this build, eighth correct one.**

### Site 2's pin was already there — and the proxy distinction was NOT overclaimed

The corrected sentence needed **no new machinery**: the checks that earn the `ineligible` status
already assert every clause — committed envelope exists, `bytes_raw === 0`, `error_summary` set,
stdout empty. The sentence merely had to say what those checks already prove.

**The part worth preserving is the honesty about its limit:** `bytes_raw === 0` is a *documented proxy*
for meta-only (`protocol/envelope.rs:115-119`), **not a direct check that `raw.out` is absent**, and
the implementer wrote that distinction into the comment rather than describing it as a direct pin. An
almost-pin described as a pin is worse than an honest unpinned sentence — that is the same class as the
overstated `harness.mjs:180-183` comment corrected in 21b.

Verified independently against the release binary before the sentence was written, rather than taken
from the finding: stdout empty, `buf/<id>/` containing **only** `meta.json`, `exit_source: observed`,
`bytes_raw: 0`, `error_summary` set, **no `raw.out`**.

Bite-check B13 demonstrates the pin rather than asserting it: with the product mutated in a scratch
copy so `PostToolUseFailure` no longer calls `record_failure`, the harness prints
`ERROR … the hook committed no envelope - it failed open` for all three fixtures and the count of
`META-ONLY failure record` is **0**. The corrected sentence cannot be printed unless a record was
really committed.

A **duplicate of the same false claim** in the event-routing comment (`harness.mjs:519-520`) was also
corrected — the same falsehood eight lines from its fix. Leaving it would have been knowingly shipping
it.

### Scratch trees with NO `.git` at all — stronger than a clone

`agent-workflow.md` §2 now mandates `git clone` over `cp -r` because a copied worktree inherits a
`.git` *file* pointing at the shared admin directory. A third method is **stronger than either**:
build the scratch tree with `tar --exclude=./.git` or `git archive HEAD`, so it contains **no `.git`
at all**. No pointer exists, so no git command run from inside it can reach the real repository — and
`git archive HEAD` has the additional property that the tree cannot be running against uncommitted
bytes. Use it when the scratch does not need git operations, which for a bite-check it does not.

---

# RETRACTION — the band formula recorded above is WRONG. The HIGH stands; the formula does not.

**Retracting my own committed text.** The "HIGH-1 REFINED" section above states the band is
`[2048 − reserve(id_len) + 1, 2048]`, that its width equals the reserve, and that it is ~153-161 B in
production. **All three claims are wrong.** The reviewer who supplied them re-ran definitively when its
two sweeps disagreed at the edge, and retracted them. I had already committed them.

**This is the same failure mode this document keeps recording, committed by the orchestrator for the
third time today:** a plausible mechanism adopted because it *explained* the observation, without the
measurement that would have falsified it. The earlier `1916` figure was itself an artifact — that
sweep's `tool_use_id` carried a per-size suffix, so id length was **not constant across it.**

## What was actually measured

Constant id length within each sweep, 1-byte steps 1890→2100, truncation isolated (shuffled,
non-monotonic, non-duplicate lines), fresh `MANIFOLD_HOME` per run:

| id length | first size the hook emits | **laundered** sizes (emits AND raw ≤ 2048) | legitimately-passthrough sizes in [1890, 2048] |
|---|---|---|---|
| 16 | 1918 | **131** — [1918, 2048] | 28 |
| 28 | 1894 | **155** — [1894, 2048] | 4 |
| 32 | 2048 | **1** — [2048, 2048] | 158 |

**Non-monotonic in id length, so it cannot be a function of the reserve.** A longer id does **not**
mean a wider band: the worst case is id length **28**, and **32 collapses to a single size**.

**The sentence that makes the original error legible:** "153-161 B" is the **header length** at those id
lengths, which was wrongly equated with **band width**. Those two quantities have no fixed relationship
— which is exactly what the table shows.

## Why it is two mechanisms composing, not one

1. A larger reserve **lowers** the truncation trigger (`raw > budget − reserve`) → **widens** the band.
2. `post.rs:253`'s never-make-it-worse refusal compares the **finished reply** (header + line-granular
   truncated body) against raw. A larger reserve **inflates** the reply, so more of the band becomes
   *legitimate* passthrough → **narrows** the band.

Truncation is **line-granular**, so reply size is lumpy — which is why id length 32 collapses to a
single laundered size while 28 yields 155. Same thresholds, same payload shape: **id length alone
swings the laundered set from 155 sizes to 1.**

## Consequence — the "documented blind-band width" option is DEAD, not re-expressible

I previously narrowed that option to "acceptable only as a function of `reserve(id_len)` or a
worst-case bound." **Drop it entirely.** The band is not a function of the reserve, so there is no
width to document.

**What survives:** the mechanism (`post.rs:197-204` shapes the body against `budget − reserve` while
the guard exempts on 2048), the id-dependence *in direction*, and the laundering itself — reproduced at
every id length tried, worst case **155 of 159 exempt sizes laundered.**

## Fix-shape feasibility (Leg D scoping)

**Q1 — derive the reserve in the harness: NOT faithful, and NOT sufficient even if it were.**
`pointer_header` (`post.rs:565-585`) has four variable terms: the id twice (2 B/char ✓);
`thousands(pending.bytes_raw)` where **`bytes_raw` is the STORED size** — on the `cc_persisted` path
that is CC's full file, not the payload, so the harness cannot know it from the fixture;
`thousands(shaped)`; and `scope`, `"full output recoverable"` (23 ch) vs `"recoverable up to Claude
Code's own truncation"` (45 ch) — a **22 B swing** on `source_truncated_upstream`. Plus a JS-specific
trap: the arrow is **U+2192, 3 bytes in UTF-8**, and Rust `.len()` is bytes while JS `.length` counts 1
— a model must use `Buffer.byteLength` or undercount by 2 B. Pinnable in principle, but **it does not
help**: knowing the reserve does not predict the emit decision, which also needs the line-granular
truncated body size and the never-make-it-worse comparison. The table above is the proof — the reserve
is known in all three rows and the outcome still swings 155→1.

**Q2 — have the product EXPOSE the decision: recommended, and cheaper than expected.** The plumbing
already exists (`committedEnvelope` at `harness.mjs:503`, used at `:575`; `:685` documents why it "was
not already enough"). A declined payload **already has a record** — store-before-shape commits the
buffer and `meta.json` even on passthrough. And it does **not** cross the frozen-interface line as a
version bump: v0 already carries an extension precedent in
`Envelope::OPTIONAL_FIELDS = ["persisted_output_size", "error_summary", "is_interrupt"]`, with the
conformance test rejecting anything in neither list and asserting its own list equals
`Envelope::FIELDS`. Two optional fields were added without a bump, properly pinned. **An optional
`decline_reason` is precedented.** This converts the harness from **predicting** the product's decision
to **reading** it — removing the class rather than moving the boundary.

**→ OWNER DECISION REQUIRED.** `crates/protocol` is a frozen interface and the standing rule is that
adding a field is a freeze change needing owner sign-off, precedent notwithstanding. **Leg D cannot be
ordered until the owner rules on adding an optional `decline_reason`.**

**Q3 — worst-case bound: not a sliver, it is most of the band.** At id length 32, **158 of 159 exempt
sizes are legitimate passthrough**, so a worst-case-bound guard false-ERRORs on essentially all of
them. At id length 28, only 4. The false-ERROR cost swings from ~2% to ~99% **with id length alone**.
Unusable as specified.

## Q4 — the preview clamp is a FOURTH lockstep-at-the-wrong-boundary, and 1.9b ARMS it

Inert today, but **inert by numeric coincidence**: `CC_PREVIEW_BYTES = 2 * 1024` and every profile's
`max_shaped_bytes = 2 * 1024`, so `min(2048, 2048)` is a no-op. `effective_max_shaped_bytes` clamps to
`CC_PREVIEW_BYTES` only when `raw_len >= CC_PERSISTENCE_FLOOR_BYTES` (20,833 B), and the band sits at
~2 KB.

**1.9b is scheduled to retune `max_shaped_bytes`.** If it goes above 2048, then for payloads ≥ 20,833 B
the product's effective budget stays 2048 while the harness's `maxShaped` reads the retuned larger
value — and the both-way pin compares `opts.max_shaped_bytes`, the **raw field**
(`pipeline_1_6.rs:1171-1177`), **not** `effective_max_shaped_bytes`. The pin would hold both sides in
lockstep on a value the product does not use above the floor. **It arms on exactly the change the pins
were built to survive.** Cheap pre-emptive fix: have that pin also compare `effective_max_shaped_bytes`
at a `raw_len` above the floor. **Added to the 1.9b prerequisite list.**

## My "two sites together" framing was necessary but NOT SUFFICIENT

I ruled that Leg D must fix the guard term and the derived condition together. True, and not enough:
**both remain predicates over `(rawLines, rawBytes, thresholds)`, and the product's decision is not a
function of those** — id length alone moves the laundered set from 155 sizes to 1 with everything else
held fixed. A corrected threshold is still **a predicate over the wrong variables.**

**Leg D should stop predicting and start reading.** If a threshold is wanted anyway, it must ship with
an explicitly accepted false-ERROR rate, and at some id lengths that rate is ~99%.

### The spoof bite-check found real fragility — a parallel array IS starvable

Ordered because the reviewer had announced it would test the Site 1 fix that way, so the implementer
was told to bite it the spoof way first. **Its own fix failed that bite.**

`7f724b0`'s Site 1 kept `notScoredMinLines` as a **second array**, populated by a push inside the 21c
branch. Spoofing out that single push, with `notScored` still populated, brought the exact falsehood
back:

    RETENTION: NO EVIDENCE — every fixture was under the Generic thresholds, so nothing was cut

asserted about a **25,066 B** fixture, with nothing complaining. **One deleted line that reads like
bookkeeping restored the defect the whole leg exists to close.** Printing correctly on the happy path
was exactly as weak as the spoof framing implied.

Fixed **structurally, not by adding detection** (`a62ea39`): one expression decides both the branch and
the label — `const minLinesExempt = eligible && fixtureLines(raw).length < MIN_LINES` — the flag rides
with the fixture (`notScored.push({ fx, minLinesExempt })`), and both groups are derived with
`notScored.filter(...)`. There is no second array to starve and no second place to forget. Re-bitten
after the refactor: forcing the label false now moves the *branch* with it, so the fixture falls
through to `eligible !== changed` and the harness reports
`RETENTION: INVALID (1 fixture(s) failed the liveness check)` at exit 1 — the falsehood is unreachable
**and** the mutation is still caught loudly.

**Generalisation worth keeping:** this is the class-B rule (*derive the claim from its own condition*)
applied to **bookkeeping** rather than to prose. A flag that travels with the data it describes cannot
be misjoined; two parallel structures can silently disagree, and the disagreement looks like a
one-line deletion nobody would review twice. **Prefer one expression that decides both the branch and
its label.**

### Orchestrator process note — I invented a coordination failure out of a commit boundary

I found real uncommitted changes in the leg worktree, saw a comment referring to "the spoof", and
escalated to both agents on the theory that a reviewer had passed a finding to an implementer behind my
back — or was writing to the shared worktree. **Both theories were wrong.** The diff was ordered work
in transit between commits, following an instruction *I* had given: bite your own fix the spoof way,
because the reviewer will. The 55/9 became `7f724b0`; the 28/16 became `a62ea39`.

Tally for the session on this one worktree: **one genuine dirty-tree catch, one stale alarm raised
after the commit had already landed, and one invented coordination failure.** The check that would have
prevented the last two is trivial and I now run it first: **attribute the diff before escalating** —
`git log`, `git show --stat <recent>`, and compare against what was ordered. A dirty tree between
commits is the *normal* state of a working implementer, not evidence of anything.

What stays right: the reviewer reporting the dirty tree instead of reading it, every time.

---

# Q2 is NECESSARY, not convenient — no existing envelope field can discriminate

**Put this table in front of the owner alongside the ruling**, because "just read `truncated`" is the
cheap-looking alternative and it **does not work.** Measured on the same 201-line payload shape with a
16-char id, envelopes read off disk:

| run | hook emitted | `truncated` | `bytes_raw` | `bytes_shaped` | `shaped_output` |
|---|---|---|---|---|---|
| healthy, in-band (2,000 B) | yes | **true** | 2000 | 1957 | 1957 chars |
| **dead shaper**, same 2,000 B | no | **false** | 2000 | **2000** | **empty** |
| healthy, legitimate passthrough (1,900 B) | no | **false** | 1900 | **1900** | **empty** |

**Rows 2 and 3 are identical in shape.** `truncated: false`, `bytes_shaped == bytes_raw`, empty
`shaped_output`. The *only* difference is `bytes_raw` — the payload size, which is precisely the
variable already proven insufficient by the 155→1 swing.

So the 15 required plus 3 optional fields **genuinely cannot answer "why did you decline"**. The owner
is being asked to authorise something **necessary**, not convenient. An optional `decline_reason` is
the minimum that discriminates, and `OPTIONAL_FIELDS` is the precedent for adding one without a
version bump — but `crates/protocol` is frozen, so it remains an **owner decision** and Leg D stays
blocked on it.

**Cosmetic sibling, worth fixing whenever that field is touched:** on the decline path `bytes_shaped`
is set to `bytes_raw` — the envelope records a *shaped size* for output the model never received. It is
also the field an implementer would most plausibly reach for first, which makes it a small trap.

# The predict-don't-read pattern generalises — three more sites, and the contrast case

Q2's insight is not local. Ranked by risk:

1. **`fixtureLines()` is an unpinned JS reimplementation of a product function.** `harness.mjs:119-123`
   versus `line_count` at `lib.rs:128-135`. The product counts `\n` bytes and adds one only if the last
   byte is not `\n`; the JS splits on `"\n"` and pops one trailing empty. They agree on LF text today.
   What *is* pinned is markers.json's **recorded counts**, via
   `every_markers_json_line_count_matches_its_capture` — that validates the manifest numbers, **not the
   function.** Every eligibility prediction in the harness routes through it. Same class as the
   `MIN_LINES` constant, but a **function** — and functions have more ways to drift.
2. **The harness never reads `truncated` or `bytes_shaped`**, though both are committed on every path
   including passthrough. It reads only `bytes_raw` and `error_summary` (`harness.mjs:599`, `:620`) and
   re-derives "did shaping change anything" from **the reply's absence**. Per the table above this would
   not fix HIGH-1, but it would let the harness cross-check its own `eligible !== changed` prediction
   against the product's own **statement** instead of against an absence — the same read-don't-predict
   move, available today at **zero protocol cost.**
3. **`Buffer.byteLength(raw, "utf8")` models production's byte count from a CRLF worktree.**
   markers.json already documents **8,862 B (worktree) vs 8,575 B (index)** for one fixture. Production
   bytes arrive in CC's payload, not from a checked-out file, so every byte-threshold prediction is made
   against a count that differs from production by **one byte per line** — and the error **scales with
   fixture size.** Documented but unpinned.
4. **The contrast case, already in the repo, and the shape 1-3 should converge on.** markers.json's
   `profile` field is a claim **verified against the real classifier** by
   `every_fixture_profile_matches_the_real_classifier` — stated in data, checked against the product in
   a test, not modelled. **It is the one item in this family nobody has ever had to fix.**

# Orchestrator rule — attribute the diff before escalating a dirty tree

Adopted verbatim from the implementer, after I raised **three** stale dirty-tree alarms on one worktree
in one session (one genuine catch, one raised after the commit had already landed, one invented
coordination failure).

The cause is **structural, not carelessness**: an implementer's loop is necessarily edit → verify →
commit, so a legitimately dirty window always exists; the orchestrator samples git asynchronously; and
the report arrives *after* the commit. Sampling will therefore keep catching a working implementer
mid-edit.

**The test, which resolves it in one command:** compare `git log --oneline -1`'s diffstat against what
`git status` shows, **before** raising anything. **If the uncommitted diffstat exactly matches the tip
commit's, you are looking at a snapshot from just before that commit.** All three alarms would have
been resolved by it.

What stays right: a reviewer **reporting** a dirty tree rather than reading it, every time. Do not trade
that away to avoid false alarms.

# A probe wrote to the owner's REAL store — cleaned, and the guard it bypassed

`C:\Users\dev\.manifold` appeared containing one record, `buf/toolu_probe_site2/meta.json`,
whose `cwd` field named a reviewer's clone. A replication of the Site 2 finding run **without
`MANIFOLD_HOME`**.

Verified before touching: entirely **synthetic** (`error_summary: "Exit code 101\nsome failing output
here"`, `duration_ms: 1234`, `bytes_raw: 0`), **no `raw.out`**, no owner data. Removed with explicit
paths, not a recursive force delete; the real store no longer exists, so the invariant later checks rely
on is restored.

**The guard it defeated matters more than the artifact:** the bench harness is supposed to *throw*
rather than read the owner's real store, and a probe that skips `MANIFOLD_HOME` silently bypasses that.
Concrete cost was small but real — a reviewer had twice correctly reported the store as nonexistent and
had to retract it. **Every brief must keep mandating a scratch `MANIFOLD_HOME`, including for one-off
probes**, which is where this one slipped through: the rule was being read as applying to *harness
runs* rather than to *anything that invokes the hook.*

---

# Leg D and Leg E — reviews, rulings, and merges (2026-08-03)

## Leg D review — APPROVE_WITH_FINDINGS, merged `79282e0`

No review verdict for Leg D was on record when this session started (the implementing session's
record was lost), so the whole range `d98264f..012f229` was reviewed fresh — the correct move,
never trust an unrecorded APPROVE. Verdict: **APPROVE_WITH_FINDINGS, zero blocking.** The reviewer
re-derived every load-bearing reproduction on a scratch clone: dead `fit_to_budget` caught with the
reason mismatch named; no false-fire on healthy under-budget passthrough (MEDIUM-2 acceptance);
reads-alone-disabled restores the laundering (two independent nets — the reason read AND the
exhaustive-arms guard — each proven separately); dead shaper inside the OLD reserve blind band now
caught (HIGH-1 acceptance); conservation assert aborts on a deleted `notScored.push`; the clamp pin
fires on a both-sides 1.9b-style retune to 4096 (`min(4096, CC_PREVIEW_BYTES=2048)` named in the
failure). Suite 339/0/1 at tip, clippy clean, the four standing invariants unchanged.

Scope adjudications (4 files outside the brief's YOURS list): `prune.rs` +1 and `buf.rs` +1
**mechanically forced** (exhaustive struct literals gaining `decline_reason: None`);
`profile_1_5.rs` doc-comment fix **benign scope creep, correctly disclosed** in its own commit —
leaving a known-false claim to respect a file list would be the worse outcome; the
`envelope-v0-forward-compat.md` +1 **implied in substance** (that doc's job is to enumerate
`OPTIONAL_FIELDS`). All accepted.

Emit-site vocabulary as shipped (six reasons): `unchanged_within_budget`, `unchanged_over_budget`
(`post.rs:330`), `not_smaller_body_within_budget`, `not_smaller_body_over_budget` (`:385`, split by
`body_within_budget` — same line reached for opposite reasons, only the over-budget one is a
dead-stage symptom), `reply_over_budget` (`:401`), `event_append_only` (`record_failure`). Eight
no-reason paths, all structurally before any envelope exists; the harness reads
`committedEnvelope() === null` as fail-open ERROR, never as a pass.

Non-blocking findings, routed to Leg E: **F1 (MEDIUM)** — the vocabulary pinned by NAME not
MEANING; a one-word table flip (`unchanged_over_budget` to `"within"`) stayed cargo-green while the
harness printed the exact HIGH-1 falsehood about a dead shaper. **F2 (LOW/MEDIUM)** — zero corpus
fixtures exercised the new shipping-half liveness ERROR (all eligible fixtures emit
`reply_over_budget` and land in the adjudication nets instead). Plus: RESUME §5 prerequisite 4 only
covered transitively; an unearned "Verified by the reviewer" comment at `harness.mjs:668`.

## Leg E — ordered, three rounds, merged `00d0be6`

Brief: `docs/briefs/leg-e-harness-truth-hardening.md`. Four commits `417499d`/`f04da6e`/`c31b6d4`/
`0605938` + fix round `cbedaa6`/`1c174fb`. Rounds: APPROVE_WITH_FINDINGS, fix (E1, E2), APPROVE.
Suite 341/0/1 at the merged tip, clippy clean, invariants byte-identical.

**The brief was wrong once, and the implementer's refutation is the record's most useful part.**
The brief proposed cross-checking attributability from the envelope as
`truncated == false && bytes_shaped == bytes_raw`. The reviewer confirmed the rejection and
strengthened it: the predicate is **vacuous by construction** — `post.rs:668` sets
`bytes_shaped: reply.map_or(combined.len(), str::len)` and `truncated: reply.is_some()`, so on ANY
decline both terms are unconditionally true. It could never fail in either direction, and read as a
classifier it would call every decline attributable (counterexample measured: `reply_over_budget`
at 32,801 B whose bytes `ansi::strip` definitively changed). What shipped instead: a
naming-convention assert (no `_over_budget` name may map to `"within"` and vice versa) plus the
product-grounded rule that `unchanged_*` means over-attributable and everything else
over-unattributable, grounded at `post.rs:327`, the sole `!shaped.truncated` return.

**The F2 fixture is zero-marker by necessity, not laziness** — a healthy binary shapes every
in-band payload (probed at five error-signal densities), so an in-band fixture is always SCORED on
the shipping half and any marker would move the frozen `shipping-path 0/4 scored` invariant.
`probe-reserve-band`: 1,985 B / 250 lines, dedup- and monotonic-resistant BY CONSTRUCTION (no two
equal lines, no digits anywhere), band `(1,923, 2,048]` B where 1,923 = 2,048 minus the 125 B
pointer-header reserve for id `toolu_harness`. Dead binary: exactly 1 liveness ERROR; fixture
removed from the corpus, same binary: 0 — the instrument demonstrably went from untested to tested.
Guarded by `the_reserve_band_probe_is_still_in_the_reserve_band`, which reads the budget and the
harness's `tool_use_id` out of `harness.mjs` (the reserve carries the id twice — a rename moves the
floor).

Fix round: **E1** — the band pin's message claimed "Nothing else in this repo would notice"
below-floor drift; measured FALSE (the adjudication pin catches it on a healthy binary at 1,908 B).
Reworded to the narrower true claim: this pin fails earlier (cargo-test time), names the band
arithmetic, and survives the natural wrong move of editing `expected-adjudication` to match the
drifted fixture. **E2** — suffix-less reason names silently skipped the meaning check
(`event_append_only` to `"within"` stayed green); closed with `SUFFIXLESS_DECLINE_REASONS` (exempt
from the suffix RULE, not from having a mapping checked) and an exhaustive if/else-if/else whose
final arm panics on unlisted names. All five meaning-pin branches proven to bite at distinct sites.

Item E (store.rs stale comments) needed **no commit** — already fixed in `b64e7e9`, an ancestor of
the base; ancestry and content verified by both implementer and reviewer. The NEXT-STEPS loose-end
entry was stale, not the code.

## Carried forward to 1.9b / next session (none block anything today)

1. `fixtureLines()` — the unpinned JS reimplementation of `line_count` was PROMOTED in Leg D from a
   denominator to a verdict input (`harness.mjs:1220`, a term in the shipping liveness ERROR). Risk
   grade changed while the code did not. Still not ordered.
2. `Buffer.byteLength` models production bytes from a CRLF worktree (unchanged, known).
3. The shipping half's `"scored"` adjudication slot now means "the hook emitted a reply", not
   "markers were checked" — a future "scored implies at least 1 marker" assert would false-fire on
   `probe-reserve-band` (reviewer E3).
4. `SUFFIXLESS_DECLINE_REASONS` is checked one direction only — a stale entry naming a deleted
   reason sits unexercised. Can only fail to fire, never lie; nil exposure at one entry.
5. `probe-reserve-band` is Windows/CRLF-only and cannot be otherwise (in-band eligibility needs
   more than 120 lines; the CRLF/LF delta then exceeds the 125 B band width). On an LF checkout the
   band pin fails loudly; the fixture goes non-instrumental. Harness is already Windows-only.
6. Pre-existing, disclosed, not widened: the Generic half's own budget check has the same
   post-compression blind spot for eligible-over-budget collapse cases on a healthy binary; and
   `hookChecked === 0` / `retentionChecked === 0` with no unattributable fixtures still print GREEN
   (both flagged in-code as corpus-adequacy 1.9b prerequisites).
7. The harness never varies `tool_use_id` length in-run (always `toolu_harness`, 13 chars) — correct
   now that the boundary is read, but a regression in the reserve computation itself would need
   product-direct probing, as the Leg D reviewer did at four id lengths.
8. The shared scratch mutator (`mutate.mjs`, scratchpad-only) writes BEFORE validating — an abort
   can leave the tree mutated. Bit an implementer once (caught loudly via duplicate-const compile
   error). If it keeps being shared between legs: write to temp, validate, then rename.
9. RESUME-2026-07-29 §5 (1.9b prerequisites): items 1-3 closed by Leg D + Leg E; item 4 closed by
   Leg E in the requested form (`no_profile_max_shaped_bytes_reaches_the_persistence_floor` beside
   the `byte_threshold` sibling in `opts.rs`); item 5 (gap-21 merge) was already closed. **What
   still gates 1.9b is the owner's funding decision and gap 20, nothing technical from this list.**

---

# Phase 2 kickoff — gate memo, Wave 1 spikes, task 2.3 (2026-08-03/04)

## The gate

Owner ruling 2026-08-03: 1.11 dogfood WAIVED for time, P2 greenlit on the explicit infrastructure
rationale the standing rule requires — recorded honestly in `docs/p1-gate.md` (criterion 3 stays
FAIL, the token thesis stays UNPROVEN, task 2.6 stays the hard blocker). Trunk remains `p1-l2-mcp`.

## Wave 1 — spikes 2.1 (Codex sandbox) and 2.2 (ConPTY), both merged

Both ran in parallel, both corroborated by an independent reviewer (every 2.2 measurement
reproduced from a cold build, several to the byte; every 2.1 citation fetched at its pin, zero
mismatches), both went through an epistemics fix round before merge. Merged `61c6e49` (2.2, tip
`f62acbc`) and `f65ff1d` (2.1, tip `db32587`).

**Spike 2.1 headline** (`daemon/spikes/codex-sandbox.md`): Codex spawns local stdio MCP servers
through a bare `Command` with NO sandbox on any platform — the shape 2.12/2.14 assume is the one
that works. Sandboxed shell tool-calls cannot connect out (Windows MEASURED: named pipe EPERM,
loopback ECONNREFUSED, live controls both ways; Linux: seccomp denies `SYS_connect`
unconditionally incl. AF_UNIX; macOS: deny-default Seatbelt with a subpath-scoped
`allow_unix_sockets` escape). Consequence adopted for 2.3: the socket serves unsandboxed clients;
Codex reaches the daemon via a spawned stdio shim, so a connect-per-request client is first-class.
Filesystem-path UDS only, never abstract; no loopback-TCP fallback ever. **V4 of the validation
checklist is the runtime gate on the whole recommendation** — if an authenticated Codex run shows
MCP children ARE sandboxed, the shim design dies. Open: reconcile the two Codex pins used
(`e363b08c` body, `64bb809` §9).

**Spike 2.2 headline** (`daemon/spikes/conpty.md`): four measured contradictions of the roadmap.
(A) ConPTY deadlocks the shell until the terminal answers the startup `ESC[6n` DSR query — the
write path must synthesize bytes, and 2.5's grid should eventually own the real reply. (B)
`conpty.dll` sideloads from PATH (WezTerm's was silently bound on this machine) and the two hosts
DIVERGE on resize-reflow (749 B repaint / 11 markers vs 10 B / none); the same unqualified
sideload ships in Codex's vendored fork, so no crate choice dodges it; portable-pty 0.9 exposes no
pinning API and memoizes the choice once per process — host pinning is a process-start decision.
(C) `ClosePseudoConsole` can block forever and orphan a console host — teardown must be bounded
off the control path; the Job Object (Codex's proc-thread-attribute pattern) is the deterministic
fix. (D) A VT parser not resized in step with the PTY double-counts — PTY+grid resize must be one
atomic operation on the 2.4 interface. Also: modes 2048 AND 2026 unsupported by ConPTY (verified
with live DECRQM controls); reader EOF means master-dropped not child-exited (G1); writes succeed
into dead sessions (G4); `resize()` never errors (G5/G6); win32-input-mode requested but plain
bytes accepted (G9).

**Review-record notes:** the F6 evidence defect (field enumeration read at HEAD instead of the
pin, grep -A truncation) was root-caused as a CLASS, a second instance found and fixed, and the
mechanical fix adopted — `git grep <commit>` / `git show <commit>:<path>` read the object database
and cannot drift to the working tree. Use that form for every pinned-source citation.

## Task 2.3 — manifoldd skeleton, merged `e3dca64`

Brief `docs/briefs/p2-task-2.3-manifoldd-skeleton.md`; leg `491fe93..0679dee`, 7 commits; two
review rounds (APPROVE_WITH_FINDINGS → fix F1-F4,F6 → delta APPROVE). Suite 341→375/0/3 at the
merged tip, clippy clean, Linux typecheck clean.

What shipped: `crates/manifoldd` (registry, IPC server, CLI, bounded teardown) +
`crates/protocol/src/daemon_msg.rs` (additive; `envelope.rs` byte-untouched). Load-bearing
decisions, all reviewer-verified:
- **Windows lifecycle = Job Object assigned under `CREATE_SUSPENDED` before the child executes an
  instruction** (closes the grandchild-escape window — bite-check B1 measured 3 real orphans
  without the assign, including a grandchild of a gracefully-exited parent), with
  `KILL_ON_JOB_CLOSE` as the daemon-death backstop. The job is terminated even on the graceful
  path: "the child exited politely" says nothing about its descendants.
- **Stateless connect-per-request protocol**, version on every request, clean-EOF distinguishable
  from truncation, hostile length prefix rejected before allocation (now covered by a
  MAX+1 test after the reviewer PROVED the original cap-to-8 bite-check exercised only the write
  path — the guard was right, the record was not).
- **Waiter/control split** so teardown never blocks on the thread parked in `wait()`; liveness
  from `wait()` only. Deadlines: stop ≤2.0 s, kill ≤1.25 s by construction (measured 55-95 ms
  client wall time for a wedged-child kill).
- **The Unix spawn path is TYPECHECKED, NEVER EXECUTED, and honestly weaker** — both halves
  documented: a descendant can `setsid()` out of a process group, AND Unix lacks any
  daemon-death backstop (a SIGKILLed daemon leaks every session child). A cgroup closes both; a
  PID supervisor only the first. No-orphan is NOT claimed on Unix anywhere in the crate.
- The four 2.4 seams (pinned host at construction returning `PinnedHost`, atomic PTY+grid resize,
  synthesized-bytes write path, wait-only liveness) are doc comments on `spawn/mod.rs` carrying
  the measurements, reviewer-confirmed faithful to the corrected spike text.

Accepted deviations: CREATE_SUSPENDED+assign+resume instead of a proc-thread attribute list
(std::process::Command cannot pass one; 2.4 switches to the attribute-list form ConPTY forces
anyway — reviewer confirmed the PID-reuse hazard is closed by the held handle); foreground `start`
(no daemonize) with a flushed readiness line; `Cargo.lock` and the release opt-level override.

**Method lessons this phase (added to agent-workflow.md §2 where noted):**
1. Scratch PATHS need agent-unique prefixes, not just scratch trees — implementer and reviewer
   collided in the shared scratchpad (added to §2).
2. `cargo test` compiles examples but does not emit their binaries — a green suite can depend on
   a stale hand-built example in `target/`; test fixtures that must exist as processes belong in
   `[[bin]]` with `CARGO_BIN_EXE_*` paths (found by a bite-check failing for the wrong reason).
3. A bite-check that fails via the wrong mechanism proves the wrong guard — B6's cap-to-8 failed
   in `write_frame` and was read as read-side coverage; design the mutation so only the guard
   under test can catch it, and record why un-mutation-testable guards are that way.

## Standing next steps (in order)

- **2.4 PTY-owning session spawn** (Size L) — fills the four seams; switch to the proc-thread
  attribute list; pin the ConPTY host at process start; freeze the pty.rs stream/session
  interface at completion.
- Wave 2 after 2.4: 2.5 VT grid bake-off (wezterm-term vs alacritty_terminal; NEVER vt100) ∥ 2.13
  ConPTY hardening (scoped to host-substitution, not host-absence).
- **2.6 PTY re-validation is the hard blocker** before 2.7/2.9/2.11 fan-out.
- V4 Codex validation run (needs an authenticated Codex session — owner-adjacent).
- Owner-only, unchanged: gap 20, 1.9b funding, Leg R probe, §12 evidence debts per p1-gate.md.

---

# Task 2.4 — PTY-owning session spawn: reviews, rulings, merge (2026-08-04)

Merged `dd432a6`, leg `5cec7a7..de147e9` (9 commits). Suite 375 → **418 / 0 / 4** at the merged
tip, clippy clean, Linux typecheck clean. Brief `docs/briefs/p2-task-2.4-pty-spawn.md`. **The PTY
interface is now FROZEN**: `Terminal` (resize/info/write/output/subscribe), `PtyEvent::{Output,
Resized{epoch,size}}`, `PtySpawner::new(host) -> (Self, PinnedHost)`, `WriteOrigin`.

## Gate structure: two arms, deliberately

Empirical arm (the standing reviewer, Opus): acceptances, bite-check reproduction, scope, seams —
three rounds ending APPROVE. Unsafe-surface arm (Fable/xhigh): the hand-rolled Win32 core — verdict
SOUND_WITH_FINDINGS, then every closure verified. The split earned its cost: the auditor found by
lock-graph walk what the empirical arm's mutations could not reach, and the empirical arm proved
fake a positive control the auditor had no reason to run. Neither arm alone gates this class of leg.

## The three implementer contradictions of the brief, all upheld

1. **portable-pty rejected; 2.4 binds ConPTY itself** (3 GetProcAddress from an absolute-path
   module, pin read back via GetModuleFileNameW, per-spawner not memoized). The reviewer verified
   the inexpressibility is structural: the crate's attribute-list type has NO set_job and no
   generic setter, and its CreateProcessW hardcodes flags so CREATE_SUSPENDED cannot be injected
   either. Rejection recorded with 0.9.0 line citations in `spawn/pty/mod.rs`'s header. Cost
   accepted and stated: ~450 lines of unsafe Win32 is now the leg's correctness-critical surface.
2. **The spike-2.2 DSR startup deadlock is flag-induced, not ConPTY behaviour**:
   `PSEUDOCONSOLE_INHERIT_CURSOR`, which portable-pty ORs in unconditionally. 2.4 turns it off —
   no startup query at all; the DSR responder stays for programs inside the session. Verified
   empirically in both directions. Recorded in `spawn/mod.rs` where 2.5 reads it: do NOT design
   the grid around a startup CPR reply; own replies to in-session queries via
   `WriteOrigin::Synthesized`; fixtures must name their flags AND their host.
3. **`release_timed_out` unreachable by the route the brief named** — `ClosePseudoConsole` measured
   slow-not-unbounded; what stalls (behind a wedged host) is closing the output handle under a
   pending read and closing the job handle mid-close. Hence: release kills the tree FIRST, handles
   after; the field's honest status is "insurance, never observed true on 10.0.26200".

## The defect chronology — what the gate caught, in order

- **Implementer's own failure-path audit** (ordered ruling): abandon-path ordering bug, leaked
  process handle, console-host misattribution via `unwrap_or_default()` (could adopt ANOTHER
  session's host and kill it on teardown). The Fable auditor independently found the SAME three
  pre-fix — mutual corroboration on paths no test can reach.
- **Auditor F1 (HIGH, empirically reproduced)**: teardown deadlock — `Bridge::write` blocked in a
  full sync_channel send while HOLDING the writes mutex; shutdown's `lock(writes)` then hangs
  forever; `teardown` called `request_stop` unbounded FIRST, so `force_kill` (the rescue) was never
  reached; the same wedge propagated through the resize/`seq` lock. Fixed in four parts: clone the
  sender out + try_send (WouldBlock reported), consumer's DSR reply try_send with a counted drop,
  `Publisher::close` lock-free atomic, `request_stop` under `run_bounded` (STOP_REQUEST_DEADLINE
  250ms; stop worst case 2.25s, kill unchanged 1.25s).
- **Auditor F2 (MEDIUM)**: handle-recycling use-after-close — a raw HANDLE escapes, another thread
  closes it, the OS reuses the value for a concurrent session's pipe → cross-session byte theft.
  Fixed by OWNERSHIP: only the I/O thread closes its own handle when its loop ends; release touches
  no handles; the job kill is what unblocks parked reads (EOF arrives when the host dies).
- **Auditor R1 (residual)**: the abandon reorder did nothing when the host was NOT in the job
  (adopt-failure / identification-None paths). Fixed: pid-terminate on adopt-failure + bounded
  close on every abandon path. The follow-up re-derivation caught the implementer OVERCLAIMING a
  "measured" stall configuration it had never measured (open-but-unread ≠ closed-with-host-alive) —
  corrected to an honest inference in a comment-only commit, fix correct either way.
- **HPCON leak**: wait-thread-spawn failure never released; now bounded-released. `ConPty`
  deliberately has no Drop (a close that may block must only run under a bound) — reason recorded
  so nobody "tidies" one in.
- **THE FIX'S OWN DEFECT (auditor, Medium, proven with a counterfactual)**: the atomic close
  severed the thread-shutdown chain — consumer parked in `recv()` forever, writer thread + input
  handle leaked PER SESSION, and cooperative stop silently dead (every PTY session rode the grace
  window; invisible because force-kill and cooperative-exit share an end state and no acceptance
  asserted Graceful for PTY). Fixed: consumer polls `recv_timeout(100ms)` against the closed flag
  (drain-before-exit proven — Timeout means empty); cooperative-Graceful now MEASURED at 29ms; the
  acceptance-parity gap closed by a test that fails Forced-vs-Graceful when the EOF chain is severed.
- **Empirical F-A/F-B/F-C**: the dropped-DSR counter's assertion was one-sided (an over-counting
  counter passed the whole suite — discrimination added on the healthy path, `dsr_dropped()==0`);
  two stale 2.0s budget docs; the wedged-writer test detected an F1 regression by HANGING the suite
  (>150s) — rebuilt as a deadline where the timeout IS the assertion (now fails in ~5-7s, named).

## Standing untested list (all argued in comments at the code, none carrying a fake green)

The hand-rolled `CreateProcessW` failure paths; the ordering inside `release`; F2's handle
ownership; R1's abandon arms; the HPCON path. Common blocker: **an injectable Win32 layer does not
exist** — scoped as candidate 2.13 work, not smuggled into this leg. Also inference-only: the
abandon-path stall itself (labelled honestly). INFO residuals disclosed in code: cmd.exe/.bat
quoting (BatBadBut shape — no trust boundary crossed today), the search-path probe executes
DllMain (test-only), single-host `.find()` assumption, writer-wedged-forever handle leak (rare as
now framed).

## Method: five new workflow rules from this leg (all added to agent-workflow.md)

Freeze-under-review + broadcast freeze-state changes to every active reviewer; reviewers verify
from a clone at the named SHA; prove the mutant COMPILED (three independent occurrences in one
leg); acceptance parity when a task re-earns a merged task's guarantees; same-end-state mechanisms
need an instrument that distinguishes WHICH ran (§7 sibling). Plus a process fact: orchestrator ↔
implementer messages crossed four times in one leg — treat any implementer report that doesn't
acknowledge your latest order as evidence of a crossing, and reconcile item-by-item before acting.

## For 2.5 (read before designing the grid)

The `spawn/mod.rs` seam notes as amended by 2.4: no startup CPR reply exists (INHERIT_CURSOR off);
the grid owns replies to in-session queries; `PtyEvent::Resized{epoch}` + the documented
pipe-buffer ordering boundary (bytes already in the OS pipe at resize time are ordered after the
marker — unfixable without blocking on a read that may never return); `subscribe()` gives each
consumer a bounded queue with a `lagged()` count (a slow grid gets a counted hole, never silent
corruption); `Terminal::resize` can block behind a slow consumer (matters to 2.7 on connection
threads). Fixtures must name host AND flags.

---

# Wave 2 — tasks 2.5 and 2.13: reviews, rulings, merges (2026-08-04)

Both merged: **2.5 as `4bced0c`** (leg `6be07b3..2ee0b50`, 7 commits), **2.13 as `eb592d8`** (leg
`6be07b3..0e05ca4`, 10 commits; one mechanical `lib.rs` union conflict resolved at merge). All
five configurations green at the merged tip: **442/0/4** workspace default, **98/0/3** manifoldd
with `win32-fault-injection`, clippy clean in both configs, Linux typecheck clean. The two legs
ran concurrently on disjoint files with zero cross-contamination (verified by both gates).

## Task 2.5 — VT grid on `alacritty_terminal` (brief: p2-task-2.5-vt-grid.md)

**Bake-off verdict: `alacritty_terminal` 0.26, default-features off** (record:
`daemon/spikes/vt-grid-bakeoff.md`, reproducible via the detached comparison crate).
`wezterm-term` disqualified on a characterized defect — absolute CUP past the right edge leaves
the cursor one past the last column, producing a 13-cell row in a 12-column grid (their
`terminalstate/mod.rs:1000-1017`, deliberate for rewrap) — which breaks the per-row assumption
2.7/2.9 build on. **Both crates PASS the ConPTY reflow acid test — never quote this as "wezterm
can't do ConPTY reflow."** Two brief claims of mine were REFUTED by measurement and the record
carries the corrections: wezterm+termwiz is the HEAVY pick (330-package tree, unpublished
git-only dep with GUI submodules), and `Surface`/`Change` live in termwiz, not wezterm-term.
Dependency cost carried on two bases: 42 packages tree-size (right for comparing candidates),
**+34 marginal to this workspace** (what the repo pays; 8 overlapped). Memory at scrollback depth
is UNMEASURED for both candidates and the record says so — the vt100 ban was on memory grounds,
so the axis is live.

**The grid** (`vt_grid.rs`): `GridCore` (pure function of the event sequence) + `VtGrid` (pump
thread). Resize applies AT the `Resized{epoch}` marker (pinned by a between-events unit test —
no fixture CAN distinguish marker-time from just-before-next-output, structurally; disclosed as
B1b). Lag is `GridHealth::Lagged{missed}`, monotonic, never healed, asserted as a READ ZERO on
healthy paths; the starved test pins an exact conservation law (`epoch + missed == 600`). The
reflow fixture's expected screen was **hand-derived three independent ways** (spike 2.2 arm A,
the implementer, the reviewer) — derivation guards bite (non-hand derivation, inherit_cursor
capture, stray fixture all fail). alacritty's cursor-row damage overshoot is PINNED, not
tolerated. `alacritty_terminal::tty` (a complete second PTY implementation, in the lockfile) is
prohibited by a statement-scoped source-scan guard with an 8-row want/got battery — which caught
its OWN dead alias arm (a check that compiled, read correctly, and could never fire). Known
limits recorded at the guard: re-export chains undetectable; block comments/strings can only
false-positive.

**Review rounds:** APPROVE_WITH_FINDINGS → F1/F2/F3 fix → delta APPROVE_WITH_ONE_NEW_FINDING
(the line-scoped matcher missed rustfmt-wrapped brace imports — fixed statement-scoped; merged on
implementer evidence after the reviewer pre-validated the approach). The reviewer's F3 premise
was refuted by the implementer with measurement (a degenerate size cannot reach the grid as a
marker — the publisher clamps first) and the reviewer adjudicated its own finding wrong; the
integration arm covers the genuinely-live attach path. Sharp instrument note: `size()`
self-clamps through `TermSize::new`, so `rows.len()` is the only honest witness of degeneracy.

**DSR seam (NOT wired, recorded for 2.13/2.7):** three-way gate — intact AND uncontended →
truthful reply from the grid's real cursor; lagged OR contended → the `DSR_REPLY` constant;
count fallbacks. A lagged grid's cursor is a CONFIDENT wrong answer, worse than the crude
constant precisely because it looks better. Honest guarantee: "cursor as of the last event this
grid applied."

**Handoff item for whoever next touches `vt_grid.rs` (2.6/2.7/2.9):** add a comment on
`GridCore::resize`'s clamp: it guards a currently-public API against a currently-constructible
value (`TermSize` fields are pub; 2.7/2.9 are direct callers) — a live reachable path, not
future-proofing; any "unused guard" pruning must argue against that.

## Task 2.13 — the injectable Win32 seam (brief: p2-task-2.13-conpty-hardening.md)

**The seam** (`faults.rs`): ten named fault points + an ordered event log. Zero release cost
PROVEN structurally — feature-off macros expand to an EMPTY TOKEN STREAM (the auditor inserted
ill-typed garbage at a call site: default build compiles, feature build fails with E0425s), so
**both configurations must be built and linted on every commit** (a default build never
typechecks the injected expressions). Arming is per-thread (fault theft structurally impossible);
the log is process-wide with mark()/log_since() scoping.

**The five reasoned-not-tested paths are now bitten tests** — and the seam falsified two of the
leg's own claims, which is what it was for:
1. **R1's pid-terminate is redundant on a healthy host** (the bounded close reaps it; a childless
   wedge is not a stalling wedge — no shell exists to block on the unanswered DSR). Kept for the
   wedged configuration where the close is the reaper most likely not to arrive; claim narrowed
   at the call site.
2. **C3 REVERSED, then reconciled into a truth table** (all cells re-measured): what ends the
   writer thread depends on its state. Idle in `recv()` (the steady state) — ONLY
   `terminal.shutdown()` ends it; neither reaper can reach a thread not blocked on the pipe.
   Mid-`WriteFile` — the job drop also ends it. `ClosePseudoConsole` alone ends it in NEITHER
   state. The original discrepancy: a bogus instrument had silently selected which cell the
   isolations ran in. The shipped test exercises the idle-writer path deliberately (2s drain).
3. **The synthesis (implementer + auditor convergent):** spike 2.2 §1's "wedged console host" is
   not a single state, and the failure arms' sessions never enter the stalling variant. The
   triple redundancy (job drop / close / job.terminate) is insurance against UNMEASURED host
   states, not evidence about measured ones — empirically settled: no reachable configuration on
   10.0.26200 where exactly one reaper is solely load-bearing.

**Item B:** ConPTY bind/create/resize failures degrade with three-part error surfaces (what
failed incl. OS error + pinned host path; plain sessions unaffected; NO fallback exists —
anti-"try X" guard against invented fallbacks). **Item C:** `force_kill` bounded on both paths
(FORCE_KILL_DEADLINE 250ms); budgets now **stop ≤2.5s, kill ≤1.5s** worst case (measured kill
still ~55-95ms); Graceful/Forced parity pinned both ways.

> [!note] SUPERSEDED 2026-08-06 by task 2.9b round 1 — the worst cases moved by ≈0.1s
> 2.9b's per-session assembly adds a stop step at the top of `teardown`, so the worst cases above are
> now **stop ≈2.6s, kill ≈1.6s**. The enforced **deadlines are unchanged** at 2.5s/1.5s — what moved
> is wall time outside the deadline-governed region, and `kill` still clears the under-2s acceptance
> with ~0.4s of margin. **The added step is bounded by construction, not by a deadline**, and the
> round-1 gate MEASURED it rather than accepting the claim: `InputState::stop` stores its own flag
> BEFORE joining the grid pump, so both waits are concurrent and both bounded by the same 100ms poll —
> **one poll, not two**. Measured 104.1964ms for both pumps; teardown through `cmd.exe` 16.7795ms;
> 2.4's graceful drain still returns `Graceful` at ~166ms, so the Graceful/Forced parity above is
> un-regressed. The gate looked for an ordering that would serialise the two waits and found none (the
> grid pump does not take the mutex `stop()` holds). Evidence:
> `docs/reviews/2026-08-06-task-2.9b-round1-gate.md` §5.
>
> Corrected by the orchestrator, not by the implementer: 2.9b's brief does not give it `docs/**`, and
> it correctly reported the staleness rather than reaching outside its ownership.

**Gate:** dual-arm. Soundness (Fable): SOUND_WITH_FINDINGS, no code defects; adjudicated
triple-redundancy empirically. Empirical: APPROVE_WITH_FINDINGS — found the completeness check
self-satisfied by its own test text (fixed: scan restricted to the pre-`mod tests` region, with
a per-file truncation assert so a renamed marker cannot silently restore the whole-file scan —
a fail-open guarded inside the guard against a fail-open; CRLF-correct marker matching).

## Parked (none block anything)

- rustdoc: 6 unresolved intra-doc links (4 pre-existing: Consumer/Sequencer/Publisher::closed/
  PtyEvent::Resized; 2 from the seam commit: `fail_if_armed!`/`fault_note!` — macro_rules paths
  need `macro@` disambiguators). `cargo doc` is not in the gate; candidate one-commit clean pass.
- Per-session memory at scrollback depth: unmeasured for the chosen grid crate.
- The bake-off spike's `target/` (~1.6 GB, gitignored) is `cargo clean`-able.

## Method additions (agent-workflow.md updated where noted)

- **rustfmt rewrites this CRLF repo to LF** — running it on one file produces a whole-file diff
  and can silently reformat unrelated hunks. Hand-format instead. (→ §6)
- **A trailing `\` inside a `python - <<'PY'` heredoc eats the newline**, silently joining source
  lines; the artifact already exists in the tree (`windows.rs:955` pre-2.13). (→ §9)
- **The running-N-tests rule also catches "the tree you are testing does not exist"** — a clone
  from a removed path made every step fail and the runner printed a confident BITE; the
  compiled-proof check is what caught it. Second justification recorded. (→ §6)
- **Want/got batteries beat run-the-mutations**: asserting an expected verdict per row is what
  caught 2.5's dead alias arm (`want=BITE got=PASS`). (→ §6)
- Message crossings hit this wave twice more (a fix order racing completed work; an order
  describing a superseded tip). The reconcile-before-acting rule held both times.

## Where this leaves Phase 2

Done: 2.1, 2.2, 2.3, 2.4 (interface frozen), 2.5 (grid on alacritty), 2.13 (seam + hardening).
**Next: task 2.6 — PTY re-validation of the P1 shaping pipeline. THE HARD BLOCKER**: re-run the
full frozen checksummed corpus via the PTY path vs piped spawn, same 1.4/1.6 unmodified; any
locked metric regressing (median >10pp on a class, any retention fixture failing, precision
<95%) BLOCKS 2.7/2.9/2.11 until patched. Run FIRST and ALONE after 2.5. Then Wave 3
(2.7 ∥ 2.9a→2.9b ∥ 2.11) once 2.6 clears.

---

# Task 2.6 — PTY re-validation: VERDICT CLEAR, Wave 3 unblocked (2026-08-04)

Merged `69089ff`, leg `0bb48ca..8d23adf`. Gate: the reviewer reproduced the verdict end-to-end
from a fresh clone with its own binary and UPHELD CLEAR on all four adjudications. Suite 442/0/4
at the tip; `crates/shape` has ZERO changed lines (verified by numstat — the thing under test was
untouched).

## The verdict, precisely

**CLEAR on the three locked criteria** (narrow 30x120 viewport arm; wide arm as mechanism
control): worst per-class delta **−1.0pp** vs the −10pp threshold (attributed to hard-wrap by the
wide arm's −0.1pp); **0 retention regressions** — 13 markers, PTY 8/10 vs pipe's standing-RED
6/10 (gap 20's four pipe drops reproduce exactly in the wide arm; the +2 narrow-arm recovery is
wrap-shifted truncation, explicitly NOT claimed as a pipeline improvement); **specificity 100%
both arms** (0/650 flagged on PTY vs 0/407 pipe).

**The verdict's named limits (L1 is the headline):**
- **L1: three of six classes are UNMEASURED, not cleared** — package-manager-install and
  generic-noisy-other are under threshold, test-runner-failure exits 101 so PostToolUse never
  fires. Excluded as NO EVIDENCE (adjudicated STRICTER than the roadmap's literal reading, which
  would have scored 0.0pp deltas as passes); a pre-existing corpus gap, equally true of the P1
  pipe baseline — carried as 1.1 corpus work (over-threshold fixtures in those classes).
- L2: replayed pipe bytes cannot reproduce isatty-gated output — `bench/pty-escapes/` (1.4-pre)
  still owns that question. **Wave 3 must not read this verdict as covering it.**
- L3: n=1 per class in the frozen corpus; every "median" is one observation.

## The mechanism a future regression arrives by (measured, both directions)

ConPTY deletes blank lines (replacing them with cursor jumps), so line counts FALL while byte
counts RISE — payloads cross eligibility thresholds in BOTH directions.
**container-build: 139 → 129 lines against a 120-line threshold — NINE LINES OF MARGIN from a
−72pp cliff** (crossing takes its shipping-path reduction 72.4% → 0). The upward direction fired
live: probe-reserve-band grew 1,985 → 2,107 B across the 2,048 B budget and the expected-
adjudication pin caught it. **Anyone tuning thresholds (1.9b) or adding fixtures must read this.**

## Instrument notes (the battery caught two of its own defects)

A crashed scorer was byte-indistinguishable from a BLOCKED verdict at the exit code — four
want-BLOCKED rows "passed" under a crash; fixed by requiring the verdict banner before
interpreting any exit code (the reviewer verified the fix: under a crash, 0/13 behave). The
marker protocol ate each payload's final CRLF — two bytes, in the arm under test, in the
dimension the comparison turns on; caught by a guard reading dead, control: two fixtures now
round-trip ConPTY byte-identical. The strip protocol was adjudicated structurally sound
(anchored allowlist that REJECTS rather than strips quietly; nonce-collision prevention; the
end-to-end byte-identical control). `pin.mjs` anchors the reimplemented scorer to the project's
own harness.mjs, 10/10 markers, run unmodified in a pristine clone.

## RESOLVED 2026-08-05 — the 1.1 checksum gate is unpassable on Windows

> **The prerequisite measurement was run, and it disproved the premise the decision was parked on.**
> Fixed by `bench/corpus/fixtures/.gitattributes` (`** -text`). Gate goes **23 failures → exit 0**.
> The text below is retained as the record of what was believed before the measurement.

**The stated tension does not exist.** The item says a scoped `.gitattributes` is "in direct tension
with the baseline" because "the CRLF worktree bytes are what harness.mjs reads and what every Phase 1
invariant was measured against." **That is wrong about which files.** `harness.mjs` reads
`bench/injected-errors/` and `bench/benign/`; the checksum gate covers `bench/corpus/fixtures/`.
**Disjoint sets** — no corpus fixture is an input to any retention or false-positive number.

**What was measured** (2026-08-05, all local, no paid quota — `bench/injected-errors/harness.mjs`
shells out only to the local `mfd` binary; `bench/harness/run.mjs` is the one that spends money and
was not touched):

| Check | Result |
|---|---|
| Corpus checksum gate, before | **23 EOL-only failures**, 6 fixtures, exit 1 |
| LF-normalize corpus → re-run `harness.mjs` | **BYTE-IDENTICAL output** |
| LF-normalize corpus → checksum gate **with the existing manifest** | **exit 0** |
| `crates/mfd/tests/profile_1_5.rs` (the only Rust consumer) | **17 / 17 pass**; it reads manifest.json's `source-command` strings, not fixture bytes |
| `bench/corpus/manifest.json` itself | **untouched** — `git status` clean for it throughout |
| Files normalized | 23 files, **841 CRLF pairs** (the item's "~1,150" estimate was high) |

**The finding that makes this cheap: `manifest.json`'s sha256 values were computed over LF bytes all
along.** That is *why* every Windows checkout fails. So pinning the fixtures to LF makes the checkout
match the manifest **that is already committed** — no manifest regeneration, no content change, no
re-measurement of any invariant. The prediction that "both over-threshold fixtures stay over" never
needed testing, because the payloads those thresholds apply to are not corpus fixtures.

**Two operational gotchas, both found by rehearsing in a disposable clone rather than on trunk:**

1. **Adding the `.gitattributes` does NOT repair an existing checkout.** `git checkout -- <path>` is a
   **no-op** — git's stat cache still considers the files unmodified, so nothing is re-materialized
   and the worktree stays CRLF while the gate keeps failing. **A fresh clone gets it right
   automatically** (verified: exit 0, tree clean), which is the case CI cares about. For an existing
   worktree the recipe is: delete the tracked fixture files, then `git checkout -- <path>` to
   re-materialize them under the new attributes. Verified on trunk — 27 files, gate exit 0, tree
   clean afterwards.
2. **A stale instrument nearly misread step 1.** A `git status --porcelain -- bench/corpus/fixtures`
   count reported "1 modified" when the one line was the untracked `.gitattributes` itself, not a
   fixture. §7 again: the measuring apparatus reported motion that had not happened.

**Scope is safe and now precedented three times.** A per-directory attributes file governs only its
own subtree. Verified after the change: `crates/manifoldd/src/lib.rs` is still 56 CRLF / 0 bare LF,
while `bench/corpus/fixtures/vcs-log/raw.stdout.txt` is 0 CRLF / 369 bare LF. Prior scoped `-text`
pins: `bench/pty-revalidation/` (2.6) and `crates/manifoldd/tests/fixtures/casts/` (2.11).

**Reversible in one step:** delete the file and re-materialize.

**Unchanged by this:** the harness is still RED on **Gap 20** (`truncate.rs:197`), 4 markers dropped,
all in the two `cargo-test-workspace-*` fixtures the harness itself labels KNOWN RED. **That is a
separate standing owner item and this does not touch it.** Benign false positives remain **0 / 407**.

## Owner-decision item (ORIGINAL TEXT): the 1.1 checksum gate is unpassable on Windows

`bench/corpus/check-checksums.mjs` exits 1 with 23 EOL-only mismatches on ANY Windows checkout
(autocrlf, no .gitattributes; content verified NOT drifted — all 23 hash exactly after CRLF→LF).
**The obvious fix is in direct tension with the baseline**: a scoped .gitattributes changes
CHECKOUT bytes, and the CRLF worktree bytes are what harness.mjs reads and what every Phase 1
invariant (retention 6/10, false positives 0/407) was measured against. LF-normalizing shrinks
each payload by its line count (~1,150 CRLFs across the six fixtures; both over-threshold
fixtures predicted to stay over, but that is a PREDICTION). The settling measurement is scoped
and cheap: LF-normalize into a scratch clone, re-run harness.mjs, diff the invariants. Decision
deferred to the owner with that measurement as the prerequisite. Meanwhile
`bench/pty-revalidation/verify-corpus.mjs` (EOL-aware, drift-exact) is the working gate.

## Gate observations

O1: the 13-row bite battery has no row for verify-corpus.mjs (the reviewer verified independently
that it bites — a content edit fails naming the file; a 14th row would complete the declared
coverage). O2: the reviewer's fourth-absence-site hunt came up EMPTY and reported that as a
result — the empty-benign-fixture candidate VOIDs correctly.

## Wave 3 is open

2.7 (OSC133) ∥ 2.9a→2.9b (input-state) ∥ 2.11 (asciicast) — three read-only consumers of the
frozen 2.5 grid stream. Convergence after: 2.8 → 2.10 → 2.12 → 2.14. Handoff items for Wave 3
briefs: the vt_grid.rs resize-clamp comment (from the 2.5 record), L2 (pty-escapes still open),
the INHERIT_CURSOR amendment, and the DSR seam design (three-way gate, in the 2.5 record).
