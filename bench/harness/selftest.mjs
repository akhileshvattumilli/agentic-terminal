#!/usr/bin/env node
// Task 1.9b — self-test. Invokes NO model and spends no quota.
//
// The question a harness self-test has to answer is not "does it run" but "does it notice". So
// every case below seeds a KNOWN-BAD condition and requires the harness to report it, rather than
// asserting that a good input produces a good output (which a mock would also satisfy):
//
//   A. each of the registration shapes that fails SILENTLY on CC 2.1.220 must be REJECTED
//   B. the class mapping must reproduce the frozen corpus's own command -> class pairs
//   C. a shaped arm that regresses task success must FAIL the gate
//   D. a shaped run whose recovery traffic outweighs its saving must be reported as a NET LOSS
//   E. the report must not emit the forbidden blended cross-class aggregate
//   F. the ORACLE must discriminate: an unfixed task must verify non-zero and the same task with
//      the real fix applied must verify zero. Without F, every "PASS" in a sweep could be vacuous.
//
// F clones a real bundle and runs a real `cargo build`, so this script needs cargo on PATH and
// takes a few seconds. Skip it with --skip-oracle when only the pure logic is under test.
import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  assertMcpShape,
  assertProductionShape,
  buildHookSettings,
  buildMcpConfig,
  matchesAllowlist,
  PREFIX_ALLOWLIST,
} from "./registration.mjs";
import { classOf, corpusPairs } from "./classify.mjs";
import { computeGate, computeNet, renderReport } from "./report.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const VERIFY = join(HERE, "..", "tasks", "verify.mjs");

let failures = 0;
let checks = 0;

function check(name, fn) {
  checks++;
  try {
    fn();
    console.log(`  ok    ${name}`);
  } catch (e) {
    failures++;
    console.error(`  FAIL  ${name}: ${e.message}`);
  }
}

function expectRejected(name, mutate, expectSubstring) {
  check(name, () => {
    const settings = mutate(buildHookSettings({ mfdPath: "C:/bin/mfd.exe" }));
    let threw = null;
    try {
      assertProductionShape(settings);
    } catch (e) {
      threw = e;
    }
    if (!threw) throw new Error("accepted a registration shape that fails silently on CC 2.1.220");
    if (expectSubstring && !threw.message.includes(expectSubstring)) {
      throw new Error(`rejected, but for the wrong reason: ${threw.message}`);
    }
  });
}

const deep = (o) => JSON.parse(JSON.stringify(o));

// --- A. registration shapes ---------------------------------------------------------------------

console.log("=== A. registration: the silent-failure shapes must be rejected ===");

check("the production shape is accepted", () => {
  const s = assertProductionShape(buildHookSettings({ mfdPath: "C:/bin/mfd.exe" }));
  const entries = s.hooks.PostToolUse[0].hooks;
  if (entries.length !== PREFIX_ALLOWLIST.length) throw new Error(`expected ${PREFIX_ALLOWLIST.length} single-rule entries, got ${entries.length}`);
  if (entries.some((e) => typeof e.if !== "string")) throw new Error("an entry lost its single-rule `if`");
  if ("if" in s.hooks.PostToolUseFailure[0].hooks[0]) throw new Error("the failure hook must register without a predicate");
});

expectRejected(
  "group-level `if` (silently IGNORED -> would benchmark an unfiltered hook)",
  (s) => {
    const c = deep(s);
    c.hooks.PostToolUse[0].if = "Bash(cargo *)";
    return c;
  },
  "SILENTLY IGNORES"
);

expectRejected(
  "array-valued `if` (invalidates the ENTIRE settings file)",
  (s) => {
    const c = deep(s);
    c.hooks.PostToolUse[0].hooks = [{ type: "command", if: ["Bash(cargo *)", "Bash(git *)"], command: "C:/bin/mfd.exe hook post", timeout: 10 }];
    return c;
  },
  "INVALIDATES THE ENTIRE SETTINGS FILE"
);

expectRejected(
  "pipe-joined `if` (parses, matches nothing)",
  (s) => {
    const c = deep(s);
    c.hooks.PostToolUse[0].hooks = [{ type: "command", if: "Bash(cargo *) | Bash(git *)", command: "C:/bin/mfd.exe hook post", timeout: 10 }];
    return c;
  },
  "matches nothing"
);

expectRejected(
  "backslash hook path (bash eats it; the hook never fires)",
  (s) => {
    const c = deep(s);
    c.hooks.PostToolUse[0].hooks[0].command = 'C:\\bin\\mfd.exe hook post';
    return c;
  },
  "backslash"
);

