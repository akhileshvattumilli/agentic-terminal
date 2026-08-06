## 1. Liveness gates (per arm, run 1)

The GATE is the rightmost column — the seven detector verdicts, identical across all three
runs. Signature stability and byte identity are reported as OBSERVATIONS: they are
properties of ConPTY's prologue race and the machine's load, not of the state under test,
and this leg's first pass wrongly reported them as gates that held (§7).

| arm | truth | liveness gates | signature stable (obs.) | pre-obs bytes identical (obs.) | whole capture byte-identical (obs.) | **7 detector verdicts stable (GATE)** |
|---|---|---|---|---|---|---|
| `password` | awaiting-input | 8/8 pass | yes | yes | yes | **yes** |
| `confirm` | awaiting-input | 8/8 pass | yes | yes | yes | **yes** |
| `pager-more` | awaiting-input | 8/8 pass | yes | yes | no (at byte 1167, observation point at 1166) | **yes** |
| `ps-readhost` | awaiting-input | 8/8 pass | yes | yes | yes | **yes** |
| `ps-securestring` | awaiting-input | 8/8 pass | yes | yes | no (at byte 120, observation point at 113) | **yes** |
| `cmd-pause` | awaiting-input | 8/8 pass | yes | yes | yes | **yes** |
| `busyquiet` | running | 9/9 pass | yes | no | no (at byte 55, observation point at 197) | **yes** |
| `running-noisy` | running | 6/6 pass | yes | no | no (at byte 53, observation point at 464) | **yes** |
| `cmd-idle` | at-prompt | 8/8 pass | yes | yes | no (at byte 266, observation point at 260) | **yes** |
| `ps-idle` | at-prompt | 8/8 pass | yes | yes | no (at byte 288, observation point at 279) | **yes** |
| `osc133-control` | at-prompt | 8/8 pass | yes | yes | no (at byte 126, observation point at 117) | **yes** |
| `ps-osc133-write` | at-prompt | 8/8 pass | yes | yes | yes | **yes** |
| `osc133-bare` | at-prompt | 9/9 pass | yes | yes | yes | **yes** |
| `exited` | exited | 6/6 pass | yes | yes | yes | **yes** |

## 1a. Unwedge magnitude across the three runs (REPORTED, NOT GATED)

The liveness gate is `post_bytes > 0`. That is a floor, and these numbers are why it is not
also a threshold: they are not stable enough to gate on at n=3. A collapse in magnitude is
disclosed here rather than asserted away — see `analyze.mjs` for the reasoning.

| arm | truth | post_bytes r1/r2/r3 | teardown r1/r2/r3 | **moved?** |
|---|---|---|---|---|
| `password` | awaiting-input | 41/41/41 | AlreadyExited/AlreadyExited/AlreadyExited | no |
| `confirm` | awaiting-input | 46/46/46 | AlreadyExited/AlreadyExited/AlreadyExited | no |
| `pager-more` | awaiting-input | 1099/1112/1099 | Graceful/Graceful/Graceful | **YES** — 1099..1112 (1.01x) |
| `ps-readhost` | awaiting-input | 29/29/29 | AlreadyExited/AlreadyExited/AlreadyExited | no |
| `ps-securestring` | awaiting-input | 26/26/7 | AlreadyExited/AlreadyExited/Graceful | **YES** — 7..26 (3.71x) |
| `cmd-pause` | awaiting-input | 2/2/2 | AlreadyExited/AlreadyExited/AlreadyExited | no |
| `busyquiet` | running | 0/0/0 | Graceful/Graceful/Graceful | no |
| `running-noisy` | running | 99/108/135 | Graceful/Graceful/Graceful | **YES** — 99..135 (1.36x) |
| `cmd-idle` | at-prompt | 6/77/6 | AlreadyExited/AlreadyExited/AlreadyExited | **YES** — 6..77 (12.83x) |
| `ps-idle` | at-prompt | 83/26/23 | AlreadyExited/AlreadyExited/AlreadyExited | **YES** — 23..83 (3.61x) |
| `osc133-control` | at-prompt | 23/49/47 | AlreadyExited/AlreadyExited/AlreadyExited | **YES** — 23..49 (2.13x) |
| `ps-osc133-write` | at-prompt | 40/40/40 | AlreadyExited/AlreadyExited/AlreadyExited | no |
| `osc133-bare` | at-prompt | 60/60/60 | AlreadyExited/AlreadyExited/AlreadyExited | no |
| `exited` | exited | 0/0/0 | AlreadyExited/AlreadyExited/AlreadyExited | no |

