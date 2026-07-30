# Leg D — stop predicting, start reading: `decline_reason` and the harness-truth fixes

Ordered 2026-07-29 from `RESUME-2026-07-29.md` §4 under owner ruling (`p1-open-decisions.md` item
15): the frozen `crates/protocol` `Envelope` **may gain exactly one OPTIONAL field,
`decline_reason`** — nothing else about the protocol may change. Anything beyond that one optional
field: stop and escalate.

## 1. The charter

Leg C's guard and its sibling checks predicate on `(rawLines, rawBytes, thresholds)` — a JS
**prediction** of a decision the product makes in Rust. HIGH-1 proved the prediction wrong in a
non-monotonic band (laundered-size count swings 155→1 on `tool_use_id` length alone), and every
"corrected threshold" is still a predicate over the wrong variables. The fix shape that survives
(three alternatives measured dead — see `RESUME-2026-07-29.md` §4 item 1): **the product states why
it declined; the harness reads the statement.**

Context you must not re-derive or re-litigate: platform behaviour is settled in
`docs/l2-payload-contract.md`; the HIGH-1 measurements and the deadness of the three alternative
fix shapes are settled in `RESUME-2026-07-29.md` §4 and `p1-step1-rulings.md` (note the RETRACTED
banner there — do not trust numbers inside the banner).

## 2. What to build — four items, ONE COMMIT EACH, in this order

### (A) `decline_reason` on the Envelope, emitted by the product

- Optional field, absent = legal, old envelopes stay valid, **no version bump**. Mirror exactly how
  `Envelope::OPTIONAL_FIELDS` gained its previous two fields, including the conformance-test pin.
- In `crates/mfd/src/hook/post.rs`: enumerate **every** path where the hook decides not to shape /
  returns the payload unchanged (under `MIN_LINES`, under budget, the `post.rs:253`
  never-make-it-worse refusal, and any others you find — enumerate from the code, not from this
  list). Emit one stable machine-readable reason string per path. Document the vocabulary where the
  field is defined.
- **The field is observational only.** No existing decision path may change behaviour. Do NOT make
  any product const `pub` to support this (standing design rule A).
- Conformance pin: prefer a **source regex** over a behavioural pin where a constant is involved —
  it fails on the declaration and needs no fixture in the affected band.

### (B) HIGH-1 + MEDIUM-2 — both harness halves read the reason

One payload class, two sides, currently failing in opposite directions: the shipping guard
**launders** a dead shaper as legitimate PASSTHROUGH inside the reserve band; the Generic half's
`eligible !== changed` check **false-ERRORs** healthy under-budget passthroughs (measured at 1,880 B
and 2,000 B).

Fix scope is **three sites plus the Generic half**:
1. the shipping guard's exemption term (`rawBytes <= maxShaped` — the wrong boundary),
2. `41adebc`'s derived condition, which sits at the same wrong 2,048 B boundary,
3. the prose premise above them claiming "truncation cannot hide in this band" — HIGH-1 disproved
   exactly that sentence,
4. the Generic half's eligibility check.

All four replace threshold prediction with **reading `decline_reason`** (plus, where it directly
serves the check, the already-committed `truncated` / `bytes_shaped` fields the harness has never
read — available at zero protocol cost). A missing `decline_reason` where one is expected is a
**liveness ERROR**, never a pass: the whole point is that silence stops being interpretable as
health. Derive any budget/threshold claim you still need **locally in the harness, and abort if it
cannot hold** (the `41adebc` lesson) — never import a number from prose.

The target shape is the repo's one item in this family nobody has ever had to fix:
markers.json's `profile` field — **stated in data, verified against the real product by a test**
(`every_fixture_profile_matches_the_real_classifier`). Converge on that shape.

Known predict-don't-read siblings (`RESUME-2026-07-29.md` §7) — `fixtureLines()` as an unpinned JS
reimplementation of `line_count`, and `Buffer.byteLength` modelling production bytes from a CRLF
worktree: **NOT ordered.** Report where they bite your work; do not fix them unsolicited.

### (C) The conservation assert (registration starvation)

