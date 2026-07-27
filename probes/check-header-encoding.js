#!/usr/bin/env node
// One-shot check that Manifold's pointer header survives the hook -> Claude Code -> transcript
// round-trip as valid UTF-8. The header contains U+2192 (a right arrow), and `mfd` writes its
// response as UTF-8 JSON on stdout; if anything in that chain re-encoded it, the model would see
// mojibake in the first line of every shaped result.
//
// PowerShell 5.1 reads a BOM-less UTF-8 file as ANSI and will *display* mojibake regardless, so
// this check has to be done by something that reads UTF-8 properly.
//
// usage: node check-header-encoding.js <transcript.jsonl>

const fs = require("fs");
const raw = fs.readFileSync(process.argv[2], "utf8");
const m = raw.match(/\[manifold\] shaped [^"\\]*/);

if (!m) {
  console.log("header: NOT FOUND in transcript");
  process.exit(1);
}
const header = m[0];
console.log("header (read as UTF-8) :", header);
console.log("contains U+2192 arrow  :", header.includes("\u2192"));
console.log("contains mojibake      :", /\u00c3|\u00e2\u20ac|\u00e2\u2020/.test(header));
