#!/usr/bin/env node
// Task 1.9b — analysis. Reads a run directory produced by `run.mjs`; invokes nothing costly.
//
// Five numbers, and the reason each is shaped the way it is:
//
// 1. GATE — shaped task-success pass-rate >= raw pass-rate. Reported as a gate with a verdict, not
//    as a vibe. The oracle is the verification exit code recorded by run.mjs and nothing else.
//
// 2. PER-CLASS MEDIAN TOKEN REDUCTION — per class, never blended. A single cross-class average is
//    explicitly forbidden: task 0.6 found 3 of 5 canonical commands have almost nothing to remove
//    in pipe mode, so a blended number is dominated by which classes happened to appear and hides
//    exactly the fact the phase gate needs to see. `selftest.mjs` guards the prohibition.
//
//    This figure is measured WITHIN the shaped arm, not across arms, and that is deliberate: the
//    two arms take different trajectories, so command N of a shaped run and command N of a raw run
//    are different commands and cannot be paired. Within the shaped arm the pairing is exact —
//    `meta.json` records `bytes_raw`/`bytes_shaped` for the same tool_use_id, and `raw.out` holds
//    the pre-shaping bytes — so raw-vs-shaped is measured on one command at a time.
//
// 3. NET TOKEN EFFECT INCLUDING RECOVERY — per task, across arms. Total tool_result tokens the
//    model received, plus every MCP recovery request and response. A shaped run that triggers
//    three fetch_full calls may be a net loss; this is the number that finds out.
//
// 4. LATENCY — carried from task 1.0-oh, not re-measured, with a drift check against its source.
//
// 5. ERROR RETENTION + DETECTOR — carried from bench/injected-errors/harness.mjs, with the
//    detector figure relabelled honestly (see renderReport).
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { classOf, CLASSES } from "./classify.mjs";
import { makeCounter, memoize } from "./tokens.mjs";
import { parseTranscript } from "./transcript.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");

/// Task 1.0-oh's measured per-command hook cost, carried rather than re-measured.
/// `source_claim` is verified against the file below on every report so a silently-updated
/// baseline cannot leave a stale number sitting next to a fresh token win.
const OVERHEAD_CITATION = {
  mean_ms: 170.5,
  median_ms: 168.1,
  arm: "as-is (unsigned dev build, no Defender exclusion), n=50, warmup 5",
  source: "bench/overhead/postonly-baseline.md",
  note:
    "One `mfd hook post` spawn per matched Bash command. v2 dropped the PreToolUse hook, so this " +
    "IS the whole per-command budget. Unmatched commands cost ~0 (CC's matcher decides before mfd " +
    "is spawned), which is why the `if` allowlist is load-bearing for latency and not just for noise.",
};

export function median(xs) {
  const s = xs.filter((x) => Number.isFinite(x)).slice().sort((a, b) => a - b);
  if (s.length === 0) return null;
  const mid = s.length >> 1;
  return s.length % 2 ? s[mid] : (s[mid - 1] + s[mid]) / 2;
}

// --- 1. the gate ------------------------------------------------------------------------------

