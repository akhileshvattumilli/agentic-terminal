#!/usr/bin/env node
// Task 1.2 — RED assertion harness (retention + precision).
//
// Deviation from the roadmap's literal file path, flagged rather than silently taken:
// task 1.2 names `bench/harness/retention.rs`. That path is not in this track's ownership
// (fixture-impl owns only bench/{corpus,injected-errors,benign,tasks,pty-escapes}/) and
// `bench/harness/` does not exist as a registered cargo workspace member — creating a
// compiling Rust crate there would require editing the root Cargo.toml, a shared manifest
// this track must never touch (single-writer rule). This harness delivers the same
// acceptance criteria (100% marker retention + a computable precision number, red today,
// no detector present) as a standalone Node script instead, living inside this track's own
// directory. Reported to team-lead; not a silent substitution.
//
// Two assertions, both CI-style (non-zero exit on failure):
//   1. RETENTION: pipe every bench/injected-errors/*/ fixture (concatenated stdout+stderr)
//      through the REAL, currently-shipped `mfd shape` (crates/shape's P0 mechanical
//      head/tail backstop — the only shaping that exists before 1.4/1.4e are built) and
//      assert every marker in markers.json survives. This is expected to fail today: the
//      backstop is content-blind, so a marker landing in the truncated middle region (see
//      markers.json's "why_mid_is_at_risk") is genuinely dropped. That failure IS the
//      red state 1.2 is supposed to deliver — not a mock, the real current pipeline.
//   2. PRECISION: a placeholder naive keyword detector (`detectSuspectedErrors`, clearly
//      marked below) scans bench/benign/*/ fixtures for anything an agent might mistake for
//      an error. It is intentionally naive — 1.2's job is only to make the precision number
//      MEASURABLE, not to pass the >=95% bar. That bar is 1.4e's acceptance criterion; 1.4e
//      replaces `detectSuspectedErrors` with the real detector and the harness goes green
//      around it. Today it is expected to misfire (e.g. cargo-build-clean's real rustc
//      invocation contains the literal substring "error-format=json", a genuine
//      false-positive trap for any naive substring/regex detector).
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
const MFD = join(REPO_ROOT, "target", "release", "mfd.exe");
const INJECTED_DIR = HERE;
const BENIGN_DIR = join(REPO_ROOT, "bench", "benign");

function readFixtureText(dir) {
  const stdout = readFileSync(join(dir, "raw.stdout.txt"), "utf8");
  const stderr = readFileSync(join(dir, "raw.stderr.txt"), "utf8");
  return stdout + stderr;
}

function shape(rawText) {
  if (!existsSync(MFD)) {
    throw new Error(`mfd not built at ${MFD} — run: cargo build --release -p mfd`);
  }
  return execFileSync(MFD, ["shape"], { input: rawText, maxBuffer: 64 * 1024 * 1024 }).toString();
}

// --- Assertion 1: retention ---------------------------------------------------------

const markersManifest = JSON.parse(readFileSync(join(INJECTED_DIR, "markers.json"), "utf8"));

let retentionFailures = 0;
let retentionChecked = 0;
console.log("=== RETENTION (against the real, currently-shipped mfd shape backstop) ===");
for (const fx of markersManifest.fixtures) {
  const dir = join(INJECTED_DIR, fx.name);
  const raw = readFixtureText(dir);
  const shaped = shape(raw);
  for (const m of fx.markers) {
    retentionChecked++;
    const present = shaped.includes(m.text);
    if (!present) {
      retentionFailures++;
      console.error(`  FAIL  ${fx.name} [${m.position}]: marker dropped by shaping — "${m.text}"`);
    } else {
      console.log(`  ok    ${fx.name} [${m.position}]: retained`);
    }
  }
}
const retentionRate = (retentionChecked - retentionFailures) / retentionChecked;
console.log(`retention: ${retentionChecked - retentionFailures}/${retentionChecked} (${(retentionRate * 100).toFixed(1)}%)`);

// --- Assertion 2: precision (placeholder detector) ------------------------------------

// PLACEHOLDER — 1.4e replaces this wholesale with the real error-biased detector.
// Naive on purpose: substring/regex matching on words a real build/test log legitimately
// uses in non-error contexts (flag names, comments, doc text) is exactly the false-positive
// failure mode 1.4e has to beat >=95% precision against.
function detectSuspectedErrors(text) {
  const pattern = /\b(error|fail(ed|ure)?|panic(ked)?|exception)\b/i;
  return text.split("\n").some((line) => pattern.test(line));
}

const PRECISION_BAR = 0.95; // 1.4e's acceptance bar, checked here only to report distance, not to gate 1.2.

console.log("\n=== PRECISION (placeholder naive detector over the benign set) ===");
const benignNames = readdirSync(BENIGN_DIR, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name);

let falsePositives = 0;
for (const name of benignNames) {
  const dir = join(BENIGN_DIR, name);
  const raw = readFixtureText(dir);
  const flagged = detectSuspectedErrors(raw);
  if (flagged) falsePositives++;
  console.log(`  ${flagged ? "FLAGGED (false positive)" : "clean"}  ${name}`);
}
const precision = benignNames.length === 0 ? 1 : (benignNames.length - falsePositives) / benignNames.length;
console.log(`precision over benign set: ${(precision * 100).toFixed(1)}% (bar: ${(PRECISION_BAR * 100)}%, placeholder detector — not 1.4e's real one)`);

// --- Verdict ---------------------------------------------------------------------------

console.log("\n=== VERDICT ===");
let failed = false;
if (retentionFailures > 0) {
  console.error(`RETENTION: FAIL (${retentionFailures} marker(s) dropped) — expected today: no error-biased detector exists yet (1.4e), only the content-blind mechanical backstop (0.5/1.3).`);
  failed = true;
} else {
  console.log("RETENTION: PASS");
}
if (precision < PRECISION_BAR) {
  console.error(`PRECISION: FAIL (${(precision * 100).toFixed(1)}% < ${PRECISION_BAR * 100}%) — expected today: detectSuspectedErrors() is a placeholder, not 1.4e's real detector.`);
  failed = true;
} else {
  console.log("PRECISION: PASS");
}

if (failed) {
  console.error("\nHarness is RED, as required by task 1.2 (no detector present yet). 1.4e turns this green.");
  process.exit(1);
}
console.log("\nHarness is GREEN.");
