#!/usr/bin/env node
// Builds the oversized `updatedToolOutput` replacement body for probe P2.
//
// The body is deliberately far larger than the 30,000-char inline cap P1 measured, and carries
// three uniquely-greppable markers plus a self-identifying line at every position. Which markers
// survive in the transcript tool_result — and where the surviving line indices stop — is the
// whole measurement: head-only survival means CC head-truncates our replacement, head+tail means
// it middle-truncates, all three means it passes through untouched.
//
// usage: node build-p2-replacement.js <outfile> [lines]

const fs = require("fs");
const [, , outFile, linesArg] = process.argv;
const lines = parseInt(linesArg ?? "2000", 10);

const parts = ["MFDP2-HEAD-MARKER\n"];
for (let i = 0; i < lines; i++) {
  if (i === Math.floor(lines / 2)) parts.push("MFDP2-MID-MARKER\n");
  parts.push("R" + String(i).padStart(6, "0") + ":" + "y".repeat(43) + "\n");
}
parts.push("MFDP2-TAIL-MARKER\n");

const text = parts.join("");
fs.writeFileSync(outFile, text, "utf8");
console.log(`wrote ${outFile}: ${Buffer.byteLength(text, "utf8")} bytes, ${lines} body lines`);
