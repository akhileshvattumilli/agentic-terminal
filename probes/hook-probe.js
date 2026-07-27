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
//                  "context" (emits hookSpecificOutput.additionalContext)
//                  "both"    (emits both, so one run shows which the platform honors)
//   PROBE_REPLACE  path to a UTF-8 file whose contents become the replacement stdout
//                  (replace/both only)
//   PROBE_CONTEXT  literal string to send as additionalContext (context/both only)
//
// `hookEventName` is echoed from the incoming payload rather than hard-coded, so the same
// script serves PostToolUse and PostToolUseFailure without a second copy to keep in sync.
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
    // Filenames come from the payload's own tool_use_id, NOT from a count of existing files.
    // Counting is read-then-write: two hooks firing concurrently — routine, since CC runs Bash
    // calls in parallel — both see the same count and the second silently overwrites the first.
    // That would manufacture exactly the "the hook never fired" false negative P4 and P5 exist
    // to test for. The `wx` flag makes any residual collision throw into the error log instead
    // of destroying evidence; the pid keeps the fallback name unique when there is no id.
    let stem;
    try {
      stem = JSON.parse(raw).tool_use_id;
    } catch {
      /* fall through to the pid-based name — a malformed payload is still worth capturing */
    }
    if (!stem) stem = `nopid-${process.pid}-${Date.now()}`;
    // The payload is written verbatim (not re-serialized) so field order and exact encoding
    // survive into the committed fixtures.
    fs.writeFileSync(path.join(outDir, `payload-${stem}.json`), raw, { flag: "wx" });
  }

  const mode = process.env.PROBE_MODE ?? "capture";
  if (mode === "capture") return;

  const payload = JSON.parse(raw);
  const out = { hookEventName: payload.hook_event_name };

  if (mode === "replace" || mode === "both") {
    const replacement = fs.readFileSync(process.env.PROBE_REPLACE, "utf8");
    const response = payload.tool_response;
    // A PostToolUse payload carries a tool_response OBJECT and only its text fields may be
    // swapped, so unknown fields survive. A PostToolUseFailure payload has no tool_response at
    // all, so there is nothing to spread and the replacement can only be offered as a bare
    // string. Sending the right shape for each is what makes "the platform ignored it" a real
    // finding rather than a malformed-response artifact.
    out.updatedToolOutput =
      response && typeof response === "object"
        ? { ...response, stdout: replacement }
        : replacement;
  }

  if (mode === "context" || mode === "both") {
    out.additionalContext = process.env.PROBE_CONTEXT ?? "";
  }

  process.stdout.write(JSON.stringify({ hookSpecificOutput: out }));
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
