#!/usr/bin/env node
// Task 1.9b — command -> corpus class, for per-class reporting.
//
// KNOWN DUPLICATION, recorded rather than hidden: the authoritative classifier is Rust,
// `crates/mfd/src/hook/profile.rs::profile_of`, and it is not reachable from a script — `mfd` has
// no `classify` subcommand and the class is not recorded in the envelope (`Envelope::FIELDS` was
// frozen at 1.3f without it). So the harness needs its own mapping to bucket results by class.
//
// Two things bound the divergence risk that creates:
//
//   1. **Scope.** Only the four allowlisted prefixes are mirrored — `cargo`, `git`, `docker`,
//      `npm` (plus npm's siblings, which cost nothing). In production the success hook fires only
//      for those, so no other command can appear in the store, and mirroring the whole Rust table
//      would be duplicating code that can never be exercised here. Anything else returns
//      `generic`, and the report prints how many commands landed there so an unexpected pile-up
//      is visible rather than silent.
//   2. **A cross-check against an authoritative source.** `selftest.mjs` runs every
//      `source-command` in the frozen `bench/corpus/manifest.json` through this function and
//      requires the declared class back. That manifest is the same artifact the Rust side's own
//      `profile_of` coverage test asserts against (6/6), so the two are pinned to one reference
//      rather than to each other.
//
// The clean fix is an `mfd classify <cmd>` subcommand or a `profile` field in the envelope, which
// would delete this file. Both are outside this track's ownership (`crates/**`), so it is reported,
// not taken.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));

/// Class names are `ShapeProfile::as_str()` verbatim (crates/shape/src/opts.rs) and are the same
/// strings `bench/corpus/manifest.json` uses in its `classes` array.
export const CLASSES = [
  "package-manager-install",
  "container-build",
  "test-runner-failure",
  "vcs-log",
  "compiler-build-verbose",
  "generic-noisy-other",
  "generic",
];

/// Split on shell control operators, the way CC's own permission matcher does. Probe P4 found the
/// matcher decomposes compound, env-prefixed and piped commands, so `cd x && cargo test` really
/// does fire the `Bash(cargo *)` entry — a classifier that only looked at the leading word would
/// call half the corpus `cd`.
///
/// Deliberately simpler than the Rust `split_segments` (which tracks quoting): a control operator
/// inside a quoted string would split wrongly here. That costs a misclassification in the report,
/// never a wrong shaping decision, because nothing in this file feeds the product.
function splitSegments(command) {
  return String(command)
    .split(/\|\||&&|[;|&\n]/)
    .map((s) => s.trim())
    .filter(Boolean);
}

/// Strip a directory prefix and a Windows executable extension: `./node_modules/.bin/jest` and
/// `C:/Program Files/nodejs/npm.cmd` are `jest` and `npm`.
function leafName(raw) {
  const leaf = raw.split(/[/\\]/).pop() ?? raw;
  return leaf.replace(/\.(exe|cmd|bat|ps1)$/i, "");
}

/// Words of one segment, with leading `K=V` assignments dropped (`GIT_PAGER=cat git log`).
/// Quotes are stripped rather than parsed; see the note on splitSegments.
function words(segment) {
  const raw = segment.match(/(?:[^\s"']+|"[^"]*"|'[^']*')+/g) ?? [];
  const cleaned = raw.map((w) => w.replace(/["']/g, ""));
  let i = 0;
  while (i < cleaned.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(cleaned[i])) i++;
  return cleaned.slice(i);
}

function classifySegment(segment) {
  const w = words(segment);
  if (w.length === 0) return "generic";
  const program = leafName(w[0]);

  // Candidate subcommands: non-flag words before the first long flag. Same rule as the Rust side,
  // and for the same reason — taking only the first non-flag word misreads `git -C /repo log`,
  // while scanning every non-flag word picks up long-flag VALUES (`cargo build --features test`
  // would look like a test run).
  const args = [];
  for (const word of w.slice(1)) {
    if (word.startsWith("--")) break;
    if (!word.startsWith("-")) args.push(word);
  }
  const has = (...set) => args.some((a) => set.includes(a));

  switch (program) {
    case "cargo":
      // Test first: for a command naming both, the failure output is what matters.
      if (has("test", "bench", "nextest")) return "test-runner-failure";
      if (has("build", "check", "rustc", "doc")) return "compiler-build-verbose";
      if (has("install", "add", "fetch", "update")) return "package-manager-install";
      return "generic-noisy-other";
    case "npm":
    case "pnpm":
    case "yarn":
    case "bun":
      if (has("test", "t")) return "test-runner-failure";
      if (has("run", "run-script", "exec", "dlx")) return "generic-noisy-other";
      return "package-manager-install";
    case "docker":
    case "podman":
    case "buildah":
    case "nerdctl":
      return has("build", "buildx", "compose") ? "container-build" : "generic-noisy-other";
    case "docker-compose":
      return "container-build";
    case "git":
      return has("log", "diff", "show", "blame", "reflog") ? "vcs-log" : "generic-noisy-other";
    default:
      // Everything the allowlist cannot admit. Mirroring the rest of the Rust table here would be
      // duplicating unreachable code — see the header note.
      return "generic";
  }
}

/// Classify a whole command line. First recognized tool wins, matching the Rust rule: in a
/// pipeline the interesting output is usually the producer's, and guessing between constituents is
/// worse than a stable, explainable rule.
export function classOf(command) {
  for (const segment of splitSegments(command)) {
    const c = classifySegment(segment);
    if (c !== "generic") return c;
  }
  return "generic";
}

/// The frozen corpus's own command -> class pairs, used by selftest.mjs as the authoritative
/// cross-check. Exported here so the path to the manifest lives in exactly one place.
export function corpusPairs() {
  const manifest = JSON.parse(readFileSync(join(HERE, "..", "corpus", "manifest.json"), "utf8"));
  return manifest.commands.map((c) => ({ command: c["source-command"], class: c.class }));
}
