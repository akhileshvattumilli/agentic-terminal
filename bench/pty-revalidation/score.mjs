#!/usr/bin/env node
// Task 2.6 — the comparison. Runs the REAL pipeline binary over both arms and evaluates the three
// locked criteria.
//
//   node score.mjs [--arm narrow|wide] [--out ./results]
//
// WHICH BINARY, AND WHY. Both arms go through `target/release/mfd`, never through a re-implemented
// pipeline: `mfd shape` (stdin -> the composed 1.4a-e pipeline under `ShapeProfile::Generic`),
// `mfd detect` (stdin -> the 1.4e detector's flagged line numbers) and `mfd hook post` (the real
// production entry point, which routes a real profile from the command string). `crates/shape` is
// the thing under test and is UNMODIFIED; this file never imports it, mirrors it, or re-derives a
// threshold from it.
//
// THE THREE CRITERIA, and where each is measured:
//
//   1. "a class's retention median drops >10 percentage points" — per-CLASS, so it is measured over
//      `bench/corpus/` (the only class-partitioned corpus, one fixture per class). The roadmap's
//      own definition of the per-class median (task 1.9b: "per-class median token reduction ...
//      never blended") is REDUCTION, and the brief's wording says "retention median". Those are
//      different quantities and this file refuses to pick one on the reader's behalf: BOTH are
//      computed per class, per arm, and criterion 1 is evaluated against BOTH. A verdict that
//      depends on which reading you take would not be a verdict.
//
//      Units are BYTES, labelled. No token backend is installed (`bench/harness/node_modules` is
//      absent) and this repo's standing rule is bytes-only over an estimate. Byte reduction and
//      token reduction are not the same number, and the criterion is a DELTA BETWEEN ARMS measured
//      identically on both sides, which is the part units cannot distort.
//
//   2. "any retention fixture fails that passed on the pipe path" — `bench/injected-errors/` +
//      markers.json, marker-by-marker, `shaped.includes(text)`, exactly the test
//      `bench/injected-errors/harness.mjs` applies. Pinned against that harness by `pin.mjs`.
//
//   3. "precision (fixture-level specificity) <95%" — `bench/benign/`, `mfd detect`, a fixture
//      scoring clean only if ZERO of its lines are flagged. Five fixtures, so this quantises in
//      20-point steps and 95% means 5/5. Stated because a threshold that cannot be met partially
//      should be read as the pass/fail it actually is.
//
// LIVENESS BEFORE SCORING, per §7 and the brief's explicit instruction. Every row proves, before it
// is allowed to contribute a number: the capture reported complete, saw its end marker, dropped
// zero bytes, and was byte-stable across three runs; both arms are non-empty; and a content probe
// taken FROM THE FIXTURE is present in BOTH arms' inputs. A dead capture arm produces a beautiful
// zero-regression result, and every guard here exists so that it cannot.
import { readFileSync, writeFileSync, existsSync, readdirSync, mkdtempSync, rmSync, mkdirSync } from "node:fs";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { join, dirname, isAbsolute } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";

import { fixtures, pipeText } from "./capture.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
const MFD = join(REPO_ROOT, "target", "release", "mfd.exe");

// --- the pipeline, over the wire ----------------------------------------------------------------

function mfdShape(text) {
  if (!existsSync(MFD)) throw new Error(`mfd not built at ${MFD} — run: cargo build --release -p mfd`);
  return execFileSync(MFD, ["shape"], { input: text, maxBuffer: 64 * 1024 * 1024 }).toString();
}

function mfdDetect(text) {
  const out = execFileSync(MFD, ["detect"], { input: text, maxBuffer: 64 * 1024 * 1024 }).toString();
  return out.split("\n").filter((x) => x !== "").map(Number);
}