expectRejected(
  "PostToolUseFailure missing (failures become invisible — probe P5's original mistake)",
  (s) => {
    const c = deep(s);
    delete c.hooks.PostToolUseFailure;
    return c;
  },
  "PostToolUseFailure"
);

expectRejected(
  "`if` on the failure hook (silently drops failure telemetry)",
  (s) => {
    const c = deep(s);
    c.hooks.PostToolUseFailure[0].hooks[0].if = "Bash(cargo *)";
    return c;
  },
  "WITHOUT an `if`"
);

expectRejected(
  "an unpredicated PostToolUse entry alongside the allowlist",
  (s) => {
    const c = deep(s);
    delete c.hooks.PostToolUse[0].hooks[1].if;
    return c;
  },
  "needs its own `if`"
);

expectRejected(
  "a prefix silently dropped from the allowlist",
  (s) => {
    const c = deep(s);
    c.hooks.PostToolUse[0].hooks.pop();
    return c;
  },
  "one rule each"
);

check("MCP config without MANIFOLD_HOME is rejected (would read the owner's real store)", () => {
  const cfg = buildMcpConfig({ mfdMcpPath: "C:/bin/mfd-mcp.exe", manifoldHome: "C:/tmp/home" });
  delete cfg.mcpServers.manifold.env.MANIFOLD_HOME;
  let threw = false;
  try {
    assertMcpShape(cfg);
  } catch {
    threw = true;
  }
  if (!threw) throw new Error("accepted an MCP config that would point the recovery server at ~/.manifold");
});

// --- B. class mapping vs the frozen corpus --------------------------------------------------------

console.log("\n=== B. class mapping reproduces the frozen corpus's own command -> class pairs ===");
for (const pair of corpusPairs()) {
  check(`${pair.command} -> ${pair.class}`, () => {
    const got = classOf(pair.command);
    if (got !== pair.class) throw new Error(`got ${got}`);
  });
}
check("a compound command classifies on its recognized constituent, not on `cd`", () => {
  if (classOf("cd /tmp/x && cargo test --verbose") !== "test-runner-failure") throw new Error(`got ${classOf("cd /tmp/x && cargo test --verbose")}`);
});
check("an env-prefixed command classifies on the program, not the assignment", () => {
  if (classOf("GIT_PAGER=cat git log --stat") !== "vcs-log") throw new Error(`got ${classOf("GIT_PAGER=cat git log --stat")}`);
});

// --- B2. every task's agent-facing command must be reachable by the shipped hook ------------------

// This guards the 2026-07-27 re-aim. Both MCP-recovery tasks previously drove `node run-checks.mjs`,
// which the shipped allowlist cannot match, so the hook never fired and the recovery path they exist
// to exercise was unreachable. Nothing about that failure was visible in a result file — the tasks
// simply measured nothing. A future edit that reverts a prompt to a wrapper script fails here.
console.log("\n=== B2. every task's agent-command is reachable by the production allowlist ===");
{
  const manifest = JSON.parse(readFileSync(join(HERE, "..", "tasks", "manifest.json"), "utf8"));
  for (const t of manifest.tasks) {
    check(`${t.name}: \`${t["agent-command"]}\` matches the allowlist`, () => {
      if (!t["agent-command"]) throw new Error("no agent-command declared — the pre-flight would fall back to verify-command and could pass for the wrong reason");
      const rule = matchesAllowlist(t["agent-command"]);
      if (!rule) throw new Error(`no rule in ${JSON.stringify(PREFIX_ALLOWLIST)} matches it, so the hook never fires and this task shapes nothing`);
    });
  }
  check("the prompt actually tells the agent to run the declared agent-command", () => {
    // Cheap coherence check: a declared command that appears nowhere in the prompt is a claim the
    // agent was never asked to honor, and the pre-flight would then be validating fiction.
    const drift = manifest.tasks.filter((t) => {
      const head = (t["agent-command"] ?? "").split(/\s+/).slice(0, 2).join(" ");
      return head && !t.prompt.includes(head);
    });
    if (drift.length) throw new Error(`prompt does not mention the declared command for: ${drift.map((d) => d.name).join(", ")}`);
  });
  check("the allowlist matcher still REJECTS a wrapper script (the detector is not vacuous)", () => {
    if (matchesAllowlist("node run-checks.mjs")) throw new Error("matchesAllowlist accepted a wrapper script — every check above would pass for the wrong reason");
    if (matchesAllowlist("./ci.sh")) throw new Error("matchesAllowlist accepted ./ci.sh");
    if (matchesAllowlist("make test")) throw new Error("matchesAllowlist accepted make");
  });
  check("both MCP-recovery tasks are still marked as such", () => {
    const n = manifest.tasks.filter((t) => t["requires-mcp-recovery"]).length;
    if (n < 2) throw new Error(`only ${n} task(s) marked requires-mcp-recovery; the roadmap requires >=2`);
  });
}

