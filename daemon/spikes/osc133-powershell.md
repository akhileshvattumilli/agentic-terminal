# Spike — OSC 133 on PowerShell (task 2.7)

**Decision: SUPPORT NOW, WITH ONE DOCUMENTED CAVEAT.** PowerShell is promoted out of descope. The
scanner needs no PowerShell-specific code — it already reads what PowerShell emits — but the
fidelity a PowerShell session gets depends entirely on the user's profile, and the recipe
Microsoft documents is **missing `C`**, which merges a command's output into its command span.
Manifold must ship its own profile snippet that adds the missing mark, and must degrade explicitly
(not silently) when it is absent. Both halves are measured below.

Taken 2026-08-04 on the build machine. Instrument:
`crates/manifoldd/tests/osc133_powershell_spike.rs`, three `#[ignore]`d arms —

```
cargo test -p manifoldd --test osc133_powershell_spike -- --ignored --nocapture --test-threads=1
```

## What is on this machine

| | |
|---|---|
| Shell | Windows PowerShell **5.1.26100.8875** (Desktop edition). `pwsh` (PowerShell 7) is **not installed** — `where.exe pwsh` finds nothing. |
| PSReadLine | **2.0.0**, `C:\Program Files\WindowsPowerShell\Modules\PSReadLine\2.0.0`. This is the version that ships in Windows PowerShell 5.1. |
| Windows Terminal | **1.24.11911.0** (`Microsoft.WindowsTerminal` Appx). Installed, and **irrelevant to the capture** — see "Windows Terminal is a consumer" below. |
| ConPTY host | `os-kernel32 (C:\WINDOWS\System32\KERNEL32.DLL)` — the OS implementation, pinned explicitly (spike 2.2 §2). |
| Flags | `inherit_cursor: false` (the daemon default, per the 2.4 amendment in `spawn/mod.rs`), `answer_dsr: true`, viewport `30x120`. |

Every number below was taken through the 2.4 machinery — a real `CreatePseudoConsole`, a real
`powershell.exe` child, real keystrokes written into the session — not through a pipe and not
replayed.

## The four questions, and what the bytes said

### 1. Does anything emit OSC 133 without being asked? No.

**Arm 1**, `powershell.exe -NoLogo -NoProfile`, three commands typed:

```
captured 642 bytes, tap dropped 0
stats: bytes: 642, osc_strings: 1, marks: 0, envelopes_finished: 0, anomalies: 0
VERDICT arm1: 642 bytes of real session output, 1 OSC strings of any kind, 0 of them 133.
```

The single OSC string is the console title. **The zero is a measured zero**: the arm asserts
`bytes > 0` and `tap dropped == 0` before it is allowed to interpret `marks == 0`, because a
wedged shell that printed nothing produces the identical mark count. 642 bytes of real prompt and
output arrived; none of them were ours.

### 2. Does PSReadLine emit them? No, at any released version.

PSReadLine 2.0.0 is what is installed, and it emits nothing. More usefully for the decision, this
is not a question of upgrading: **no released PSReadLine emits OSC 133.** Searched both
authoritative sources —

- `about_PSReadLine_Release_Notes` (Microsoft Learn, `ms.date` 2026-01-18; current stable
  **v2.3.6**, current preview **v2.4.4-beta4**, 2025-08-28): every release entry from v2.0.0 to
  v2.4.4-beta4, no mention of shell integration, OSC 133 or FTCS.
- `PSReadLine/Changes.txt` on `master` (through **v2.4.5**, 2025-10-22): same, nothing.

A secondary web summary claimed v2.4.0-beta0 shipped "overhauled Terminal Shell Integration
support". **That claim is not in either primary source and is not relied on here.** If a future
PSReadLine does start emitting marks, arm 2's `assert!(!wire.contains("133;C"))` fails loudly and
this document has to be revisited — which is the point of asserting the negative rather than
writing it down as prose.

### 3. Does Windows Terminal supply them? No — it is a consumer, not a producer.

This is the trap worth writing down, because "Windows Terminal supports shell integration" reads
like the terminal provides it. It does not. WT's `autoMarkPrompts` / `showMarksOnScrollbar`
settings are things WT does *with* marks in its own screen model; the marks themselves must be
written by the shell, into the terminal's input, which is exactly what the tutorial's profile
recipes do. **`manifoldd` occupies Windows Terminal's role in this architecture, not the shell's.**
Nothing WT is configured to do can put a byte on a pseudoconsole `manifoldd` owns. So installing
or configuring Windows Terminal cannot help a `manifoldd` session, and the WT version above is
recorded only to show it was present and made no difference.

### 4. Does the documented recipe work? Yes — and it has no `C`.

