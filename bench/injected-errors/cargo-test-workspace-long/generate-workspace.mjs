#!/usr/bin/env node
// Regenerates `workspace/` — the cargo workspace whose real execution produced this fixture's
// raw.stdout.txt / raw.stderr.txt.
//
// The sources are committed alongside this script, so nothing needs to run it to READ the fixture.
// It exists so the one number that was tuned — FILLER_TESTS — is recorded as a decision with its
// reasoning attached, rather than being an unexplained 176 in two generated files. See README.md.
//
//   node bench/injected-errors/cargo-test-workspace-long/generate-workspace.mjs
//
// It writes only inside `workspace/` and never runs cargo. Capture is a separate, manual step
// (README.md records the exact command).
import { mkdirSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const WS = join(HERE, "workspace");

// Passing tests per filler crate.
//
// TUNED, and this is the only tuned number in the fixture. The target band is narrow and both
// edges are real:
//
//   > 400 lines  — ShapeProfile::TestRunnerFailure's line_threshold (crates/shape/src/opts.rs).
//                  Below it the payload is passthrough and measures nothing, which is the exact
//                  state all four older fixtures are in.
//   < 20,833 B   — CC_PERSISTENCE_FLOOR_BYTES (crates/shape/src/opts.rs). At or above it real
//                  Claude Code persists the output and hands the model a `<persisted-output>`
//                  preview instead of inline stdout — a payload shape harness.mjs does not model,
//                  so a fixture up there would be measuring a situation the harness misrepresents.
//
// Eligibility is lines OR bytes (crates/shape/src/lib.rs `is_eligible`), so clearing 400 lines is
// enough; there is no need to also cross the 20,480 B byte threshold, and staying well under it
// buys margin against the floor. Measured numbers are in README.md — this value was tuned DOWN
// from 176 (which captured at 516 lines / 18,883 B, only 1,950 B clear of the floor) to trade
// surplus line margin for byte margin, since the floor is the edge that breaks the harness.
const FILLER_TESTS = 143;

// Crate names are load-bearing. `cargo test --workspace` runs member test binaries in ALPHABETICAL
// order by package name, NOT in the order listed in `members`, so the names alone decide where each
// failure lands in the combined output:
//
//   aa-head-failure  ->  early    (first binary, 3 tests, so its failure block is near line 12)
//   alpha-filler     ->  FILLER_TESTS passing tests
//   textutils        ->  mid      (bracketed by the two fillers — inherited from task1's design)
//   zeta-filler      ->  FILLER_TESTS passing tests
//   zz-tail-failure  ->  late     (last binary before the doc-test runs)
//
// The counts above name the constant rather than repeating its value: they read "176" until
// 2026-07-28, stale from the documented tune-down to 143, while README.md had the right figure.
// A comment that exists to record the one tuned constant as a decision must not be able to
// disagree with it.
//
// Renaming any of them silently moves a marker to a different position and the fixture stops
// testing what markers.json says it tests.
const CRATES = ["aa-head-failure", "alpha-filler", "textutils", "zeta-filler", "zz-tail-failure"];

function write(relPath, contents) {
  const full = join(WS, relPath);
  mkdirSync(dirname(full), { recursive: true });
  writeFileSync(full, contents);
}

// --- workspace root ------------------------------------------------------------------------

write(
  "Cargo.toml",
  `[workspace]
# Member order here is NOT the run order — see generate-workspace.mjs. \`cargo test --workspace\`
# runs test binaries in alphabetical order by PACKAGE NAME, which is what places the three
# deliberate failures at the early / mid / late positions markers.json asserts against.
members = ${JSON.stringify(CRATES)}
resolver = "2"
`,
);

// `Cargo.lock` is ignored rather than committed (task1's copy commits one). This workspace has no
// external dependencies, so the lock carries nothing a reader needs and it is not written by this
// script — committing it would leave an artifact that regenerating silently invalidates.
write(".gitignore", "/target\n/Cargo.lock\n");

function cargoToml(name) {
  return `[package]
name = "${name}"
version = "0.1.0"
edition = "2021"
`;
}

for (const name of CRATES) write(`${name}/Cargo.toml`, cargoToml(name));

// --- the two filler crates -----------------------------------------------------------------
//
// Inherited verbatim from bench/tasks/repos/task1-cargo-mid-test-failure (read-only original).
// Their only job is volume with SHORT test names: `test test_001_ok ... ok` is 24 B with the CRLF
// this capture carries, so 352 of them add ~8.4 KB — enough to clear 400 lines while leaving the
// byte total far below the persistence floor. A workspace with long descriptive test names cannot
// hit that band at all.

for (const name of ["alpha-filler", "zeta-filler"]) {
  const crateIdent = name.replace(/-/g, "_");
  write(`${name}/src/lib.rs`, "pub fn identity(n: i32) -> i32 { n }\n");
  let tests = `use ${crateIdent}::identity;\n`;
  for (let i = 1; i <= FILLER_TESTS; i++) {
    const n = String(i).padStart(3, "0");
    tests += `\n#[test]\nfn test_${n}_ok() {\n    assert_eq!(identity(${i}), ${i});\n}\n`;
  }
  write(`${name}/tests/generated.rs`, tests);
}

// --- the three failing crates ----------------------------------------------------------------
//
// Every failure is a REAL bug in a REAL function that a REAL assertion catches — the same
// construction task1 uses for textutils, not an `assert!(false)` or an injected marker string. The
// panic text each one produces IS the marker: losing that line loses the fact.
//
// In every crate most tests pass with the bug present, so the trailing `error: N targets failed`
// summary tells you which PACKAGE broke but not which test or on what input. That detail exists
// only in the failure block, which is what shaping is being asked to preserve.

write(
  "aa-head-failure/src/lib.rs",
  `/// Whether a line of \`len\` characters fits in \`budget\`.
///
/// Off-by-one: a line that exactly fills the budget does fit, but \`<\` reports it as overflowing.
pub fn fits_within(len: usize, budget: usize) -> bool {
    len < budget
}
`,
);

write(
  "aa-head-failure/tests/generated.rs",
  `use aa_head_failure::fits_within;

// Two of these pass with the bug present — it only shows up on an exact fit.

#[test]
fn a_short_line_fits() {
    assert!(fits_within(10, 80));
}

#[test]
fn an_overlong_line_does_not_fit() {
    assert!(!fits_within(120, 80));
}

#[test]
fn an_exact_fit_is_allowed() {
    assert!(fits_within(80, 80));
}
`,
);

// textutils, verbatim from task1. The bug (`.chars()` compared against its own reverse without
// case folding, in a function whose name promises case-insensitivity) and all twelve tests are
// unchanged, so the mid marker is literally the one task1 was built around.
write(
  "textutils/src/lib.rs",
  `pub fn is_palindrome_ignore_case(s: &str) -> bool {
    s.chars().eq(s.chars().rev())
}
`,
);

write(
  "textutils/tests/generated.rs",
  `use textutils::is_palindrome_ignore_case;

// Eleven of these pass even with the bug present, because the bug only affects inputs whose
// case differs from their reverse. Knowing from the trailing \`error: 3 targets failed\` line that
// THIS package failed therefore does not tell you which test failed or on what input -- that
// detail lives only in the block that head/tail shaping elides.

#[test]
fn lowercase_palindrome_racecar() {
    assert!(is_palindrome_ignore_case("racecar"));
}

#[test]
fn lowercase_palindrome_level() {
    assert!(is_palindrome_ignore_case("level"));
}

#[test]
fn lowercase_palindrome_rotor() {
    assert!(is_palindrome_ignore_case("rotor"));
}

#[test]
fn single_character_is_a_palindrome() {
    assert!(is_palindrome_ignore_case("a"));
}

#[test]
fn empty_string_is_a_palindrome() {
    assert!(is_palindrome_ignore_case(""));
}

#[test]
fn two_identical_characters() {
    assert!(is_palindrome_ignore_case("aa"));
}

#[test]
fn plain_word_is_not_a_palindrome() {
    assert!(!is_palindrome_ignore_case("benchmark"));
}

#[test]
fn near_miss_is_not_a_palindrome() {
    assert!(!is_palindrome_ignore_case("racecax"));
}

#[test]
fn two_different_characters() {
    assert!(!is_palindrome_ignore_case("ab"));
}

#[test]
fn longer_non_palindrome() {
    assert!(!is_palindrome_ignore_case("benchmark"));
}

#[test]
fn all_uppercase_palindrome() {
    assert!(is_palindrome_ignore_case("XYZYX"));
}

#[test]
fn mixed_case_palindrome() {
    assert!(is_palindrome_ignore_case("Racecar"));
}
`,
);

write(
  "zz-tail-failure/src/lib.rs",
  `/// Sum of \`1..=n\`.
///
/// Off-by-one: the range is exclusive, so the last term is dropped.
pub fn sum_to(n: u32) -> u32 {
    (1..n).sum()
}
`,
);

write(
  "zz-tail-failure/tests/generated.rs",
  `use zz_tail_failure::sum_to;

// Two of these pass with the bug present: the empty case is genuinely 0 either way, and dropping
// the last term does not break monotonicity.

#[test]
fn an_empty_range_sums_to_zero() {
    assert_eq!(sum_to(0), 0);
}

#[test]
fn the_sum_is_monotonic() {
    assert!(sum_to(5) >= sum_to(4));
}

// \`assert_eq!\` rather than \`assert!\` on purpose: this is the one marker in the fixture that
// carries expected-vs-actual VALUES, so a shaping bug that keeps the test name but cuts the value
// lines is visible here and nowhere else.
#[test]
fn the_sum_to_four_is_ten() {
    assert_eq!(sum_to(4), 10);
}
`,
);

console.log(`wrote ${WS} — ${CRATES.length} crates, ${FILLER_TESTS} filler tests per filler crate`);
