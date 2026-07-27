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

const fs = require("fs");
const os = require("os");
const path = require("path");
const https = require("https");
const crypto = require("crypto");
const { execFileSync } = require("child_process");

const pkg = require("./package.json");
const { BINARIES, packageName, platformKey, exeName, vendorDir, resolveBinary } = require("./lib/resolve");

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
 * The expected SHA-256 for `filename`, read from the release's checksum manifest.
 *
 * Verification is not optional and there is no "skip" flag. An unverified archive extracted into
 * a directory that is then made executable and wired into the user's shell hooks is a
 * supply-chain hole, and the fact that the fallback path is rare makes it a better target, not a
 * worse one.
 */
async function expectedDigest(filename) {
  const manifest = (await get(`${BASE_URL}/sha256sums.txt`)).toString("utf8");
  for (const line of manifest.split("\n")) {
    const match = line.trim().match(/^([0-9a-fA-F]{64})\s+\*?(.+)$/);
    if (match && match[2] === filename) {
      return match[1].toLowerCase();
    }
  }
  throw new Error(`${filename} is not listed in sha256sums.txt`);
}

function sha256(buffer) {
  return crypto.createHash("sha256").update(buffer).digest("hex");
}

/**
 * Extract `archive` into `dest` using the platform's own tool.
 *
 * `tar` ships with Windows 10 1803+ and with every macOS and Linux this targets, so shelling out
 * avoids taking an extraction dependency for a path that runs rarely. `-C dest` with a
 * freshly-created empty `dest` bounds where entries can land, and the archive's digest was
 * verified before this is called.
 */
function extract(archive, dest) {
  fs.mkdirSync(dest, { recursive: true });
  execFileSync("tar", ["-xzf", archive, "-C", dest], { stdio: "inherit" });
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
    const want = await expectedDigest(filename);
    const archive = await get(`${BASE_URL}/${filename}`);
    const got = sha256(archive);
    if (got !== want) {
      // Loud and fatal to THIS step. A digest mismatch is not a flaky download to retry past.
      throw new Error(
        `checksum mismatch for ${filename}\n  expected ${want}\n  got      ${got}\n` +
          `Refusing to install. Nothing was written.`
      );
    }

    const archivePath = path.join(tmp, filename);
    fs.writeFileSync(archivePath, archive);
    const staging = path.join(tmp, "unpacked");
    extract(archivePath, staging);

    const dest = vendorDir();
    fs.mkdirSync(dest, { recursive: true });
    for (const binary of BINARIES) {
      const file = exeName(binary);
      const found = findFile(staging, file);
      if (!found) {
        // Both binaries or neither. An install with `mfd` and no `mfd-mcp` shapes output and
        // cannot recover any of it, which is worse than an install that plainly did not work.
        throw new Error(`${file} was not in ${filename}; refusing a half install`);
      }
      const out = path.join(dest, file);
      fs.copyFileSync(found, out);
      if (process.platform !== "win32") {
        fs.chmodSync(out, 0o755);
      }
    }
    log(`installed ${BINARIES.join(" and ")} into ${dest}`);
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

main().catch((err) => {
  warn(`postinstall failed: ${err.message}`);
});
