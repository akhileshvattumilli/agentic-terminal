#!/usr/bin/env node
// Task 1.9a — automatable verification runner.
//
// Usage:
//   node verify.mjs <task-name> setup             -> clones the pinned bundle to a fresh
//                                                      temp workdir, prints its path
//   node verify.mjs <task-name> verify <workdir>   -> runs the task's verify-command in
//                                                      <workdir>; exit code IS the oracle
//                                                      (no LLM judge, per roadmap 1.9b)
//   node verify.mjs <task-name> cleanup <workdir>  -> removes a workdir created by `setup`
//                                                      (setup does NOT auto-clean; temp
//                                                      dirs otherwise accumulate under
//                                                      the OS tmpdir across repeated runs)
//
// This is 1.9a's deliverable only: pinning + a runnable verification. Wiring N=5
// shaped-vs-raw trials per task is 1.9b's job (a separate, later task).
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { execFileSync, execSync } from "node:child_process";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";

const HERE = dirname(fileURLToPath(import.meta.url));
const manifest = JSON.parse(readFileSync(join(HERE, "manifest.json"), "utf8"));

const [taskName, mode, workdirArg] = process.argv.slice(2);
const task = manifest.tasks.find((t) => t.name === taskName);
if (!task) {
  console.error(`unknown task "${taskName}". Known: ${manifest.tasks.map((t) => t.name).join(", ")}`);
  process.exit(2);
}

if (mode === "setup") {
  const bundlePath = join(HERE, "..", "..", task.repo);
  const workdir = mkdtempSync(join(tmpdir(), `mfd-task-${task.name}-`));
  execFileSync("git", ["clone", "-q", bundlePath, workdir]);
  const head = execFileSync("git", ["rev-parse", "HEAD"], { cwd: workdir }).toString().trim();
  if (head !== task.commit) {
    console.error(`FAIL: cloned HEAD ${head} does not match pinned commit ${task.commit}`);
    process.exit(1);
  }
  console.log(workdir);
  process.exit(0);
}

if (mode === "verify") {
  if (!workdirArg) {
    console.error("verify mode requires a workdir argument (from `setup`)");
    process.exit(2);
  }
  try {
    execSync(task["verify-command"], { cwd: workdirArg, stdio: "inherit" });
    console.log(`PASS: ${task.name}`);
    process.exit(0);
  } catch (e) {
    console.error(`FAIL: ${task.name} (verify-command exited ${e.status})`);
    process.exit(1);
  }
}

if (mode === "cleanup") {
  if (!workdirArg) {
    console.error("cleanup mode requires a workdir argument (from `setup`)");
    process.exit(2);
  }
  rmSync(workdirArg, { recursive: true, force: true });
  console.log(`removed ${workdirArg}`);
  process.exit(0);
}

console.error("usage: node verify.mjs <task-name> setup|verify|cleanup [workdir]");
process.exit(2);
