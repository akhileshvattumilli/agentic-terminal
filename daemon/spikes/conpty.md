---
title: "Spike 2.2 — Windows / ConPTY"
type: spike-finding
phase: 2
task: 2.2
status: complete
date: 2026-08-03
---

# Spike 2.2 — Windows / ConPTY finding

All five acceptance items **PASS**, but three of them pass with caveats that change work
downstream. Two measurements contradict what the roadmap assumed. Read §1 and §2 before
§3–§7 — they reframe everything else.

## Environment (every number below was measured here)

| | |
|---|---|
| OS | Windows 11 Pro, build **10.0.26200.8875** (`cmd /c ver`) |
| `portable-pty` | **0.9.0** (crates.io) |
| VT crate used for the parser arm | **`alacritty_terminal` 0.26.0** (crates.io). Chosen for the spike only because it is a plain crates.io dep with no git pin; **this is not a vote in the 2.5 bake-off**, which stays open between `wezterm-term`/`termwiz` and `alacritty_terminal`. |
| toolchain | cargo 1.97.1 (c980f4866 2026-06-30), rustc 1.97.1 |
| spike crate | `daemon/spikes/conpty-spike/` — standalone (`[workspace]` stanza detaches it from the repo workspace) |

**Win11 floor confirmed → winpty is dropped.** `CreatePseudoConsole` is present and functional
on this build; `portable-pty` 0.9's Windows backend has no winpty path at all — it loads the
ConPTY entry points from `kernel32.dll` and panics outright on systems older than Windows 10
1809 (`portable-pty-0.9.0/src/win/psuedocon.rs:45-51`). There is no fallback to maintain, which is
what task 2.13 should be scoped against.

## Reproduction

```
cd daemon/spikes/conpty-spike
cargo run --bin echo     -- cmd            # acceptance 1
cargo run --bin echo     -- powershell     # acceptance 1
cargo run --bin echo     -- cmd nocpr      # acceptance 1, control arm (§1)
cargo run --bin resize   -- cmd            # acceptance 2
cargo run --bin resize   -- powershell     # acceptance 2
cargo run --bin reflow   -- cmd            # acceptance 3
cargo run --bin reflow   -- powershell     # acceptance 3
cargo run --bin mode2048                   # acceptance 4
cargo run --bin gotchas                    # acceptance 5
```

**Every one of these runs must be repeated under BOTH ConPTY hosts — see §2.** The OS-ConPTY arm
is produced by removing the sideloading directory from `PATH` for that invocation, e.g. in Git
Bash:

```
CLEAN=$(echo "$PATH" | tr ':' '\n' | grep -v -i wezterm | paste -sd:)
PATH="$CLEAN" ./target/debug/reflow.exe cmd
```

---

## §1 — LOUD: ConPTY deadlocks the shell until you answer its cursor-position query

**Not in the roadmap. This will hang task 2.4's bridge on the very first session if unhandled.**

The first thing ConPTY writes upstream is a DSR cursor-position request. It then **stops** — the
child shell never reaches a prompt — until the terminal side writes a CPR reply back. A bridge
that treats the PTY as a pure output stream and only writes what the user types will observe a
shell that produces exactly 20 bytes and then hangs forever.

Control arm, `echo cmd nocpr` (reader deliberately does not answer `ESC[6n`):

```
auto-answer ESC[6n (DSR-CPR): false
banner bytes : 20
total bytes  : 20
marker seen  : false
ESC[6n queries total: 1
---- first 200 bytes, control chars escaped ----
<ESC>[?9001h<ESC>[?1004h<ESC>[6n
---- teardown ----
  child.kill() completed in 383.7µs
  child.wait() completed in 53.4µs
  drop(writer) completed in 600ns
  NEXT STEP BLOCKED >5s (teardown did not complete)
  reader thread STILL BLOCKED in read() 3s after teardown (no EOF)
VERDICT: FAIL
```

Same binary, one line different (`auto_cpr = true`), `echo cmd`:

