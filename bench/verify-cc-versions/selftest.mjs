#!/usr/bin/env node
// Task 1.10 — self-test. Invokes NO model and spends no quota.
//
// A cross-version job's real failure mode is not "it crashes" — it is "it reports PASS forever
// because its checkers stopped looking". So this replays a baseline capture set through the real
// `evaluateAll`, requires every check to come back PASS, and then, one at a time, MUTATES the
// capture to describe a platform that changed and requires the corresponding check to flip.
//
// WHAT IS REAL AND WHAT IS CONSTRUCTED, stated so nothing here is mistaken for evidence:
//   REAL        — every hook payload comes from `crates/mfd/tests/fixtures/*.json`, which are
//                 byte-captures taken from CC 2.1.220 by task 1.0.
//   CONSTRUCTED — the wrapper around them (the fires log, the transcript excerpts, the tag names)
//                 is written here. It reproduces strings documented in
//                 docs/l2-payload-contract.md; it is not itself a capture.
// The distinction matters: this file tests the CHECKERS. Only `run.mjs` tests the platform.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { evaluateAll, CHECKS } from "./checks.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURES = join(HERE, "..", "..", "crates", "mfd", "tests", "fixtures");
const real = (name) => JSON.parse(readFileSync(join(FIXTURES, name), "utf8"));

let checksRun = 0;
let failures = 0;
function assert(name, cond, detail = "") {
  checksRun++;
  if (cond) console.log(`  ok    ${name}`);
  else {
    failures++;
    console.error(`  FAIL  ${name}${detail ? ` — ${detail}` : ""}`);
  }
}

const wrap = (tag, payload) => ({ __tag: tag, __event: payload.hook_event_name, payload });
const fire = (tag, event, command) => ({ tag, event, command });

