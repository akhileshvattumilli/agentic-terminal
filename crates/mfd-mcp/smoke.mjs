#!/usr/bin/env node
// Real-protocol smoke test for `mfd-mcp`.
//
// The Rust tests call the tool methods directly, which proves the logic but skips MCP entirely --
// the transport, the macro-generated schemas, the handshake and the router are all untested by
// them. This script spawns the actual binary and speaks newline-delimited JSON-RPC to it over
// stdio, the way Claude Code will.
//
// It seeds its own store by running the real `mfd hook post`, so what it reads back is what the
// writer actually produced rather than a fixture this script invented.
//
// usage: node smoke.mjs <path-to-mfd-mcp> <path-to-mfd>

import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [, , exe, mfdExe] = process.argv;
const bufferId = "toolu_smoke001";
const home = mkdtempSync(join(tmpdir(), "mfd-mcp-smoke-"));

{
  const lines = [];
  for (let i = 0; i < 2000; i++) {
    lines.push("build step " + String(i).padStart(6, "0") + " of verbose output");
  }
  const payload = JSON.stringify({
    session_id: "s",
    transcript_path: "t",
    cwd: "C:\\repo",
    hook_event_name: "PostToolUse",
    tool_name: "Bash",
    tool_input: { command: "cargo build --verbose" },
    tool_response: {
      stdout: lines.join("\n"),
      stderr: "",
      interrupted: false,
      isImage: false,
      noOutputExpected: false,
    },
    tool_use_id: bufferId,
    duration_ms: 1234,
  });
  const payloadFile = join(home, "payload.json");
  writeFileSync(payloadFile, payload);
  // Feed it as bytes on stdin. Shell pipelines mangle the encoding on Windows, which silently
  // becomes "the hook failed open and stored nothing" — an unhelpful way to fail a smoke test.
  const seeded = spawnSync(mfdExe, ["hook", "post"], {
    input: payload,
    env: { ...process.env, MANIFOLD_HOME: home },
  });
  if (seeded.status !== 0) {
    console.log("FAIL: seeding hook exited", seeded.status, seeded.stderr?.toString());
    process.exit(1);
  }
  const stored = join(home, "buf", bufferId, "raw.out");
  console.log("seeded buffer   :", statSync(stored).size, "B via a real `mfd hook post`");
}

const child = spawn(exe, [], {
  stdio: ["pipe", "pipe", "pipe"],
  env: { ...process.env, MANIFOLD_HOME: home },
});

let stderr = "";
child.stderr.on("data", (d) => (stderr += d.toString()));

const pending = new Map();
let nextId = 1;
let buffered = "";

child.stdout.on("data", (chunk) => {
  buffered += chunk.toString();
  let nl;
  while ((nl = buffered.indexOf("\n")) !== -1) {
    const line = buffered.slice(0, nl).trim();
    buffered = buffered.slice(nl + 1);
    if (!line) continue;
    let msg;
    try {
      msg = JSON.parse(line);
    } catch {
      console.log("NON-JSON ON STDOUT (protocol corruption):", line.slice(0, 200));
      continue;
    }
    if (msg.id !== undefined && pending.has(msg.id)) {
      pending.get(msg.id)(msg);
      pending.delete(msg.id);
    }
  }
});

function request(method, params) {
  const id = nextId++;
  const msg = { jsonrpc: "2.0", id, method, params };
  return new Promise((resolve, reject) => {
    pending.set(id, resolve);
    child.stdin.write(JSON.stringify(msg) + "\n");
    setTimeout(() => reject(new Error(`timeout waiting for ${method}`)), 10_000);
  });
}

function notify(method, params) {
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method, params }) + "\n");
}

const cleanup = () => {
  child.kill();
  try {
    rmSync(home, { recursive: true, force: true });
  } catch {}
};

const fail = (m) => {
  console.log("FAIL:", m);
  if (stderr.trim()) console.log("server stderr:", stderr.trim());
  cleanup();
  process.exit(1);
};

try {
  const init = await request("initialize", {
    protocolVersion: "2025-06-18",
    capabilities: {},
    clientInfo: { name: "manifold-smoke", version: "0" },
  });
  if (init.error) fail(`initialize returned an error: ${JSON.stringify(init.error)}`);
  console.log("initialize      : ok, protocol", init.result.protocolVersion);
  console.log("instructions    :", init.result.instructions ? "present" : "MISSING");

  notify("notifications/initialized", {});

  const list = await request("tools/list", {});
  if (list.error) fail(`tools/list returned an error: ${JSON.stringify(list.error)}`);
  const names = list.result.tools.map((t) => t.name).sort();
  console.log("tools/list      :", names.join(", "));
  const expected = [
    "manifold_fetch_full",
    "manifold_list_recent",
    "manifold_search_output",
    "manifold_tail",
  ];
  if (JSON.stringify(names) !== JSON.stringify(expected)) fail(`unexpected tool set: ${names}`);

  const readOnly = list.result.tools.every((t) => t.annotations?.readOnlyHint === true);
  console.log("readOnlyHint    :", readOnly ? "true on all four" : "MISSING on some");

  const schema = list.result.tools.find((t) => t.name === "manifold_fetch_full").inputSchema;
  console.log("fetch_full args :", Object.keys(schema.properties ?? {}).sort().join(", "));
  console.log("  required      :", JSON.stringify(schema.required ?? []));

  const listed = await request("tools/call", {
    name: "manifold_list_recent",
    arguments: {},
  });
  if (listed.error) fail(`list_recent errored: ${JSON.stringify(listed.error)}`);
  console.log("list_recent     : count =", listed.result.structuredContent?.count);

  const fetched = await request("tools/call", {
    name: "manifold_fetch_full",
    arguments: { id: bufferId },
  });
  if (fetched.error) fail(`fetch_full errored: ${JSON.stringify(fetched.error)}`);
  const sc = fetched.result.structuredContent ?? {};
  const text = (fetched.result.content ?? []).map((c) => c.text ?? "").join("");
  console.log(
    `fetch_full      : ${text.length} B returned of ${sc.bytes_total} total, next_offset=${sc.next_offset}`
  );
  if (!sc.next_offset) fail("expected a truncated first page with next_offset");

  const missing = await request("tools/call", {
    name: "manifold_fetch_full",
    arguments: { id: "toolu_does_not_exist" },
  });
  if (missing.error) fail("an unknown id produced a protocol ERROR; it must be a result");
  console.log("unknown id      : result (not an error), found =", missing.result.structuredContent?.found);

  console.log("\nALL SMOKE CHECKS PASSED");
  cleanup();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