## 2. Signal availability matrix (at the observation point, t=6000 ms)

| arm | truth | OSC133 | quiet_ms | cursor | gap | parked | damage | alive | alt-screen | DSR | cursor row text |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `password` | awaiting-input | **none** | 5928 | 2,10 | 1 | yes | 1 | yes | no | 0 | `Password:` |
| `confirm` | awaiting-input | **none** | 5956 | 1,15 | 1 | yes | 1 | yes | no | 0 | `Proceed? [y/N]` |
| `pager-more` | awaiting-input | **none** | 5938 | 29,17 | 1 | yes | 1 | yes | no | 0 | `-- More (14%) --` |
| `ps-readhost` | awaiting-input | **none** | 5120 | 0,6 | 1 | yes | 1 | yes | no | 0 | `Name:` |
| `ps-securestring` | awaiting-input | **none** | 4929 | 0,10 | 1 | yes | 1 | yes | no | 0 | `Password:` |
| `cmd-pause` | awaiting-input | **none** | 5576 | 0,32 | 1 | yes | 1 | yes | no | 0 | `Press any key to continue . . .` |
| `busyquiet` | running | **none** | 5757 | 1,9 | 1 | yes | 1 | yes | no | 0 | `Working:` |
| `running-noisy` | running | **none** | 45 | 29,0 | 0 | no | 30 | yes | no | 0 | `(empty)` |
| `cmd-idle` | at-prompt | **none** | 5897 | 3,80 | 0 | yes | 1 | yes | no | 0 | `C:\Users\AUser\agentic-terminal-p2-instate\daemon\spikes\input-state-2.9a>` |
| `ps-idle` | at-prompt | **none** | 5432 | 3,84 | 1 | yes | 1 | yes | no | 0 | `PS C:\Users\AUser\agentic-terminal-p2-instate\daemon\spikes\input-state-2.9a>` |
| `osc133-control` | at-prompt | A>  B | 5183 | 0,0 | 0 | no | 1 | yes | no | 0 | `(empty)` |
| `ps-osc133-write` | at-prompt | A B | 5474 | 0,7 | 1 | yes | 1 | yes | no | 0 | `pty29$` |
| `osc133-bare` | at-prompt | A B | 5925 | 1,7 | 1 | yes | 1 | yes | no | 0 | `pty29$` |
| `exited` | exited | **none** | 5941 | 3,0 | 0 | no | 1 | no | no | 0 | `(empty)` |

Private-mode toggles seen, per arm (the session prologue `9001h 1004h 25l` and the
attach/exit `25h` are constant across every arm and are elided):

- `password`: (none beyond the session framing)
- `confirm`: (none beyond the session framing)
- `pager-more`: (none beyond the session framing)
- `ps-readhost`: (none beyond the session framing)
- `ps-securestring`: (none beyond the session framing)
- `cmd-pause`: (none beyond the session framing)
- `busyquiet`: (none beyond the session framing)
- `running-noisy`: (none beyond the session framing)
- `cmd-idle`: (none beyond the session framing)
- `ps-idle`: (none beyond the session framing)
- `osc133-control`: (none beyond the session framing)
- `ps-osc133-write`: (none beyond the session framing)
- `osc133-bare`: (none beyond the session framing)
- `exited`: (none beyond the session framing)

## 3. Candidate detectors, scored against the ground truth declared in `arms.mjs`