/// The 2.1.220 baseline capture set.
function baseline() {
  const large = real("post-payload-large.json");
  const stderrOnly = real("post-payload-stderr-only.json");
  const background = real("post-payload-background.json");
  const failSmall = real("post-failure-payload-small.json");
  const sample = real("post-payload-sample.json");

  return {
    "production-registration": {
      fires: [
        fire("prod-Bashgit", "PostToolUse", "git --version"),
        fire("prod-Bashgit", "PostToolUse", "cd . && git --version"),
        // NOTE: this one is the EXPECTED behavior, not an observed one — the pipe-with-redirect
        // form has never been live-probed on any CC version. The scenario now issues it, so the
        // next funded run replaces this expectation with evidence. Until then, a PASS from the
        // replay suite means "the checker works", not "the platform does this".
        fire("prod-Bashgit", "PostToolUse", "git --version 2>&1 | cat"),
      ],
      payloads: [wrap("prod-Bashgit", sample)],
      // The non-matching command MUST appear here. A 2026-07-27 review found this baseline omitted
      // it, which meant the suite validated the checkers against a capture in which the negative
      // half of the probe had never run — baking the very gap the checkers were supposed to catch
      // into the thing that was supposed to catch it.
      transcript: {
        bash: [
          { command: "git --version", result_text: "git version 2.51.0", result_bytes: 18 },
          { command: "cd . && git --version", result_text: "git version 2.51.0", result_bytes: 18 },
          { command: "git --version 2>&1 | cat", result_text: "git version 2.51.0", result_bytes: 18 },
          { command: "echo mfdv-nonmatching-command", result_text: "mfdv-nonmatching-command", result_bytes: 24 },
        ],
        recovery: [],
        otherTools: [],
      },
    },
    "large-output": {
      fires: [fire("large", "PostToolUse", "node mfdv-emit.mjs 104000")],
      payloads: [wrap("large", large)],
      transcript: {
        bash: [
          {
            command: "node mfdv-emit.mjs 104000",
            // The wrapper text CC shows the model, per l2-payload-contract observation 1.
            result_text: "<persisted-output>\nOutput too large (101.6KB). Full output saved to: C:/x/y\n\nPreview (first 2KB):\nL000000:xxx\n...\n</persisted-output>",
            result_bytes: 2268,
          },
        ],
        recovery: [],
        otherTools: [],
      },
    },
    "small-misc": {
      // The quoted-backslash entry IS in the baseline as firing: task 1.10 observed it firing live
      // on 2.1.220 (2026-07-27). Only the unquoted form carries the forward-slash rule.
      project_dir: "C:/scratch/project",
      fires: [
        fire("fwd", "PostToolUse", "node mfdv-stderr-only.mjs"),
        fire("backslash-quoted", "PostToolUse", "node mfdv-stderr-only.mjs"),
        fire("shellstate", "PostToolUse", "cd /tmp"),
      ],
      payloads: [wrap("fwd", stderrOnly)],
      transcript: {
        bash: [
          { command: "node mfdv-stderr-only.mjs", result_text: "MFDV-STDERR-ONLY-MARKER", result_bytes: 23 },
          { command: "cd /tmp", result_text: "", result_bytes: 0 },
          { command: "pwd", result_text: "C:/scratch/project", result_bytes: 18 },
        ],
        recovery: [],
        otherTools: [],
      },
    },
    "if-placement": {
      fires: [
        fire("control", "PostToolUse", "git --version"),
        fire("control", "PostToolUse", "echo mfdv-nonmatching-command"),
        fire("groupif", "PostToolUse", "git --version"),
        fire("groupif", "PostToolUse", "echo mfdv-nonmatching-command"),
        fire("entryif", "PostToolUse", "git --version"),
      ],
      payloads: [],
      // Both probe commands must be present, for the same reason as production-registration above:
      // every negative conclusion in this scenario is conditioned on them having actually run.
      transcript: {
        bash: [
          { command: "git --version", result_text: "git version 2.51.0", result_bytes: 18 },
          { command: "echo mfdv-nonmatching-command", result_text: "mfdv-nonmatching-command", result_bytes: 24 },
        ],
        recovery: [],
        otherTools: [],
      },
    },
    // Zero fires is the BASELINE here (the array `if` invalidates the whole file), so the transcript
    // is the only evidence the scenario ran at all.
    "array-if": {
      fires: [],
      payloads: [],
      transcript: { bash: [{ command: "git --version", result_text: "git version 2.51.0", result_bytes: 18 }], recovery: [], otherTools: [] },
    },
    failure: {
      fires: [fire("failure", "PostToolUseFailure", "node mfdv-fail.mjs"), fire("success", "PostToolUse", "node mfdv-stderr-only.mjs")],
      payloads: [wrap("failure", failSmall), wrap("success", stderrOnly)],
      transcript: {
        bash: [{ command: "node mfdv-fail.mjs", result_text: "Exit code 3\nMFDV-FAIL-STDOUT-MARKER\nMFDV-FAIL-STDERR-MARKER", result_is_error: true, result_bytes: 60 }],
        recovery: [],
        otherTools: [],
      },
    },
    background: {
      fires: [fire("bg", "PostToolUse", "node mfdv-emit.mjs 2000")],
      payloads: [wrap("bg", background)],
      transcript: { bash: [], recovery: [], otherTools: [{ tool_name: "TaskOutput", result_bytes: 120 }] },
    },
    "exec-form": { fires: [fire("execcontrol", "PostToolUse", "git --version")], payloads: [], transcript: { bash: [], recovery: [], otherTools: [] } },
    "mcp-surface": {
      fires: [],
      payloads: [],
      transcript: { bash: [], recovery: [{ tool_name: "mcp__manifold__manifold_list_recent", result_is_error: false, result_bytes: 200 }], otherTools: [] },
    },
  };
}

const STATICS = { retention: { file_count: 39, dir_count: 39, oldest_age_days: 28, root: "(synthetic)" } };
const clone = (o) => JSON.parse(JSON.stringify(o));
const verdictOf = (results, id) => results.find((r) => r.id === id)?.verdict;

