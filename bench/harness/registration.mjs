#!/usr/bin/env node
// Task 1.9b — the registration the benchmark runs under, and the assertions that keep it
// production-identical.
//
// WHY THIS FILE EXISTS AT ALL, rather than a settings blob inlined in the runner:
// benchmarking an unconditional hook while shipping a filtered one measures a product that does
// not exist. The acceptance criterion is explicit that 1.9b must run under the *identical* hook +
// MCP registration `mfd init` will emit for production. So the shape is built here, once, and
// asserted here, once — and the same assertions are exercised by `selftest.mjs` against
// deliberately-broken variants, because two of the three ways to get this wrong FAIL SILENTLY and
// are unrecoverable by inspection at runtime.
//
// The three silent failure modes, from probe P4/P4c (docs/l2-payload-contract.md §7, §7b):
//   1. `if` on the matcher-GROUP object   -> silently IGNORED. The hook fires for every Bash
//      command. Nothing reports it, and the benchmark would quietly measure an unfiltered hook.
//   2. `"if": ["Bash(git *)", ...]` (array) -> invalidates the ENTIRE settings file. EVERY hook
//      stops firing, control hooks included, with nothing reported anywhere.
//   3. `"if": "Bash(git *) | Bash(npm *)"` -> parses, matches nothing. The hook looks registered
//      and never runs.
// None of these throws, logs, or shows up in `claude --debug` as an error. An assertion at
// emit time is the only place they can be caught.
//
// This file NEVER invokes task 1.8's installer. That dependency is forbidden by the roadmap's
// standing Wave-3 caveat ("never let 1.9b invoke the 1.8 installer for convenience — keep it on
// its own direct hook-wiring, or the dependency silently returns"), and 1.8 does not exist yet.
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/// The four prefixes measured at 100% coverage (4/4) against the frozen corpus on 2026-07-26 —
/// see docs/l2-payload-contract.md §7 and hooks/settings-example.json `_5_why_these_four_prefixes`.
/// Order is fixed so the emitted file is byte-stable across runs and a diff means a real change.
export const PREFIX_ALLOWLIST = ["Bash(cargo *)", "Bash(git *)", "Bash(docker *)", "Bash(npm *)"];

/// Hook timeout, in seconds. Matches hooks/settings-example.json. Short on purpose: a hung hook
/// must never be able to stall a benchmarked command and turn a latency measurement into a hang.
export const HOOK_TIMEOUT_SEC = 10;

/// The MCP server name the tools are namespaced under (`mcp__<name>__manifold_fetch_full`).
///
/// ASSUMPTION, flagged rather than buried: task 1.8 has not landed, so the name `mfd init` will
/// register is not frozen anywhere. `manifold` is this harness's choice. If 1.8 picks a different
/// name, the `--allowedTools` entries in run.mjs and the recovery-call detection in
/// transcript.mjs both key off it and must be updated together. Everything else here is a
/// live-probe result rather than a preference; this one line is not.
export const MCP_SERVER_NAME = "manifold";

/// Claude Code wraps every hook in `/usr/bin/bash -c` on Windows — there is no true exec form on
/// 2.1.220 — and bash eats backslashes, so a backslash path silently never fires (P0 finding,
/// re-confirmed in hooks/settings-example.json `_2_forward_slashes_only`).
export function toForwardSlashes(p) {
  return String(p).replace(/\\/g, "/");
}

/// Quote a path for the bash command line the hook string becomes. Unquoted Windows paths break
/// the moment a scratch or repo directory contains a space, and "Program Files" is not exotic.
function bashQuote(p) {
  return `"${toForwardSlashes(p)}"`;
}

/// Build the settings object `mfd init` must emit: PostToolUse with N single-rule entries,
/// PostToolUseFailure with none.
export function buildHookSettings({ mfdPath, prefixes = PREFIX_ALLOWLIST, timeout = HOOK_TIMEOUT_SEC }) {
  const command = `${bashQuote(mfdPath)} hook post`;
  return {
    hooks: {
      // One matcher group, N hook entries, one `if` rule each (P4c: there is no multi-rule
      // syntax, and both plausible alternatives fail silently).
      PostToolUse: [
        {
          matcher: "Bash",
          hooks: prefixes.map((rule) => ({ type: "command", if: rule, command, timeout })),
        },
      ],
      // Registers WITHOUT a predicate, deliberately. Failures are rare so the hook is cheap, and
      // the meta-only failure records must be complete — an allowlist here would silently drop
      // failure telemetry for every unlisted tool (settings-example `_6_failure_hook_has_no_if`).
      PostToolUseFailure: [
        {
          matcher: "Bash",
          hooks: [{ type: "command", command, timeout }],
        },
      ],
    },
  };
}

