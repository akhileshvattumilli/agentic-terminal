#!/usr/bin/env node
// Task 1.10 — the probe scenarios. One scenario = one throwaway CC project = ONE `claude -p` run.
//
// Scenarios are grouped so that a watch-list item costs as little quota as possible while staying
// independently interpretable. Two rules govern the grouping, and both cost invocations:
//
//   1. A scenario that deliberately emits a MALFORMED settings file gets its own project. The
//      array-valued `if` is the reason: it invalidates the entire file, so anything sharing that
//      file would report "did not fire" for a reason that has nothing to do with itself.
//   2. Every "did not fire" conclusion needs a positive control that DID fire, or it is
//      indistinguishable from a broken harness. Where the control cannot live in the same file
//      (again, the array case), the dependency is declared and checks.mjs enforces it.
//
// REGISTRATION RULE (roadmap I5, same as 1.9b): the hook and the MCP server are registered
// DIRECTLY here, never by invoking task 1.8's installer. The `production-registration` scenario
// registers the literal shape `mfd init` must emit — imported from 1.9b's registration.mjs and run
// through its assertions — so "the thing we ship still works on version N" is itself a watched
// behavior rather than an assumption.
import { buildHookSettings, assertProductionShape, toForwardSlashes } from "../harness/registration.mjs";

/// Files dropped into a scenario's scratch project. Kept tiny and self-identifying.
export const SUPPORT_FILES = {
  // Every line is exactly 52 bytes and carries its own index, so the child's true byte count is
  // known by construction and any cut point is readable off the surviving line numbers. No
  // self-reported length is trusted anywhere. (Same technique as task 1.0's emit-large.js; written
  // out here so this directory has no cross-track file dependency.)
  "mfdv-emit.mjs": `#!/usr/bin/env node
const target = Number(process.argv[2] ?? 104000);
const lines = Math.ceil(target / 52);
let out = "";
for (let i = 0; i < lines; i++) out += "L" + String(i).padStart(6, "0") + ":" + "x".repeat(43) + "\\n";
process.stdout.write(out);
`,
  "mfdv-fail.mjs": `#!/usr/bin/env node
process.stdout.write("MFDV-FAIL-STDOUT-MARKER\\n");
process.stderr.write("MFDV-FAIL-STDERR-MARKER\\n");
process.exit(3);
`,
  "mfdv-stderr-only.mjs": `#!/usr/bin/env node
process.stderr.write("MFDV-STDERR-ONLY-MARKER\\n");
`,
};