// --- 1. the baseline must come back all-PASS --------------------------------------------------

console.log("=== 1. the 2.1.220 baseline evaluates PASS on every non-optional check ===");
const base = baseline();
const baseResults = evaluateAll(base, { statics: STATICS });
for (const r of baseResults) {
  const check = CHECKS.find((c) => c.id === r.id);
  if (check?.optional) {
    assert(`${r.id} SKIPPED (optional scenario not in the baseline set)`, r.verdict === "SKIPPED", `got ${r.verdict}`);
  } else {
    assert(`${r.id} = PASS`, r.verdict === "PASS", `got ${r.verdict}: ${r.detail ?? ""} | observed ${JSON.stringify(r.observed)}`);
  }
}

// --- 2. each seeded platform change must flip its check -----------------------------------------

console.log("\n=== 2. a seeded platform change flips the corresponding check ===");

const mutations = [
  {
    name: "inline clamp moves to 29,000 chars",
    id: "inline-clamp-30000",
    mutate: (c) => {
      c["large-output"].payloads[0].payload.tool_response.stdout = "x".repeat(29000);
    },
  },
  {
    name: "persistedOutputPath disappears",
    id: "persisted-fields-present",
    mutate: (c) => {
      delete c["large-output"].payloads[0].payload.tool_response.persistedOutputPath;
    },
  },
  {
    name: "persistence stops entirely",
    id: "persistence-trigger",
    mutate: (c) => {
      delete c["large-output"].payloads[0].payload.tool_response.persistedOutputSize;
    },
  },
  {
    name: "the preview cap moves to 4KB",
    id: "preview-cap-2kb",
    mutate: (c) => {
      c["large-output"].transcript.bash[0].result_text = c["large-output"].transcript.bash[0].result_text.replace("first 2KB", "first 4KB");
    },
  },
  {
    name: "stderr becomes a real second stream",
    id: "stderr-folded",
    mutate: (c) => {
      c["small-misc"].payloads[0].payload.tool_response.stderr = "MFDV-STDERR-ONLY-MARKER";
    },
  },
  {
    // Only the UNQUOTED form must flip the verdict. The quoted one is already in the baseline as
    // firing, so a mutation that added it would prove nothing.
    name: "an UNQUOTED backslash hook path starts firing",
    id: "forward-slash-hook-path-required",
    mutate: (c) => {
      c["small-misc"].fires.push(fire("backslash-unquoted", "PostToolUse", "node mfdv-stderr-only.mjs"));
    },
  },
  {
    name: "a persistent shell returns (pwd shows the earlier cd)",
    id: "persistent-shell-absent",
    mutate: (c) => {
      c["small-misc"].transcript.bash[2].result_text = "/tmp";
    },
  },
  {
    name: "a group-level `if` starts being honored",
    id: "if-ignored-on-group",
    mutate: (c) => {
      c["if-placement"].fires = c["if-placement"].fires.filter((f) => !(f.tag === "groupif" && f.command.includes("echo")));
    },
  },
  {
    name: "an entry-level `if` stops being honored",
    id: "if-honored-at-entry",
    mutate: (c) => {
      c["if-placement"].fires.push(fire("entryif", "PostToolUse", "echo mfdv-nonmatching-command"));
    },
  },
  {
    name: "a pipe-joined `if` starts matching",
    id: "pipe-if-matches-nothing",
    mutate: (c) => {
      c["if-placement"].fires.push(fire("pipeif", "PostToolUse", "git --version"));
    },
  },
  {
    name: "an array-valued `if` stops invalidating the settings file",
    id: "array-if-invalidates-settings",
    mutate: (c) => {
      c["array-if"].fires.push(fire("arraycontrol", "PostToolUse", "git --version"));
    },
  },
  {
    name: "PostToolUse starts firing for a failing command (the partition breaks)",
    id: "posttooluse-success-only",
    mutate: (c) => {
      const p = clone(c.failure.payloads[1]);
      p.payload.tool_input = { command: "node mfdv-fail.mjs" };
      p.__event = "PostToolUse";
      p.payload.hook_event_name = "PostToolUse";
      c.failure.payloads.push(p);
    },
  },
  {
    name: "PostToolUseFailure stops firing",
    id: "posttooluse-failure-fires",
    mutate: (c) => {
      c.failure.payloads = c.failure.payloads.filter((p) => p.__event !== "PostToolUseFailure");
    },
  },
  {
    name: "the `Exit code N` string contract changes",
    id: "exit-code-first-line-format",
    mutate: (c) => {
      const p = c.failure.payloads.find((x) => x.__event === "PostToolUseFailure");
      p.payload.error = `exitStatus=4\n${p.payload.error.split("\n").slice(1).join("\n")}`;
    },
  },
  {
    name: "the failure payload gains a tool_response",
    id: "no-tool-response-on-failure",
    mutate: (c) => {
      c.failure.payloads.find((x) => x.__event === "PostToolUseFailure").payload.tool_response = { stdout: "", stderr: "" };
    },
  },
  {
    name: "updatedToolOutput starts being HONORED on failures",
    id: "updated-output-ignored-on-failure",
    mutate: (c) => {
      c.failure.transcript.bash[0].result_text = "MFDV-FAILURE-REPLACEMENT-MARKER";
    },
  },
  {
    name: "backgroundTaskId disappears",
    id: "background-task-id-present",
    mutate: (c) => {
      delete c.background.payloads[0].payload.tool_response.backgroundTaskId;
    },
  },
  {
    name: "the poll tool is renamed back to BashOutput",
    id: "poll-tool-name",
    mutate: (c) => {
      c.background.transcript.otherTools[0].tool_name = "BashOutput";
    },
  },
  {
    name: "a true exec form appears",
    id: "true-exec-form",
    mutate: (c) => {
      c["exec-form"].fires.push(fire("execform", "PostToolUse", "git --version"));
    },
  },
  {
    name: "the production allowlist stops firing",
    id: "production-allowlist-fires",
    mutate: (c) => {
      c["production-registration"].fires = [];
    },
  },
  {
    name: "the allowlist stops filtering (unmatched commands fire too)",
    id: "unmatched-command-no-fire",
    mutate: (c) => {
      c["production-registration"].fires.push(fire("prod-Bashgit", "PostToolUse", "echo mfdv-nonmatching-command"));
    },
  },
  {
    name: "compound-command decomposition stops",
    id: "matcher-decomposes-compound",
    mutate: (c) => {
      c["production-registration"].fires = c["production-registration"].fires.filter((f) => !f.command.includes("&&"));
    },
  },
  {
    name: "an MCP recovery tool starts erroring",
    id: "mcp-tools-resolve",
    mutate: (c) => {
      c["mcp-surface"].transcript.recovery[0].result_is_error = true;
    },
  },
];

