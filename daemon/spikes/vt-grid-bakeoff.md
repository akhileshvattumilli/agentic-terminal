# VT grid crate bake-off — task 2.5 Phase A

**Decision: `alacritty_terminal` 0.26.0, from crates.io, with `default-features = false`.**

Measured 2026-08-04 on the machine below. Every number here was produced by
`daemon/spikes/vt-grid-bakeoff`, a standalone crate that depends on *both* candidates at once so
the losing one never reaches the product's `Cargo.lock`. Reproduce with:

```
cd daemon/spikes/vt-grid-bakeoff
cargo run --bin make-fixtures      # authors the three hand-written fixtures
cargo run --bin capture-reflow     # Windows only: re-captures the reflow fixture off a real PTY
cargo run --bin bakeoff            # streams all four through all three configurations
cargo run --bin probe-cup-clamp    # characterises the one correctness difference
cargo run --bin probe-damage       # damage-tracking shape
```

## Environment

| | |
|---|---|
| OS | Windows 11 Pro, `Microsoft Windows [Version 10.0.26200.8875]` |
| Toolchain | cargo 1.97.1 / rustc 1.97.1, `x86_64-pc-windows-msvc` |
| ConPTY host | `os-kernel32`, `C:\WINDOWS\System32\KERNEL32.DLL`, pinned via `ConPtyHost::System` |
| `PSEUDOCONSOLE_INHERIT_CURSOR` | **off** — the daemon's regime (2.4's amendment), not spike 2.2's |
| DSR responder | on (`PtyOptions::answer_dsr`) |

Spike 2.2 §2 requires a fixture to name its host; 2.4's amendment requires it to name its flags.
Both are recorded inside every fixture file as well as here.

## Candidates

| | `alacritty_terminal` | `wezterm-term` |
|---|---|---|
| Source | crates.io, `0.26.0` | git only — **not published**; `cargo add wezterm-term` reports "could not be found in registry index" |
| Pin | semver `0.26` | rev `d1b7c0c90abcd2076e5a6ff59d357fbf9b72dd51` |

`vt100` / `shpool_vt100` were never candidates (roadmap mandate).

Both wezterm configurations were run, because `enable_conpty_quirks()` is not cosmetic: it is what
`Screen::resize` reads as `resize_preserves_scrollback` and what `Performer` reads when deciding
whether a line that exactly fills the width counts as wrapped. It made **no difference on any
fixture**, which is itself worth recording — the quirk mode is not the thing that makes a grid
correct against ConPTY.

## The four fixtures

They live in `crates/manifoldd/tests/fixtures/vt/` because the product's grid tests are their
primary consumer; this spike is the second reader. Each carries its provenance, its events, its
expected screen and **the derivation of that screen in prose**.

| Fixture | Kind | Size | What it pins down |
|---|---|---|---|
| `plain-output` | authored | 6x20 | CRLF lines, one line wider than the terminal, one viewport scroll |
| `reflow-conpty` | **captured off a live PTY** | 24x80 -> 24x40 | Spike 2.2 §5's acid test on the frozen 2.4 event stream |
| `resize-epoch` | authored | 6x20 -> 6x12 | The resize is applied **at the marker**, not after it |
| `sgr-cursor-soup` | authored | 8x24 | SGR incl. 256-colour and truecolour, absolute CUP, `ESC[K`, autowrap, **a CSI split across two output events** |

Nothing assumes mode 2048 or mode 2026: spike 2.2 §6 measured both unrecognised by ConPTY in both
directions, and no fixture here depends on either.

### The hand-derived screens

The roadmap asks for "fixture stream -> correct final screen (hand-verified)". All four
expectations are derived by reading escape sequences, not by capturing an implementation's output.
A capture-then-assert test proves determinism and nothing else, so the derivations are committed as
data (`expected.derivation_notes` in each fixture) and the code that emits them
(`src/bin/make-fixtures.rs`, and `hand_derived_screen()` in `src/bin/capture-reflow.rs`) consults
no terminal emulator.

