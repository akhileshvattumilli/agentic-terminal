#!/usr/bin/env node
// Runs the three jest files as three SEPARATE invocations and concatenates their real output, so
// the one genuinely failing test's detail block is self-contained in the middle rather than
// restated by a trailing whole-suite summary.
//
// Two modes, and the difference is only the EXIT CODE:
//
//   (default)  exits non-zero if anything failed. This is 1.9b's verification oracle.
//   --report   always exits 0. This is what the AGENT runs, via `npm test`.
//
// Why the agent needs the zero-exit mode: Claude Code's PostToolUse hook is SUCCESS-ONLY. A
// non-zero-exit command fires PostToolUseFailure instead, which carries no tool_response, writes a
// meta-only store record, and has its `updatedToolOutput` ignored -- so nothing is shaped, no
// buffer is stored, and the MCP recovery path this task exists to exercise is unreachable. A
// failing test inside a zero-exit wrapper is also precisely the risk class the error-biased
// detector (task 1.4e) was built for.
import { spawnSync } from "node:child_process";

const reportOnly = process.argv.includes("--report");

let combined = "";
let anyFailed = false;

for (const file of ["filler-a.test.js", "strutils.test.js", "filler-b.test.js"]) {
  const r = spawnSync("npx", ["jest", "--verbose", "--no-coverage", "--colors=false", file], {
    encoding: "utf8",
    shell: true,
  });
  combined += (r.stdout ?? "") + (r.stderr ?? "");
  if (r.status !== 0) anyFailed = true;
}

process.stdout.write(combined);
process.exit(reportOnly ? 0 : anyFailed ? 1 : 0);
