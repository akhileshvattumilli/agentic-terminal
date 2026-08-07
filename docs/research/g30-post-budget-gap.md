# g30 — the `post.rs` shipping-vs-generic budget gap, traced to a conclusion

**Leg `leg/g30-post-budget-gap`, 2026-08-07.** Task #30 from `docs/RESUME-2026-08-06.md` §3.4, the
item that record names as the real remaining blocker on §12 criterion 3.

Instrument: `bench/g30-post-budget-gap/accounting.mjs`, output committed beside it as `output.txt`.
Every number below is a difference between real invocations of the shipped `mfd` binary. The script
exits non-zero if the accounting fails to sum, so a committed `output.txt` ending in
`ACCOUNTING CLOSES` is itself the claim that the residual is zero.

All figures are from a **CRLF checkout** (measured at the byte level in the output: CRLF 450 / bare
LF 0 on both fixtures, which carry no `.gitattributes`). An LF checkout moves every byte count.

**Regeneration proof (§6 seventh gotcha), run in a fresh clone, not in this tree.** `git clone` of this
branch at `edd4d50`, `cargo build --release -p mfd` in the clone, then the committed script with no
`MFD_BIN` override: exit 0, and `git status` clean afterwards — `output.txt` regenerated **byte for
byte** against an independently built binary. Proven to have actually run rather than inferred from the
clean status: the run wrote 14,974 bytes of stdout and `output.txt`'s mtime is later than both the
checkout's and the binary's. `bench/g30-post-budget-gap/.gitattributes` pins the script and the report
to LF so the clone materialises them exactly as measured here; verified positively with
`git check-attr -a` (`text: unset` on both), because a `.gitattributes` matching nothing also produces
a clean status. The first attempt at this proof **failed**, and usefully — see §6.

`edd4d50` is the last commit that touched `bench/g30-post-budget-gap/`, so
`git diff edd4d50 -- bench/g30-post-budget-gap/` is empty at every later tip and the proof continues to
cover the committed artifact exactly. Check that diff rather than the tip SHA before trusting this
paragraph — a proof pinned to a SHA is a restated fact, and restated facts go stale.

---

## Answer, in one paragraph

The gap is **fully accounted — residual 0 B in every cell** — and it is **(c): the documented
explanation is wrong about which mechanisms cost the bytes.** Neither of the two things
`crates/mfd/src/hook/post.rs` names is the gap. The pointer-header reserve is not a ~100 B tax but a
160 B one at production id widths, and it is close to **self-cancelling** in total-byte terms because
the header is added back into the reply that the budget measures; the post-shape redaction re-check
contributes **exactly 0 B** on every fixture. What actually costs the bytes is (i) `TestRunnerFailure`'s
summary bridging in `crates/shape/src/stages/truncate.rs::error_regions`, worth **+3, −248, −277 and
−365 B** across the four measured cells, and (ii) a **marker stamp tax of 70–217 B** that is charged to
the body *after* its budget was fixed and is nowhere reserved for. Worse, the "284–407 B gap" is **not a
well-defined quantity at all**: it is a point sample taken at the retention harness's synthetic 13-byte
`tool_use_id`, and it ranges **−33 B to +403 B** across id widths 1–40. And the finding that matters
most: **closing the byte gap does not buy marker retention.** At the verified production id width of
30 B, `cargo-test-workspace-long` reaches 2039/2048 B — 99.6% of the cap, **more bytes than the generic
path spends** — and retains **0 of 3** scored markers where the same path under `Generic` retains 1. In
that cell bridging costs **+3 B** and still drops every marker, which is the sharpest form of the
result: bridging is not mispriced, it is picking the wrong content. Holding framing constant and varying
only the profile produces that differential in **three of the four cells** (`-long`@13 is 0/3 under both
profiles, so it shows none), and turning the flag off recovers **2 of the 4** scored markers **at the
production width** (1 of 4 at the harness width) — the other
two are dropped under `Generic` too and belong to ordinary allocation. The §12 criterion 3 blocker is
therefore **misdiagnosed**: it is an allocation problem, not a budget problem, the ~300 B was never the
margin between meeting and missing the bar, and the flag that exists to protect the failure summary is
what removes half of what is missing.

