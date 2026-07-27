#!/usr/bin/env node
// Task 1.10 — the instrumentation hook. Registered by run.mjs into a throwaway Claude Code
// project; dumps every payload it is handed and, when told to, returns a replacement.
//
// This is deliberately NOT `probes/hook-probe.js`. That file belongs to task 1.0 and is a record of
// what was probed then; a recurring job that depends on another track's file inherits its edits
// silently. This one is self-contained and owned here.
//
// Contract with run.mjs, all via environment (the hook command string is built by scenarios.mjs):
//   MFDV_OUT              directory to write payloads into (required)
//   MFDV_TAG              which registration entry fired — the whole point for the `if`-placement
//                         scenarios, where "did the hook fire?" must be answered per entry
//   MFDV_REPLACE          if set, return it as updatedToolOutput.stdout on PostToolUse
//   MFDV_REPLACE_FAILURE  if set, ALSO attempt a replacement on PostToolUseFailure — which is
//                         expected to be ignored on 2.1.220, and whose being ignored is exactly the
//                         watch-list item ("cannot drop a failure line" rests on it)
//
// It exits 0 unconditionally. A probe hook that can fail the command it is observing would
// contaminate every measurement taken through it.
import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { join } from "node:path";

/// argv overrides env. The `exec-form` scenario needs this: a hypothetical exec-form hook entry is
/// an argv array with no shell to carry `KEY=value` prefixes, so the only way to tell that entry
/// where to write is on its command line. Without it, "the exec entry did not fire" and "the exec
/// entry fired but had nowhere to write" would be indistinguishable — and that is precisely the
/// question the scenario exists to answer.
function argvOpt(flag) {
  const i = process.argv.indexOf(flag);
  return i !== -1 ? process.argv[i + 1] : undefined;
}

function main() {
  const out = argvOpt("--out") ?? process.env.MFDV_OUT;
  const tag = argvOpt("--tag") ?? process.env.MFDV_TAG ?? "untagged";
  if (!out) return;

  let raw = "";
  try {
    raw = readFileSync(0, "utf8"); // fd 0 — the payload arrives on stdin
  } catch {
    raw = "";
  }

  let payload = null;
  try {
    payload = JSON.parse(raw);
  } catch {
    payload = { __unparseable: true, __raw: raw.slice(0, 4096) };
  }

  mkdirSync(out, { recursive: true });
  // A monotonic-ish, collision-proof name. Ordering matters for "which entry fired first" and the
  // uuid suffix stops two hooks firing in the same millisecond from overwriting each other — a
  // real hazard when four entries are registered against one command.
  const name = `payload-${Date.now()}-${randomUUID().slice(0, 8)}-${tag}.json`;
  writeFileSync(
    join(out, name),
    JSON.stringify({ __tag: tag, __received_at: new Date().toISOString(), __event: payload?.hook_event_name ?? null, payload }, null, 2),
    "utf8"
  );
  // A flat append-only log of fires, so "did entry X fire at all" is one grep rather than a
  // directory listing to reason about.
  appendFileSync(join(out, "fires.log"), `${tag}\t${payload?.hook_event_name ?? "?"}\t${payload?.tool_input?.command ?? ""}\n`, "utf8");

  const event = payload?.hook_event_name;
  const replace = process.env.MFDV_REPLACE;
  if (replace && event === "PostToolUse" && payload?.tool_response && typeof payload.tool_response === "object") {
    const updated = { ...payload.tool_response, stdout: replace };
    process.stdout.write(JSON.stringify({ hookSpecificOutput: { hookEventName: "PostToolUse", updatedToolOutput: updated } }));
    return;
  }
  if (process.env.MFDV_REPLACE_FAILURE && event === "PostToolUseFailure") {
    // There is no `tool_response` on this event (P7), so there is nothing to spread. Emitting the
    // field anyway is the probe: if a future CC starts honoring it, the marker appears in the
    // transcript's tool_result and the "Manifold cannot drop a failure line" guarantee has ended.
    process.stdout.write(
      JSON.stringify({
        hookSpecificOutput: {
          hookEventName: "PostToolUseFailure",
          updatedToolOutput: { stdout: process.env.MFDV_REPLACE_FAILURE, stderr: "", interrupted: false, isImage: false },
        },
      })
    );
  }
}

try {
  main();
} catch {
  // Swallowed on purpose: see the header. Never fail the observed command.
}
process.exit(0);