`reflow-conpty` is hand-derived **even though its bytes are captured**, and the reason is a
property of the repaint itself: conhost homes the cursor and rewrites *every* visible row
(`ESC[H`, then each row followed by `ESC[K`), so the entire 24x40 viewport follows from the
post-marker bytes alone. Nothing from before the resize survives on screen — not the Windows
banner, not the scroll position. The capture was taken with the child's cwd forced to `C:\` for
exactly this reason: `cmd`'s prompt is its cwd, the prompt is on the final screen, and a fixture
whose expected screen contains this machine's checkout path is one nobody else can check.

The derived screen is 11 payload lines wrapped two rows each (rows 0..21), a blank row 22, and
`C:\>` on row 23, cursor `(23, 4)`. It agrees cell-for-cell with the arm-A screen published in
`conpty.md` §5, which was produced independently by a different capture through a different crate
under a different flag regime.

One corroboration worth keeping: the *first* capture (taken before the cwd was pinned, with a long
prompt) ended with conhost emitting an explicit `ESC[24;37H`. Column 37 is where this same
derivation independently predicts the cursor lands after a 76-character prompt wraps in a
40-column terminal. ConPTY and the derivation agree, and neither was consulted to produce the
other.

## Result 1 — correctness (disqualifying criterion)

```
alacritty_terminal 0.26.0                 plain=PASS  reflow=PASS  resize-epoch=PASS  sgr=PASS  => ALL PASS
wezterm-term d1b7c0c9 (conpty quirks off) plain=PASS  reflow=PASS  resize-epoch=FAIL  sgr=PASS  => DISQUALIFIED
wezterm-term d1b7c0c9 (conpty quirks ON)  plain=PASS  reflow=PASS  resize-epoch=FAIL  sgr=PASS  => DISQUALIFIED
```

**Both crates pass the acid test.** The reflow fixture — the one the whole VT-grid design rests on —
is landed correctly by both, with all 11 markers present exactly once. Anyone reading this record
for a one-line summary should not take away "wezterm can't handle ConPTY reflow"; it can.

The single failure is `resize-epoch`, row 2:

```
want |           x|      (11 spaces + x = 12 cells, in a 12-column grid)
got  |            x|     (12 spaces + x = 13 cells, in a 12-column grid)
```

### What causes it, established before calling it a defect

`probe-cup-clamp` separates the candidate explanations:

| Probe | alacritty | wezterm (both regimes) |
|---|---|---|
| A. `ESC[3;15H` then `xy`, born 6x12, **no resize** | row len 12 | row len **13** |
| B. same, **after** a resize 6x20 -> 6x12 | row len 12 | row len **13** |
| C. plain autowrap, 13 chars from column 0 | correct | correct |
| D. `ESC[3;12H` (exactly the last column) then `xy` | correct | correct |

A and B are identical, so **this is not a resize bug** — it is absolute cursor addressing. C and D
are clean, so it is not the wrap rule and not last-column handling. It is specifically: a CUP
column argument that *exceeds* the width.

It is also not an accident. `wezterm-term`'s `set_cursor_pos`, at
`term/src/terminalstate/mod.rs:1000-1017`, clamps an absolute column to `physical_cols + 1 - 1`,
i.e. to index `physical_cols` — one past the last column — with the comment:

> `// We allow 1 extra for the cursor x position / to account for some resize/rewrap scenarios /
> // where we don't want to forget that the cursor belongs to a wrapped line`

(`Position::Relative` in the same function clamps to `physical_cols - 1`, correctly.)
`alacritty_terminal`'s `goto`, at `src/term/mod.rs:1169`, clamps to `self.last_column()`.

