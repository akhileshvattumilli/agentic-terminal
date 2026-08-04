#!/usr/bin/env node
// Task 2.6 — the pin. `score.mjs` recomputes marker retention, so it must be shown to agree with
// `bench/injected-errors/harness.mjs`, which is the authority and which this leg may not modify.
//
//   node pin.mjs
//
// HOW, and why it is done this way. The original harness is 1,777 lines of adjudication whose
// scoring cannot be imported — it is a script, not a module. Re-implementing its adjudication would
// be the predict-don't-read sin at scale. So instead the ORIGINAL harness is run, unmodified, twice:
//
//   pipe arm — a `git clone` of this worktree at HEAD, untouched. Reproduces the project's own
//              documented standing invariant (`retention: 6/10`).
//   pty  arm — the same clone with every `bench/injected-errors/*` and `bench/benign/*` fixture's
//              `raw.stdout.txt` replaced by that fixture's committed PTY capture and `raw.stderr.txt`
//              emptied. A PTY has one channel, so putting the whole region in stdout makes the
//              harness's own `stdout + stderr` concatenation reproduce the captured stream exactly.
//
// CLONES, NOT `cp -r`, and not the live worktree: a copied worktree's `.git` file points back at the
// shared repository admin directory (agent-workflow §2). Scratch paths carry the `pty26-` prefix.
//
// What is asserted: for the PIPE arm, every marker verdict `score.mjs` produced must equal the
// original harness's verdict for the same marker. That is the pin — if the two disagree about the
// baseline, every PTY comparison built on `score.mjs` is void. The PTY arm's numbers are reported
// alongside for the record but are not the pin; there is no second authority to check them against.
import { readFileSync, writeFileSync, existsSync, readdirSync, rmSync, mkdirSync, copyFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";
import { randomBytes } from "node:crypto";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
const ARM = "narrow";

function sh(cmd, args, cwd) {
  return execFileSync(cmd, args, { cwd, maxBuffer: 64 * 1024 * 1024 }).toString();
}

function runHarness(dir) {
  try {
    return { exit: 0, out: sh(process.execPath, [join(dir, "bench", "injected-errors", "harness.mjs")], dir) };
  } catch (e) {
    return { exit: e.status ?? -1, out: (e.stdout?.toString() ?? "") + (e.stderr?.toString() ?? "") };
  }
}

// The original harness's per-marker verdicts, parsed out of its generic-half section. Anchored on
// the exact prefixes it prints, and the caller asserts the parse found something — a regex that
// silently matches nothing would make the two sides "agree" perfectly.
function parseMarkers(out) {
  const verdicts = new Map();
  for (const line of out.split(/\r?\n/)) {
    let m = /^ {2}ok {11}(\S+) \[([^\]]+)\]: retained/.exec(line);
    if (m) { verdicts.set(`${m[1]}/${m[2]}`, true); continue; }
    m = /^ {2}FAIL {9}(\S+) \[([^\]]+)\]: marker dropped by shaping/.exec(line);
    if (m) { verdicts.set(`${m[1]}/${m[2]}`, false); }
  }
  return verdicts;
}

const retentionLine = (out) => (out.split(/\r?\n/).find((l) => l.startsWith("retention: ")) ?? "ABSENT").trim();
const fpLine = (out) => (out.split(/\r?\n/).find((l) => l.startsWith("false positives:")) ?? "ABSENT").trim();

