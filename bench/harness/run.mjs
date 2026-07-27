#!/usr/bin/env node
// Task 1.9b — the paired shaped-vs-raw sweep driver.
//
// One trial = one (task, condition, trial-index):
//   1. clone the task's pinned bundle to a fresh workdir  (bench/tasks/verify.mjs setup)
//   2. write the PRODUCTION registration into that workdir (registration.mjs, asserted)
//   3. run ONE non-interactive `claude -p` turn against it
//   4. run the task's verification command       -> ITS EXIT CODE IS THE ONLY ORACLE
//   5. collect the transcript + the isolated store, then throw the workdir away
//
// Collection and analysis are deliberately separate programs. This one only gathers artifacts;
// `report.mjs` computes every number from them. That split means the expensive half (real model
// invocations, real owner quota) runs once and the cheap half can be re-run when the token backend
// changes, a metric is added, or a number is disputed — without spending quota to re-answer.
//
// ORACLE: the verification script's exit code, and nothing else. No LLM judge, not as a tiebreak,
// not as a supplement. `selftest.mjs` proves the oracle discriminates by fixing a task by hand and
// showing verify flips from non-zero to zero.
//
// CONDITIONS: `shaped` and `raw` run the IDENTICAL registration. `raw` adds `MANIFOLD_DISABLE=1`,
// which is the shipped kill-switch — `mfd hook post` becomes a no-op and `mfd-mcp` degrades to
// empty results with an explicit "Manifold is disabled" message (crates/mfd-mcp/src/tools.rs:623).
// There is no second binary and no separate code path, which is the point: the control condition
// is the product with its own switch off, so anything the two arms differ by is Manifold's effect
// and not a difference in how they were built. It also means the MCP tool DEFINITIONS are present
// in both arms, so their prompt cost cancels exactly in the comparison.
//
// ISOLATION, stated exactly (the README repeats this):
//   - MANIFOLD_HOME is redirected per trial. The owner's ~/.manifold is never read or written.
//   - Hook + MCP registration are per-trial files under the throwaway workdir. `~/.claude.json`,
//     `~/.claude/settings.json` and `claude mcp add` are never touched.
//   - `--setting-sources project` keeps the owner's user-scope settings (and any hooks in them)
//     out of the measurement.
//   - NOT isolated: `claude -p` writes a session transcript under ~/.claude/projects/<slug>/.
//     That is unavoidable without CLAUDE_CONFIG_DIR (which would also relocate credentials), and
//     it is the harness's oracle, so it is disclosed rather than suppressed.
import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { writeRegistration, mcpToolNames, matchesAllowlist, PREFIX_ALLOWLIST } from "./registration.mjs";
import { findTranscript, parseTranscript, readStore } from "./transcript.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
const TASKS_DIR = join(REPO_ROOT, "bench", "tasks");
const VERIFY = join(TASKS_DIR, "verify.mjs");

/// A `raw.out` is copied into the run only when shaping actually changed the bytes, and only up to
/// this cap. Uncapped, one 8 MiB buffer per command would make a 60-trial run enormous for no
/// analytical gain. When the cap bites, the trial records `raw_out_storage_truncated: true` and the
/// report prints the affected commands — a bounded coverage loss that says so, rather than a silent
/// one. (An untruncated command needs no copy at all: shaped == raw by construction.)
const RAW_OUT_COPY_CAP_BYTES = 2 * 1024 * 1024;

