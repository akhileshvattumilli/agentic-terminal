// Ad-hoc inspector: `node show.mjs <arm> [run]` prints one capture's trajectory and raw bytes.
// Not part of any gate — it is how a human reads a trace.
import fs from "node:fs";
import path from "node:path";
import { HERE } from "./arms.mjs";

const arm = process.argv[2];
const run = process.argv[3] || "1";
const base = path.join(HERE, "results/runs", `${arm}.r${run}`);
const t = JSON.parse(fs.readFileSync(`${base}.traj.json`, "utf8"));

console.log(`${t.name}  truth=${t.truth}  ${t.program} ${t.args.join(" ")}`);
console.log(`tap=${t.tap_bytes} pre=${t.pre_bytes} post=${t.post_bytes} input=${JSON.stringify(t.input)}` +
  ` written=${t.input_written} err=${t.input_write_error} teardown=${t.teardown_outcome}`);
for (const s of t.samples) {
  console.log(
    `t=${String(s.t_ms).padStart(4)} ${s.phase.padEnd(4)} b=${String(s.ev_bytes).padStart(5)}` +
    ` q=${String(s.quiet_ms).padStart(4)} cur=${s.cursor_row},${s.cursor_col} gap=${String(s.cursor_gap).padStart(3)}` +
    ` dmg=${String(s.damage_rows).padStart(2)} run=${s.child_running ? 1 : 0} ` +
    JSON.stringify(s.cursor_row_text)
  );
}
console.log("--- raw ---");
console.log(JSON.stringify(fs.readFileSync(`${base}.raw.bin`, "latin1")));
console.log("--- final screen (non-blank) ---");
for (const [i, r] of t.final_screen.entries()) if (r.trim()) console.log(`${String(i).padStart(2)}| ${r}`);
