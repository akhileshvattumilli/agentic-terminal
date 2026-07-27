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

// 1.4e — the real detector. This replaces 1.2's naive placeholder.
//
// SOURCE OF TRUTH: crates/shape/src/stages/detector.rs. The rules below are a MANUAL PORT of
// its twelve rules (R1-R12, same numbering and order), not a shared table, and that is a
// deliberate compromise rather than an oversight. Two routes to a single source of truth were
// available and both were out of 1.4e's single-writer scope: exposing the detector through an
// `mfd detect` subcommand means editing crates/mfd (owned elsewhere), and driving both sides
// off one pattern table means adding the `regex` crate to crates/shape's frozen 1.3f manifest.
// The drift guard is numeric instead of structural: detector.rs's tests assert the same
// verdicts over the same fixtures, and both sides' flagged-line counts are recorded in
// bench/injected-errors/results-1.4e.md, so a divergence shows up as disagreeing numbers.
// 1.6 should collapse this to one implementation once it owns the composed path.
//
// The design rule the port has to carry across is deny-by-default: every match is anchored to a
// position (start of the trimmed line, or a specific shape like a non-zero digit run before a
// counted word), never a bare keyword. The benign set is what forces this — a clean cargo build
// puts "--error-format=json" on every rustc line, and the git-log fixture's commit subject reads
// "kill-switch, fail-open". Both flag under 1.2's placeholder and neither flags here.

const WORD_CHAR = /[A-Za-z0-9_]/;
const bodyOf = (line) => line.replace(/[\r\n]+$/, "").replace(/^[ \t]+/, "");
const notWordAt = (s, i) => i >= s.length || !WORD_CHAR.test(s[i]);

const COUNT_RE = /(?<![A-Za-z0-9_.-])(\d+) (failed|failures|failure|errors|error)(?![A-Za-z0-9_])/gi;

function isErrorLine(line) {
  const b = bodyOf(line);
  if (b === "") return false;

  // R1 — a severity keyword introducing the line: `error:`, `error[E0308]:`, `fatal:`, `ERROR:`.
  if (/^(error|fatal|panic|warning|exception|failure)[:[]/i.test(b)) return true;

  // R2 — uppercase-only FAIL/FAILED banner (jest's `FAIL ./x.test.js`). Lowercase "fail" is
  // ordinary English and is deliberately not matched here.
  if (/^FAIL(ED)?/.test(b) && notWordAt(b, b.startsWith("FAILED") ? 6 : 4)) return true;

  // R3 — libtest's per-test announcement and its trailing verdict.
  if (/^test /i.test(b) || /^test result:/i.test(b)) {
    if (b.includes("... FAILED") || b.includes("result: FAILED")) return true;
  }

  // R4 — a NON-ZERO count of failures. This is what separates the benign
  // "test result: ok. 0 passed; 0 failed" from "Tests: 3 failed, 237 passed".
  COUNT_RE.lastIndex = 0;
  for (const m of b.matchAll(COUNT_RE)) {
    if (/[1-9]/.test(m[1])) return true;
  }

  // R5 — a test runner's failure glyph where a checkmark would otherwise be.
  if (/^[×●✗✘✕] /.test(b)) return true;

  // R6 — panics and tracebacks.
  if (
    b.includes("panicked at") ||
    /^Traceback \(most recent call last\)/i.test(b) ||
    /^Exception in thread/i.test(b) ||
    /^Caused by:/i.test(b) ||
    /^stack backtrace:/i.test(b)
  ) {
    return true;
  }

  // R7 — assertion failures.
  if (
    (b.includes("assertion") && b.includes("failed")) ||
    /^AssertionError/i.test(b) ||
    b.includes("expect(received)")
  ) {
    return true;
  }

  // R8 — libtest's failure-detail scaffolding.
  if (b.toLowerCase() === "failures:" || (b.startsWith("---- ") && b.endsWith(" ----"))) return true;

  // R9 — a typed exception introducing the line: `ValueError: ...`, `IOException: ...`.
  const colon = b.indexOf(":");
  if (colon > 0 && b[colon + 1] === " ") {
    const name = b.slice(0, colon);
    if (/^[A-Za-z0-9_.]+$/.test(name) && /(Error|Exception)$/.test(name)) return true;
  }

  // R10 — the `file:line:col: error:` position prefix shared by gcc/clang/rustc/linters, and
  // MSVC's `error C2065:` form.
  if (
    b.includes(": error:") ||
    b.includes(": warning:") ||
    b.includes(": error C") ||
    b.includes(": fatal error")
  ) {
    return true;
  }

  // R11 — BuildKit failure text that is not introduced by `ERROR:`.
  if (b.includes("failed to solve") || b.includes("did not complete successfully")) return true;

  // R12 — shell-level failures common inside zero-exit wrapper scripts.
  if (b.includes("command not found") || /^Permission denied/i.test(b)) return true;

  return false;
}

function detectSuspectedErrors(text) {
  return text.split("\n").some(isErrorLine);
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
