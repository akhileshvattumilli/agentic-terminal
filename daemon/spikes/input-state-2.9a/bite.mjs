// Task 2.9a — the bite battery. Every guard in `analyze.mjs` gets a row that DECLARES the verdict
// it expects before the mutation is applied, and a row producing SCORED where VOID was wanted is
// a failure of the guard, not of the row.
//
// Three disciplines from `docs/agent-workflow.md` §6, all of them load-bearing here:
//
//   * **Mutate a scratch COPY, never the committed results.** Every row copies `results/runs` into
//     a fresh `pty29-bite-<row>-<pid>` directory. The prefix is agent-unique per §2 — two agents
//     sharing a scratch name is the silent version of the collision, not the loud one.
//   * **Prove the mutation landed before trusting the result.** Each row asserts the file changed
//     in the way it intended and ABORTS if it did not. Without that, "the guard is masked" and
//     "the mutation never applied" are byte-identical greens, and this repo has produced four of
//     those in one day across two agents.
//   * **Declare WHICH GATE the row must trip, not just the verdict.** Every row carries a
//     `gates` list — the exact set of `VOID-GATE:` lines `analyze.mjs` must emit — and the row
//     fails if the observed set differs, even when the VERDICT matches. Without it a row proved
//     only that *a* VOID happened: the banner carries a COUNT, the per-gate detail went through
//     `say()` and `PTY29_QUIET=1` suppressed it, and this file matched `/VERDICT:\s*([A-Z]+)/`
//     and nothing else. `NEGATIVE-FIXTURE-NOT-SILENT` could equally have tripped
//     `has_observation_point`, reported VOID, passed, and proven nothing about the guard it names.
//     "16/16 rows behaved as declared" and "16/16 rows tripped the gates they name" are two
//     mechanisms with one end state (§7's sibling shape) and only the first used to be measured.
//     An EMPTY list is a declaration too: a SCORED or CONTRADICTED row asserts that no gate fired.
//   * **Read the banner, not the exit code.** `analyze.mjs` prints `VERDICT: <kind>`; a row that
//     cannot find a banner treats the run as CRASH rather than inferring a verdict from a number
//     a panic also produces.
//
// Exit 0 if every row behaved as declared; 1 otherwise.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { HERE } from "./arms.mjs";

// Optional argument so a reviewer can bite a capture set OTHER than the committed one — an
// inherited set whose provenance is being established, say. Without it the only way to re-derive
// someone else's battery is to overwrite the live results first, which is how a session destroys
// the evidence it is trying to check.
const SRC = process.argv[2] ? path.resolve(process.argv[2]) : path.join(HERE, "results/runs");
const SCRATCH_ROOT = process.env.PTY29_SCRATCH || os.tmpdir();

// `results/bite.md` is written HERE, beside the capture set that was bitten, for the same reason
// `analyze.mjs` writes its two artifacts: a committed artifact whose only producer is a shell
// redirect in a documentation block is an artifact nobody can reliably regenerate. The 2.9a
// re-review found exactly that for `report.md` — the documented redirect produced a file the
// acceptance check rejected — and this is the same shape one file over. `node bite.mjs` now
// regenerates it, and a run pointed at some other capture set writes beside THAT set, never here.
const BITE_OUT = path.join(path.dirname(SRC), "bite.md");
const LOG = [];
/** stdout AND the transcript, so the committed file is a product of this script rather than of how it was invoked. */
const log = (...a) => { const l = a.join(" "); LOG.push(l); console.log(l); };

/** Read a capture's trajectory, apply `f`, write it back, and prove the file actually changed. */
function mutateTraj(dir, file, f, describe) {
  const p = path.join(dir, file);
  const before = fs.readFileSync(p, "utf8");
  const t = JSON.parse(before);
  f(t);
  const after = JSON.stringify(t, null, 2);
  fs.writeFileSync(p, after);
  if (after === before) throw new Error(`MUTATION DID NOT LAND (${describe}): ${file} unchanged`);
  return `${file}: ${describe}`;
}

