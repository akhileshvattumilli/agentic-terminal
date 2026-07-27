#!/usr/bin/env node
// Task 1.1 — corpus freeze + class taxonomy.
//
// Builds bench/corpus/manifest.json from the committed fixtures. Run this ONLY when
// intentionally adding/recapturing a fixture; otherwise use check-checksums.mjs (CI-style,
// asserts the manifest still matches the files on disk — the anti-p-hack guard).
//
// "Noisy" (per the roadmap 1.1 acceptance, applied here — NOT re-tuned): a fixture is noisy if
// redundant-line-ratio >= 30% OR raw tokens >= 2000/invocation. [C3]: this must be validated
// against PIPE-mode captures, not TTY-mode assumptions — every fixture below has
// capture-mode: "pipe" and the classification is computed directly from those bytes, so the
// threshold is being checked against the real thing P0 falsified (TTY-mode inflation), not
// reasserted from the pre-P0 intuition.
import { readFileSync, writeFileSync, existsSync, readdirSync, statSync } from "node:fs";
import { createHash } from "node:crypto";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURES_DIR = join(HERE, "fixtures");

let localTokenizer = null;
async function countTokens(text) {
  if (!localTokenizer) localTokenizer = await import("@anthropic-ai/tokenizer");
  return localTokenizer.countTokens(text);
}

function sha256(buf) {
  return createHash("sha256").update(buf).digest("hex");
}

function redundantLineRatio(text) {
  // Blank lines are excluded: a single leading/trailing newline on a short fixture
  // (e.g. npm's 2-line install summary) otherwise reads as "40% redundant" purely from
  // incidental empty-line duplication, not genuine repeated-content noise (progress
  // bars, repeated stack frames, etc.) the ratio is meant to detect.
  const lines = text.split("\n").filter((l) => l.length > 0);
  if (lines.length === 0) return 0;
  const counts = new Map();
  for (const l of lines) counts.set(l, (counts.get(l) ?? 0) + 1);
  let redundant = 0;
  for (const [, n] of counts) if (n > 1) redundant += n;
  return redundant / lines.length;
}

// One entry per corpus fixture. `source-command` and `captured-date` are the literal
// provenance record required by 1.1; capture-mode is mandatory per [C3].
const FIXTURE_DEFS = [
  {
    name: "package-manager-install",
    class: "package-manager-install",
    "source-command": "npm install --no-audit --no-fund",
    "cwd-description":
      "Fresh scratch npm project (package.json only, no prior node_modules/lockfile) depending on express/lodash/axios/moment/chalk + devDependency jest. Cold install, no warm-cache shortcut.",
    "captured-date": "2026-07-26",
    "capture-mode": "pipe",
  },
  {
    name: "compiler-build-verbose",
    class: "compiler-build-verbose",
    "source-command": "cargo build --verbose",
    "cwd-description":
      "Fresh scratch Rust binary crate (serde + serde_json deps) built from a clean target/ dir, so cargo/rustc emit their full verbose per-crate invocation log. Substituted for tsc per the track brief (tsc requires a local devDependency install not readily available; cargo is native to this workspace's own stack).",
    "captured-date": "2026-07-26",
    "capture-mode": "pipe",
  },
  {
    name: "test-runner-failure",
    class: "test-runner-failure",
    "source-command": "cargo test --verbose",
    "cwd-description":
      "Scratch Rust crate, 6 tests: 4 passing, 2 deliberately-wrong assertions producing real panics/tracebacks (MARKER_EARLY in test_add_wrong_expectation, MARKER_LATE in test_word_count_wrong). Substituted for pytest (not installed on this machine — no venv, no global pytest binary).",
    "captured-date": "2026-07-26",
    "capture-mode": "pipe",
  },
  {
    name: "vcs-log",
    class: "vcs-log",
    "source-command": "git log --stat -n 30",
    "cwd-description":
      "This repository's own history (agentic-terminal, worktree leg/p1-fixture) at HEAD 4fb3005405ba80c312647856006d280420c1770c. Read-only; no clone needed since the repo itself has real multi-file commit history.",
    "captured-date": "2026-07-26",
    "capture-mode": "pipe",
  },
  {
    name: "generic-noisy-other",
    class: "generic-noisy-other",
    "source-command": "cargo clippy --all-targets",
    "cwd-description":
      "Scratch Rust crate deliberately written with common lint triggers (needless_return, ptr_arg, let_and_return, len_zero, single_match, redundant clone/to_string). Chosen as the sixth class because it is genuinely noisy but is neither an install, a build, a test run, a VCS command, nor a container build.",
    "captured-date": "2026-07-26",
    "capture-mode": "pipe",
  },
  {
    name: "container-build",
    class: "container-build",
    "source-command": "docker build --no-cache --progress=plain -t mfd-corpus-fixture:latest .",
    "cwd-description":
      "Scratch Dockerfile, alpine:3.20 base + 3 RUN layers (apk installs, generated files, os-release dump). First attempt hit the same transient production.cloudfront.docker.com blob-copy flake P0 documented; succeeded on immediate retry (same as P0's precedent) — recorded here rather than silently omitted.",
    "captured-date": "2026-07-26",
    "capture-mode": "pipe",
  },
];