/// Pure, so selftest can feed it synthetic trials and prove a regression is actually caught.
export function computeGate(trials) {
  const byTask = new Map();
  for (const t of trials) {
    if (!byTask.has(t.task)) byTask.set(t.task, { shaped: [], raw: [] });
    const arm = byTask.get(t.task)[t.condition];
    if (arm) arm.push(t.passed === true);
  }
  const perTask = [];
  let shapedPass = 0;
  let shapedN = 0;
  let rawPass = 0;
  let rawN = 0;
  for (const [task, arms] of byTask) {
    const sp = arms.shaped.filter(Boolean).length;
    const rp = arms.raw.filter(Boolean).length;
    shapedPass += sp;
    shapedN += arms.shaped.length;
    rawPass += rp;
    rawN += arms.raw.length;
    perTask.push({
      task,
      shaped_pass: sp,
      shaped_n: arms.shaped.length,
      raw_pass: rp,
      raw_n: arms.raw.length,
      shaped_rate: arms.shaped.length ? sp / arms.shaped.length : null,
      raw_rate: arms.raw.length ? rp / arms.raw.length : null,
      // A per-task regression does not by itself fail the gate (the gate is stated over the
      // pass-rate, and with N=5 one task's single flip is inside the noise) — but it is never
      // hidden either. Both are printed.
      regression:
        arms.shaped.length && arms.raw.length ? sp / arms.shaped.length < rp / arms.raw.length : false,
    });
  }
  const shaped_rate = shapedN ? shapedPass / shapedN : null;
  const raw_rate = rawN ? rawPass / rawN : null;
  const comparable = shapedN > 0 && rawN > 0;
  // A run in which NOTHING passed in either arm satisfies `0 >= 0` and would print the phase's
  // headline number as PASS. That is not a tie between two working arms — it is a sweep that
  // measured nothing, and `run.mjs` records a crashed trial as `passed: false`, so missing
  // binaries, expired CC auth, or 60 timeouts all land here. This is the same
  // absence-reads-as-success shape closed at five sites in checks.mjs; it survived because the
  // sweep had not reached this file. Found by review 2026-07-27.
  const degenerate = comparable && shapedPass + rawPass === 0;
  return {
    per_task: perTask,
    shaped_pass: shapedPass,
    shaped_n: shapedN,
    raw_pass: rawPass,
    raw_n: rawN,
    shaped_rate,
    raw_rate,
    comparable,
    degenerate,
    // UNEVALUATED, not PASS, when one arm is missing or when neither arm passed anything. A gate
    // that passes because half of it was never run — or because all of it failed — is worse than
    // no gate. A genuine tie between two arms that both passed is still a PASS.
    verdict: !comparable
      ? "UNEVALUATED (both arms required)"
      : degenerate
        ? "UNEVALUATED (degenerate: every trial failed in BOTH arms — the sweep measured nothing; check binaries, CC auth and timeouts before reading anything else in this report)"
        : shaped_rate >= raw_rate
          ? "PASS"
          : "FAIL",
    task_regressions: perTask.filter((p) => p.regression).map((p) => p.task),
  };
}

// --- 2 & 3. token accounting ------------------------------------------------------------------

function trialDirOf(runDir, trial) {
  return join(runDir, "trials", trial.trial_id);
}

/// Per-command, within-arm reduction, bucketed by class. Bytes always; tokens when a backend
/// exists. Commands whose `raw.out` copy was capped by run.mjs are EXCLUDED from the token math
/// and listed in `excluded`, because a truncated copy would understate the raw side.
async function computePerClass(runDir, trials, counter) {
  const rows = [];
  const excluded = [];
  for (const trial of trials) {
    if (trial.condition !== "shaped") continue; // the raw arm's store is empty by construction
    const dir = trialDirOf(runDir, trial);
    const envPath = join(dir, "envelopes.json");
    if (!existsSync(envPath)) continue;
    const capped = new Set((trial.raw_out_storage_capped ?? []).map((c) => c.id));
    for (const env of JSON.parse(readFileSync(envPath, "utf8"))) {
      const cls = classOf(env.cmd ?? "");
      const row = {
        trial_id: trial.trial_id,
        id: env.id,
        cmd: env.cmd,
        class: cls,
        bytes_raw: env.bytes_raw,
        bytes_shaped: env.bytes_shaped,
        truncated: env.truncated,
        byte_reduction: env.bytes_raw > 0 ? (env.bytes_raw - env.bytes_shaped) / env.bytes_raw : 0,
        tokens_raw: null,
        tokens_shaped: null,
        token_reduction: null,
      };
      if (counter.available) {
        if (!env.truncated) {
          // Byte-identical passthrough: raw and shaped are the same string, so one count does
          // both and the reduction is 0 by construction rather than by measurement error.
          const n = await counter.count(env.shaped_output ?? "");
          row.tokens_raw = n;
          row.tokens_shaped = n;
          row.token_reduction = 0;
        } else {
          const rawPath = join(dir, "raw", `${env.id}.out`);
          if (capped.has(env.id) || !existsSync(rawPath)) {
            excluded.push({ id: env.id, trial: trial.trial_id, reason: capped.has(env.id) ? "raw.out copy capped for storage" : "raw.out not collected" });
          } else {
            row.tokens_raw = await counter.count(readFileSync(rawPath, "utf8"));
            row.tokens_shaped = await counter.count(env.shaped_output ?? "");
            row.token_reduction = row.tokens_raw > 0 ? (row.tokens_raw - row.tokens_shaped) / row.tokens_raw : 0;
          }
        }
      }
      rows.push(row);
    }
  }

  const byClass = [];
  for (const cls of CLASSES) {
    const inClass = rows.filter((r) => r.class === cls);
    if (inClass.length === 0) continue;
    byClass.push({
      class: cls,
      n_commands: inClass.length,
      n_truncated: inClass.filter((r) => r.truncated).length,
      median_byte_reduction: median(inClass.map((r) => r.byte_reduction)),
      median_token_reduction: median(inClass.map((r) => r.token_reduction)),
      n_token_measured: inClass.filter((r) => r.token_reduction !== null).length,
      median_bytes_raw: median(inClass.map((r) => r.bytes_raw)),
    });
  }
  return { rows, byClass, excluded };
}

