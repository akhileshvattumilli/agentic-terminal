#!/usr/bin/env node
// Task 1.9b — token counting, with the backend labelled on every number it produces.
//
// Same backend-selection rule as `bench/canonical/measure/measure-tokens.mjs` (task 0.6), reused
// rather than re-invented so 1.9b's numbers are comparable with the ones already in the tree:
//
//   ANTHROPIC_API_KEY set -> POST /v1/messages/count_tokens against a pinned model. AUTHORITATIVE.
//   otherwise             -> @anthropic-ai/tokenizer, pinned. PROVISIONAL, and labelled so.
//   neither available     -> NO TOKEN NUMBERS AT ALL.
//
// That last branch is the one worth explaining. The obvious fallback is a chars/4 estimate, and it
// is the wrong thing to build: it produces a number that looks like a measurement, gets copied
// into a gate table, and is a guess. Bytes are already an exact measurement of the same artifact,
// so the harness reports bytes always and tokens only when a real tokenizer exists. A report run
// without a backend says "tokens unavailable" instead of quietly changing units.
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const PINNED_MODEL = "claude-sonnet-4-5"; // pin: every token number in one report comes from one tokenizer

/// Resolve the pinned local tokenizer from either this directory's own install or task 0.6's,
/// whichever exists. Reusing 0.6's install means `npm install` need only have been run once in the
/// tree, and it is the same pinned version (0.0.4) in both package.json files.
function resolveLocalTokenizer() {
  for (const base of [join(HERE, "package.json"), join(HERE, "..", "canonical", "measure", "package.json")]) {
    try {
      return createRequire(base).resolve("@anthropic-ai/tokenizer");
    } catch {
      /* not installed here; try the next base */
    }
  }
  return null;
}

async function apiCounter() {
  const count = async (text) => {
    const res = await fetch("https://api.anthropic.com/v1/messages/count_tokens", {
      method: "POST",
      headers: {
        "x-api-key": process.env.ANTHROPIC_API_KEY,
        "anthropic-version": "2023-06-01",
        "content-type": "application/json",
      },
      body: JSON.stringify({ model: PINNED_MODEL, messages: [{ role: "user", content: text.length ? text : " " }] }),
    });
    if (!res.ok) throw new Error(`count_tokens ${res.status}: ${await res.text()}`);
    return (await res.json()).input_tokens;
  };
  return {
    available: true,
    authoritative: true,
    backend: `anthropic count_tokens API (pinned model ${PINNED_MODEL}) — AUTHORITATIVE`,
    count,
  };
}

async function localCounter(resolved) {
  const mod = await import(`file://${resolved.replace(/\\/g, "/")}`);
  const countTokens = mod.countTokens ?? mod.default?.countTokens;
  if (typeof countTokens !== "function") throw new Error("@anthropic-ai/tokenizer exposes no countTokens");
  return {
    available: true,
    authoritative: false,
    backend: "@anthropic-ai/tokenizer local (pinned 0.0.4) — PROVISIONAL, rerun with ANTHROPIC_API_KEY for the gate",
    count: async (text) => countTokens(text),
  };
}

/// Returns `{available, authoritative, backend, count(text)->Promise<number>}`.
/// When `available` is false, `count` throws — callers must check and fall back to bytes.
export async function makeCounter() {
  if (process.env.ANTHROPIC_API_KEY) return apiCounter();
  const resolved = resolveLocalTokenizer();
  if (resolved) return localCounter(resolved);
  return {
    available: false,
    authoritative: false,
    backend:
      "NONE — no ANTHROPIC_API_KEY and @anthropic-ai/tokenizer is not installed " +
      "(run `npm install` in bench/harness or bench/canonical/measure). Byte figures below are exact; " +
      "no token figure is reported, because a chars/4 estimate is a guess wearing a measurement's clothes.",
    count: async () => {
      throw new Error("no token backend available");
    },
  };
}

/// Cache around a counter: the same shaped_output is counted once per report, not once per
/// reference. Purely a speed/quota concern — the API branch bills a request per call.
export function memoize(counter) {
  const cache = new Map();
  return {
    ...counter,
    count: async (text) => {
      if (cache.has(text)) return cache.get(text);
      const n = await counter.count(text);
      cache.set(text, n);
      return n;
    },
  };
}
