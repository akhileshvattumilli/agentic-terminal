// Task 2.9a — THE ACCEPTANCE CHECK WHOSE ABSENCE LET A MUTANT ARTIFACT BE COMMITTED.
//
// The committed `results/scored.json` on this branch was not the output of a clean scoring run. It
// was the output of `bite.mjs`'s LAST mutated row: `analyze.mjs` wrote unconditionally into the
// committed `results/` directory regardless of which capture set it had been pointed at, ahead of
// every exit path, so each of the 16 bite rows overwrote it and the final one won. The file carried
// `osc133-bare` with `anchors="A,C"` and D4-D7 = `running` against a declared truth of `at-prompt`
// — an artifact falsifying recommendation 11.1, the claim the whole layered design rests on.
//
// Nothing marked it as a mutant, `report.md` (written from the clean run) disagreed with it, and it
// passed into a commit unnoticed. **One command would have caught it, and no command ran it.** This
// is that command:
//
//     node verify-artifacts.mjs
//
// It re-derives the artifacts from the COMMITTED captures into a scratch directory and compares.
// It never writes into `results/`.
//
// FOUR absence-traps it must not fall into itself, all closed below. The first two were closed when
// it was written; **the last two were found by the 2.9a re-review, which mutated this file's own
// comparison and got `VERIFY: OK` twice.**
//
//   * a scorer that crashed produces no fresh file — which must read as FAIL, never as "nothing to
//     compare". So the run is required to reach a `VERDICT:` banner, and the banner is asserted,
//     not the exit code (task 2.6 §6's ENOENT trap).
//   * an empty comparison (zero arms on either side) must read as FAIL, not as "no differences".
//   * **the comparison must be SYMMETRIC.** It used to iterate the FRESH artifact's keys only, so a
//     field the committed file carried and a clean run did not produce was never looked at. The
//     re-review injected `password.FABRICATED_CLAIM` into the committed artifact and this tool said
//     OK.
//   * **and the field set must be DECLARED, not derived.** The worse half of the same defect: making
//     the scorer stop emitting `predictions` and `gates` narrowed *both* the output and the loop
//     over it, and the tool reported that the artifacts "reproduce exactly" — while no longer
//     comparing `predictions` **at all.** That is the exact field that carried the original HIGH
//     (`osc133-bare`'s D4-D7 reading `running` against a truth of `at-prompt`), so the check had
//     silently stopped covering the thing it exists for. A derived key set cannot notice its own
//     narrowing; only a declaration outside the data can.
//
// Exit 0 = committed artifacts match a fresh run. Exit 1 = they do not, or the run did not happen.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { HERE } from "./arms.mjs";

const COMMITTED_RESULTS = path.join(HERE, "results");
const SCRATCH_ROOT = process.env.PTY29_SCRATCH || os.tmpdir();
const work = path.join(SCRATCH_ROOT, `pty29-verify-${process.pid}`);

/**
 * THE FIELD CONTRACT. Every arm record, on BOTH sides, must carry exactly these keys.
 *
 * Declared here rather than read off the data, and that is the entire point: a key set derived from
 * either artifact shrinks silently when the producer shrinks, and a comparison over a shrunken key
 * set passes for the wrong reason. `predictions` and `gates` are in this list because they are the
 * fields that carried the defect this whole file exists to catch.
 *
 * Adding a field to `scored.json` is therefore a deliberate two-line act: emit it, and declare it
 * here. That friction is the feature — an undeclared field means nobody decided it should be part
 * of the artifact's contract.
 */
const REQUIRED_FIELDS = [
  "arm", "truth", "void",
  "verdicts_stable", "verdict_drift",
  "signature_stable_obs", "pre_obs_bytes_identical_obs", "bytes_identical",
  "signature", "predictions", "gates",
  "signals", "obs",
  "post_bytes", "post_bytes_runs", "post_bytes_spread",
];

function fail(msg) {
  console.error(`\nVERIFY: FAIL — ${msg}`);
  process.exit(1);
}

fs.rmSync(work, { recursive: true, force: true });
fs.mkdirSync(work, { recursive: true });
fs.cpSync(path.join(COMMITTED_RESULTS, "runs"), path.join(work, "runs"), { recursive: true });

const res = spawnSync(process.execPath, [path.join(HERE, "analyze.mjs"), path.join(work, "runs")], {
  encoding: "utf8",
});
const out = (res.stdout || "") + (res.stderr || "");
const banner = out.match(/VERDICT:\s*([A-Z]+)/);
if (!banner) {
  console.error(out.trim().split("\n").slice(-10).join("\n"));
  fail("the re-scoring run produced no VERDICT banner — it crashed or was silenced. A missing " +
    "fresh artifact is NOT a match.");
}
if (banner[1] !== "SCORED") {
  fail(`the re-scoring run came back ${banner[1]}, not SCORED. The committed captures no longer ` +
    `score cleanly, so there is nothing to compare against.`);
}

const freshPath = path.join(work, "scored.json");
if (!fs.existsSync(freshPath)) {
  fail(`the scorer reached its banner but wrote no artifact at ${freshPath}. If this fires, ` +
    `\`SCORED_OUT\` in analyze.mjs has stopped following RUNDIR — which is the original defect.`);
}

const fresh = JSON.parse(fs.readFileSync(freshPath, "utf8"));
let committed;
try {
  committed = JSON.parse(fs.readFileSync(path.join(COMMITTED_RESULTS, "scored.json"), "utf8"));
} catch (e) {
  fail(`committed results/scored.json is missing or unparseable: ${e.message}`);
}
if (!Array.isArray(fresh) || fresh.length === 0) fail("the fresh scored.json is empty — a vacuous comparison is not a pass.");
if (!Array.isArray(committed) || committed.length === 0) fail("the committed scored.json is empty — a vacuous comparison is not a pass.");

