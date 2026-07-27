"use strict";

// The verify-then-install step of the postinstall fallback, factored out so it can be RUN.
//
// It used to live inline in postinstall.js, where the only thing guarding it was a Rust test
// grepping the source for `createHash("sha256")` and `throw`. That guard is worth having and is
// kept, but it cannot tell a `throw` from a `console.warn` on the same line — change one to the
// other and the test stays green while the fallback happily installs a tampered archive. This
// module exists so `npm/test/install-fallback.mjs` can drive the mismatch path for real, offline,
// against a locally built archive, and assert that nothing reaches the destination.
//
// Security posture, unchanged from where this code came from:
// - SHA-256, from the release's own checksum manifest. Not MD5, not SHA-1.
// - Verification happens BEFORE a single byte is written to the destination. That ordering is the
//   property under test: a mismatch must leave the destination untouched, not half-populated.
// - Both binaries or neither. An install with `mfd` and no `mfd-mcp` shapes output and cannot
//   recover any of it, which is worse than an install that plainly did not work.

const fs = require("fs");
const path = require("path");
const crypto = require("crypto");
const { execFileSync } = require("child_process");

const { BINARIES, exeName } = require("./resolve");

function sha256(buffer) {
  return crypto.createHash("sha256").update(buffer).digest("hex");
}

/**
 * Throw unless `buffer` hashes to `expected`.
 *
 * A digest mismatch is not a flaky download to retry past — it means the bytes are not the ones
 * the release manifest describes, and they are about to be marked executable and wired into the
 * user's shell hooks.
 */
function verifyDigest(buffer, expected, filename) {
  const got = sha256(buffer);
  const want = String(expected || "").toLowerCase();
  if (got !== want) {
    throw new Error(
      `checksum mismatch for ${filename}\n  expected ${want}\n  got      ${got}\n` +
        `Refusing to install. Nothing was written.`
    );
  }
  return got;
}

/** The expected SHA-256 for `filename`, from a `sha256sums.txt` body. */
function digestFromManifest(manifestText, filename) {
  for (const line of String(manifestText).split("\n")) {
    const match = line.trim().match(/^([0-9a-fA-F]{64})\s+\*?(.+)$/);
    if (match && match[2] === filename) {
      return match[1].toLowerCase();
    }
  }
  throw new Error(`${filename} is not listed in sha256sums.txt`);
}

function findFile(root, name) {
  for (const entry of fs.readdirSync(root, { withFileTypes: true })) {
    const full = path.join(root, entry.name);
    if (entry.isDirectory()) {
      const nested = findFile(full, name);
      if (nested) return nested;
    } else if (entry.name === name) {
      return full;
    }
  }
  return null;
}

/**
 * Extract using the platform's own `tar`.
 *
 * It ships with Windows 10 1803+ and with every macOS and Linux this targets, so shelling out
 * avoids an extraction dependency on a path that runs rarely.
 *
 * # What actually contains the extraction, stated precisely
 *
 * **`-C dest` is only a chdir. It is not a sandbox** — a member named `../../evil` would still
 * escape it. What contains the extraction is `tar`'s own refusal to write members containing
 * `..`, which both GNU tar and bsdtar do by default (GNU strips leading `/` and refuses `..`
 * unless `-P`; bsdtar the same unless `-P`). The digest check above is the other half: the
 * archive is the one the release manifest names, or nothing is extracted at all.
 *
 * Do not read `-C` as the safety property and swap in a JavaScript extractor on its strength. A
 * hand-rolled unpacker gets no such refusal for free, and this runs on bytes fetched over the
 * network and then marked executable.
 *
 * # The archive name is passed RELATIVE, via `cwd`, and that is not stylistic
 *
 * GNU tar reads a `-f` argument containing a colon as `host:path` and tries to reach it over the
 * network. On Windows every absolute path has one — so `tar -xzf C:\Users\…\manifold.tar.gz` dies
 * with `Cannot connect to C: resolve failed`. Windows' own bundled tar is bsdtar, which handles
 * drive letters fine, but Git for Windows puts GNU tar on PATH ahead of it in a great many
 * installs, and that is precisely the environment this fallback runs in.
 *
 * `--force-local` fixes it for GNU tar and is rejected by bsdtar, so it cannot be the answer.
 * Setting `cwd` and passing a bare filename removes the colon instead, which both accept. `-C` is
 * left absolute deliberately: it is a plain chdir in both implementations and gets no remote
 * parsing.
 *
 * Found by `npm/test/install-fallback.mjs` on its first run — the source-grep that guarded this
 * code before could not have.
 */
function extract(archivePath, dest) {
  fs.mkdirSync(dest, { recursive: true });
  execFileSync("tar", ["-xzf", path.basename(archivePath), "-C", dest], {
    cwd: path.dirname(archivePath),
    stdio: "pipe",
  });
}

/**
 * Verify `archive`, then install both binaries into `destDir`.
 *
 * Throws on a digest mismatch or a missing binary, and in both cases `destDir` is left exactly as
 * it was found — the staging directory under `tmpDir` absorbs everything until the last step.
 */
function installArchive({ archive, expectedDigest, filename, destDir, tmpDir }) {
  // FIRST. Nothing below this line may run on unverified bytes.
  verifyDigest(archive, expectedDigest, filename);

  const archivePath = path.join(tmpDir, filename);
  fs.writeFileSync(archivePath, archive);
  const staging = path.join(tmpDir, "unpacked");
  extract(archivePath, staging);

  // Resolve BOTH before copying either, so a half install is refused rather than half performed.
  const found = BINARIES.map((binary) => {
    const file = exeName(binary);
    const at = findFile(staging, file);
    if (!at) {
      throw new Error(`${file} was not in ${filename}; refusing a half install`);
    }
    return { file, at };
  });

  fs.mkdirSync(destDir, { recursive: true });
  for (const { file, at } of found) {
    const out = path.join(destDir, file);
    fs.copyFileSync(at, out);
    if (process.platform !== "win32") {
      fs.chmodSync(out, 0o755);
    }
  }
  return found.map((f) => path.join(destDir, f.file));
}

module.exports = { sha256, verifyDigest, digestFromManifest, installArchive, extract, findFile };
