#!/usr/bin/env node
// Task 1.10 — the cross-version verification runner.
//
// Re-checks the platform behaviors Manifold depends on against >=2 locally cached Claude Code
// binaries. Manual trigger: on every CC bump, and monthly. Results are committed per version, with
// the CC version recorded in every row.
//
// It re-CHECKS; it does not re-discover. The evidence for every baseline lives in
// docs/l2-payload-contract.md and is not re-derived here.
//
// REGISTRATION: the hook and the MCP server are wired DIRECTLY, the way `mfd init` does — never by
// invoking task 1.8's installer (roadmap I5). The `production-registration` scenario goes further
// and registers the literal shape 1.9b asserts, so "what we ship still works" is itself a checked
// behavior.
//
// COST: one `claude -p` invocation per scenario per version. With the default scenario set and the
// default two-version policy set that is 18 real runs. `--dry-run` prints the count first.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { buildMcpConfig, assertMcpShape, mcpToolNames, toForwardSlashes } from "../harness/registration.mjs";
import { findTranscript, parseTranscript } from "../harness/transcript.mjs";
import { discoverVersions, defaultVersionSet } from "./discover-versions.mjs";
import { scenarios as buildScenarios, SUPPORT_FILES } from "./scenarios.mjs";
import { evaluateAll } from "./checks.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
const HOOK = toForwardSlashes(join(HERE, "capture-hook.mjs"));
const NODE = toForwardSlashes(process.execPath);

function parseArgs(argv) {
  const o = {
    versions: null,
    scenarios: null,
    includeOptional: false,
    dryRun: false,
    timeoutSec: 600,
    keep: false,
    outDir: join(HERE, "results"),
    mfd: join(REPO_ROOT, "target", "release", process.platform === "win32" ? "mfd.exe" : "mfd"),
    mfdMcp: join(REPO_ROOT, "target", "release", process.platform === "win32" ? "mfd-mcp.exe" : "mfd-mcp"),
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => argv[++i];
    if (a === "--versions") o.versions = next().split(",").map((s) => s.trim()).filter(Boolean);
    else if (a === "--all-cached") o.versions = "ALL";
    else if (a === "--scenarios") o.scenarios = next().split(",").map((s) => s.trim()).filter(Boolean);
    else if (a === "--include-optional") o.includeOptional = true;
    else if (a === "--timeout-sec") o.timeoutSec = Number(next());
    else if (a === "--out") o.outDir = next();
    else if (a === "--mfd") o.mfd = next();
    else if (a === "--mfd-mcp") o.mfdMcp = next();
    else if (a === "--keep") o.keep = true;
    else if (a === "--dry-run") o.dryRun = true;
    // Re-evaluate a saved capture bundle with the CURRENT checkers, without invoking anything. A
    // recurring job accumulates checker fixes between runs, and re-deciding old evidence must not
    // cost a fresh set of model invocations.
    else if (a === "--rerender") o.rerender = next();
    else if (a === "--help" || a === "-h") o.help = true;
    else throw new Error(`unknown argument: ${a}`);
  }
  return o;
}

const USAGE = `
usage: node run.mjs [options]

  --versions a,b       verify these versions (default: installed + 1 prior, roadmap policy F1)
  --all-cached         verify every locally cached version (multiplies the cost)
  --scenarios a,b      restrict to these scenario ids
  --include-optional   also run scenarios marked optional (currently: the L1-revival
                       permission-rematch probe, which deliberately exercises a bypass shape)
  --timeout-sec N      per-\`claude -p\` timeout (default 600)
  --keep               keep the scratch CC projects for inspection
  --dry-run            print the plan and invocation count; invoke nothing

Each scenario is ONE real \`claude -p\` run per version and spends owner quota.
node discover-versions.mjs   lists what is cached (free).
node selftest.mjs            replays real captures through the checkers (free).
`.trim();

/// The one check that needs no model: has CC started pruning its persisted tool-result files?
/// Read-only scan of the owner's CC project directories.
function retentionScan() {
  const root = join(homedir(), ".claude", "projects");
  if (!existsSync(root)) return { file_count: 0, dir_count: 0, oldest_age_days: null, root, note: "no CC projects directory" };
  let files = 0;
  let dirs = 0;
  let oldest = null;
  for (const proj of readdirSync(root, { withFileTypes: true })) {
    if (!proj.isDirectory()) continue;
    const projDir = join(root, proj.name);
    for (const sess of readdirSync(projDir, { withFileTypes: true })) {
      if (!sess.isDirectory()) continue;
      const tr = join(projDir, sess.name, "tool-results");
      if (!existsSync(tr)) continue;
      dirs++;
      for (const f of readdirSync(tr)) {
        const st = statSync(join(tr, f));
        files++;
        if (oldest === null || st.mtimeMs < oldest) oldest = st.mtimeMs;
      }
    }
  }
  return {
    root,
    dir_count: dirs,
    file_count: files,
    oldest_age_days: oldest === null ? null : Math.round((Date.now() - oldest) / 86400000),
  };
}

