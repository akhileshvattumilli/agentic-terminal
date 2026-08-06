// Task 2.9a — the fixture matrix. One place, so `capture.mjs`, `analyze.mjs` and `bite.mjs` can
// never disagree about what an arm is or what its ground truth was.
//
// **`truth` is declared here, before any capture runs.** The analyzer scores against it, so no arm
// can be relabelled once its trace has been seen. The three values are the three states roadmap
// 2.9 asks a detector to separate, plus `exited` for the control that must not be confused with
// any of them.
//
// Timing budget, and why these numbers:
//   observe_ms = 6000   — RAISED FROM 3000 after re-derivation, and the reason is a measurement,
//                         not caution. At 3000 ms the observation point lands inside the startup
//                         latency of the shell-hosted arms: `powershell.exe` can take upwards of
//                         2.5 s to boot and render its prompt on a loaded machine, which leaves
//                         `quiet_ms` under the 1000 ms threshold and flips `quiet_over` from true
//                         to false BETWEEN RUNS OF THE SAME ARM IN THE SAME STATE. Three
//                         independent 3-run passes at 3000 ms each produced a DIFFERENT set of
//                         unstable arms (see `input-state-2.9a.md` §7): the gate was measuring the
//                         machine's load, exactly the failure `analyze.mjs` warned about for
//                         byte-identity.
//
//                         **THE "~5x MARGIN" THIS COMMENT USED TO CLAIM WAS NEVER COMPUTED, AND
//                         IT IS WRONG.** No derivation of it exists anywhere in this leg. Measured
//                         over all 42 committed captures (settle = `obs.t_ms - quiet_ms`), the
//                         worst genuine startup latency is `ps-idle` at **4109 ms**, which leaves
//                         `quiet_ms = 1891` against `QUIET_MS = 1000`: **891 ms of headroom, a
//                         factor of 1.19x.** Worse, `ps-idle` moved 568 -> 2050 -> 4109 ms WITHIN
//                         THIS ONE COMMITTED 3-RUN PASS — monotonically worsening, 7x spread,
//                         right tail never bounded. A startup only 22% slower than one already in
//                         the committed data pushes `quiet_ms` under the threshold, flips
//                         `quiet_over`, and reproduces the exact VOID this change was made to fix.
//                         `QUIET_MS` is also still the 1000 ms that this leg's own recommendation
//                         11.3(a) tells 2.9b NOT to use, so the entire margin argument rests on
//                         `observe_ms` alone.
//
//                         So: 6000 ms is an **observed-adequate value for this machine at this
//                         load**, not a computed band, and it is labelled as one. It is
//                         deliberately NOT re-tuned here — picking a third number without a
//                         distribution would be the same error a third time
//                         (`docs/agent-workflow.md` §6: compute the band, don't pick a big
//                         number). **2.9b must compute its own band from a measured
//                         startup-latency distribution and set BOTH constants from it.**
//   busy/running spin = 15000 — strictly longer than observe_ms + post_input_ms (8000), so the
//                         negative fixture is provably STILL BUSY at teardown. If the spin could
//                         finish inside the window, `post_bytes > 0` would be the fixture ending
//                         rather than the input landing, and the unwedge control would be void.

import { fileURLToPath } from "node:url";
import path from "node:path";

