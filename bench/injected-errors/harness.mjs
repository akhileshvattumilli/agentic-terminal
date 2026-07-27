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
// GREEN as of task 1.6. The harness itself is unchanged in what it asserts; what changed is that
// `mfd shape` now runs the composed 1.4a-e pipeline instead of the P0 content-blind head/tail
// backstop. Retention went 7/9 -> 9/9 (exit 1 -> 0) on that one wiring change, exactly as the
// pre-1.6 failure text below predicted it would.
//
// Two assertions, both CI-style (non-zero exit on failure):
//   1. RETENTION: pipe every bench/injected-errors/*/ fixture (concatenated stdout+stderr)
//      through the REAL, currently-shipped `mfd shape` and assert every marker in markers.json
//      survives. The mid-payload markers are the load-bearing ones: the P0 backstop dropped them
//      because it never looked at what it was cutting (see markers.json's "why_mid_is_at_risk"),
//      and error-biased truncation is what keeps them.
//   2. BENIGN FALSE POSITIVES: the real 1.4e detector, invoked as `mfd detect`, scans every line
//      of every bench/benign/*/ fixture. The bar is zero flagged lines. 1.2 shipped a placeholder
//      here and reported a fixture-level ratio it called "precision"; 1.4e replaced the detector,
//      and the hardening pass replaced the metric — see the long note above that section for why
//      the old number was neither precision nor usefully quantized.
import { readFileSync, readdirSync, existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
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

// ONE detector, called over the wire.
//
// This used to be a 165-line MANUAL PORT of crates/shape/src/stages/detector.rs's sixteen rules
// into JavaScript. 1.4e took that route because both alternatives were outside its single-writer
// scope: an `mfd detect` subcommand meant editing crates/mfd, and driving both sides off one
// pattern table meant adding `regex` to crates/shape's frozen 1.3f manifest. The port was guarded
// numerically rather than structurally - detector.rs's own tests asserted the same verdicts over
// the same fixtures, and both sides' flagged-line counts were recorded in results-1.4e.md, so
// divergence showed up as disagreeing numbers. That guard could *detect* drift; it could not
// prevent it, and every rule change had to be made twice and correctly twice.
//
// Task 1.6 owns crates/mfd and the composed path, so it took the subcommand route: `mfd detect`
// reads stdin and prints the 1-based line numbers the REAL detector flags. The frozen manifest is
// untouched and there is now exactly one implementation.
//
// Equivalence was VERIFIED before the port was deleted, not asserted: `--dump-flagged` under the
// old port and under `mfd detect` produce identical output on all nine fixtures -
//   cargo-test-long   16  [17, 127, 237, 249, 251, 253, 254, 259, 261, 262, 266, 268, 269, 274, 279, 287]
//   jest-test-long    12  [1, 11, 121, 231, 243, 245, 260, 262, 277, 279, 294, 295]
//   docker-build-fail  2  [30, 43]
//   git-fail           1  [1]
//   (the five bench/benign fixtures: 0 each)
// - so this is a swap of implementation, not of behaviour. Note the comparison was made with the
// Rust side already carrying 1.6's R2 indent fix, which is why that fix is invisible here: it
// removes false positives on indented source, and no fixture in the corpus contains one.
//
// Line numbering matches the split below: `mfd detect` splits on LF keeping the terminator, which
// yields no empty final element, exactly like `split("\n")` with a trailing empty popped.

function flaggedLines(text) {
  if (!existsSync(MFD)) {
    throw new Error(`mfd not built at ${MFD} - run: cargo build --release -p mfd`);
  }
  const out = execFileSync(MFD, ["detect"], { input: text, maxBuffer: 64 * 1024 * 1024 }).toString();
  return out.split("\n").filter((x) => x !== "").map(Number);
}

// Lines as the fixtures count them, for the denominators below.
function fixtureLines(text) {
  const lines = text.split("\n");
  if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
  return lines;
}

// --- Flagged-line dump -------------------------------------------------------------------
//
// `node harness.mjs --dump-flagged` prints the exact line numbers the detector flags in every
// fixture. It was the diff tool for the two-implementation drift guard; with one implementation
// left it is a plain inspection aid, and the record above of what those numbers were when the JS
// port was retired is what makes a later change visible.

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
    const idx = flaggedLines(readFixtureText(join(base, name)));
    console.log(`${name}\t${idx.length}\t[${idx.join(", ")}]`);
  }
  process.exit(0);
}

