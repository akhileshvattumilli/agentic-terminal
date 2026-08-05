# `cmd-short-session.cast` — replay in the real asciinema player

The 2.11 brief makes schema validation the hard gate and player replay best-effort, to be
skipped-with-a-reason if it needs installs or accounts. **It was not skipped.** It needs neither
an account nor the asciinema CLI: `asciinema-player` 3.17.0 is an ordinary npm package whose
parser dispatches on the header version and has a real `parseAsciicastV3`, so the committed
sample can be put in front of the code that actually plays it.

Reproduce (needs node and one registry fetch; kept out of `cargo test`, which stays hermetic):

```
npm install asciinema-player@3.17.0
node replay-check.mjs ./cmd-short-session.cast ./node_modules/asciinema-player
```

## Result, 2026-08-05 — node v24.16.0, asciinema-player 3.17.0, chunk `core-BSn7GtYU.js`

```
reconstructed: 80x24, 13 events, {"o":9,"m":3,"r":1}
PASS  player read the 80x24 geometry from our header
PASS  player decoded exactly the 13 events this cast holds (13, {"m":3,"o":9,"r":1})
PASS  the absolute timeline the player rebuilt from our intervals is monotonic
PASS  player saw exactly the one resize, payload 100x30 (COLS first)
PASS  player recovered all three marker labels, in order — the seam 2.7 will feed
PASS  player's end time 2802 ms == the intervals we wrote (2802 ms)
PASS  negative control "header claiming v2" -> misparsed (cols=undefined)
PASS  negative control "header claiming v9" -> threw: asciicast v9 format not supported
PASS  negative control "first line is a comment" -> threw: ... is not valid JSON
PASS  negative control "truncated header" -> threw: asciicast vundefined format not supported

REPLAY OK
```

## Why the negative controls are in there

"The player accepted our file" is a conclusion from an absence — a parser that accepts anything
and a correct cast produce the same silence. The four controls establish that this particular
oracle refuses casts on the version field, on the first-line rule, and on a missing header, so
its acceptance of ours carries information.

The event count is asserted exactly, not as a floor. It was `>= 10` in the first version of this
harness, which would have passed with three `o` events silently dropped — the same absence-shape
the Rust suite's `m >= 1` had, reproduced in the second oracle. Floors are how this keeps coming
back: a bound that the thing under test can fall a long way without crossing.

## What the replay adds over the Rust validator

The validator is ours; it can only be as right as our reading of the spec. The player is an
independent implementation, and the check that matters most is the last positive one: it rebuilt
absolute times by summing our intervals and landed on 2802 ms, exactly the total this recorder
wrote. That is a second party agreeing that our first array element means *interval since the
previous event* — the single thing about v3 that is easiest to get backwards, and the thing a
self-written validator cannot independently confirm.

## Not covered

This drives the player's parser, not its renderer. Nobody has watched the cast paint a terminal
in a browser; the ConPTY control sequences in it are exercised by the 2.5 grid tests instead.
Dragging the file into <https://asciinema.org/> remains a human eyeball check, and the file is
committed so that it can be.