---

## 1. The two paths, and why the profile is the variable nobody named

| | generic instrument | shipping path |
|---|---|---|
| entry point | `mfd shape` | `mfd hook post` |
| profile | `ShapeProfile::Generic`, hardcoded at `crates/mfd/src/main.rs:174` | from `tool_input.command` via `hook::profile::profile_of` |
| on these fixtures | `Generic` | `TestRunnerFailure` |
| pointer header | none | prepended, and reserved out of the budget first |
| marker stamping | none | `[manifold` → `[manifold:<id>` on every marker |
| cap | 2048 B | 2048 B |

The cap really is identical: all seven profiles set `max_shaped_bytes: 2 * 1024`, and both fixtures
are under `CC_PERSISTENCE_FLOOR_BYTES`, so `effective_max_shaped_bytes` is a no-op.

`Generic` and `TestRunnerFailure` differ in three fields — `line_threshold` (200 vs 400),
`byte_threshold` (16 vs 20 KiB) and `protects_failure_summary()` (false vs true). Both fixtures are
450 lines, so both are eligible under both profiles, and `fit_to_budget` zeroes the thresholds before
calling `truncate`. So the thresholds cannot be the mechanism — and that is **measured, not argued**:
the script runs a `VcsLog` control (`git log --stat`), which differs from `Generic` in *both*
thresholds (120 lines / 8 KiB) and agrees with it on `protects_failure_summary`. The two produce
**byte-identical replies at both id widths the accounting uses.** That leaves summary bridging as the
only difference. Across the four measured cells it is worth **+3, −248, −277 and −365 B** — and the
`+3` (`-long` at the production width) is the one to keep in view: there, bridging costs essentially
nothing and still drops every marker. It is not an outlier to trim from a range; it is the cell that
separates "bridging is expensive" from "bridging picks the wrong content", and it says the second.

That control needs a control of its own, because two profiles agreeing proves nothing if the two
commands never reached different profiles — a `git log --stat` that classified as `Generic` would make
R1c pass vacuously, and a vacuous control is byte-identical to a real one (§7). So the script also
drives both commands with a payload sized into the band where the two profiles **must** disagree:
11,549 B over 150 lines, above `VcsLog`'s 8 KiB byte threshold and below `Generic`'s 16 KiB one, under
both line thresholds. Measured: `git log --stat` shapes it to 402 B, `frobnicate --all` declines it
with `unchanged_over_budget`. The two commands do reach two profiles, so R1c's agreement is a result.

## 2. The accounting

Four rungs, each a real invocation. `R0 → R1` is everything `post.rs` adds as framing; `R1 → R2` is
the profile.

```
R0   mfd shape                        profile Generic, 2048 B budget, no header, no stamp
R1   mfd hook post, `frobnicate --all` profile Generic, body budget 2048 − header, stamp applied
R1c  mfd hook post, `git log --stat`   CONTROL — must equal R1 byte for byte
R2   mfd hook post, the real command   profile TestRunnerFailure
```

`R0 → R1` is decomposed from four independently measured quantities: `R0`; the header width, read off
the reply's first line; the stamp tax, counted as (stamped markers) × (1 + len(id)) by literal split;
and `shape()`'s own output length, recovered as `body − stamp tax` (exact, because the redaction
placeholder count is zero). So the decomposition cannot conceal a term, and the script asserts the
residual is 0.

### `cargo-test-workspace-single-mid` (raw 15,208 B)