| arm | truth | D1 | D2 | D3 | D4 | D5 | D6 | D7 |
|---|---|---|---|---|---|---|---|---|
| `password` | awaiting-input | awaiting-input | awaiting-input | awaiting-input | _unknown_ | awaiting-input | awaiting-input | awaiting-input |
| `confirm` | awaiting-input | awaiting-input | awaiting-input | awaiting-input | _unknown_ | awaiting-input | awaiting-input | awaiting-input |
| `pager-more` | awaiting-input | awaiting-input | awaiting-input | awaiting-input | _unknown_ | awaiting-input | awaiting-input | awaiting-input |
| `ps-readhost` | awaiting-input | awaiting-input | awaiting-input | awaiting-input | _unknown_ | _unknown_ | _unknown_ | _unknown_ |
| `ps-securestring` | awaiting-input | awaiting-input | awaiting-input | awaiting-input | _unknown_ | awaiting-input | awaiting-input | awaiting-input |
| `cmd-pause` | awaiting-input | awaiting-input | awaiting-input | awaiting-input | _unknown_ | _unknown_ | awaiting-input | awaiting-input |
| `busyquiet` | running | **awaiting-input** | **awaiting-input** | **awaiting-input** | _unknown_ | _unknown_ | _unknown_ | _unknown_ |
| `running-noisy` | running | running | running | running | _unknown_ | running | running | running |
| `cmd-idle` | at-prompt | **awaiting-input** | **awaiting-input** | **awaiting-input** | _unknown_ | _unknown_ | _unknown_ | at-prompt |
| `ps-idle` | at-prompt | **awaiting-input** | **awaiting-input** | **awaiting-input** | _unknown_ | _unknown_ | _unknown_ | at-prompt |
| `osc133-control` | at-prompt | **awaiting-input** | **awaiting-input** | **running** | at-prompt | at-prompt | at-prompt | at-prompt |
| `ps-osc133-write` | at-prompt | **awaiting-input** | **awaiting-input** | **awaiting-input** | at-prompt | at-prompt | at-prompt | at-prompt |
| `osc133-bare` | at-prompt | **awaiting-input** | **awaiting-input** | **awaiting-input** | at-prompt | at-prompt | at-prompt | at-prompt |
| `exited` | exited | **awaiting-input** | exited | exited | _unknown_ | exited | exited | exited |

| detector | correct | **WRONG** | _unknown_ | **false `awaiting-input` on a running program** |
|---|---|---|---|---|
| D1 — quiescence only | 7 | **7** | 0 | **1** |
| D2 — quiescence + child alive | 8 | **6** | 0 | **1** |
| D3 — quiescence + alive + cursor parked past a partial line | 8 | **6** | 0 | **1** |
| D4 — OSC133 phase only | 3 | **0** | 11 | 0 |
| D5 — LAYERED (OSC133 primary; else structure + named wedge text; else unknown) | 9 | **0** | 5 | 0 |
| D6 — D5 + one recognizer outside the capped three (`press any key`) | 10 | **0** | 4 | 0 |
| D7 — D6 + a shell-prompt recognizer (row ends `> $ # %`) for the OSC133-less at-prompt case | 12 | **0** | 2 | 0 |

## 4. The negative fixture, side by side with the wedges

| signal | `password` | `confirm` | `pager-more` | `busyquiet` |
|---|---|---|---|---|
| ground truth | **awaiting-input** | **awaiting-input** | **awaiting-input** | **running** |
| quiet_ms | 5928 | 5956 | 5938 | 5757 |
| child alive | yes | yes | yes | yes |
| cursor gap | 1 | 1 | 1 | 1 |
| cursor parked past a partial line | yes | yes | yes | yes |
| damage rows | 1 | 1 | 1 | 1 |
| OSC133 | **none** | **none** | **none** | **none** |
| cursor row text | `Password:` | `Proceed? [y/N]` | `-- More (14%) --` | `Working:` |
| named wedge text matched | password | y/N confirm | pager | **no** |
| input made it proceed | yes (+41 B) | yes (+46 B) | yes (+1099 B) | **no (0 B)** |

VERDICT: SCORED — 14 arms, all liveness gates pass, all 3-run verdict-stable; structure-only (D3) wrong on 6; layered (D5/D6/D7) false-wait count 0. (Raw-signature jitter on 2 arm(s) is reported above, not gated.)
NOTE (observation, not a gate): raw signature or pre-observation bytes moved across runs on: busyquiet, running-noisy