/**
 * Apply a trajectory mutation to ALL THREE runs of an arm.
 *
 * Not a convenience — a correctness requirement, and §6's mutually-masking-guards rule in
 * practice. Several of the fields these rows touch (`post_bytes`, the cursor, the OSC133 anchors)
 * are part of the 3-run stability signature, so mutating run 1 alone would trip the STABILITY
 * gate as well as the gate under test. Both produce VOID, the row would pass, and it would have
 * proven nothing about the guard it names. Mutating every run leaves the signature consistent and
 * the intended guard alone.
 */
function allRuns(dir, arm, f, describe) {
  const notes = [];
  for (let r = 1; r <= 3; r++) notes.push(mutateTraj(dir, `${arm}.r${r}.traj.json`, f, describe));
  return notes.join("; ");
}

function allRunsRaw(dir, arm, f, describe) {
  const notes = [];
  for (let r = 1; r <= 3; r++) notes.push(mutateRaw(dir, `${arm}.r${r}.raw.bin`, f, describe));
  return notes.join("; ");
}

function mutateRaw(dir, file, f, describe) {
  const p = path.join(dir, file);
  const before = fs.readFileSync(p, "latin1");
  const after = f(before);
  if (after === before) throw new Error(`MUTATION DID NOT LAND (${describe}): ${file} unchanged`);
  fs.writeFileSync(p, after, "latin1");
  return `${file}: ${describe}`;
}

