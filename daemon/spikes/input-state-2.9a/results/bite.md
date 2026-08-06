ok    control                                want=SCORED        got=SCORED
ok    WRONG-ANCHOR-CONTROL (proves the abort fires) want=MUTATION-ABORTED got=MUTATION-ABORTED
ok    dropped-bytes                          want=VOID          got=VOID
ok    lagged-grid                            want=VOID          got=VOID
ok    subscriber-missed-prefix               want=VOID          got=VOID
ok    WEDGE-NEVER-UNWEDGED                   want=VOID          got=VOID
ok    NEGATIVE-FIXTURE-UNWEDGED              want=VOID          got=VOID
ok    NEGATIVE-FIXTURE-NOT-SILENT            want=VOID          got=VOID
ok    NEGATIVE-FIXTURE-DIED                  want=VOID          got=VOID
ok    OSC133-POSITIVE-CONTROL-BLINDED        want=VOID          got=VOID
ok    VERDICT-UNSTABLE-ACROSS-RUNS           want=VOID          got=VOID
ok    SIGNATURE-JITTER-IS-NOT-A-GATE         want=SCORED        got=SCORED
ok    teardown-unbounded                     want=VOID          got=VOID
ok    DETECTOR: negative fixture given wedge text want=CONTRADICTED  got=CONTRADICTED
ok    DETECTOR: a second running arm made prompt-shaped want=CONTRADICTED  got=CONTRADICTED
ok    DETECTOR: OSC133 phase flipped to executing want=CONTRADICTED  got=CONTRADICTED

| row | want | got | **gates actually tripped** | why |
|---|---|---|---|---|
| `control` | SCORED | SCORED | _(none — declared)_ | the unmutated copy must score, or every VOID below is just a broken harness |
| `WRONG-ANCHOR-CONTROL (proves the abort fires)` | MUTATION-ABORTED | MUTATION-ABORTED | _(none — declared)_ | an anchor that matches nothing must abort the row, not silently produce the control's verdict. This is the proof that every other row's mutation actually landed. |
| `dropped-bytes` | VOID | VOID | password :: dropped_bytes==0 | a capture whose tap overflowed is a prefix of the truth; every number off it is void |
| `lagged-grid` | VOID | VOID | confirm :: grid_health_missed==0 | a grid that lost events models a screen that never existed (GridHealth::Lagged) |
| `subscriber-missed-prefix` | VOID | VOID | pager-more :: subscriber_missed_prefix==0 | bytes published before subscribe() are absent from the grid's view of the early rows |
| `WEDGE-NEVER-UNWEDGED` | VOID | VOID | password :: UNWEDGED post_bytes>0 | THE headline control — a quiet arm that did not proceed on input was never proven to be a wedge |
| `NEGATIVE-FIXTURE-UNWEDGED` | VOID | VOID | busyquiet :: NEGATIVE: input changed nothing (post_bytes==0) | the mirror control — a busy fixture that DID proceed on input is not a negative fixture |
| `NEGATIVE-FIXTURE-NOT-SILENT` | VOID | VOID | busyquiet :: NEGATIVE: silent through the window | the negative fixture only means anything if it emitted nothing across the window |
| `NEGATIVE-FIXTURE-DIED` | VOID | VOID | busyquiet :: NEGATIVE: still running at the end | a negative fixture that exited was not busy; it was gone |
| `OSC133-POSITIVE-CONTROL-BLINDED` | VOID | VOID | osc133-bare :: OSC133 positive control found all anchors | if the scanner cannot find anchors in the one capture that definitely contains them, then every '(none)' elsewhere is an unproven instrument, not a measurement (§7) |
| `VERDICT-UNSTABLE-ACROSS-RUNS` | VOID | VOID | password :: verdicts_stable_across_runs | the re-derived stability gate. A cursor shift alone is NOT enough to trip it and must not be — that was the old gate, and it fired on ConPTY prologue races that changed no answer. This row moves run 2 of `password` off its prompt entirely (quiet, unparked, no wedge text), so the arm answers `awaiting-input` in runs 1 and 3 and something else in run 2. A finding whose own detectors disagree run to run is one sample dressed up as a measurement. |
| `SIGNATURE-JITTER-IS-NOT-A-GATE` | SCORED | SCORED | _(none — declared)_ | the counterpart, and the row that keeps the demotion honest. A pure cursor-column shift on one run moves the raw signature and moves NO detector verdict — exactly the ConPTY prologue race that made three independent passes disagree about which arms were 'unstable'. It must now be REPORTED and not gated. If this row ever goes VOID the gate has silently crept back to measuring the machine; if the `VERDICT-UNSTABLE` row above ever goes SCORED the gate has stopped measuring anything. |
| `teardown-unbounded` | VOID | VOID | cmd-pause :: release_not_timed_out | a session that did not tear down through the bounded path may have left a console host |
| `DETECTOR: negative fixture given wedge text` | CONTRADICTED | CONTRADICTED | _(none — declared)_ | the finding's central claim is that ONLY the text excludes the negative fixture. Give `busyquiet` a y/N prompt — changing nothing structural — and the layered detectors must cry wait on a running program, which is exactly the failure the finding says structure alone cannot avoid. |
| `DETECTOR: a second running arm made prompt-shaped` | CONTRADICTED | CONTRADICTED | _(none — declared)_ | the same guard, on a different arm, so it is not keyed to `busyquiet` by accident. Give `running-noisy` a quiet, parked, password-shaped observation point and the false-wait count must rise. Two arms proving the guard separately is §6's rule about guards that mask each other. |
| `DETECTOR: OSC133 phase flipped to executing` | CONTRADICTED | CONTRADICTED | _(none — declared)_ | the finding claims the layered detectors are never WRONG, only `unknown`. Insert a `133;C` after the `133;B` on `osc133-bare` and the OSC133-primary branch must report `running` for an arm whose truth is `at-prompt` — proving the anchor really is what drives that branch, and not the structure underneath it. |

BITE: 16/16 rows behaved as declared.
