#!/usr/bin/env node
// Task 1.1 — CI-style checksum-assert: fails (non-zero exit) if any corpus fixture file
// drifts from what manifest.json recorded at freeze time. Run via `node check-checksums.mjs`.
import { readFileSync, readdirSync } from "node:fs";
import { createHash } from "node:crypto";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURES_DIR = join(HERE, "fixtures");
const manifest = JSON.parse(readFileSync(join(HERE, "manifest.json"), "utf8"));

function sha256(buf) {
  return createHash("sha256").update(buf).digest("hex");
}

let failures = 0;
for (const cmd of manifest.commands) {
  const dir = join(HERE, "fixtures", cmd.name);
  for (const [filename, expected] of Object.entries(cmd.files)) {
    const path = join(dir, filename);
    let buf;
    try {
      buf = readFileSync(path);
    } catch (e) {
      console.error(`FAIL ${cmd.name}/${filename}: file missing (${e.message})`);
      failures++;
      continue;
    }
    const actualHash = sha256(buf);
    if (actualHash !== expected.sha256) {
      console.error(
        `FAIL ${cmd.name}/${filename}: sha256 mismatch (expected ${expected.sha256}, got ${actualHash})`
      );
      failures++;
      continue;
    }
    if (buf.length !== expected.bytes) {
      console.error(
        `FAIL ${cmd.name}/${filename}: byte-length mismatch (expected ${expected.bytes}, got ${buf.length})`
      );
      failures++;
      continue;
    }
  }
  if (!cmd["capture-mode"]) {
    console.error(`FAIL ${cmd.name}: capture-mode field missing (mandatory per [C3])`);
    failures++;
  }
}

// LOW (review): a pure per-manifest-entry checksum walk can't see a file that was ADDED
// to a fixture directory without also updating manifest.json (e.g. a stray capture
// artifact or an unmanifested recapture). Cross-check the directory listing against the
// manifest's own file list so drift-by-addition fails loudly too, not just drift-by-edit.
const manifestDirNames = new Set(manifest.commands.map((c) => c.name));
for (const dirent of readdirSync(FIXTURES_DIR, { withFileTypes: true })) {
  if (!dirent.isDirectory()) continue;
  if (!manifestDirNames.has(dirent.name)) {
    console.error(`FAIL: fixtures/${dirent.name} exists on disk but has no manifest.json entry.`);
    failures++;
  }
}
for (const cmd of manifest.commands) {
  const dir = join(FIXTURES_DIR, cmd.name);
  const manifestFiles = new Set(Object.keys(cmd.files));
  let onDisk;
  try {
    onDisk = readdirSync(dir);
  } catch {
    continue; // already reported as a missing-file failure above
  }
  for (const filename of onDisk) {
    if (!manifestFiles.has(filename)) {
      console.error(`FAIL ${cmd.name}/${filename}: file exists on disk but is not listed in manifest.json`);
      failures++;
    }
  }
}

if (failures > 0) {
  console.error(`\n${failures} corpus checksum failure(s) — a fixture drifted from manifest.json.`);
  process.exit(1);
}
console.log(`OK — all ${manifest.commands.length} corpus fixtures match manifest.json (checksums + directory listing).`);