```
auto-answer ESC[6n (DSR-CPR): true
banner bytes : 166
total bytes  : 218
marker seen  : true
---- first 200 bytes, control chars escaped ----
<ESC>[?9001h<ESC>[?1004h<ESC>[6n<ESC>[?25l<ESC>[mMicrosoft Windows [Version 10.0.26200.8875]<CR><LF>
(c) Microsoft Corporation. All rights reserved.<ESC>[4;1H><ESC>]0;C:\WINDOWS\system32\cmd.exe<BEL><ESC>[?25h<ESC>[?25lecho SPIKE-ECHO-OK<CR><LF>
SPIKE-ECHO-OK<ESC>[7;1H><ESC>[?25h
VERDICT: PASS
```

The spike answers with a hardcoded `ESC[1;1R`. **2.5's VT grid is the correct place to generate
this reply for real** (it knows the actual cursor position), so 2.4 and 2.5 have a dependency the
roadmap does not currently state: the I/O bridge must be able to write *synthesised* bytes back
into the PTY that did not come from the user, and something must answer DSR before the grid
exists. A hardcoded `ESC[1;1R` at startup is a sufficient stopgap and is what the spike proves.

**Second-order damage:** in the unanswered-CPR arm, `drop(master)` (→ `ClosePseudoConsole`)
**blocked indefinitely** even after the child was killed, and the process only exited because the
spike bounds teardown on a helper thread and calls `process::exit`. That left an **orphaned
console host process** behind:

```
ProcessId       : 43696
Name            : OpenConsole.exe
ParentProcessId : 6580          (already gone — reparented orphan)
CommandLine     : "C:\Program Files\WezTerm\OpenConsole.exe" --headless --inheritcursor
                  --win32input --resizeQuirk --width 80 --height 24 --signal 0x104 --server 0xfc
```

This is a direct hit on **task 2.3's acceptance** ("`stop` graceful-drains no orphan
(process-tree check); `kill` force-terminates a wedged child <2s"). `ClosePseudoConsole` is not
bounded and is not cancellable. 2.3 must treat teardown as something that can block, run it off
the control path with a timeout, and track console-host PIDs independently rather than assuming
dropping the master is sufficient.

---

## §2 — LOUD: `portable-pty` may not be using the OS ConPTY at all

**This machine ran two different ConPTY implementations depending only on `PATH`, and they
behave differently on the single measurement this spike exists to make.**

`portable-pty` 0.9 resolves its ConPTY entry points like this
(`portable-pty-0.9.0/src/win/psuedocon.rs:45-60`):

```rust
fn load_conpty() -> ConPtyFuncs {
    let kernel = ConPtyFuncs::open(Path::new("kernel32.dll")).expect(...);
    // We prefer to use a sideloaded conpty.dll and openconsole.exe host deployed
    // alongside the application.
    if let Ok(sideloaded) = ConPtyFuncs::open(Path::new("conpty.dll")) {
        sideloaded
    } else {
        kernel
    }
}
```

`ConPtyFuncs::open(Path::new("conpty.dll"))` is a bare `LoadLibrary` — it follows the standard
DLL search order, which **includes `PATH`**. It is not restricted to the application directory,
despite the comment. On this machine:

```
--- PATH entries containing conpty.dll ---
C:\Program Files\WezTerm
```

so an unmodified `cargo run` silently binds to **WezTerm's** `conpty.dll` (99,328 bytes) and
spawns **WezTerm's** `OpenConsole.exe` (1,395,712 bytes) as the console host, never touching the
system implementation. WezTerm is on `PATH` here because the machine has it installed. **Only
WezTerm was observed** — that any other application shipping `conpty.dll` on `PATH` would be
picked up the same way is *inferred* from `LoadLibrary` search-order semantics, not measured. The
inference is what makes this a portability concern rather than a local quirk, but it is an
inference.

The two hosts are **not** interchangeable. `reflow -- cmd`, three consecutive runs each,
identical every time:

```
### sideloaded(WezTerm conpty.dll) cmd run 1
bytes RE-EMITTED BY CONHOST ON RESIZE: 10
<ESC>[8;24;40t
---- payload markers RE-SENT inside that re-emission: 0 () ----
### OS-conpty cmd run 1
bytes RE-EMITTED BY CONHOST ON RESIZE: 749
<ESC>[?25l<ESC>[8;24;40t<ESC>[HM20=====...=====M20<ESC>[K<CR><LF>
---- payload markers RE-SENT inside that re-emission: 11 (M20 M21 ... M30) ----
### sideloaded ... run 2   -> 10 bytes, 0 markers
### OS-conpty ... run 2    -> 749 bytes, 11 markers
### sideloaded ... run 3   -> 10 bytes, 0 markers
### OS-conpty ... run 3    -> 749 bytes, 11 markers
```