function parseArgs(argv) {
  const out = {
    trials: 5, // roadmap: N=5 trials per task per condition. Parameterized so a smoke run can use 1.
    conditions: ["shaped", "raw"],
    tasks: null, // null = every task in the manifest
    timeoutSec: 900,
    keep: false,
    dryRun: false,
    model: null,
    outDir: null,
    // Pinning a specific CC binary is what lets the same sweep be re-run against a cached older
    // version (task 1.10 discovers those; see bench/verify-cc-versions/discover-versions.mjs).
    claude: "claude",
    mfd: join(REPO_ROOT, "target", "release", process.platform === "win32" ? "mfd.exe" : "mfd"),
    mfdMcp: join(REPO_ROOT, "target", "release", process.platform === "win32" ? "mfd-mcp.exe" : "mfd-mcp"),
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => argv[++i];
    if (a === "--trials") out.trials = Number(next());
    else if (a === "--tasks") out.tasks = next().split(",").map((s) => s.trim()).filter(Boolean);
    else if (a === "--conditions") out.conditions = next().split(",").map((s) => s.trim()).filter(Boolean);
    else if (a === "--timeout-sec") out.timeoutSec = Number(next());
    else if (a === "--out") out.outDir = next();
    else if (a === "--model") out.model = next();
    else if (a === "--mfd") out.mfd = next();
    else if (a === "--mfd-mcp") out.mfdMcp = next();
    else if (a === "--claude") out.claude = next();
    else if (a === "--keep") out.keep = true;
    else if (a === "--dry-run") out.dryRun = true;
    else if (a === "--help" || a === "-h") out.help = true;
    else throw new Error(`unknown argument: ${a}`);
  }
  return out;
}

const USAGE = `
usage: node run.mjs [options]

  --trials N          trials per task per condition (default 5, the roadmap's N)
  --tasks a,b         restrict to these task names (default: all in bench/tasks/manifest.json)
  --conditions c,d    subset of {shaped,raw} (default both)
  --timeout-sec N     per-\`claude -p\` timeout (default 900)
  --model NAME        pass --model through to claude (default: whatever CC is configured for)
  --out DIR           run directory (default bench/harness/results/run-<stamp>)
  --mfd PATH          mfd binary (default target/release/mfd[.exe])
  --mfd-mcp PATH      mfd-mcp binary
  --claude PATH       claude binary to drive (default: \`claude\` on PATH). Pin a cached older
                      version here to re-run the sweep cross-version (see bench/verify-cc-versions)
  --keep              keep task workdirs instead of deleting them
  --dry-run           print the plan and the projected cost; invoke nothing

A FULL SWEEP SPENDS REAL CLAUDE QUOTA: tasks x conditions x trials real \`claude -p\` runs.
Start with --dry-run, then a single --tasks X --conditions shaped --trials 1 smoke run.
`.trim();

function loadTasks(filter) {
  const manifest = JSON.parse(readFileSync(join(TASKS_DIR, "manifest.json"), "utf8"));
  if (!filter) return manifest.tasks;
  const byName = new Map(manifest.tasks.map((t) => [t.name, t]));
  return filter.map((n) => {
    const t = byName.get(n);
    if (!t) throw new Error(`unknown task "${n}". Known: ${[...byName.keys()].join(", ")}`);
    return t;
  });
}

/// Preconditions that would otherwise turn into a mysterious mid-sweep failure. Each returns a
/// reason string when unmet; the caller records the skip in the results file so a shortened sweep
/// is visible in the output rather than inferred from a missing row.
function taskPrecondition(task) {
  if (task["verify-command"].startsWith("docker ")) {
    const probe = spawnSync("docker", ["info"], { stdio: "ignore" });
    if (probe.status !== 0) return "docker daemon not reachable (`docker info` non-zero)";
  }
  return null;
}

