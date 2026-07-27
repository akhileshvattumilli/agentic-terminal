#!/usr/bin/env node
// Reads a Claude Code session transcript JSONL and prints the tool_use / tool_result pairs.
//
// This is the deterministic oracle for probes P1, P2 and P5: the transcript is the platform's
// own record of what the model was actually handed, so it can be byte-compared. The model's
// rendered answer cannot — a model may paraphrase or omit a marker for reasons unrelated to
// platform truncation.
//
// usage: node read-transcript.js <transcript.jsonl> [--dump-result <tool_use_id> <outfile>]

const fs = require("fs");
const crypto = require("crypto");

const [, , transcriptPath, ...rest] = process.argv;
const lines = fs
  .readFileSync(transcriptPath, "utf8")
  .split("\n")
  .filter((l) => l.trim());

// tool_result content arrives either as a plain string or as an array of content blocks;
// normalize both to one string so callers can hash and compare without caring which.
function textOf(content) {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) {
    return content.map((c) => (typeof c === "string" ? c : c.text ?? "")).join("");
  }
  return "";
}

const uses = new Map();
const results = new Map();

for (const line of lines) {
  let rec;
  try {
    rec = JSON.parse(line);
  } catch {
    continue;
  }
  const blocks = rec?.message?.content;
  if (!Array.isArray(blocks)) continue;
  for (const b of blocks) {
    if (b.type === "tool_use") uses.set(b.id, b);
    if (b.type === "tool_result") results.set(b.tool_use_id, b);
  }
}

const dumpIdx = rest.indexOf("--dump-result");
if (dumpIdx !== -1) {
  const id = rest[dumpIdx + 1];
  const out = rest[dumpIdx + 2];
  const r = results.get(id);
  if (!r) {
    console.error(`no tool_result for ${id}`);
    process.exit(1);
  }
  fs.writeFileSync(out, textOf(r.content), "utf8");
  console.log(`wrote ${out}`);
  process.exit(0);
}

for (const [id, use] of uses) {
  const r = results.get(id);
  const text = r ? textOf(r.content) : null;
  console.log(
    JSON.stringify(
      {
        tool_use_id: id,
        tool_name: use.name,
        command: use.input?.command,
        run_in_background: use.input?.run_in_background,
        result_present: !!r,
        result_is_error: r?.is_error ?? null,
        result_chars: text === null ? null : text.length,
        result_sha256:
          text === null ? null : crypto.createHash("sha256").update(text, "utf8").digest("hex"),
        result_head: text === null ? null : text.slice(0, 120),
        result_tail: text === null ? null : text.slice(-120),
      },
      null,
      2
    )
  );
}