// `mfd hook post`, driven exactly as `bench/injected-errors/harness.mjs` drives it — same event
// routing by exit code, same P7-captured payload shape for the failure event, same
// committed-envelope liveness proof. Copied deliberately rather than paraphrased: the shipping
// numbers below are only comparable to P1's if the hook was fed what P1 fed it.
//
// MANIFOLD_HOME is a fresh scratch directory per invocation, passed INLINE in the child's env. The
// owner's real store is never read or written.
function runHookPost(command, stdoutText, exitCode) {
  const failed = exitCode !== 0;
  const event = failed ? "PostToolUseFailure" : "PostToolUse";
  const common = {
    session_id: "s",
    transcript_path: "t",
    cwd: REPO_ROOT,
    hook_event_name: event,
    tool_name: "Bash",
    tool_input: { command },
    tool_use_id: "toolu_pty26",
    duration_ms: 1234,
  };
  const payload = failed
    ? { ...common, error: `Exit code ${exitCode}\n${stdoutText}`, is_interrupt: false }
    : {
        ...common,
        tool_response: { stdout: stdoutText, stderr: "", interrupted: false, isImage: false, noOutputExpected: false },
      };
  const home = mkdtempSync(join(tmpdir(), "pty26-home-"));
  try {
    const out = execFileSync(MFD, ["hook", "post"], {
      input: JSON.stringify(payload),
      maxBuffer: 64 * 1024 * 1024,
      env: { ...process.env, MANIFOLD_HOME: home },
    }).toString();

    // The envelope is the only thing that separates "the hook decided not to reply" from "the hook
    // failed open and said nothing". Both are empty stdout with exit 0.
    let env = null;
    const buf = join(home, "buf");
    if (existsSync(buf)) {
      for (const entry of readdirSync(buf, { withFileTypes: true })) {
        if (!entry.isDirectory()) continue;
        const meta = join(buf, entry.name, "meta.json");
        if (existsSync(meta)) { env = JSON.parse(readFileSync(meta, "utf8")); break; }
      }
    }
    if (env === null) return { status: "error", detail: "the hook committed no envelope — it failed open" };

    if (failed) {
      if (env.cmd !== command) return { status: "error", detail: `envelope cmd mismatch: ${env.cmd}` };
      if (env.bytes_raw !== 0 || !env.error_summary) {
        return { status: "error", detail: `expected a meta-only record_failure envelope on ${event}` };
      }
      return { status: "ineligible", event, exitCode };
    }
    const expected = Buffer.byteLength(stdoutText, "utf8");
    if (env.bytes_raw !== expected) {
      return { status: "error", detail: `envelope bytes_raw=${env.bytes_raw}, expected ${expected} — the hook did not read this payload` };
    }
    if (out.trim() === "") return { status: "passthrough", declineReason: env.decline_reason ?? null, bytesRaw: env.bytes_raw };
    return { status: "shaped", reply: JSON.parse(out).hookSpecificOutput.updatedToolOutput.stdout, bytesRaw: env.bytes_raw };
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
}

// --- liveness ------------------------------------------------------------------------------------

// A probe taken FROM the fixture, required present in BOTH arms' inputs before the row may be
// scored. Its presence proves the payload arrived; nothing downstream may be read as a measurement
// without it, because an empty PTY arm scores as a perfect zero-regression result.
//
// CHOSEN FROM THE PIPE TEXT ALONE. That is the discipline that keeps it a control: a probe selected
// by "what turned up in the PTY capture" would pass by construction. The pipe payload is searched
// for the longest run of consecutive lines that ConPTY is structurally incapable of rewriting, and
// the four exclusions are each a measured ConPTY behaviour rather than caution:
//
//   * no ESC — ConPTY re-renders SGR (`bench/injected-errors/jest-test-long`: 360 `ESC[Nm` in the
//     pipe bytes become 180 `ESC[Nm` + 147 `ESC[m` + 21 `ESC[K` in the PTY bytes). A probe carrying
//     escapes tests ConPTY's SGR canonicalisation, not liveness. THIS IS WHY THIS FUNCTION WAS
//     REWRITTEN: the first version picked the longest line outright, and jest-test-long failed
//     liveness on a probe made of colour codes while all three of its markers were present.
//   * no run of two or more spaces — ConPTY emits `ESC[NC` (cursor-forward) instead of spaces.
//   * no blank lines inside the window — a blank line is emitted as a `ESC[N;NH` jump, not a CRLF,
//     so a window spanning one would be split.
//   * every line at most 110 columns — under the narrow arm's 120-column viewport, so the window
//     cannot be broken by the hard wrap.
//
// Multi-line windows are allowed because some fixtures have no single line long enough to be
// evidence of anything: `probe-reserve-band` is 251 random six-character lines, and a six-character
// probe could collide by chance. The window is capped at 100 characters, which is the widest thing
// that is still guaranteed unwrapped.
// TWO TIERS, and the tier is recorded on every row rather than being an internal detail. Tier A
// excludes multi-space runs; tier B allows them. B exists because tier A is empty for
// `compiler-build-verbose` — every line of `cargo build --verbose` output is indented three or five
// spaces — and voiding a fixture for lack of an unindented line would be the instrument refusing to
// measure, dressed up as a finding. B is still a genuine control: measured on this machine, ConPTY
// preserved that fixture's indentation exactly (one `ESC[NC` in 23,374 bytes), so a space run is a
// weaker exclusion than the ESC one, not a free pass. Which tier answered is printed, so a reader
// can see which rows leaned on the weaker form.
const PROBE_MIN = 12;
const PROBE_MAX = 100;
function contentProbe(text) {
  const lines = text.split("\n").map((l) => l.replace(/\r$/, ""));
  const pick = (usable) => {
    let best = "";
    let i = 0;
    while (i < lines.length) {
      if (!usable(lines[i])) { i++; continue; }
      let j = i;
      const parts = [];
      while (j < lines.length && usable(lines[j])) { parts.push(lines[j]); j++; }
      const candidate = parts.join("\r\n").slice(0, PROBE_MAX);
      if (candidate.length > best.length) best = candidate;
      i = j;
    }
    return best;
  };
  const base = (l) => l.trim().length > 0 && l.length <= 110 && !l.includes("\x1b");
  const a = pick((l) => base(l) && !l.includes("  "));
  if (a.length >= PROBE_MIN) return { text: a, tier: "A" };
  const b = pick(base);
  return { text: b, tier: b.length >= PROBE_MIN ? "B" : "NONE" };
}

const pct = (n) => (n * 100).toFixed(1) + "%";
const median = (xs) => {
  if (xs.length === 0) return null;
  const s = [...xs].sort((a, b) => a - b);
  const m = s.length >> 1;
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
};

function main() {
  const argv = process.argv.slice(2);
  const opt = (name, dflt) => { const i = argv.indexOf(`--${name}`); return i >= 0 ? argv[i + 1] : dflt; };
  const armWanted = opt("arm", "narrow");
  // `isAbsolute` matters: `path.join(HERE, "C:\\tmp\\x")` yields `<HERE>\C:\tmp\x` on Windows, and
  // the resulting ENOENT exits 1 — byte-indistinguishable from a BLOCKED verdict. The bite battery
  // found this by declaring `control -> CLEAR` and getting BLOCKED.
  const outArg = opt("out", "results");
  const outDir = isAbsolute(outArg) ? outArg : join(HERE, outArg);

  const index = JSON.parse(readFileSync(join(outDir, "captures.json"), "utf8"));
  const fxList = fixtures();
  const byName = new Map(fxList.map((f) => [f.name, f]));

  const rows = index.fixtures.filter((r) => r.arm === armWanted);
  if (rows.length === 0) throw new Error(`no capture rows for arm ${armWanted} — nothing to score`);
  if (rows.length !== fxList.length) {
    throw new Error(`arm ${armWanted} has ${rows.length} capture rows but ${fxList.length} fixtures exist`);
  }

  console.log(`=== TASK 2.6 — PTY RE-VALIDATION, arm=${armWanted} (${index.arms[armWanted].rows}x${index.arms[armWanted].cols}) ===`);
  console.log(`host: ${index.host.kind} (${index.host.path})   inherit_cursor=false  answer_dsr=true  runs/fixture=${index.runs}`);
  console.log(`pipeline binary: ${MFD}`);
  console.log(`units: BYTES (no token backend installed — bytes, never an estimate)\n`);

  // ---- gate 0: capture health + liveness, before a single number is computed --------------------
  console.log("=== LIVENESS CONTROLS (every row must pass before it may be scored) ===");
  const scored = [];
  let deadRows = 0;
  for (const row of rows) {
    const fx = byName.get(row.name);
    const pipe = pipeText(fx.dir);
    const ptyPath = join(outDir, "captures", armWanted, `${row.name}.region.txt`);
    const pty = existsSync(ptyPath) ? readFileSync(ptyPath, "utf8") : "";
    const probeSel = contentProbe(pipe);
    const probe = probeSel.text;
    const rep = row.reports[0];

    const checks = {
      report_complete: rep.report_complete === "1",
      end_marker_seen: rep.end_marker_seen === "true",
      dropped_zero: rep.dropped_bytes === "0",
      host_is_os: rep.host_is_os === "true",
      inherit_cursor_off: rep.flag_inherit_cursor === "false",
      settled: rep.settled === "true",
      stable_3x: row.stable === true,
      strip_ok: row.strip_ok === true,
      pipe_nonempty: pipe.length > 0,
      pty_nonempty: pty.length > 0,
      // The committed capture must still be the bytes the capture run recorded. Without this, the
      // scored artefact and the evidence for it are the same file with nobody checking, and an
      // edited capture — mine, a merge's, a stray editor save — would score silently.
      region_matches_recorded_hash:
        createHash("sha256").update(Buffer.from(pty, "utf8")).digest("hex") === row.region_hashes[0],
      // A short probe is weak evidence, so the length floor is a check rather than a preference:
      // a fixture that cannot supply 12 unrewritable characters is reported as an instrument
      // failure, not scored against a probe that could match by chance.
      probe_long_enough: probeSel.tier !== "NONE",
      probe_in_pipe: probe.length > 0 && pipe.includes(probe),
      probe_in_pty: probe.length > 0 && pty.includes(probe),
    };
    const failed = Object.entries(checks).filter(([, v]) => !v).map(([k]) => k);
    if (failed.length > 0) {
      deadRows++;
      console.error(`  DEAD  ${row.name.padEnd(32)} failed: ${failed.join(", ")}`);
      continue;
    }
    console.log(
      `  live  ${row.name.padEnd(32)} pipe=${String(Buffer.byteLength(pipe)).padStart(6)}B pty=${String(Buffer.byteLength(pty)).padStart(6)}B` +
        ` probe[${probeSel.tier}]=${JSON.stringify(probe.slice(0, 34))}`,
    );
    scored.push({ fx, row, pipe, pty });
  }
  if (deadRows > 0) {
    console.error(`\n${deadRows} row(s) failed liveness — the comparison is VOID, not clean.`);
    process.exit(2);
  }
  if (scored.length === 0) {
    console.error("nothing was scored — VOID");
    process.exit(2);
  }

  const result = { arm: armWanted, geometry: index.arms[armWanted], host: index.host, units: "bytes", classes: {}, retention: [], specificity: {}, shipping: [] };

  // ---- criterion 1: per-class medians ------------------------------------------------------------
  console.log("\n=== CRITERION 1 — PER-CLASS MEDIANS over bench/corpus (mfd shape, Generic) ===");
  console.log("  class                      | arm  |    in B |   out B | reduction | retention | lines | changed");
  const corpusRows = scored.filter((s) => s.fx.group === "corpus");
  for (const s of corpusRows) {
    const per = {};
    for (const [armLabel, text] of [["pipe", s.pipe], ["pty", s.pty]]) {
      const out = mfdShape(text);
      const inB = Buffer.byteLength(text, "utf8");
      const outB = Buffer.byteLength(out, "utf8");
      per[armLabel] = {
        in: inB,
        out: outB,
        // REDUCTION: what fraction of the payload shaping removed. The roadmap's per-class median.
        reduction: inB > 0 ? (inB - outB) / inB : 0,
        // RETENTION: what fraction of the payload survived. The brief's wording. Exactly
        // 1 - reduction, computed and printed separately so nobody has to trust that identity.
        retention: inB > 0 ? outB / inB : 1,
        lines: text.split("\n").length,
        changed: out !== text,
      };
    }
    result.classes[s.fx.klass] = per;
    for (const armLabel of ["pipe", "pty"]) {
      const p = per[armLabel];
      console.log(
        `  ${s.fx.klass.padEnd(26)} | ${armLabel.padEnd(4)} | ${String(p.in).padStart(7)} | ${String(p.out).padStart(7)}` +
          ` | ${pct(p.reduction).padStart(9)} | ${pct(p.retention).padStart(9)} | ${String(p.lines).padStart(5)} | ${p.changed}`,
      );
    }
  }

  // One fixture per class, so a class's median IS its single value. Said out loud rather than left
  // for a reader to infer from a table with six rows: the criterion is written for a median over a
  // class's fixtures, and the frozen corpus provides n=1 per class. That is a property of the
  // corpus, not a shortcut taken here.
  const classDeltas = [];
  console.log("\n  per-class delta (pty - pipe), in percentage points:");
  console.log("  class                      | reduction pipe | reduction pty |    delta | retention pipe | retention pty |    delta | evidence");
  for (const [klass, per] of Object.entries(result.classes)) {
    const dRed = (per.pty.reduction - per.pipe.reduction) * 100;
    const dRet = (per.pty.retention - per.pipe.retention) * 100;
    // NO EVIDENCE is not a pass, and this is the most dangerous row in the whole leg.
    //
    // Under `ShapeProfile::Generic` a payload below BOTH thresholds comes back byte-identical. Four
    // of the six classes are below them, so both arms return 0.0% reduction and the delta is 0.0 —
    // a perfect score produced by a pipeline that did nothing, in either arm. Counting that toward
    // "no class regressed" is exactly the §7 defect: an empty result and a healthy one are
    // byte-identical here. A class earns EVIDENCE only if shaping CHANGED the bytes in at least one
    // arm; otherwise it is reported as carrying none and excluded from the criterion.
    const evidence = per.pipe.changed || per.pty.changed;
    classDeltas.push({ klass, dRed, dRet, evidence });
    console.log(
      `  ${klass.padEnd(26)} | ${pct(per.pipe.reduction).padStart(14)} | ${pct(per.pty.reduction).padStart(13)} |` +
        ` ${dRed.toFixed(1).padStart(8)} | ${pct(per.pipe.retention).padStart(14)} | ${pct(per.pty.retention).padStart(13)} | ${dRet.toFixed(1).padStart(8)}` +
        ` | ${evidence ? "yes" : "NO EVIDENCE (passthrough both arms)"}`,
    );
  }
  // A DROP in reduction is a regression (the pipeline removed less). A drop in RETENTION means the
  // pipeline kept less of the payload — under the brief's wording that is the regression direction.
  // Both are evaluated; neither reading is assumed.
  const bearing = classDeltas.filter((c) => c.evidence);
  const noEvidence = classDeltas.filter((c) => !c.evidence).map((c) => c.klass);
  const worstRedDrop = bearing.length > 0 ? Math.min(...bearing.map((c) => c.dRed)) : null;
  const worstRetDrop = bearing.length > 0 ? Math.min(...bearing.map((c) => c.dRet)) : null;
  // Only evidence-bearing classes can regress, and only they can clear. A class that was
  // passthrough in both arms is neither a pass nor a fail; it is unmeasured.
  const c1RedFail = bearing.filter((c) => c.dRed < -10);
  const c1RetFail = bearing.filter((c) => c.dRet < -10);
  if (noEvidence.length > 0) {
    console.log(`\n  NO EVIDENCE on ${noEvidence.length}/${classDeltas.length} class(es) via mfd shape: ${noEvidence.join(", ")}`);
    console.log("  Those payloads are under BOTH Generic thresholds (200 lines / 16384 B), so `mfd shape` returned them");
    console.log("  unchanged in BOTH arms. Their 0.0pp delta is the pipeline doing nothing, twice — not a per-class median");
    console.log("  that survived. Excluded from criterion 1 rather than counted as a pass. The shipping-path table below");
    console.log("  recovers some of them under their REAL profile's thresholds.");
  }
  result.criterion1 = {
    classes_total: classDeltas.length,
    classes_with_evidence: bearing.map((c) => c.klass),
    classes_no_evidence: noEvidence,
    worst_reduction_drop_pp: worstRedDrop,
    worst_retention_drop_pp: worstRetDrop,
    reduction_regressions: c1RedFail,
    retention_regressions: c1RetFail,
    // NO EVIDENCE at the criterion level if not one class was measurable. That is a void run, and
    // it must never render as PASS.
    pass: bearing.length > 0 && c1RedFail.length === 0 && c1RetFail.length === 0,
    no_evidence_overall: bearing.length === 0,
  };

  // ---- criterion 2: retention fixtures ------------------------------------------------------------
  console.log("\n=== CRITERION 2 — RETENTION FIXTURES (bench/injected-errors, mfd shape) ===");
  console.log("  fixture                          | marker      | in pipe-in | pipe-shaped | in pty-in | pty-shaped | verdict");
  let c2Regressions = [];
  let markersScored = 0;
  for (const s of scored.filter((x) => x.fx.group === "injected-errors")) {
    const pipeShaped = mfdShape(s.pipe);
    const ptyShaped = mfdShape(s.pty);
    for (const m of s.fx.markers ?? []) {
      const inPipeIn = s.pipe.includes(m.text);
      const inPipeOut = pipeShaped.includes(m.text);
      const inPtyIn = s.pty.includes(m.text);
      const inPtyOut = ptyShaped.includes(m.text);
      markersScored++;
      // The criterion, stated exactly: a fixture FAILS that PASSED on the pipe path.
      const regressed = inPipeOut && !inPtyOut;
      // The decomposition the brief asks for on a regression: if the marker is not even in the PTY
      // INPUT, no shaping stage dropped it — ConPTY did, before the pipeline ever saw it. Different
      // mechanism, different owner, and a patch to a stage would not fix it.
      const mechanism = regressed ? (inPtyIn ? "a shaping stage dropped it" : "ConPTY: absent from the PTY input, pre-shaping") : "";
      const verdict = regressed ? `REGRESSION (${mechanism})` : inPipeOut ? "ok" : "was already absent on pipe";
      if (regressed) c2Regressions.push({ fixture: s.fx.name, marker: m.position, mechanism, text: m.text });
      result.retention.push({
        fixture: s.fx.name, marker: m.position, inPipeIn, inPipeOut, inPtyIn, inPtyOut, regressed, mechanism,
      });
      console.log(
        `  ${s.fx.name.padEnd(32)} | ${String(m.position).padEnd(11)} | ${String(inPipeIn).padStart(10)} |` +
          ` ${String(inPipeOut).padStart(11)} | ${String(inPtyIn).padStart(9)} | ${String(inPtyOut).padStart(10)} | ${verdict}`,
      );
    }
  }
  // The zero-scored gate, the same shape the P1 harness carries: a run that scored no markers
  // reports NO EVIDENCE, never PASS. Six of the seven fixtures carry markers; the seventh
  // (probe-reserve-band) carries none by design.
  result.criterion2 = { markers_scored: markersScored, regressions: c2Regressions, pass: markersScored > 0 && c2Regressions.length === 0 };

  // ---- criterion 3: specificity --------------------------------------------------------------------
  console.log("\n=== CRITERION 3 — FIXTURE-LEVEL SPECIFICITY (bench/benign, mfd detect) ===");
  console.log("  fixture                          | pipe lines | pipe flagged | pty lines | pty flagged | verdict");
  const benign = scored.filter((x) => x.fx.group === "benign");
  let pipeClean = 0;
  let ptyClean = 0;
  for (const s of benign) {
    const pf = mfdDetect(s.pipe);
    const tf = mfdDetect(s.pty);
    if (pf.length === 0) pipeClean++;
    if (tf.length === 0) ptyClean++;
    const verdict = tf.length === 0 ? "clean" : pf.length === 0 ? "REGRESSION (clean on pipe, flagged on pty)" : "flagged on both";
    result.specificity[s.fx.name] = { pipe_lines: s.pipe.split("\n").length, pipe_flagged: pf, pty_lines: s.pty.split("\n").length, pty_flagged: tf };
    console.log(
      `  ${s.fx.name.padEnd(32)} | ${String(s.pipe.split("\n").length).padStart(10)} | ${String(pf.length).padStart(12)} |` +
        ` ${String(s.pty.split("\n").length).padStart(9)} | ${String(tf.length).padStart(11)} | ${verdict}`,
    );
  }
  const specPipe = benign.length > 0 ? pipeClean / benign.length : 0;
  const specPty = benign.length > 0 ? ptyClean / benign.length : 0;
  result.criterion3 = { fixtures: benign.length, pipe_clean: pipeClean, pty_clean: ptyClean, pipe: specPipe, pty: specPty, pass: benign.length > 0 && specPty >= 0.95 };
  console.log(`  fixture-level specificity — pipe ${pipeClean}/${benign.length} (${pct(specPipe)}), pty ${ptyClean}/${benign.length} (${pct(specPty)})`);

  // ---- the shipping path, for completeness ----------------------------------------------------------
  console.log("\n=== SHIPPING PATH (mfd hook post, real profile from the real command) ===");
  console.log("  class                      | arm  | status      |    in B |   out B | reduction");
  for (const s of corpusRows) {
    const exitCode = Number(readFileSync(join(s.fx.dir, "exit-code.txt"), "utf8").trim());
    for (const [armLabel, text] of [["pipe", s.pipe], ["pty", s.pty]]) {
      const r = runHookPost(s.fx.command, text, exitCode);
      const inB = Buffer.byteLength(text, "utf8");
      const outB = r.status === "shaped" ? Buffer.byteLength(r.reply, "utf8") : null;
      result.shipping.push({ class: s.fx.klass, arm: armLabel, status: r.status, detail: r.detail ?? r.declineReason ?? null, in: inB, out: outB });
      console.log(
        `  ${s.fx.klass.padEnd(26)} | ${armLabel.padEnd(4)} | ${r.status.padEnd(11)} | ${String(inB).padStart(7)} |` +
          ` ${String(outB ?? "-").padStart(7)} | ${outB === null ? "-".padStart(9) : pct((inB - outB) / inB).padStart(9)}` +
          `${r.status === "error" ? "  <-- " + r.detail : ""}`,
      );
    }
  }

  // The shipping path recovers evidence the Generic path cannot: a class under the Generic
  // thresholds may be well over its OWN profile's (container-build: 120 lines / 8 KiB against
  // Generic's 200 / 16 KiB). A class shaped in BOTH arms here is evidence-bearing even when the
  // Generic table called it NO EVIDENCE, and it is evaluated against the same 10pp bar.
  const shipDeltas = [];
  for (const klass of new Set(result.shipping.map((r) => r.class))) {
    const pipeRow = result.shipping.find((r) => r.class === klass && r.arm === "pipe");
    const ptyRow = result.shipping.find((r) => r.class === klass && r.arm === "pty");
    if (pipeRow?.status !== "shaped" || ptyRow?.status !== "shaped") continue;
    const dRed = ((pipeRow.in - pipeRow.out) / pipeRow.in - (ptyRow.in - ptyRow.out) / ptyRow.in) * -100;
    shipDeltas.push({ klass, dRed });
  }
  const shipFail = shipDeltas.filter((d) => d.dRed < -10);
  result.criterion1_shipping = {
    classes_with_evidence: shipDeltas.map((d) => d.klass),
    deltas: shipDeltas,
    regressions: shipFail,
    pass: shipDeltas.length > 0 && shipFail.length === 0,
  };
  console.log(
    `\n  shipping-path evidence on ${shipDeltas.length} class(es): ` +
      shipDeltas.map((d) => `${d.klass} ${d.dRed >= 0 ? "+" : ""}${d.dRed.toFixed(1)}pp`).join(", "),
  );

  // ---- verdict ----------------------------------------------------------------------------------
  console.log("\n=== VERDICT (arm=" + armWanted + ") ===");
  const c1 = result.criterion1, c2 = result.criterion2, c3 = result.criterion3;
  const c1Label = c1.no_evidence_overall ? "NO EVIDENCE" : c1.pass ? "PASS" : "FAIL";
  console.log(
    `  1. per-class median drop >10pp   : ${c1Label}  (${c1.classes_with_evidence.length}/${c1.classes_total} class(es) bore evidence` +
      `${c1.no_evidence_overall ? "" : `; worst reduction delta ${c1.worst_reduction_drop_pp.toFixed(1)}pp, worst retention delta ${c1.worst_retention_drop_pp.toFixed(1)}pp`})`,
  );
  if (c1.classes_no_evidence.length > 0) {
    console.log(`     no evidence via mfd shape: ${c1.classes_no_evidence.join(", ")} — see the shipping-path table`);
  }
  console.log(`  2. a retention fixture regressed : ${c2.pass ? "PASS" : "FAIL"}  (${c2.markers_scored} marker(s) scored, ${c2.regressions.length} regression(s))`);
  console.log(`  3. specificity <95%              : ${c3.pass ? "PASS" : "FAIL"}  (pty ${c3.pty_clean}/${c3.fixtures} = ${pct(c3.pty)}, bar 95%)`);
  const cs = result.criterion1_shipping;
  console.log(`  1b. same bar, shipping path      : ${cs.pass ? "PASS" : cs.classes_with_evidence.length === 0 ? "NO EVIDENCE" : "FAIL"}  (${cs.classes_with_evidence.length} class(es) shaped in both arms)`);
  // A criterion that measured nothing cannot clear. `c1.pass` is already false when no class bore
  // evidence, and the shipping arm is required to carry at least one class too — between them, a
  // run in which the pipeline never engaged reports NO EVIDENCE and BLOCKS rather than clearing.
  const clear = c1.pass && cs.pass && c2.pass && c3.pass;
  result.verdict = clear ? "CLEAR" : "BLOCKED";
  console.log(`\n  VERDICT: ${result.verdict}`);
  if (!clear) {
    for (const r of c2.regressions) console.log(`    mechanism — ${r.fixture} [${r.marker}]: ${r.mechanism}`);
    for (const r of c1.reduction_regressions) console.log(`    mechanism — class ${r.klass}: reduction fell ${r.dRed.toFixed(1)}pp`);
    for (const r of c1.retention_regressions) console.log(`    mechanism — class ${r.klass}: retention fell ${r.dRet.toFixed(1)}pp`);
  }

  mkdirSync(outDir, { recursive: true });
  writeFileSync(join(outDir, `verdict-${armWanted}.json`), JSON.stringify(result, null, 2));
  console.log(`\nwrote ${join(outDir, `verdict-${armWanted}.json`)}`);
  // Exit code is the verdict, and it is NOT read through a pipe anywhere in this leg.
  process.exit(clear ? 0 : 1);
}

main();