function main() {
  const verdictPath = join(HERE, "results", `verdict-${ARM}.json`);
  if (!existsSync(verdictPath)) throw new Error(`run score.mjs --arm ${ARM} first (${verdictPath} missing)`);
  const mine = JSON.parse(readFileSync(verdictPath, "utf8"));

  const base = join(tmpdir(), `pty26-pin-${randomBytes(4).toString("hex")}`);
  mkdirSync(base, { recursive: true });
  const clones = { pipe: join(base, "pipe"), pty: join(base, "pty") };
  const results = {};

  try {
    for (const [arm, dir] of Object.entries(clones)) {
      sh("git", ["clone", "-q", REPO_ROOT, dir]);
      mkdirSync(join(dir, "target", "release"), { recursive: true });
      // The binary under test is the one this leg measured with. Rebuilding inside the clone would
      // measure a different build for no benefit.
      copyFileSync(join(REPO_ROOT, "target", "release", "mfd.exe"), join(dir, "target", "release", "mfd.exe"));

      if (arm === "pty") {
        let swapped = 0;
        for (const group of ["injected-errors", "benign"]) {
          for (const d of readdirSync(join(REPO_ROOT, "bench", group), { withFileTypes: true })) {
            if (!d.isDirectory()) continue;
            const region = join(HERE, "results", "captures", ARM, `${d.name}.region.txt`);
            if (!existsSync(region)) continue;
            writeFileSync(join(dir, "bench", group, d.name, "raw.stdout.txt"), readFileSync(region));
            writeFileSync(join(dir, "bench", group, d.name, "raw.stderr.txt"), Buffer.alloc(0));
            swapped++;
          }
        }
        // Proving the swap landed, before the harness runs. An unswapped PTY clone is a second copy
        // of the pipe arm and would agree with it perfectly — the exact shape of a vacuous pass.
        if (swapped !== 12) throw new Error(`expected to swap 12 fixtures, swapped ${swapped}`);
        const a = readFileSync(join(dir, "bench", "injected-errors", "cargo-test-long", "raw.stdout.txt"));
        const b = readFileSync(join(REPO_ROOT, "bench", "injected-errors", "cargo-test-long", "raw.stdout.txt"));
        if (a.equals(b)) throw new Error("the PTY clone's fixtures are identical to the repo's — the swap did not land");
      }
      results[arm] = runHarness(dir);
    }
  } finally {
    rmSync(base, { recursive: true, force: true });
  }

  console.log("=== PIN — the project's own harness (bench/injected-errors/harness.mjs), unmodified ===");
  for (const arm of ["pipe", "pty"]) {
    console.log(`  ${arm.padEnd(4)} arm: exit ${results[arm].exit} | ${retentionLine(results[arm].out)}`);
    console.log(`             ${fpLine(results[arm].out)}`);
  }

  const theirs = parseMarkers(results.pipe.out);
  if (theirs.size === 0) {
    console.error("\nthe harness's per-marker lines did not parse — the pin cannot mean anything");
    process.exit(2);
  }

  console.log(`\n=== AGREEMENT ON THE PIPE ARM (${theirs.size} marker verdict(s) the original scored) ===`);
  console.log("  marker                                     | harness.mjs | score.mjs | agree");
  let disagreements = 0;
  let compared = 0;
  for (const [key, theirVerdict] of theirs) {
    const [fixture, position] = key.split("/");
    const row = mine.retention.find((r) => r.fixture === fixture && String(r.marker) === position);
    if (!row) {
      console.error(`  ${key.padEnd(42)} | ${String(theirVerdict).padStart(11)} | ABSENT    | NO`);
      disagreements++;
      continue;
    }
    compared++;
    const agree = row.inPipeOut === theirVerdict;
    if (!agree) disagreements++;
    console.log(
      `  ${key.padEnd(42)} | ${String(theirVerdict).padStart(11)} | ${String(row.inPipeOut).padStart(9)} | ${agree ? "yes" : "NO"}`,
    );
  }
  if (compared === 0) {
    console.error("\nnothing was compared — void, not agreement");
    process.exit(2);
  }
  console.log(`\n${compared - disagreements}/${compared} verdict(s) agree.`);
  if (disagreements > 0) {
    console.error("PIN: FAIL — score.mjs and the project's harness disagree about the pipe-arm baseline.");
    process.exit(1);
  }
  console.log("PIN: PASS — score.mjs reproduces the authority's pipe-arm verdicts marker for marker.");
}

main();
