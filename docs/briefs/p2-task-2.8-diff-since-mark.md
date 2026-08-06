# Task 2.8 — Offsets to diff-since-mark

**Status: READY TO DISPATCH.** Dependencies 2.7 and 2.5 are both merged. Written 2026-08-05 by the
orchestrator while the evidence from 2.7's gate was fresh; it carries findings that are NOT
obvious from the code and would be expensive to rediscover.

**File:** `crates/manifoldd/src/diff.rs`
**Size:** M. **Deps:** 2.7 (merged), 2.5 (merged).
**Roadmap acceptance:** mark, output, diff → exactly the new region; covered by the 2.11 replay
regression.

## Anchor mechanics — settled by 2.7's gate, do NOT re-derive

`CommandEnvelope` was assessed as the anchor for this task and found **SOUND**. What is established:

- Spans are **absolute offsets into the same concatenated byte sequence `GridCore::feed` consumes**.
- Spans are **half-open and markup-excluded**.
- Envelope `id`s are **monotonic and stable**.
- `open_envelope()` gives a **live anchor without waiting for the command to close** — you do not
  need a `D` mark to start diffing.
- The module header states the replay recipe: **feed to `output.start`, snapshot, feed the rest,
  diff.**
- Pinned by hand-written-offset tests and a transcript-reconstruction test proving spans concatenate
  back to the session minus markup, non-overlapping and monotonic.

## THE THREE CAVEATS — each is a real defect if ignored

**1. The command span is a BYTE-RANGE anchor, NOT a command string.**
PSReadLine render traffic lives inside it. Do not treat the span's bytes as the command text; do not
compare spans by string equality; do not assume the same command produces the same span bytes.
Measured evidence: five takes of the same session produced spans of **934 / 798 / 1016 / 798 / 762
bytes** with an **identical stats block**. The offsets do not reproduce; the arithmetic does. An
implementation that assumes the span holds a command string works on bash and silently corrupts on
PowerShell.

**2. `spans_resize` means the span CONTAINS a ConPTY repaint.**
When that flag is set, the byte range includes terminal-generated repaint traffic that the user
never typed and no program deliberately emitted. Diffing must handle it rather than treating it as
new program output.

**3. Under the documented PowerShell profile, `output` is `None`.**
So **diff-since-mark on that shell has NO output span to anchor against** until the PSReadLine
Enter-handler snippet ships. This is disclosed, not hidden, and it is a **known limitation to
surface explicitly**, never to paper over with a silent empty diff. It ties to owner decision 4 (the
profile snippet is critical path, not polish) — that decision is the OWNER's and is still open, so
build for both worlds and say which one you are in.

Related settled facts: a **bare PowerShell session emits ZERO OSC133 marks**; no released PSReadLine
emits them; Windows Terminal SYNTHESIZES `C` (it is a consumer, not a producer), so **D-without-C is
the healthy Windows shape**.

## Regression coverage

Comes from 2.11's asciicast replay, now merged. **Assertion rule inherited from that gate, and it is
binding:**

> Assert on **mark set / order** and on **grid state after applying events up to a point**. NEVER on
> **marker-vs-byte adjacency.**

Why: the recorder can write a marker line immediately *before* the bytes completing a multi-byte
glyph, if an output chunk ends mid-character and a marker or resize arrives first. The window is at
most ONE incomplete glyph and sub-millisecond. The bound is **proven, not probable**: OSC133 envelope
bytes are ASCII escape sequences and are therefore never held in the recorder's UTF-8 carry, so a
marker can never jump ahead of the output that *semantically* triggered it — only ahead of an
unrelated in-flight display glyph. See `recorder.rs:177-182`.

## Method — non-negotiable, all learned the hard way here

- **Absolute paths for every file operation; `git -C <abs-path>` for every git command.** cwd
  silently resets between tool calls in this harness.
- **Scratch: use `git clone`, never `cp -r`** (a copied worktree's `.git` is a FILE pointing back at
  the shared repo admin directory). **Pin BOTH the scratch DIRECTORY and an agent-unique prefix** on
  every path and log file — an agent once wrote a clone and four logs into the trunk worktree, one
  `git add -A` from being committed.
- **Bite-check every new test.** Commit first, revert one fix at a time, run only the covering test,
  confirm it fails for the RIGHT reason, restore from an in-memory copy — **never** `git checkout --`
  or any checkout-family command.
- **Prove the mutant LANDED and COMPILED.** Assert the file changed as intended and abort if not; require
  `running N test` in the output before interpreting any exit code. A compile error's exit status is
  byte-indistinguishable from a clean test failure.
- **Never read a verdict through a pipe.** `| tail -N` reports the pipe's exit status and truncates
  evidence. Redirect to a file, capture `$?` on the bare command, then grep. Note `cargo test
  --workspace` emits one `test result:` line PER BINARY (~33 now) — sum across all of them.
- **When a residue check and the diff disagree, the diff is the authority and the grep is the broken
  instrument.**
- **EOL: scoped `.gitattributes` files** (current list in `docs/agent-workflow.md` §6 — this brief
  said "two" when written on 2026-08-04 and a third was added on 2026-08-05) pin byte-evidence
  fixtures to LF while the rest of the repo is
  CRLF under `core.autocrlf=true`. Match anchors **EOL-agnostically in BOTH directions**, aborting
  unless matched exactly once.
- **NEVER run `cargo fmt`** — `--check` fails at base (`ipc.rs:194`, pre-existing) and rustfmt on
  `lib.rs` follows submodules into unowned files.
- **`daemon_2_3`'s drain tests are load-flaky** under concurrent builds; re-run that binary in
  isolation before reporting such a failure.
- **Windows MAX_PATH:** a scratch clone's default `target/` can exceed 260 chars and fail with
  `LNK1104`. Use a short `CARGO_TARGET_DIR`.
- Repo is **LOCAL-ONLY**: no remotes, never push. **Never invoke `claude -p`** (spends paid quota).
  Set `MANIFOLD_HOME` to a prefixed scratch dir in any test run.

## Baseline at dispatch

Trunk `p1-l2-mcp`: **501 passed / 0 failed / 8 ignored** workspace; **157 / 0 / 7** on
`-p manifoldd --features win32-fault-injection`; clippy **0 warnings** both configs. All
orchestrator-measured after the 2.7 and 2.11 merges.

## The question to answer in the report

> Does anything you wrote conclude from an absence — treat "X did not happen" as evidence without
> independently proving X was attempted, where the thing proving it is different from the thing
> under test?

For 2.8 specifically: **"the diff is empty" is produced both by a correctly-quiet region and by a
diff that never ran.** Prove the mechanism executed before interpreting emptiness. And if you find
one such site, sweep for siblings — on this project the answer to "just one?" has never once been
yes.

**It is always OK to stop and escalate. Bad work is worse than no work.** If a ruling above looks
wrong once you are in the code, say so with reasoning rather than implementing something you believe
is incorrect — three times on this project an implementer overrode an orchestrator ruling and was
right.