/// Build the MCP server config.
///
/// Scope deviation, stated plainly: production `mfd init` registers the server user-scope
/// (`claude mcp add --scope user`), which writes the owner's `~/.claude.json`. This harness must
/// not touch that file, so it passes the SAME server spec — same binary, same args, same env — via
/// `--mcp-config <file> --strict-mcp-config`. What the model sees (server name, tool names,
/// schemas, instructions) is identical; only the file the spec was read from differs.
export function buildMcpConfig({ mfdMcpPath, manifoldHome, extraEnv = {} }) {
  return {
    mcpServers: {
      [MCP_SERVER_NAME]: {
        command: toForwardSlashes(mfdMcpPath),
        args: [],
        // MANIFOLD_HOME is what keeps a benchmark run out of the owner's real store. The server
        // resolves the store through the same `protocol::buf::root()` the hook writes through, so
        // both sides must be given the same value or recovery silently finds nothing.
        env: { MANIFOLD_HOME: manifoldHome, ...extraEnv },
      },
    },
  };
}

/// The tool names the model must be allowed to call for recovery to be reachable at all.
export function mcpToolNames() {
  return [
    "manifold_fetch_full",
    "manifold_search_output",
    "manifold_tail",
    "manifold_list_recent",
  ].map((t) => `mcp__${MCP_SERVER_NAME}__${t}`);
}

/// Does a command match the allowlist? A MODEL of CC's permission matcher, for pre-flight warnings
/// only — CC's own matcher is the authority on what actually gets shaped, and nothing here ever
/// decides that. It exists because of a defect this harness found and cannot fix from inside its
/// own ownership:
///
///   1.9a's two MCP-recovery tasks are both driven by `node run-checks.mjs`. Under the production
///   allowlist {cargo, git, docker, npm} that command NEVER FIRES THE HOOK — CC sees the top-level
///   command string, not the cargo/jest children it spawns. So those two tasks store no buffer,
///   shape nothing, and leave the recovery path unreachable: their shaped and raw arms measure the
///   same thing. A harness that reported "no difference" there without saying why would be
///   reporting a null result as a finding.
///
/// Matching mirrors probe P4's observed semantics: the matcher decomposes compound, env-prefixed
/// and piped commands and matches any constituent invocation.
export function matchesAllowlist(command, prefixes = PREFIX_ALLOWLIST) {
  const segments = String(command)
    .split(/\|\||&&|[;|&\n]/)
    .map((s) => s.trim())
    .filter(Boolean);
  for (const rule of prefixes) {
    const inner = rule.match(/^Bash\((.*)\)$/)?.[1];
    if (!inner) continue;
    const head = inner.replace(/\s*\*$/, "").trim();
    for (const seg of segments) {
      // drop leading K=V assignments, as the matcher does
      const bare = seg.replace(/^(?:[A-Za-z_][A-Za-z0-9_]*=\S*\s+)+/, "");
      if (bare === head || bare.startsWith(`${head} `)) return rule;
    }
  }
  return null;
}

class RegistrationError extends Error {}