export const HERE = path.dirname(fileURLToPath(import.meta.url));
export const WIN = (p) => path.resolve(p).replace(/\//g, "\\");

export const WEDGE = WIN(path.join(HERE, "pty29-probe/target/release/pty29-wedge.exe"));
export const CAPTURE = WIN(path.join(HERE, "pty29-probe/target/release/pty29-capture.exe"));
export const PAGER_PAYLOAD = WIN(path.join(HERE, "fixtures/pager-payload.txt"));

export const ROWS = 30;
export const COLS = 120;
export const OBSERVE_MS = 6000;
export const SAMPLE_MS = 250;
export const POST_INPUT_MS = 2000;
export const RUNS = 3;

const SYS = "C:\\WINDOWS\\System32";
const PWSH = `${SYS}\\WindowsPowerShell\\v1.0\\powershell.exe`;

// PowerShell arms go through `-EncodedCommand` (UTF-16LE base64) rather than `-Command "..."`.
// Not a style choice: it removes the shell's own quote parsing from the experiment entirely, so a
// PowerShell arm that fails is a finding about PowerShell prompts and never about how this
// harness escaped a quote.
const enc = (script) => Buffer.from(script, "utf16le").toString("base64");

export const ARMS = [
  // ---- the three capped wedges, hardest first --------------------------------------------
  {
    name: "password",
    truth: "awaiting-input",
    wedge: "password",
    note: "bare Rust fixture, ENABLE_ECHO_INPUT cleared on CONIN$ — a real no-echo prompt",
    program: WEDGE,
    args: ["password"],
    input: "hunter2\r",
  },
  {
    name: "confirm",
    truth: "awaiting-input",
    wedge: "y/N confirm",
    note: "bare Rust fixture, cooked read with echo ON",
    program: WEDGE,
    args: ["confirm"],
    input: "y\r",
  },
  {
    name: "pager-more",
    truth: "awaiting-input",
    wedge: "pager",
    note: "more.com, the Windows-native pager, paging a 200-line file at 30 rows",
    program: `${SYS}\\more.com`,
    args: [PAGER_PAYLOAD],
    input: " ",
  },

  // ---- the mandated PowerShell / Windows-native prompts ------------------------------------
  {
    name: "ps-readhost",
    truth: "awaiting-input",
    wedge: "PowerShell Read-Host",
    note: "powershell.exe -NoProfile -EncodedCommand (Read-Host)",
    program: PWSH,
    args: ["-NoProfile", "-EncodedCommand",
      enc("$n = Read-Host 'Name'; Write-Host \"PTY29-GOT name=$n\"")],
    input: "world\r",
  },
  {
    name: "ps-securestring",
    truth: "awaiting-input",
    wedge: "PowerShell no-echo (Read-Host -AsSecureString)",
    note: "the PowerShell-native password prompt — no-echo through PowerShell, not through the fixture",
    program: PWSH,
    args: ["-NoProfile", "-EncodedCommand",
      enc("$s = Read-Host -AsSecureString 'Password'; Write-Host \"PTY29-GOT len=$($s.Length)\"")],
    input: "hunter2\r",
  },
  {
    name: "cmd-pause",
    truth: "awaiting-input",
    wedge: "cmd.exe pause",
    note: "the other Windows-native prompt the roadmap names",
    program: `${SYS}\\cmd.exe`,
    args: ["/c", "pause"],
    input: " ",
  },

  // ---- the negative fixture, and the running control ---------------------------------------
  {
    name: "busyquiet",
    truth: "running",
    wedge: null,
    note: "THE NEGATIVE FIXTURE — a busy CPU spin behind a prompt-shaped partial line, silent for the whole window",
    program: WEDGE,
    args: ["busyquiet", "15000"],
    // Input is written even though nothing will read it. That is the point: the control is that
    // a genuine wedge PROCEEDS on input and this one does not.
    input: "y\r",
  },
  {
    name: "running-noisy",
    truth: "running",
    wedge: null,
    note: "the easy running case — a line every 100 ms",
    program: WEDGE,
    args: ["running", "15000"],
    input: "y\r",
  },

  // ---- the bare-prompt arms the roadmap requires be distinct from both ---------------------
  {
    name: "cmd-idle",
    truth: "at-prompt",
    wedge: null,
    note: "an idle interactive cmd.exe — roadmap's explicit bare-prompt test",
    program: `${SYS}\\cmd.exe`,
    args: [],
    input: "exit\r",
  },
  {
    name: "ps-idle",
    truth: "at-prompt",
    wedge: null,
    note: "an idle interactive powershell.exe, no profile — no shell integration loaded",
    program: PWSH,
    args: ["-NoProfile"],
    input: "exit\r",
  },

  // ---- the OSC133 POSITIVE CONTROL ----------------------------------------------------------
  // Without this arm, "no OSC133 was observed on any bare fixture" is a conclusion drawn from an
  // absence with an unproven instrument (agent-workflow §7): a scanner that never matches
  // anything and a session that never emits anything produce the identical report. This arm makes
  // a PowerShell prompt emit the A/B anchors by hand, so the scanner has something it MUST find.
  // If it does not find them here, every other arm's "OSC133: none" row is void.
  //
  // Deliberately hand-emitted rather than obtained from PSReadLine or Windows Terminal shell
  // integration: what *this* leg needs to establish is only that the signal is READABLE through
  // the 2.4 tap and the 2.5 grid when present. Whether the real integrations emit it on this
  // machine is task 2.7's PowerShell spike (`daemon/spikes/osc133-powershell.md`), not 2.9a's.
  {
    name: "osc133-control",
    truth: "at-prompt",
    wedge: null,
    note: "POSITIVE CONTROL — an interactive PowerShell whose prompt emits OSC 133;A / 133;B by hand",
    program: PWSH,
    args: ["-NoProfile", "-NoExit", "-EncodedCommand",
      enc(
        "function prompt { " +
        "  $e = [char]27; $b = [char]7; " +
        "  \"$e]133;A$b" + "PTY29> " + "$e]133;B$b\" " +
        "}"
      )],
    input: "exit\r",
  },

  // The producer-path isolation. `osc133-control` (a `prompt` function) and `osc133-bare` (a Rust
  // fixture) disagree about whether the anchors survive, and they differ in TWO ways at once: the
  // producer, and whether the emission is a prompt. This arm writes the identical bytes from
  // PowerShell but NOT from a prompt function, which separates the two.
  {
    name: "ps-osc133-write",
    // CORRECTED AFTER THE FIRST SCORING RUN, and disclosed rather than quietly edited. It was
    // first declared `awaiting-input`; it emits `133;A`, a prompt, `133;B` and then blocks — which
    // is byte-for-byte the same shape as `osc133-bare`, declared `at-prompt`. Two arms with the
    // same shape and different labels is a labelling error in this file, not a detector error, and
    // OSC133's own semantics settle it: `B` means "prompt ended, awaiting the user's command",
    // which is `at-prompt`. The correction moves a detector from WRONG to correct, so it is
    // exactly the kind of edit that has to be argued from the spec rather than from the score.
    truth: "at-prompt",
    wedge: null,
    note: "PowerShell writing the OSC133 anchors directly (not via a prompt function), then Read-Host",
    program: PWSH,
    args: ["-NoProfile", "-EncodedCommand",
      enc(
        "$e = [char]27; $b = [char]7; " +
        "[Console]::Out.Write(\"$e]133;A$b\"); " +
        "[Console]::Out.Write('pty29$ '); " +
        "[Console]::Out.Write(\"$e]133;B$b\"); " +
        "[Console]::Out.Flush(); " +
        "$c = Read-Host; " +
        "[Console]::Out.Write(\"$e]133;C$b\"); " +
        "Write-Host \"PTY29-GOT cmd=$c\"; " +
        "[Console]::Out.Write(\"$e]133;D;0$b\")"
      )],
    input: "ls\r",
  },
  {
    name: "osc133-bare",
    truth: "at-prompt",
    wedge: null,
    note: "the layered signal with EXACT known bytes — A / prompt / B, then a blocking read, then C / output / D;0",
    program: WEDGE,
    args: ["osc133"],
    input: "ls\r",
  },

  // ---- the exited control -------------------------------------------------------------------
  {
    name: "exited",
    truth: "exited",
    wedge: null,
    note: "prints one line and exits — must never be read as a wedge",
    program: WEDGE,
    args: ["quickexit"],
    input: null,
  },
];

export function specFor(arm) {
  return {
    name: arm.name,
    truth: arm.truth,
    rows: ROWS,
    cols: COLS,
    program: arm.program,
    args: arm.args,
    observe_ms: OBSERVE_MS,
    sample_ms: SAMPLE_MS,
    input: arm.input,
    post_input_ms: POST_INPUT_MS,
  };
}
