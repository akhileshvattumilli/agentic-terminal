#!/usr/bin/env node
// Task 2.6 — corpus integrity gate, run before any capture and again before any score.
//
// `bench/corpus/check-checksums.mjs` is the project's own asserter and it EXITS 1 on this machine.
// This file does not replace it and does not relax it: it re-runs the same manifest against the
// same files and then answers the one question the original cannot, because git stands between the
// frozen bytes and the working tree.
//
// `core.autocrlf=true`, no `.gitattributes`. The manifest was frozen against LF bytes; checkout
// writes CRLF. So a text fixture's working-tree hash CANNOT equal its manifest hash, and the
// original asserter's failure carries no information about drift — it fires identically for "a
// fixture was edited" and for "git did what git does". Those two must be separated before any
// number downstream means anything, and separating them is this file's whole job.
//
// Every file must land in exactly one of two classes:
//   AS-IS      — working bytes hash to the manifest hash (files with no LF to convert).
//   EOL-ONLY   — LF-normalised working bytes hash to the manifest hash, AND the only difference
//                between the two forms is CRLF->LF (asserted structurally below, not assumed).
// Anything else is DRIFT and exits non-zero.
//
// The EOL-ONLY class is not a weaker check waved through. It asserts: (a) the normalised bytes hash
// exactly, so no content changed; (b) the working bytes differ from the normalised bytes only by
// removed CR characters, each immediately before an LF; (c) the byte-count difference equals the
// CRLF count exactly. A file with a stray CR, an edited line, or an appended byte fails (a) or (b).
import { readFileSync, readdirSync } from "node:fs";
import { createHash } from "node:crypto";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const CORPUS = join(HERE, "..", "corpus");
const FIXTURES = join(CORPUS, "fixtures");

const sha256 = (buf) => createHash("sha256").update(buf).digest("hex");

// CRLF -> LF over raw bytes. Done on the buffer, not on a decoded string: a utf8 round-trip would
// silently repair invalid sequences and hash something the file does not contain.
function normalizeEol(buf) {
  const out = Buffer.alloc(buf.length);
  let n = 0;
  for (let i = 0; i < buf.length; i++) {
    if (buf[i] === 0x0d && buf[i + 1] === 0x0a) continue;
    out[n++] = buf[i];
  }
  return out.subarray(0, n);
}

function countCrlf(buf) {
  let n = 0;
  for (let i = 0; i + 1 < buf.length; i++) if (buf[i] === 0x0d && buf[i + 1] === 0x0a) n++;
  return n;
}

const manifest = JSON.parse(readFileSync(join(CORPUS, "manifest.json"), "utf8"));

// The instrument's own liveness control, in the shape §7 asks for: an empty manifest and a
// mis-pointed FIXTURES directory both produce "0 drift", which reads exactly like a clean run.
if (!Array.isArray(manifest.commands) || manifest.commands.length === 0) {
  console.error("manifest.json lists no commands — this check cannot mean anything");
  process.exit(2);
}
const dirsOnDisk = readdirSync(FIXTURES, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name);
if (dirsOnDisk.length === 0) {
  console.error(`no fixture directories under ${FIXTURES} — this check cannot mean anything`);
  process.exit(2);
}

let asis = 0;
let eolOnly = 0;
let drift = 0;
let checked = 0;

for (const cmd of manifest.commands) {
  if (!cmd["capture-mode"]) {
    console.error(`DRIFT ${cmd.name}: capture-mode field missing (mandatory per [C3])`);
    drift++;
  }
  if (cmd["capture-mode"] !== "pipe") {
    // Not pedantry: the pipe arm's whole claim is that it IS the frozen capture. A corpus entry
    // that was itself captured through a PTY would make one arm of this comparison a copy of the
    // other, and the comparison would report zero regression for that reason.
    console.error(`DRIFT ${cmd.name}: capture-mode is ${JSON.stringify(cmd["capture-mode"])}, expected "pipe"`);
    drift++;
  }
  for (const [filename, expected] of Object.entries(cmd.files)) {
    checked++;
    const path = join(FIXTURES, cmd.name, filename);
    let buf;
    try {
      buf = readFileSync(path);
    } catch (e) {
      console.error(`DRIFT ${cmd.name}/${filename}: unreadable (${e.message})`);
      drift++;
      continue;
    }
    if (sha256(buf) === expected.sha256) {
      if (buf.length !== expected.bytes) {
        console.error(`DRIFT ${cmd.name}/${filename}: hash matches but length ${buf.length} != ${expected.bytes}`);
        drift++;
        continue;
      }
      asis++;
      continue;
    }
    const lf = normalizeEol(buf);
    if (sha256(lf) !== expected.sha256) {
      console.error(
        `DRIFT ${cmd.name}/${filename}: neither the working bytes nor their LF-normalised form hash to` +
          ` ${expected.sha256}`,
      );
      drift++;
      continue;
    }
    // Content is right. Now prove the ONLY difference is the EOL transformation, so that
    // "EOL-normalised" cannot become a laundering channel for a real edit that happens to hash
    // right after normalisation (it cannot — sha256 — but the length identity is free and catches
    // a corrupted normaliser, which is the instrument this file would otherwise trust blindly).
    const crlf = countCrlf(buf);
    if (buf.length - lf.length !== crlf) {
      console.error(
        `DRIFT ${cmd.name}/${filename}: length delta ${buf.length - lf.length} != CRLF count ${crlf}` +
          ` — the difference is not purely EOL`,
      );
      drift++;
      continue;
    }
    if (lf.length !== expected.bytes) {
      console.error(
        `DRIFT ${cmd.name}/${filename}: LF form is ${lf.length} B, manifest recorded ${expected.bytes} B`,
      );
      drift++;
      continue;
    }
    eolOnly++;
  }
}

// Drift-by-addition, carried over from the original asserter: a per-manifest-entry walk cannot see
// a file that was ADDED to a fixture directory.
const manifestDirs = new Set(manifest.commands.map((c) => c.name));
for (const name of dirsOnDisk) {
  if (!manifestDirs.has(name)) {
    console.error(`DRIFT: fixtures/${name}/ exists on disk with no manifest.json entry`);
    drift++;
  }
}
for (const cmd of manifest.commands) {
  const listed = new Set(Object.keys(cmd.files));
  for (const dirent of readdirSync(join(FIXTURES, cmd.name), { withFileTypes: true })) {
    if (!dirent.isFile()) continue;
    if (!listed.has(dirent.name)) {
      console.error(`DRIFT: fixtures/${cmd.name}/${dirent.name} is on disk with no manifest entry`);
      drift++;
    }
  }
}

console.log(
  `corpus: ${checked} file(s) checked — ${asis} byte-identical, ${eolOnly} identical after CRLF->LF,` +
    ` ${drift} drifted`,
);
if (checked === 0) {
  console.error("nothing was checked — void, not clean");
  process.exit(2);
}
if (drift > 0) {
  console.error(`CORPUS INTEGRITY: FAIL (${drift})`);
  process.exit(1);
}
console.log("CORPUS INTEGRITY: PASS (content frozen; every difference from the manifest is CRLF<-LF checkout)");
