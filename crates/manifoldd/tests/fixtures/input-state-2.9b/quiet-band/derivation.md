# The quiet band — how 7500 ms was derived

Task 2.9b round 2, decision **D5**, acceptance **A5**, ruling **R4** (*compute the band; do not pick
a big number*). 2.9b is forbidden from inheriting either of 2.9a's two numbers — `observe_ms = 6000`
and `QUIET_MS = 1000` — because that leg's own §7a retracted the margin argument behind both.

**Nothing in this file is prose standing in for a measurement.** The data is
`measurement.json` beside it; the script that produced it is
`crates/manifoldd/tests/quiet_band_derivation_2_9b.rs::derive_the_quiet_band`; and
`the_committed_band_is_what_the_committed_measurement_implies` — a **non-ignored** test — re-applies
the rule to the committed data on every run and fails if `input_state::QUIET_BAND` has drifted from
it. Neither the number nor its derivation can be edited alone.

Regenerate with:

```
cargo test -p manifoldd --test quiet_band_derivation_2_9b -- --ignored derive --nocapture
```

## The rule, and it was declared before the data existed

```
band = max( ceil_to_500ms( max over all runs of max_intra_gap_ms  ×  3 ),
            10 × HEARTBEAT_MAX_AGE )
```

- **`max_intra_gap_ms`** — the longest silence between two consecutive output events **that was
  followed by more output**. This is the quantity that decides whether a band is safe: it is the
  longest silence that is *not* quiescence.
- **× 3** — the margin. It was written into the harness before any arm ran and it is left where it
  was written. Re-picking a margin after seeing the number it produces is the "double it until the
  flakiness stops" move that 2.9a §7a exists to record.
- **`ceil_to_500ms`** — so the committed constant is a number a human can reason about against
  `HEARTBEAT_POLL`.
- **the floor** — `10 × HEARTBEAT_MAX_AGE = 3000 ms`. `HEARTBEAT_MAX_AGE`'s doc block claims the band
  is an order of magnitude above it, because a verdict is read off an interval and a dead observer
  must be reported far inside that interval. **The floor did not bind here** (7500 > 3000), so the
  band on this machine is derived from the distribution and not from the floor. That is worth stating
  because if it ever *does* bind, the band has stopped being a measurement.

### Which quantity, and why not 2.9a's

2.9a reported **settle time** — spawn to last startup byte. It is the wrong thing to size a band
from: it bounds the answer only trivially, and it grows without limit on a slow box (that leg
measured one arm going 568 → 2050 → 4109 ms *within a single committed pass*, monotonically
worsening). `settle_ms` is recorded in `measurement.json` anyway, for comparability with §7a, and
**the rule does not read it**.

## The measurement

| | |
|---|---|
| Measured | unix `1786087945`, `Microsoft Windows [Version 10.0.26200.8875]` |
| ConPTY host | `os-kernel32`, `C:\WINDOWS\System32\KERNEL32.DLL` (pinned per spawner) |
| Viewport | 30x120 |
| Arms | 4, one deliberately loaded (D5 requires it) |
| Runs per arm | 3 |
| Load | 28 busy threads (`available_parallelism × 2`) |
| Instrument | this file's **own** `Terminal::subscribe()` stream and its own timestamps — deliberately **not** `InputState`, so the module under test is not the instrument that sizes its own constant |

`max_intra_gap_ms` / `settle_ms` per run, in milliseconds:

| arm | loaded | run 1 | run 2 | run 3 | what the arm is for |
|---|---|---|---|---|---|
| `cmd` | no | 43 / 133 | 23 / 66 | 27 / 79 | the default Windows shell; shortest startup burst in the set |
| `powershell` | no | 171 / 340 | 217 / 407 | 236 / 459 | profile loading, where 2.9a measured its 4109 ms outlier |
| `powershell-noprofile` | no | 187 / 348 | 168 / 334 | 165 / 323 | separates host startup from profile startup |
| **`powershell-loaded`** | **yes** | **1924 / 4012** | **1890 / 4233** | **2489 / 5154** | the same startup with every core contended |

**Worst `max_intra_gap_ms` over all 12 runs: 2489 ms** → `ceil_to_500(2489 × 3)` = **7500 ms**.
Achieved margin against the worst sample: **3.01x**.

### The finding, which is the load arm and not the constant

The same PowerShell startup shows a longest intra-startup silence of **165–236 ms unloaded** and
**1890–2489 ms loaded** — an order of magnitude, on one machine, from contention alone. A band sized
on the unloaded arms would have been **wrong by 10x** on a busy box, which is the state a developer's
machine is usually in. This is why D5 required a deliberately loaded arm, and it is the single
result that justifies the requirement.

## What this does NOT establish

- **One machine, one OS build, four arms, three runs each.** The right tail of startup latency is
  unbounded — 2.9a §7a's finding, which nothing here contradicts.
- **No constant can be right, and this one is not offered as one.** A program can pause for a
  minute; `git clone` between phases, a compiler between crates, a test suite between binaries. Any
  band is exceeded by some real program.
- So **what makes the band safe is not its size.** It is the two rules around it, and decision D5's
  amendment says so explicitly:
  - **rec 11.3(b)** — never treat "not quiet" as evidence of `Running` (graded *argued*, the 2.9a
    gate's strongest argued item). Pinned by `not_quiet_is_never_evidence_of_running`.
  - **rec 11.3(c)** — a session is `Unknown` until it has been quiet once (graded *measured once, in
    an uncommitted pass*). Pinned by `a_session_that_has_never_been_quiet_is_unknown`.

  With both enforced, an under-sized band costs an `Unknown`, not a false wake. Neither grade is
  upgraded by this file.

## The cost, stated because it is real

At 7500 ms a genuine wedge cannot be reported for seven and a half seconds. That is the price of a
3x margin on a loaded worst case, and it is paid entirely on the notification-latency side. **If that
is too slow, the thing to re-argue is the rule — the margin, or the quantity — not the constant.**
Editing the constant alone fails the committed check, which is the point.

## The `OUTPUT_CEILING` caveat

A run stops watching after 12 s of silence. A shell that paused *longer* than that and then spoke
again would have the pause recorded as the end of output rather than as a gap, so
`max_intra_gap_ms` **undercounts** in that case — the direction that makes the band too small. The
ceiling is set well above every settle time 2.9a §7a recorded (worst 4109 ms) and above every
`settle_ms` here (worst 5154 ms), so the undercount cannot happen quietly at the scale the evidence
base knows about. If a future run's `settle_ms` approaches 12 000, the ceiling is what to raise.
