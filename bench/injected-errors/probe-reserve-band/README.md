# probe-reserve-band

An **instrument fixture**. It carries no markers and contributes nothing to either retention
ratio. Its only job is to sit on the shipping half's TRUNCATION-liveness ERROR - the branch in
`harness.mjs` that reads `decline_reason` and reports a dead `fit_to_budget`, which leg D added
as its headline instrument and which, until this fixture, no fixture exercised.

The leg D reviewer measured that directly: against the pristine six-fixture corpus with a dead
`fit_to_budget`, **zero** liveness ERRORs fired on either half. Every eligible fixture emits
`reply_over_budget` and lands in the adjudication / zero-scored nets instead, so the branch that
names the reason mismatch never ran.

## The band

| bound | value | what enforces it |
| --- | --- | --- |
| ceiling | 2,048 B | the Generic half ERRORs on an eligible, unchanged payload OVER `GENERIC_MAX_SHAPED_BYTES` |
| floor | 1,923 B | the shipping half's body budget: 2,048 B minus the 125 B pointer header |
| this capture | **1,985 B** | 62 B above the floor, 63 B below the ceiling |

The 125 B is measured, not guessed: `[manifold:toolu_harness] shaped 2,048->2,048 B - full output
recoverable - recover: manifold_fetch_full(id="toolu_harness")` plus its newline, with
`thousands()` at its widest for this budget. `toolu_harness` is the `tool_use_id` the harness
sends, so the reserve is fixed for this corpus.

Out of band in either direction the instrument goes silent rather than loud: above the ceiling the
Generic half claims it first, at or below the floor a dead binary says `unchanged_WITHIN_budget`
and the ERROR condition is simply false.

## Why it defeats every compression stage

The fixture is 250 unique 5- and 6-character lowercase tokens.

- **dedup** collapses runs of >= 3 *consecutive identical* lines. No two lines here are equal at all.
- **monotonic** collapses a run of lines sharing one numeric field with a constant step. No line
  contains a digit, so `Templated` is `None` for every line and no run is ever scanned. This is
  resistance *by construction*, which matters: the Leg C failure being guarded against was a
  sequential-**name** generator that monotonic collapsed anyway, making a band look 10x too wide.
- **ansi::strip** and **progress::collapse** have nothing to act on: no escapes, no bare CR.

So `truncate` is the only stage that can change a byte of this payload, which is what makes it an
instrument for `truncate`'s liveness rather than for the pipeline's in general.

## Measured behaviour

| binary | Generic half | shipping half |
| --- | --- | --- |
| healthy | byte-identical at 1,985 B, inside the 2,048 B budget -> **nothing-to-cut** | shapes 1,985 -> 1,500 B -> **scored** (zero markers) |
| dead `fit_to_budget` | byte-identical, still inside the budget -> **nothing-to-cut** | no stage changed a byte, 1,985 B > the 1,923 B body budget -> `decline_reason=unchanged_over_budget` -> **liveness ERROR** |

## Two limits, stated rather than left to be discovered

**No markers, deliberately.** A healthy binary shapes every in-band payload down to roughly
1,520-1,732 B including the header - probed at error-signal densities of 0, 25, 50, 75 and 100 % -
which is always smaller than a >1,923 B input. Neither of `shape_within_budget`'s end refusals can
fire, so the hook always emits and an in-band fixture is always SCORED. Any marker it carried would
move `shipping-path retention: 0/4 scored`, which this leg must leave untouched.

**Windows-only band.** `harness.mjs` invokes `target/release/mfd.exe` and the tree is CRLF
(`core.autocrlf=true`, no `.gitattributes`), so an LF checkout makes this capture 1,735 B and drops
it below the floor. No fixture here can be EOL-invariant: in-band eligibility needs more than 120
lines, and more than 120 lines means the CRLF/LF delta exceeds the 125 B band width by
construction.
