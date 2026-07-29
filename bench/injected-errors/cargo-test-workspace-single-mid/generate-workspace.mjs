#!/usr/bin/env node
// Regenerates `workspace/` for the CONTROL fixture.
//
// This is `bench/tasks/repos/task1-cargo-mid-test-failure/` — three crates, ONE failing test, in the
// middle — with nothing changed but the filler counts. It exists to answer one question about its
// sibling `cargo-test-workspace-long`, and it is deliberately as boring as possible: every
// difference from task1 is a number, not a design choice. See README.md.
//
//   node bench/injected-errors/cargo-test-workspace-single-mid/generate-workspace.mjs
//
// Writes only inside `workspace/` and never runs cargo. Capture is a separate manual step.
import { mkdirSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const WS = join(HERE, "workspace");

// Passing tests per filler crate — the ONLY tuned number, and the only thing that differs from
// task1 (which uses 110). Sized to clear `TestRunnerFailure`'s 400-line threshold, which is
// STRICTLY greater (`crates/shape/src/lib.rs:122-124`), so the bar is 401.
//
// Grown SYMMETRICALLY, both fillers by the same amount, because that is what keeps the single
// failure at the same relative position it occupies in task1. An asymmetric grow would move the
// marker and the fixture would stop being a control — see README.md's structural-equivalence check,
// which measures the position rather than assuming it.
//
// Bytes are incidental here and deliberately so: `--verbose` prints the workspace's absolute path
// once per compiled unit, so the byte total moves ~30 B per character of directory depth and is not
// a stable property of any fixture. Line counts do not move. Measured: 181 each lands the capture
// at 450 lines, matching its sibling exactly.
const FILLER_TESTS = 181;

// task1's own member list and its own comment, because the ordering is the whole design:
// `cargo test --workspace` runs test binaries in ALPHABETICAL order by package name, so
// `alpha-filler` and `zeta-filler` bracket `textutils` and put the one real failure in the MIDDLE
// of the combined output.
const CRATES = ["alpha-filler", "textutils", "zeta-filler"];

function write(relPath, contents) {
  const full = join(WS, relPath);
  mkdirSync(dirname(full), { recursive: true });
  writeFileSync(full, contents);
}

write(
  "Cargo.toml",
  `[workspace]
# Member ORDER IN THIS LIST IS NOT THE RUN ORDER. \`cargo test --workspace\` runs member test
# binaries in ALPHABETICAL order by package name, which is why the two filler crates are named
# \`alpha-filler\` and \`zeta-filler\`: they bracket \`textutils\` so the one real failure lands in the
# MIDDLE of the combined output, inside the region head/tail shaping elides. Renaming either filler
# to something that no longer sorts around \`textutils\` silently destroys what this fixture tests.
members = ${JSON.stringify(CRATES)}
resolver = "2"
`,
);

write(".gitignore", "/target\n/Cargo.lock\n");

for (const name of CRATES) {
  write(
    `${name}/Cargo.toml`,
    `[package]
name = "${name}"
version = "0.1.0"
edition = "2021"
`,
  );
}

// --- the two filler crates, verbatim from task1 except for the count ---------------------------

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

// --- textutils, byte-for-byte task1's -----------------------------------------------------------
//
// The bug (`.chars()` compared against its own reverse in a function whose name promises
// case-insensitivity) and all twelve tests are unchanged. Eleven of the twelve pass with the bug
// present, so the trailing `error: 1 target failed` line tells you the package and nothing else.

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
// case differs from their reverse. Knowing from the trailing \`error: 1 target failed\` line that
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

console.log(`wrote ${WS} — ${CRATES.length} crates, ${FILLER_TESTS} filler tests per filler crate`);
