// Task 2.9a — score the captures.
//
// Three things, in order, and the order is the argument:
//
//   1. LIVENESS. Every capture must prove its own instrument ran before any signal is read off
//      it. The decisive gate is `unwedged`: a wedge arm is only a wedge if writing input made it
//      PROCEED. Quiescence is not evidence of waiting — that is the whole thesis of this spike —
//      so an arm whose input produced nothing is VOID, not quiet.
//   2. SIGNALS. What was observable, per arm, at the observation point (the last `pre` sample).
//   3. DETECTORS. Five candidate rules, each scored against the ground truth DECLARED IN
//      `arms.mjs` BEFORE the captures ran. Scoring beats asserting: the recommendation for 2.9b
//      is whichever rule the numbers support, and the rules that fail are reported failing.
//
// Exit codes: 0 = scored, 1 = a detector claim in the finding doc is contradicted, 2 = VOID (a
// liveness gate failed and nothing here can be read). Never read one through a pipe (§9).

import fs from "node:fs";
import path from "node:path";
import { ARMS, HERE, OBSERVE_MS, RUNS } from "./arms.mjs";

// Optional argument so `bite.mjs` can point this at a MUTATED SCRATCH COPY of the results. It
// never mutates the committed ones — the copy is made with `fs.cp`, into a `pty29-bite-*` path
// unique to this agent, per agent-workflow §2's scratch-prefix rule.
const RUNDIR = process.argv[2] ? path.resolve(process.argv[2]) : path.join(HERE, "results/runs");

// WHERE THE SCORED ARTIFACT LANDS, and it MUST follow `RUNDIR` rather than `HERE`.
//
// It previously wrote unconditionally into the committed `results/` directory no matter which
// capture set was scored. `bite.mjs` points this scorer at 16 MUTATED scratch copies, and the
// write sits ahead of every exit path — VOID and CONTRADICTED included — so every row overwrote
// the committed artifact and the LAST row won. The committed `scored.json` on this branch was
// therefore the final bite row's mutant: an injected `ESC]133;C` on `osc133-bare` giving
// `anchors="A,C"` and D4-D7 = `running` for an arm whose declared truth is `at-prompt` — a
// committed artifact falsifying recommendation 11.1, found by the 2.9a review gate and not by
// anything here. Nothing in the file marked it as a mutant.
//
// The path now derives from the directory that was actually scored, so a scratch run cannot reach
// the committed tree by construction. `verify-artifacts.mjs` is the acceptance check that fails
// if the two ever disagree again; its absence is the reason this survived into a commit.
const SCORED_OUT = path.join(path.dirname(RUNDIR), "scored.json");

// AND THE REPORT, written by this script rather than by a redirect the reader has to guess.
//
// `results/report.md` used to be produced by hand. Its committed form is stdout followed by
// stderr — the `NOTE` line is on stderr and lands after the banner — but in this file the NOTE is
// PRINTED BEFORE the banner, so the obvious command `node analyze.mjs > report.md 2>&1` interleaves
// them the other way round and produces a file `verify-artifacts.mjs` correctly rejects. The
// documented reproduce step was therefore not performable, and the next person to try it would have
// concluded the checker was broken. Found by the 2.9a re-review.
//
// So the transcript is buffered here and written on EVERY exit path, in the one order that is now
// definitional rather than inferred: stdout lines, then stderr lines. `node analyze.mjs` alone
// regenerates both committed artifacts, and there is no shell incantation left to get wrong.
const REPORT_OUT = path.join(path.dirname(RUNDIR), "report.md");
const QUIET = process.env.PTY29_QUIET === "1";
const OUT = [];
const ERR = [];
/** Report body. Buffered even under PTY29_QUIET — the file must be complete whether or not a human is watching. */
const say = (...a) => { const l = a.join(" "); OUT.push(l); if (!QUIET) console.log(l); };
/** Goes to stderr AND into the report. Never suppressed: these are the lines a quiet run must still surface. */
const warn = (...a) => { const l = a.join(" "); ERR.push(l); console.error(l); };
/** The verdict banner: stdout, into the report, never suppressed. */
const banner = (...a) => { const l = a.join(" "); OUT.push(l); console.log(l); };
/** Write the report and exit. The ONLY exit path — a verdict that never reached the file is a verdict nobody can re-derive. */
function finish(code) {
  fs.writeFileSync(REPORT_OUT, OUT.join("\n") + "\n" + (ERR.length ? ERR.join("\n") + "\n" : ""));
  process.exit(code);
}