The sideloaded host suppresses the resize repaint entirely; the OS host performs it. **The entire
subject of acceptance item 3 is present under one host and absent under the other.** A spike, a
fixture, or a CI run that does not pin the host is measuring an accident of the developer's
`PATH`.

**The cause is not the resize quirk.** `--resizeQuirk` is visible on the sideloaded host's
command line only because that host is a separate process with an inspectable command line.
`portable-pty` ORs `PSEUDOCONSOLE_RESIZE_QUIRK` into **every** `CreatePseudoConsole` call — it
appears at exactly one call site, `psuedocon.rs:88`, inside the single `PsuedoCon::new` — so both
hosts receive the identical flag and the OS host repaints regardless. The divergence is a
difference between the two implementations, not a difference in how we call them. **2.13 should
not go hunting for a quirk flag to toggle; there isn't one to toggle.**

Consequences the roadmap should absorb:

1. **`manifoldd` must pin its ConPTY host explicitly** rather than inherit whatever `LoadLibrary`
   finds — but note that `portable-pty` 0.9 exposes **no supported way to do this**. `load_conpty()`
   is private, `CONPTY` is a private `lazy_static`, and there is no feature, env var or override
   hook. Worse, the choice is memoized **once per process** at first PTY use and is immutable
   afterwards, so it cannot be decided per session. That leaves two actionable options: manipulate
   the DLL search order process-wide **before the first spawn** (e.g. an explicit `LoadLibrary` of
   the intended `conpty.dll` by absolute path, or removing the sideloading directory from the
   process's search path at startup), or fork the crate. Either way it is a decision, made once at
   process start, and it belongs in 2.4.
2. **2.13's "ConPTY-unavailable degrades gracefully" is the wrong failure to guard.** ConPTY was
   never unavailable here. The realistic Windows failure is *ConPTY silently replaced by a
   third-party implementation with different emission behaviour*. 2.13 should cover host
   identification and mismatch, not just absence.
3. **Any resize/reflow fixture (2.13, 2.6) must record which host produced it.**

---

## §3 — Acceptance 1: spawn + echo — **PASS** (cmd and PowerShell)

Both shells spawn, accept written input, and return output through the PTY. Full `cmd` output is
in §1. PowerShell, `echo powershell`:

```
shell        : powershell.exe
banner bytes : 211
total bytes  : 383
marker seen  : true
---- last 300 bytes, control chars escaped ----
...Windows PowerShell<CR><LF>
Copyright (C) Microsoft Corporation. All rights reserved.<ESC>[4;1H<ESC>[?25hPS C:\Users\AUser> <ESC>[93mW<ESC>[?25l<ESC>[m<ESC>[4;24H> <ESC>[93mWrite-Output <ESC>[37m(<ESC>[36m'SPIKE-ECHO' <ESC>[90m+ <ESC>[36m'-OK'<ESC>[37m)<CR><LF>
<ESC>[?25h<ESC>[m<ESC>[?25lSPIKE-ECHO-OK<CR><LF>
PS C:\Users\AUser> <ESC>[37m<CR><LF>
>> <ESC>[6;26H<ESC>[?25h<ESC>[m
```

Note for **2.7 and 2.9**: PSReadLine syntax-highlights *while typing* and repositions the cursor
per keystroke (`ESC[93m`, `ESC[4;24H`, repeated `ESC[?25l`/`ESC[?25h`). The input line appears in
the output stream in **partially rewritten fragments**, not once. Any PowerShell prompt/wedge
detection that scans the raw byte stream instead of the grid will see fragments; this argues for
2.9's grid-based approach and against byte-stream matching on Windows.

The two hosts also order their startup bytes differently — sideloaded emits
`ESC[?9001h ESC[?1004h ESC[6n`, the OS host emits `ESC[6n ESC[?9001h ESC[?1004h`. Do not write a
startup handshake that depends on ordering.

## §4 — Acceptance 2: resize is an API call and the child sees it — **PASS**

`master.resize(PtySize)` returns `Ok(())` and the new size is observable by the child through the
Win32 console API. There is no SIGWINCH and none is needed. `resize -- cmd`:

```
---- child-reported size BEFORE resize (spawned 24x80) ----
Status for device CON:
    Lines:          24
    Columns:        80
---- master.resize(rows=40, cols=120) ----
resize() returned: Ok(())
---- child-reported size AFTER resize ----
    Lines:          40
    Columns:        120
---- master.resize(rows=12, cols=40) ----
resize() returned: Ok(())
---- child-reported size AFTER shrink ----
    Lines:          12
    Columns:        40
VERDICT: PASS
```

`resize -- powershell`, same session, growing then shrinking:

```
PROBE rows=24 cols=80      (before)
PROBE rows=40 cols=120     (after grow)
PROBE rows=12 cols=40      (after shrink)
VERDICT: PASS
```

## §5 — Acceptance 3: resize-triggered reflow, VT parser vs byte-log — **PASS (OS host)**

The roadmap's claim holds **under the OS ConPTY**, and holds strongly. It does **not** hold under
the sideloaded host, where no repaint is emitted at all (§2).

Fixture: 30 payload lines of exactly 60 characters (`M01====...====M01` … `M30`), printed into a
24×80 PTY so that scrollback exists, then `master.resize(24, 40)` — every payload line is now
wider than the terminal. The captured byte stream is then read three ways.

What conhost re-emits on the resize (749 bytes, OS host, `reflow -- cmd`):

```
<ESC>[?25l<ESC>[8;24;40t<ESC>[HM20======================================================M20<ESC>[K<CR><LF>
M21======================================================M21<ESC>[K<CR><LF>
...
M30============================
```

The shape is the whole point: **`ESC[H` homes the cursor and the visible rows are rewritten in
place with `ESC[K`.** It is an overwrite, not an append. It also re-sends the lines **unwrapped**
at their original 60 characters into a 40-column terminal — the receiving terminal is expected to
do the wrapping.

Three readings of that same stream:

```
--- A. VT grid (alacritty_terminal 0.26), resized with the PTY ---
  distinct markers visible : 11
  markers seen more than once: 0
  order strictly ascending  : true
  visible marker sequence   : M20 M21 M22 M23 M24 M25 M26 M27 M28 M29 M30
--- B. VT grid, Term::resize NEVER called ---
  distinct markers visible : 11
  markers seen more than once: 9
  duplicated: [("M22",2),("M23",2),("M24",2),("M25",2),("M26",2),("M27",2),("M28",2),("M29",2),("M30",2)]
--- C. naive byte-log, escapes stripped, last 24 non-empty lines ---
  distinct markers visible : 12
  markers seen more than once: 11
  duplicated: [("M20",2),("M21",2),...,("M30",2)]
SUMMARY  A(seen=11,dupes=0)  B(seen=11,dupes=9)  C(seen=12,dupes=11)
```

Arm A's final screen is correct — 11 payload lines, each wrapped across two 40-column rows,
each appearing exactly once, in order:

```
   0|M20=====================================
   1|=================M20
   2|M21=====================================
   3|=================M21
   ...
  20|M30=====================================
  21|=================M30
  22|
  23|>
```

Arm C's final screen is visibly corrupt — the repaint was appended, so M20–M30 appear **twice**,
and the lines are still shown at their pre-resize 60-column width in a 40-column terminal:

```
   0|M19======================================================M19
   1|M20======================================================M20
   ...
  11|M30======================================================M30
  12|>M20======================================================M20     <-- repaint appended
  13|M21======================================================M21
  ...
  23|>
```

**Verdict: the roadmap's premise is confirmed — a raw byte-log double-counts the resize repaint
and a VT parser absorbs it — with two amendments.**

- **Amendment 1 (§2):** it only happens under the OS ConPTY. The measurement is host-dependent.
- **Amendment 2 (new, arm B):** absorbing the repaint requires the grid to be resized **in step
  with** the PTY. Arm B is a real VT parser that simply never had `Term::resize` called, and it
  double-counted 9 of 11 markers — nearly as badly as having no parser at all. `master.resize()`
  and the grid resize must be a single atomic operation in 2.4/2.5's interface, not two calls a
  caller could get out of order or interleave output between. This is a concrete constraint on the
  `pty.rs` interface that 2.4 is told to freeze.

Reproduced on PowerShell (OS host, `reflow -- powershell`), same conclusion:

```
bytes RE-EMITTED BY CONHOST ON RESIZE: 793
---- payload markers RE-SENT inside that re-emission: 11 (M20 ... M30) ----
SUMMARY  A(seen=11,dupes=0)  B(seen=11,dupes=9)  C(seen=11,dupes=10)
```

Not flaky: the 749-byte / 11-marker result was identical on three consecutive runs (§2), as was
the 10-byte / 0-marker sideloaded result.

## §6 — Acceptance 4: mode 2048 in-band resize — **NOT SUPPORTED, in both directions**

`mode2048` measures the two directions separately, because they are different questions.

**Downstream (an app inside the PTY queries conhost).** DECRQM replies, decoded per DECRPM
(`0` = not recognised, `1` = set, `2` = reset):

```
REPLY[mode2048-in-band-resize]=<^[[?2048;0$y>END        <- 0 = NOT RECOGNISED
REPLY[mode2026-sync-output]=<^[[?2026;0$y>END           <- 0 = NOT RECOGNISED
REPLY[mode1049-alt-screen-CONTROL]=<^[[?1049;2$y>END    <- 2 = reset  (control)
REPLY[mode25-cursor-visible-CONTROL]=<^[[?25;1$y>END    <- 1 = set    (control)
REPLY[mode2048-after-DECSET]=<^[[?2048;0$y>END          <- still 0 after ESC[?2048h
```

The two controls answer correctly, so the DECRQM mechanism itself works and the `0` for 2048 is a
real "not recognised", not a dropped reply. Issuing `ESC[?2048h` first does not change the
answer — the mode cannot be enabled. Same `0` under the sideloaded host.

**Upstream (does ConPTY ask the terminal for in-band resize?).** No. Startup emits only
`ESC[6n`, `ESC[?9001h` (win32-input-mode) and `ESC[?1004h` (focus events) — `ESC[?2048h` never
appears. And what ConPTY sends the terminal when the PTY is resized is **XTWINOPS, not a mode-2048
notification**:

```
on master.resize(30,100), ConPTY emitted 271 bytes upstream:
<ESC>[?25l<ESC>[8;30;100t<ESC>[HMicrosoft Windows [Version 10.0.26200.8875]<ESC>[K<CR><LF>
...
is it a mode-2048 in-band notification (CSI 48 ; rows ; cols ... t)? false
is it XTWINOPS window-size report (CSI 8 ; rows ; cols t)?           true
```

**Answer for 2.5: do not build any resize model on mode 2048 on Windows.** On build 26200.8875 it
is unavailable to apps inside the PTY and unused by ConPTY toward the terminal. The Windows
resize model is: the terminal calls `ResizePseudoConsole`, the child learns via the Win32 console
API (no SIGWINCH, no escape sequence), and the terminal is told after the fact via
`CSI 8 ; rows ; cols t` plus — on the OS host — an unsolicited full repaint of the viewport.

A useful side effect worth using: that `ESC[8;rows;colst` echo is a reliable **confirmation** that
a resize has been applied, and under the OS host the repaint that follows it is the moment the
grid must already be at the new size (§5, amendment 2).

Bonus finding for 2.5/2.6: **mode 2026 (synchronized output) is also not recognised.** Any
flicker/tearing mitigation that assumes synchronized-output support will silently no-op on
Windows.

## §7 — Acceptance 5: reader/writer gotchas for task 2.4

From `cargo run --bin gotchas` (OS host; G1 verified identical under the sideloaded host).

**G1 — the reader does NOT see EOF when the child exits. This is the big one.**

```
===== G1: does the reader see EOF when the child exits on its own? =====
  reader STILL BLOCKED 5s after the child exited, while master+writer are alive
  (child.wait() now:)
    child.kill() completed in 140µs
    child.wait() completed in 39.2µs
    drop(writer) completed in 700ns
    drop(master) completed in 73.5µs
    reader thread exited: Ok(0) / clean EOF
```

The shell was sent `exit` and exited. The blocking `read()` on the master did not return. It
returned `Ok(0)` only once the **master** was dropped. So: **EOF on the read side signals "the
master was dropped", not "the child exited".** A bridge that infers session end from EOF will
never notice a finished shell, and its reader thread is unjoinable until the master is dropped.
Session lifetime must come from `child.wait()` (or a `try_wait` poll / process-exit wait handle)
on a separate thread, and the reader thread must be treated as detached-until-teardown.

**G2 — graceful teardown without killing works, in this order.** Drop the writer, drop the
master, then `wait()`; the child (a `cmd` running `ping -n 30`) terminated and the reader got a
clean EOF:

```
    drop(writer) completed in 1.5µs
    drop(master) completed in 70.4µs
    child.wait() completed in 14.2814ms
    reader thread exited: Ok(0) / clean EOF
```

But see §1: `drop(master)` is `ClosePseudoConsole` and it **can block indefinitely** when the
startup handshake was never completed. Bound it.

**G3 — writer is exclusive, readers are not.**

```
  second take_writer(): Err(writer already taken) -> exclusive, bridge must own one writer
  second try_clone_reader(): Ok -> readers ARE cloneable; each clone is an independent consumer
```

The single writer must live behind the bridge's write mpsc — there is no second one to hand out.
Cloned readers are independent consumers, so a second clone **steals bytes** from the first; do
not clone the reader for "just a peek".

**G4 — writes after the child exits succeed silently.**

```
  write after child exit: Ok(()) -- SILENTLY SUCCEEDS, no error surfaced
```

`term_answer` (2.12) will return success for input written into a dead session. Liveness must be
checked explicitly against the child, not inferred from a write result.

**G5/G6 — `resize()` always returns `Ok(())`, so it is not a liveness or validity probe.**

```
  resize(10,40) after exit: Ok(())
  resize(0,0)     -> Ok
  resize(1,1)     -> Ok
  resize(1,500)   -> Ok
  resize(9999,9999) -> Ok
```

Degenerate sizes are accepted without complaint, including `0x0`. 2.4 should validate sizes
itself (clamp to ≥1) before calling `resize`, because ConPTY will not.

**G7 — the ordering constraint from §5:** PTY resize and grid resize must happen together. Doing
the PTY resize and *then* feeding buffered output through a grid that is still at the old size
reproduces arm B's corruption.

**G8 — you must write to the PTY before the user does (§1):** the DSR reply. The write path
cannot be a pure pass-through of user keystrokes.

**G9 — win32-input-mode is requested at startup (`ESC[?9001h`).** The spike ignored it and wrote
plain byte sequences, and cmd, PowerShell and their line editors all accepted them, so plain
bytes are sufficient for 2.12's raw `term_answer`. It is recorded here only so that a future
key-encoding decision knows the request was made and deliberately declined.

## Summary of what contradicts the roadmap

1. **A DSR/CPR handshake is mandatory before the shell will start** (§1). Unstated in 2.2/2.4;
   omitting it produces a hang, not a degraded session.
2. **The ConPTY implementation is chosen by `PATH`, not by the OS** (§2), and the two
   implementations disagree precisely on the resize-reflow behaviour 2.2 exists to characterise.
   This reframes 2.13 from "ConPTY unavailable" to "ConPTY substituted". `portable-pty` offers no
   supported override, and memoizes the choice once per process, so pinning the host is a
   process-startup action or a crate fork — not a per-session option.
3. **`ClosePseudoConsole` can block forever and orphan a console host** (§1), which 2.3's
   no-orphan acceptance currently assumes cannot happen.
4. **A VT parser is not sufficient on its own — it must be resized in step with the PTY** (§5,
   arm B). This is an interface constraint on the `pty.rs` boundary 2.4 is told to freeze.
5. **Mode 2048 and mode 2026 are both unsupported** (§6); the Windows resize model is
   `ResizePseudoConsole` + Win32 console API + an XTWINOPS echo upstream.
6. **EOF does not mean the child exited** (§7 G1) — it means the master was dropped.

## §8 — Verification record

**Workspace untouched.** `cargo test --workspace` at the repo root, at commit `da9fcb4`:

```
passed total: 341
failed total: 0
ignored total: 1
```

The spike crate is not a workspace member (its `Cargo.toml` carries an empty `[workspace]`
stanza), so it is neither built nor tested by that command. `git diff 416897d --stat` at the
commit touches only `daemon/spikes/conpty.md` and `daemon/spikes/conpty-spike/**`.

**No orphaned processes from these runs.** After the full run set, no spike binary, `cmd.exe`,
`powershell.exe` or console host survived from this session. The only headless console hosts
alive belong to an unrelated terminal application and predate the spike by ~20 hours:

```
=== any spike binary still alive (any age) ===
none
--- any headless conpty console host alive (the shape a spike leak would take) ---
ProcessId : 30640  "...\Warp\x64\OpenConsole.exe" --headless --width 187 --height 49 ...
ProcessId : 29576  "...\Warp\x64\OpenConsole.exe" --headless ...
ProcessId : 2792   "...\Warp\x64\OpenConsole.exe" --headless ...
```

The one orphan the spike *did* create — the unanswered-CPR `OpenConsole.exe` PID 43696
documented in §1 — was killed by hand; it is the evidence for that finding, not a leak left
behind.

## §9 — Comparison note: Codex's production ConPTY implementation

Skimmed as a corroboration point at the team lead's suggestion (scope: handle lifetime and
reader/writer choices only). Sources, at `openai/codex` commit `64bb809`:
`codex-rs/windows-sandbox-rs/src/conpty/mod.rs` and `codex-rs/utils/pty/src/win/psuedocon.rs`.