/// Structural invariants every non-probe scenario's settings must satisfy. Scenarios that
/// deliberately emit a bad shape opt out via `intentionallyMalformed` — otherwise this would reject
/// the very probes whose job is to test the bad shapes.
function assertScenarioSettings(scenario, settings) {
  if (scenario.intentionallyMalformed) return;
  const groups = Object.values(settings.hooks ?? {}).flat();
  for (const g of groups) {
    if ("if" in g) throw new Error(`${scenario.id}: group-level \`if\` would be silently ignored`);
    for (const e of g.hooks ?? []) {
      if (Array.isArray(e.if)) throw new Error(`${scenario.id}: array-valued \`if\` invalidates the whole settings file`);
      if (typeof e.if === "string" && e.if.includes("|")) throw new Error(`${scenario.id}: pipe-joined \`if\` matches nothing`);
      // The backslash opt-out is per-scenario and narrow, not the blanket `intentionallyMalformed`
      // flag: `small-misc` deliberately registers ONE backslash entry as its probe, and blanketing
      // it would also stop the other invariants from being checked in that file. (This validator
      // caught that scenario on its first run and refused to spend an invocation on it — working
      // as intended; the fix was to narrow the exemption, not to loosen the rule.)
      if (!scenario.allowsBackslashPath && typeof e.command === "string" && e.command.includes("\\")) {
        throw new Error(`${scenario.id}: backslash in a hook command — bash eats it and the hook never fires`);
      }
    }
  }
}

