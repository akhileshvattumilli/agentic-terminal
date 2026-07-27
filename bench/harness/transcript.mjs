#!/usr/bin/env node
// Task 1.9b — reading the session transcript, which is the harness's only admissible record of
// what the model was actually handed.
//
// WHY THE TRANSCRIPT AND NOT THE MODEL'S ANSWER, or CC's own usage totals:
//   - The model's rendered answer is inadmissible for anything about content: a model may
//     paraphrase or omit for reasons unrelated to shaping. Task 1.0 settled this and every probe
//     in the tree follows it (`probes/read-transcript.js` is the same technique).
//   - CC's `--output-format json` usage totals ARE recorded (they are free and worth having), but
//     they cover the whole conversation — system prompt, the model's own reasoning, retries — and
//     vary hugely between two trajectories solving the same task. Shaping controls exactly one
//     thing: the size of the tool_result blocks. So the attributable number is computed from the
//     transcript's tool_result blocks, and CC's total is reported alongside as context, clearly
//     marked as high-variance.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

import { MCP_SERVER_NAME } from "./registration.mjs";

/// tool_result content arrives either as a plain string or as an array of content blocks;
/// normalize both to one string. Same normalization as probes/read-transcript.js.
export function textOf(content) {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) return content.map((c) => (typeof c === "string" ? c : (c.text ?? ""))).join("");
  return "";
}

/// Locate the transcript for a session id.
///
/// The runner passes `--session-id <uuid>`, so the file name is known by construction; only its
/// project directory is not, because CC derives that slug from the cwd. Searching by name across
/// `~/.claude/projects/*` is more robust than re-deriving the slug, and it is read-only.
///
/// This is also the one piece of the owner's real filesystem the harness reads. It writes nothing
/// there — but a `claude -p` run does create the transcript, which is disclosed in the README.
export function findTranscript(sessionId, { root = join(homedir(), ".claude", "projects") } = {}) {
  if (!existsSync(root)) return null;
  const target = `${sessionId}.jsonl`;
  let newest = null;
  for (const dir of readdirSync(root, { withFileTypes: true })) {
    if (!dir.isDirectory()) continue;
    const candidate = join(root, dir.name, target);
    if (!existsSync(candidate)) continue;
    const mtime = statSync(candidate).mtimeMs;
    if (!newest || mtime > newest.mtime) newest = { path: candidate, mtime };
  }
  return newest?.path ?? null;
}

/// Parse a transcript JSONL into the tool_use/tool_result pairs the report needs.
///
/// Returns `{ bash, recovery, otherTools, malformedLines }`, where each entry carries the text the
/// MODEL received (post-hook, post-CC-wrapper) — not what the command emitted.
export function parseTranscript(path) {
  const uses = new Map();
  const results = new Map();
  let malformedLines = 0;

  for (const line of readFileSync(path, "utf8").split("\n")) {
    if (!line.trim()) continue;
    let rec;
    try {
      rec = JSON.parse(line);
    } catch {
      // Counted, never swallowed: a transcript the parser could not fully read is a caveat on
      // every number derived from it, and the report prints the count.
      malformedLines++;
      continue;
    }
    const blocks = rec?.message?.content;
    if (!Array.isArray(blocks)) continue;
    for (const b of blocks) {
      if (b.type === "tool_use") uses.set(b.id, b);
      if (b.type === "tool_result") results.set(b.tool_use_id, b);
    }
  }

  const bash = [];
  const recovery = [];
  const otherTools = [];
  const recoveryPrefix = `mcp__${MCP_SERVER_NAME}__`;

  for (const [id, use] of uses) {
    const result = results.get(id);
    const text = result ? textOf(result.content) : null;
    const row = {
      tool_use_id: id,
      tool_name: use.name,
      input: use.input ?? {},
      // Bytes are exact and always available; tokens are added later by the report, only if a
      // real tokenizer exists.
      result_text: text,
      result_bytes: text === null ? null : Buffer.byteLength(text, "utf8"),
      result_is_error: result?.is_error ?? null,
    };
    if (use.name === "Bash") {
      row.command = use.input?.command ?? "";
      row.run_in_background = use.input?.run_in_background ?? false;
      bash.push(row);
    } else if (typeof use.name === "string" && use.name.startsWith(recoveryPrefix)) {
      // The MCP recovery calls are the reason "net token effect" is not the same as "token
      // reduction". A shaped run that triggers three fetch_full calls may be a net loss; that is
      // measured here, not assumed.
      row.request_text = JSON.stringify(use.input ?? {});
      row.request_bytes = Buffer.byteLength(row.request_text, "utf8");
      recovery.push(row);
    } else {
      otherTools.push(row);
    }
  }

  return { bash, recovery, otherTools, malformedLines };
}

/// Read every committed envelope out of a benchmark trial's isolated store.
///
/// `meta.json` is the commit marker (crates/protocol::buf), so a directory without one is an
/// in-flight or failed write and is skipped by design — the same rule every other reader follows.
/// Returns `{envelopes, uncommitted}`; `uncommitted` is reported rather than dropped silently.
export function readStore(manifoldHome) {
  const bufRoot = join(manifoldHome, "buf");
  const envelopes = [];
  const uncommitted = [];
  if (!existsSync(bufRoot)) return { envelopes, uncommitted, present: false };
  for (const dir of readdirSync(bufRoot, { withFileTypes: true })) {
    if (!dir.isDirectory()) continue;
    const metaPath = join(bufRoot, dir.name, "meta.json");
    if (!existsSync(metaPath)) {
      uncommitted.push(dir.name);
      continue;
    }
    try {
      const env = JSON.parse(readFileSync(metaPath, "utf8"));
      env.__dir = join(bufRoot, dir.name);
      envelopes.push(env);
    } catch (e) {
      uncommitted.push(`${dir.name} (unparseable meta.json: ${e.message})`);
    }
  }
  return { envelopes, uncommitted, present: true };
}
