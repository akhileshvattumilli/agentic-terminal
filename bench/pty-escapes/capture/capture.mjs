#!/usr/bin/env node
// Task 1.4-pre — throwaway PTY-escape capture tool.
//
// This is scaffolding, not the deliverable: the committed FIXTURES under
// bench/pty-escapes/fixtures/ are what 1.4a/1.4b read. This script exists so the capture
// is reproducible, not because it ships anywhere.
//
// Mechanism: node-pty (native ConPTY binding on Windows; node 24 is on this machine).
// Not `mfd exec` — mfd exec stays frozen as a bench-only capture utility per ruling (a)
// and this script doesn't touch it or any mfd/crates code.
//
// Usage: node capture.mjs <fixture-name> <command> [args...]
// Writes bench/pty-escapes/fixtures/<fixture-name>/{raw.pty-bytes.txt, meta.json}.
import pty from "node-pty";
import { writeFileSync, mkdirSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURES_DIR = join(HERE, "..", "fixtures");

const [fixtureName, cmd, ...args] = process.argv.slice(2);
if (!fixtureName || !cmd) {
  console.error("usage: node capture.mjs <fixture-name> <command> [args...]");
  process.exit(1);
}

const outDir = join(FIXTURES_DIR, fixtureName);
mkdirSync(outDir, { recursive: true });

const shell = process.platform === "win32" ? "cmd.exe" : "bash";
const shellArgs = process.platform === "win32" ? ["/c", [cmd, ...args].join(" ")] : ["-c", [cmd, ...args].join(" ")];

const startedAt = Date.now();
const p = pty.spawn(shell, shellArgs, {
  name: "xterm-256color",
  cols: 120,
  rows: 30,
  cwd: process.cwd(),
  env: process.env,
});

let raw = Buffer.alloc(0);
p.onData((d) => {
  raw = Buffer.concat([raw, Buffer.from(d, "utf8")]);
});

p.onExit(({ exitCode }) => {
  const durationMs = Date.now() - startedAt;
  writeFileSync(join(outDir, "raw.pty-bytes.txt"), raw);
  writeFileSync(
    join(outDir, "meta.json"),
    JSON.stringify(
      {
        "source-command": [cmd, ...args].join(" "),
        "capture-mode": "pty",
        mechanism: "node-pty (ConPTY on Windows)",
        cwd: process.cwd(),
        "captured-date": new Date().toISOString().slice(0, 10),
        "exit-code": exitCode,
        duration_ms: durationMs,
        bytes: raw.length,
      },
      null,
      2
    ) + "\n"
  );
  console.log(`captured ${fixtureName}: ${raw.length} bytes, exit ${exitCode}, ${durationMs}ms`);
  process.exit(0);
});