// --- Assertion 1: retention ---------------------------------------------------------

const markersManifest = JSON.parse(readFileSync(join(INJECTED_DIR, "markers.json"), "utf8"));

let retentionFailures = 0;
let retentionChecked = 0;
console.log("=== RETENTION (against the real, currently-shipped mfd shape pipeline) ===");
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

// --- Assertion 1b: retention through the SHIPPING path -----------------------------------
//
// Why this exists, and why it does not replace the numbers above.
//
// Assertion 1 pipes fixtures through `mfd shape`, which has no command context and therefore runs
// under ShapeProfile::Generic (200 lines / 16 KiB). That is a real and useful measurement of the
// shaper. It is NOT a measurement of what ships: in production the profile comes from
// `tool_input.command` via task 1.5, and three of the four fixtures sit under their real profile's
// threshold and are never shaped at all. Scoring those as "retained" would be counting passthrough
// as evidence about retention, which it is not — a marker survives trivially when nothing is cut.
//
// So this half drives `mfd hook post` with each fixture's actual `source-command` from
// markers.json (the command that genuinely produced the capture, not a stand-in), letting the real
// profile selection apply, and reports the two sets side by side. A fixture that is passthrough
// under its profile is reported as PASSTHROUGH and excluded from the ratio rather than inflating
// it.
//
// Markers in a fixture that IS shaped are asserted exactly as in assertion 1 — a drop there is a
// genuine retention failure under the shipping configuration and fails the harness.
//
// ONE THING THIS MODE STILL OVERSTATES, and cannot fix from here. It invokes `mfd hook post`
// directly, which bypasses Claude Code's hook-matcher predicate. The shipped registration matches
// Bash(cargo *), Bash(docker *), Bash(git *) and Bash(npm *) — and Bash(npm *) does NOT match
// `npx jest`. So for the jest fixture the real shipping path fires no hook at all, and even a
// PASSTHROUGH line here is more generous than production. That gap is an open decision in the §12
// gate memo, not something this harness or crates/mfd/src/hook/profile.rs can close.

