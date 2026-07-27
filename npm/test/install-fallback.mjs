// Drives the postinstall fallback's verify-then-install step FOR REAL, offline.
//
// The Rust side (crates/mfd/tests/dist_1_8.rs) greps this package's source for `sha256`, a
// mismatch refusal and an https requirement. Those checks are worth keeping and they are kept —
// but a grep cannot tell a `throw` from a `console.warn` on the same line. Change one to the
// other and the source still contains every string the grep is looking for, while a tampered
// archive installs cleanly.
//
// So this builds real `.tar.gz` fixtures in a scratch directory and runs `installArchive` against
// them. No network: the archives are made here with the same `tar` the installer uses to unpack.
//
// Exits 0 if every case behaved. Exits 1 with a description otherwise — the Rust test asserts on
// that exit code, so a regression here fails `cargo test`.

import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const require = createRequire(import.meta.url);
const npmDir = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const { installArchive, verifyDigest, digestFromManifest } = require(
  path.join(npmDir, "lib", "install.js")
);

const isWindows = process.platform === "win32";
const exe = (name) => (isWindows ? `${name}.exe` : name);

const failures = [];
function check(name, condition, detail = "") {
  if (condition) {
    console.log(`  ok    ${name}`);
  } else {
    console.log(`  FAIL  ${name}${detail ? ` — ${detail}` : ""}`);
    failures.push(name);
  }
}

const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "manifold-installtest-"));

/** Build a .tar.gz containing the named stub binaries; return its bytes and digest. */
function buildArchive(tag, binaries) {
  const src = path.join(scratch, `${tag}-src`);
  fs.mkdirSync(src, { recursive: true });
  for (const name of binaries) {
    fs.writeFileSync(path.join(src, name), `#!/bin/sh\necho ${name}\n`);
  }
  const archivePath = path.join(scratch, `${tag}.tar.gz`);
  // Bare filename plus `cwd`, for the same reason `lib/install.js` does it: GNU tar reads a `-f`
  // argument containing a colon as `host:path`, and every Windows absolute path has one.
  execFileSync("tar", ["-czf", `${tag}.tar.gz`, "-C", src, ...binaries], {
    cwd: scratch,
    stdio: "pipe",
  });
  const bytes = fs.readFileSync(archivePath);
  return { bytes, digest: crypto.createHash("sha256").update(bytes).digest("hex") };
}

function destFor(tag) {
  const dest = path.join(scratch, `${tag}-dest`);
  fs.mkdirSync(dest, { recursive: true });
  return dest;
}

function tmpFor(tag) {
  const tmp = path.join(scratch, `${tag}-tmp`);
  fs.mkdirSync(tmp, { recursive: true });
  return tmp;
}

function entries(dir) {
  return fs.existsSync(dir) ? fs.readdirSync(dir) : [];
}

try {
  const both = [exe("mfd"), exe("mfd-mcp")];

  // ---------------------------------------------------------------------------------------
  // A. CONTROL — a correct digest installs both binaries.
  //
  // Without this, cases B and C are satisfied by an `installArchive` that never installs
  // anything: "the destination is empty" would be true for the same reason every time.
  // ---------------------------------------------------------------------------------------
  console.log("A. control: a correct digest installs both binaries");
  {
    const { bytes, digest } = buildArchive("good", both);
    const dest = destFor("good");
    let threw = null;
    try {
      installArchive({
        archive: bytes,
        expectedDigest: digest,
        filename: "manifold-good.tar.gz",
        destDir: dest,
        tmpDir: tmpFor("good"),
      });
    } catch (err) {
      threw = err;
    }
    check("a valid archive installs without throwing", threw === null, threw && threw.message);
    for (const name of both) {
      check(`${name} reached the destination`, fs.existsSync(path.join(dest, name)));
    }
  }

  // ---------------------------------------------------------------------------------------
  // B. THE MISMATCH PATH — the case a source-grep cannot verify.
  // ---------------------------------------------------------------------------------------
  console.log("B. a tampered archive is refused and nothing is written");
  {
    const { bytes, digest } = buildArchive("tampered", both);
    // Flip a byte AFTER the digest was taken: the manifest now describes bytes we do not have,
    // which is exactly what a substituted release artifact looks like.
    const tampered = Buffer.from(bytes);
    tampered[tampered.length - 1] ^= 0xff;

    const dest = destFor("tampered");
    let threw = null;
    try {
      installArchive({
        archive: tampered,
        expectedDigest: digest,
        filename: "manifold-tampered.tar.gz",
        destDir: dest,
        tmpDir: tmpFor("tampered"),
      });
    } catch (err) {
      threw = err;
    }
    check("a digest mismatch throws", threw !== null);
    check(
      "the refusal names the problem",
      threw !== null && /checksum mismatch/i.test(threw.message),
      threw && threw.message
    );
    // The property that matters: verification happens BEFORE any write, so the destination is
    // untouched rather than half-populated.
    check(
      "the destination is untouched",
      entries(dest).length === 0,
      `found ${JSON.stringify(entries(dest))}`
    );
  }

  // ---------------------------------------------------------------------------------------
  // C. HALF INSTALL — an archive with `mfd` but no `mfd-mcp`.
  //
  // An install that shapes output and cannot recover it is worse than no install: text is
  // removed, the pointer header promises it is recoverable, and the recovery tool is absent.
  // ---------------------------------------------------------------------------------------
  console.log("C. an archive missing mfd-mcp is refused, and refused atomically");
  {
    const { bytes, digest } = buildArchive("half", [exe("mfd")]);
    const dest = destFor("half");
    let threw = null;
    try {
      installArchive({
        archive: bytes,
        expectedDigest: digest,
        filename: "manifold-half.tar.gz",
        destDir: dest,
        tmpDir: tmpFor("half"),
      });
    } catch (err) {
      threw = err;
    }
    check("a half archive throws", threw !== null);
    check(
      "the refusal says why",
      threw !== null && /refusing a half install/i.test(threw.message),
      threw && threw.message
    );
    // Atomically: `mfd` was present and valid, so a naive loop would have copied it before
    // discovering `mfd-mcp` was missing, leaving exactly the half install being refused.
    check(
      "the valid half was not copied either",
      entries(dest).length === 0,
      `found ${JSON.stringify(entries(dest))}`
    );
  }

  // ---------------------------------------------------------------------------------------
  // D. The manifest parser, which decides WHAT digest is expected in the first place.
  // ---------------------------------------------------------------------------------------
  console.log("D. the checksum manifest is parsed strictly");
  {
    const hash = "a".repeat(64);
    check(
      "a listed file resolves",
      digestFromManifest(`${hash}  manifold-x.tar.gz\n`, "manifold-x.tar.gz") === hash
    );
    check(
      "the binary-mode `*` prefix is handled",
      digestFromManifest(`${hash} *manifold-x.tar.gz\n`, "manifold-x.tar.gz") === hash
    );
    let threw = null;
    try {
      digestFromManifest(`${hash}  something-else.tar.gz\n`, "manifold-x.tar.gz");
    } catch (err) {
      threw = err;
    }
    check("an unlisted file throws rather than defaulting", threw !== null);

    threw = null;
    try {
      verifyDigest(Buffer.from("abc"), "not-a-real-digest", "f.tar.gz");
    } catch (err) {
      threw = err;
    }
    check("verifyDigest rejects a malformed expectation", threw !== null);
  }
} finally {
  fs.rmSync(scratch, { recursive: true, force: true });
}

if (failures.length) {
  console.log(`\n${failures.length} check(s) FAILED: ${failures.join(", ")}`);
  process.exit(1);
}
console.log("\nall install-fallback checks passed");