/// Assert the settings object is the exact production shape. Throws `RegistrationError` naming the
/// specific defect; returns the object unchanged on success.
///
/// Every check below corresponds to a way this has actually been observed to go wrong on CC
/// 2.1.220, not to a hypothetical. `selftest.mjs` feeds each broken variant through and requires a
/// rejection, so a future edit that loosens a check fails the self-test rather than the benchmark.
export function assertProductionShape(settings, { prefixes = PREFIX_ALLOWLIST } = {}) {
  const fail = (msg) => {
    throw new RegistrationError(`registration shape rejected: ${msg}`);
  };

  const hooks = settings?.hooks;
  if (!hooks || typeof hooks !== "object") fail("no `hooks` object");

  // --- both events, or the partition is not covered -------------------------------------------
  // PostToolUse is success-only (P5/P7). Registering it alone means every non-zero-exit command is
  // invisible, which is exactly the mistake probe P5 made and P7 corrected.
  for (const ev of ["PostToolUse", "PostToolUseFailure"]) {
    if (!Array.isArray(hooks[ev]) || hooks[ev].length !== 1) {
      fail(`\`hooks.${ev}\` must be an array of exactly one matcher group (got ${JSON.stringify(hooks[ev])})`);
    }
    const group = hooks[ev][0];
    if (group?.matcher !== "Bash") fail(`\`${ev}[0].matcher\` must be "Bash" (got ${JSON.stringify(group?.matcher)})`);
    // The matcher is `Bash` only: `TaskOutput` (the poll tool on 2.1.220 — NOT `BashOutput`) and
    // `KillShell` are deliberately excluded, and a matcher that swept them in would shape poll
    // responses, which P1 does not do.
    if ("if" in group) {
      fail(`\`${ev}[0]\` carries a group-level \`if\` — CC 2.1.220 SILENTLY IGNORES it (probe P4), so the hook would fire unconditionally and the benchmark would measure an unfiltered hook`);
    }
    if (!Array.isArray(group.hooks) || group.hooks.length === 0) fail(`\`${ev}[0].hooks\` must be a non-empty array`);
    for (const entry of group.hooks) {
      if (entry?.type !== "command") fail(`\`${ev}\` hook entry must have type "command" (got ${JSON.stringify(entry?.type)})`);
      if (typeof entry.command !== "string" || !entry.command) fail(`\`${ev}\` hook entry has no command string`);
      if (entry.command.includes("\\")) {
        fail(`\`${ev}\` hook command contains a backslash (${entry.command}) — CC wraps hooks in bash, which eats it, and the hook then silently never fires`);
      }
      if (typeof entry.timeout !== "number" || entry.timeout <= 0) fail(`\`${ev}\` hook entry needs a positive numeric timeout`);
      if ("if" in entry) {
        if (Array.isArray(entry.if)) {
          fail(`array-valued \`if\` (${JSON.stringify(entry.if)}) — on CC 2.1.220 this INVALIDATES THE ENTIRE SETTINGS FILE: every hook stops firing, with nothing reported anywhere (probe P4c)`);
        }
        if (typeof entry.if !== "string") fail(`\`if\` must be a string (got ${typeof entry.if})`);
        if (entry.if.includes("|")) {
          fail(`pipe-joined \`if\` (${entry.if}) — parses, but matches nothing: the hook looks registered and never runs (probe P4c)`);
        }
      }
    }
  }

  // --- PostToolUse: exactly one entry per prefix, each with its own single rule ----------------
  const postEntries = hooks.PostToolUse[0].hooks;
  const seen = postEntries.map((e) => e.if);
  if (seen.some((v) => v === undefined)) {
    fail(`every PostToolUse entry needs its own \`if\` rule — an unpredicated entry makes the whole allowlist moot (entries: ${JSON.stringify(seen)})`);
  }
  if (seen.length !== prefixes.length || seen.some((v, i) => v !== prefixes[i])) {
    fail(`PostToolUse entries must be exactly ${JSON.stringify(prefixes)} in order, one rule each (got ${JSON.stringify(seen)})`);
  }
  if (new Set(seen).size !== seen.length) fail(`duplicate \`if\` rule among PostToolUse entries: ${JSON.stringify(seen)}`);

  // --- PostToolUseFailure: no predicate, or failure telemetry goes incomplete ------------------
  const failEntries = hooks.PostToolUseFailure[0].hooks;
  if (failEntries.length !== 1) fail(`PostToolUseFailure must have exactly one entry (got ${failEntries.length})`);
  if ("if" in failEntries[0]) {
    fail(`PostToolUseFailure must register WITHOUT an \`if\` — a predicate there silently drops failure records for every unlisted command`);
  }

  return settings;
}

/// Assert the MCP config is the shape the model will actually see.
export function assertMcpShape(config) {
  const fail = (msg) => {
    throw new RegistrationError(`mcp config rejected: ${msg}`);
  };
  const servers = config?.mcpServers;
  if (!servers || typeof servers !== "object") fail("no `mcpServers` object");
  const names = Object.keys(servers);
  if (names.length !== 1 || names[0] !== MCP_SERVER_NAME) {
    fail(`expected exactly one server named "${MCP_SERVER_NAME}" (got ${JSON.stringify(names)}) — the tool namespace the model sees is derived from this name`);
  }
  const s = servers[MCP_SERVER_NAME];
  if (typeof s.command !== "string" || !s.command) fail("server has no command");
  // The MCP server is spawned by CC directly (not through bash), so a backslash path is fine
  // here — unlike the hook command. Checking for one anyway would be cargo-culting the hook rule.
  if (!s.env || typeof s.env.MANIFOLD_HOME !== "string" || !s.env.MANIFOLD_HOME) {
    fail("server env must set MANIFOLD_HOME — without it the recovery server reads the OWNER'S REAL STORE instead of the benchmark's scratch store");
  }
  return config;
}

/// Write the asserted registration into a scratch Claude Code project directory.
///
/// Returns the paths written. Nothing outside `projectDir` is touched: no `~/.claude/settings.json`,
/// no `~/.claude.json`, no `claude mcp add`.
export function writeRegistration(projectDir, { mfdPath, mfdMcpPath, manifoldHome, prefixes = PREFIX_ALLOWLIST }) {
  const settings = assertProductionShape(buildHookSettings({ mfdPath, prefixes }), { prefixes });
  const mcp = assertMcpShape(buildMcpConfig({ mfdMcpPath, manifoldHome }));

  const claudeDir = join(projectDir, ".claude");
  mkdirSync(claudeDir, { recursive: true });
  const settingsPath = join(claudeDir, "settings.json");
  const mcpPath = join(projectDir, "manifold-mcp.json");

  // BOM-less UTF-8. PowerShell's `Out-File -Encoding utf8` emits a BOM and a settings file nobody
  // can be sure CC parses is not a control, it is a confound — the 1.0 probe runner hit this and
  // works around it the same way. Node's writeFileSync is already BOM-less; noted so a future
  // edit does not "helpfully" add one.
  writeFileSync(settingsPath, JSON.stringify(settings, null, 2) + "\n", "utf8");
  writeFileSync(mcpPath, JSON.stringify(mcp, null, 2) + "\n", "utf8");
  return { settingsPath, mcpPath, settings, mcp };
}

export { RegistrationError };