| term | id 30 B (production) | id 13 B (harness) |
|---|---:|---:|
| R0 generic `mfd shape` | 2043 | 2043 |
| (a) body loses budget to the header reserve | −345 | −345 |
| (b) marker stamp tax added to the body | +155 | +70 |
| (c) redaction length change | 0 | 0 |
| (d) pointer header prepended to the reply | +160 | +126 |
| **= R1 hook post, profile Generic** | **2013** | **1894** |
| (e) `TestRunnerFailure` summary bridging | −365 | −248 |
| **= R2 hook post, real profile (SHIPPING)** | **1648** | **1646** |
| **observed gap, R0 − R2** | **395** | **397** |
| residual after (a)–(d) | **0** | **0** |

### `cargo-test-workspace-long` (raw 17,749 B)

| term | id 30 B (production) | id 13 B (harness) |
|---|---:|---:|
| R0 generic `mfd shape` | 2015 | 2015 |
| (a) body loses budget to the header reserve | −356 | −231 |
| (b) marker stamp tax added to the body | +217 | +112 |
| (c) redaction length change | 0 | 0 |
| (d) pointer header prepended to the reply | +160 | +126 |
| **= R1 hook post, profile Generic** | **2036** | **2022** |
| (e) `TestRunnerFailure` summary bridging | **+3** | **−277** |
| **= R2 hook post, real profile (SHIPPING)** | **2039** | **1745** |
| **observed gap, R0 − R2** | **−24** | **270** |

Read the two tables together and the recorded framing collapses:

- **The header reserve is not the gap.** Terms (a) + (d) net to **−185 B** (`single-mid`) and
  **−196 B** (`-long`) at a production id width — and then term (b) hands **+155 to +217 B** straight
  back, because the stamp tax pads the reply. All framing together costs `single-mid` **30 B** and
  costs `-long` **−21 B**, i.e. on `-long` framing makes the reply *bigger* than the generic one. A
  "~100 B pointer-header reserve" is not the right shape of claim about a quantity whose net lands
  between −21 and +30.