The clamp itself is a defensible trade inside a GUI terminal that owns its own rewrap. The
*consequence* is not one the daemon can wall off: `set_cursor_position_absolute` clears
`wrap_next`, so the following printable character is written **at** index `physical_cols`, and the
grid now holds a physical row wider than the terminal. Every read pattern 2.7 and 2.9 are being
built on — per-row damage, a per-row delta protocol, a client that allocated `cols` cells — assumes
a row is at most `cols` wide. And a CUP past the right edge is not exotic: addressing the last
column with a deliberately large parameter is a common defensive idiom in prompts and full-screen
applications.

Judged as the brief instructs — correctness first, and disqualifying.

## Result 2 — dependency weight and build impact

| | alacritty_terminal | wezterm-term |
|---|---|---|
| Packages locked (`cargo tree -e normal`, unique) | **42** (35 with `default-features = false`) | **330** |
| **Marginal cost to THIS workspace** | **+34** (98 → 132) | not measured; not adopted |
| Crates compiled, cold | 43 | **203** |
| Cold `cargo build` | **12 s** | 46 s |
| Source on disk | 47 MB registry src (212 files, 11,877 lines of Rust) | 312 MB git db + 765 MB checkout = **~1.08 GB**, 6,945 files |
| Git submodules fetched by `cargo` | none | **cairo, fontconfig, freetype, harfbuzz** |
| Notable transitive deps | `vte`, `unicode-width`, `regex-automata`, `base64` | `image` 0.25, `terminfo`, `url`, `csscolorparser`, `wezterm-bidi`, `termwiz` |

**Tree size and marginal cost are different numbers and both rows are needed.** 42 is the size of
`alacritty_terminal`'s dependency tree — the right figure for comparing the two candidates against
each other, because it is what each crate brings. **+34 is what this repo actually pays**: the
workspace went from 98 to 132 packages, nothing was removed, and the eight-package gap is
dependencies alacritty shares with what was already here. The review round is what separated these;
the first version of this record gave only the tree size, which is true of the crate and not of the
repo. Neither number is measured for wezterm at the workspace level, because it was not adopted,
and quoting 330 as a marginal cost would be the same error in the other direction.

The submodule line is the one that decides this axis. Because the dependency can only be a git
dependency, `cargo` clones the whole wezterm repository *including its submodules* — and those are
the C sources for a font stack. A headless session daemon that never draws a glyph would make every
clean checkout and every CI job fetch cairo, fontconfig, freetype and harfbuzz. `image`, `terminfo`
and `url` come along in the compiled graph for the same structural reason: `wezterm-term` is a
component factored out of an application, not a library published for embedding.

**This contradicts the brief, which called `wezterm-term` + `termwiz` "the lean pick".** It is the
heavy pick by roughly 8x in package count and 20x on disk. The second half of that premise —
"`Surface`/`Change` deltas double as damage tracking and a future client delta protocol" — is also
not what the measurement shows: `Surface` and `Change` live in `termwiz`, a *different* crate;
`wezterm-term`'s own damage model is a per-line sequence number, not a `Change` stream; and wiring
`Surface` in would be an additional integration on top, not something `wezterm-term` hands over.
Recorded as a correction, not absorbed.

`alacritty_terminal` is not free of warts. It compiles `pub mod tty` — its own PTY spawning
implementation, and the reason `polling`, `piper`, `miow` and `parking_lot` are in the graph —
unconditionally, with no feature to turn it off. The crate's only feature is `serde`. So the
daemon links a second, unused PTY implementation next to the one 2.4 hand-built. Accepted, and
recorded so nobody later mistakes it for a sanctioned second spawn path: **nothing in `manifoldd`
may use `alacritty_terminal::tty`.** `default-features = false` at least drops `serde` and seven
packages.

## Result 3 — damage-tracking fit (wezterm is better here)

`probe-damage`, 6x20, reading "which viewport rows changed since I last looked":

| Step | alacritty | wezterm |
|---|---|---|
| after clear + home | `[0,1,2,3,4,5]` | `[0,1,2,3,4,5]` |
| **idle read, no output since** | `[0]` | `[]` |
| write row 2 only | `[0,2]` | `[2]` |
| write rows 4 and 5 | `[2,4,5]` | `[4,5]` |
| idle read again | `[5]` | `[]` |
| after a resize | `[0,1,2,3,4,5]` | `[0,1,2,3,4,5]` |