**Arm 2**: the PowerShell `prompt` function from the Windows Terminal shell-integration tutorial
(learn.microsoft.com/windows/terminal/tutorials/shell-integration, `ms.date` 2023-05-23,
documented "as of Terminal v1.18"; marks stable since v1.21), dot-sourced into a `-NoProfile`
session, **verbatim including the `OSC 9;9;<cwd>` CWD report**.

The `9;9` was dropped as noise in the first version of this arm and that was a mistake, corrected
before the leg closed. `9;9` lands *between* `A` and the prompt text on every healthy PowerShell
prompt, so it is inside the prompt span of every real session. An arm that omitted it would have
passed while a scanner that mis-terminated a foreign OSC string corrupted every prompt span in
production. Re-measured with it present: `osc_strings` 12 → 16, everything else unchanged.

Every mark on the wire, in order, from a real session running `echo one`, `cmd /c exit 3`,
`Write-Host two`:

```
OSC 133;A BEL @100      OSC 133;B BEL @182      OSC 133;D;0 BEL @310
OSC 133;A BEL @320      OSC 133;B BEL @402      OSC 133;D;3 BEL @588
OSC 133;A BEL @598      OSC 133;B BEL @680      OSC 133;D;0 BEL @770
OSC 133;A BEL @780      OSC 133;B BEL @862
```

```
stats: bytes: 934, osc_strings: 16, marks: 11, envelopes_finished: 3, envelopes_incomplete: 1, anomalies: 3
VERDICT arm2: 11 marks, 3 finished envelopes, 3 FinishWithoutExecute anomalies.
```

**The byte offsets above are from one run and do not reproduce; the arithmetic does.** Four re-takes
of this arm gave 934, 798, 1016 and 798 bytes (the sample frozen as
`tests/fixtures/osc133/powershell-wt-profile.json` is a fifth, at 762). PSReadLine redraws the input
line a variable number of times depending on how fast the typed bytes arrive, and every one of those
redraws lands **inside the command span**. Across all five: `osc_strings` 16, `marks` 11,
`envelopes_finished` 3, `envelopes_incomplete` 1, `anomalies` 3 — identical every time.

That instability is the clearest justification this spike found for the envelope holding a **byte
range and not a command string**: two runs of the same three commands in the same shell do not agree
on the bytes between the marks, so anything derived from the span's *contents* would be unstable
while the span itself is exactly right in both.

Three things this pins down:

- **BEL, not `ESC \`.** The documented PowerShell recipe terminates with `$([char]07)`. The
  tutorial's `bash` and `cmd` recipes use `ESC \`. A scanner that handled only one terminator
  would work on exactly one of the two shells this project cares about; both are supported and
  `src/osc133/tests.rs::both_terminators_produce_the_same_envelope` pins it.
- **Exit codes arrive and are correct**: `D;0`, `D;3` for `cmd /c exit 3`, `D;0`.
- **There is no `C`, and there cannot be one from a `prompt` function.** `prompt` runs *before*
  the user types; there is no PowerShell hook that runs after the line is submitted and before the
  command runs — no equivalent of bash's `PS0`. So `FTCS_COMMAND_EXECUTED` has nowhere to live in
  the documented recipe.

**What that costs, concretely.** With no `C`, the scanner cannot find the boundary between the
echoed command line and the command's output, so both land in the `command` span and `output` is
`None`:

```
#1 Finished exit=Code(0) prompt="PS> "
   command="\e[?25l\e[93mecho \e[37mone\r\n\e[?25h\e[mone\r\n"   output=<absent>