// The committed envelope for a run, or null if the hook wrote none.
//
// This is the ONLY way to tell passthrough from fail-open. Both produce empty stdout and exit 0
// (`main.rs` fail-open is a silent no-op by design, and execFileSync does not throw on 0), so a run
// where the hook errored on every fixture printed exactly the same PASSTHROUGH lines and the same
// NO EVIDENCE verdict as a run where it worked. Confirmed by forcing MFD_TEST_ERROR=1. That number
// goes into the gate memo, so it has to be earned rather than inferred from silence.
//
// `post.rs` commits the envelope BEFORE it decides whether to emit a replacement, so a committed
// envelope with a matching bytes_raw proves the hook read this payload and reached a decision.
function committedEnvelope(home) {
  const buf = join(home, "buf");
  if (!existsSync(buf)) return null;
  for (const entry of readdirSync(buf, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const meta = join(buf, entry.name, "meta.json");
    if (existsSync(meta)) return JSON.parse(readFileSync(meta, "utf8"));
  }
  return null;
}

// -> { status: "shaped", reply } | { status: "passthrough" } | { status: "error", detail }
function runHookPost(command, stdoutText) {
  if (!existsSync(MFD)) {
    throw new Error(`mfd not built at ${MFD} - run: cargo build --release -p mfd`);
  }
  const payload = {
    session_id: "s",
    transcript_path: "t",
    cwd: REPO_ROOT,
    hook_event_name: "PostToolUse",
    tool_name: "Bash",
    tool_input: { command },
    tool_response: {
      stdout: stdoutText,
      stderr: "",
      interrupted: false,
      isImage: false,
      noOutputExpected: false,
    },
    tool_use_id: "toolu_harness",
    duration_ms: 1234,
  };
  const home = mkdtempSync(join(tmpdir(), "mfd-harness-"));
  try {
    const out = execFileSync(MFD, ["hook", "post"], {
      input: JSON.stringify(payload),
      maxBuffer: 64 * 1024 * 1024,
      env: { ...process.env, MANIFOLD_HOME: home },
    }).toString();

    const env = committedEnvelope(home);
    const expected = Buffer.byteLength(stdoutText, "utf8");
    if (env === null) {
      return { status: "error", detail: "the hook committed no envelope - it failed open" };
    }
    if (env.bytes_raw !== expected) {
      return {
        status: "error",
        detail: `envelope bytes_raw=${env.bytes_raw}, expected ${expected} - the hook did not read this payload`,
      };
    }
    if (out.trim() === "") return { status: "passthrough" };
    return {
      status: "shaped",
      reply: JSON.parse(out).hookSpecificOutput.updatedToolOutput.stdout,
    };
  } finally {
    // One temp home per fixture per run, and nothing else removes them.
    rmSync(home, { recursive: true, force: true });
  }
}

console.log("\n=== RETENTION THROUGH THE SHIPPING PATH (mfd hook post, real profile) ===");
// Printed, not just commented: the gate memo quotes this block, and driving the hook directly
// bypasses Claude Code's own matcher. The shipped registration matches Bash(cargo *),
// Bash(docker *), Bash(git *) and Bash(npm *) - and Bash(npm *) does NOT match `npx jest`, so for
// that fixture the real path fires no hook at all. Even a PASSTHROUGH line below is therefore more
// generous than production.
console.log(
  "  CAVEAT: this drives `mfd hook post` directly and BYPASSES the hook-matcher predicate.",
);
console.log(
  "  The shipped registration does not match every command below (e.g. Bash(npm *) misses `npx`),",
);
console.log(
  "  so these results are an UPPER BOUND on what ships. Open decision in the §12 gate memo.",
);
let hookChecked = 0;
let hookFailures = 0;
let hookErrors = 0;
let hookPassthroughFixtures = 0;
let hookPassthroughMarkers = 0;
for (const fx of markersManifest.fixtures) {
  const raw = readFixtureText(join(INJECTED_DIR, fx.name));
  const command = fx["source-command"];
  const result = runHookPost(command, raw);

  if (result.status === "error") {
    hookErrors++;
    console.error(`  ERROR        ${fx.name}: ${result.detail}`);
    console.error(`               command: ${command}`);
    continue;
  }
  if (result.status === "passthrough") {
    hookPassthroughFixtures++;
    hookPassthroughMarkers += fx.markers.length;
    console.log(
      `  PASSTHROUGH  ${fx.name} (${fx.markers.length} marker(s) NOT SCORED) - under its profile's` +
        ` threshold, nothing was shaped`,
    );
    console.log(`               command: ${command}`);
    continue;
  }
  console.log(`  shaped       ${fx.name}: ${raw.length} -> ${result.reply.length} B`);
  console.log(`               command: ${command}`);
  for (const m of fx.markers) {
    hookChecked++;
    if (result.reply.includes(m.text)) {
      console.log(`    ok    [${m.position}]: retained`);
    } else {
      hookFailures++;
      console.error(`    FAIL  [${m.position}]: marker dropped by shaping - "${m.text}"`);
    }
  }
}
const hookTotal = markersManifest.fixtures.reduce((n, f) => n + f.markers.length, 0);
console.log(
  `shipping-path retention: ${hookChecked - hookFailures}/${hookChecked} scored` +
    ` (${hookPassthroughMarkers}/${hookTotal} markers in ${hookPassthroughFixtures} passthrough` +
    ` fixture(s) not scored - passthrough is not retention evidence` +
    (hookErrors > 0 ? `; ${hookErrors} fixture(s) ERRORED` : "") +
    `)`,
);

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
  const text = readFixtureText(join(BENIGN_DIR, name));
  const lines = fixtureLines(text);
  const hits = flaggedLines(text);
  benignLines += lines.length;
  falsePositiveLines += hits.length;
  if (hits.length > 0) falsePositiveFixtures++;
  const verdict = hits.length === 0 ? "clean" : `${hits.length} FALSE POSITIVE(S) at line(s) ${hits.join(", ")}`;
  console.log(`  ${verdict}  ${name} (${lines.length} lines)`);
}
console.log(
  `false positives: ${falsePositiveLines} / ${benignLines} benign lines` +
    ` (${falsePositiveFixtures} / ${benignNames.length} fixtures) — bar: 0`,
);