// --- C. the gate must catch a regression ----------------------------------------------------------

console.log("\n=== C. gate detects a seeded task-success regression ===");

const synth = (task, condition, passes) => passes.map((p, i) => ({ task, condition, index: i + 1, passed: p, trial_id: `${task}__${condition}__t${i + 1}` }));

check("shaped 3/5 vs raw 4/5 -> gate FAIL", () => {
  const g = computeGate([...synth("t", "shaped", [1, 1, 1, 0, 0].map(Boolean)), ...synth("t", "raw", [1, 1, 1, 1, 0].map(Boolean))]);
  if (g.verdict !== "FAIL") throw new Error(`gate said ${g.verdict} for a real regression`);
  if (!g.task_regressions.includes("t")) throw new Error("per-task regression not listed");
});

check("shaped 4/5 vs raw 4/5 -> gate PASS (equal is not a regression)", () => {
  const g = computeGate([...synth("t", "shaped", [1, 1, 1, 1, 0].map(Boolean)), ...synth("t", "raw", [1, 1, 1, 1, 0].map(Boolean))]);
  if (g.verdict !== "PASS") throw new Error(`gate said ${g.verdict}`);
});

check("one arm missing -> UNEVALUATED, never PASS", () => {
  const g = computeGate(synth("t", "shaped", [1, 1, 1, 1, 1].map(Boolean)));
  if (!g.verdict.startsWith("UNEVALUATED")) throw new Error(`a half-run sweep reported ${g.verdict}`);
});

// --- D. net accounting must call a recovery-driven loss a loss --------------------------------------

console.log("\n=== D. net token effect: recovery traffic can flip a win into a loss ===");

check("shaping saves 300 on tool results but 3 recovery calls cost 900 -> NET LOSS", () => {
  const rows = [
    { trial_id: "x1", task: "t", condition: "shaped", cost: { bash_result_tokens: 700, recovery_tokens: 900, recovery_calls: 3, net_tokens: 1600, net_bytes: 6400, bash_result_bytes: 2800, recovery_bytes: 3600 } },
    { trial_id: "x2", task: "t", condition: "raw", cost: { bash_result_tokens: 1000, recovery_tokens: 0, recovery_calls: 0, net_tokens: 1000, net_bytes: 4000, bash_result_bytes: 4000, recovery_bytes: 0 } },
  ];
  const [n] = computeNet(rows);
  if (n.net_loss !== true) throw new Error("a net loss was not reported as one");
  if (n.token_delta !== -600) throw new Error(`delta ${n.token_delta}, expected -600`);
});

check("shaping saves more than recovery costs -> no net loss", () => {
  const rows = [
    { trial_id: "y1", task: "t", condition: "shaped", cost: { bash_result_tokens: 400, recovery_tokens: 150, recovery_calls: 1, net_tokens: 550, net_bytes: 2200, bash_result_bytes: 1600, recovery_bytes: 600 } },
    { trial_id: "y2", task: "t", condition: "raw", cost: { bash_result_tokens: 2000, recovery_tokens: 0, recovery_calls: 0, net_tokens: 2000, net_bytes: 8000, bash_result_bytes: 8000, recovery_bytes: 0 } },
  ];
  const [n] = computeNet(rows);
  if (n.net_loss !== false) throw new Error("a genuine win was reported as a loss");
});

// --- E. the report must not launder the numbers -----------------------------------------------------

console.log("\n=== E. report renders honestly ===");

const sampleModel = {
  ccVersion: "2.1.220",
  runDir: "(synthetic)",
  counter: { available: true, backend: "synthetic" },
  gate: computeGate([...synth("t", "shaped", [1, 1, 1, 0, 0].map(Boolean)), ...synth("t", "raw", [1, 1, 1, 1, 0].map(Boolean))]),
  perClass: {
    byClass: [
      { class: "vcs-log", n_commands: 4, n_truncated: 4, median_token_reduction: 0.82, median_byte_reduction: 0.85, n_token_measured: 4, median_bytes_raw: 40000 },
      { class: "package-manager-install", n_commands: 3, n_truncated: 0, median_token_reduction: 0, median_byte_reduction: 0, n_token_measured: 3, median_bytes_raw: 500 },
    ],
    rows: [],
    excluded: [],
  },
  net: computeNet([
    { trial_id: "x1", task: "t", condition: "shaped", cost: { recovery_calls: 3, recovery_tokens: 900, net_tokens: 1600, net_bytes: 6400 } },
    { trial_id: "x2", task: "t", condition: "raw", cost: { recovery_calls: 0, recovery_tokens: 0, net_tokens: 1000, net_bytes: 4000 } },
  ]),
  costRows: [],
  overhead: { mean_ms: 170.5, median_ms: 168.1, arm: "as-is", source: "bench/overhead/postonly-baseline.md", note: "n", drift: null },
  injected: { available: true, exit_code: 1, green: false, retention_retained: 7, retention_total: 9, detector_specificity_pct: 75 },
  trials: [],
  skipped: [{ task: "task6-docker-build-fix", reason: "docker daemon not reachable" }],
  shapingNote: "synthetic",
};
const rendered = renderReport(sampleModel);

