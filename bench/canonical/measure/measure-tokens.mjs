#!/usr/bin/env node
// Task 0.6 (measurement) — raw vs shaped token counts for the 5 canonical fixtures.
//
// Backend selection (gate axis b wants the PINNED Anthropic count_tokens API):
//   - ANTHROPIC_API_KEY set  → POST /v1/messages/count_tokens, model pinned below. AUTHORITATIVE.
//   - no key                 → @anthropic-ai/tokenizer (pinned in package.json). PROVISIONAL —
//                              results are labelled and the 0.8 memo must say so.
//
// "Raw" is what CC's Bash tool would carry to the model: stdout + stderr.
// "Shaped" is the raw bytes piped through `mfd shape` (the real P0 shaping path
// that the 0.5 PostToolUse backstop applies).
import { execFileSync } from "node:child_process";
import { readFileSync, existsSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const CANON = join(HERE, "..");
const MFD = join(CANON, "..", "..", "target", "release", "mfd.exe");
const PINNED_MODEL = "claude-sonnet-4-5"; // pin: axis-b numbers must all come from one tokenizer

const manifest = JSON.parse(readFileSync(join(CANON, "manifest.json"), "utf8"));

async function countApi(text) {
  const res = await fetch("https://api.anthropic.com/v1/messages/count_tokens", {
    method: "POST",
    headers: {
      "x-api-key": process.env.ANTHROPIC_API_KEY,
      "anthropic-version": "2023-06-01",
      "content-type": "application/json",
    },
    body: JSON.stringify({
      model: PINNED_MODEL,
      messages: [{ role: "user", content: text.length ? text : " " }],
    }),
  });
  if (!res.ok) throw new Error(`count_tokens ${res.status}: ${await res.text()}`);
  return (await res.json()).input_tokens;
}

let localTokenizer = null;
async function countLocal(text) {
  if (!localTokenizer) localTokenizer = await import("@anthropic-ai/tokenizer");
  return localTokenizer.countTokens(text);
}

const useApi = !!process.env.ANTHROPIC_API_KEY;
const count = useApi ? countApi : countLocal;
const backend = useApi
  ? `anthropic count_tokens API (pinned model ${PINNED_MODEL}) — AUTHORITATIVE`
  : "@anthropic-ai/tokenizer local (pinned) — PROVISIONAL, rerun with ANTHROPIC_API_KEY for the gate";

function readFixture(name) {
  const dir = join(CANON, "fixtures", name);
  const stdout = readFileSync(join(dir, "raw.stdout.txt"), "utf8");
  const stderr = readFileSync(join(dir, "raw.stderr.txt"), "utf8");
  return stdout + (stderr.length ? (stdout.length ? "\n" : "") + stderr : "");
}

function shape(rawText) {
  if (!existsSync(MFD)) throw new Error(`mfd not built: ${MFD}`);
  return execFileSync(MFD, ["shape"], { input: rawText, maxBuffer: 64 * 1024 * 1024 }).toString();
}

const rows = [];
for (const c of manifest.commands) {
  const raw = readFixture(c.name);
  const shaped = shape(raw);
  const rawTokens = await count(raw);
  const shapedTokens = await count(shaped);
  rows.push({
    name: c.name,
    raw_bytes: Buffer.byteLength(raw),
    shaped_bytes: Buffer.byteLength(shaped),
    raw_tokens: rawTokens,
    shaped_tokens: shapedTokens,
    net_reduction: rawTokens - shapedTokens,
    reduced: shapedTokens < rawTokens,
  });
}

const result = { backend, pinned_model: useApi ? PINNED_MODEL : null, date: new Date().toISOString().slice(0, 10), rows };
writeFileSync(join(HERE, "token-results.json"), JSON.stringify(result, null, 2));

console.log(`backend: ${backend}\n`);
console.log("| command | raw bytes | shaped bytes | raw tokens | shaped tokens | net | shaped<raw |");
console.log("|---|---|---|---|---|---|---|");
for (const r of rows)
  console.log(
    `| ${r.name} | ${r.raw_bytes} | ${r.shaped_bytes} | ${r.raw_tokens} | ${r.shaped_tokens} | ${r.net_reduction} | ${r.reduced ? "YES" : "NO"} |`
  );
console.log(`\naxis (b) all-5 individually reduced: ${rows.every((r) => r.reduced) ? "PASS" : "FAIL"}`);
console.log("results written to token-results.json");