After the harness's main loop: `scoredFixtures + notScored.length + livenessErrors ===
fixtures.length` — hard abort on violation. This catches a deleted `notScored.push(...)` and any
future exemption branch that forgets to register (deleting that one push today makes a 20,014 B
fixture vanish from all bookkeeping at exit 0). Also **correct the overclaiming comment** at
`a62ea39`'s "there is no second place to forget" — the first place can still be forgotten; the
assert is what closes it. This is manifest-vs-buckets, gap 21d's shape one level in.

### (D) The clamp pin that 1.9b arms

`effective_max_shaped_bytes` clamps to `CC_PREVIEW_BYTES` for payloads ≥ the 20,833 B persistence
floor, but the both-way pin at `crates/mfd/tests/pipeline_1_6.rs:1171-1177` compares
`opts.max_shaped_bytes` — the raw field — inert today only because `min(2048, 2048)`. Extend the pin
to also compare `effective_max_shaped_bytes` at a `raw_len` **above** the floor, so a 1.9b retune
above 2048 cannot hold both sides in lockstep on a value the product does not use there.

## 3. Files

- YOURS: `crates/protocol/src/**` (the one field + its pin only), `crates/mfd/src/hook/post.rs`
  (emit sites only), `bench/injected-errors/harness.mjs`, `bench/injected-errors/markers.json` (only
  if reasons are recorded per-fixture), `crates/mfd/tests/pipeline_1_6.rs`, plus the conformance
  test file wherever the prior OPTIONAL_FIELDS pins live.
- NOT YOURS: `docs/**` (orchestrator), `bench/tasks/manifest.json` (just swept by leg/docs-sweep),
  everything else in `crates/`. Stop and report if an item seems to need one.
- Worktree: `git -C C:/Users/dev/agentic-terminal-p1 worktree add -b leg/d-read-the-product
  C:/Users/dev/agentic-terminal-p1-legd p1-l2-mcp` (branch from integration AFTER the
  docs-sweep merge — the orchestrator will confirm the base tip in the dispatch message).
- **Product-diff audit** (this leg, unlike Leg C, legitimately touches product code): with every
  report, paste `git -C <worktree> diff <base> --stat -- crates/` and confirm it contains ONLY the
  protocol field/pin and the post.rs emit sites. Anything else in `crates/*/src` is residue.

## 4. Bite-check and mutation discipline (non-negotiable)

- Bite-check **every** new test and every new harness guard: commit first → apply one mutation →
  **prove the mutation landed** (print the changed line / diff / grep the new literal; a non-landing
  mutation is an aborted run, not evidence) → run only the covering check → confirm it fails **for
  the right reason** (read the message) → restore from a scratch copy, NEVER any
  `git checkout`-family command.
- CRLF tree: EOL-agnostic anchors; abort unless the anchor matches exactly once; run one
  deliberately-wrong-anchor control to prove the abort fires.
- If you add two guards, prove each one **alone** (mutually-masking-guards trap).
- Fixtures must defeat every compression stage — a `monotonic`-collapsible generator made a band
  look 10× too wide last leg. Build the fixture that would embarrass you.
- Answer in your report: **does anything you wrote conclude from an absence** without independently
  proving the thing was attempted — and is the prover different from the thing under test?

## 5. Verification (run yourself, paste your own numbers)

Prepend `export PATH="$HOME/.cargo/bin:$PATH"` per invocation; absolute paths and `git -C <abs>`
everywhere (cwd resets between calls); `MANIFOLD_HOME=<your scratch dir>` INLINE on the same command
line as any `mfd` invocation, never via a prior export; no verdict through a pipe — file + bare
`$?`; no `jq`, use `node -e`; **never invoke the claude CLI** (paid quota); repo LOCAL-ONLY, never
push.

1. `cargo build --release -p mfd`, `cargo test --workspace`, clippy `-D warnings` — all green at
   your tip (baseline at base: 335/0/1).
2. **The load-bearing reproduction, re-proven at your tip, at `tool_use_id` lengths 16, 28, 32**
   (the band is non-monotonic — measure, never reason):
   - dead `fit_to_budget` → liveness ERRORs, `SHIPPING-PATH RETENTION: INVALID`, exit 1 — and now
     with the **reason mismatch named in the error text**;
   - healthy binary, legitimate under-budget passthrough → **no false-fire on either half** (this is
     MEDIUM-2's acceptance);
   - your new reads alone disabled → the laundering returns (proves the fix, not a neighbour, is
     load-bearing);
   - dead shaper at a size **inside the old reserve blind band** → now caught (this is HIGH-1's
     acceptance — the class the old guard exempted).
3. Conservation assert: delete the exempt branch's `notScored.push` on a scratch clone → the assert
   aborts loudly; restore.
4. Item D: mutate `CC_PREVIEW_BYTES` handling on a scratch clone → the extended pin fails on the
   declaration/derivation, not silently.
5. The full harness run: expected verdict lines will legitimately CHANGE (Generic false-ERROR class
   gone; reasons now printed). Paste the complete before/after verdict-line diff and propose it as
   the new expected table — the reviewer will re-derive it independently. `retention: 6/10` and
   `false positives 0/407` are NOT expected to change; exit stays 1 while gap 20 stands. If either
   changes, that is a finding to report, not to absorb.

## 6. Hard limits

Exactly one optional protocol field. No product behaviour change. No `pub` consts. No edits outside
§3-YOURS. No pushes. No claude CLI. One commit per item, A→B→C→D. If B turns out to need a second
field or a semantic change to an existing one — **stop and escalate with findings; that reopens the
owner ruling.**

## 7. Report

Status (DONE | DONE_WITH_CONCERNS | BLOCKED | NEEDS_CONTEXT); four commit SHAs; per-item file:line;
the decline-reason vocabulary you defined; pasted verification output for §5 items 1-5 including the
before/after verdict diff and the product-diff audit; the full bite-check table; the
concluding-from-absence answer; anything noticed but deliberately not changed.

It is always OK to stop and say this is too hard. Bad work is worse than no work and escalating is
never penalized. Three times last phase an implementer overrode an orchestrator ruling with
measurement and was right — if a ruling above looks wrong once you are in the code, say so with
reasoning rather than implementing something you believe is incorrect.
