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
const straddleId = "toolu_smoke_straddle";
const longLineId = "toolu_smoke_longline";
const CAP = 16 * 1024;
const SECRET = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";

// Feed payloads as bytes on stdin. Shell pipelines mangle the encoding on Windows, which
// silently becomes "the hook failed open and stored nothing" — an unhelpful way to fail a smoke
// test, and one that took a round to diagnose the first time.
function seed(payload) {
  const r = spawnSync(mfdExe, ["hook", "post"], {
    input: JSON.stringify(payload),
    env: { ...process.env, MANIFOLD_HOME: home },
  });
  // Exit 0 proves nothing on its own: `mfd` fails OPEN by design, so a hook that stored nothing
  // at all also exits 0. Check that the record actually landed, or every assertion downstream is
  // running against an empty store and passing for the wrong reason.
  if (r.status !== 0) {
    console.log("FAIL: seeding hook exited", r.status, r.stderr?.toString());
    process.exit(1);
  }
  const committed = join(home, "buf", payload.tool_use_id, "meta.json");
  if (!existsSync(committed)) {
    console.log(
      `FAIL: seeding ${payload.tool_use_id} exited 0 but committed no record (mfd fails open) —`,
      r.stderr?.toString()
    );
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
  // Two shapes that between them cover all three CRITICAL bypass sites. Seeded through the real
  // writer so the assertions run against genuinely stored buffers.
  const filler = "x".repeat(99) + "\n";
  let straddle = "";
  while (straddle.length < CAP - filler.length) straddle += filler;
  straddle += "token=" + SECRET + "\n" + lines.slice(0, 200).join("\n");
  seed(success(straddleId, straddle));

  // One enormous line, so a page cut has no newline to land on — the site that reassembled a
  // live credential across two pages before the redact-before-windowing fix.
  seed(success(longLineId, "y".repeat(CAP - 12) + "token=" + SECRET + "z".repeat(4000)));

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

  // ASSERT, do not merely print. The earlier version logged these and carried on, so a broken
  // tools/list schema would have been mentioned in passing and still exited 0 — a smoke test that
  // reports a failure without failing is worse than none, because it is trusted.
  const notReadOnly = list.result.tools.filter((t) => t.annotations?.readOnlyHint !== true);
  if (notReadOnly.length) fail(`readOnlyHint missing on: ${notReadOnly.map((t) => t.name)}`);

  const expectedSchemas = {
    manifold_fetch_full: ["id", "limit_bytes", "offset", "stream"],
    manifold_search_output: ["context_lines", "id", "max_matches", "pattern"],
    manifold_tail: ["id", "lines", "stream"],
    manifold_list_recent: ["limit"],
  };
  for (const [tool, want] of Object.entries(expectedSchemas)) {
    const t = list.result.tools.find((x) => x.name === tool);
    const got = Object.keys(t.inputSchema.properties ?? {}).sort();
    if (JSON.stringify(got) !== JSON.stringify(want)) {
      fail(`${tool} schema properties drifted: got ${got}, want ${want}`);
    }
    if (tool !== "manifold_list_recent" && !(t.inputSchema.required ?? []).includes("id")) {
      fail(`${tool} schema does not require \`id\``);
    }
  }

  // The advertised minimum must be the floor the handler actually enforces. It said `1` while the
  // handler silently raised 1..=1023 to 1024 — and the schema is the first thing the model reads,
  // so it was being told it had a control it did not have.
  const limitSchema = list.result.tools.find((t) => t.name === "manifold_fetch_full").inputSchema
    .properties.limit_bytes;
  if (limitSchema.minimum !== 1024) {
    fail(`limit_bytes advertises minimum ${limitSchema.minimum}, but the handler floors at 1024`);
  }
  console.log("schemas         : properties + required id + limit_bytes minimum asserted");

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

  // `tail` and `search_output` had ZERO protocol coverage, and two of the three CRITICAL bypass
  // sites lived in them. Exercise both, and check the redaction claim at the boundary.
  const tailed = await request("tools/call", {
    name: "manifold_tail",
    arguments: { id: straddleId, lines: 5000 },
  });
  if (tailed.error) fail(`tail errored: ${JSON.stringify(tailed.error)}`);
  const tailText = (tailed.result.content ?? []).map((c) => c.text ?? "").join("");
  if (tailText.includes(SECRET)) fail("tail leaked the credential");
  if (tailText.includes("qrstuvwxyzAB")) fail("tail's front-cut stranded the secret's body");
  console.log("tail            : ok, no credential and no stranded half");

  const searched = await request("tools/call", {
    name: "manifold_search_output",
    arguments: { id: straddleId, pattern: "token", context_lines: 1 },
  });
  if (searched.error) fail(`search errored: ${JSON.stringify(searched.error)}`);
  const searchText = (searched.result.content ?? []).map((c) => c.text ?? "").join("");
  if (searchText.includes(SECRET)) fail("search leaked the credential");
  console.log("search_output   : ok, matches returned without the credential");

  // The assertion that would have caught the CRITICAL: page each hostile buffer to exhaustion and
  // check the CONCATENATION. A split credential is invisible in any single page and obvious here.
  for (const [label, id] of [
    ["straddling page boundary", straddleId],
    ["inside one over-long line", longLineId],
  ]) {
    let all = "";
    let offset = 0;
    let pages = 0;
    for (;;) {
      const r = await request("tools/call", {
        name: "manifold_fetch_full",
        arguments: { id, offset },
      });
      if (r.error) fail(`paging ${label} errored: ${JSON.stringify(r.error)}`);
      all += (r.result.content ?? []).map((c) => c.text ?? "").join("");
      const next = r.result.structuredContent?.next_offset;
      if (++pages > 60) fail(`paging ${label} did not terminate`);
      if (next === undefined || next === null) break;
      if (next === offset) fail(`paging ${label} stalled: next_offset === offset`);
      offset = next;
    }
    if (all.includes(SECRET)) fail(`credential reassembled across pages (${label})`);
    if (all.includes("ghp_0123456789")) fail(`leading half of the credential leaked (${label})`);
    if (all.includes("qrstuvwxyzAB")) fail(`trailing half of the credential leaked (${label})`);
    console.log(`paged ${pages} pages : no credential across the concatenation (${label})`);
  }

  // The HIGH: limit_bytes 0 used to return an empty page whose next_offset equalled the current
  // offset, with a hint telling the model to retry at that same offset — an infinite loop.
  const zero = await request("tools/call", {
    name: "manifold_fetch_full",
    arguments: { id: bufferId, offset: 0, limit_bytes: 0 },
  });
  if (zero.error) fail(`limit_bytes=0 errored: ${JSON.stringify(zero.error)}`);
  const zsc = zero.result.structuredContent ?? {};
  if (zsc.next_offset === 0) fail("limit_bytes=0 still stalls: next_offset === offset");
  if (!(zsc.returned_bytes > 0)) fail("limit_bytes=0 returned an empty page");
  console.log("limit_bytes=0   : clamped, returned", zsc.returned_bytes, "B and advanced");

  console.log("\nALL SMOKE CHECKS PASSED");
  cleanup();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