const ROWS = [
  {
    id: "control",
    gates: [],
    want: "SCORED",
    why: "the unmutated copy must score, or every VOID below is just a broken harness",
    mutate: () => "none",
  },
  {
    // THE CONTROL ON THE CONTROLS, and the step agent-workflow §6 says most agents skip.
    //
    // Every row below trusts `mutateTraj`/`mutateRaw` to abort when its anchor does not match.
    // That trust is itself an absence-claim: a mutator that silently no-ops produces a green
    // reading *identically* to "this guard is masked by another", and this repo produced four of
    // those in a single day. So one row applies a deliberately WRONG mutation — a raw-byte
    // substitution whose anchor is not present in the file — and DECLARES that the harness must
    // abort rather than score. If this row ever reports a verdict instead of MUTATION-ABORTED,
    // every other row in this battery is void, because none of them can prove their mutation
    // landed.
    id: "WRONG-ANCHOR-CONTROL (proves the abort fires)",
    gates: [],
    want: "MUTATION-ABORTED",
    why:
      "an anchor that matches nothing must abort the row, not silently produce the control's " +
      "verdict. This is the proof that every other row's mutation actually landed.",
    mutate: (d) => mutateRaw(d, "password.r1.raw.bin",
      (s) => s.replace("\x1b]133;THIS-ANCHOR-DOES-NOT-EXIST\x07", "x"),
      "a substitution whose anchor is absent — MUST abort"),
  },
  {
    id: "dropped-bytes",
    gates: ["password :: dropped_bytes==0"],
    want: "VOID",
    why: "a capture whose tap overflowed is a prefix of the truth; every number off it is void",
    mutate: (d) => mutateTraj(d, "password.r1.traj.json", (t) => { t.dropped_bytes = 17; },
      "dropped_bytes 0 -> 17"),
  },
  {
    id: "lagged-grid",
    gates: ["confirm :: grid_health_missed==0"],
    want: "VOID",
    why: "a grid that lost events models a screen that never existed (GridHealth::Lagged)",
    mutate: (d) => mutateTraj(d, "confirm.r1.traj.json", (t) => { t.grid_health_missed = 4; },
      "grid_health_missed 0 -> 4"),
  },
  {
    id: "subscriber-missed-prefix",
    gates: ["pager-more :: subscriber_missed_prefix==0"],
    want: "VOID",
    why: "bytes published before subscribe() are absent from the grid's view of the early rows",
    mutate: (d) => mutateTraj(d, "pager-more.r1.traj.json", (t) => { t.subscriber_missed_prefix = 40; },
      "subscriber_missed_prefix 0 -> 40"),
  },
  {
    id: "WEDGE-NEVER-UNWEDGED",
    gates: ["password :: UNWEDGED post_bytes>0"],
    want: "VOID",
    why: "THE headline control — a quiet arm that did not proceed on input was never proven to be a wedge",
    mutate: (d) => allRuns(d, "password", (t) => { t.post_bytes = 0; }, "post_bytes 41 -> 0"),
  },
  {
    id: "NEGATIVE-FIXTURE-UNWEDGED",
    gates: ["busyquiet :: NEGATIVE: input changed nothing (post_bytes==0)"],
    want: "VOID",
    why: "the mirror control — a busy fixture that DID proceed on input is not a negative fixture",
    mutate: (d) => allRuns(d, "busyquiet", (t) => { t.post_bytes = 99; }, "post_bytes 0 -> 99"),
  },
  {
    id: "NEGATIVE-FIXTURE-NOT-SILENT",
    gates: ["busyquiet :: NEGATIVE: silent through the window"],
    want: "VOID",
    why: "the negative fixture only means anything if it emitted nothing across the window",
    mutate: (d) => mutateTraj(d, "busyquiet.r1.traj.json", (t) => {
      for (const s of t.samples) if (s.phase === "pre") s.ev_bytes += 500;
      t.samples[0].ev_bytes -= 500;
    }, "pre-phase ev_bytes made to rise"),
  },
  {
    id: "NEGATIVE-FIXTURE-DIED",
    gates: ["busyquiet :: NEGATIVE: still running at the end"],
    want: "VOID",
    why: "a negative fixture that exited was not busy; it was gone",
    mutate: (d) => mutateTraj(d, "busyquiet.r1.traj.json", (t) => {
      t.samples[t.samples.length - 1].child_running = false;
    }, "final child_running true -> false"),
  },
  {
    id: "OSC133-POSITIVE-CONTROL-BLINDED",
    gates: ["osc133-bare :: OSC133 positive control found all anchors"],
    want: "VOID",
    why:
      "if the scanner cannot find anchors in the one capture that definitely contains them, then " +
      "every '(none)' elsewhere is an unproven instrument, not a measurement (§7)",
    mutate: (d) => allRunsRaw(d, "osc133-bare",
      (s) => s.replace(/\x1b\]133;/g, "\x1b]134;"), "OSC 133 -> 134 in the raw bytes"),
  },
  {
    id: "VERDICT-UNSTABLE-ACROSS-RUNS",
    gates: ["password :: verdicts_stable_across_runs"],
    want: "VOID",
    why:
      "the re-derived stability gate. A cursor shift alone is NOT enough to trip it and must not " +
      "be — that was the old gate, and it fired on ConPTY prologue races that changed no answer. " +
      "This row moves run 2 of `password` off its prompt entirely (quiet, unparked, no wedge " +
      "text), so the arm answers `awaiting-input` in runs 1 and 3 and something else in run 2. " +
      "A finding whose own detectors disagree run to run is one sample dressed up as a measurement.",
    mutate: (d) => mutateTraj(d, "password.r2.traj.json", (t) => {
      for (const s of t.samples) {
        s.cursor_row_text = "";
        s.row_trimmed_len = 0;
        s.cursor_col = 0;
        s.cursor_gap = 0;
        s.cursor_at_or_past_row_end = true;
      }
    }, "r2 observation point emptied — parked=false, so D1..D7 must disagree with r1/r3"),
  },
  {
    id: "SIGNATURE-JITTER-IS-NOT-A-GATE",
    gates: [],
    want: "SCORED",
    why:
      "the counterpart, and the row that keeps the demotion honest. A pure cursor-column shift on " +
      "one run moves the raw signature and moves NO detector verdict — exactly the ConPTY " +
      "prologue race that made three independent passes disagree about which arms were 'unstable'. " +
      "It must now be REPORTED and not gated. If this row ever goes VOID the gate has silently " +
      "crept back to measuring the machine; if the `VERDICT-UNSTABLE` row above ever goes SCORED " +
      "the gate has stopped measuring anything.",
    mutate: (d) => mutateTraj(d, "confirm.r2.traj.json", (t) => {
      for (const s of t.samples) s.cursor_col += 3;
    }, "r2 cursor_col shifted by 3 (signature moves, verdicts do not)"),
  },
  {
    id: "teardown-unbounded",
    gates: ["cmd-pause :: release_not_timed_out"],
    want: "VOID",
    why: "a session that did not tear down through the bounded path may have left a console host",
    mutate: (d) => mutateTraj(d, "cmd-pause.r1.traj.json", (t) => { t.release_timed_out = true; },
      "release_timed_out false -> true"),
  },

  // ---- detector-level bites: prove WHICH signal is load-bearing ---------------------------
  //
  // These three exist because the finding makes claims about the DETECTORS, not just about the
  // captures, and a claim about a detector is only as good as the mutation that would break it.
  {
    id: "DETECTOR: negative fixture given wedge text",
    gates: [],
    want: "CONTRADICTED",
    why:
      "the finding's central claim is that ONLY the text excludes the negative fixture. Give " +
      "`busyquiet` a y/N prompt — changing nothing structural — and the layered detectors must " +
      "cry wait on a running program, which is exactly the failure the finding says structure " +
      "alone cannot avoid.",
    mutate: (d) => allRuns(d, "busyquiet", (t) => {
      for (const s of t.samples) {
        if (s.cursor_row_text === "Working:") {
          s.cursor_row_text = "Continue? [y/N]";
          s.cursor_col = 16;
          s.row_trimmed_len = 15;
          s.cursor_gap = 1;
        }
      }
    }, "cursor row text 'Working:' -> 'Continue? [y/N]'"),
  },
  {
    id: "DETECTOR: a second running arm made prompt-shaped",
    gates: [],
    want: "CONTRADICTED",
    why:
      "the same guard, on a different arm, so it is not keyed to `busyquiet` by accident. Give " +
      "`running-noisy` a quiet, parked, password-shaped observation point and the false-wait " +
      "count must rise. Two arms proving the guard separately is §6's rule about guards that " +
      "mask each other.",
    mutate: (d) => allRuns(d, "running-noisy", (t) => {
      for (const s of t.samples) {
        s.quiet_ms = 2900;
        s.cursor_row_text = "Password:";
        s.cursor_col = 10;
        s.row_trimmed_len = 9;
        s.cursor_gap = 1;
        s.cursor_at_or_past_row_end = true;
      }
    }, "observation point made quiet + parked + password-shaped"),
  },
  {
    id: "DETECTOR: OSC133 phase flipped to executing",
    gates: [],
    want: "CONTRADICTED",
    why:
      "the finding claims the layered detectors are never WRONG, only `unknown`. Insert a " +
      "`133;C` after the `133;B` on `osc133-bare` and the OSC133-primary branch must report " +
      "`running` for an arm whose truth is `at-prompt` — proving the anchor really is what " +
      "drives that branch, and not the structure underneath it.",
    // An INSERT, not a substitution: replacing B would remove it and trip the positive-control
    // liveness gate instead, giving VOID for the wrong reason.
    //
    // **And it goes BEFORE the B, not after.** The first version inserted after, and scored
    // SCORED — because `B` ends at byte 208 and the observation point is at exactly
    // `ev_bytes = 208`, so the new anchor landed one byte outside the window the detector reads.
    // The mutation landed in the FILE and not in the MEASUREMENT, which is a variant of §6's trap
    // that a file-level "did it change?" assertion cannot catch: the diff was real, the test was
    // vacuous, and the green was indistinguishable from a masked guard. Only the row failing
    // loudly against its declared want surfaced it.
    mutate: (d) => allRunsRaw(d, "osc133-bare",
      (s) => s.replace("\x1b]133;B\x07", "\x1b]133;C\x07\x1b]133;B\x07"),
      "inserted ESC]133;C immediately BEFORE ESC]133;B (inside the observation window)"),
  },
];

