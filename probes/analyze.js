#!/usr/bin/env node
// Summarizes a captured probe payload: which fields are present, how big the streams are, and
// (for the emit-large.js corpus) which line indices survived — the latter is what turns "the
// hook saw N bytes" into "the cut landed between line A and line B".
//
// usage: node analyze.js <payload.json>

const fs = require("fs");
const crypto = require("crypto");

const payload = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));

function streamFacts(name, text) {
  if (typeof text !== "string") return { [name]: typeof text };
  const idx = [...text.matchAll(/^L(\d{6}):/gm)].map((m) => parseInt(m[1], 10));
  return {
    [`${name}_chars`]: text.length,
    [`${name}_bytes`]: Buffer.byteLength(text, "utf8"),
    [`${name}_sha256`]: crypto.createHash("sha256").update(text, "utf8").digest("hex"),
    [`${name}_emit_lines_seen`]: idx.length,
    [`${name}_emit_first`]: idx.length ? idx[0] : null,
    [`${name}_emit_last`]: idx.length ? idx[idx.length - 1] : null,
    // A gap means the middle was removed rather than the tail: contiguous indices with a
    // smaller count than (last-first+1) is the signature of middle-truncation.
    [`${name}_emit_contiguous`]:
      idx.length === 0 || idx.length === idx[idx.length - 1] - idx[0] + 1,
    [`${name}_head`]: text.slice(0, 100),
    [`${name}_tail`]: text.slice(-100),
  };
}

const r = payload.tool_response ?? {};
console.log(
  JSON.stringify(
    {
      top_level_keys: Object.keys(payload),
      tool_response_keys: Object.keys(r),
      tool_name: payload.tool_name,
      tool_use_id: payload.tool_use_id,
      duration_ms: payload.duration_ms,
      command: payload.tool_input?.command,
      ...streamFacts("stdout", r.stdout),
      ...streamFacts("stderr", r.stderr),
      interrupted: r.interrupted,
      other_response_fields: Object.fromEntries(
        Object.entries(r).filter(([k]) => !["stdout", "stderr"].includes(k))
      ),
    },
    null,
    2
  )
);