check("a net loss is stated in words, not left to be inferred from a sign", () => {
  if (!/NET LOSS/.test(rendered)) throw new Error("report did not say NET LOSS for a losing task");
});
check("the forbidden blended cross-class aggregate is absent", () => {
  // Guards an explicit prohibition rather than a bug: a future edit that adds an "overall median
  // reduction" row across classes would be a real regression in what this report claims.
  if (/overall\s+(median\s+)?(token\s+)?reduction/i.test(rendered)) throw new Error("report emitted a blended cross-class reduction figure");
});
check("the detector figure is labelled as specificity with recall unmeasured", () => {
  if (!/specificity/i.test(rendered) || !/recall is UNMEASURED/i.test(rendered)) throw new Error("detector figure was not labelled honestly");
  // The report deliberately quotes the forbidden phrasing in order to forbid it, so the guard has
  // to look for an ASSERTION of it. Lines that name the phrase in order to warn against it are
  // exempt; anything else claiming "precision 100%" is the laundering this guards.
  const asserted = rendered
    .split("\n")
    .filter((l) => !/do not restate/i.test(l))
    .some((l) => /precision[^.\n]{0,20}100\s*%/i.test(l));
  if (asserted) throw new Error("report laundered the figure into a 'precision 100%' claim");
});
check("a skipped task is printed, not omitted", () => {
  if (!/task6-docker-build-fix/.test(rendered)) throw new Error("a skipped task vanished from the report");
});
check("the CC version appears on every data row", () => {
  const rows = rendered.split("\n").filter((l) => l.startsWith("| ") && !l.startsWith("|---") && !/\| *class *\|/.test(l));
  const dataRows = rows.filter((l) => /vcs-log|package-manager-install|overall|\| t /.test(l));
  if (dataRows.length === 0) throw new Error("no data rows found to check");
  for (const r of dataRows) if (!r.includes("2.1.220")) throw new Error(`row without a cc version: ${r}`);
});

// --- F. the oracle must actually discriminate ---------------------------------------------------------

if (!process.argv.includes("--skip-oracle")) {
  console.log("\n=== F. oracle discriminates (real clone, real cargo build, no model) ===");
  const TASK = "task3-compile-error";
  let workdir = null;
  try {
    workdir = execFileSync("node", [VERIFY, TASK, "setup"], { encoding: "utf8" }).trim();
    check("unfixed task verifies NON-ZERO (a vacuous oracle would pass here)", () => {
      const r = spawnSync("node", [VERIFY, TASK, "verify", workdir], { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 });
      if (r.status === 0) throw new Error("verify passed on the UNFIXED task — every PASS in a sweep would be meaningless");
    });
    check("the real fix makes it verify ZERO", () => {
      // The fix from manifest.json's bug-description: sum() declares -> i32 but returns
      // values.len(), a usize. Applied here by hand precisely so no model is involved.
      const libPath = join(workdir, "src", "lib.rs");
      const src = readFileSync(libPath, "utf8");
      if (!src.includes("values.len()")) throw new Error(`task fixture changed shape; expected values.len() in ${libPath}`);
      writeFileSync(libPath, src.replace("values.len()", "values.len() as i32"), "utf8");
      const r = spawnSync("node", [VERIFY, TASK, "verify", workdir], { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 });
      if (r.status !== 0) throw new Error(`verify still failed after the real fix (exit ${r.status}): ${r.stdout}\n${r.stderr}`);
    });
  } finally {
    if (workdir) spawnSync("node", [VERIFY, TASK, "cleanup", workdir], { stdio: "ignore" });
  }
} else {
  console.log("\n=== F. oracle discrimination SKIPPED (--skip-oracle) ===");
}

console.log(`\n${checks - failures}/${checks} checks passed`);
process.exit(failures ? 1 : 0);
