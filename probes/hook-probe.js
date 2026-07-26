#!/usr/bin/env node
// Task 1.0 probe hook. NOT product code — a measurement instrument that stands in for
// `mfd hook post` so probes can observe the raw PostToolUse payload and return arbitrary
// `updatedToolOutput` replacements without touching the shipped binary.
//
// Driven entirely by env vars set in the hook `command` string (hooks run under
// `/usr/bin/bash -c` on Windows, so `VAR=x node script.js` works):
//   PROBE_OUT      directory for captured payloads (one numbered file per fire) — required
//   PROBE_MODE     "capture" (default; emits nothing, pure passthrough)
//                  "replace" (emits hookSpecificOutput.updatedToolOutput)
//   PROBE_REPLACE  path to a UTF-8 file whose contents become the replacement stdout
//                  (PROBE_MODE=replace only)
//
// Fail-safe like the real hook: any error is swallowed and the process exits 0 with no
// stdout, so a broken probe degrades to passthrough instead of corrupting a session.

const fs = require("fs");
const path = require("path");

function main() {
  const raw = fs.readFileSync(0, "utf8");
  const outDir = process.env.PROBE_OUT;
  if (outDir) {
    fs.mkdirSync(outDir, { recursive: true });
    // Numbered by existing count so fire order is recoverable; the payload is written
    // verbatim (not re-serialized) so field order and exact encoding survive.
    const n = fs.readdirSync(outDir).filter((f) => f.startsWith("payload-")).length;
    fs.writeFileSync(
      path.join(outDir, `payload-${String(n).padStart(3, "0")}.json`),
      raw,
      "utf8"
    );
  }

  if (process.env.PROBE_MODE !== "replace") return;

  const payload = JSON.parse(raw);
  const response = payload.tool_response;
  if (!response || typeof response !== "object") return;
  const replacement = fs.readFileSync(process.env.PROBE_REPLACE, "utf8");

  process.stdout.write(
    JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "PostToolUse",
        updatedToolOutput: { ...response, stdout: replacement },
      },
    })
  );
}

try {
  main();
} catch (e) {
  try {
    if (process.env.PROBE_OUT) {
      fs.appendFileSync(path.join(process.env.PROBE_OUT, "probe-errors.log"), `${e.stack}\n`);
    }
  } catch {}
}
process.exit(0);