/// Total tool_result tokens the model received in a trial, plus everything the recovery path cost.
async function computeTrialCost(runDir, trial, counter) {
  const tPath = join(trialDirOf(runDir, trial), "transcript.jsonl");
  if (!existsSync(tPath)) return null;
  const parsed = parseTranscript(tPath);
  const cost = {
    bash_calls: parsed.bash.length,
    recovery_calls: parsed.recovery.length,
    bash_result_bytes: 0,
    recovery_bytes: 0,
    bash_result_tokens: counter.available ? 0 : null,
    recovery_tokens: counter.available ? 0 : null,
  };
  for (const b of parsed.bash) {
    cost.bash_result_bytes += b.result_bytes ?? 0;
    if (counter.available && b.result_text !== null) cost.bash_result_tokens += await counter.count(b.result_text);
  }
  for (const r of parsed.recovery) {
    // Both directions count. The request is small but it is real context, and a recovery loop that
    // issues ten cheap searches is exactly the shape this number exists to expose.
    cost.recovery_bytes += (r.result_bytes ?? 0) + (r.request_bytes ?? 0);
    if (counter.available) {
      if (r.result_text !== null) cost.recovery_tokens += await counter.count(r.result_text);
      cost.recovery_tokens += await counter.count(r.request_text ?? "");
    }
  }
  cost.net_bytes = cost.bash_result_bytes + cost.recovery_bytes;
  cost.net_tokens = counter.available ? cost.bash_result_tokens + cost.recovery_tokens : null;
  return cost;
}

/// Pure: given per-trial costs, produce the per-task shaped-vs-raw net comparison.
/// Exported so selftest can prove a recovery-heavy shaped run is reported as a NET LOSS.
export function computeNet(costRows) {
  const byTask = new Map();
  for (const row of costRows) {
    if (!row.cost) continue;
    if (!byTask.has(row.task)) byTask.set(row.task, { shaped: [], raw: [] });
    byTask.get(row.task)[row.condition]?.push(row.cost);
  }
  const out = [];
  for (const [task, arms] of byTask) {
    const med = (arr, key) => median(arr.map((c) => c[key]).filter((v) => v !== null && v !== undefined));
    const shapedTokens = med(arms.shaped, "net_tokens");
    const rawTokens = med(arms.raw, "net_tokens");
    const shapedBytes = med(arms.shaped, "net_bytes");
    const rawBytes = med(arms.raw, "net_bytes");
    // "Both arms measured zero" is not a tie, it is an empty measurement — see net_loss below.
    const degenerate = (shapedTokens === 0 && rawTokens === 0) || (shapedTokens === null && rawTokens === null && shapedBytes === 0 && rawBytes === 0);
    out.push({
      task,
      n_shaped: arms.shaped.length,
      n_raw: arms.raw.length,
      median_shaped_net_tokens: shapedTokens,
      median_raw_net_tokens: rawTokens,
      median_shaped_net_bytes: shapedBytes,
      median_raw_net_bytes: rawBytes,
      median_recovery_calls_shaped: median(arms.shaped.map((c) => c.recovery_calls)),
      median_recovery_calls_raw: median(arms.raw.map((c) => c.recovery_calls)),
      median_recovery_tokens_shaped: med(arms.shaped, "recovery_tokens"),
      token_delta: shapedTokens !== null && rawTokens !== null ? rawTokens - shapedTokens : null,
      byte_delta: shapedBytes !== null && rawBytes !== null ? rawBytes - shapedBytes : null,
      degenerate,
      // The whole point of the field: a positive delta is a saving, a negative one is a NET LOSS
      // caused by recovery traffic, and the report must say the second out loud.
      //
      // `null` on a degenerate row rather than `false`. Both arms measuring ZERO means no tool
      // output was seen at all, and "0 > 0 is false" would render that as "no net loss" — reading
      // as a clean result when nothing was measured. Same shape as the gate bug above; found by
      // asking the audit question a second time.
      net_loss: degenerate
        ? null
        : shapedTokens !== null && rawTokens !== null
          ? shapedTokens > rawTokens
          : shapedBytes !== null && rawBytes !== null
            ? shapedBytes > rawBytes
            : null,
    });
  }
  return out;
}