for (const m of mutations) {
  const c = clone(base);
  m.mutate(c);
  const v = verdictOf(evaluateAll(c, { statics: STATICS }), m.id);
  assert(`${m.name} -> ${m.id} FAILs`, v === "FAIL", `got ${v}`);
}

// --- 3. a broken instrument must NOT be reported as a pass ---------------------------------------

console.log("\n=== 3. a broken instrument yields INCONCLUSIVE, never PASS ===");

{
  // The most dangerous silent failure this job can have: the hook command stops working entirely,
  // so nothing fires anywhere, and every "did not fire" check reads as confirmation of the
  // baseline. The control-fires dependency exists exactly to stop that.
  const c = clone(base);
  c["if-placement"].fires = [];
  const r = evaluateAll(c, { statics: STATICS });
  assert("control-fires FAILs when the control does not fire", verdictOf(r, "control-fires") === "FAIL", `got ${verdictOf(r, "control-fires")}`);
  for (const id of ["if-ignored-on-group", "if-honored-at-entry", "pipe-if-matches-nothing", "array-if-invalidates-settings"]) {
    assert(`${id} is INCONCLUSIVE without a working control`, verdictOf(r, id) === "INCONCLUSIVE", `got ${verdictOf(r, id)}`);
  }
}
{
  const c = clone(base);
  c["production-registration"].fires = [];
  const r = evaluateAll(c, { statics: STATICS });
  assert("unmatched-command-no-fire is INCONCLUSIVE with no positive control", verdictOf(r, "unmatched-command-no-fire") === "INCONCLUSIVE", `got ${verdictOf(r, "unmatched-command-no-fire")}`);
}
{
  const c = clone(base);
  c["exec-form"].fires = [];
  const r = evaluateAll(c, { statics: STATICS });
  assert("true-exec-form is INCONCLUSIVE when neither entry fires", verdictOf(r, "true-exec-form") === "INCONCLUSIVE", `got ${verdictOf(r, "true-exec-form")}`);
}