function runTrial({ task, condition, index, opts, runDir }) {
  const trialId = `${task.name}__${condition}__t${index}`;
  const trialDir = join(runDir, "trials", trialId);
  mkdirSync(trialDir, { recursive: true });
  const manifoldHome = join(runDir, "homes", trialId);
  mkdirSync(manifoldHome, { recursive: true });

  // 1. fresh workdir from the pinned bundle
  const workdir = execFileSync("node", [VERIFY, task.name, "setup"], { encoding: "utf8" }).trim();

  const record = {
    trial_id: trialId,
    task: task.name,
    task_class: task.class,
    requires_mcp_recovery: task["requires-mcp-recovery"] ?? null,
    condition,
    index,
    cc_version: null, // filled by the caller once, then copied in
    session_id: randomUUID(),
    started: new Date().toISOString(),
  };

  try {
    // 2. production registration, asserted before it is written
    const { settingsPath, mcpPath, settings } = writeRegistration(workdir, {
      mfdPath: opts.mfd,
      mfdMcpPath: opts.mfdMcp,
      manifoldHome,
    });
    // The emitted settings travel with the results. A future reader asking "what was this actually
    // measured under?" gets the file, not a claim about it.
    copyFileSync(settingsPath, join(trialDir, "settings.json"));
    copyFileSync(mcpPath, join(trialDir, "manifold-mcp.json"));
    record.registration_prefixes = settings.hooks.PostToolUse[0].hooks.map((h) => h.if);

    // 3. one non-interactive turn
    const args = [
      "-p",
      task.prompt,
      "--permission-mode",
      "acceptEdits",
      "--session-id",
      record.session_id,
      "--output-format",
      "json",
      // Only the scratch project's own .claude/settings.json is loaded: the owner's user-scope
      // hooks must not run inside a measurement.
      "--setting-sources",
      "project",
      "--mcp-config",
      mcpPath,
      "--strict-mcp-config",
      "--allowedTools",
      ["Bash", "Read", "Edit", "Write", "Glob", "Grep", ...mcpToolNames()].join(","),
    ];
    if (opts.model) args.push("--model", opts.model);

    const env = { ...process.env, MANIFOLD_HOME: manifoldHome, MFD_HOOK_LOG: join(trialDir, "hook.log") };
    // The kill-switch IS the control condition. Nothing else differs between the arms.
    if (condition === "raw") env.MANIFOLD_DISABLE = "1";

    const t0 = Date.now();
    // NO `shell: true`, deliberately. On Windows, Node with `shell` set joins argv into one cmd.exe
    // string WITHOUT quoting, which silently shreds a multi-word prompt into separate arguments —
    // `-p` would receive only the first word and the run would measure a different task than the
    // one recorded. libuv's own path search already appends PATHEXT, so `claude` resolves to
    // claude.exe without a shell (verified on this machine). A `.cmd`-only install would need
    // --claude pointing at a real executable.
    const proc = spawnSync(opts.claude, args, {
      cwd: workdir,
      env,
      encoding: "utf8",
      timeout: opts.timeoutSec * 1000,
      maxBuffer: 256 * 1024 * 1024,
    });
    record.claude_ms = Date.now() - t0;
    record.claude_status = proc.status;
    record.claude_timed_out = proc.error?.code === "ETIMEDOUT" || proc.signal != null;
    writeFileSync(join(trialDir, "claude-stdout.json"), proc.stdout ?? "", "utf8");
    writeFileSync(join(trialDir, "claude-stderr.txt"), proc.stderr ?? "", "utf8");
    try {
      const parsed = JSON.parse(proc.stdout);
      // CC's own totals: recorded because they are free, marked high-variance because they cover
      // the whole conversation and not the tool_results shaping actually controls.
      record.cc_reported = {
        is_error: parsed.is_error ?? null,
        num_turns: parsed.num_turns ?? null,
        total_cost_usd: parsed.total_cost_usd ?? null,
        usage: parsed.usage ?? null,
        duration_ms: parsed.duration_ms ?? null,
      };
    } catch {
      record.cc_reported = null; // non-JSON stdout (timeout, crash); the raw text is on disk
    }

    // 4. THE ORACLE — verification exit code, nothing else
    const v0 = Date.now();
    const verify = spawnSync("node", [VERIFY, task.name, "verify", workdir], {
      encoding: "utf8",
      timeout: opts.timeoutSec * 1000,
      maxBuffer: 64 * 1024 * 1024,
    });
    record.verify_ms = Date.now() - v0;
    record.verify_exit = verify.status;
    record.passed = verify.status === 0;
    writeFileSync(join(trialDir, "verify.txt"), `${verify.stdout ?? ""}\n${verify.stderr ?? ""}`, "utf8");

    // 5. collect the evidence
    const transcriptPath = findTranscript(record.session_id);
    record.transcript_found = !!transcriptPath;
    if (transcriptPath) {
      const localTranscript = join(trialDir, "transcript.jsonl");
      copyFileSync(transcriptPath, localTranscript);
      const parsed = parseTranscript(localTranscript);
      record.transcript_malformed_lines = parsed.malformedLines;
      record.bash_calls = parsed.bash.length;
      record.recovery_calls = parsed.recovery.length;
    }

    const store = readStore(manifoldHome);
    record.store_envelopes = store.envelopes.length;
    record.store_uncommitted = store.uncommitted;
    // Copy raw.out only where shaping changed something — see RAW_OUT_COPY_CAP_BYTES.
    const rawDir = join(trialDir, "raw");
    let copied = 0;
    const capped = [];
    for (const env of store.envelopes) {
      if (!env.truncated) continue;
      const src = join(env.__dir, "raw.out");
      if (!existsSync(src)) continue;
      mkdirSync(rawDir, { recursive: true });
      const bytes = readFileSync(src);
      if (bytes.length > RAW_OUT_COPY_CAP_BYTES) {
        capped.push({ id: env.id, bytes: bytes.length, kept: RAW_OUT_COPY_CAP_BYTES });
        writeFileSync(join(rawDir, `${env.id}.out`), bytes.subarray(0, RAW_OUT_COPY_CAP_BYTES));
      } else {
        writeFileSync(join(rawDir, `${env.id}.out`), bytes);
      }
      copied++;
    }
    record.raw_out_copied = copied;
    record.raw_out_storage_capped = capped; // empty array = nothing was silently dropped
    writeFileSync(join(trialDir, "envelopes.json"), JSON.stringify(store.envelopes, null, 2), "utf8");
  } finally {
    if (!opts.keep) {
      spawnSync("node", [VERIFY, task.name, "cleanup", workdir], { stdio: "ignore" });
    } else {
      record.workdir_kept = workdir;
    }
    record.finished = new Date().toISOString();
    writeFileSync(join(trialDir, "trial.json"), JSON.stringify(record, null, 2), "utf8");
  }
  return record;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    console.log(USAGE);
    return 0;
  }

  const tasks = loadTasks(opts.tasks);
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  const runDir = opts.outDir ?? join(HERE, "results", `run-${stamp}`);

  // CC's version goes in every row. It is a property of the version under test and nothing more —
  // the whole reason task 1.10 exists.
  const ccVersion = spawnSync(opts.claude, ["--version"], { encoding: "utf8" }).stdout?.trim() ?? "unknown";

  const skipped = [];
  const planned = [];
  for (const task of tasks) {
    const reason = taskPrecondition(task);
    if (reason) {
      // Logged, not silently dropped. A sweep that quietly measured 5 of 6 tasks reads as a full
      // sweep in every downstream table.
      skipped.push({ task: task.name, reason });
      continue;
    }
    for (const condition of opts.conditions) {
      for (let i = 1; i <= opts.trials; i++) planned.push({ task, condition, index: i });
    }
  }

  console.log(`cc_version:   ${ccVersion}`);
  console.log(`run dir:      ${runDir}`);
  console.log(`tasks:        ${tasks.map((t) => t.name).join(", ")}`);
  console.log(`conditions:   ${opts.conditions.join(", ")}   trials: ${opts.trials}`);
  console.log(`INVOCATIONS:  ${planned.length} real \`claude -p\` runs (each spends owner quota)`);
  if (skipped.length) {
    console.log(`SKIPPED:      ${skipped.map((s) => `${s.task} (${s.reason})`).join("; ")}`);
  }

  // Pre-flight: warn BEFORE the quota is spent about tasks whose driving command the production
  // allowlist cannot match. Those tasks run both arms identically and measure nothing about
  // shaping — worth knowing at plan time, not after 60 invocations.
  //
  // The command checked is `agent-command` — what the PROMPT tells the agent to run — and NOT
  // `verify-command`. Those are deliberately different since the 2026-07-27 re-aim: the hook only
  // ever fires for what the agent runs inside the measured session, while the verification script
  // runs afterwards, outside it, purely as the oracle. Checking the wrong one flagged two tasks
  // that had already been fixed.
  const unmatched = [];
  for (const task of tasks) {
    // Fall back to verify-command for any task that predates the field, rather than silently
    // treating a missing declaration as "matches".
    const cmd = task["agent-command"] ?? task["verify-command"];
    if (!matchesAllowlist(cmd)) unmatched.push({ task: task.name, command: cmd, declared: task["agent-command"] ? "agent-command" : "verify-command (no agent-command declared)", requires_mcp_recovery: task["requires-mcp-recovery"] ?? false });
  }
  if (unmatched.length) {
    console.log("");
    console.log(`⚠︎ ALLOWLIST PRE-FLIGHT: ${unmatched.length} task(s) drive a command the production allowlist ${JSON.stringify(PREFIX_ALLOWLIST)} does NOT match.`);
    for (const u of unmatched) {
      console.log(`   - ${u.task}: \`${u.command}\`${u.requires_mcp_recovery ? "   <-- this task is marked requires-mcp-recovery, and the recovery path will be UNREACHABLE" : ""}`);
    }
    console.log(`   For these, the hook never fires: nothing is shaped, no buffer is stored, and the shaped arm is identical to the raw arm.`);
  }
  if (opts.dryRun) {
    console.log("\n--dry-run: nothing invoked. Planned trials:");
    for (const p of planned) console.log(`  ${p.task.name}__${p.condition}__t${p.index}`);
    return 0;
  }

  for (const bin of [opts.mfd, opts.mfdMcp]) {
    if (!existsSync(bin)) {
      console.error(`missing binary: ${bin}\nbuild first: cargo build --release -p mfd -p mfd-mcp`);
      return 2;
    }
  }

  mkdirSync(runDir, { recursive: true });
  const results = {
    cc_version: ccVersion,
    started: new Date().toISOString(),
    // What `shape::shape` actually was at measurement time. Task 1.6 (the pipeline orchestrator)
    // may not have landed; if it has not, the shaped arm is measuring the P0 content-blind
    // head/tail backstop, NOT the real pipeline, and no report may claim otherwise.
    shaping_stage_note:
      "Whether `mfd shape` is the 1.6 composed pipeline or the P0 head/tail backstop is a property " +
      "of the commit these binaries were built from — record it with the run (see README).",
    options: { trials: opts.trials, conditions: opts.conditions, timeout_sec: opts.timeoutSec, model: opts.model },
    binaries: { mfd: opts.mfd, mfd_mcp: opts.mfdMcp },
    allowlist: PREFIX_ALLOWLIST,
    preflight_unmatched: unmatched,
    skipped,
    trials: [],
  };
  const resultsPath = join(runDir, "trials.json");

  let n = 0;
  for (const p of planned) {
    n++;
    process.stdout.write(`[${n}/${planned.length}] ${p.task.name} ${p.condition} #${p.index} ... `);
    let record;
    try {
      record = runTrial({ ...p, opts, runDir });
    } catch (e) {
      // A crashed trial is data too: recorded as an error row rather than aborting a sweep that
      // has already spent quota on everything before it.
      record = { trial_id: `${p.task.name}__${p.condition}__t${p.index}`, task: p.task.name, condition: p.condition, index: p.index, error: String(e?.stack ?? e), passed: false };
    }
    record.cc_version = ccVersion;
    results.trials.push(record);
    // Written after every trial: an interrupted sweep keeps everything it already paid for.
    writeFileSync(resultsPath, JSON.stringify(results, null, 2), "utf8");
    console.log(record.error ? "ERROR" : `${record.passed ? "PASS" : "fail"} (claude ${record.claude_ms}ms, verify ${record.verify_ms}ms, recovery calls ${record.recovery_calls ?? "?"})`);
  }

  results.finished = new Date().toISOString();
  writeFileSync(resultsPath, JSON.stringify(results, null, 2), "utf8");
  console.log(`\nwrote ${resultsPath}\nnext: node report.mjs ${runDir}`);
  return 0;
}

process.exit(main());
