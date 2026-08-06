// Regenerates `fixtures/pager-payload.txt`. Committed as well as regenerable, because a pager arm
// whose payload changed length would silently change how many rows `more.com` shows before it
// stops — which is the thing the pager arm measures.
import fs from "node:fs";
import path from "node:path";
import { HERE } from "./arms.mjs";

const LINES = 200;
let s = "";
for (let i = 1; i <= LINES; i++) s += `pager line ${String(i).padStart(3, "0")} ${"x".repeat(20)}\r\n`;
fs.mkdirSync(path.join(HERE, "fixtures"), { recursive: true });
fs.writeFileSync(path.join(HERE, "fixtures/pager-payload.txt"), s, "latin1");
console.log(`wrote ${LINES} lines, ${s.length} bytes`);
