#!/usr/bin/env node
import { spawnSync } from "node:child_process";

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
process.exit(anyFailed ? 1 : 0);
