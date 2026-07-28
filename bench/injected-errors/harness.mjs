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
// Those 1.6-era figures are left as written because they are history, but the DENOMINATOR has since
// been corrected: 3 of those 9 markers are in fixtures under the Generic thresholds and were never
// at risk of being cut, so "9/9" was 6/6 at risk plus 3 passthrough. The ratio now counts only
// at-risk markers and names the rest. See the reconciliation note printed under it.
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

// The exit code the capture really produced, which decides WHICH EVENT the fixture can occur under.
//
// Parsed strictly and never defaulted. A missing or unreadable `exit-code.txt` throws rather than
// falling back to 0, because 0 is the permissive answer here: it routes the fixture to PostToolUse,
// where it gets shaped and scored. Defaulting would let a fixture with no recorded exit code earn
// retention credit from the absence of a file — the same shape of error as reading passthrough as
// retention.
function fixtureExitCode(dir) {
  const path = join(dir, "exit-code.txt");
  if (!existsSync(path)) {
    throw new Error(`${path} is missing — every fixture must record the exit code it captured`);
  }
  const text = readFileSync(path, "utf8").trim();
  if (!/^-?\d+$/.test(text)) {
    throw new Error(`${path} is not an integer exit code: ${JSON.stringify(text)}`);
  }
  return Number(text);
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
    [INJECTED_DIR, "cargo-test-workspace-long"],
    [INJECTED_DIR, "cargo-test-workspace-single-mid"],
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

// MANIFEST vs DISK, both directions (gap 21d).
//
// Both loops below are driven by `markersManifest.fixtures`, so a fixture directory sitting on disk
// with no manifest entry is invisible to the entire harness: no ERROR, no NOT SCORED line, no hint
// that anything was skipped. Someone adding a fixture and forgetting the manifest entry would read a
// clean run as "my fixture passed". The reverse — a manifest entry whose directory is gone — throws
// on `readFileSync` today, but it is asserted here too so the diagnosis arrives as a sentence rather
// than as an ENOENT stack.
//
// The two lists are asserted NON-EMPTY before they are compared, and that is not defensive
// padding: two empty sets agree perfectly. A `readdirSync` pointed at the wrong directory, or a
// manifest that failed to parse into an array, would make this check report clean for exactly the
// reason it should have failed — an empty result and a broken instrument looking identical, one
// instrument over.
const fixtureDirsOnDisk = readdirSync(INJECTED_DIR, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name);
const manifestFixtureNames = markersManifest.fixtures.map((f) => f.name);
if (fixtureDirsOnDisk.length === 0) {
  throw new Error(`no fixture directories under ${INJECTED_DIR} — the disk cross-check cannot mean anything`);
}
if (manifestFixtureNames.length === 0) {
  throw new Error("markers.json lists no fixtures — the disk cross-check cannot mean anything");
}
let manifestMismatches = 0;
for (const name of fixtureDirsOnDisk.filter((n) => !manifestFixtureNames.includes(n))) {
  manifestMismatches++;
  console.error(
    `  ERROR        ${name}/ exists on disk but has no markers.json entry — both halves below are` +
      ` manifest-driven, so it would be scanned by neither and reported by neither`,
  );
}
for (const name of manifestFixtureNames.filter((n) => !fixtureDirsOnDisk.includes(n))) {
  manifestMismatches++;
  console.error(`  ERROR        markers.json lists ${name}, but ${join(INJECTED_DIR, name)} is not a directory`);
}

// LIVENESS, same discipline as the shipping-path half's `committedEnvelope` check.
//
// Without this, assertion 1 read a verdict out of an absence with nothing proving the mechanism ran.
// The dangerous direction is not the FAIL, it is the `ok`: if `mfd shape` ever passed a payload
// through unchanged — a broken eligibility gate, a stage bailing early — every marker would be
// present and every line would print `ok`, and the harness would report 100% retention for a
// pipeline that did nothing. Identical output to a genuine pass.
//
// `mfd shape` has no envelope to read, so the proof is the eligibility gate itself, computed here
// from the fixture rather than asked of the thing under test: under `ShapeProfile::Generic`
// (200 lines / 16 KiB — `mfd shape` has no command context) a payload over either threshold MUST
// come back changed, and one under both MUST come back byte-identical. Either surprise means the
// run is not measuring what it claims and the number below is void.
//
// THE SAME GATE DECIDES WHAT MAY BE SCORED, and that is a change to a number this project has been
// quoting. Read the reconciliation note under the ratio below before comparing to an older figure.
//
// A marker that was never at risk of being cut cannot be evidence that cutting preserved it.
// `docker-build-fail` (45 lines / 2,231 B) and `git-fail` (1 line / 105 B) are UNDER both Generic
// thresholds, so `mfd shape` returns them untouched and their markers survive trivially. Counting
// that as retention is the same defect the shipping-path half already refuses to commit when it
// prints PASSTHROUGH and INELIGIBLE — one instrument over. So they are excluded from the ratio and
// NAMED immediately beneath it, in the same shape, rather than silently dropped.
// These three mirror `ShapeOpts::for_profile(ShapeProfile::Generic)`. They are literals here because
// this is JS and the profile lives in Rust — so they are PINNED, IN BOTH DIRECTIONS, by
// `crates/mfd/tests/pipeline_1_6.rs::the_generic_profile_still_matches_what_the_harness_hardcodes`.
//
// "In both directions" is the part that had to be fixed rather than described (gap 21b). That test
// used to compare `ShapeOpts::for_profile` against Rust-side COPIES of the literals below and never
// opened this file, so this comment's earlier claim that it "fails if any of the three moves" held
// for Rust-side moves only. The realistic failure it did not cover: task 1.9b retunes `opts.rs`, the
// pin fails, and the implementer updates the failing test's own literals — the natural reading of
// "the pin" — while these three go stale and this harness silently starts scoring the wrong
// fixtures. The test now REGEXES these literals out of this file, so there is nowhere else to edit.
//
// Worth knowing WHY that pin matters more than the usual "don't hardcode" reflex: Generic does not
// set its own thresholds. `ShapeProfile::Generic => ShapeOpts { profile, ..base }` (`opts.rs:152`)
// inherits them from `ShapeOpts::default()`, which is also the fallback for every other profile's
// unspecified fields AND the home of `max_shaped_bytes` — the value task 1.9b is scheduled to
// retune. Someone changing `Default` for an unrelated reason moves Generic's eligibility without
// ever reading the word "Generic". That usually trips the liveness check loudly, but a retune that
// leaves all fixtures on the same side of the new threshold produces no signal at all and this half
// goes quietly vacuous.
const GENERIC_LINE_THRESHOLD = 200;
const GENERIC_BYTE_THRESHOLD = 16 * 1024;
const GENERIC_MAX_SHAPED_BYTES = 2048;

// Every profile's thresholds, keyed by `ShapeProfile::as_str()`, mirroring `ShapeOpts::for_profile`
// (`crates/shape/src/opts.rs`). PINNED IN BOTH DIRECTIONS by
// `crates/mfd/tests/pipeline_1_6.rs::the_profile_table_still_matches_what_the_harness_hardcodes`,
// which regexes this table out of this file and compares it against `ShapeOpts::for_profile` for
// every variant of the enum — so neither a Rust-side retune nor an edit to the test can drift from
// it, and a newly added profile fails the test until it appears here.
//
// The Generic half above needs only Generic's numbers. This table exists for the SHIPPING half,
// which runs each fixture under its real profile and therefore has to know that profile's
// thresholds before it can judge whether a PASSTHROUGH was legitimate. That is gap 21: without
// these numbers the shipping half read "the hook emitted nothing" as "under its profile's
// threshold, nothing was shaped" — for a 450-line fixture against a 400-line threshold.
//
// `maxShaped` is here for the same reason the Generic half carries GENERIC_MAX_SHAPED_BYTES: it is
// the size a shaped reply is aiming at, and the shipping guard needs it to tell a dead shaper from
// a payload no shaper could improve on. See that guard for what it does with it.
const PROFILE_THRESHOLDS = {
  "package-manager-install": { lines: 200, bytes: 16 * 1024, maxShaped: 2048 },
  "container-build": { lines: 120, bytes: 8 * 1024, maxShaped: 2048 },
  "test-runner-failure": { lines: 400, bytes: 20 * 1024, maxShaped: 2048 },
  "vcs-log": { lines: 120, bytes: 8 * 1024, maxShaped: 2048 },
  "compiler-build-verbose": { lines: 200, bytes: 16 * 1024, maxShaped: 2048 },
  "generic-noisy-other": { lines: 200, bytes: 16 * 1024, maxShaped: 2048 },
  "generic": { lines: 200, bytes: 16 * 1024, maxShaped: 2048 },
};

// `truncate`'s `MIN_LINES`. A payload of fewer than this many lines passes through truncation BY
// DESIGN, at any size, and both halves below have to know it or they report that design as a dead
// stage (gap 21c). Used by the Generic half's NOT SCORED branch and by the shipping-path liveness
// guard; see either for the full reasoning.
//
// PINNED IN BOTH DIRECTIONS against the product constant it mirrors —
// `crates/mfd/tests/pipeline_1_6.rs::truncates_min_lines_still_matches_what_the_harness_hardcodes`
// regexes `const MIN_LINES: usize` out of `crates/shape/src/stages/truncate.rs` and this literal out
// of here, so neither side can move alone. It is private to that module and stays private; the test
// reads the source rather than the symbol.
//
// This constant is why the pin is not optional, and the failure is this leg's own defect one constant
// over. LOWERED (3 -> 2): the exemption below stays `>= 3`, so a dead shaper on a TWO-LINE
// over-threshold payload — exactly the fixture class gap 21c anticipates someone adding — is exempted
// and printed as "passthrough is by design". RAISED (3 -> 5): a legitimately unshaped 3-or-4-line
// payload false-ERRORs the half to INVALID with a misdirecting message. Both directions are silent
// without the pin.
const MIN_LINES = 3;

// EXPECTED ADJUDICATION, recorded per fixture in markers.json and verified EVERY run in BOTH
// directions. This is the repo's proven pattern — markers.json's `profile` field, a claim stated in
// data and checked against reality rather than trusted — applied to the one property the gates below
// could not protect.
//
// # The hole this closes, measured
//
// The zero-scored gates only fire when a half adjudicates NOTHING. Add ONE fixture a dead binary can
// still score and both gates fall silent, while the fixtures that carry the real detection quietly
// change class. Measured on a clone of ba06faa: pristine corpus plus a single 250-identical-line
// fixture (13,500 B, Generic-eligible by line count, which dedup alone collapses to ~253 B — under
// the budget, so a DEAD `fit_to_budget` still shapes it and it is still scored) gave
//   healthy -> retention 7/11, RETENTION: FAIL, bare exit 1, Harness is RED
//   dead    -> retention 1/1 (100.0%), RETENTION: PASS, SHIPPING-PATH: PASS, bare exit 0, GREEN
// Two causes compose: the workspace fixtures' honest 4-marker FAIL moves to NOT ATTRIBUTABLE under a
// dead stage (erasing what makes today's run RED), and one scored fixture anywhere sets
// `retentionChecked`/`hookChecked` above zero (silencing both gates). Latent only because today's
// corpus has no dead-scorable fixture; armed silently by anyone who adds a collapsible one.
//
// # Why per-fixture expectation, and not more machinery
//
// A class change on a fixture is the FIRST observable symptom of a dead stage, and it needs no
// post-compression reconstruction to detect — only a record of where each fixture is supposed to land.
// A legitimately collapsing fixture stays green by being recorded as expected-unattributable; it is
// only a mismatch that fails.
//
// SILENT ON MATCH, deliberately: a clean run must print exactly what it printed before this existed.
const GENERIC_ADJUDICATIONS = ["scored", "min-lines", "under-threshold", "nothing-to-cut", "not-attributable"];
const SHIPPING_ADJUDICATIONS = ["scored", "passthrough", "not-attributable", "ineligible"];
// Recorded when a half reported the fixture as an instrument failure. NOT legal as an EXPECTATION —
// nobody may silence a liveness failure by declaring it expected.
const ADJ_GENERIC_ERROR = "liveness-error";
const ADJ_SHIPPING_ERROR = "instrument-error";

const genericAdjudication = new Map();
const shippingAdjudication = new Map();

// One fixture, one door, per half. Recording twice means a branch fell through into another, which the
// conservation assert would also catch by count but this names by fixture.
function recordAdjudication(map, fx, klass, half) {
  if (map.has(fx.name)) {
    throw new Error(
      `${fx.name}: ${half} adjudication recorded twice (${map.get(fx.name)} then ${klass}) - a fixture` +
        ` must leave the loop through exactly one door`,
    );
  }
  map.set(fx.name, klass);
}

// The claim markers.json makes for one fixture on one half. Throwing on absent/unknown is deliberate:
// the permissive alternatives (default to "scored", or skip the check) would let a fixture escape the
// pin through a missing field, which is the defect this whole section exists to close.
function expectedAdjudication(fx, half, legal) {
  const rec = fx["expected-adjudication"];
  if (rec === undefined || typeof rec !== "object") {
    throw new Error(
      `${fx.name}: markers.json has no "expected-adjudication" object. Every fixture must record where` +
        ` it is supposed to land on each half, or a dead stage can move it without anything noticing`,
    );
  }
  const klass = rec[half];
  if (!legal.includes(klass)) {
    throw new Error(
      `${fx.name}: expected-adjudication.${half} is ${JSON.stringify(klass)}, which is not one of` +
        ` ${legal.join(" / ")}. Note the instrument-failure classes are deliberately NOT legal here -` +
        ` an expectation may not be used to declare a liveness failure acceptable`,
    );
  }
  return klass;
}


// What each `decline_reason` says about the BODY BUDGET — the only thing this harness needs out of
// the vocabulary, and the thing it could never compute for itself.
//
// STATED IN DATA, VERIFIED AGAINST THE REAL PRODUCT BY A TEST. That is markers.json's `profile`
// field's shape, which is the one member of this family nobody has ever had to fix, and it is
// deliberately copied here:
// `crates/mfd/tests/pipeline_1_6.rs::the_decline_reason_vocabulary_still_matches_what_the_harness_hardcodes`
// parses `mod decline` out of `post.rs` and this table out of this file and requires them equal in
// BOTH directions — so a reason the product adds fails a Rust test until it appears here with a
// verdict, and a reason listed here that the product does not emit fails too. There is no
// default-to-permissive path, because a reason silently defaulting to "benign" is exactly how a dead
// stage would get laundered again.
//
// # Why this replaced a threshold predicate, and why no threshold predicate could have worked
//
// The question is always "did TRUNCATION do its job", and truncation's job is bounded by the budget
// left for the shaped body: the profile's budget MINUS the pointer header reserved out of it. The
// header carries the `tool_use_id` twice, so that boundary MOVES WITH THE LENGTH OF AN ID — a fact no
// predicate over `(rawLines, rawBytes, thresholds)` can represent. Measured: the count of payload
// sizes that slipped through a `rawBytes <= maxShaped` exemption swung 155 -> 1 on id length alone.
//
// So the product measures `body.len()` against that budget and says which side it fell on. Whether
// that is ATTRIBUTABLE to truncation is a second question, and the first revision of this table got it
// wrong in a way that false-ERRORed healthy binaries. Four words:
//
//  * "within" — the text that reached framing respected the budget available to it, so truncation
//    either had nothing to cut or had already cut it. Benign for TRUNCATION liveness. It says nothing
//    about the compression stages, and this file does not pretend otherwise (see the passthrough
//    branch).
//  * "over-attributable" — over the budget, AND `shape()` returned the input byte for byte. That
//    second half is what makes it attributable: if NO stage changed a byte then the buffer `truncate`
//    was handed is the raw payload, so this file's own `rawLines` and eligibility facts really do
//    describe what truncate saw. Under those conditions the only legitimate refusals are the
//    eligibility gate and MIN_LINES, both of which this file can evaluate.
//  * "over-unattributable" — over the budget, but some stage DID change bytes, so the buffer truncate
//    was handed is not the raw payload and this file cannot know its line count. NOT an error and NOT
//    proof of health: see the not-scored branch for the coverage this genuinely gives up.
//  * "no-shaping-path" — `PostToolUseFailure`, where `updatedToolOutput` is ignored and there was
//    never a reply to withhold. It cannot legitimately appear on a PostToolUse passthrough, so
//    meeting it there is itself an error rather than a benign case.
//
// # The two false premises this replaced, both MEASURED on a healthy binary
//
// The previous revision said "over" had "exactly one way that happens on a healthy binary: truncate
// refuses to cut fewer than MIN_LINES lines". Both halves were wrong.
//
// (A) THE ELIGIBILITY GATE SHORT-CIRCUITS BEFORE `fit_to_budget` EXISTS. `shape()` returns
//     byte-identical output when `is_eligible` is false (`crates/shape/src/lib.rs:87-88`, gate
//     `:123`) — truncation is never consulted at all. So an INELIGIBLE payload that happens to be
//     larger than the body budget emits `unchanged_over_budget` on a perfectly healthy binary.
//     Measured: docker-build-fail's bytes as an exit-0 fixture (2,231 B / 45 lines, container-build,
//     under BOTH its thresholds, over the ~1,918 B body budget) produced a liveness ERROR and
//     SHIPPING-PATH RETENTION: INVALID. The base tip handled that fixture correctly, so this was a
//     regression, not a gap. The affected band is every profile's (body_budget, thresholds] range.
//
// (B) MIN_LINES IS COUNTED ON THE POST-COMPRESSION BUFFER, NOT THE RAW PAYLOAD. `fit_to_budget` hands
//     `truncate` the buffer the compression stages produced and zeroes its thresholds, and
//     `truncate.rs:157` counts the lines of what it is handed. So a payload with plenty of raw lines
//     can arrive at truncate with fewer than MIN_LINES and be legitimately refused. Measured: five
//     identical 3,000 B lines — dedup collapses them below MIN_LINES, truncate declines, and a healthy
//     binary emits `reply_over_budget` at rawLines=5, which the old split ERRORed on.
//
// Mechanism (B) is why "over" had to split rather than merely gain an eligibility term: for a reason
// whose bytes changed, NO fact available in this file bounds the line count truncate actually saw.
// Reconstructing it would mean reimplementing dedup and monotonic in JS, which is the predict-don't-
// read defect this leg exists to remove, one stage deeper.
const DECLINE_REASON_BODY_BUDGET = {
  unchanged_within_budget: "within",
  unchanged_over_budget: "over-attributable",
  not_smaller_body_within_budget: "within",
  not_smaller_body_over_budget: "over-unattributable",
  reply_over_budget: "over-unattributable",
  event_append_only: "no-shaping-path",
};

// The profile markers.json claims for a fixture, and its thresholds.
//
// The claim is not taken on trust: `every_fixture_profile_matches_the_real_classifier` asserts
// `hook::profile::profile_of(source-command)` really does return this class for every entry, so a
// wrong claim here fails a Rust test rather than quietly relaxing the guard below. Throwing on a
// missing or unknown profile is deliberate — the permissive alternative (fall back to Generic, or
// skip the check) would let a fixture earn a legitimate-looking PASSTHROUGH out of a missing field,
// which is the same defect this whole section exists to close.
function profileThresholds(fx) {
  const name = fx.profile;
  if (typeof name !== "string") {
    throw new Error(
      `${fx.name}: markers.json has no "profile" field — the shipping half cannot tell a legitimate` +
        ` passthrough from a dead shaper without knowing which profile's thresholds applied`,
    );
  }
  const th = PROFILE_THRESHOLDS[name];
  if (th === undefined) {
    throw new Error(
      `${fx.name}: markers.json claims profile ${JSON.stringify(name)}, which is not in` +
        ` PROFILE_THRESHOLDS — add it there (and the Rust pin will check the numbers)`,
    );
  }
  return th;
}

function genericEligible(raw) {
  return Buffer.byteLength(raw, "utf8") > GENERIC_BYTE_THRESHOLD
    || fixtureLines(raw).length > GENERIC_LINE_THRESHOLD;
}

let retentionFailures = 0;
let retentionChecked = 0;
let livenessErrors = 0;
// Fixtures whose markers were actually scored. Counted per FIXTURE, not per marker: `retentionChecked`
// counts markers and so cannot be reconciled against a fixture list. This is the third term of the
// conservation assert below.
let scoredFixtures = 0;
// `{ fx, klass }` per not-scored fixture, where `klass` is the branch's own condition spelled out. The
// label rides WITH the fixture rather than in a second array, so the aggregate and the verdict below
// cannot describe a group they were not told about — see the push site for the spoof that made a
// parallel array the wrong shape.
const notScored = [];
console.log("=== RETENTION (against the real, currently-shipped mfd shape pipeline) ===");
for (const fx of markersManifest.fixtures) {
  const dir = join(INJECTED_DIR, fx.name);
  const raw = readFixtureText(dir);
  const shaped = shape(raw);

  const eligible = genericEligible(raw);
  const changed = shaped !== raw;
  const rawLineCount = fixtureLines(raw).length;
  // MIN_LINES, taken out of the way of BOTH liveness checks below (gap 21c).
  //
  // Neither of them is true for this class, and both fail in a misdirecting direction. `truncate`'s
  // `MIN_LINES = 3` refuses to cut a one- or two-line payload at any size — pinned by
  // `a_single_enormous_line_still_passes_through_unshaped` — so an ELIGIBLE payload of fewer than
  // three lines legitimately comes back either byte-identical or changed only by ansi/CR handling and
  // still far over budget (the budget check would false-ERROR with "TRUNCATION did not run", for
  // behaviour that is deliberate and pinned), taking this whole half to INVALID.
  //
  // NOT SCORED rather than exempted-and-scored, because the same sentence already used for the
  // under-threshold fixtures applies unchanged: truncation cannot cut this payload, so a marker
  // surviving it is passthrough and not retention evidence.
  //
  // Latent today — no fixture in the corpus is in this class, so nothing here changes any current
  // number. It is written now because the day someone adds the fixture that covers that known gap is
  // the day this half would go INVALID for the wrong reason.
  // ONE expression decides both the branch AND the label carried into the summaries, deliberately.
  //
  // The first version kept a second array and pushed to it inside this branch. That works and it is
  // wrong: deleting the one push starved the label while `notScored` stayed populated, so the
  // aggregate and the verdict silently reverted to "under both Generic thresholds" about a fixture
  // that is over it — the exact falsehood this branch exists to prevent, restored by removing a line
  // that looked like bookkeeping. Measured, spoofing that push out: the verdict flipped straight back
  // to the false wording with nothing complaining.
  //
  // Binding the label to the predicate removes the failure instead of detecting it: the `klass`
  // string each branch pushes is the branch's own condition spelled out, so mutating one moves the
  // branch taken and the label together. **What that does NOT do is stop the push itself being
  // forgotten**, which is what an earlier version of this comment overclaimed as "there is no second
  // place to forget" — the FIRST place is still forgettable, and deleting a push here makes a fixture
  // vanish from every count while the run still exits 0. The conservation assert after this loop is
  // what closes that, and it is the reason the claim had to be narrowed rather than repeated.
  if (eligible && rawLineCount < MIN_LINES) {
    notScored.push({ fx, klass: "min-lines" });
    recordAdjudication(genericAdjudication, fx, "min-lines", "Generic");
    console.log(
      `  NOT SCORED   ${fx.name} (${fx.markers.length} marker(s)) - ${rawLineCount} line(s) is` +
        ` under truncate's MIN_LINES (${MIN_LINES}), which refuses to cut at any size, so`,
    );
    console.log("               surviving here is passthrough by design, not retention");
    continue;
  }
  // ONLY the direction the eligibility gate actually guarantees (MEDIUM-2).
  //
  // This was `eligible !== changed`, which asserts an equivalence the product does not promise and
  // never did. `crates/shape/src/lib.rs` guarantees one implication: BELOW the gate nothing runs and
  // `raw` comes back unchanged. So `!eligible && changed` really is a broken gate and is reported.
  // The converse is false BY DESIGN and is pinned as correct behaviour by
  // `above_threshold_but_incompressible_is_still_passthrough`: an eligible payload that no stage can
  // improve legitimately comes back byte-identical, because `fit_to_budget` early-returns on anything
  // already inside the budget and the compression stages have nothing to collapse.
  //
  // Measured false-ERRORs from the old form, on a healthy binary: 250 distinct short lines at 1,880 B
  // and at 2,000 B — over the 200-line threshold, under the 2,048 B budget — each took this half to
  // INVALID and pointed the reader at the shaper. The `eligible && !changed` case is not dropped; it
  // moves to the budget check below, which catches the dangerous half of it (a payload OVER budget
  // coming back unchanged), and then to a NOT SCORED branch for the benign half.
  //
  // NOTE, and it is a deviation from the brief worth stating plainly: this half drives `mfd shape`,
  // which writes no envelope, so there is no `decline_reason` to read here — the reason field lives on
  // the store record and only the shipping half gets one. Making `mfd shape` emit one means editing
  // `crates/mfd/src/main.rs`, which is outside this leg's file ownership. What this check reads
  // instead is the product's OUTPUT (below), not a prediction of its decision, which is the same shift
  // in kind; but it is a weaker instrument than the shipping half's and should not be mistaken for the
  // same fix.
  if (!eligible && changed) {
    livenessErrors++;
    recordAdjudication(genericAdjudication, fx, ADJ_GENERIC_ERROR, "Generic");
    console.error(
      `  ERROR        ${fx.name}: shaping is ineligible but altered the payload — below its own` +
        ` eligibility gate no stage may run, so the markers below prove nothing either way`,
    );
    continue;
  }
  // TRUNCATION liveness, and the `changed` test above is NOT a substitute for it.
  //
  // `shaped !== raw` proves SOME stage altered the bytes. It does not prove the stage that drops
  // content ran. `ansi`, `progress`, `dedup` and `monotonic` all run before `fit_to_budget` and all
  // alter every eligible fixture in this corpus — the workspace fixture goes 450 lines -> 368 on
  // dedup alone. So a shaper whose TRUNCATION is dead still passes the `changed` test on every
  // fixture, every marker survives, and this half reports 100% retention with both known-RED
  // fixtures flipped green. Measured, not hypothesised: with a one-line early return in
  // `fit_to_budget` the harness printed `retention: 10/10 (100.0%) … RETENTION: PASS … GREEN, exit 0`.
  //
  // The budget is the property only truncation can deliver, so it is what gets asserted. Not
  // contrived: `fit_to_budget`'s own early return is `if buf.len() <= budget { return buf.to_vec(); }`,
  // and a comparison bug there — `raw_len` for `budget`, or an inverted test — reproduces it exactly.
  //
  // ELIGIBILITY-GATED, and that is load-bearing rather than tidiness: `docker-build-fail` is 2,231 B,
  // legitimately passes through untouched, and is therefore legitimately OVER the 2,048 B budget. An
  // ungated version would false-ERROR on it and this whole half would read INVALID.
  //
  // ATTRIBUTABILITY-SPLIT TOO, the same treatment the shipping half carries, adapted to what this half
  // can actually observe — it has no envelope, but it does have the output bytes.
  //
  //  * BYTE-IDENTICAL output means no stage changed anything, so the buffer `truncate` was handed is
  //    this payload and `rawLineCount` describes what it saw. Eligible, over budget, and at or past
  //    MIN_LINES (the exempt branch above already took anything under it) has no legitimate
  //    explanation: ATTRIBUTABLE, and an ERROR.
  //  * CHANGED BYTES means the line count truncate was handed CANNOT BE KNOWN from here, and
  //    `truncate.rs:157` counts MIN_LINES on what it is handed. Note the weaker claim: it does not mean
  //    the count differs — an SGR-only strip changes bytes and hands truncate the same 130 lines — only
  //    that nothing here can establish it. A payload CAN arrive already collapsed below the floor and be
  //    refused legitimately (five identical 3,000 B lines dedup to fewer than three), which on a HEALTHY
  //    binary this check used to report as "TRUNCATION did not run". Measured, and a false failure.
  //    NOT ATTRIBUTABLE: not scored, never an ERROR.
  if (eligible && Buffer.byteLength(shaped, "utf8") > GENERIC_MAX_SHAPED_BYTES) {
    if (changed) {
      notScored.push({ fx, klass: "not-attributable" });
      recordAdjudication(genericAdjudication, fx, "not-attributable", "Generic");
      console.log(
        `  NOT ATTRIBUTABLE  ${fx.name} (${fx.markers.length} marker(s) NOT SCORED) - eligible and shaped to` +
          ` ${Buffer.byteLength(shaped, "utf8")} B against the ${GENERIC_MAX_SHAPED_BYTES} B budget, but bytes`,
      );
      console.log(
        `               changed, so the line count truncate was handed cannot be known from here.` +
          " A compression collapse",
      );
      console.log(
        "               below MIN_LINES and a dead truncation stage are indistinguishable from here —" +
          " neither evidence of",
      );
      console.log(
        "               health nor a reported failure. The zero-scored gate below is what stops this" +
          " reading as a pass.",
      );
      continue;
    }
    // The arm's own precondition, stated where the arm is rather than enforced ~80 lines up by the
    // MIN_LINES exempt branch. The sentence below asserts truncate saw THESE lines and declines only
    // below MIN_LINES; if a payload under that floor ever reached here the sentence would be false, so
    // the impossible combination aborts instead of printing. This is 80ebaee's fix applied to the half
    // that still had the non-local dependency.
    if (rawLineCount < MIN_LINES) {
      throw new Error(
        `${fx.name}: reached the Generic budget ERROR with ${rawLineCount} line(s), under MIN_LINES` +
          ` (${MIN_LINES}). The exempt branch above should have taken it — truncate declines below that`+
          ` floor at any size, so this is a legitimate refusal about to be reported as a dead stage`,
      );
    }
    livenessErrors++;
    recordAdjudication(genericAdjudication, fx, ADJ_GENERIC_ERROR, "Generic");
    console.error(
      `  ERROR        ${fx.name}: eligible, but shaped to ${Buffer.byteLength(shaped, "utf8")} B against a` +
        ` ${GENERIC_MAX_SHAPED_BYTES} B budget — and NOT ONE BYTE changed, so truncate saw these` +
        ` ${rawLineCount} lines`,
    );
    console.error(
      "               and refuses to cut only below MIN_LINES: TRUNCATION did not run, so every marker" +
        " below would survive",
    );
    console.error("               for the wrong reason");
    continue;
  }
  if (!eligible) {
    notScored.push({ fx, klass: "under-threshold" });
    recordAdjudication(genericAdjudication, fx, "under-threshold", "Generic");
    console.log(
      `  NOT SCORED   ${fx.name} (${fx.markers.length} marker(s)) - ${rawLineCount} lines /` +
        ` ${Buffer.byteLength(raw, "utf8")} B is under BOTH Generic thresholds` +
        ` (${GENERIC_LINE_THRESHOLD} lines / ${GENERIC_BYTE_THRESHOLD} B), so nothing was cut and`,
    );
    console.log("               surviving here is passthrough, not retention");
    continue;
  }
  // The benign half of `eligible && !changed`, which the old equivalence check turned into an ERROR.
  //
  // Reaching here means: eligible, at or past MIN_LINES, byte-identical output, and — from the budget
  // check above, which is what makes this branch's claim earned rather than assumed — inside the
  // 2,048 B budget. `fit_to_budget` early-returns on exactly that condition, so TRUNCATION had nothing
  // to cut. Legitimate, and NOT retention evidence: a marker survives trivially when nothing was
  // removed. Scoring it would be the same defect the two branches above exist to avoid, one case over.
  //
  // WHAT IS NOT CLAIMED, and the wording was corrected for exactly this. The first version said
  // "incompressible, so no stage had anything to remove" — which concludes STAGE HEALTH from the
  // absence of a change, the §7 error. Byte-identical output is equally consistent with a healthy
  // pipeline that found nothing to collapse and with dead compression stages on a payload a healthy one
  // WOULD have changed. This branch cannot tell those apart and no longer pretends to.
  //
  // THE COVERAGE THAT COSTS, recorded because narrowing the old check bought it: a fixture that is
  // eligible, inside the body budget, and genuinely COMPRESSIBLE, run against dead compression stages,
  // is now undetected by this half — the old `eligible !== changed` check would have flagged it (for
  // the wrong stated reason, and while false-ERRORing healthy binaries, which is why it had to go).
  //
  // BOTH HALVES OF THAT PARENTHESIS ARE CHECKABLE FROM HERE, which is why the sentence can stand
  // without anyone's word for it. The old check was `eligible !== changed`, so an eligible fixture
  // that came back unchanged tripped it — that is the form of the expression, readable above in the
  // MEDIUM-2 note, not a claim about a run. The false-ERROR half is a measurement, reproducible in
  // one command against this tree's release binary: six identical 2,999-character lines, 18,000 B,
  // eligible under Generic on bytes alone; `mfd shape` returns 3,059 B — dedup collapses the six
  // into one line plus its recovery marker — so the bytes CHANGED and the output is over the 2,048 B
  // budget. Healthy binary, nothing wrong with it, and the pre-split budget check (`eligible &&
  // shaped > budget`, before attributability gated it) ERRORs. Today that payload lands in the NOT
  // ATTRIBUTABLE branch below instead, which is the trade this narrowing bought.
  //
  // Buying the lost coverage back needs a canary fixture whose bytes a
  // healthy pipeline MUST change; that is an owner decision and is routed, not taken here.
  if (!changed) {
    notScored.push({ fx, klass: "nothing-to-cut" });
    recordAdjudication(genericAdjudication, fx, "nothing-to-cut", "Generic");
    console.log(
      `  NOT SCORED   ${fx.name} (${fx.markers.length} marker(s)) - ${rawLineCount} lines /` +
        ` ${Buffer.byteLength(raw, "utf8")} B is over a Generic threshold but already inside the` +
        ` ${GENERIC_MAX_SHAPED_BYTES} B budget, so`,
    );
    console.log(
      "               TRUNCATION had nothing to cut and the output is byte-identical — surviving here" +
        " is passthrough, not",
    );
    console.log(
      "               retention. Compression-stage health is NOT established from here.",
    );
    continue;
  }

  scoredFixtures++;
  recordAdjudication(genericAdjudication, fx, "scored", "Generic");
  for (const m of fx.markers) {
    retentionChecked++;
    if (!shaped.includes(m.text)) {
      retentionFailures++;
      console.error(`  FAIL         ${fx.name} [${m.position}]: marker dropped by shaping — "${m.text}"`);
    } else {
      console.log(`  ok           ${fx.name} [${m.position}]: retained`);
    }
  }
}
// CONSERVATION. Every fixture the loop above saw must have left it through exactly one of three
// doors: scored, registered as not-scored, or reported as a liveness error.
//
// This is manifest-vs-disk (gap 21d) one level in. That check proved every fixture DIRECTORY is
// visible to the loop; this proves every fixture the loop VISITED is visible to the numbers. Without
// it, a fixture can be dropped by a `continue` that registers nothing — and the failure is silent in
// the worst way: every ratio below stays internally consistent, the verdict stands, and the run exits
// 0. Measured on this corpus: deleting a single `notScored.push(...)` makes a 20,014 B fixture vanish
// from the aggregate, from the not-scored list and from the denominator, with nothing complaining.
//
// A hard abort rather than a counter, because there is no honest number to print once the bookkeeping
// and the loop disagree — every ratio below is over an unknown denominator at that point.
//
// Note the three terms are pairwise exclusive by construction: each branch ends in `continue`, and the
// scored path is the only fall-through. The assert is what makes that structural property checked
// rather than argued, so a future exemption branch that forgets to register fails here instead of
// quietly shrinking the corpus.
{
  const accounted = scoredFixtures + notScored.length + livenessErrors;
  const total = markersManifest.fixtures.length;
  if (accounted !== total) {
    throw new Error(
      `fixture conservation failed: ${scoredFixtures} scored + ${notScored.length} not scored +` +
        ` ${livenessErrors} liveness error(s) = ${accounted}, but the loop was handed ${total}` +
        ` fixture(s). ${total - accounted} fixture(s) left the loop without being registered anywhere,` +
        ` so every ratio in this run is over a denominator that does not describe the corpus. A branch` +
        ` with a \`continue\` and no counter is how this happens.`,
    );
  }
}
const retentionRate = retentionChecked > 0 ? (retentionChecked - retentionFailures) / retentionChecked : 0;
console.log(
  `retention: ${retentionChecked - retentionFailures}/${retentionChecked}` +
    ` (${(retentionRate * 100).toFixed(1)}%) over markers that were GENUINELY AT RISK` +
    (livenessErrors > 0 ? ` — ${livenessErrors} fixture(s) FAILED THE LIVENESS CHECK` : ""),
);
// Reported PER REASON, because the two reasons are opposites and one sentence cannot cover both: the
// under-threshold group was never eligible, the MIN_LINES group is eligible and OVER threshold and
// still cannot be cut. Saying "under both Generic thresholds" about the second is simply false.
// The under-threshold group keeps its original wording verbatim, so a corpus with no MIN_LINES
// fixture — which is every corpus today — prints exactly what it printed before.
// Both groups are DERIVED from the one flag each record carries, so neither can be silently starved.
const notScoredMinLines = notScored.filter((e) => e.klass === "min-lines");
const notScoredUnderThreshold = notScored.filter((e) => e.klass === "under-threshold");
const notScoredNothingToCut = notScored.filter((e) => e.klass === "nothing-to-cut");
const notScoredNotAttributable = notScored.filter((e) => e.klass === "not-attributable");
const markerCount = (list) => list.reduce((n, e) => n + e.fx.markers.length, 0);
const fixtureNames = (list) => list.map((e) => e.fx.name).join(", ");
// The three groups must exhaust `notScored`, or a class added at a push site without a group here
// disappears from the summary while still counting in the conservation assert above — silent in
// exactly the direction that assert was written to stop.
if (
  notScoredMinLines.length +
    notScoredUnderThreshold.length +
    notScoredNothingToCut.length +
    notScoredNotAttributable.length !==
  notScored.length
) {
  throw new Error(
    `${notScored.length} not-scored fixture(s) but only ` +
      `${notScoredMinLines.length + notScoredUnderThreshold.length + notScoredNothingToCut.length + notScoredNotAttributable.length}` +
      ` fall into a reported group — a push site is using a \`klass\` no summary below describes`,
  );
}
if (notScoredUnderThreshold.length > 0) {
  console.log(
    `  not scored: ${markerCount(notScoredUnderThreshold)} marker(s) in ${notScoredUnderThreshold.length} fixture(s)` +
      ` (${fixtureNames(notScoredUnderThreshold)}) — under both Generic thresholds, so nothing was`,
  );
  console.log("              cut and their survival is passthrough rather than retention");
}
if (notScoredMinLines.length > 0) {
  console.log(
    `  not scored: ${markerCount(notScoredMinLines)} marker(s) in ${notScoredMinLines.length} fixture(s)` +
      ` (${fixtureNames(notScoredMinLines)}) — OVER a Generic threshold, but under`,
  );
  console.log(
    `              truncate's MIN_LINES (${MIN_LINES}), which refuses to cut at any size, so their survival is`,
  );
  console.log("              passthrough BY DESIGN rather than retention");
}
if (notScoredNotAttributable.length > 0) {
  console.log(
    `  not scored: ${markerCount(notScoredNotAttributable)} marker(s) in ${notScoredNotAttributable.length} fixture(s)` +
      ` (${fixtureNames(notScoredNotAttributable)}) — eligible and over the` +
      ` ${GENERIC_MAX_SHAPED_BYTES} B budget,`,
  );
  console.log(
    "              but bytes changed, so a compression collapse below MIN_LINES cannot be told from a dead",
  );
  console.log(
    "              truncation stage from here. NOT evidence of health — see the zero-scored gate in the verdict.",
  );
}
if (notScoredNothingToCut.length > 0) {
  console.log(
    `  not scored: ${markerCount(notScoredNothingToCut)} marker(s) in ${notScoredNothingToCut.length} fixture(s)` +
      ` (${fixtureNames(notScoredNothingToCut)}) — OVER a Generic threshold, but already`,
  );
  console.log(
    `              inside the ${GENERIC_MAX_SHAPED_BYTES} B budget, so TRUNCATION had nothing to cut and their`,
  );
  console.log(
    "              survival is passthrough rather than retention. Compression-stage health is NOT" +
      " established from here.",
  );
}
// The reconciliation, printed rather than left to archaeology. This project has quoted "9/9" for
// this line since task 1.6, and a reader who remembers it must be able to see where it went without
// digging through git history.
console.log(
  "  NOTE: this line read 9/9 until 2026-07-28, over all markers with no eligibility filter. Three",
);
console.log(
  "  of those nine (docker-build-fail x2, git-fail x1) are in fixtures under the Generic thresholds",
);
console.log(
  "  and were never at risk, so the old 9/9 was really 6/6 at risk plus 3 passthrough. Same",
);
console.log(
  "  measurement, corrected denominator — matching how the shipping-path half already treats",
);
console.log("  PASSTHROUGH and INELIGIBLE. Nothing about the shaper changed to move it.");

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

// EVENT ROUTING: the exit code decides the event, and the event decides the payload SHAPE.
//
// This function used to hardcode `hook_event_name: "PostToolUse"` for every fixture and never look
// at `exit-code.txt`. Four of the five fixtures are FAILING commands (101/1/1/1), and in production
// a non-zero exit fires `PostToolUseFailure`, where `crates/mfd/src/hook/post.rs:79-82` calls
// `record_failure` and returns `None` — a meta-only record, no shaping, ever (the same clause the
// printed INELIGIBLE line below carried wrongly as "no buffer"; see there). So the old harness was shaping
// those fixtures, scoring their markers, and would have printed a shipping-path PASS for an event
// that structurally cannot occur. Routing by exit code is what makes the number mean something.
//
// **The payload shape differs, not just the event name.** Probe P7
// (`probes/results/p7-posttooluse-failure.json`, CC 2.1.220) captured the real thing: a
// `PostToolUseFailure` payload has NO `tool_response` at all — no `stdout`, no `stderr` — and
// carries `error` (the literal first line `Exit code N`, then the command's combined output) plus
// `is_interrupt` instead. Flipping only the event name would hand `mfd` a payload Claude Code never
// emits, and "we measured it under an impossible payload" is not a measurement. So the failure
// branch below is built to P7's captured key set.
//
// One place this is deliberately NOT faithful, stated rather than hidden: real CC clamps `error` to
// ~10 KB with a middle elision, and this sends the fixture's full text. It cannot change the
// outcome — `post.rs` returns `None` on this event before it ever reads the body, and the only
// consumer of the body is `record_failure`'s summary — but the raw bytes in the committed envelope
// are ours, not a reproduction of what CC would have sent.
//
// -> { status: "shaped", reply } | { status: "passthrough", declineReason }
//    | { status: "ineligible", event, exitCode } | { status: "error", detail }
function runHookPost(command, stdoutText, exitCode) {
  if (!existsSync(MFD)) {
    throw new Error(`mfd not built at ${MFD} - run: cargo build --release -p mfd`);
  }
  const failed = exitCode !== 0;
  const event = failed ? "PostToolUseFailure" : "PostToolUse";
  const common = {
    session_id: "s",
    transcript_path: "t",
    cwd: REPO_ROOT,
    hook_event_name: event,
    tool_name: "Bash",
    tool_input: { command },
    // A REAL captured `tool_use_id`, verbatim from bench/harness/results/smoke-2026-07-27/, not a
    // readable stand-in. The width is load-bearing and it is not obvious that it is: the pointer
    // header carries this id TWICE and every stamped marker carries it once, so it sets the shipping
    // half's body budget and its stamp tax, and every shipping-path byte figure this harness prints
    // is a point sample at whatever width sits here.
    //
    // It used to read "toolu_harness" — 13 B, a width Claude Code never mints. Real ids are 29-30 B
    // (16 distinct ones in that capture: one 29 B, fifteen 30 B), and the metric moves by up to
    // 403 B between 13 B and 30 B, NON-MONOTONICALLY, so the two are not interchangeable and the
    // shorter one is not a conservative choice. Do not shorten it for readability.
    tool_use_id: "toolu_015uzPeGYUpkm1n4LywdT6gr",
    duration_ms: 1234,
  };
  const payload = failed
    ? { ...common, error: `Exit code ${exitCode}\n${stdoutText}`, is_interrupt: false }
    : {
        ...common,
        tool_response: {
          stdout: stdoutText,
          stderr: "",
          interrupted: false,
          isImage: false,
          noOutputExpected: false,
        },
      };
  const home = mkdtempSync(join(tmpdir(), "mfd-harness-"));
  try {
    const out = execFileSync(MFD, ["hook", "post"], {
      input: JSON.stringify(payload),
      maxBuffer: 64 * 1024 * 1024,
      env: { ...process.env, MANIFOLD_HOME: home },
    }).toString();

    const env = committedEnvelope(home);
    if (env === null) {
      return { status: "error", detail: "the hook committed no envelope - it failed open" };
    }

    if (failed) {
      // The liveness proof has to be DIFFERENT on this path, and getting it wrong here would
      // reintroduce exactly the defect the envelope check exists to prevent. `record_failure`
      // commits a META-ONLY envelope: `bytes_raw` is 0 by construction (`post.rs:421`), so the
      // success path's `bytes_raw === byteLength(stdout)` test would report every failing fixture
      // as "the hook did not read this payload" — a false ERROR, and an INVALID verdict built on a
      // check that could not have passed.
      //
      // What proves the hook ran AND took the failure branch, without using its silence: a
      // committed envelope whose `cmd` is this fixture's command (it read THIS payload, not a
      // stale one), whose `bytes_raw` is 0 (it went through `record_failure`, not the shaping
      // path), and which carries an `error_summary` (only `record_failure` sets one).
      if (env.cmd !== command) {
        return {
          status: "error",
          detail: `envelope cmd=${JSON.stringify(env.cmd)}, expected ${JSON.stringify(command)}` +
            ` - the hook did not read this payload`,
        };
      }
      if (env.bytes_raw !== 0 || !env.error_summary) {
        return {
          status: "error",
          detail:
            `envelope bytes_raw=${env.bytes_raw}, error_summary=${JSON.stringify(env.error_summary)}` +
            ` - expected a meta-only record_failure envelope on ${event}`,
        };
      }
      // A third independent fact, and the only one of the three the product ASSERTS rather than
      // leaves to be inferred. `bytes_raw === 0` and `error_summary` are proxies for "this went
      // through record_failure" documented in protocol/envelope.rs; `decline_reason` is that path
      // saying so in its own words. Checked because it is free here and because it is the same
      // reading the passthrough branch below depends on — if the field were ever mis-wired, this is
      // the cheapest place it shows up.
      if (env.decline_reason !== "event_append_only") {
        return {
          status: "error",
          detail:
            `envelope decline_reason=${JSON.stringify(env.decline_reason)} on ${event}, expected` +
            ` "event_append_only" - the failure path did not state why it made no reply`,
        };
      }
      if (out.trim() !== "") {
        // Would mean `post.rs` started replying on the failure event. P7 measured that event as
        // read-and-append only: `updatedToolOutput` is ignored on it, so a reply here would be
        // shaping nobody receives.
        return {
          status: "error",
          detail: `the hook emitted a reply on ${event}, which CC ignores (probe P7)`,
        };
      }
      return { status: "ineligible", event, exitCode };
    }

    const expected = Buffer.byteLength(stdoutText, "utf8");
    if (env.bytes_raw !== expected) {
      return {
        status: "error",
        detail: `envelope bytes_raw=${env.bytes_raw}, expected ${expected} - the hook did not read this payload`,
      };
    }
    if (out.trim() === "") {
      // `?? null` rather than a bare read: an absent field and a `null` one must arrive here as the
      // same value, because the branch that consumes it treats "no reason stated" as an ERROR and
      // that decision must not depend on which of the two shapes the record used.
      return { status: "passthrough", declineReason: env.decline_reason ?? null };
    }
    // The other direction of the same contract. A record that carries BOTH a replacement and a
    // reason for not making one is incoherent, and the passthrough branch's reading of the field is
    // only trustworthy if the field is genuinely absent whenever a reply was made.
    if (env.decline_reason !== undefined && env.decline_reason !== null) {
      return {
        status: "error",
        detail:
          `the hook emitted a replacement AND recorded decline_reason=` +
          `${JSON.stringify(env.decline_reason)} - a reply and a refusal cannot both be true`,
      };
    }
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
let hookLivenessErrors = 0;
// The class this half declines to adjudicate: body over budget with bytes changed, where a healthy
// compression collapse below MIN_LINES and a dead truncation stage are indistinguishable from here.
// Counted SEPARATELY from passthrough on purpose — folding it in would let an unadjudicated fixture be
// read as a proven-benign one, which is the laundering this leg exists to stop.
let hookUnattributableFixtures = 0;
let hookUnattributableMarkers = 0;
let hookPassthroughFixtures = 0;
let hookPassthroughMarkers = 0;
let hookIneligibleFixtures = 0;
let hookIneligibleMarkers = 0;
for (const fx of markersManifest.fixtures) {
  const dir = join(INJECTED_DIR, fx.name);
  const raw = readFixtureText(dir);
  const command = fx["source-command"];
  const result = runHookPost(command, raw, fixtureExitCode(dir));

  if (result.status === "error") {
    hookErrors++;
    recordAdjudication(shippingAdjudication, fx, ADJ_SHIPPING_ERROR, "shipping");
    console.error(`  ERROR        ${fx.name}: ${result.detail}`);
    console.error(`               command: ${command}`);
    continue;
  }
  if (result.status === "ineligible") {
    hookIneligibleFixtures++;
    recordAdjudication(shippingAdjudication, fx, "ineligible", "shipping");
    hookIneligibleMarkers += fx.markers.length;
    // "no buffer" was FALSE, and it is the one line here a reader was actually being misinformed by
    // — printed on every run, once per failing fixture. `post.rs:79-80` routes this event to
    // `record_failure`, which DOES commit a buffer: a META-ONLY record, `meta.json` with no `raw.out`
    // beside it. Measured against the release binary with a scratch MANIFOLD_HOME —
    // `buf/<tool_use_id>/` containing `meta.json` alone, carrying `exit: 101`,
    // `exit_source: "observed"`, `bytes_raw: 0`, an `error_summary`, and `is_interrupt: false`.
    //
    // The clause outran the product when the failure-record path landed. It is the cross-language
    // sibling of the MIN_LINES case: a JS sentence asserting product behaviour, with nothing pinning
    // it. Corrected rather than pinned with new machinery — but not left unpinned either, because the
    // checks that earn this very `ineligible` status already assert every clause below. See
    // `runHookPost`'s failure branch: it ERRORs unless a committed envelope exists (so "a record is
    // committed" is pinned), unless `bytes_raw === 0` — which `protocol/envelope.rs` documents as
    // exactly what meta-only means — and unless `error_summary` is set (so "meta-only" is pinned by
    // that documented proxy), and unless stdout is empty (so "no replacement, ever" is pinned).
    // Nothing new was needed; the sentence simply had to say what those checks already prove.
    console.log(
      `  INELIGIBLE   ${fx.name} (${fx.markers.length} marker(s) NOT SCORED) - exit` +
        ` ${result.exitCode} fires ${result.event}, where post.rs commits a META-ONLY failure record` +
        ` (meta.json, no raw.out) and returns None: no shaping, no replacement, ever`,
    );
    console.log(`               command: ${command}`);
    continue;
  }
  if (result.status === "passthrough") {
    // TRUNCATION liveness on the SHIPPING path (gap 21), and the point at which this half stopped
    // predicting the product's decision and started reading it.
    //
    // The envelope proves the hook READ this payload and reached a decision. It says nothing about
    // whether declining was the RIGHT decision, and this branch used to print exactly that
    // conclusion anyway: "under its profile's threshold, nothing was shaped". For the two 450-line
    // workspace fixtures against `test-runner-failure`'s 400-line threshold that sentence is simply
    // false — they are OVER the threshold, so the hook was obliged to shape them.
    //
    // What produces the false line is a refusal, not a bug in the refusal. `post.rs` returns no reply
    // for anything that misses the budget or would not be smaller, which is correct fail-safe
    // behaviour; a dead or broken `fit_to_budget` therefore makes the hook emit NOTHING, and empty
    // stdout with exit 0 is byte-identical to a genuine passthrough. Measured: dead `fit_to_budget`
    // plus a 1.9b-style retune took this harness from RED to `Harness is GREEN (… shipping-path
    // retention: NO EVIDENCE)` at exit 0, silently erasing gap 20's known FAIL. Killing a stage must
    // never be able to improve a verdict.
    //
    // # What replaced the three-term predicate, and why it had to be replaced rather than retuned
    //
    // The old guard fired on `overThreshold && rawLines >= MIN_LINES && rawBytes > th.maxShaped`.
    // Every term is a JS PREDICTION of a decision made in Rust, and the last one is predicted against
    // the wrong variable. Truncation's job is bounded by the budget left for the shaped BODY — the
    // profile's budget minus the pointer header reserved out of it — and that header carries the
    // `tool_use_id` twice, so the boundary moves with the length of an id. `rawBytes > 2048` puts the
    // cut in a place the product never uses: HIGH-1 measured the count of sizes slipping through that
    // exemption swinging 155 -> 1 on id length alone. A corrected threshold would still be a
    // predicate over the wrong variables, which is why three alternative fix shapes were measured
    // dead before this one.
    //
    // So the product states which side of that budget the body fell on and this reads the statement.
    // `DECLINE_REASON_BODY_BUDGET` maps every reason the product can emit; the mapping is pinned
    // against `post.rs` in both directions, so it cannot go stale and cannot acquire a silent default.
    //
    // # A missing reason is an ERROR, never a pass
    //
    // That is the whole point. If silence were still interpretable as health, the field would have
    // bought nothing — so a passthrough that does not say why is an instrument failure here, exactly
    // like a hook that failed open.
    const th = profileThresholds(fx);
    const rawLines = fixtureLines(raw).length;
    const rawBytes = Buffer.byteLength(raw, "utf8");
    // CONTEXT for the printed line, never the verdict. Kept because a reader wants to know where the
    // payload sat relative to its profile, and the product's reason does not carry that; but nothing
    // below branches on it, which is the difference from the guard this replaced.
    const overThreshold = rawLines > th.lines || rawBytes > th.bytes;
    const reason = result.declineReason;
    const bodyBudget = DECLINE_REASON_BODY_BUDGET[reason];

    if (reason === null) {
      hookLivenessErrors++;
      recordAdjudication(shippingAdjudication, fx, ADJ_SHIPPING_ERROR, "shipping");
      console.error(
        `  ERROR        ${fx.name}: the hook emitted NOTHING and recorded no decline_reason. Silence is` +
          ` not evidence of health — a declining hook and a dead shaping stage produce identical`,
      );
      console.error(
        "               empty stdout, and reading which happened is the only thing that separates them.",
      );
      console.error(`               command: ${command}`);
      continue;
    }
    if (bodyBudget === undefined) {
      hookLivenessErrors++;
      recordAdjudication(shippingAdjudication, fx, ADJ_SHIPPING_ERROR, "shipping");
      console.error(
        `  ERROR        ${fx.name}: decline_reason=${JSON.stringify(reason)} is not in this harness's` +
          ` DECLINE_REASON_BODY_BUDGET table, so what it says about the body budget is unknown.`,
      );
      console.error(
        "               Add it there — the Rust pin requires the two sides to agree, so an unmapped" +
          " reason is a drift",
      );
      console.error(`               this run must not paper over. command: ${command}`);
      continue;
    }
    if (bodyBudget === "no-shaping-path") {
      hookLivenessErrors++;
      recordAdjudication(shippingAdjudication, fx, ADJ_SHIPPING_ERROR, "shipping");
      console.error(
        `  ERROR        ${fx.name}: decline_reason=${JSON.stringify(reason)} belongs to the append-only` +
          ` failure event, but this fixture exited 0 and came through PostToolUse. The record does not`,
      );
      console.error(`               describe the path it was written on. command: ${command}`);
      continue;
    }
    // The ONE claim still derived locally, and it ABORTS rather than softening — the 41adebc lesson.
    //
    // The body budget is `effective_max_shaped_bytes(raw) - reserve`, and both terms only ever
    // SUBTRACT from `max_shaped_bytes`: the clamp takes the min with CC's preview width, and the
    // reserve is non-negative. So `within` implies `rawBytes <= th.maxShaped` for the unchanged case,
    // where the body IS the input. That is a genuine cross-check between what the product said and
    // what this file can bound on its own, and it cannot false-fire in the other direction — a
    // shaped-then-refused body is unrelated to `rawBytes`, so only the `unchanged_*` reason is
    // checked. If it ever fails, one of the two is wrong and neither may be trusted.
    if (reason === "unchanged_within_budget" && rawBytes > th.maxShaped) {
      throw new Error(
        `${fx.name}: the hook reported decline_reason="unchanged_within_budget" for a ${rawBytes} B` +
          ` payload, but ${fx.profile}'s max_shaped_bytes is ${th.maxShaped} B. The body budget is that` +
          ` number minus a non-negative header reserve, so the two statements cannot both be true.` +
          ` Either PROFILE_THRESHOLDS is stale (the Rust pin should have caught that) or the product is` +
          ` measuring against a budget this harness does not know about — no number in this run is` +
          ` readable until that is resolved`,
      );
    }
    // THE ERROR, and every term in it is now either the product's own statement or a PURE function of
    // facts this file holds.
    //
    //  * `over-attributable` is the product saying the body missed its budget AND that no stage
    //    changed a byte — so the buffer truncate was handed IS this payload, and the two terms below
    //    describe what truncate actually saw rather than predicting it.
    //  * `overThreshold` is the eligibility gate, and it is sound to evaluate here in a way the body
    //    budget never was: `is_eligible` is a pure function of (bytes, lines, thresholds), all three of
    //    which this file has, with the thresholds PINNED in both directions by the Rust profile-table
    //    test. The body budget by contrast moves with the width of a `tool_use_id`, which is why it
    //    stays the product's job. Without this term an INELIGIBLE payload over the body budget
    //    false-ERRORs — mechanism (A) above, measured, a regression against the base tip.
    //  * `rawLines >= MIN_LINES` is truncate's own refusal, valid HERE because "no stage changed a
    //    byte" makes the compressed line count equal to the raw one. That equality is exactly what
    //    `over-unattributable` lacks, and why it is not routed here.
    //
    // ONE not-ordered dependency, named because it is now a verdict input rather than a denominator:
    // `fixtureLines()` is a JS reimplementation of `crates/shape`'s private `line_count`, unpinned. If
    // the two ever disagree at a boundary, this ERROR is what moves. Reported, not fixed here.
    if (bodyBudget === "over-attributable" && overThreshold && rawLines >= MIN_LINES) {
      hookLivenessErrors++;
      recordAdjudication(shippingAdjudication, fx, ADJ_SHIPPING_ERROR, "shipping");
      console.error(
        `  ERROR        ${fx.name}: the hook emitted NOTHING and stated decline_reason=` +
          `${JSON.stringify(reason)} — the shaped body did NOT fit the budget available to it, on a`,
      );
      console.error(
        `               ${rawLines} line / ${rawBytes} B payload (${fx.profile}, OVER its` +
          ` ${th.lines} line / ${th.bytes} B thresholds). No stage changed a byte, so truncate saw`,
      );
      console.error(
        `               these ${rawLines} lines and refuses to cut only below ${MIN_LINES}`,
      );
      console.error(
        `               — so at this length a body over budget means TRUNCATION did not run.`,
      );
      console.error(`               command: ${command}`);
      continue;
    }
    // THE CLASS THIS HARNESS CANNOT ADJUDICATE, labelled as such rather than filed under either verdict.
    //
    // `over-unattributable` means the body missed its budget and some stage changed bytes. Two
    // completely different worlds produce it and NOTHING available here separates them:
    //
    //   healthy — the compression stages collapsed the payload below MIN_LINES and truncate declined.
    //             Measured: five identical 3,000 B lines, healthy binary, `reply_over_budget`.
    //   broken  — truncation is dead and the compression stages' output sailed through.
    //             Measured: dead `fit_to_budget` on cargo-test-workspace-long, also `reply_over_budget`.
    //
    // Telling them apart needs the line count of the POST-COMPRESSION buffer, which lives inside
    // `crates/shape` and is not on the record. Reconstructing it here means reimplementing dedup and
    // monotonic in JS — the predict-don't-read defect this leg exists to remove, one stage deeper — so
    // it is declined rather than guessed.
    //
    // WHAT THAT GIVES UP, scoped to exactly what was measured rather than to what would be tidier to
    // claim — a coverage loss recorded nowhere becomes a coverage loss nobody knows about, and an
    // overstated consolation is the same defect one level up.
    //
    // WAS WRONG, and this is the fifth member of the false-sentence class this leg has been killing.
    // The old text said the Generic half's budget check flags these fixtures, so "the detection moves
    // instruments; it is not lost". ba06faa invalidated it: that check now splits on attributability
    // too, so under a dead stage these fixtures land NOT ATTRIBUTABLE there as well. MEASURED at that
    // tip — zero `eligible, but shaped to` lines in the dead run; the INVALID verdict arrived from the
    // zero-scored gate, not from a sibling check. The consolation was true when written and false when
    // shipped, which is exactly why a sentence asserting another component's behaviour needs a
    // measurement attached to it.
    //
    // WHAT IS TRUE NOW: these fixtures carry a recorded expected adjudication, so landing here instead
    // of where markers.json says they land is ITSELF an instrument ERROR that fails the run (see the
    // adjudication pin). Detection does not depend on a sibling check noticing, and it does not depend
    // on this half adjudicating nothing.
    //
    // NOT a general guarantee, and the measurement says so: `probe-min-lines-collapse` reaches this
    // branch and is NOT flagged by the Generic half — it is ineligible under Generic's own thresholds.
    // No dead shaper hides there, because truncation cannot act on that payload under either binary
    // (the collapse puts it below MIN_LINES either way). But a fixture that is eligible under Generic,
    // over the Generic budget, AND a collapse case would be flagged by the Generic half on a HEALTHY
    // binary — that check has the same post-compression blind spot and no eligibility-band exemption
    // for it. Pre-existing at the base tip, not introduced here, and reported rather than widened.
    //
    // Either way this half must not imply health and must not score the markers.
    if (bodyBudget === "over-unattributable") {
      hookUnattributableFixtures++;
      recordAdjudication(shippingAdjudication, fx, "not-attributable", "shipping");
      hookUnattributableMarkers += fx.markers.length;
      console.log(
        `  NOT ATTRIBUTABLE  ${fx.name} (${fx.markers.length} marker(s) NOT SCORED) -` +
          ` decline_reason=${reason}: the body missed its budget AND some stage changed bytes, so the`,
      );
      console.log(
        `               line count truncate was handed cannot be known from here. A compression`,
      );
      console.log(
        "               collapse below MIN_LINES and a dead truncation stage are indistinguishable from" +
          " here — this is",
      );
      console.log(
        "               neither evidence of health nor a reported failure. The Generic half is what" +
          " covers the dead case.",
      );
      console.log(`               command: ${command}`);
      continue;
    }
    hookPassthroughFixtures++;
    recordAdjudication(shippingAdjudication, fx, "passthrough", "shipping");
    hookPassthroughMarkers += fx.markers.length;
    // The REASON is now the product's own word, with the local facts as context. "under its profile's
    // threshold" was the whole of gap 21: printed unconditionally, it was false for every class that
    // passes through for a different cause. Nothing reaches this branch in today's corpus (0
    // passthrough fixtures), so the wording costs no measurement — it is here so that the first
    // fixture which does reach it is described correctly.
    //
    // WHAT THIS LINE DOES NOT CLAIM, corrected from the sentence that used to sit here. The old text
    // said "truncation cannot hide in this band (a payload inside the budget has nothing to cut either
    // way)". HIGH-1 disproved exactly that: the band was defined by `rawBytes <= 2048`, and the real
    // boundary is `2048 - reserve`, so a payload BETWEEN them is over the body budget while looking
    // "inside the budget" from here — truncation could and did hide there. What is true, and all that
    // is claimed now, is narrower and comes from the product rather than from this file: the body
    // respected the budget available to it. The compression stages are still unproven — a dead one on
    // a payload whose bytes a healthy one WOULD have changed reaches here identically — and that class
    // is separately accepted rather than asserted away.
    // DERIVED from the reason, not printed unconditionally, and that distinction is the whole of
    // gap 21 — found again by running a mutation rather than by reading the branch. THREE classes reach
    // this point, and a single sentence is false for two of them:
    //
    //   `within`                                  truncation had nothing left to cut
    //   `over-attributable` + NOT overThreshold    the eligibility gate declined; truncation was never
    //                                              consulted (mechanism A — this arm is the D1-A fix)
    //   `over-attributable` + rawLines < MIN_LINES truncate refused, by design and pinned
    const context =
      `${rawLines} lines / ${rawBytes} B, ${overThreshold ? "over" : "under"} the ${fx.profile}` +
      ` thresholds (${th.lines} lines / ${th.bytes} B). Whether the compression stages were healthy` +
      ` is NOT established from here`;
    // EXHAUSTIVE, and self-guarding rather than relying on the branches above to have filtered the
    // input. Every arm states the precondition it needs, and anything not matching an arm ABORTS
    // instead of printing a computed sentence.
    //
    // That structure is the fix for a defect a bite-check found in the previous revision: the last arm
    // asserted "no stage changed a byte ... under its MIN_LINES floor" but was reached by a plain
    // `else`, so disabling the NOT ATTRIBUTABLE branch printed exactly that sentence for a
    // `reply_over_budget` fixture where bytes HAD changed and rawLines was 5. Both clauses false, in a
    // line that reads like a finding. Enforcing a precondition NON-LOCALLY — in a branch twenty lines
    // up — is the same smell that produced the original gap-21 falsehood, and it is the third time in
    // this leg it has bitten, so the invariant is folded INTO the decision rather than left beside it.
    const explanation =
      bodyBudget === "within"
        ? `decline_reason=${reason}: the shaped body was WITHIN the budget available to it, so` +
          ` truncation had nothing left to cut. ${context}`
        : bodyBudget === "over-attributable" && !overThreshold
          ? // The band mechanism (A) exposed: legitimately over the body budget and legitimately never
            // shaped, because `shape()` short-circuits at its gate before `fit_to_budget` exists.
            `decline_reason=${reason}: the payload is under BOTH ${fx.profile} thresholds, so shape()` +
            ` returned it byte-identical at the eligibility gate and truncation was never consulted —` +
            ` being over the body budget is irrelevant to a payload that was never eligible. ${context}`
          : bodyBudget === "over-attributable" && rawLines < MIN_LINES
            ? // Over threshold, no byte changed, and under MIN_LINES: truncate saw exactly these lines
              // and declines below that floor at any size.
              `decline_reason=${reason}: the shaped body did NOT fit the budget available to it, but no` +
              ` stage changed a byte so truncate saw these ${rawLines} line(s), under its MIN_LINES` +
              ` (${MIN_LINES}) floor — it refuses to cut below that at any size. ${context}`
            : (() => {
                throw new Error(
                  `${fx.name}: reached the passthrough reason with decline_reason=${reason}` +
                    ` (${bodyBudget}), ${overThreshold ? "over" : "under"} threshold, ${rawLines} lines` +
                    ` vs MIN_LINES ${MIN_LINES} — no arm describes that combination. An` +
                    ` over-attributable payload that is over threshold AND at or past MIN_LINES should` +
                    ` have been an ERROR above; an over-unattributable one should have been reported as` +
                    ` NOT ATTRIBUTABLE. Reaching here means one of those branches stopped covering its` +
                    ` class, and a dead truncation stage is about to be recorded as a legitimate` +
                    ` passthrough`,
                );
              })();
    console.log(`  PASSTHROUGH  ${fx.name} (${fx.markers.length} marker(s) NOT SCORED) - ${explanation}`);
    console.log(`               command: ${command}`);
    continue;
  }
  recordAdjudication(shippingAdjudication, fx, "scored", "shipping");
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
    ` fixture(s) not scored - passthrough is not retention evidence;` +
    ` ${hookIneligibleMarkers}/${hookTotal} in ${hookIneligibleFixtures} structurally ineligible` +
    ` fixture(s) - a non-zero exit cannot reach the shaping path at all` +
    // Appended only when non-zero, so a corpus with none of this class prints exactly the line it
    // printed before. It is reported rather than silent because an unadjudicated fixture is a hole in
    // this half's coverage, and a hole nobody can see in the output is one nobody will close.
    (hookUnattributableFixtures > 0
      ? `; ${hookUnattributableMarkers}/${hookTotal} in ${hookUnattributableFixtures} fixture(s) NOT` +
        ` ATTRIBUTABLE - body over budget with bytes changed, which this half cannot tell from a dead` +
        ` truncation stage`
      : "") +
    (hookErrors > 0 ? `; ${hookErrors} fixture(s) ERRORED` : "") +
    (hookLivenessErrors > 0
      ? `; ${hookLivenessErrors} fixture(s) FAILED THE TRUNCATION LIVENESS CHECK`
      : "") +
    `)`,
);

// --- The adjudication pin (R2-1) -------------------------------------------------------
//
// Every fixture must land where markers.json says it lands, on BOTH halves, checked BOTH directions.
// A class change is the first observable symptom of a dead stage and needs no post-compression
// reconstruction to spot — only a recorded expectation to compare against.
//
// This is what the zero-scored gates could not do. They ask "did this half adjudicate anything at
// all", so ONE fixture a dead binary can still score silences them both while the fixtures carrying
// the real detection quietly change class. Measured on ba06faa: adding a single 250-identical-line
// fixture took a dead `fit_to_budget` from RED to `Harness is GREEN` at bare exit 0.
//
// Counted here and consumed in the VERDICT section, mirroring `manifestMismatches` — the verdict's
// `failed` flag does not exist yet at this point in the file.
const adjudicationMismatches = [];
for (const [half, map, legal] of [
  ["generic", genericAdjudication, GENERIC_ADJUDICATIONS],
  ["shipping", shippingAdjudication, SHIPPING_ADJUDICATIONS],
]) {
  for (const fx of markersManifest.fixtures) {
    const expected = expectedAdjudication(fx, half, legal);
    const actual = map.get(fx.name);
    if (actual === undefined) {
      adjudicationMismatches.push(`${fx.name} (${half}): never adjudicated`);
      console.error(
        `  ERROR        ${fx.name}: the ${half} half never adjudicated this fixture, so its expected` +
          ` ${JSON.stringify(expected)} could not be checked`,
      );
    } else if (actual !== expected) {
      adjudicationMismatches.push(`${fx.name} (${half}): expected ${expected}, landed ${actual}`);
      console.error(
        `  ERROR        ${fx.name}: the ${half} half adjudicated it ${JSON.stringify(actual)}, but` +
          ` markers.json records ${JSON.stringify(expected)}. A fixture changing class is how a dead`,
      );
      console.error(
        "               stage first shows itself — the honest FAIL it used to carry has moved somewhere" +
          " that does not fail.",
      );
    }
  }
  // The reverse direction: anything recorded that the manifest does not list. Unreachable while every
  // push site takes an `fx` from the manifest, and asserted because "unreachable" is a claim.
  const names = markersManifest.fixtures.map((f) => f.name);
  for (const name of map.keys()) {
    if (!names.includes(name)) {
      adjudicationMismatches.push(`${name} (${half}): adjudicated but not in markers.json`);
      console.error(`  ERROR        ${name}: the ${half} half adjudicated a fixture markers.json does not list`);
    }
  }
}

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
if (livenessErrors > 0) {
  console.error(
    `RETENTION: INVALID (${livenessErrors} fixture(s) failed the liveness check) — shaping did not do`,
  );
  console.error(
    "  what its own eligibility gate says it must, so neither a retained nor a dropped marker in this",
  );
  console.error("  run means anything. A measurement from a broken instrument is not a result.");
  failed = true;
} else if (retentionFailures > 0) {
  console.error(`RETENTION: FAIL (${retentionFailures} marker(s) dropped) — THIS IS A REGRESSION.`);
  console.error(
    "  This was red before task 1.6 for a known reason: cmd_shape called the P0 content-blind",
  );
  console.error(
    "  head/tail backstop, so a marker in the middle of a long run was cut without being read.",
  );
  console.error(
    "  1.6 composed the pipeline and it went 9/9 (6/6 at risk, on today's corrected denominator).",
  );
  console.error(
    "  stopped funding a detected region, or the detector stopped flagging it — not a wiring gap.",
  );
  console.error(
    "  `node harness.mjs --dump-flagged` shows which lines the detector still finds.",
  );
  console.error(
    "  EXCEPTION - the two cargo-test-workspace-* fixtures are KNOWN RED, and their markers are the",
  );
  console.error(
    "  finding rather than a regression. `mfd detect` flags every one of those markers, so this is",
  );
  console.error(
    "  allocation in truncate.rs, NOT detection. Mechanism, measured by instrumentation:",
  );
  console.error(
    "    the trailing `error: test failed` lines merge into ONE oversized region -> keep_region_tail",
  );
  console.error(
    "    (truncate.rs:384-413) walks it backward with a cumulative check and NO per-line width check,",
  );
  console.error(
    "    funding an 810 B rustdoc line -> `exhausted = true; break;` (truncate.rs:197) skips",
  );
  console.error(
    "    expand_anchors AND abandons every earlier region, panic blocks included, UNEVALUATED.",
  );
  console.error(
    "  Ends ~45% under budget. A DEFECT, not a 1.9b tuning input: markers do not return until 8,192 B",
  );
  console.error(
    "  (4x the budget), because the waste is structural rather than a shortage of bytes.",
  );
  console.error(
    "    -long       5 crates, 3 failures, 25 flagged lines (7 head / 4 tail) -> 0/3 retained",
  );
  console.error(
    "    -single-mid CONTROL: task1's own 3-crate single-mid-failure layout, grown only by its",
  );
  console.error(
    "                filler counts. 9 flagged lines, just 2 in the tail -> 0/1 retained. This is",
  );
  console.error(
    "                what rules out 'the fixture was built to fail'. See its README.md.",
  );
  console.error(
    "  A drop in the OTHER four fixtures is the regression the paragraph above describes.",
  );
  failed = true;
} else if (retentionChecked === 0 && notScoredNotAttributable.length > 0) {
  // ZERO-SCORED **AND** HOLDING UNADJUDICATED FIXTURES. This is a failure, not an absence of evidence,
  // and the distinction is the whole reason the gate exists.
  //
  // MEASURED, and it is what makes this gate mandatory rather than tidy. The attributability split
  // above is correct in isolation, and applying it ALONE moved every eligible fixture out of scoring
  // under a dead `fit_to_budget` — so both halves reached zero-scored, neither set `failed`, and the
  // harness printed `Harness is GREEN (retention: NO EVIDENCE; shipping-path retention: NO EVIDENCE)`
  // at EXIT 0 against a baseline of exit 1 RED. Verified on a clean clone of the pristine six-fixture
  // corpus with disk and manifest agreeing. That is precisely the property this file declares
  // forbidden — killing a stage must never be able to improve a verdict — and gap 20's honest FAIL was
  // erased by it.
  //
  // THE DISCRIMINATION IS DELIBERATE and is not "any unattributable fixture". Failing on the mere
  // presence of one would turn a single legitimate compression-collapse fixture into a RED on a
  // perfectly healthy binary, which is the false-failure class this leg spent two rounds removing.
  // What cannot be tolerated is adjudicating NOTHING while holding fixtures we cannot tell from a dead
  // stage: at that point there is no measurement to stand behind and no basis for a pass.
  console.error(
    `RETENTION: INVALID (${notScoredNotAttributable.length} fixture(s) NOT ATTRIBUTABLE and nothing scored) —`,
  );
  console.error(
    "  this half adjudicated nothing while holding fixtures whose bytes changed and still missed the budget.",
  );
  console.error(
    "  A compression collapse below MIN_LINES and a dead truncation stage look identical from here, so this",
  );
  console.error("  run cannot certify either. Not scored as a pass.");
  failed = true;
} else if (retentionChecked === 0) {
  // The zero-scored branch, mirroring `hookChecked === 0` below. Without it, `0/0` fell straight
  // through to PASS: an all-passthrough corpus would print `retention: 0/0` and then
  // `RETENTION: PASS`, GREEN, having measured nothing at all — the same "an empty result and a
  // working instrument look identical" failure the shipping half already guards.
  //
  // Not reachable today, and reachable the obvious way: 1.9b raises Generic's thresholds above 450
  // lines and updates the harness constant to match. Every fixture becomes ineligible, no liveness
  // error fires because passthrough is then CORRECT for all of them, and this half silently stops
  // measuring while still printing a verdict.
  // WHICH exempt class emptied the denominator is DERIVED, not assumed — the same repair the
  // aggregate line got, one level up. `retentionChecked === 0` is reached by two paths with opposite
  // stories: the `!eligible` branch (genuinely under both thresholds) and the MIN_LINES branch, whose
  // fixtures are OVER a threshold and exempted anyway. Saying "every fixture was under the Generic
  // thresholds" about the second is false, and an all-exempt corpus would print exactly that. The
  // under-threshold-only wording is kept verbatim so the reachable-today case is unchanged.
  const onlyUnderThreshold = notScoredUnderThreshold.length === notScored.length;
  const onlyMinLines = notScoredMinLines.length > 0 && notScoredMinLines.length === notScored.length;
  if (onlyUnderThreshold) {
    console.error(
      "RETENTION: NO EVIDENCE — every fixture was under the Generic thresholds, so nothing was cut and",
    );
  } else if (onlyMinLines) {
    console.error(
      `RETENTION: NO EVIDENCE — every fixture was OVER a Generic threshold but under truncate's` +
        ` MIN_LINES (${MIN_LINES}), which refuses to cut at any size, so nothing was cut and`,
    );
  } else {
    // The mixed case, and it must not enumerate only two of the three exempt classes: a corpus that
    // is part under-threshold and part already-inside-the-budget would otherwise be described by a
    // sentence naming MIN_LINES, which is not why any of it was exempt.
    console.error(
      `RETENTION: NO EVIDENCE — every fixture was exempt for one of the reasons listed above (` +
        `${notScoredUnderThreshold.length} under the Generic thresholds, ${notScoredMinLines.length}` +
        ` under truncate's MIN_LINES (${MIN_LINES}), ${notScoredNothingToCut.length} already inside` +
        ` the ${GENERIC_MAX_SHAPED_BYTES} B budget), so nothing was cut and`,
    );
  }
  console.error(
    "  this half measured nothing. Not scored as a pass. The corpus needs at least one fixture over",
  );
  if (onlyUnderThreshold) {
    console.error(
      "  the Generic line or byte threshold before this can say anything about retention.",
    );
  } else {
    // Naming both requirements, because in the exempt case raising the payload over a threshold is
    // not enough on its own — truncation still declines under MIN_LINES.
    console.error(
      `  the Generic line or byte threshold AND at least ${MIN_LINES} lines long before this can say` +
        ` anything about retention.`,
    );
  }
} else {
  console.log("RETENTION: PASS");
}
if (hookErrors > 0 || hookLivenessErrors > 0) {
  // INVALID, never PASS and never NO EVIDENCE. Both causes mean the run cannot be read: one says the
  // hook did not work, the other says it worked and then declined to shape a payload it was obliged
  // to shape. Either way the PASSTHROUGH lines above are unproven and no number here is a result.
  console.error(
    `SHIPPING-PATH RETENTION: INVALID (${hookErrors} errored, ${hookLivenessErrors} failed the` +
      ` liveness check) — a measurement from a broken instrument is not a result.`,
  );
  if (hookErrors > 0) {
    console.error("  The hook failed open on some fixture(s), so their PASSTHROUGH above is unproven.");
  }
  if (hookLivenessErrors > 0) {
    console.error(
      "  Some fixture(s) were OVER their profile's thresholds and still came back unshaped. That is a",
    );
    console.error(
      "  dead shaping stage laundered into a legitimate-looking PASSTHROUGH by post.rs's over-budget",
    );
    console.error(
      "  refusal — not evidence about retention. Fix the shaper (or the profile), not this check.",
    );
  }
  failed = true;
} else if (hookFailures > 0) {
  console.error(
    `SHIPPING-PATH RETENTION: FAIL (${hookFailures} marker(s) dropped under the real profile)`,
  );
  failed = true;
} else if (hookChecked === 0 && hookUnattributableFixtures > 0) {
  // The shipping half's copy of the gate above, for the same measured reason and with the same
  // discrimination. Both halves reach zero-scored together under a dead shaper, so both needed one —
  // and note that for the EXIT CODE the two gates mask each other (either alone makes the run RED),
  // which is why each is proven by the verdict LINE it controls rather than by the exit status.
  console.error(
    `SHIPPING-PATH RETENTION: INVALID (${hookUnattributableFixtures} fixture(s) NOT ATTRIBUTABLE and nothing`,
  );
  console.error(
    "  scored) — this half adjudicated nothing it can stand behind. Not scored as a pass.",
  );
  failed = true;
} else if (hookChecked === 0) {
  // STAYS GREEN, deliberately: a healthy binary whose corpus is genuinely past every threshold, with
  // ZERO unattributable fixtures, has measured nothing but has hidden nothing either. Whether a corpus
  // that can measure nothing should itself fail is a CORPUS-ADEQUACY question and a 1.9b prerequisite —
  // it belongs in the owner decision packet, not in a verdict branch decided here. Recorded rather than
  // solved: today a 1.9b retune past every fixture would print GREEN at exit 0 having measured nothing,
  // and this comment is the flag on it.
  console.error(
    "SHIPPING-PATH RETENTION: NO EVIDENCE — every fixture was passthrough under its own profile or",
  );
  console.error(
    "  structurally ineligible (non-zero exit), so this half measured nothing. Not scored as a",
  );
  console.error(
    "  pass. The corpus needs a fixture that exits ZERO and is genuinely over its profile's",
  );
  console.error("  threshold before this can say anything.");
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
// Silent when disk and manifest agree, which they do 6/6 today — this leg was required to add an
// instrument check without moving a single measurement, so a clean run reads exactly as it did
// before. It is a hard failure rather than a warning because an unscanned fixture makes every ratio
// above quietly incomplete, and the person who added the directory is the one who needs to see it.
// The adjudication pin's verdict. A fixture that moved class is an INSTRUMENT failure, not a
// measurement: whatever it used to prove, it is no longer proving, and the run must not pass on the
// strength of the fixtures that happened to stay put.
if (adjudicationMismatches.length > 0) {
  console.error(
    `FIXTURE ADJUDICATION: FAIL (${adjudicationMismatches.length} fixture/half pair(s) did not land where`,
  );
  console.error("  markers.json records - see the ERROR line(s) above)");
  for (const m of adjudicationMismatches) {
    console.error(`    ${m}`);
  }
  failed = true;
}
if (manifestMismatches > 0) {
  console.error(
    `FIXTURE MANIFEST: FAIL (${manifestMismatches} mismatch(es) between markers.json and the fixture`,
  );
  console.error("  directories on disk — see the ERROR line(s) at the top of this run)");
  failed = true;
}

if (failed) {
  console.error("\nHarness is RED.");
  process.exit(1);
}
// The last line is what a skim or a CI badge reads, so it carries the qualifiers rather than
// letting "GREEN" stand for three assertions when one of them measured nothing. BOTH retention
// halves can reach zero-scored independently, so both are reported here — a GREEN whose Generic
// half scored nothing is exactly as hollow as one whose shipping half did.
const notes = [];
if (retentionChecked === 0) notes.push("retention: NO EVIDENCE");
if (hookErrors > 0 || hookLivenessErrors > 0) notes.push("shipping-path retention: INVALID");
else if (hookChecked === 0) notes.push("shipping-path retention: NO EVIDENCE");
console.log(`\nHarness is GREEN${notes.length > 0 ? ` (${notes.join("; ")})` : ""}.`);
