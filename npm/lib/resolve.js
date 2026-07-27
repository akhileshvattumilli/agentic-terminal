"use strict";

// Where the two binaries actually are, whichever of the two install routes got them here.
//
// There are two routes because `optionalDependencies` alone is not reliable. npm bug #4828: when a
// lockfile is generated on one platform and installed on another, npm can omit optional
// dependencies that do not match the ORIGINAL platform — so a `package-lock.json` committed from a
// macOS laptop and installed in a Linux CI container leaves the Linux binary package uninstalled,
// with no error. That is not exotic; it is the ordinary shape of a team repo.
//
// So: `optionalDependencies` first, because when it works it is the fastest and most auditable
// path, and a `postinstall.js` fallback into `vendor/` when it did not.

const fs = require("fs");
const path = require("path");

const BINARIES = ["mfd", "mfd-mcp"];

function platformKey() {
  const platform = process.platform;
  const arch = process.arch;
  return `${platform}-${arch}`;
}

function packageName() {
  return `manifold-mfd-${platformKey()}`;
}

function exeName(binary) {
  return process.platform === "win32" ? `${binary}.exe` : binary;
}

// The fallback download target. Kept beside this file rather than in a global cache so that
// removing the npm package removes the binaries with it.
function vendorDir() {
  return path.join(__dirname, "..", "vendor");
}

/**
 * Absolute path to `binary`, or null if neither route produced it.
 *
 * Existence is checked rather than assumed at every step: `require.resolve` succeeding tells us
 * the platform package is installed, not that the file inside it survived whatever the package
 * manager did to it.
 */
function resolveBinary(binary) {
  if (!BINARIES.includes(binary)) {
    throw new Error(`unknown binary ${binary}; expected one of ${BINARIES.join(", ")}`);
  }
  const file = exeName(binary);

  // Route 1: the optional platform dependency.
  try {
    const pkg = require.resolve(`${packageName()}/package.json`);
    const candidate = path.join(path.dirname(pkg), "bin", file);
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  } catch (_) {
    // Not installed. Expected on the #4828 path; fall through.
  }

  // Route 2: what postinstall.js fetched.
  const vendored = path.join(vendorDir(), file);
  if (fs.existsSync(vendored)) {
    return vendored;
  }

  return null;
}

/**
 * The message a user sees when neither route worked.
 *
 * Written to be actionable rather than apologetic: it names the package that should have been
 * installed, and it gives the one command that fixes the overwhelmingly common cause.
 */
function missingMessage(binary) {
  return [
    `manifold-mfd: could not find the ${binary} binary for ${platformKey()}.`,
    ``,
    `Expected either the optional dependency ${packageName()}, or a copy in`,
    `${vendorDir()} fetched by this package's postinstall step.`,
    ``,
    `The usual cause is npm skipping optional dependencies for a platform other than the one`,
    `the lockfile was generated on (npm/cli#4828). To fix:`,
    ``,
    `  npm install ${packageName()} --no-save`,
    ``,
    `Or reinstall without the lockfile's platform assumptions:`,
    ``,
    `  rm -rf node_modules && npm install --force`,
  ].join("\n");
}

module.exports = { BINARIES, resolveBinary, packageName, platformKey, exeName, vendorDir, missingMessage };
