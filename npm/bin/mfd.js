#!/usr/bin/env node
"use strict";

// Thin shim: resolve the real `mfd` and hand the process over.
//
// `mfd` is spawned twice per Bash tool call, so this shim is on the hottest path Manifold has.
// It does the least possible: one resolve, one spawn, inherited stdio, propagate the exit code.
// Nothing is parsed, nothing is buffered, and the child's stdin/stdout are the parent's — the hook
// protocol is a JSON document on stdin and a JSON document on stdout, and interposing on either
// would put this file inside a contract it has no business being in.

const { spawnSync } = require("child_process");
const { resolveBinary, missingMessage } = require("../lib/resolve");

const exe = resolveBinary("mfd");
if (!exe) {
  // Exit 1, not 2. `mfd` reserves 2 for its own usage error, and Claude Code treats a non-zero
  // hook exit other than 2 as a non-blocking hook error and proceeds with the original input
  // untouched — which is exactly the right outcome for "Manifold is not installed properly".
  process.stderr.write(missingMessage("mfd") + "\n");
  process.exit(1);
}

const result = spawnSync(exe, process.argv.slice(2), { stdio: "inherit" });
if (result.error) {
  process.stderr.write(`manifold-mfd: failed to run ${exe}: ${result.error.message}\n`);
  process.exit(1);
}
// A signal-terminated child has a null status; report it as a non-zero exit rather than as
// success, which `process.exit(null)` would silently become.
process.exit(result.status === null ? 1 : result.status);
