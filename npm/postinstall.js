#!/usr/bin/env node
"use strict";

// The second half of the belt-and-suspenders: fetch the platform binaries when npm did not.
//
// # Why this exists at all
//
// `optionalDependencies` is the right mechanism and it is the one tried first. It is also not
// reliable on its own. npm bug #4828: a `package-lock.json` generated on one platform can cause
// npm to omit optional dependencies on another, silently — so a lockfile committed from a macOS
// laptop and installed in a Linux CI container yields an install with no binaries and no error.
// Manifold is a hook layer; an install that produces no binary produces a hook that fails to spawn
// on every Bash call.
//
// # What it deliberately does NOT do
//
// It does not fail the install. A postinstall that exits non-zero aborts `npm install` for the
// whole dependency tree, which is a wildly disproportionate response to "an optional accelerator
// could not be fetched". If this cannot get the binaries, it says so clearly and exits 0; the
// shims in `bin/` then print an actionable message the first time they are run.
//
// # Security posture
//
// - HTTPS only, with certificate verification LEFT ON. Nothing here touches
//   `rejectUnauthorized` or `NODE_TLS_REJECT_UNAUTHORIZED`.
// - Redirects are followed only to `https:` and only a bounded number of times.
// - The archive is verified against a **SHA-256** digest from the release's checksum file before
//   anything is written to `vendor/` or made executable. Not MD5, not SHA-1.
// - No credentials of any kind. Manifold's releases are public; if a private host is ever needed,
//   the token belongs in the environment and must not be written into this file.
// - Failures are reported, never swallowed silently.

// The verify-and-install step lives in lib/install.js so it can be exercised for real by
// npm/test/install-fallback.mjs. A source-grep cannot tell a `throw` from a `console.warn`.

const fs = require("fs");
const os = require("os");
const path = require("path");
const https = require("https");

const pkg = require("./package.json");
const { BINARIES, packageName, platformKey, vendorDir, resolveBinary } = require("./lib/resolve");
const { digestFromManifest, installArchive } = require("./lib/install");

// Overridable for a private mirror or an air-gapped install. No default credential, and no
// fallback to http.
const BASE_URL =
  process.env.MANIFOLD_INSTALL_BASE_URL ||
  `https://github.com/manifold-term/manifold/releases/download/v${pkg.version}`;

const MAX_REDIRECTS = 5;

function log(message) {
  process.stdout.write(`manifold-mfd: ${message}\n`);
}

function warn(message) {
  // stderr, and never a non-zero exit — see the header.
  process.stderr.write(`manifold-mfd: ${message}\n`);
}

function get(url, redirectsLeft = MAX_REDIRECTS) {
  return new Promise((resolve, reject) => {
    const parsed = new URL(url);
    if (parsed.protocol !== "https:") {
      reject(new Error(`refusing to fetch over ${parsed.protocol} (https is required): ${url}`));
      return;
    }
    https
      .get(url, (res) => {
        const status = res.statusCode || 0;
        if (status >= 300 && status < 400 && res.headers.location) {
          res.resume();
          if (redirectsLeft <= 0) {
            reject(new Error(`too many redirects fetching ${url}`));
            return;
          }
          resolve(get(new URL(res.headers.location, url).toString(), redirectsLeft - 1));
          return;
        }
        if (status !== 200) {
          res.resume();
          reject(new Error(`HTTP ${status} fetching ${url}`));
          return;
        }
        const chunks = [];
        res.on("data", (c) => chunks.push(c));
        res.on("end", () => resolve(Buffer.concat(chunks)));
        res.on("error", reject);
      })
      .on("error", reject);
  });
}

/**
 * Fetch the release's checksum manifest and pull out the entry for `filename`.
 *
 * Verification is not optional and there is no "skip" flag. An unverified archive extracted into
 * a directory that is then made executable and wired into the user's shell hooks is a
 * supply-chain hole, and the fact that the fallback path is rare makes it a better target, not a
 * worse one. The comparison itself lives in lib/install.js, where a test can drive it.
 */
async function expectedDigest(filename) {
  const manifest = (await get(`${BASE_URL}/sha256sums.txt`)).toString("utf8");
  return digestFromManifest(manifest, filename);
}

async function main() {
  // Nothing to do if `optionalDependencies` worked, which is the overwhelmingly common case.
  const missing = BINARIES.filter((b) => !resolveBinary(b));
  if (missing.length === 0) {
    return;
  }

  log(
    `${packageName()} did not install (npm/cli#4828 is the usual cause); ` +
      `fetching ${missing.join(" and ")} for ${platformKey()}`
  );

  const target = TARGETS[platformKey()];
  if (!target) {
    warn(
      `no prebuilt binaries for ${platformKey()}. Build from source instead:\n` +
        `  cargo install --git https://github.com/manifold-term/manifold mfd mfd-mcp`
    );
    return;
  }

  const filename = `manifold-${target}.tar.gz`;
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "manifold-install-"));
  try {
    const expected = await expectedDigest(filename);
    const archive = await get(`${BASE_URL}/${filename}`);
    // Verifies before it writes; throws on a mismatch or a half archive, leaving vendor/ untouched.
    installArchive({
      archive,
      expectedDigest: expected,
      filename,
      destDir: vendorDir(),
      tmpDir: tmp,
    });
    log(`installed ${BINARIES.join(" and ")} into ${vendorDir()}`);
  } catch (err) {
    // Reported, not swallowed — and still exit 0, so one unavailable binary does not abort the
    // consumer's whole `npm install`.
    warn(`could not install prebuilt binaries: ${err.message}`);
    warn(`run \`npm install ${packageName()} --no-save\` or build from source.`);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

/** Rust target triples, keyed by `${process.platform}-${process.arch}`. */
const TARGETS = {
  "win32-x64": "x86_64-pc-windows-msvc",
  "win32-arm64": "aarch64-pc-windows-msvc",
  "darwin-x64": "x86_64-apple-darwin",
  "darwin-arm64": "aarch64-apple-darwin",
  "linux-x64": "x86_64-unknown-linux-gnu",
  "linux-arm64": "aarch64-unknown-linux-gnu",
};


main().catch((err) => {
  warn(`postinstall failed: ${err.message}`);
});
