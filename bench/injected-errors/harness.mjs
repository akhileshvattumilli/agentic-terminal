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
//   2. BENIGN FALSE POSITIVES: the real 1.4e detector (ported below) scans every line of every
//      bench/benign/*/ fixture. The bar is zero flagged lines. 1.2 shipped a placeholder here and
//      reported a fixture-level ratio it called "precision"; 1.4e replaced the detector, and the
//      hardening pass replaced the metric — see the long note above that section for why the old
//      number was neither precision nor usefully quantized.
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

// --- The detector -----------------------------------------------------------------------

// 1.4e — the real detector. This replaces 1.2's naive placeholder.
//
// SOURCE OF TRUTH: crates/shape/src/stages/detector.rs. The rules below are a MANUAL PORT of
// its sixteen rules (R1-R16, same numbering and order), not a shared table, and that is a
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

// R4's counted word must END ITS CLAUSE — `3 failed,` is a tally, `3 errors in parser` is prose.
const COUNT_RE = /(?<![A-Za-z0-9_.-])(\d+) (failed|failures|failure|errors|error)(?=$|[,;.)\]}!:])/gi;
const EXIT_LEADS = [/exit code/i, /exit status/i, /exited with status/i, /exited with code/i];

// R2 — what may trail an uppercase FAIL token and still leave it *terminal*. Excludes quotes,
// brackets, braces, `;`, `,`, `|` and `/`: those turn a failure report into a mention of one
// inside JSON, SQL, an enum, a table or a path.
const FAIL_TRAILING_DECORATION = /^[ \t.!=\-*#]*$/;
const FAIL_TOKENS = [
  ["FAILURES", false],
  ["FAILURE", false],
  ["FAILED", true],
  ["FAIL", true],
];

// Whether `kw` occurs in `b` as a whole token at a position that REPORTS a failure: banner (starts
// the line, FAIL/FAILED only), labelled (followed by `:`), or terminal (preceded by whitespace,
// followed by nothing but decoration).
function failTokenReports(b, kw, bannerOk) {
  let from = 0;
  for (;;) {
    const at = b.indexOf(kw, from);
    if (at < 0) return false;
    from = at + 1;
    const before = at > 0 ? b[at - 1] : null;
    const after = b.slice(at + kw.length);
    if ((before !== null && WORD_CHAR.test(before)) || (after.length > 0 && WORD_CHAR.test(after[0]))) {
      continue; // not a whole token
    }
    const leadIsSpace = before === null || before === " " || before === "\t";
    if (
      (bannerOk && before === null) ||
      after[0] === ":" ||
      (leadIsSpace && FAIL_TRAILING_DECORATION.test(after))
    ) {
      return true;
    }
  }
}

// A number at `at`, after one optional `:`/`=` and any spaces, that is present and non-zero.
function nonzeroNumberAt(s, at) {
  let i = at;
  if (s[i] === ":" || s[i] === "=") i++;
  while (s[i] === " " || s[i] === "\t") i++;
  const start = i;
  while (i < s.length && s[i] >= "0" && s[i] <= "9") i++;
  return i > start && /[1-9]/.test(s.slice(start, i));
}

function isErrorLine(line) {
  const b = bodyOf(line);
  if (b === "") return false;

  // R1 — a severity keyword introducing the line: `error:`, `error[E0308]:`, `fatal:`, `ERROR:`.
  // `exception` is NOT in the list: `Exception: this section is optional` is ordinary English, and
  // every genuinely typed exception carries a qualifier and is caught by R9.
  if (/^(error|fatal|panic|warning|failure)[:[]/i.test(b)) return true;

  // R2 — the FAIL family, at a position that REPORTS a failure rather than merely naming one:
  // banner (`FAIL\tpkg`), labelled (`--- FAIL: TestX`) or terminal (`Build FAILED.`,
  // `[INFO] BUILD FAILURE`, `====== FAILURES ======`). A token-anywhere scan fires on ten shapes
  // that `grep`/`cat`/`--help` produce — see bench/benign/grep-source-clean. Plus dotnet's
  // capitalized `Failed …` at line start. Lowercase "fail" is ordinary English and never matches.
  for (const [kw, bannerOk] of FAIL_TOKENS) {
    if (failTokenReports(b, kw, bannerOk)) return true;
  }
  if (/^Failed(?![A-Za-z0-9_])/.test(b)) return true;

  // R3 — libtest's per-test announcement and its trailing verdict.
  if (/^test /i.test(b) || /^test result:/i.test(b)) {
    if (b.includes("... FAILED") || b.includes("result: FAILED")) return true;
  }

  // R4 — a NON-ZERO count of failures that ENDS ITS CLAUSE. The non-zero part separates the benign
  // "test result: ok. 0 passed; 0 failed" from "Tests: 3 failed, 237 passed"; the clause-terminator
  // part separates both from prose like "found 12 errors last release" and "3 errors in parser".
  COUNT_RE.lastIndex = 0;
  for (const m of b.matchAll(COUNT_RE)) {
    if (/[1-9]/.test(m[1])) return true;
  }

  // R5 — a test runner's failure glyph where a checkmark would otherwise be, `❌` included.
  if (/^[×●✗✘✕❌] /.test(b)) return true;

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

  // R9 — a typed exception introducing the line: `ValueError: ...`, `IOException: ...`. The name
  // must carry a qualifier in front of the suffix; a bare `Exception: ...` is English.
  const colon = b.indexOf(":");
  if (colon > 0 && b[colon + 1] === " ") {
    const name = b.slice(0, colon);
    if (/^[A-Za-z0-9_.]+$/.test(name)) {
      for (const sfx of ["Error", "Exception"]) {
        if (name.endsWith(sfx) && name.length > sfx.length) return true;
      }
    }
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

  // R13 — a bracketed severity tag introducing the line (Maven, Gradle, most Java/CI loggers).
  if (/^\[(ERROR|FATAL|SEVERE|CRITICAL)\]/i.test(b)) return true;

  // R14 — a tool name prefixing the severity: `npm ERR! code ELIFECYCLE`, `npm error …`.
  if (/(?<![A-Za-z0-9_])ERR!(?![A-Za-z0-9_])/.test(b)) return true;
  if (/^(npm|pnpm|yarn) error /i.test(b)) return true;

  // R15 — an echoed NON-ZERO exit status, make's error line, or a fatal signal.
  for (const re of EXIT_LEADS) {
    const m = re.exec(b);
    if (m && nonzeroNumberAt(b, m.index + m[0].length)) return true;
  }
  // `rc=` must start a token, and "start" means whitespace: the looser non-word test fired on the
  // version string `v1.2.3-rc=1`.
  const rc = /(?:^|(?<=[ \t]))rc=/i.exec(b);
  if (rc && nonzeroNumberAt(b, rc.index + 3)) return true;
  if (b.includes(": *** ") || b.includes("Segmentation fault") || b.includes("core dumped")) {
    return true;
  }

  // R16 — linter per-problem lines: ESLint's `12:5  error  …` and ruff/flake8's `path:1:1: F401 …`.
  if (/^\d+:\d+[ \t]+(error|warning)[ \t]/i.test(b)) return true;
  if (/:\d+:\d+: [A-Z]{1,5}\d{1,5} /.test(b)) return true;

  return false;
}

// --- Drift guard -----------------------------------------------------------------------
//
// `node harness.mjs --dump-flagged` prints the exact line numbers this port flags in every
// fixture. crates/shape/src/stages/detector.rs's rules can be dumped the same way, and the two
// lists diffed. The port is manual (see the note above), so "the two implementations agree" has to
// be a checkable claim rather than an asserted one; this is what makes it checkable.
if (process.argv.includes("--dump-flagged")) {
  const fixtures = [
    [INJECTED_DIR, "cargo-test-long"],
    [INJECTED_DIR, "jest-test-long"],
    [INJECTED_DIR, "docker-build-fail"],
    [INJECTED_DIR, "git-fail"],
    [BENIGN_DIR, "cargo-build-clean"],
    [BENIGN_DIR, "cargo-test-all-pass"],
    [BENIGN_DIR, "git-log-clean"],
    [BENIGN_DIR, "npm-install-clean"],
    [BENIGN_DIR, "grep-source-clean"],
  ];
  for (const [base, name] of fixtures) {
    const lines = readFixtureText(join(base, name)).split("\n");
    if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
    const idx = [];
    lines.forEach((l, i) => {
      if (isErrorLine(l)) idx.push(i + 1);
    });
    console.log(`${name}\t${idx.length}\t[${idx.join(", ")}]`);
  }
  process.exit(0);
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

// --- Assertion 2: benign false positives ----------------------------------------------
//
// NOT "precision". 1.2 reported (fixtures - flagged fixtures) / fixtures and called it precision;
// it is neither. Precision is TP/(TP+FP), and the benign set has no error content by construction,
// so TP is 0 always and the ratio is undefined. What that formula actually computed is
// SPECIFICITY, and over four fixtures it quantized in 25-point steps, which made ">=95%" reachable
// only at exactly 100%.
//
// The headline here is therefore the LINE-LEVEL false-positive count, which has a real denominator
// (every line of every benign fixture) and a real bar (zero). The fixture-level figure is still
// printed, as context, under its correct name.
//
// RECALL IS UNMEASURED, here and everywhere else in 1.4e. There is no labelled corpus of error
// lines to divide by: the injected-errors fixtures assert that specific known markers survive, not
// what fraction of all error lines a detector finds. Nothing in this harness should be read as a
// recall number.

console.log("\n=== BENIGN FALSE POSITIVES (line level, over bench/benign) ===");
const benignNames = readdirSync(BENIGN_DIR, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name);

let benignLines = 0;
let falsePositiveLines = 0;
let falsePositiveFixtures = 0;
for (const name of benignNames) {
  const lines = readFixtureText(join(BENIGN_DIR, name)).split("\n");
  if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
  const hits = lines.filter((l) => isErrorLine(l));
  benignLines += lines.length;
  falsePositiveLines += hits.length;
  if (hits.length > 0) falsePositiveFixtures++;
  console.log(`  ${hits.length === 0 ? "clean" : `${hits.length} FALSE POSITIVE(S)`}  ${name} (${lines.length} lines)`);
}
console.log(
  `false positives: ${falsePositiveLines} / ${benignLines} benign lines` +
    ` (${falsePositiveFixtures} / ${benignNames.length} fixtures) — bar: 0`,
);

// --- Verdict ---------------------------------------------------------------------------

console.log("\n=== VERDICT ===");
let failed = false;
if (retentionFailures > 0) {
  console.error(
    `RETENTION: FAIL (${retentionFailures} marker(s) dropped) — EXPECTED, AND NOT A DETECTOR RESULT.`,
  );
  console.error(
    "  This half drives the shipped `mfd shape` binary, whose cmd_shape still calls shape::shape —",
  );
  console.error(
    "  the P0 content-blind head/tail backstop. stages::truncate is not on that path until task 1.6",
  );
  console.error(
    "  composes the pipeline (a one-line change in crates/shape/src/lib.rs, outside 1.4e's files).",
  );
  console.error(
    "  The stage-level tests in crates/shape/src/stages/truncate.rs prove these same markers are",
  );
  console.error(
    "  retained. PENDING 1.6 PIPELINE WIRING — do not read this as a detector or truncation failure.",
  );
  failed = true;
} else {
  console.log("RETENTION: PASS");
}
if (falsePositiveLines > 0) {
  console.error(`BENIGN FALSE POSITIVES: FAIL (${falsePositiveLines} flagged benign line(s); bar is 0)`);
  failed = true;
} else {
  console.log("BENIGN FALSE POSITIVES: PASS (0 flagged)");
}

if (failed) {
  console.error("\nHarness is RED. The only red half is retention, and it stays red until 1.6.");
  process.exit(1);
}
console.log("\nHarness is GREEN.");
