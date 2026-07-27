#!/usr/bin/env node
// Deterministic large-output generator for probe P1 (and the P2 replacement builder).
//
// Every line is self-identifying and every line is exactly 52 bytes:
//   "L" + 6-digit index + ":" + 43 filler chars + "\n"
// so the child's true byte count is known by construction (52 * lines) and, if the output is
// truncated anywhere, the surviving line indices say exactly where the cut landed. That is what
// makes P1's "is the hook handed the full output?" question answerable without trusting any
// self-reported length.
//
// usage: node emit-large.js <lines> [stream]      stream = stdout (default) | stderr | both

const lines = parseInt(process.argv[2] ?? "2000", 10);
const stream = process.argv[3] ?? "stdout";
if (!Number.isFinite(lines) || lines <= 0) {
  console.error("usage: node emit-large.js <lines> [stdout|stderr|both]");
  process.exit(2);
}

const chunks = [];
for (let i = 0; i < lines; i++) {
  chunks.push("L" + String(i).padStart(6, "0") + ":" + "x".repeat(43) + "\n");
}
const text = chunks.join("");

if (stream === "stdout" || stream === "both") process.stdout.write(text);
if (stream === "stderr" || stream === "both") process.stderr.write(text);

process.stderr.write(`\nEMIT-TOTAL-BYTES=${Buffer.byteLength(text, "utf8")} LINES=${lines}\n`);
