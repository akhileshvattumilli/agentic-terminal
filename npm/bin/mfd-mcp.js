#!/usr/bin/env node
"use strict";

// Thin shim for the MCP recovery server. See bin/mfd.js — same shape, different binary.
//
// This one is a long-lived stdio child rather than a per-call spawn, so the cost of the shim is
// paid once per session. `stdio: "inherit"` is still load-bearing: the child speaks JSON-RPC over
// its own stdin/stdout to Claude Code, and anything this file did to either stream would corrupt
// the framing.

const { spawnSync } = require("child_process");
const { resolveBinary, missingMessage } = require("../lib/resolve");

const exe = resolveBinary("mfd-mcp");
if (!exe) {
  process.stderr.write(missingMessage("mfd-mcp") + "\n");
  process.exit(1);
}

const result = spawnSync(exe, process.argv.slice(2), { stdio: "inherit" });
if (result.error) {
  process.stderr.write(`manifold-mfd: failed to run ${exe}: ${result.error.message}\n`);
  process.exit(1);
}
process.exit(result.status === null ? 1 : result.status);