const NOISY_TOKEN_THRESHOLD = 2000;
const NOISY_REDUNDANCY_THRESHOLD = 0.3;

const commands = [];
for (const def of FIXTURE_DEFS) {
  const dir = join(FIXTURES_DIR, def.name);
  const stdoutPath = join(dir, "raw.stdout.txt");
  const stderrPath = join(dir, "raw.stderr.txt");
  const exitPath = join(dir, "exit-code.txt");
  if (!existsSync(stdoutPath)) throw new Error(`missing fixture: ${stdoutPath}`);

  const stdoutBuf = readFileSync(stdoutPath);
  const stderrBuf = readFileSync(stderrPath);
  const exitCode = readFileSync(exitPath, "utf8").trim();
  const combinedText = stdoutBuf.toString("utf8") + stderrBuf.toString("utf8");

  const rawTokens = await countTokens(combinedText);
  const ratio = redundantLineRatio(combinedText);
  const noisy = rawTokens >= NOISY_TOKEN_THRESHOLD || ratio >= NOISY_REDUNDANCY_THRESHOLD;

  commands.push({
    name: def.name,
    class: def.class,
    "source-command": def["source-command"],
    "cwd-description": def["cwd-description"],
    "captured-date": def["captured-date"],
    "capture-mode": def["capture-mode"],
    "exit-code": exitCode === "" ? null : Number(exitCode),
    // Every file in the fixture directory is checksummed, not just the 3 raw capture
    // files — the recipe files (Cargo.toml, Dockerfile, source, etc.) are provenance
    // that should drift-check too, and check-checksums.mjs's directory-listing
    // cross-check (review LOW fix) needs every on-disk file accounted for here or it
    // would false-positive on them.
    files: Object.fromEntries(
      readdirSync(dir)
        .filter((f) => statSync(join(dir, f)).isFile())
        .map((f) => {
          const buf = readFileSync(join(dir, f));
          return [f, { bytes: buf.length, sha256: sha256(buf) }];
        })
    ),
    metrics: {
      raw_tokens: rawTokens,
      redundant_line_ratio: Number(ratio.toFixed(4)),
    },
    noisy,
  });
}

const manifest = {
  "captured-date": "2026-07-26",
  environment: {
    os: "Windows 11 Pro 10.0.26200 (Git Bash / MSYS)",
    node: process.version,
    cargo: "1.97.1",
    git: "2.54.0.windows.1",
    docker: "29.6.1",
  },
  "capture-method":
    "Every command was spawned via redirection with no TTY/PTY attached: `<cmd> > raw.stdout.txt 2> raw.stderr.txt; echo $? > exit-code.txt` — the same pipe-mode method as bench/canonical, and exactly what Claude Code's Bash tool actually presents to a PostToolUse hook.",
  classes: [
    "package-manager-install",
    "container-build",
    "test-runner-failure",
    "vcs-log",
    "compiler-build-verbose",
    "generic-noisy-other",
  ],
  "noisy-definition": {
    rule: "raw_tokens >= 2000 OR redundant_line_ratio >= 0.30, where redundant_line_ratio excludes blank lines from both the numerator and denominator before computing the duplicate-line fraction",
    "token-backend": "@anthropic-ai/tokenizer (local, pinned 0.0.4) — PROVISIONAL, same caveat as bench/canonical (no ANTHROPIC_API_KEY on this machine)",
    note:
      "[C3] Re-derived against PIPE-mode captures only (all 6 fixtures below are capture-mode: pipe). P0 axis (b) showed TTY-mode assumptions inflate the expected noise; this threshold is checked directly against pipe reality, not reasserted from that inflated intuition.",
  },
  commands,
};

writeFileSync(join(HERE, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
console.log("manifest.json written.");
for (const c of commands) {
  console.log(`  ${c.name}: ${c.metrics.raw_tokens} tokens, redundancy ${c.metrics.redundant_line_ratio} -> noisy=${c.noisy}`);
}