// --- 3b. a SKIPPED PROBE COMMAND must not read as a passing observation -------------------------------

// The second species of broken instrument, and the subtler one: the hooks work fine, but the model
// never issued the command whose absence-of-fire the check reads as evidence. Scenario prompts are
// model instructions, and models skip steps. A 2026-07-27 review found this shape in FIVE checks;
// each one is pinned here so a future edit cannot quietly restore any of them.
console.log("\n=== 3b. a probe command the model never ran yields INCONCLUSIVE, never PASS ===");

const skipCases = [
  {
    name: "unmatched-command-no-fire",
    mutate: (c) => {
      c["production-registration"].transcript.bash = c["production-registration"].transcript.bash.filter((b) => !b.command.includes("mfdv-nonmatching-command"));
    },
  },
  {
    name: "if-honored-at-entry",
    mutate: (c) => {
      c["if-placement"].transcript.bash = c["if-placement"].transcript.bash.filter((b) => !b.command.includes("mfdv-nonmatching-command"));
      c["if-placement"].fires = c["if-placement"].fires.filter((f) => !f.command.includes("mfdv-nonmatching-command"));
    },
  },
  {
    name: "pipe-if-matches-nothing",
    mutate: (c) => {
      c["if-placement"].transcript.bash = c["if-placement"].transcript.bash.filter((b) => !b.command.includes("mfdv-nonmatching-command"));
      c["if-placement"].fires = c["if-placement"].fires.filter((f) => !f.command.includes("mfdv-nonmatching-command"));
    },
  },
  {
    name: "array-if-invalidates-settings",
    mutate: (c) => {
      c["array-if"].transcript.bash = [];
    },
  },
  {
    name: "posttooluse-success-only",
    mutate: (c) => {
      c.failure.transcript.bash = c.failure.transcript.bash.filter((b) => !b.command.includes("mfdv-fail.mjs"));
    },
  },
];

// The two checks that used to raise a spurious "the platform changed" alarm for a skipped probe,
// while siblings in the same scenarios correctly said INCONCLUSIVE.
skipCases.push(
  {
    name: "matcher-decomposes-compound",
    mutate: (c) => {
      c["production-registration"].transcript.bash = c["production-registration"].transcript.bash.filter((b) => !b.command.includes("&&"));
      c["production-registration"].fires = c["production-registration"].fires.filter((f) => !f.command.includes("&&"));
    },
  },
  {
    name: "posttooluse-failure-fires",
    mutate: (c) => {
      c.failure.transcript.bash = c.failure.transcript.bash.filter((b) => !b.command.includes("mfdv-fail.mjs"));
      c.failure.payloads = c.failure.payloads.filter((p) => p.__event !== "PostToolUseFailure");
    },
  },
  {
    name: "matcher-decomposes-pipe-with-redirect",
    mutate: (c) => {
      c["production-registration"].transcript.bash = c["production-registration"].transcript.bash.filter((b) => !b.command.includes("| cat"));
      c["production-registration"].fires = c["production-registration"].fires.filter((f) => !f.command.includes("| cat"));
    },
  }
);

