// Task 2.11 — replay the committed sample cast through the REAL asciinema player.
//
//   npm install asciinema-player@3.17.0
//   node replay-check.mjs ./cmd-short-session.cast ./node_modules/asciinema-player
//
// This is deliberately NOT part of `cargo test`: it needs node and a registry
// fetch, and the Rust suite must stay hermetic. The schema validator in
// `tests/recorder_2_11.rs` is the hard gate; this is the independent second
// opinion, and `player-replay.md` records what it said.
//
// The player's parser is not exported from the package, so this copies the
// `core-*.js` chunk beside its siblings and appends ONE re-export line. The
// parsing code itself is upstream's, unmodified — the point of the exercise is
// an oracle we did not write.
import { readFileSync, writeFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";

const [castPath, pkgDir] = process.argv.slice(2);
if (!castPath || !pkgDir) {
  console.error("usage: node replay-check.mjs <cast> <path/to/node_modules/asciinema-player>");
  process.exit(2);
}

const dist = join(resolve(pkgDir), "dist");
const chunk = readdirSync(dist).find((f) => /^core-.*\.js$/.test(f));
if (!chunk) throw new Error(`no core-*.js chunk in ${dist}`);
const shim = join(dist, "replay-check-reexport.mjs");
writeFileSync(shim, readFileSync(join(dist, chunk), "utf8") + "\nexport { parse$2 as parseCast };\n");
const { parseCast } = await import(`file://${shim.replace(/\\/g, "/")}`);

const text = readFileSync(castPath, "utf8");
const rec = await parseCast(new Response(text));
const events = Array.from(rec.events);
const byCode = {};
for (const [, code] of events) byCode[code] = (byCode[code] ?? 0) + 1;

let failures = 0;
const ok = (cond, msg) => {
  console.log(`${cond ? "PASS" : "FAIL"}  ${msg}`);
  if (!cond) failures++;
};

console.log(`player chunk: ${chunk}`);
console.log(`reconstructed: ${rec.cols}x${rec.rows}, ${events.length} events, ${JSON.stringify(byCode)}`);

ok(rec.cols === 80 && rec.rows === 24, "player read the 80x24 geometry from our header");
// Exact, not a floor. `>= 10` would pass with up to three `o` events silently dropped, since
// only `r` and `m` are pinned by count below -- the same absence-shape as the `m >= 1` the
// bite-check caught in the Rust suite, reproduced here in the second oracle.
// Key order follows first appearance in the stream, so canonicalise rather than depend on it.
const counts = JSON.stringify(Object.fromEntries(Object.entries(byCode).sort()));
ok(
  events.length === 13 && counts === '{"m":3,"o":9,"r":1}',
  `player decoded exactly the 13 events this cast holds (${events.length}, ${counts})`,
);
ok(
  events.every((e, i) => i === 0 || e[0] >= events[i - 1][0]),
  "the absolute timeline the player rebuilt from our intervals is monotonic",
);
ok(
  JSON.stringify(events.filter(([, c]) => c === "r").map(([, , d]) => d)) === '["100x30"]',
  "player saw exactly the one resize, payload 100x30 (COLS first)",
);
ok(
  JSON.stringify(events.filter(([, c]) => c === "m").map(([, , d]) => d)) ===
    '["prompt","resize","exit"]',
  "player recovered all three marker labels, in order — the seam 2.7 will feed",
);
// The strongest single check: an implementation we did not write agrees about
// what our delta timings sum to.
const wroteMs = text
  .split("\n")
  .filter((l) => l.startsWith("["))
  .reduce((a, l) => a + Math.round(parseFloat(l.slice(1)) * 1000), 0);
const endMs = events.at(-1)[0];
ok(Math.abs(wroteMs - endMs) < 1, `player's end time ${endMs} ms == the intervals we wrote (${wroteMs} ms)`);

// Negative controls. Without these, "the player did not throw" would be a
// conclusion from an absence: a parser that accepts anything looks identical to
// a correct cast.
for (const [name, broken] of [
  ["header claiming v2", text.replace('"version":3', '"version":2')],
  ["header claiming v9", text.replace('"version":3', '"version":9')],
  ["first line is a comment", "# leading comment\n" + text],
  ["truncated header", text.slice(text.indexOf("\n") + 1)],
]) {
  let verdict;
  try {
    const r = await parseCast(new Response(broken));
    verdict = r.cols === 80 && r.rows === 24 ? "ACCEPTED" : `misparsed (cols=${r.cols})`;
  } catch (e) {
    verdict = `threw: ${e.message}`;
  }
  ok(verdict !== "ACCEPTED", `negative control "${name}" -> ${verdict}`);
}

console.log(failures === 0 ? "\nREPLAY OK" : `\nREPLAY FAILURES: ${failures}`);
process.exit(failures === 0 ? 0 : 1);