const problems = [];

// ---- 1. the arm sets must match, in both directions ----------------------------------------
const freshNames = fresh.map((a) => a.arm);
const commNames = committed.map((a) => a.arm);
for (const n of freshNames) if (!commNames.includes(n)) problems.push(`arm \`${n}\`: produced by a fresh run, ABSENT from the committed artifact`);
for (const n of commNames) if (!freshNames.includes(n)) problems.push(`arm \`${n}\`: present in the committed artifact, NOT produced by a fresh run`);
if (new Set(freshNames).size !== freshNames.length) problems.push(`the fresh artifact repeats an arm name`);
if (new Set(commNames).size !== commNames.length) problems.push(`the committed artifact repeats an arm name`);

// ---- 2. the field contract, asserted on BOTH sides ------------------------------------------
const want = [...REQUIRED_FIELDS].sort();
for (const [side, arr] of [["fresh", fresh], ["committed", committed]]) {
  for (const a of arr) {
    const got = Object.keys(a).sort();
    const missing = want.filter((k) => !got.includes(k));
    const extra = got.filter((k) => !want.includes(k));
    if (missing.length) problems.push(`${side} \`${a.arm}\`: MISSING declared field(s) ${missing.join(", ")} — the artifact no longer carries what this check exists to compare`);
    if (extra.length) problems.push(`${side} \`${a.arm}\`: UNDECLARED field(s) ${extra.join(", ")} — add them to REQUIRED_FIELDS deliberately, or they are not part of the contract`);
  }
}

// ---- 3. per-arm semantic diff over the UNION of both key sets --------------------------------
// The union, not the fresh side's keys: a field on either side that the other lacks or disagrees
// with is a difference, and `undefined` on one side prints as such rather than being skipped.
const diffs = [];
for (const name of [...new Set([...freshNames, ...commNames])]) {
  const f = fresh.find((x) => x.arm === name) ?? {};
  const c = committed.find((x) => x.arm === name) ?? {};
  for (const k of [...new Set([...Object.keys(f), ...Object.keys(c), ...REQUIRED_FIELDS])].sort()) {
    const a = JSON.stringify(c[k]);
    const b = JSON.stringify(f[k]);
    if (a !== b) diffs.push(`${name}.${k}\n      committed: ${a}\n      fresh:     ${b}`);
  }
}

// ---- 4. the generated report, file against file ----------------------------------------------
// `analyze.mjs` writes `report.md` beside the run directory it scored, exactly as it does
// `scored.json`, so this is a plain file-to-file comparison of two produced artifacts. It used to
// reconstruct the expected text from the run's stdout and stderr streams, which was correct but
// meant the documented way to regenerate the committed file did not exist — the obvious
// `node analyze.mjs > report.md 2>&1` interleaves the streams the other way and this check rejected
// it. `node analyze.mjs` now regenerates both artifacts itself.
const reportPath = path.join(COMMITTED_RESULTS, "report.md");
const freshReportPath = path.join(work, "report.md");
const readNorm = (p) => fs.readFileSync(p, "utf8").split(/\r?\n/).join("\n").trim();
let reportOk = false;
if (!fs.existsSync(freshReportPath)) {
  problems.push(`the scorer wrote no report at ${freshReportPath} — \`REPORT_OUT\` in analyze.mjs has stopped following RUNDIR`);
} else if (!fs.existsSync(reportPath)) {
  problems.push(`committed results/report.md is missing — a missing file is a FAIL, not a match`);
} else {
  reportOk = readNorm(reportPath) === readNorm(freshReportPath);
}

fs.rmSync(work, { recursive: true, force: true });

// The counts are printed AND asserted. `fields per arm: 14` was the only visible tell when the
// scorer silently stopped emitting two fields, and nothing was asserting it — a number a human has
// to notice is not a check.
console.log(`arms compared: ${fresh.length} fresh / ${committed.length} committed   ` +
  `fields per arm: ${Object.keys(fresh[0]).length} (contract: ${REQUIRED_FIELDS.length})`);
console.log(`results/report.md matches a fresh run: ${reportOk ? "yes" : "**NO**"}`);
if (problems.length) {
  console.log(`\nSTRUCTURE — committed vs fresh:`);
  for (const p of problems) console.log(`  - ${p}`);
}
if (diffs.length) {
  console.log(`\nSEMANTIC DIFF — committed results/scored.json vs a fresh run over the SAME captures:`);
  for (const d of diffs) console.log(`  - ${d}`);
}
if (problems.length || diffs.length || !reportOk) {
  fail(`${problems.length} structural problem(s), ${diffs.length} field difference(s) across ` +
    `${new Set(diffs.map((d) => d.split(".")[0])).size} arm(s)` +
    `${reportOk ? "" : "; results/report.md also differs"}. The committed artifacts are NOT the ` +
    `output of a clean run over the committed captures. Regenerate with \`node analyze.mjs\` and ` +
    `re-commit — and if a bite row can still reach them, that is the real bug.`);
}
console.log(`\nVERIFY: OK — committed results/scored.json and results/report.md both reproduce ` +
  `exactly from the committed captures; all ${REQUIRED_FIELDS.length} declared fields compared on ` +
  `all ${fresh.length} arms, both directions (banner: VERDICT: ${banner[1]}).`);