**It corroborates §2, and raises the stakes.** `codex-rs/utils/pty/` is a vendored fork of
`portable-pty`'s Windows backend — same `shared_library!(ConPtyFuncs, ...)` block, same
`PsuedoCon` type name (typo included), and critically the **same unqualified sideload**:

```rust
if let Ok(sideloaded) = ConPtyFuncs::open(Path::new("conpty.dll")) {
    sideloaded
```

So the PATH-driven ConPTY substitution in §2 is not a `portable-pty` quirk we could dodge by
switching crates. It is carried, unmodified, into a shipping production Windows implementation.
Pinning the host is a decision `manifoldd` has to make for itself either way.

**It contradicts nothing in this finding, and supplies the missing mechanism for §1/C.**
`spawn_conpty_process_as_user` creates a **Job Object** and attaches it at spawn time as a second
proc-thread attribute alongside the pseudoconsole:

```rust
let job = Arc::new(JobObject::create().context("create process job")?);
let mut attrs = ProcThreadAttributeList::new(/*attr_count*/ 2)?;
attrs.set_pseudoconsole(hpc)?;
attrs.set_job(job.as_raw_handle() as HANDLE)?;
```

This is the answer to the orphaned console host in §1 and to 2.3's no-orphan acceptance. A job
object kills the whole process tree deterministically and does not depend on
`ClosePseudoConsole` returning — which §1 shows it may never do. `portable-pty` 0.9 does **not**
create a job object, so if 2.3/2.4 want the no-orphan guarantee they have to add this themselves
(`ProcThreadAttributeList` with `PROC_THREAD_ATTRIBUTE_JOB_LIST`, or assign the child to a job
immediately after spawn). **Recommend this for 2.3.**

**Drop order independently matches G2.** Their `Drop for ConptyInstance` closes the two pipe
handles first and drops the pseudoconsole last:

```rust
fn drop(&mut self) {
    unsafe {
        if self.input_write != 0 && ... { CloseHandle(self.input_write); }
        if self.output_read != 0 && ... { CloseHandle(self.output_read); }
    }
    let _ = self.pseudoconsole.take();
}
```

That is exactly the order G2 measured as the clean teardown (drop writer → drop master → wait),
arrived at independently.

**Where their shape differs from `portable-pty`'s, and it matters for 2.4.** They hand out the
raw `HANDLE`s by move (`take_input_write` / `take_output_read`, each leaving `0` behind) rather
than `portable-pty`'s asymmetric "one exclusive writer, unlimited cloneable readers" (G3). The
move-out model makes it impossible to accidentally create the second reader that silently steals
bytes. If 2.4 stays on `portable-pty`, that hazard is ours to police by convention.

Two things their code does **not** address, so it is no help on them: there is no DSR/CPR reply
anywhere in this layer (§1 — it would live above it, if they handle it at all), and the initial
size is hardcoded `80x24` with no resize path in this module.