// --- Verdict ---------------------------------------------------------------------------

console.log("\n=== VERDICT ===");
let failed = false;
if (retentionFailures > 0) {
  console.error(`RETENTION: FAIL (${retentionFailures} marker(s) dropped) — THIS IS A REGRESSION.`);
  console.error(
    "  This was red before task 1.6 for a known reason: cmd_shape called the P0 content-blind",
  );
  console.error(
    "  head/tail backstop, so a marker in the middle of a long run was cut without being read.",
  );
  console.error(
    "  1.6 composed the pipeline and it went 9/9. A drop here now means error-biased truncation",
  );
  console.error(
    "  stopped funding a detected region, or the detector stopped flagging it — not a wiring gap.",
  );
  console.error(
    "  `node harness.mjs --dump-flagged` shows which lines the detector still finds.",
  );
  failed = true;
} else {
  console.log("RETENTION: PASS");
}
if (hookErrors > 0) {
  console.error(
    `SHIPPING-PATH RETENTION: INVALID (${hookErrors} fixture(s) errored) — the hook failed open, so`,
  );
  console.error(
    "  every PASSTHROUGH above is unproven. A measurement from a broken run is not a result.",
  );
  failed = true;
} else if (hookFailures > 0) {
  console.error(
    `SHIPPING-PATH RETENTION: FAIL (${hookFailures} marker(s) dropped under the real profile)`,
  );
  failed = true;
} else if (hookChecked === 0) {
  console.error(
    "SHIPPING-PATH RETENTION: NO EVIDENCE — every fixture was passthrough under its own profile,",
  );
  console.error(
    "  so this half measured nothing. Not scored as a pass. The corpus needs a fixture that is",
  );
  console.error("  genuinely over its profile's threshold before this can say anything.");
} else {
  console.log(
    `SHIPPING-PATH RETENTION: PASS (${hookChecked} marker(s) scored, ${hookPassthroughMarkers} not scored)`,
  );
}
if (falsePositiveLines > 0) {
  console.error(`BENIGN FALSE POSITIVES: FAIL (${falsePositiveLines} flagged benign line(s); bar is 0)`);
  failed = true;
} else {
  console.log("BENIGN FALSE POSITIVES: PASS (0 flagged)");
}

if (failed) {
  console.error("\nHarness is RED.");
  process.exit(1);
}
// The last line is what a skim or a CI badge reads, so it carries the qualifier rather than
// letting "GREEN" stand for three assertions when one of them measured nothing.
const shippingNote =
  hookErrors > 0
    ? " (shipping-path retention: INVALID)"
    : hookChecked === 0
      ? " (shipping-path retention: NO EVIDENCE)"
      : "";
console.log(`\nHarness is GREEN${shippingNote}.`);
