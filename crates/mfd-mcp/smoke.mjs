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
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [, , exe, mfdExe] = process.argv;
const bufferId = "toolu_smoke001";
const home = mkdtempSync(join(tmpdir(), "mfd-mcp-smoke-"));

const failureId = "toolu_smoke_fail";
const secretId = "toolu_smoke_secret";
const SECRET = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";

// Feed payloads as bytes on stdin. Shell pipelines mangle the encoding on Windows, which
// silently becomes "the hook failed open and stored nothing" — an unhelpful way to fail a smoke
// test, and one that took a round to diagnose the first time.
function seed(payload) {
  const r = spawnSync(mfdExe, ["hook", "post"], {
    input: JSON.stringify(payload),
    env: { ...process.env, MANIFOLD_HOME: home },
  });
  if (r.status !== 0) {
    console.log("FAIL: seeding hook exited", r.status, r.stderr?.toString());
    process.exit(1);
  }
}

const base = {
  session_id: "s",
  transcript_path: "t",
  cwd: "C:\\repo",
  tool_name: "Bash",
  duration_ms: 1234,
};

{
  const lines = [];
  for (let i = 0; i < 2000; i++) {
    lines.push("build step " + String(i).padStart(6, "0") + " of verbose output");
  }
  const success = (id, stdout) => ({
    ...base,
    hook_event_name: "PostToolUse",
    tool_input: { command: "cargo build --verbose" },
    tool_response: {
      stdout,
      stderr: "",
      interrupted: false,
      isImage: false,
      noOutputExpected: false,
    },
    tool_use_id: id,
  });

  seed(success(bufferId, lines.join("\n")));
  // A buffer with a planted credential, so redaction can be checked THROUGH the protocol rather
  // than only in-process.
  seed(success(secretId, `start\ntoken=${SECRET}\n${lines.slice(0, 50).join("\n")}`));
  // A failure record: meta.json only, no raw.out. Never exercised over real MCP until now.
  seed({
    ...base,
    hook_event_name: "PostToolUseFailure",
    tool_input: { command: "cargo test --verbose" },
    tool_use_id: failureId,
    error: "Exit code 101\nerror[E0308]: mismatched types\n",
    is_interrupt: false,
  });

  console.log(
    "seeded          :",
    statSync(join(home, "buf", bufferId, "raw.out")).size,
    "B buffer + a planted-secret buffer + a meta-only failure record, all via real `mfd hook post`"
  );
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

  // Carry-in 1, checked at the protocol boundary rather than only in-process: nothing raw reaches
  // the model through this server, while the store itself stays a raw forensic record.
  const secret = await request("tools/call", {
    name: "manifold_fetch_full",
    arguments: { id: secretId },
  });
  if (secret.error) fail(`secret buffer errored: ${JSON.stringify(secret.error)}`);
  const secretText = (secret.result.content ?? []).map((c) => c.text ?? "").join("");
  if (secretText.includes(SECRET)) fail("a credential crossed the MCP boundary unredacted");
  if (!secretText.includes("[manifold:redacted]")) fail("nothing was redacted; test is vacuous");
  const rawOnDisk = readFileSync(join(home, "buf", secretId, "raw.out"), "utf8");
  if (!rawOnDisk.includes(SECRET)) fail("the store was redacted; it must stay raw");
  console.log("redaction       : redacted over MCP, still raw in the store");

  // Carry-in 2: a failure record is meta-only by design, so the server must recognize it by
  // error_summary + bytes_raw==0 and never go hunting for a raw.out that was never written.
  if (existsSync(join(home, "buf", failureId, "raw.out"))) {
    fail("precondition broken: a failure record should have no raw.out");
  }
  const failed = await request("tools/call", {
    name: "manifold_fetch_full",
    arguments: { id: failureId },
  });
  if (failed.error) fail(`failure record errored: ${JSON.stringify(failed.error)}`);
  const fsc = failed.result.structuredContent ?? {};
  if (fsc.kind !== "failure") fail(`failure record not recognized: ${JSON.stringify(fsc)}`);
  if (fsc.exit !== 101) fail(`exit not parsed from the error: ${JSON.stringify(fsc)}`);
  const failText = (failed.result.content ?? []).map((c) => c.text ?? "").join("");
  if (!failText.includes("E0308")) fail("the recorded error summary did not come back");
  console.log("failure record  : kind=failure exit=" + fsc.exit + ", summary returned, no raw.out probed");

  console.log("\nALL SMOKE CHECKS PASSED");
  cleanup();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