**wezterm's is the cleaner model and this is a genuine point against the decision.** Its per-line
seqno gives an exactly-precise answer and an empty answer when nothing happened.
`alacritty_terminal` always reports the cursor's row, plus the previous cursor row when the cursor
moved — documented behaviour in `Term::damage`, not a bug — so "damage is empty" is never a usable
idle signal and a naive delta protocol would resend one row per poll.

Weighed and not decisive: the overshoot is bounded at one or two rows per read, it is deterministic,
and it is trivially filterable by a consumer that knows the cursor position — which this grid does,
because it exposes it. It costs 2.7 a row of redundant delta per poll; it costs nothing in
correctness. That is not worth 288 extra packages and a font stack.

wezterm's damage API also carries an API-fit cost that partly cancels the advantage:
`wezterm-term` does not re-export `SequenceNo`, the type its own damage API takes
(`use wezterm_surface::SequenceNo;` is a private import), so naming it means adding
`wezterm-surface` as a *second* pinned git dependency. And `Screen::visible_lines()` /
`Screen::all_lines()` — the obvious way to read the screen — are `#[cfg(test)]` and invisible to a
dependent crate; the public route is `phys_range()` + `lines_in_phys_range()`.

## Result 4 — API fit for the epoch/resize model

Even. Both take a plain new size and reflow in one call, which is all `PtyEvent::Resized` needs.
Two minor edges to alacritty: `Term::resize` takes a `Dimensions` implementation, so scrollback
depth travels in the same call, whereas `wezterm_term::TerminalSize` carries `pixel_width`,
`pixel_height` and `dpi` fields that a headless grid must fill with zeros; and `Term::new` takes an
`EventListener` for which the crate ships `VoidListener`, whereas `Terminal::new` requires a
`Box<dyn Write + Send>` to send answerback bytes to the child — which the daemon must *not* let it
have, since `Terminal::write` with a `WriteOrigin` is the only sanctioned write path. Passing
`io::sink()` is correct rather than lazy, but it means wezterm's answerback replies are silently
discarded and any future need for them is a re-plumbing job.

## Result 5 — maintenance posture

`alacritty_terminal` is published on crates.io under semver, so the dependency has a version range,
a yank channel, and coverage from registry-based auditing (`cargo-audit`, `cargo-deny` advisory
matching all key off the registry). `wezterm-term` is unpublished, so the dependency can only ever
be a bare git rev: no semver, no yank, no advisory matching, and an upgrade is "read the log and
hope" rather than a version bump. For a component that will sit on the daemon's hot path for the
rest of the project, that difference compounds.

## Decision

`alacritty_terminal` 0.26.0, `default-features = false`.

Ordered by the brief's own criteria: correctness is disqualifying and wezterm fails a fixture for a
documented, deliberate reason that the daemon cannot wall off (1); dependency weight is not close,
and the direction is the opposite of the brief's expectation (2); wezterm wins damage-tracking fit
and it is not enough (3); API fit is even (4); maintenance posture favours the published crate (5).

Neither candidate failed the acid test, so this is not an escalation.

### What is being accepted, stated plainly

- Damage reads include the cursor row and the previous cursor row. 2.7 must filter, not assume.
- `alacritty_terminal::tty` is compiled into the daemon and must never be used. 2.4 owns spawning.
- Reflow policy on resize is now alacritty's policy. The fixtures pin the behaviour the daemon
  depends on; anything outside them is the crate's choice, not a guarantee this record makes.

### Not measured, and therefore not claimed

Memory per session at realistic scrollback depths. The roadmap's ban on `vt100` cites shpool's
structural memory usage, so the axis is live — but this bake-off did not measure it for either
candidate, and no claim about it is made in either direction. If a scrollback budget becomes a
requirement, it needs its own measurement, not an inference from this document.
