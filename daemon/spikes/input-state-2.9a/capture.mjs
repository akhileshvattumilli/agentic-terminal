// Task 2.9a — run the fixture matrix through the 2.4 machinery, three runs per arm.
//
// Writes `results/runs/<arm>.r<N>.{raw.bin,traj.json,report.txt}` and `results/index.json`.
// Refuses to record a capture whose report is incomplete: a driver that panicked mid-run prints a
// partial key=value block and exits non-zero, and without the `report_complete=1` check that is
// byte-indistinguishable from an arm that had nothing to say (agent-workflow §7). One such crash
// already happened while building this harness — a mangled spec file made `more.com` print
// `Invalid parameter` and the stale trajectory from the previous run was read as the new result,
// because the failure was observed through a `grep` that hid the exit code (§9).
//
// Process hygiene: a `pty29-*` census before and after the whole run. The absolute console-host
// count is deliberately NOT the gate — task 2.6 §6 measured it drifting on this machine for
// unrelated reasons. What is scoped to this leg is the `pty29-wedge` / `pty29-capture` count, plus
// each capture's own `teardown_outcome`.

import fs from "node:fs";
import path from "node:path";
import { spawnSync, execSync } from "node:child_process";
import { ARMS, CAPTURE, HERE, RUNS, specFor } from "./arms.mjs";

const RESULTS = path.join(HERE, "results");
const RUNDIR = path.join(RESULTS, "runs");
const SPECDIR = path.join(RESULTS, "specs");

function census() {
  // `tasklist` rather than PowerShell: it is the cheapest thing that names processes, and this is
  // called four times per run.
  const out = execSync("tasklist /fo csv /nh", { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 });
  const lines = out.split(/\r?\n/).filter(Boolean);
  const mine = lines.filter((l) => /pty29-(wedge|capture)/i.test(l));
  const hosts = lines.filter((l) => /^"(OpenConsole|conhost)\.exe"/i.test(l));
  return { mine: mine.length, hosts: hosts.length, mineLines: mine };
}

function main() {
  for (const d of [RESULTS, RUNDIR, SPECDIR]) fs.mkdirSync(d, { recursive: true });
  if (!fs.existsSync(CAPTURE)) {
    console.error(`missing ${CAPTURE} — run: cd pty29-probe && cargo build --release`);
    process.exit(2);
  }

  const before = census();
  console.log(`census before: pty29=${before.mine} console-hosts=${before.hosts}`);
  if (before.mine !== 0) {
    console.error(`ABORT: ${before.mine} pty29-* process(es) already running; a previous run leaked`);
    for (const l of before.mineLines) console.error(`  ${l}`);
    process.exit(2);
  }

  const index = { captured_at: new Date().toISOString(), runs: RUNS, arms: [], captures: [] };
  let failures = 0;

  for (const arm of ARMS) {
    index.arms.push({ name: arm.name, truth: arm.truth, wedge: arm.wedge, note: arm.note,
      program: arm.program, args: arm.args, input: arm.input });
    const specPath = path.join(SPECDIR, `${arm.name}.json`);
    fs.writeFileSync(specPath, JSON.stringify(specFor(arm), null, 2));

    for (let r = 1; r <= RUNS; r++) {
      const base = path.join(RUNDIR, `${arm.name}.r${r}`);
      const raw = `${base}.raw.bin`;
      const traj = `${base}.traj.json`;
      const rep = `${base}.report.txt`;
      const t0 = Date.now();
      const res = spawnSync(CAPTURE, [specPath, raw, traj], { encoding: "utf8" });
      const stdout = (res.stdout || "") + (res.stderr || "");
      fs.writeFileSync(rep, stdout);
      const ok = res.status === 0 && /(^|\n)report_complete=1/.test(stdout);
      const row = { arm: arm.name, run: r, exit: res.status, complete: ok,
        wall_ms: Date.now() - t0 };
      if (!ok) {
        failures++;
        console.log(`  ${arm.name} r${r}: FAILED exit=${res.status} (see ${rep})`);
      } else {
        const t = JSON.parse(fs.readFileSync(traj, "utf8"));
        row.tap_bytes = t.tap_bytes;
        row.post_bytes = t.post_bytes;
        row.dropped_bytes = t.dropped_bytes;
        row.grid_health_missed = t.grid_health_missed;
        row.subscriber_missed_prefix = t.subscriber_missed_prefix;
        row.teardown_outcome = t.teardown_outcome;
        console.log(
          `  ${arm.name.padEnd(16)} r${r}  bytes=${String(t.tap_bytes).padStart(6)}` +
          ` post=${String(t.post_bytes).padStart(5)} dropped=${t.dropped_bytes}` +
          ` missed=${t.grid_health_missed} ${t.teardown_outcome}`
        );
      }
      index.captures.push(row);
    }
  }

  const after = census();
  console.log(`census after:  pty29=${after.mine} console-hosts=${after.hosts}`);
  index.census = { before: { mine: before.mine, hosts: before.hosts },
    after: { mine: after.mine, hosts: after.hosts } };
  index.failures = failures;
  fs.writeFileSync(path.join(RESULTS, "index.json"), JSON.stringify(index, null, 2));

  if (after.mine !== 0) {
    console.error(`ABORT: ${after.mine} pty29-* process(es) survived teardown`);
    for (const l of after.mineLines) console.error(`  ${l}`);
    process.exit(2);
  }
  if (failures) {
    console.error(`${failures} capture(s) incomplete — results are NOT scoreable`);
    process.exit(2);
  }
  console.log(`OK: ${index.captures.length} captures, 0 incomplete, 0 leaked processes`);
}

main();