function runRow(row) {
  // The captures are copied to `<dir>/runs`, not to `<dir>` itself, so that the mutant
  // `scored.json` the scorer now writes BESIDE its run directory lands inside `<dir>` and is
  // removed with it. Flat, it would land in SCRATCH_ROOT and SURVIVE the row — a mutant artifact
  // named exactly like the committed one, loose in a shared temp directory, which is one short
  // step from the defect this pair of changes exists to close.
  const dir = path.join(SCRATCH_ROOT, `pty29-bite-${row.id.replace(/[^a-z0-9]+/gi, "-")}-${process.pid}`);
  const runs = path.join(dir, "runs");
  fs.rmSync(dir, { recursive: true, force: true });
  fs.cpSync(SRC, runs, { recursive: true });
  let landed;
  try {
    landed = row.mutate(runs);
  } catch (e) {
    return { got: "MUTATION-ABORTED", landed: String(e.message) };
  }
  const res = spawnSync(process.execPath, [path.join(HERE, "analyze.mjs"), runs], {
    encoding: "utf8", env: { ...process.env, PTY29_QUIET: "1" },
  });
  fs.rmSync(dir, { recursive: true, force: true });
  const out = (res.stdout || "") + (res.stderr || "");
  const m = out.match(/VERDICT:\s*([A-Z]+)/);
  // No banner => the scorer crashed or was silenced. NOT a verdict. Task 2.6 §6's ENOENT trap.
  let got = m ? m[1] : "CRASH";
  // WHICH gates fired. `analyze.mjs` prints one `VOID-GATE: <arm> :: <gate> = <detail>` line per
  // failed gate, on stderr so PTY29_QUIET cannot hide it. The detail is dropped here: it is a
  // measured value and would make the declaration a transcription of the output rather than a
  // claim about the guard.
  const fired = out.split(/\r?\n/)
    .filter((l) => l.startsWith("VOID-GATE:"))
    .map((l) => l.slice("VOID-GATE:".length).trim())
    // ` =`, not ` = `: a gate whose detail is the empty string (the blinded OSC133 control, whose
    // `osc133_kinds.join(",")` is "") prints a trailing `=` with nothing after it, and stderr
    // arrives trimmed. Splitting on ` = ` left the `=` glued to the gate name and the row failed
    // its own declaration — which is the check doing its job on its first run.
    .map((l) => (l.lastIndexOf(" =") > 0 ? l.slice(0, l.lastIndexOf(" =")) : l))
    .sort();
  const want = [...(row.gates ?? [])].sort();
  const gatesOk = JSON.stringify(fired) === JSON.stringify(want);
  // A verdict that matched for the WRONG reason is not a pass. Reported as its own `got` value so
  // the failure names the mismatch instead of hiding inside a green VOID.
  if (!gatesOk) got = `${got}(GATES: got [${fired.join("; ")}] want [${want.join("; ")}])`;
  return { got, landed, out, fired };
}

function main() {
  const results = [];
  let bad = 0;
  for (const row of ROWS) {
    const r = runRow(row);
    const ok = r.got === row.want;
    if (!ok) bad++;
    results.push({ ...row, ...r, ok });
    log(`${ok ? "ok  " : "FAIL"}  ${row.id.padEnd(38)} want=${row.want.padEnd(13)} got=${r.got}`);
    if (!ok) log(`        mutation: ${r.landed}\n        output: ${(r.out || "").trim().split("\n").slice(-3).join(" / ")}`);
  }

  log("\n| row | want | got | **gates actually tripped** | why |");
  log("|---|---|---|---|---|");
  for (const r of results) {
    log(`| \`${r.id}\` | ${r.want} | ${r.ok ? r.got : `**${r.got}**`} | ${(r.fired ?? []).length ? r.fired.join("<br>") : "_(none — declared)_"} | ${r.why} |`);
  }
  log(`\nBITE: ${results.length - bad}/${results.length} rows behaved as declared.`);
  fs.writeFileSync(BITE_OUT, LOG.join("\n") + "\n");
  process.exit(bad ? 1 : 0);
}

main();
