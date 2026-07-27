#!/usr/bin/env node
import { spawnSync } from "node:child_process";

let combined = "";
let anyFailed = false;

for (const pkg of ["alpha-filler", "textutils", "zeta-filler"]) {
  const r = spawnSync("cargo", ["test", "-p", pkg, "--verbose", "--", "--test-threads=1"], {
    encoding: "utf8",
  });
  combined += (r.stdout ?? "") + (r.stderr ?? "");
  if (r.status !== 0) anyFailed = true;
}

process.stdout.write(combined);
process.exit(anyFailed ? 1 : 0);