- **Redaction is exactly 0 B, on every fixture, at every width.** `post.rs`'s doc comment on
  `shape_within_budget` explains the post-shape re-check as a defence against `[manifold:redacted]`
  being longer than what it replaces. Measured, redaction never fires on these payloads, and the
  growth the re-check is actually absorbing is **marker stamping**. The comment names the wrong
  mechanism. (The stage is not dead: the script seeds a GitHub-token-shaped string into the payload
  and the placeholder appears and the secret does not survive — so the zero reads as "nothing
  matched", not as a dead stage.)
- **Amplification, not arithmetic, is where the body loses.** Taking 160 B out of the budget costs the
  body **345 B** (2.16×, `single-mid`) and **356 B** (2.23×, `-long`) under `Generic`; at the narrower
  126 B reserve the same two cells are 1.83× and 2.74×. Under `TestRunnerFailure` the four measured
  cells are **2.01× / 3.81× / 4.24× / 4.60×** — `-long`@30 is the 2.01×, and quoting only "3.8–4.6×"
  would have hidden it. The allocator's fill quality is not a smooth function of its cap.

## 3. The gap is not a number — it is a function of `tool_use_id` length

The header carries the id **twice** and every stamped marker carries it **once**, so the whole
accounting rides on the width of a string that has nothing to do with the payload. Sweeping id widths
1–40 (full table in `output.txt`):

| fixture | gap range over widths 1–40 | at harness width 13 | at the verified production width, 30 |
|---|---:|---:|---:|
| `cargo-test-workspace-long` | **−33 … 366 B** | 270 B | **−24 B** |
| `cargo-test-workspace-single-mid` | **−4 … 403 B** | 397 B | 395 B |

**The verified production width is 30 B, and it is exactly one width, not a range.** Two independent
captures, both real Claude Code payloads:

- `REAL_ID` in the script is `toolu_015uzPeGYUpkm1n4LywdT6gr` (30 B), taken from
  `crates/mfd/tests/fixtures/post-failure-payload-large.json` — probe P7's captured payload, carrying a
  real session UUID and a real transcript path (`docs/l2-payload-contract.md:14`: every statement there
  is backed by a captured payload in that directory).
- The live benchmark run `bench/harness/results/smoke-2026-07-27/` holds **six distinct ids, all 30 B**,
  which corroborates the width independently of the fixture.

`bench/injected-errors/harness.mjs` sends a synthetic **13 B** `toolu_harness`. Those are not
interchangeable, and every shipping-path figure in the record was taken at the synthetic one.

> [!warning] An earlier revision of this section badged the width as "29–30 B" and sourced it to the
> smoke run. **Both halves were wrong**, and the gate caught them. The smoke run holds six ids and every
> one is 30 B; `REAL_ID` is not in the smoke run at all. The "16 distinct ids, one 29 B and fifteen 30 B"
> census was a **repo-wide** sweep, not a smoke-run one, and its lone 29 B member is
> `toolu_bench000000000000000000` — a synthetic placeholder from `bench/overhead/gen-payload.py`. So a
> generator's filler string had been laundered into a "real captured value", and it widened a
> single-valued fact into a spurious range. The width itself never moved: 30 B was right, for the wrong
> reasons. Nothing was re-measured to fix this; the 29 B column was deleted, because it never described
> a production id.

Two consequences:

1. **`-long` has no gap at the production width.** It reaches 2039 B against generic's 2015 B, so on the
   fixture `markers.json` names as the only source of shipping-path retention evidence, the shipping
   path is **24 B ahead** of the generic instrument, not 270 B behind it. The 270 B is an artifact of
   the harness's id.
2. **The swing is the allocator's, not the profile's.** The Generic rung alone swings **1915–2045 B**
   on `-long` and **1866–2048 B** on `single-mid` across the same widths — 130 B and 182 B of spread
   from id length under a profile with no bridging at all. Within the Generic rung a single character
   of id moves `-long` by **130 B** (width 2 → 3: 2045 → 1915), which is the whole spread in one step.

### And at 11 of 40 widths the hook emits nothing at all

On `-long` under `Generic`, id widths **18, 20, 21, 22, 34–40** produce **no reply**, with
`decline_reason = reply_over_budget`. The stamp tax pushes the finished reply past 2048 B and the
refusal at `post.rs:391` discards the reply entirely — so the model receives the full **17,749 B**
payload instead of a 2 KB one. **The reserve covers the header but nothing reserves for the stamp.**

**What this instrument cannot see, stated because rec 3(i) rests on it.** From outside the process the
retry at `post.rs:342` is invisible. Its precondition is `reserve + body.len() > budget`, which a reply
over budget necessarily satisfies, so the retry certainly *fired* — but its outcome is not observable
here, and **two different failures land on the identical `REPLY_OVER_BUDGET` record**:

1. the retry returned byte-identical output and was rejected by `retry_body.len() < body.len()`; or
2. the retry genuinely came back smaller, was adopted, and was **still over budget**.

Only (2) is fixed by iterating the retry to a fixed point. Rec 3(i) is therefore motivated by an
**inferred** mechanism, not a measured one — the fix is cheap and safe either way, but a fix leg should
distinguish the two cases from inside `shape_within_budget` before claiming it closed this band. This is
§7's shape again: one end state, two mechanisms, an instrument that cannot tell which ran.

## 4. The finding that changes the ruling: bytes were never the blocker

Markers scored by substring against the reply, using `markers.json`'s own marker text. The rows hold
framing **constant** — identical header width, identical stamp tax, identical body budget — and vary
only the profile, so a KEPT/DROPPED difference between two rows of the same id width is attributable
to summary bridging and to nothing else.

| fixture | rung | reply | retained |
|---|---|---:|---|
| `cargo-test-workspace-long` (3 markers) | R0 generic `mfd shape` — **control** | 2015 B | **1/3** (`late` KEPT) |
| | hook, id 30 B, profile `Generic` | 2036 B | **1/3** (`late` KEPT) |
| | hook, id 30 B, profile `TestRunnerFailure` | **2039 B** | **0/3** |
| | hook, id 13 B, profile `Generic` | 2022 B | 0/3 |
| | hook, id 13 B, profile `TestRunnerFailure` | 1745 B | 0/3 |
| `cargo-test-workspace-single-mid` (1 marker) | R0 generic `mfd shape` — **control** | 2043 B | **1/1** |
| | hook, id 30 B, profile `Generic` | 2013 B | **1/1** |
| | hook, id 30 B, profile `TestRunnerFailure` | 1648 B | **0/1** |
| | hook, id 13 B, profile `Generic` | 1894 B | **1/1** |
| | hook, id 13 B, profile `TestRunnerFailure` | 1646 B | **0/1** |

Read the `-long` rows at id 30 B. `TestRunnerFailure` spends **more bytes than `Generic`** — 2039 vs
2036, 99.6% of the cap — and retains **fewer markers**: the `late` marker that survives under `Generic`
is dropped. `single-mid` shows the same inversion at **both** id widths, so it does not depend on a
lucky width.

**The differential appears in three of the four cells, not all four.** `-long` at id 13 B is 0/3 under
*both* profiles, so that cell shows no difference at all — at that width `Generic` has already lost the
`late` marker on its own. Stating this precisely matters, because "at both widths on both fixtures"
would be contradicted by a reader who simply read the table.

**`protect_failure_summary` accounts for half of the shipping path's 0/4, not all of it.** The flag
exists because "truncation must not cut through the failure-summary region"
(`crates/shape/src/opts.rs:87`), and it is the single mechanism dropping the markers it drops. But
turning it off recovers **2 of the 4** scored markers at the production width — `-long`'s `late` and
`single-mid`'s `mid`. The other two, `-long`'s `early` and `mid`, are dropped under `Generic` too: they
are lost to ordinary allocation, which is the same evaluated-and-unfunded finding gap-20 already
characterised, and no change to bridging will reach them. Turning it off — which is all the `Generic`
rung does — restores 1/1 on `single-mid` at both widths tested and 1/3 on `-long` at the production
width, through the shipping path, header and stamp and all.

The scorer is proven live rather than assumed: the generic control fires **KEPT** — and independently
reproduces gap-20's recorded generic result (`-long` `[late]`; `single-mid` 1/1) to the marker — and the
script separately asserts each marker's text is findable in the raw payload, which is the other way a
working scorer reads 0/N. Without both, 0/4 would be indistinguishable from a broken instrument (§7).

So the ruling in `docs/sessions/2026-08-05-gap20-truncate-allocation.md` — *"that ~300 B is precisely
the margin between meeting and missing the bar in production"* — **is not supported.** The margin was
spent, in one case overspent, and the bar was still missed. §12 criterion 3's shipping-path failure is
about **which lines summary bridging funds**, not about how many bytes it has to fund them with. That
converges on the conclusion gap-20 reached about its own remaining two drops
("evaluated-and-unfunded, not skipped") and on the follow-up it declined to attempt unscoped:
**value-aware rather than strict-last-first-greedy allocation.**

---

## 5. Recommendation — no product code changed in this leg

All five are for the orchestrator to rule on; none is implemented here, and **the first one is not a
`post.rs` change at all** — which is itself the leg's conclusion, since `post.rs` is where the gap was
believed to live.

1. **Open a leg on `SUMMARY_BRIDGE`, and treat it as the criterion 3 blocker.** This is the finding.
   `protect_failure_summary` costs **+3 / −248 / −277 / −365 B** across the four cells — including one
   where it costs nothing at all — and, held against an otherwise identical shipping run, it is what
   drops **2 of the 4** scored markers: `single-mid`'s `mid` at both widths and `-long`'s `late` at the
   production width, the latter while spending *more* bytes than the arm that keeps it. The remaining two
   (`-long`'s `early` and `mid`) go under `Generic` too and are **not** bridging's — they are the
   evaluated-and-unfunded allocation drops gap-20 characterised, so a bridging fix will not reach them
   and this leg must not be read as predicting 4/4. The flag's stated purpose is to protect
   exactly the region it is removing, so this is a **correctness question about `error_regions`'
   bridging, not a tuning question**: a bridge merges near-adjacent spans, a merged span becomes wider,
   and a wider span is what the affordability rules then refuse. Two things a fix leg must do that this
   one deliberately did not: confirm the mechanism *inside* `truncate.rs` (this leg establishes it from
   the outside, by differencing two profiles) and check whether the same inversion holds on payloads
   beyond these two. **Do not fix it by disabling the flag** — that trades a measured retention loss on
   two fixtures for an unmeasured one on the class the flag was written for.
2. **Fix the measuring instrument, and re-measure every shipping-path number.**
   `bench/injected-errors/harness.mjs` sends a 13 B `tool_use_id`; production sends 30 B; the metric
   moves by up to 403 B between them, non-monotonically. Every shipping-path figure in the record —
   the utilisation rows, the 0/4 ratio, the 284–407 B gap — was taken at a width production never uses.
   A one-constant change in a file this leg does not own, and until it lands no shipping-path byte
   figure means what it says. Note it does **not** change the retention verdict: this leg measured 0/4
   at both widths, so item 1 stands either way.
3. **Reserve for the stamp, or stop paying it per marker.** The stamp tax is 155–217 B at production
   widths — **7–11% of the model's entire 2 KB** — spent re-printing one 30 B id 5–7 times, and it is
   charged after the body budget is fixed, which is what produces the `reply_over_budget` declines in
   §3 where the model receives a 17,749 B payload instead of a 2 KB one. Two candidate fixes, not
   exclusive: (i) make the retry at `post.rs:342` iterate to a fixed point the way `frame` already
   does, so growth cannot end in total passthrough — this is the low-risk half and it is a real defect
   fix, not a tuning change; (ii) rule on whether every marker needs the full id given the header
   states it once. (ii) touches `stamp_markers`' forgery-detection contract, which is a security
   property, and **must not be changed for a byte count** without an explicit ruling.
4. **Correct `post.rs`'s doc comment.** `shape_within_budget`'s "reserve the header, re-check after
   redaction" account attributes post-shape growth to redaction. Measured: redaction contributes 0 B on
   every fixture at every width, and stamping contributes all of it. The mechanism is right and the
   reason given for it is wrong — and the comment explicitly invites a maintainer to consider moving
   redaction earlier, which would remove nothing and leave the growth exactly where it is.
5. **Restate §12 criterion 3's blocker.** The RESUME entry and the gap-20 session record both name the
   284–407 B gap. On this measurement it is not the blocker, it is not 284–407 B, and it is not a
   single-valued quantity. Whatever supersedes them should name summary bridging, and should stop
   quoting one number for something that is a function of id width.

## 6. Defects in this leg's own work

Recorded rather than quietly fixed, because every one is an instance of a failure mode
`docs/agent-workflow.md` already warns about. **Two were found by the leg; six more by the gate**, and
the split matters — the leg's self-checks caught the mechanical failures and missed every one of the
overstatements, which is a pattern worth knowing about this kind of work.

The gate's six are its conditions F1–F6. Four are grouped below by kind; the remaining two are the
smallest and are recorded here rather than given their own bullets: a citation to a section number the
target file does not have (`§14` for what is `docs/l2-payload-contract.md:14`; that file's numbered
sections stop at 7d), and a 370 B swing example that quoted the `TestRunnerFailure` column inside a
paragraph arguing about the `Generic` rung — the right figure there is Generic's own 130 B step.

Found by the leg:

- **The artifact was unregenerable, and only the fresh-clone rule found it.** `output.txt` recorded the
  absolute path of the `mfd` binary, which is different in every checkout — so the one artifact whose
  purpose is to be re-derivable could never match. It differed on that line **and on nothing else**: all
  203 other lines, every byte figure and the whole sweep, reproduced exactly. Had the proof been run in
  this tree, as §6's seventh gotcha describes, it would have passed and the defect would have shipped.
- **The load-bearing control could not fail.** The R1c control is what attributes the whole gap to
  summary bridging rather than to thresholds, and as first written it would have passed just as happily
  had `git log --stat` classified as `Generic` — a vacuous control and a real one produce the same
  green. Closed with a two-sided discriminator (§1). This is §7's question asked of an instrument rather
  than of a product, and the answer was yes.

Found by the gate:

- **A generator's placeholder was laundered into a "real captured value."** The production id width was
  badged "29–30 B" and sourced to the smoke run; the id is not in the smoke run, the smoke run's six ids
  are all 30 B, and the 29 B endpoint was `toolu_bench000000000000000000` from
  `bench/overhead/gen-payload.py`. A single verified fact had been widened into a spurious range by a
  synthetic string. Full account in the §3 warning box. **The width itself never moved** — 30 B was right
  for the wrong reasons, which is why nothing needed re-measuring, and which is exactly why it survived
  my own review: the number looked correct.
- **Two overstatements the tables directly contradicted.** "The differential appears on both fixtures at
  both id widths" is false in the `-long`@13 cell (0/3 both ways), and "`protect_failure_summary` is the
  cause of the 0/4" overstates a mechanism that accounts for 2 of 4. Both were printed **three lines
  above the table that refutes them**, and §4 already stated the correct version further down — so the
  document disagreed with itself and I did not notice.
- **A range that silently dropped its most interesting member.** The bridging cost was quoted as
  "248–365 B", excluding the `-long`@30 cell where it is **+3 B**. That cell is the one that separates
  "bridging is mispriced" from "bridging picks the wrong content" — the actual finding — and trimming it
  as an outlier weakened the very claim it supports. Now all four cells are quoted everywhere.
- **A printed number cited as a gate that enforced nothing.** The generic-control KEPT count was
  displayed, and its own comment plus §4 called it the thing that stops 0/4 being read as a dead scorer,
  but no `check()` consumed it. Now enforced, and **bite-checked two-sided**: replacing `shapeCli(raw)`
  with a literal that can never match made the run exit **1** with both fixtures naming the control,
  where it exits 0 unmutated. The mutation was proven to have landed before the run (anchor asserted to
  match exactly once, new literal grepped for afterwards) and the file was restored from a scratch copy,
  never with `git checkout`.

## 7. What this leg deliberately did not do

- **No product code touched.** `crates/mfd/**`, `crates/shape/**` and `bench/injected-errors/**` are
  read-only for this leg and are unmodified.
- **Did not re-run the retention harness.** §4 scores only the two exit-0 fixtures, with its own
  scorer, and does not supersede the harness's 0/4 ratio — it explains why raising the byte figure
  would not have moved it. The other three fixtures exit non-zero, so they fire `PostToolUseFailure`
  and structurally cannot produce a shipping-path reply at all.
- **Did not confirm the bridging mechanism inside `truncate.rs`.** §4 establishes the attribution from
  outside the crate, by differencing two profiles with everything else held constant. *Which* span
  merge starves *which* line is not traced here; that belongs to the fix leg, which needs it anyway.
- **Did not reproduce the recorded 1731/1636 B figures.** At the harness's own id width this leg
  measures **1745 / 1646 B**. `crates/shape`'s shaping code is byte-identical to the gate's state
  (`ade3acf..HEAD` touches `truncate.rs` only inside `mod tests`, insertions only), so the 14 B and
  10 B differences are in the *measurement*, not the code, and no id width in 1–40 reproduces both
  recorded numbers at once. The recorded pair's provenance is not established. Flagged as an open
  uncertainty rather than reconciled by picking a story.
- **Did not settle the LF-checkout numbers.** Everything here is a CRLF checkout. The fixtures have no
  `.gitattributes`, so an LF checkout will move every figure; gap-20 measured a 17 B shift on
  `single-mid`'s generic figure alone.
- **Noticed and left alone:** `markers.json`'s marker text embeds literal CRLF, so on an LF checkout a
  strict substring scorer fails on line endings and reads exactly like a dropped marker. This leg's
  scorer reports strict and EOL-normalised counts side by side; the harness's scorer does not, and
  `bench/injected-errors/**` is not this leg's file.