```

`echo one` and its output `one` are in one span. That is a real loss for 2.8's diff-since-mark and
for any UI that wants to show "the output of this command".

**It is not a silent loss.** Each of those three envelopes carries a
`FinishWithoutExecute { id, at }` anomaly and `output: None` — "the mark that would have delimited
this never arrived", which is a different value from an empty span. A consumer can tell a
PowerShell-without-`C` session from a fully-marked one by reading the envelope, without knowing
anything about shells.

### 5. Can the `C` be supplied? Yes, cleanly, via a PSReadLine key handler.

**Arm 3**: the same profile plus one addition. PSReadLine owns the Enter key, so the place a `PS0`
would go is a key handler that accepts the line and then writes the mark:

```powershell
Set-PSReadLineKeyHandler -Chord Enter -ScriptBlock {
  [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
  [Console]::Write("$([char]27)]133;C$([char]7)")
}
```

Works on the installed PSReadLine **2.0.0** — no upgrade, no experimental feature flag, no
`Enable-ExperimentalFeature`. Wire, from a session that also ran a failing PowerShell cmdlet:

```
OSC 133;A BEL   OSC 133;B BEL   OSC 133;C BEL   OSC 133;D;0 BEL
OSC 133;A BEL   OSC 133;B BEL   OSC 133;C BEL   OSC 133;D;3 BEL
OSC 133;A BEL   OSC 133;B BEL   OSC 133;C BEL   OSC 133;D;0 BEL
OSC 133;A BEL   OSC 133;B BEL   OSC 133;C BEL   OSC 133;D;-1 BEL
OSC 133;A BEL   OSC 133;B BEL   OSC 133;C BEL
```

```
stats: bytes: 1106, osc_strings: 20, marks: 19, envelopes_finished: 4, envelopes_incomplete: 1, anomalies: 0
VERDICT arm3: 19 marks, 4 finished envelopes, anomalies []
```

**Zero anomalies**, four complete envelopes with separated output spans:

```
#1 Finished exit=Code(0) prompt="PS> "
   command="\e[?25l\e[93mecho \e[37mone\r\n\e[?25h"   output="\e[mone\r\n"
```

And `D;-1`, from `Get-Item nosuchfile-pty27`: the documented `__Terminal-Get-LastExitCode`
reports `-1` for a PowerShell-level error as distinct from a child process's exit code. **That is
the only reason `ExitStatus::Code` is `i32` and not `u8`**, and it is now measured rather than
inferred from the doc — arm 3 asserts both the wire form and the parse.

## Stability

Three runs of all three arms. The **sequence of OSC 133 payloads is byte-identical across all
three** (`md5` of the payload list, offsets stripped: `a9c7340…` in every run). Only the byte
*offsets* move, by a few bytes, because PSReadLine's incremental echo of a typed line varies
(one run split the echo of `Write-Host` into two writes). Nothing about the mark sequence, the
terminators or the exit codes varied.

That variation is itself worth noting for 2.8: **PowerShell's `command` span contains PSReadLine's
render traffic**, not a clean copy of what the user typed — cursor hide/show, SGR colouring,
absolute cursor positioning (`\e[3;5H`), and `>> ` continuation-prompt fragments. The span is a
byte range in the raw stream, so it is exactly right as an anchor; it is *not* a command string,
and anything wanting the command text must read the grid, not the span.

## The decision, and what follows from it

**SUPPORT NOW, with the caveat documented.** Reasoning:

1. The scanner needs **no PowerShell-specific code**. Everything PowerShell emits is the same
   FinalTerm protocol bash emits, with the BEL terminator the scanner already handles. Descoping
   would not have simplified anything — it would only have meant not testing it.
2. The risk register's R3 is the reason this mattered: PowerShell is the owner's daily shell, so a
   descope would have concentrated degraded mode exactly where the dogfooding happens. Arm 3 shows
   full fidelity is reachable on the *installed, unupgraded* PSReadLine 2.0.0 with five lines of
   profile.
3. The failure mode when the profile is absent is a **counted, readable state**, not a wrong
   answer: `marks == 0` with `bytes > 0` (arm 1) and `FinishWithoutExecute` with `output: None`
   (arm 2).

Follow-ups this creates, all outside 2.7:

- **Ship the profile snippet.** Manifold should offer the arm-2 `prompt` function *plus* the arm-3
  Enter handler as one opt-in snippet. Whoever does it should note the Enter handler replaces any
  existing Enter binding, so it must be composed with, not clobber, a user's own.
- **2.9a's PowerShell arm gets a free finding from this**: with no profile, a PowerShell session
  offers the input-state detector **no OSC 133 phase signal at all** (arm 1, measured). The
  layered signal reduces to cursor position and quiescence on that shell.
- **2.8 must not read `command` as a command string** — see the render-traffic note above, and the
  four-re-take instability measured in §4, which is the hard evidence for it.
- Not tested, because not installed: `pwsh` 7.x, and the `oh-my-posh` variant of the recipe. Both
  emit the same sequences per the same tutorial; neither is on this machine, and neither is
  claimed here.

## The artefact this spike left behind

Arm 2's capture is frozen as `crates/manifoldd/tests/fixtures/osc133/powershell-wt-profile.json`
and asserted by `crates/manifoldd/tests/osc133_2_7.rs`, so the Windows shape is a **CI-checked
regression input** and not only a paragraph in this document. It is the only captured fixture this
task has; `bash-three-commands` is authored from the spec and can therefore only ever confirm the
scanner agrees with its author. Set `MANIFOLD_OSC133_DUMP=<dir>` on an `--ignored` run of this file
to re-take it — but read the fixture's `reproducibility` field first: a re-take reproduces the
stats block, never the spans.

## What this spike does not establish

- Nothing about `pwsh` (PowerShell 7). Absent from the machine.
- Nothing about PSReadLine ≥ 2.1 behaviour. 2.0.0 is what was measured; the Enter-handler API used
  is the oldest one, so it is the *most* likely to keep working, not the least.
- Nothing about what happens when a user's existing profile already defines `prompt` or binds
  Enter. Both arms started from `-NoProfile`.
- Nothing about the interaction with a resize. No resize was performed during these captures
  (`resizes: 0` in every arm); the resize path is covered by the fixture, not here.