function runScenario({ version, scenario, opts }) {
  const projectDir = join(tmpdir(), `mfdv-${version.version}-${scenario.id}-${randomUUID().slice(0, 8)}`);
  const outDir = join(projectDir, "captures");
  mkdirSync(join(projectDir, ".claude"), { recursive: true });
  mkdirSync(outDir, { recursive: true });

  const capture = {
    scenario: scenario.id,
    purpose: scenario.purpose,
    cc_version: version.version,
    cc_binary: version.path,
    started: new Date().toISOString(),
    session_id: randomUUID(),
    // Recorded unconditionally (not only under --keep): the persistent-shell check needs to compare
    // a `pwd` result against the project directory, and the scratch project lives under the OS temp
    // dir, which makes a bare "does it look like /tmp" test ambiguous.
    project_dir: toForwardSlashes(projectDir),
  };

  try {
    for (const [name, body] of Object.entries(SUPPORT_FILES)) writeFileSync(join(projectDir, name), body, "utf8");

    const ctx = { nodePath: NODE, hookPath: HOOK, out: toForwardSlashes(outDir), mfdPath: toForwardSlashes(opts.mfd) };
    const scenarioWithCtx = buildScenarios(ctx).find((s) => s.id === scenario.id);
    const settings = scenarioWithCtx.settings();
    assertScenarioSettings(scenario, settings);
    // BOM-less UTF-8: a settings file nobody can be sure CC parses is not a probe, it is a confound.
    writeFileSync(join(projectDir, ".claude", "settings.json"), JSON.stringify(settings, null, 2), "utf8");
    capture.settings = settings;

    const args = [
      "-p",
      scenario.prompt,
      "--permission-mode",
      "acceptEdits",
      "--session-id",
      capture.session_id,
      "--output-format",
      "json",
      "--setting-sources",
      "project",
      "--allowedTools",
      ["Bash", "Read", ...mcpToolNames()].join(","),
    ];
    let manifoldHome = null;
    if (scenario.needsMcp) {
      manifoldHome = join(projectDir, "manifold-home");
      mkdirSync(manifoldHome, { recursive: true });
      const mcpPath = join(projectDir, "manifold-mcp.json");
      writeFileSync(
        mcpPath,
        JSON.stringify(assertMcpShape(buildMcpConfig({ mfdMcpPath: opts.mfdMcp, manifoldHome })), null, 2),
        "utf8"
      );
      args.push("--mcp-config", mcpPath, "--strict-mcp-config");
    }

    const t0 = Date.now();
    // No `shell: true` — see bench/harness/run.mjs for why (it shreds the multi-word prompt).
    const proc = spawnSync(version.path, args, {
      cwd: projectDir,
      encoding: "utf8",
      timeout: opts.timeoutSec * 1000,
      maxBuffer: 256 * 1024 * 1024,
    });
    capture.wall_ms = Date.now() - t0;
    capture.claude_status = proc.status;
    capture.claude_stdout = (proc.stdout ?? "").slice(0, 20000);
    capture.claude_stderr = (proc.stderr ?? "").slice(0, 20000);

    // --- collect the hook's own record -----------------------------------------------------------
    capture.payloads = [];
    capture.fires = [];
    if (existsSync(outDir)) {
      for (const f of readdirSync(outDir).sort()) {
        if (!f.startsWith("payload-") || !f.endsWith(".json")) continue;
        try {
          capture.payloads.push(JSON.parse(readFileSync(join(outDir, f), "utf8")));
        } catch (e) {
          capture.payloads.push({ __unparseable: f, __error: e.message });
        }
      }
      const log = join(outDir, "fires.log");
      if (existsSync(log)) {
        for (const line of readFileSync(log, "utf8").split("\n")) {
          if (!line.trim()) continue;
          const [tag, event, ...rest] = line.split("\t");
          capture.fires.push({ tag, event, command: rest.join("\t") });
        }
      }
    }

    // --- collect the transcript, the admissible record of what the MODEL saw ----------------------
    const tp = findTranscript(capture.session_id);
    capture.transcript_found = !!tp;
    if (tp) {
      const parsed = parseTranscript(tp);
      capture.transcript = {
        bash: parsed.bash.map((b) => ({ tool_use_id: b.tool_use_id, command: b.command, result_bytes: b.result_bytes, result_is_error: b.result_is_error, result_text: (b.result_text ?? "").slice(0, 8000) })),
        recovery: parsed.recovery.map((r) => ({ tool_name: r.tool_name, result_is_error: r.result_is_error, result_bytes: r.result_bytes })),
        otherTools: parsed.otherTools.map((t) => ({ tool_name: t.tool_name, result_bytes: t.result_bytes })),
        malformedLines: parsed.malformedLines,
      };
      capture.transcript_path_copied = join(outDir, "transcript.jsonl");
      copyFileSync(tp, capture.transcript_path_copied);
    }
  } catch (e) {
    capture.error = String(e?.stack ?? e);
  } finally {
    capture.finished = new Date().toISOString();
    if (opts.keep) capture.project_dir_kept = projectDir;
    else {
      // The transcript copy lives inside the project dir, so pull what matters out before deleting.
      try {
        rmSync(projectDir, { recursive: true, force: true });
      } catch {
        /* best effort; a locked file must not fail the run */
      }
      delete capture.transcript_path_copied;
    }
  }
  return capture;
}