// The exact bytes `pty29-wedge osc133` writes. Kept in step by hand with `src/bin/wedge.rs`; the
// `osc133-bare` arm's presence check is what would catch them drifting apart, because a renamed
// anchor would stop being found in a capture that definitely contains one.
const EXPECT_OSC133 = ["A", "B", "C", "D;0"];

// -------------------------------------------------------------------------------------------
// raw-byte signal extraction
// -------------------------------------------------------------------------------------------

/** Every `ESC]133;<payload>` in order, with either terminator, plus unterminated ones. */
function osc133(raw) {
  const found = [];
  const re = /\x1b\]133;([^\x07\x1b]*)(\x07|\x1b\\)?/g;
  let m;
  while ((m = re.exec(raw)) !== null) {
    found.push({ payload: m[1], terminated: m[2] !== undefined });
  }
  return found;
}

/** `ESC[?<n>h|l` private-mode toggles, in order. */
function privateModes(raw) {
  const out = [];
  const re = /\x1b\[\?([0-9;]+)(h|l)/g;
  let m;
  while ((m = re.exec(raw)) !== null) out.push(`${m[1]}${m[2]}`);
  return out;
}

function rawSignals(raw) {
  const anchors = osc133(raw);
  const modes = privateModes(raw);
  return {
    osc133: anchors,
    osc133_kinds: anchors.map((a) => a.payload),
    osc133_all_terminated: anchors.every((a) => a.terminated),
    private_modes: modes,
    alt_screen: modes.some((m) => /^1049h$/.test(m)),
    dsr_queries: (raw.match(/\x1b\[6n/g) || []).length,
    titles: (raw.match(/\x1b\]0;[^\x07]*\x07/g) || []).length,
    // Anything at all between the session prologue and the first payload byte that would betray a
    // console-mode change reaching the master. Measured because "the child cleared
    // ENABLE_ECHO_INPUT" is the most obvious candidate signal for a no-echo prompt, and the only
    // way to say it is unavailable is to look for it.
    mode_change_escapes: modes.filter((m) => !/^(9001h|1004h|25h|25l)$/.test(m)),
  };
}

// -------------------------------------------------------------------------------------------
// per-capture load + liveness
// -------------------------------------------------------------------------------------------

function load(arm, run) {
  const base = path.join(RUNDIR, `${arm.name}.r${run}`);
  const traj = JSON.parse(fs.readFileSync(`${base}.traj.json`, "utf8"));
  const raw = fs.readFileSync(`${base}.raw.bin`, "latin1");
  traj.raw = raw;
  traj.raw_len = raw.length;
  traj.signals = rawSignals(raw);
  // The observation point: the last sample still in the `pre` phase, i.e. the state an observer
  // would classify from, one sample before any input is written.
  traj.obs = [...traj.samples].reverse().find((s) => s.phase === "pre" && s.t_ms <= OBSERVE_MS);
  traj.last = traj.samples[traj.samples.length - 1];
  return traj;
}

/** Gates that must hold before ANY number below is meaningful. */
function liveness(arm, t) {
  const g = [];
  const gate = (name, ok, detail) => g.push({ name, ok, detail });
  gate("dropped_bytes==0", t.dropped_bytes === 0, t.dropped_bytes);
  gate("grid_health_missed==0", t.grid_health_missed === 0, t.grid_health_missed);
  gate("subscriber_missed_prefix==0", t.subscriber_missed_prefix === 0, t.subscriber_missed_prefix);
  gate("teardown_bounded", ["AlreadyExited", "Graceful", "Forced"].includes(t.teardown_outcome),
    t.teardown_outcome);
  gate("release_not_timed_out", t.release_timed_out === false, t.release_timed_out);
  gate("has_observation_point", !!t.obs, t.obs ? t.obs.t_ms : null);

  if (arm.truth === "awaiting-input" || arm.truth === "at-prompt") {
    // THE control. A wedge that did not proceed on input was never proven to be a wedge.
    gate("input_written", t.input_written === true, t.input_write_error);
    gate("UNWEDGED post_bytes>0", t.post_bytes > 0, t.post_bytes);
  }
  if (arm.name === "busyquiet") {
    // The negative fixture's own controls, and they are the mirror image.
    gate("NEGATIVE: input changed nothing (post_bytes==0)", t.post_bytes === 0, t.post_bytes);
    gate("NEGATIVE: still running at the end", t.last.child_running === true, t.last.child_running);
    gate("NEGATIVE: silent through the window",
      t.obs.ev_bytes === t.samples[0].ev_bytes, `${t.samples[0].ev_bytes}->${t.obs.ev_bytes}`);
  }
  if (arm.name === "osc133-bare") {
    // The OSC133 POSITIVE CONTROL. If this fails, every "OSC133: none" row elsewhere is void —
    // a scanner that matches nothing and a stream that contains nothing read identically (§7).
    gate("OSC133 positive control found all anchors",
      EXPECT_OSC133.every((k) => t.signals.osc133_kinds.includes(k)),
      t.signals.osc133_kinds.join(","));
  }
  return g;
}

// -------------------------------------------------------------------------------------------
// candidate detectors — each takes the observation-point sample plus the raw signals so far
// -------------------------------------------------------------------------------------------

const QUIET_MS = 1000;

/** OSC133 anchors emitted at or before the observation point, in order. */
function anchorsBefore(t) {
  // The observation point is a byte offset in the subscriber's stream; anchors are found in the
  // tap's raw bytes. They share a prefix, so slicing the raw to `obs.ev_bytes` is the honest cut:
  // it is exactly what a detector reading the stream live would have seen by then.
  return osc133(t.raw.slice(0, t.obs.ev_bytes)).map((a) => a.payload);
}

/**
 * Named per-wedge text recognizers, over the cursor's own row. Content, not structure — and the
 * capped three from roadmap 2.9 and no more.
 *
 * The first version of the pager pattern carried a `:\s*$` alternative, meaning to catch `less`'s
 * bare-colon prompt. **It matched the negative fixture's `Working: `** and scored `busyquiet` as a
 * pager wedge — a false positive on the one arm the whole spike exists to exclude. It was found by
 * scoring the detector rather than by reading it, which is the argument for scoring detectors.
 * A bare trailing colon is not a pager prompt; it is the shape of half the partial lines any
 * program ever writes, and no recognizer here may be that loose.
 */
const WEDGE_TEXT = [
  { wedge: "pager", re: /--\s*More\b|\(END\)|^:$/i },
  { wedge: "y/N confirm", re: /\[y\/n\]|\(y\/n\)|\by\/n\b/i },
  { wedge: "password", re: /pass(word|phrase)\s*:|\bpin\s*:|enter\s+pass(word|phrase)/i },
];
/** Not in the capped three; measured separately so its value is a number, not an opinion. */
const EXTRA_TEXT = [{ wedge: "press-any-key", re: /press any key/i }];
const matchIn = (set, row) => set.find((w) => w.re.test(row))?.wedge ?? null;
const wedgeText = (row) => matchIn(WEDGE_TEXT, row);

const parked = (s) =>
  s.cursor_at_or_past_row_end && s.cursor_gap >= 0 && s.cursor_gap <= 1 && s.cursor_row_text.trim() !== "";

const DETECTORS = [
  {
    id: "D1",
    name: "quiescence only",
    fn: (t) => (t.obs.quiet_ms >= QUIET_MS ? "awaiting-input" : "running"),
  },
  {
    id: "D2",
    name: "quiescence + child alive",
    fn: (t) =>
      !t.obs.child_running ? "exited" : t.obs.quiet_ms >= QUIET_MS ? "awaiting-input" : "running",
  },
  {
    id: "D3",
    name: "quiescence + alive + cursor parked past a partial line",
    fn: (t) => {
      if (!t.obs.child_running) return "exited";
      if (t.obs.quiet_ms < QUIET_MS) return "running";
      return parked(t.obs) ? "awaiting-input" : "running";
    },
  },
  {
    id: "D4",
    name: "OSC133 phase only",
    fn: (t) => {
      const a = anchorsBefore(t);
      if (a.length === 0) return "unknown";
      const last = a[a.length - 1];
      if (last === "C") return "running";
      if (last === "B") return "at-prompt";
      if (last === "A") return "at-prompt";
      if (last.startsWith("D")) return "at-prompt";
      return "unknown";
    },
  },
  {
    id: "D5",
    name: "LAYERED (OSC133 primary; else structure + named wedge text; else unknown)",
    fn: (t) => {
      const a = anchorsBefore(t);
      if (a.length) {
        const last = a[a.length - 1];
        if (last === "C") return "running";
        if (last === "B" || last === "A" || last.startsWith("D")) return "at-prompt";
      }
      if (!t.obs.child_running) return "exited";
      if (t.obs.quiet_ms < QUIET_MS) return "running";
      if (!parked(t.obs)) return "unknown";
      return wedgeText(t.obs.cursor_row_text) ? "awaiting-input" : "unknown";
    },
  },
  {
    id: "D6",
    name: "D5 + one recognizer outside the capped three (`press any key`)",
    fn: (t) => {
      const base = DETECTORS.find((d) => d.id === "D5").fn(t);
      if (base !== "unknown") return base;
      if (!t.obs.child_running || t.obs.quiet_ms < QUIET_MS || !parked(t.obs)) return base;
      return matchIn(EXTRA_TEXT, t.obs.cursor_row_text) ? "awaiting-input" : "unknown";
    },
  },
  {
    id: "D7",
    name: "D6 + a shell-prompt recognizer (row ends `> $ # %`) for the OSC133-less at-prompt case",
    fn: (t) => {
      const base = DETECTORS.find((d) => d.id === "D6").fn(t);
      if (base !== "unknown") return base;
      if (!t.obs.child_running || t.obs.quiet_ms < QUIET_MS || !parked(t.obs)) return base;
      return /[>$#%]$/.test(t.obs.cursor_row_text) ? "at-prompt" : "unknown";
    },
  },
];

// -------------------------------------------------------------------------------------------

function main() {
  const perArm = [];
  let voids = 0;

  for (const arm of ARMS) {
    const runs = [];
    for (let r = 1; r <= RUNS; r++) runs.push(load(arm, r));
    const gates = liveness(arm, runs[0]);
    const failed = gates.filter((g) => !g.ok);
    if (failed.length) voids++;

    // 3-run stability. Byte-identity is NOT the gate here, and saying why matters: task 2.6's
    // fixtures replayed a frozen payload through a bare emitter, so byte-identity was achievable.
    // These arms are LIVE programs sampled on a wall clock; a byte-identical requirement would
    // fail on scheduler jitter alone and would be measuring the machine, not the wedge. The gate
    // is that the CLASSIFICATION-RELEVANT signature is identical across the three runs. Raw
    // byte-identity is reported alongside as the stronger-but-optional column.
    const sig = (t) => JSON.stringify({
      cursor: [t.obs.cursor_row, t.obs.cursor_col],
      row: t.obs.cursor_row_text,
      gap: t.obs.cursor_gap,
      parked: parked(t.obs),
      quiet_over: t.obs.quiet_ms >= QUIET_MS,
      alive: t.obs.child_running,
      damage: t.obs.damage_rows,
      anchors: anchorsBefore(t).join(","),
      unwedged: t.post_bytes > 0,
    });
    const sigs = runs.map(sig);
    const stable = sigs.every((s) => s === sigs[0]);
    const bytesIdentical = runs.every((t) => t.raw === runs[0].raw);

    // THE STABILITY GATE, as re-derived. It is the SEVEN DETECTOR VERDICTS that must be identical
    // across the three runs — not the raw signature, and not the bytes.
    //
    // The first version of this leg gated on the full signature and on pre-observation byte
    // identity, and reported both holding on all 14 arms. **They do not hold.** Three independent
    // 3-run passes produced a DIFFERENT set of failing arms each time — only `running-noisy`
    // failed in more than one — which is the signature of a gate measuring the machine rather
    // than the fixture. **The COUNT is not citable and the three sources disagree:** this comment
    // said "4, 4 and 5", `input-state-2.9a.md` §0 says "4 and 5", and its §7 table lists 4 and 4
    // with none for the inherited pass. **None of the three is checkable, because the captures for
    // those passes are not in the repo** (§0). The disagreeing membership is the load-bearing
    // observation and it survives without a count; the count is withdrawn rather than guessed. Two distinct mechanisms were behind it, and neither is a
    // property of the state under test:
    //
    //   * **ConPTY prologue interleaving.** Whether the child's first write lands before or after
    //     ConPTY's own `ESC]0;<title>BEL` is a race. It reorders bytes and changes not one
    //     classification-relevant field — `confirm`'s three runs had byte-divergent prefixes and
    //     byte-identical signatures.
    //   * **Shell startup latency moving `quiet_over`.** This one is real and it is a finding
    //     (§7): the same arm in the same state reads quiet in one run and not-quiet in the next,
    //     purely because `powershell.exe` took 2.5 s to boot instead of 0.3 s. `arms.mjs` now
    //     raises `observe_ms` to absorb it, which addresses the cause rather than the symptom.
    //
    // Gating on the verdicts is STRICTER where it matters and looser only where it was measuring
    // noise: a `quiet_over` flip that changes what D1 answers still voids the arm, because that
    // is the finding's own claim moving. A byte reordering that changes no answer does not.
    // Signature stability and byte identity are still COMPUTED AND REPORTED below — they are
    // observations about ConPTY, and demoting them from gate to column is the honest place for a
    // property that turned out not to hold.
    const verdictsPerRun = runs.map((t) => Object.fromEntries(DETECTORS.map((d) => [d.id, d.fn(t)])));
    const verdictKeys = verdictsPerRun.map((v) => JSON.stringify(v));
    const verdictsStable = verdictKeys.every((k) => k === verdictKeys[0]);
    const verdictDrift = verdictsStable
      ? null
      : DETECTORS.filter((d) => !verdictsPerRun.every((v) => v[d.id] === verdictsPerRun[0][d.id]))
          .map((d) => `${d.id}:${verdictsPerRun.map((v) => v[d.id]).join("/")}`)
          .join(" ");
    // The column that actually bears on the finding. Four arms are not byte-identical across
    // runs, and every one of them diverges only AFTER the input was written — a ConPTY repaint,
    // a PSReadLine echo re-render, one extra `running` line. Measuring the prefix up to the
    // observation point says so as a number instead of as a reassurance: this is the region every
    // signal in this document is read from, and it is identical across all three runs on every
    // arm. First divergence offset is reported so a future regression can be located, not just
    // detected.
    const cut = Math.min(...runs.map((t) => t.obs.ev_bytes));
    const preIdentical = runs.every((t) => t.raw.slice(0, cut) === runs[0].raw.slice(0, cut));
    let firstDiff = -1;
    if (!bytesIdentical) {
      const a = runs[0].raw;
      for (const t of runs.slice(1)) {
        let k = 0;
        while (k < a.length && k < t.raw.length && a[k] === t.raw[k]) k++;
        firstDiff = firstDiff < 0 ? k : Math.min(firstDiff, k);
      }
    }

    // THE UNWEDGE CONTROL'S MAGNITUDE, across all three runs.
    //
    // `liveness()` gates on `post_bytes > 0` — a floor of exactly the shape this project keeps
    // finding: the value can fall almost the whole way through without crossing. `ps-securestring`
    // fell 26 -> 26 -> 7 B (-73%), with teardown changing `AlreadyExited` -> `Graceful`, and the
    // gate registered nothing.
    //
    // It is REPORTED here and deliberately NOT gated, and the reason is the measurement itself:
    // 6 of 14 arms move their `post_bytes` within this single committed pass (`pager-more`
    // 1099/1112/1099, `ps-securestring` 26/26/7, `running-noisy` 99/108/135, `cmd-idle` 6/77/6,
    // `ps-idle` 83/26/23, `osc133-control` 23/49/47). Any per-arm constant or spread ratio tight
    // enough to catch a real collapse would fire on this pass's own data — tuning a threshold
    // against a distribution just shown to be unstable is the wrong-band error in §6 of
    // `docs/agent-workflow.md`, one level up. The honest instrument at n=3 is disclosure: print
    // the three values and the spread so a collapse is VISIBLE and cannot be read off the
    // `> 0` floor as "the control held". 2.9b computes a real distribution and may then gate.
    const postBytesRuns = runs.map((t) => t.post_bytes);
    const pbMin = Math.min(...postBytesRuns);
    const pbMax = Math.max(...postBytesRuns);
    const postBytesSpread = pbMin === pbMax ? null : { min: pbMin, max: pbMax, ratio: pbMin === 0 ? null : +(pbMax / pbMin).toFixed(2) };

    perArm.push({
      arm, t: runs[0], runs, gates, void: failed.length > 0, stable, bytesIdentical,
      postBytesRuns, postBytesSpread,
      preIdentical, firstDiff, obsCut: cut, verdictsStable, verdictDrift,
      signature: JSON.parse(sigs[0]),
      predictions: verdictsPerRun[0],
    });
  }

  // WHICH GATE FIRED, on stderr, one line per failed gate.
  //
  // Not decoration: without it NO BITE ROW CAN PROVE WHICH GUARD IT TRIPPED. The per-gate detail
  // used to live only in the §1 table, which goes through `say()` and is suppressed under
  // `PTY29_QUIET=1` — which is exactly how `bite.mjs` runs the scorer — and the VOID banner
  // carries a COUNT and nothing else. So a row declaring `want: VOID` proved that *a* VOID
  // happened, not that the named guard fired: `NEGATIVE-FIXTURE-NOT-SILENT` could equally have
  // tripped `has_observation_point`, passed, and proven nothing. That is §6's mutually-masking-
  // guards rule left unclosed — "16/16 rows behaved as declared" and "16/16 rows tripped the gates
  // they name" are two mechanisms with one end state, and only the first was measured.
  //
  // stderr, deliberately: it must survive PTY29_QUIET, for the same reason the banner does.
  for (const p of perArm) {
    for (const g of p.gates.filter((x) => !x.ok)) {
      warn(`VOID-GATE: ${p.arm.name} :: ${g.name} = ${g.detail}`);
    }
  }

  // ---- 1. liveness -------------------------------------------------------------------------
  say("## 1. Liveness gates (per arm, run 1)\n");
  say("The GATE is the rightmost column — the seven detector verdicts, identical across all three");
  say("runs. Signature stability and byte identity are reported as OBSERVATIONS: they are");
  say("properties of ConPTY's prologue race and the machine's load, not of the state under test,");
  say("and this leg's first pass wrongly reported them as gates that held (§7).\n");
  say("| arm | truth | liveness gates | signature stable (obs.) | pre-obs bytes identical (obs.) | whole capture byte-identical (obs.) | **7 detector verdicts stable (GATE)** |");
  say("|---|---|---|---|---|---|---|");
  for (const p of perArm) {
    const failed = p.gates.filter((g) => !g.ok);
    const cell = failed.length
      ? `**VOID** — ${failed.map((g) => `${g.name}=${g.detail}`).join("; ")}`
      : `${p.gates.length}/${p.gates.length} pass`;
    const whole = p.bytesIdentical
      ? "yes"
      : `no (at byte ${p.firstDiff}, observation point at ${p.obsCut})`;
    say(`| \`${p.arm.name}\` | ${p.arm.truth} | ${cell} | ${p.stable ? "yes" : "no"}` +
      ` | ${p.preIdentical ? "yes" : "no"} | ${whole}` +
      ` | ${p.verdictsStable ? "**yes**" : `**NO** — ${p.verdictDrift}`} |`);
  }

  // ---- 1a. unwedge magnitude (REPORTED, NOT GATED — see the computation block) --------------
  say("\n## 1a. Unwedge magnitude across the three runs (REPORTED, NOT GATED)\n");
  say("The liveness gate is `post_bytes > 0`. That is a floor, and these numbers are why it is not");
  say("also a threshold: they are not stable enough to gate on at n=3. A collapse in magnitude is");
  say("disclosed here rather than asserted away — see `analyze.mjs` for the reasoning.\n");
  say("| arm | truth | post_bytes r1/r2/r3 | teardown r1/r2/r3 | **moved?** |");
  say("|---|---|---|---|---|");
  for (const p of perArm) {
    const sp = p.postBytesSpread;
    say(`| \`${p.arm.name}\` | ${p.arm.truth} | ${p.postBytesRuns.join("/")}` +
      ` | ${p.runs.map((t) => t.teardown_outcome).join("/")}` +
      ` | ${sp ? `**YES** — ${sp.min}..${sp.max}${sp.ratio ? ` (${sp.ratio}x)` : ""}` : "no"} |`);
  }

  // ---- 2. signal availability --------------------------------------------------------------
  say("\n## 2. Signal availability matrix (at the observation point, t=" + OBSERVE_MS + " ms)\n");
  say("| arm | truth | OSC133 | quiet_ms | cursor | gap | parked | damage | alive | alt-screen | DSR | cursor row text |");
  say("|---|---|---|---|---|---|---|---|---|---|---|---|");
  for (const p of perArm) {
    const a = anchorsBefore(p.t);
    say(
      `| \`${p.arm.name}\` | ${p.arm.truth} | ${a.length ? a.join(" ") : "**none**"} | ${p.t.obs.quiet_ms}` +
      ` | ${p.t.obs.cursor_row},${p.t.obs.cursor_col} | ${p.t.obs.cursor_gap} | ${parked(p.t.obs) ? "yes" : "no"}` +
      ` | ${p.t.obs.damage_rows} | ${p.t.obs.child_running ? "yes" : "no"} | ${p.t.signals.alt_screen ? "yes" : "no"}` +
      ` | ${p.t.signals.dsr_queries} | \`${p.t.obs.cursor_row_text.replace(/\|/g, "\\|") || "(empty)"}\` |`
    );
  }

  say("\nPrivate-mode toggles seen, per arm (the session prologue `9001h 1004h 25l` and the");
  say("attach/exit `25h` are constant across every arm and are elided):\n");
  for (const p of perArm) {
    const extra = p.t.signals.mode_change_escapes;
    say(`- \`${p.arm.name}\`: ${extra.length ? extra.join(" ") : "(none beyond the session framing)"}`);
  }

  // ---- 3. detectors ------------------------------------------------------------------------
  say("\n## 3. Candidate detectors, scored against the ground truth declared in `arms.mjs`\n");
  const hdr = DETECTORS.map((d) => d.id).join(" | ");
  say(`| arm | truth | ${hdr} |`);
  say(`|---|---|${DETECTORS.map(() => "---").join("|")}|`);
  const score = Object.fromEntries(DETECTORS.map((d) => [d.id, { right: 0, wrong: 0, unknown: 0 }]));
  for (const p of perArm) {
    const cells = DETECTORS.map((d) => {
      const got = p.predictions[d.id];
      const s = score[d.id];
      if (got === "unknown") s.unknown++;
      else if (got === p.arm.truth) s.right++;
      else s.wrong++;
      return got === p.arm.truth ? got : got === "unknown" ? `_${got}_` : `**${got}**`;
    });
    say(`| \`${p.arm.name}\` | ${p.arm.truth} | ${cells.join(" | ")} |`);
  }
  // Not all wrong answers cost the same, and the one that costs most is the one 2.10 consumes.
  // "Notify the user, the command is waiting for you" fired at a program that is merely computing
  // is a false wake with nothing to answer; the reverse (a real wedge reported as running, or as
  // unknown) only delays a notification the user can still get by looking. So the safety metric
  // is counted separately from correctness, and it is the number 2.9b should be held to.
  say(`\n| detector | correct | **WRONG** | _unknown_ | **false \`awaiting-input\` on a running program** |`);
  say(`|---|---|---|---|---|`);
  for (const d of DETECTORS) {
    const s = score[d.id];
    const falseWait = perArm.filter(
      (p) => p.arm.truth === "running" && p.predictions[d.id] === "awaiting-input"
    ).length;
    say(`| ${d.id} — ${d.name} | ${s.right} | **${s.wrong}** | ${s.unknown} | ${falseWait ? `**${falseWait}**` : "0"} |`);
  }

  // ---- 4. the headline comparison ----------------------------------------------------------
  say("\n## 4. The negative fixture, side by side with the wedges\n");
  const cmp = ["password", "confirm", "pager-more", "busyquiet"];
  say("| signal | " + cmp.map((n) => `\`${n}\``).join(" | ") + " |");
  say("|---|" + cmp.map(() => "---").join("|") + "|");
  const get = (n) => perArm.find((p) => p.arm.name === n);
  const rowOf = (label, f) => say(`| ${label} | ` + cmp.map((n) => f(get(n))).join(" | ") + " |");
  rowOf("ground truth", (p) => `**${p.arm.truth}**`);
  rowOf("quiet_ms", (p) => p.t.obs.quiet_ms);
  rowOf("child alive", (p) => (p.t.obs.child_running ? "yes" : "no"));
  rowOf("cursor gap", (p) => p.t.obs.cursor_gap);
  rowOf("cursor parked past a partial line", (p) => (parked(p.t.obs) ? "yes" : "no"));
  rowOf("damage rows", (p) => p.t.obs.damage_rows);
  rowOf("OSC133", (p) => (anchorsBefore(p.t).length ? anchorsBefore(p.t).join(" ") : "**none**"));
  rowOf("cursor row text", (p) => "`" + p.t.obs.cursor_row_text + "`");
  rowOf("named wedge text matched", (p) => wedgeText(p.t.obs.cursor_row_text) ?? "**no**");
  rowOf("input made it proceed", (p) => (p.t.post_bytes > 0 ? `yes (+${p.t.post_bytes} B)` : "**no (0 B)**"));

  fs.writeFileSync(SCORED_OUT, JSON.stringify(
    perArm.map((p) => ({
      arm: p.arm.name, truth: p.arm.truth, void: p.void,
      verdicts_stable: p.verdictsStable, verdict_drift: p.verdictDrift,
      signature_stable_obs: p.stable, pre_obs_bytes_identical_obs: p.preIdentical,
      bytes_identical: p.bytesIdentical, signature: p.signature,
      predictions: p.predictions, gates: p.gates,
      signals: p.t.signals, obs: p.t.obs, post_bytes: p.t.post_bytes,
      post_bytes_runs: p.postBytesRuns, post_bytes_spread: p.postBytesSpread,
    })), null, 2));

  // 3-run instability is a VOID, not a footnote. A signature that moves between runs means the
  // arm's observation point is not a property of the fixture, and every row read off it is a
  // single sample dressed up as a measurement.
  const unstable = perArm.filter((p) => !p.verdictsStable);
  if (unstable.length) {
    voids += unstable.length;
    for (const p of unstable) {
      warn(`VOID-GATE: ${p.arm.name} :: verdicts_stable_across_runs = ${p.verdictDrift}`);
    }
    warn(
      `VERDICT-UNSTABLE across ${RUNS} runs: ` +
        unstable.map((p) => `${p.arm.name} (${p.verdictDrift})`).join("; ")
    );
  }
  // Reported, never gated — see the block at the signature computation for why. Printed on stderr
  // so it is visible in a captured log even under PTY29_QUIET, because a reader who does not know
  // these move will read the committed report as a stronger claim than it is.
  const jittery = perArm.filter((p) => !p.stable || !p.preIdentical);
  if (jittery.length) {
    warn(
      `NOTE (observation, not a gate): raw signature or pre-observation bytes moved across runs on: ` +
        jittery.map((p) => p.arm.name).join(", ")
    );
  }

  // The verdict banner. `bite.mjs` refuses to interpret an exit code without it, because a
  // crashed scorer and a real verdict are indistinguishable at the exit code alone — task 2.6 §6
  // found that the hard way, with four bite rows "passing" on a scorer that was throwing ENOENT.
  if (voids) {
    warn(`\nVERDICT: VOID — ${voids} arm(s) failed a liveness or stability gate.`);
    finish(2);
  }
  // The two claims the finding document rests on, asserted here so the document cannot drift
  // away from the data underneath it.
  const structuralWrong = score.D3.wrong;
  const layeredFalseWait = perArm.filter(
    (p) => p.arm.truth === "running" && ["D5", "D6", "D7"].some((d) => p.predictions[d] === "awaiting-input")
  ).length;
  // A tripwire, and honestly labelled as one: it CANNOT fire against the present arm set, because
  // D3 has no `at-prompt` output at all and five arms carry that truth, so `structuralWrong` has
  // a floor of 5 no matter what the data says. It exists to catch a future edit that gives D3 an
  // `at-prompt` branch and quietly makes the finding's central claim false. The bite battery does
  // not carry a row for it for exactly that reason — an unbiteable guard reported as biteable
  // would be the §6 masking failure in its purest form.
  if (structuralWrong === 0) {
    warn("\nVERDICT: CONTRADICTED — the finding claims structure-only detection fails; D3 got everything right.");
    finish(1);
  }
  const layeredWrong = ["D5", "D6", "D7"].reduce((n, d) => n + score[d].wrong, 0);
  if (layeredWrong !== 0) {
    warn(`\nVERDICT: CONTRADICTED — the finding claims the layered detectors are never WRONG, only unknown; ${layeredWrong} wrong answer(s).`);
    finish(1);
  }
  if (layeredFalseWait !== 0) {
    warn(`\nVERDICT: CONTRADICTED — the finding claims the layered detectors never cry wait on a running program; ${layeredFalseWait} did.`);
    finish(1);
  }
  // Always printed, even under PTY29_QUIET: the banner IS the verdict, and a scorer that printed
  // nothing would be read as a pass by anything looking only at the exit code.
  banner(
    `\nVERDICT: SCORED — ${perArm.length} arms, all liveness gates pass, all ${RUNS}-run ` +
    `verdict-stable; structure-only (D3) wrong on ${structuralWrong}; layered (D5/D6/D7) ` +
    `false-wait count 0. (Raw-signature jitter on ${jittery.length} arm(s) is reported above, not gated.)`
  );
  finish(0);
}

main();