// --- 4 & 5. carried-through figures -------------------------------------------------------------

function overheadCitation() {
  const path = join(REPO_ROOT, OVERHEAD_CITATION.source);
  let drift = "source file not found";
  if (existsSync(path)) {
    const text = readFileSync(path, "utf8");
    drift = text.includes(String(OVERHEAD_CITATION.mean_ms))
      ? null
      : `CITED FIGURE NO LONGER APPEARS IN ${OVERHEAD_CITATION.source} — it has been re-measured or edited; re-read it before trusting the latency column`;
  }
  return { ...OVERHEAD_CITATION, drift };
}

/// Run task 1.2/1.4e's harness and carry its numbers. Never modified, only consumed.
function injectedErrorFigures() {
  const harness = join(REPO_ROOT, "bench", "injected-errors", "harness.mjs");
  if (!existsSync(harness)) return { available: false, reason: "bench/injected-errors/harness.mjs not found" };
  const proc = spawnSync("node", [harness], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  const text = `${proc.stdout ?? ""}\n${proc.stderr ?? ""}`;
  const retention = text.match(/retention:\s*(\d+)\/(\d+)/);
  const detector = text.match(/precision over benign set:\s*([\d.]+)%/);
  return {
    available: true,
    exit_code: proc.status,
    green: proc.status === 0,
    retention_retained: retention ? Number(retention[1]) : null,
    retention_total: retention ? Number(retention[2]) : null,
    detector_specificity_pct: detector ? Number(detector[1]) : null,
    raw_output: text.trim(),
  };
}

// --- rendering ----------------------------------------------------------------------------------

const pct = (x) => (x === null || x === undefined ? "—" : `${(x * 100).toFixed(1)}%`);
const num = (x) => (x === null || x === undefined ? "—" : String(x));

export function renderReport(model) {
  const L = [];
  const {
    ccVersion, runDir, counter, gate, perClass, net, overhead, injected, trials, skipped, shapingNote, costRows,
  } = model;

  L.push(`# Manifold 1.9b — shaped vs raw benchmark report`);
  L.push("");
  L.push(`- run: \`${runDir}\``);
  L.push(`- **Claude Code version under test: ${ccVersion}** (recorded on every row below)`);
  L.push(`- trials collected: ${trials.length}`);
  L.push(`- token backend: ${counter.backend}`);
  L.push("");
  L.push(`> [!important] What the shaped arm was actually measuring`);
  L.push(`> ${shapingNote}`);
  L.push("");
  if (skipped?.length) {
    L.push(`> [!warning] Coverage was reduced and this is the whole list`);
    for (const s of skipped) L.push(`> - **${s.task}** skipped: ${s.reason}`);
    L.push("");
  }

  L.push(`## 1. Gate — task success (oracle: verification exit code only, no LLM judge)`);
  L.push("");
  L.push(`| task | shaped pass | raw pass | shaped rate | raw rate | cc version |`);
  L.push(`|---|---|---|---|---|---|`);
  for (const t of gate.per_task) {
    L.push(`| ${t.task}${t.regression ? " ⚠︎" : ""} | ${t.shaped_pass}/${t.shaped_n} | ${t.raw_pass}/${t.raw_n} | ${pct(t.shaped_rate)} | ${pct(t.raw_rate)} | ${ccVersion} |`);
  }
  L.push(`| **overall** | ${gate.shaped_pass}/${gate.shaped_n} | ${gate.raw_pass}/${gate.raw_n} | **${pct(gate.shaped_rate)}** | **${pct(gate.raw_rate)}** | ${ccVersion} |`);
  L.push("");
  L.push(`**GATE (shaped pass-rate ≥ raw pass-rate): ${gate.verdict}**`);
  if (gate.degenerate) {
    L.push("");
    L.push(`> [!warning] Nothing passed in either arm — this run measured nothing`);
    L.push(`> ${gate.shaped_pass}/${gate.shaped_n} shaped and ${gate.raw_pass}/${gate.raw_n} raw. \`0 >= 0\` is arithmetically a tie, but it is not a result: a crashed trial is recorded as \`passed: false\`, so missing binaries, expired Claude Code auth, or wholesale timeouts all land here. **Treat every other number in this report as unfounded until this is explained.** The per-trial appendix has each trial's \`verify exit\` and \`claude ms\`.`);
  }
  if (gate.task_regressions.length) L.push(`⚠︎ per-task regressions (do not fail the stated gate, but are not hidden): ${gate.task_regressions.join(", ")}`);
  L.push("");

  // A task whose shaped arm stored nothing measured nothing. Reporting "no difference" there as a
  // result would be reporting a null as a finding, so it gets its own callout above the numbers.
  const unshapedTasks = model.unshapedTasks ?? [];
  if (unshapedTasks.length) {
    L.push(`> [!warning] ${unshapedTasks.length} task(s) shaped NOTHING — their two arms are the same product`);
    L.push(`> No Bash command in the shaped arm matched the production allowlist \`${JSON.stringify(model.allowlist ?? [])}\`, so the hook never fired, no buffer was stored, and the MCP recovery path was unreachable. Any shaped-vs-raw difference for these is trajectory noise, not shaping:`);
    for (const u of unshapedTasks) {
      L.push(`> - **${u.task}**${u.requires_mcp_recovery ? " — marked `requires-mcp-recovery`, so the recovery path this task exists to exercise was never reachable" : ""}`);
    }
    L.push("");
  }

  L.push(`## 2. Per-class median token reduction (shaped arm, per command)`);
  L.push("");
  L.push(`Measured within the shaped arm, one command at a time: \`meta.json\`'s \`bytes_raw\`/\`bytes_shaped\` and the stored \`raw.out\` describe the *same* \`tool_use_id\`, so this pairing is exact. Cross-arm pairing is impossible — the two arms take different trajectories.`);
  L.push("");
  L.push(`**No blended cross-class figure is reported, by design.** Three of five canonical commands have almost nothing to remove in pipe mode (task 0.6), so an average across classes is dominated by which classes happened to appear and hides the thing the phase gate needs to see.`);
  L.push("");
  L.push(`| class | commands | of which shaped | median token reduction | median byte reduction | median raw bytes | cc version |`);
  L.push(`|---|---|---|---|---|---|---|`);
  for (const c of perClass.byClass) {
    const tok = c.n_token_measured === c.n_commands ? pct(c.median_token_reduction) : `${pct(c.median_token_reduction)} (n=${c.n_token_measured}/${c.n_commands})`;
    L.push(`| ${c.class} | ${c.n_commands} | ${c.n_truncated} | ${counter.available ? tok : "— (no token backend)"} | ${pct(c.median_byte_reduction)} | ${num(c.median_bytes_raw)} | ${ccVersion} |`);
  }
  if (perClass.byClass.length === 0) L.push(`| _(no commands in the store)_ | | | | | | ${ccVersion} |`);
  L.push("");
  L.push(`Denominator note: the store only sees commands the \`if\` allowlist matched, so this table's "commands" column is not a census of the session's Bash calls (l2-payload-contract §7c).`);
  if (perClass.excluded.length) {
    L.push("");
    L.push(`Excluded from the token math (never silently): ${perClass.excluded.map((e) => `${e.id} (${e.reason})`).join("; ")}`);
  }
  L.push("");

  L.push(`## 3. NET token effect, including MCP recovery calls`);
  L.push("");
  L.push(`Every tool_result the model received, plus every recovery request AND response. A shaped run that triggers recovery traffic can be a net loss; that is what this table is for.`);
  L.push("");
  L.push(`| task | shaped net tokens | raw net tokens | delta (+ = saving) | recovery calls (shaped) | recovery tokens (shaped) | net loss? | cc version |`);
  L.push(`|---|---|---|---|---|---|---|---|`);
  for (const t of net) {
    const lossCell = t.degenerate
      ? "**— nothing measured**"
      : t.net_loss === null
        ? "—"
        : t.net_loss
          ? "**YES — NET LOSS**"
          : "no";
    L.push(`| ${t.task} | ${num(t.median_shaped_net_tokens)} | ${num(t.median_raw_net_tokens)} | ${num(t.token_delta)} | ${num(t.median_recovery_calls_shaped)} | ${num(t.median_recovery_tokens_shaped)} | ${lossCell} | ${ccVersion} |`);
  }
  if (net.length === 0) L.push(`| _(no paired trials)_ | | | | | | | ${ccVersion} |`);
  L.push("");
  L.push(`Byte equivalents (exact, backend-independent): ${net.map((t) => `${t.task} ${num(t.median_shaped_net_bytes)} vs ${num(t.median_raw_net_bytes)}`).join("; ") || "—"}`);
  L.push("");

  L.push(`## 4. Latency cost, carried from task 1.0-oh (not re-measured here)`);
  L.push("");
  L.push(`| arm | mean ms | median ms | source |`);
  L.push(`|---|---|---|---|`);
  L.push(`| ${overhead.arm} | ${overhead.mean_ms} | ${overhead.median_ms} | ${overhead.source} |`);
  L.push("");
  L.push(overhead.note);
  if (overhead.drift) L.push(`\n> [!warning] ${overhead.drift}`);
  L.push("");
  L.push(`The go/no-go decision must read this table and §2/§3 together: a token win is bought at ~${overhead.mean_ms} ms per matched Bash command.`);
  L.push("");

  L.push(`## 5. Error retention and the detector figure, carried from bench/injected-errors`);
  L.push("");
  if (!injected.available) {
    L.push(`unavailable: ${injected.reason}`);
  } else {
    L.push(`| figure | value | status |`);
    L.push(`|---|---|---|`);
    // Both operands must be FINITE before GREEN. `null === null` is true, so an unparsed figure —
    // which happens if bench/injected-errors/harness.mjs changes its wording or dies before
    // printing — used to render as `—/— | GREEN`. A §12 criterion-3 figure that reports a pass
    // because it could not be read is the exact failure mode this whole track exists to prevent.
    const retentionParsed = Number.isFinite(injected.retention_retained) && Number.isFinite(injected.retention_total);
    const retentionStatus = !retentionParsed
      ? "**UNREADABLE — not a pass**"
      : injected.retention_retained === injected.retention_total
        ? "GREEN"
        : "**RED**";
    L.push(`| injected-error retention | ${retentionParsed ? `${injected.retention_retained}/${injected.retention_total}` : "could not parse"} | ${retentionStatus} |`);
    const specParsed = Number.isFinite(injected.detector_specificity_pct);
    L.push(`| detector, benign fixtures not flagged | ${specParsed ? `${injected.detector_specificity_pct}%` : "**could not parse**"} | ${specParsed ? "see label below" : "**UNREADABLE — not a pass**"} |`);
    if (!retentionParsed || !specParsed) {
      L.push("");
      L.push(`> [!warning] A carried-through figure could not be read out of \`bench/injected-errors/harness.mjs\`. Its output format has changed, or it failed before printing. **Do not read a missing figure as a passing one** — the harness's raw output is in \`report.json\` under \`injected.raw_output\`.`);
    }
    L.push(`| harness exit code | ${injected.exit_code} | ${injected.green ? "GREEN" : "RED"} |`);
    L.push("");
    // The label is the point. This number has been described as "precision 100%" elsewhere; it is
    // not precision, and saying so is cheaper than having a gate rest on a laundered figure.
    L.push(`> [!important] What that detector number is, precisely`);
    L.push(`> It is **fixture-level specificity**: the fraction of the benign fixture set that the detector did NOT flag, over a denominator of **4 fixtures**. It is not precision (no true/false-positive counts over flagged items), and **recall is UNMEASURED** — nothing here establishes that the detector finds the errors it should. Do not restate it as "precision 100%".`);
    L.push("");
    L.push(`Retention is scoped to error content inside SUCCESSFUL output. Probe P7 established that Manifold structurally cannot drop a line from a failing command (\`updatedToolOutput\` is ignored on \`PostToolUseFailure\`), so truncation only ever touches zero-exit output.`);
  }
  L.push("");

  L.push(`## Appendix — per-trial rows`);
  L.push("");
  L.push(`| trial | task | condition | passed | verify exit | claude ms | verify ms | bash calls | recovery calls | cc version |`);
  L.push(`|---|---|---|---|---|---|---|---|---|---|`);
  for (const t of trials) {
    const c = costRows.find((r) => r.trial_id === t.trial_id)?.cost;
    L.push(`| ${t.trial_id} | ${t.task} | ${t.condition} | ${t.passed ? "PASS" : "fail"} | ${num(t.verify_exit)} | ${num(t.claude_ms)} | ${num(t.verify_ms)} | ${num(c?.bash_calls ?? t.bash_calls)} | ${num(c?.recovery_calls ?? t.recovery_calls)} | ${t.cc_version ?? ccVersion} |`);
  }
  L.push("");
  return L.join("\n");
}

// --- main -----------------------------------------------------------------------------------------

async function main() {
  const runDir = process.argv[2];
  if (!runDir) {
    console.error("usage: node report.mjs <run-dir>   (a directory produced by run.mjs)");
    return 2;
  }
  const resultsPath = join(runDir, "trials.json");
  if (!existsSync(resultsPath)) {
    console.error(`no trials.json in ${runDir}`);
    return 2;
  }
  const results = JSON.parse(readFileSync(resultsPath, "utf8"));
  const counter = memoize(await makeCounter());

  const gate = computeGate(results.trials);
  const perClass = await computePerClass(runDir, results.trials, counter);
  const costRows = [];
  for (const t of results.trials) {
    costRows.push({ trial_id: t.trial_id, task: t.task, condition: t.condition, cost: await computeTrialCost(runDir, t, counter) });
  }
  const net = computeNet(costRows);

  // Which tasks shaped nothing at all? Derived from the collected evidence (envelope counts per
  // shaped trial), not from the pre-flight guess, so it reflects what CC's own matcher did.
  const shapedEnvelopeCount = new Map();
  for (const t of results.trials) {
    if (t.condition !== "shaped") continue;
    shapedEnvelopeCount.set(t.task, (shapedEnvelopeCount.get(t.task) ?? 0) + (t.store_envelopes ?? 0));
  }
  const preflightByTask = new Map((results.preflight_unmatched ?? []).map((u) => [u.task, u]));
  const unshapedTasks = [...shapedEnvelopeCount.entries()]
    .filter(([, n]) => n === 0)
    .map(([task]) => ({ task, requires_mcp_recovery: preflightByTask.get(task)?.requires_mcp_recovery ?? null }));

  const model = {
    unshapedTasks,
    allowlist: results.allowlist,
    ccVersion: results.cc_version,
    runDir,
    counter,
    gate,
    perClass,
    net,
    costRows,
    overhead: overheadCitation(),
    injected: injectedErrorFigures(),
    trials: results.trials,
    skipped: results.skipped,
    shapingNote:
      process.env.MFD_SHAPING_NOTE ??
      "UNSTATED. Set MFD_SHAPING_NOTE to record whether these binaries carry task 1.6's composed " +
        "pipeline or the P0 content-blind head/tail backstop. If 1.6 has not landed, the shaped arm " +
        "measured the BACKSTOP and no number here may be reported as a pipeline result.",
  };

  const md = renderReport(model);
  writeFileSync(join(runDir, "report.md"), md + "\n", "utf8");
  writeFileSync(
    join(runDir, "report.json"),
    JSON.stringify({ cc_version: model.ccVersion, token_backend: counter.backend, gate, per_class: perClass.byClass, per_class_commands: perClass.rows, net, overhead: model.overhead, injected: model.injected, skipped: results.skipped, unshaped_tasks: unshapedTasks, allowlist: results.allowlist }, null, 2),
    "utf8"
  );
  console.log(md);
  console.log(`\nwrote ${join(runDir, "report.md")} and report.json`);
  return 0;
}

// Importable for selftest; only runs the CLI when invoked directly.
//
// `pathToFileURL`, not a hand-rolled `file://${path}`: on Windows the hand-rolled form yields
// `file://C:/…` while `import.meta.url` is `file:///C:/…`, so the comparison silently never matches
// and the CLI exits 0 having printed nothing. Cost one debugging round; recorded so it stays fixed.
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exit(await main());
}