function renderMarkdown({ version, results, statics, ranScenarios, captures, runStarted, full }) {
  const L = [];
  const counts = results.reduce((a, r) => ((a[r.verdict] = (a[r.verdict] ?? 0) + 1), a), {});
  L.push(`# Task 1.10 — CC platform contract re-verification`);
  L.push("");
  L.push(`- **cc_version: ${version.version}** (\`${version.version_string ?? version.version}\`)`);
  L.push(`- **coverage: ${full ? "FULL (every non-optional scenario)" : "PARTIAL — most checks below are SKIPPED, and a SKIPPED check verified nothing"}**`);
  L.push(`- binary: \`${version.path}\``);
  L.push(`- run: ${runStarted}`);
  L.push(`- scenarios run: ${[...ranScenarios].join(", ") || "none"}`);
  L.push(`- verdicts: ${Object.entries(counts).map(([k, v]) => `${k} ${v}`).join(", ")}`);
  L.push("");
  L.push(`A verdict of **FAIL means "differs from the CC 2.1.220 baseline"** — a behavior CHANGE, which may be an improvement. **INCONCLUSIVE is a real outcome**, not a soft pass: several checks conclude from a negative, which is indistinguishable from a broken harness without a positive control.`);
  L.push("");
  L.push(`| check | verdict | observed | baseline (2.1.220) | watch-list item | cc version |`);
  L.push(`|---|---|---|---|---|---|`);
  for (const r of results) {
    const obs = r.observed === null || r.observed === undefined ? "—" : typeof r.observed === "object" ? JSON.stringify(r.observed) : String(r.observed);
    L.push(`| ${r.id} | ${r.verdict === "FAIL" ? "**FAIL**" : r.verdict} | ${obs.replace(/\|/g, "\\|").slice(0, 120)} | ${String(r.baseline).replace(/\|/g, "\\|")} | ${String(r.watch).replace(/\|/g, "\\|")} | ${version.version} |`);
  }
  L.push("");
  const notable = results.filter((r) => r.verdict !== "PASS" && r.detail);
  if (notable.length) {
    L.push(`## What each non-PASS means`);
    L.push("");
    for (const r of notable) L.push(`- **${r.id}** (${r.verdict}) — ${r.detail}`);
    L.push("");
  }
  L.push(`## Static scan (no model invocation)`);
  L.push("");
  L.push(`persisted tool-result files: ${statics.retention.file_count} across ${statics.retention.dir_count} session directories; oldest ${statics.retention.oldest_age_days ?? "—"} days.`);
  L.push("");
  L.push(`## Per-scenario wall clock`);
  L.push("");
  L.push(`| scenario | status | ms | payloads | transcript | cc version |`);
  L.push(`|---|---|---|---|---|---|`);
  for (const c of Object.values(captures)) {
    L.push(`| ${c.scenario} | ${c.error ? "ERROR" : `exit ${c.claude_status}`} | ${c.wall_ms ?? "—"} | ${(c.payloads ?? []).length} | ${c.transcript_found ? "yes" : "no"} | ${version.version} |`);
  }
  L.push("");
  return L.join("\n");
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    console.log(USAGE);
    return 0;
  }

  if (opts.rerender) {
    const prior = JSON.parse(readFileSync(opts.rerender, "utf8"));
    const ranScenarios = new Set(prior.scenarios_run ?? Object.keys(prior.captures ?? {}));
    const allIds = buildScenarios({ nodePath: NODE, hookPath: HOOK, out: "PLACEHOLDER", mfdPath: opts.mfd });
    const full = allIds.filter((s) => !s.optional).every((s) => ranScenarios.has(s.id));
    const results = evaluateAll(prior.captures ?? {}, { statics: prior.statics ?? {}, ranScenarios });
    const version = { version: prior.cc_version, path: prior.cc_binary };
    const stem = full ? version.version : `${version.version}.partial`;
    mkdirSync(opts.outDir, { recursive: true });
    writeFileSync(join(opts.outDir, `${stem}.json`), JSON.stringify({ ...prior, coverage: full ? "full" : "partial", rerendered_at: new Date().toISOString(), results }, null, 2), "utf8");
    writeFileSync(join(opts.outDir, `${stem}.md`), renderMarkdown({ version, results, statics: prior.statics ?? {}, ranScenarios, captures: prior.captures ?? {}, runStarted: prior.run_started, full }) + "\n", "utf8");
    console.log(`re-evaluated ${opts.rerender} with the current checkers -> ${join(opts.outDir, `${stem}.md`)}`);
    for (const r of results) if (r.verdict !== "PASS" && r.verdict !== "SKIPPED") console.log(`  ${r.verdict.padEnd(13)} ${r.id}`);
    return results.some((r) => r.verdict === "FAIL") ? 1 : 0;
  }

  const { versions: cached, unusable } = discoverVersions();
  let targets;
  if (opts.versions === "ALL") targets = cached;
  else if (opts.versions) {
    targets = opts.versions.map((v) => {
      const hit = cached.find((c) => c.version === v);
      if (!hit) throw new Error(`version ${v} is not cached locally. Cached: ${cached.map((c) => c.version).join(", ")}`);
      return hit;
    });
  } else targets = defaultVersionSet(cached);

  const all = buildScenarios({ nodePath: NODE, hookPath: HOOK, out: "PLACEHOLDER", mfdPath: opts.mfd });
  let plan = all.filter((s) => opts.includeOptional || !s.optional);
  const excludedOptional = all.filter((s) => s.optional && !opts.includeOptional).map((s) => s.id);
  if (opts.scenarios) plan = plan.filter((s) => opts.scenarios.includes(s.id));

  console.log(`cached versions:  ${cached.map((c) => c.version).join(", ") || "none"}`);
  console.log(`verifying:        ${targets.map((t) => t.version).join(", ")}`);
  console.log(`scenarios:        ${plan.map((s) => s.id).join(", ")}`);
  if (excludedOptional.length) console.log(`EXCLUDED (opt-in): ${excludedOptional.join(", ")} — pass --include-optional to run`);
  if (unusable.length) console.log(`unusable binaries: ${unusable.map((u) => u.path).join(", ")}`);
  console.log(`INVOCATIONS:      ${targets.length * plan.length} real \`claude -p\` runs (each spends owner quota)`);

  // Stated, never faked. The acceptance criterion is >=2 pinned versions — and it matters whether
  // a single-version run is a machine limitation or an operator's deliberate narrowing, because
  // only the first one is an unmet criterion.
  if (cached.length < 2) {
    console.log(`\n⚠︎ ACCEPTANCE UNMET: only ${cached.length} CC version is cached on this machine. The >=2-version criterion needs a second cached binary; do not fake one.`);
  } else if (targets.length < 2) {
    console.log(`\nnote: this run verifies ${targets.length} version by request; ${cached.length} are cached, so the >=2-version criterion is satisfiable — run without --versions/--scenarios for the policy set.`);
  }
  // Validate EVERY planned scenario's settings shape now, for free. Without this the first
  // structural mistake surfaces mid-run, after quota has already been spent on the scenarios ahead
  // of it — which is exactly how the `small-misc` backslash exemption was found, one invocation
  // into a run.
  const ctx = { nodePath: NODE, hookPath: HOOK, out: toForwardSlashes(join(tmpdir(), "mfdv-dry")), mfdPath: toForwardSlashes(opts.mfd) };
  const built = buildScenarios(ctx);
  const shapeErrors = [];
  for (const s of plan) {
    try {
      assertScenarioSettings(s, built.find((b) => b.id === s.id).settings());
    } catch (e) {
      shapeErrors.push(e.message);
    }
  }
  if (shapeErrors.length) {
    console.error(`\nSETTINGS SHAPE ERRORS — nothing was invoked:`);
    for (const m of shapeErrors) console.error(`  ${m}`);
    return 2;
  }
  console.log(`settings shape:   ${plan.length}/${plan.length} scenarios validated`);

  if (opts.dryRun) {
    console.log("\n--dry-run: nothing invoked.");
    return 0;
  }

  if (plan.some((s) => s.needsMcp) && !existsSync(opts.mfdMcp)) {
    console.error(`missing binary: ${opts.mfdMcp}\nbuild first: cargo build --release -p mfd-mcp`);
    return 2;
  }

  mkdirSync(opts.outDir, { recursive: true });
  const statics = { retention: retentionScan() };
  const runStarted = new Date().toISOString();
  let anyFail = false;

  for (const version of targets) {
    const captures = {};
    const ranScenarios = new Set();
    for (const scenario of plan) {
      process.stdout.write(`[${version.version}] ${scenario.id} ... `);
      const cap = runScenario({ version, scenario, opts });
      captures[scenario.id] = cap;
      ranScenarios.add(scenario.id);
      console.log(cap.error ? `ERROR (${cap.error.split("\n")[0]})` : `${(cap.payloads ?? []).length} payload(s), ${cap.wall_ms} ms`);
    }

    const results = evaluateAll(captures, { statics, ranScenarios });
    anyFail ||= results.some((r) => r.verdict === "FAIL");

    // A partial run gets a different filename. `results/2.1.220.md` reads as "this version was
    // verified"; a file that name-claims full coverage while holding one scenario's worth of
    // evidence is the kind of thing that gets cited six months later as a clean bill of health.
    const full = plan.filter((s) => !s.optional).length === all.filter((s) => !s.optional).length;
    const stem = full ? version.version : `${version.version}.partial`;
    const jsonPath = join(opts.outDir, `${stem}.json`);
    const mdPath = join(opts.outDir, `${stem}.md`);
    writeFileSync(
      jsonPath,
      JSON.stringify({ cc_version: version.version, cc_binary: version.path, coverage: full ? "full" : "partial", run_started: runStarted, scenarios_run: [...ranScenarios], excluded_optional: excludedOptional, statics, results, captures }, null, 2),
      "utf8"
    );
    writeFileSync(mdPath, renderMarkdown({ version, results, statics, ranScenarios, captures, runStarted, full }) + "\n", "utf8");
    console.log(`  wrote ${jsonPath} and ${mdPath}`);
    for (const r of results) if (r.verdict !== "PASS") console.log(`    ${r.verdict.padEnd(13)} ${r.id}`);
  }

  // Non-zero on any behavior CHANGE, so a scheduled run is noticeable without being read.
  return anyFail ? 1 : 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exit(main());
}