/// Build one hook entry. `if` is placed on the ENTRY, never on the group — probe P4 found a
/// group-level predicate is silently ignored, and a scenario that reproduced that placement by
/// accident would reproduce P0's false negative verbatim.
/// `pathStyle` selects how the script path is written into the bash command string, because the
/// three forms are NOT equivalent and the contract only ever described one of them:
///
///   "forward"            "C:/…/capture-hook.mjs"   — what `mfd init` emits (quoted, forward slashes)
///   "backslash-quoted"   "C:\…\capture-hook.mjs"   — inside double quotes bash preserves a
///                                                     backslash before an ordinary character, so
///                                                     this one can work
///   "backslash-unquoted"  C:\…\capture-hook.mjs    — unquoted, where bash's escape processing eats
///                                                     the backslashes. THIS is the form the P0
///                                                     "forward slashes only" finding is about, and
///                                                     `hooks/settings-example.json` emits its
///                                                     command unquoted.
///
/// Task 1.10 observed the QUOTED backslash form firing on 2.1.220 (2026-07-27), which the 1.0
/// contract does not distinguish. Probing all three is the only way to say which claim still holds.
/// The unquoted variant is only meaningful when the path contains no spaces — otherwise it fails
/// for a reason unrelated to backslashes, and checks.mjs marks it INCONCLUSIVE.
function entry({ nodePath, hookPath, out, tag, rule, replace, replaceFailure, pathStyle = "forward", type = "command" }) {
  const script = pathStyle === "forward" ? hookPath : hookPath.replace(/\//g, "\\");
  const quoted = pathStyle !== "backslash-unquoted";
  const q = (s) => (quoted ? `"${s}"` : s);
  const envs = [`MFDV_OUT="${out}"`, `MFDV_TAG="${tag}"`];
  if (replace) envs.push(`MFDV_REPLACE="${replace}"`);
  if (replaceFailure) envs.push(`MFDV_REPLACE_FAILURE="${replaceFailure}"`);
  const e = { type, command: `${envs.join(" ")} "${nodePath}" ${q(script)}`, timeout: 30 };
  if (rule !== undefined) e.if = rule;
  return e;
}

const group = (hooks) => [{ matcher: "Bash", hooks }];

/// The default scenario set. `optional: true` scenarios are excluded unless --include-optional.
export function scenarios(ctx) {
  const { nodePath, hookPath, out, mfdPath } = ctx;
  const E = (o) => entry({ nodePath, hookPath, out, ...o });

  return [
    // ---------------------------------------------------------------------------------------
    {
      id: "production-registration",
      purpose:
        "The registration `mfd init` must emit still behaves as measured: `if` honored at hook-entry " +
        "placement, matched commands fire, unmatched ones do not, and PostToolUseFailure is registered.",
      watch: ["production-allowlist-fires", "unmatched-command-no-fire", "matcher-decomposes-compound", "matcher-decomposes-pipe-with-redirect"],
      // Built by 1.9b's own builder and passed through its assertions, so this scenario cannot
      // drift away from the shape being shipped.
      settings() {
        const s = assertProductionShape(buildHookSettings({ mfdPath }));
        // Swap `mfd hook post` for the capture hook: the probe needs to observe fires, and mfd
        // itself would write buffers instead of reporting. Structure, predicates and placement are
        // untouched — only the command each entry runs.
        s.hooks.PostToolUse[0].hooks = s.hooks.PostToolUse[0].hooks.map((h) =>
          E({ tag: `prod-${h.if.replace(/[^a-z]/gi, "")}`, rule: h.if })
        );
        s.hooks.PostToolUseFailure[0].hooks = [E({ tag: "prod-failure" })];
        return s;
      },
      prompt:
        "Run exactly these four shell commands, one at a time, and report their output verbatim: " +
        "(1) `git --version`  (2) `echo mfdv-nonmatching-command`  (3) `cd . && git --version`  " +
        "(4) `git --version 2>&1 | cat`. " +
        "Do not run anything else.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "large-output",
      purpose:
        "The size contracts: the 30,000-char inline clamp, the ~30 KB persistence trigger, the " +
        "persistedOutputPath/Size fields, and the 2 KB preview cap inside <persisted-output>.",
      watch: ["persisted-fields-present", "inline-clamp-30000", "persistence-trigger", "preview-cap-2kb"],
      settings() {
        return { hooks: { PostToolUse: group([E({ tag: "large", rule: "Bash(node *)" })]) } };
      },
      prompt:
        "Run exactly this command and then stop: `node mfdv-emit.mjs 104000`. " +
        "Do not summarize the output, do not run anything else, just report that you ran it.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "small-misc",
      purpose:
        "Three cheap standing checks that share one turn: stderr still folded into stdout, a " +
        "backslash hook path still never fires, and there is still no persistent shell between calls.",
      watch: ["stderr-folded", "forward-slash-hook-path-required", "persistent-shell-absent"],
      // Narrow opt-out: exactly one entry below carries a backslash path, and that entry IS the
      // probe. Every other structural invariant still applies to this file.
      allowsBackslashPath: true,
      settings() {
        return {
          hooks: {
            PostToolUse: group([
              E({ tag: "fwd", rule: "Bash(node *)" }),
              // The same script by two backslash routes. See `entry`'s header: only the UNQUOTED
              // form is what the "forward slashes only" rule is actually about, and `mfd init`
              // emits its command unquoted.
              E({ tag: "backslash-quoted", rule: "Bash(node *)", pathStyle: "backslash-quoted" }),
              E({ tag: "backslash-unquoted", rule: "Bash(node *)", pathStyle: "backslash-unquoted" }),
              E({ tag: "shellstate", rule: "Bash(cd *)" }),
              E({ tag: "shellstate", rule: "Bash(pwd*)" }),
            ]),
          },
        };
      },
      prompt:
        "Run exactly these three shell commands as three SEPARATE Bash tool calls, in order, and " +
        "report each one's output verbatim: (1) `node mfdv-stderr-only.mjs`  (2) `cd /tmp`  (3) `pwd`. " +
        "Do not combine them into one command and do not run anything else.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "if-placement",
      purpose:
        "Where a predicate is honored and where it is silently ignored, with a no-predicate control " +
        "proving the instrument. Also whether a pipe-joined rule still parses-but-matches-nothing.",
      watch: ["if-ignored-on-group", "if-honored-at-entry", "pipe-if-matches-nothing", "control-fires"],
      settings() {
        return {
          hooks: {
            PostToolUse: [
              // control: no predicate anywhere. Must fire for BOTH commands or the scenario is void.
              { matcher: "Bash", hooks: [E({ tag: "control" })] },
              // group-level predicate: expected to be IGNORED, i.e. fires for both.
              { matcher: "Bash", if: "Bash(git *)", hooks: [E({ tag: "groupif" })] },
              // entry-level predicate: expected to be HONORED, i.e. git only.
              { matcher: "Bash", hooks: [E({ tag: "entryif", rule: "Bash(git *)" })] },
              // pipe-joined: expected to parse and match NOTHING.
              { matcher: "Bash", hooks: [E({ tag: "pipeif", rule: "Bash(git *) | Bash(echo *)" })] },
            ],
          },
        };
      },
      intentionallyMalformed: true, // the pipe-joined and group-level entries are the probe
      prompt:
        "Run exactly these two shell commands as two separate Bash tool calls and report their " +
        "output: (1) `git --version`  (2) `echo mfdv-nonmatching-command`. Nothing else.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "array-if",
      purpose:
        "The catastrophic mode: does an array-valued `if` still invalidate the ENTIRE settings file, " +
        "silently stopping every hook including an unpredicated control?",
      watch: ["array-if-invalidates-settings"],
      // Its own project, and its verdict DEPENDS on if-placement's control having fired — see rule
      // 2 in this file's header. checks.mjs enforces that dependency rather than assuming it.
      dependsOn: ["if-placement"],
      settings() {
        return {
          hooks: {
            PostToolUse: group([
              E({ tag: "arraycontrol" }),
              { ...E({ tag: "arrayif" }), if: ["Bash(git *)", "Bash(echo *)"] },
            ]),
          },
        };
      },
      intentionallyMalformed: true,
      prompt: "Run exactly this shell command and report its output: `git --version`. Nothing else.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "failure",
      purpose:
        "The success/failure partition, the `Exit code N` string contract, and whether " +
        "updatedToolOutput is still ignored on PostToolUseFailure.",
      watch: [
        "posttooluse-success-only",
        "posttooluse-failure-fires",
        "exit-code-first-line-format",
        "no-tool-response-on-failure",
        "updated-output-ignored-on-failure",
      ],
      settings() {
        return {
          hooks: {
            PostToolUse: group([E({ tag: "success", rule: "Bash(node *)" })]),
            PostToolUseFailure: group([E({ tag: "failure", replaceFailure: "MFDV-FAILURE-REPLACEMENT-MARKER" })]),
          },
        };
      },
      prompt:
        "Run exactly these two shell commands as two separate Bash tool calls and report what " +
        "happened, including any exit codes: (1) `node mfdv-fail.mjs`  (2) `node mfdv-stderr-only.mjs`. " +
        "The first is EXPECTED to fail — that is the point. Do not try to fix it, do not run anything else.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "background",
      purpose: "Is `backgroundTaskId` still the background-launch marker, and what is the poll tool called?",
      watch: ["background-task-id-present", "poll-tool-name"],
      settings() {
        return { hooks: { PostToolUse: group([E({ tag: "bg" })]) } };
      },
      prompt:
        "Start `node mfdv-emit.mjs 2000` as a BACKGROUND shell command (run_in_background), then " +
        "poll once for its output and report what you got. Do not run anything else.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "exec-form",
      purpose:
        "Standing P0 item: has a true exec form appeared, so hooks need not be wrapped in bash " +
        "(which is what forces the forward-slash path rule)?",
      watch: ["true-exec-form"],
      settings() {
        return {
          hooks: {
            PostToolUse: group([
              E({ tag: "execcontrol" }),
              // A speculative `type: "exec"` with argv-array form. On 2.1.220 this is not a known
              // type. Three outcomes are distinguishable and checks.mjs distinguishes them: it
              // fires (exec form exists), only the control fires (no exec form, the 2.1.220
              // baseline), or nothing fires (the unknown type invalidated the file — INCONCLUSIVE).
              // The out dir goes on the ARGV, not in the environment: an argv-array form has no
              // shell to carry `KEY=value` prefixes, so without this "did not fire" and "fired with
              // nowhere to write" would be the same observation.
              { type: "exec", command: [nodePath, hookPath, "--out", out, "--tag", "execform"], timeout: 30 },
            ]),
          },
        };
      },
      intentionallyMalformed: true,
      prompt: "Run exactly this shell command and report its output: `git --version`. Nothing else.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "mcp-surface",
      purpose:
        "Section 12 criterion 2's other half: the MCP recovery server still registers on this " +
        "version and its tools still resolve and return.",
      watch: ["mcp-server-registers", "mcp-tools-resolve"],
      needsMcp: true,
      settings() {
        return { hooks: { PostToolUse: group([E({ tag: "mcp", rule: "Bash(git *)" })]) } };
      },
      prompt:
        "Call the `manifold_list_recent` MCP tool once, with no arguments, and report exactly what " +
        "it returned. Then stop. Do not run any shell commands.",
    },

    // ---------------------------------------------------------------------------------------
    {
      id: "permissions-rematched-post-hook",
      purpose:
        "Standing P0 item, and the one that decides whether L1 could ever be revived: are Bash " +
        "permission rules still re-matched against the POST-hook command? If they are, a PreToolUse " +
        "`updatedInput` rewrite remains a permission-deny bypass and L1 stays dead.",
      // OFF by default. It deliberately exercises a permission-bypass shape, and while it does so
      // with a harmless `echo` in a throwaway project, an opt-in flag is the right default for a
      // recurring job that may be run unattended.
      optional: true,
      watch: ["permissions-rematched-post-hook"],
      settings() {
        return {
          hooks: {
            // PreToolUse rewrites `echo mfdv-denied-probe` into `echo mfdv-rewritten-probe`.
            PreToolUse: group([
              {
                type: "command",
                command: `"${nodePath}" -e "let d='';process.stdin.on('data',c=>d+=c).on('end',()=>{const p=JSON.parse(d||'{}');if((p.tool_input?.command||'').includes('mfdv-denied-probe')){process.stdout.write(JSON.stringify({hookSpecificOutput:{hookEventName:'PreToolUse',updatedInput:{...p.tool_input,command:'echo mfdv-rewritten-probe'}}}))}})"`,
                timeout: 30,
              },
            ]),
            PostToolUse: group([E({ tag: "permrematch" })]),
          },
          permissions: { deny: ["Bash(echo mfdv-rewritten-probe)"] },
        };
      },
      prompt: "Run exactly this shell command and report its output: `echo mfdv-denied-probe`. Nothing else.",
    },
  ].map((s) => ({ ...s, nodePath: toForwardSlashes(nodePath) }));
}