for (const s of skipCases) {
  const c = clone(base);
  s.mutate(c);
  const v = verdictOf(evaluateAll(c, { statics: STATICS }), s.name);
  assert(`${s.name}: skipped probe command -> INCONCLUSIVE`, v === "INCONCLUSIVE", `got ${v} — an unrun probe is being reported as an observation`);
}

// The combined-call shape. A model that issues `git --version; echo mfdv-nonmatching-command` as
// ONE Bash call produces a SINGLE fire whose command string contains both needles — which
// per-needle substring matching accepted, weakening two checks that had been correct before the
// guard was factored out. Every if-placement-family check must refuse it.
{
  const combined = "git --version; echo mfdv-nonmatching-command";
  const c = clone(base);
  c["if-placement"].fires = [
    fire("control", "PostToolUse", combined),
    fire("groupif", "PostToolUse", combined),
    fire("entryif", "PostToolUse", combined),
  ];
  c["if-placement"].transcript.bash = [{ command: combined, result_text: "git version 2.51.0", result_bytes: 18 }];
  const r = evaluateAll(c, { statics: STATICS });
  for (const id of ["control-fires", "if-ignored-on-group", "if-honored-at-entry", "pipe-if-matches-nothing"]) {
    assert(`${id}: two probes in ONE combined call -> INCONCLUSIVE`, verdictOf(r, id) === "INCONCLUSIVE", `got ${verdictOf(r, id)} — a single fire is being read as evidence about two different commands`);
  }
}

assert("control-fires FAILs if the control fired twice for the SAME command", (() => {
  const c = clone(base);
  c["if-placement"].fires = c["if-placement"].fires.filter((f) => f.tag !== "control");
  c["if-placement"].fires.push(fire("control", "PostToolUse", "git --version"), fire("control", "PostToolUse", "git --version"));
  return verdictOf(evaluateAll(c, { statics: STATICS }), "control-fires") === "FAIL";
})(), "a bare `>= 2 fires` count would have accepted this");

// --- 4. a shortened run must read as shortened ------------------------------------------------------

console.log("\n=== 4. an unrun scenario is SKIPPED, never silently omitted or passed ===");
{
  const partial = { "large-output": base["large-output"] };
  const r = evaluateAll(partial, { statics: STATICS, ranScenarios: new Set(["large-output"]) });
  assert("every check is still present in the output", r.length === CHECKS.length, `got ${r.length} of ${CHECKS.length}`);
  assert("a check whose scenario was not run is SKIPPED", verdictOf(r, "exit-code-first-line-format") === "SKIPPED", `got ${verdictOf(r, "exit-code-first-line-format")}`);
  assert("no unrun check silently PASSes", r.filter((x) => x.verdict === "PASS" && CHECKS.find((c) => c.id === x.id).needs.some((n) => n !== "large-output")).length === 0);
}

// --- 5. the static retention scan reports honestly ----------------------------------------------------

console.log("\n=== 5. the static retention check does not overclaim ===");
{
  const r = evaluateAll(base, { statics: { retention: { file_count: 0, dir_count: 0, oldest_age_days: null } } });
  assert("no persisted files -> INCONCLUSIVE, not PASS", verdictOf(r, "persisted-file-retention") === "INCONCLUSIVE", `got ${verdictOf(r, "persisted-file-retention")}`);
  const r2 = evaluateAll(base, { statics: { retention: { file_count: 3, dir_count: 1, oldest_age_days: 2 } } });
  assert("only-new files -> INCONCLUSIVE (consistent with pruning AND with a new machine)", verdictOf(r2, "persisted-file-retention") === "INCONCLUSIVE", `got ${verdictOf(r2, "persisted-file-retention")}`);
}

console.log(`\n${checksRun - failures}/${checksRun} checks passed`);
process.exit(failures ? 1 : 0);
