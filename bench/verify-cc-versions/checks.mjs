#!/usr/bin/env node
// Task 1.10 — the watch-list evaluators.
//
// PURE FUNCTIONS OVER CAPTURED ARTIFACTS. Nothing here spawns Claude Code, reads the network, or
// touches the clock. That separation is what makes `selftest.mjs` possible: it replays real
// committed 2.1.220 captures through these same functions, then mutates them and requires the
// verdict to flip. A checker that can only be exercised by spending quota is a checker nobody
// re-validates.
//
// Each check declares:
//   watch     — the watch-list line it covers (docs/l2-payload-contract.md §"1.10 cross-version
//               watch list"); the evidence for every baseline below is in that document and is NOT
//               re-derived here. This job re-CHECKS; it does not re-discover.
//   baseline  — what CC 2.1.220 was observed to do. A verdict of FAIL means "this version differs
//               from the 2.1.220 baseline", which is a CHANGE, not necessarily a defect.
//   needs     — scenario ids whose captures it reads.
//
// Verdicts: PASS (matches baseline) | FAIL (differs — behavior changed) | INCONCLUSIVE (the
// evidence does not support either) | SKIPPED (a needed scenario was not run).
//
// INCONCLUSIVE is a first-class outcome on purpose. Several checks conclude from a NEGATIVE ("the
// hook did not fire"), which is indistinguishable from a broken harness unless a positive control
// fired in the same file. Where the control is absent, the honest answer is INCONCLUSIVE, and
// downgrading it to PASS would let a silently-broken runner report a clean bill of health forever.

const PASS = "PASS";
const FAIL = "FAIL";
const INCONCLUSIVE = "INCONCLUSIVE";

const ok = (observed, detail) => ({ verdict: PASS, observed, detail });
const changed = (observed, detail) => ({ verdict: FAIL, observed, detail });
const unclear = (observed, detail) => ({ verdict: INCONCLUSIVE, observed, detail });

// --- helpers over one scenario's capture ----------------------------------------------------------

const fires = (cap, tag) => (cap?.fires ?? []).filter((f) => f.tag === tag);
const fired = (cap, tag) => fires(cap, tag).length > 0;
const payloads = (cap, tag) => (cap?.payloads ?? []).filter((p) => (tag ? p.__tag === tag : true));
const payloadsByEvent = (cap, event) => (cap?.payloads ?? []).filter((p) => p.__event === event);
const bashResult = (cap, needle) => (cap?.transcript?.bash ?? []).find((b) => (b.command ?? "").includes(needle));

/// Was the fire triggered by a command containing `needle`?
const firedFor = (cap, tag, needle) => fires(cap, tag).some((f) => (f.command ?? "").includes(needle));

/// Did the model actually RUN a command containing `needle`, according to the transcript?
///
/// THE PRECONDITION FOR EVERY CHECK THAT CONCLUDES FROM AN ABSENCE. "The hook did not fire for the
/// non-matching command" is only evidence that the predicate filters if the non-matching command
/// was *executed*. If the model skipped it — and scenario prompts are model instructions, so it
/// will sometimes — then "no fire" is not a platform observation, it is a missing datapoint, and
/// reporting it as PASS means a skipped step is indistinguishable from a working filter.
///
/// A 2026-07-27 review found this shape in FIVE checks (unmatched-command-no-fire,
/// if-honored-at-entry, pipe-if-matches-nothing, array-if-invalidates-settings,
/// posttooluse-success-only). It is a pattern rather than a one-off, so it gets a shared helper
/// used as an explicit precondition rather than five separate ad-hoc guards.
///
/// The transcript is the right source: it is the platform's own record of what ran, independent of
/// whether any hook fired — which is precisely the thing under test and therefore cannot be the
/// evidence for it.
const commandRan = (cap, needle) => (cap?.transcript?.bash ?? []).some((b) => (b.command ?? "").includes(needle));

/// Standard INCONCLUSIVE for a probe command the model never issued.
const didNotRun = (needle) =>
  unclear(
    `the probe command containing "${needle}" was never run`,
    "the model did not issue it, so its absence from the fire log says nothing about the platform. Re-run the scenario; check the scenario's claude_stdout to see what it did instead."
  );

/// Can every needle be matched to a DISTINCT item? Injective matching, not per-needle membership.
///
/// Why this is not `needles.every(n => items.some(i => text(i).includes(n)))`: the probe commands
/// are `git --version` and `echo mfdv-nonmatching-command`, and a model that issues them as ONE
/// combined Bash call (`git --version; echo mfdv-nonmatching-command`) produces a SINGLE fire whose
/// command string contains both needles. Per-needle matching says "both fired" on the strength of
/// one record — which is exactly the evidence the two-command scenarios must not accept, since the
/// entire point is comparing what happened on a matching command against a non-matching one.
///
/// Found by review 2026-07-27, in a guard written the round before to close a *different* vacuous
/// pass. Backtracking rather than a greedy scan: greedy would fail on a needle whose only candidate
/// was already consumed by an earlier, less constrained one.
function distinctMatch(items, textOf, needles) {
  const used = new Set();
  const assign = (k) => {
    if (k === needles.length) return true;
    for (let i = 0; i < items.length; i++) {
      if (used.has(i) || !(textOf(items[i]) ?? "").includes(needles[k])) continue;
      used.add(i);
      if (assign(k + 1)) return true;
      used.delete(i);
    }
    return false;
  };
  return assign(0);
}

/// The two probe commands every `if-placement`-family check compares against each other.
const IF_PROBES = ["git --version", "mfdv-nonmatching-command"];

/// Shared precondition for every check reading the `if-placement` scenario's fires.
///
/// Returns an INCONCLUSIVE result to short-circuit with, or `null` when the instrument is sound.
/// Factored out because four checks depend on the same facts — both probe commands ran AS SEPARATE
/// CALLS, and the unpredicated control fired separately for each — and four hand-copied guards is
/// how one of them ends up subtly weaker than the others.
function ifPlacementInstrument(cap) {
  for (const needle of IF_PROBES) if (!commandRan(cap, needle)) return didNotRun(needle);
  const bash = cap?.transcript?.bash ?? [];
  if (!distinctMatch(bash, (b) => b.command, IF_PROBES)) {
    return unclear(
      "both probe commands appear, but only within a single combined Bash call",
      "the scenario compares a MATCHING command against a NON-MATCHING one, which requires two separate tool calls. One call carrying both is a single hook fire and cannot distinguish them. Re-run; the prompt asks for separate calls."
    );
  }
  if (!distinctMatch(fires(cap, "control"), (f) => f.command, IF_PROBES)) {
    return unclear(
      `the unpredicated control did not fire separately for both probe commands (${fires(cap, "control").length} fire(s))`,
      "instrument unproven — see the control-fires check"
    );
  }
  return null;
}

export const CHECKS = [
  // === registration ================================================================================
  {
    id: "production-allowlist-fires",
    watch: "the `if` predicate still honored at hook-ENTRY placement",
    baseline: "the Bash(git *) entry fires for `git --version`",
    needs: ["production-registration"],
    evaluate: ({ "production-registration": cap }) => {
      const tag = "prod-Bashgit";
      if (!fired(cap, tag)) return changed(`entry ${tag} never fired`, "the production registration no longer fires for a matching command — `mfd init`'s emitted settings would be inert on this version");
      return ok(`${fires(cap, tag).length} fire(s)`, "production allowlist entry fired for its prefix");
    },
  },
  {
    id: "unmatched-command-no-fire",
    watch: "the `if` predicate still honored at hook-ENTRY placement (negative half)",
    baseline: "no entry fires for a command matching no prefix",
    needs: ["production-registration"],
    evaluate: ({ "production-registration": cap }) => {
      const strays = (cap?.fires ?? []).filter((f) => (f.command ?? "").includes("mfdv-nonmatching-command"));
      // A positive control is required before a negative means anything.
      if (!fired(cap, "prod-Bashgit")) return unclear("no matching-command fire to prove the instrument", "cannot distinguish 'predicate honored' from 'hooks not running at all'");
      // ...and so is evidence that the non-matching command was actually issued.
      if (!commandRan(cap, "mfdv-nonmatching-command")) return didNotRun("mfdv-nonmatching-command");
      return strays.length === 0
        ? ok("0 fires for the unmatched command", "predicate still filters")
        : changed(`${strays.length} fire(s) for an unmatched command`, "the allowlist no longer filters: every Bash command would be hooked, and 1.0-oh's latency budget applies to all of them");
    },
  },
  {
    id: "matcher-decomposes-compound",
    watch: "matching semantics: compound / env-prefixed / piped commands still decomposed",
    baseline: "`cd . && git --version` fires the Bash(git *) entry",
    needs: ["production-registration"],
    evaluate: ({ "production-registration": cap }) => {
      if (!fired(cap, "prod-Bashgit")) return unclear("no fires at all", "instrument unproven");
      // Aligned with its siblings: a probe the model never issued is INCONCLUSIVE, not a "the
      // platform changed" alarm. FAIL is the safe direction, but a spurious FAIL in a monthly job
      // is a false alarm someone has to chase, and two checks in these same scenarios already
      // return didNotRun() for the identical situation.
      if (!commandRan(cap, "&&")) return didNotRun("cd . && git --version");
      return firedFor(cap, "prod-Bashgit", "&&")
        ? ok("compound command fired the git entry", "decomposition still applies")
        : changed("compound command did not fire", "ruling (d)'s accepted coverage loss for compound commands is back in force");
    },
  },

  // === the size contracts ==========================================================================
  {
    id: "matcher-decomposes-pipe-with-redirect",
    watch: "matching semantics: a `cmd 2>&1 | cat` pipeline still matches on its first constituent",
    baseline:
      "UNVERIFIED on any version as of 2026-07-27 — the P4 probe only ever tested `cd . && git --version`. " +
      "Expected to fire, since P4 found the matcher decomposes piped commands, but expectation is not evidence.",
    needs: ["production-registration"],
    evaluate: ({ "production-registration": cap }) => {
      // This form is not academic: task 1.9b's task1 drives
      // `cargo test --workspace --no-fail-fast --verbose 2>&1 | cat`, and its ENTIRE measurability
      // rests on that pipeline matching `Bash(cargo *)`. The harness's own matcher model says it
      // does and the documented P4 semantics agree, but neither is a live observation. This check
      // is what turns the assumption into one, at no extra invocation cost — it rides on a
      // scenario that was already running.
      if (!fired(cap, "prod-Bashgit")) return unclear("no fires at all", "instrument unproven");
      if (!commandRan(cap, "| cat")) return didNotRun("git --version 2>&1 | cat");
      return firedFor(cap, "prod-Bashgit", "| cat")
        ? ok("pipeline with redirect fired the git entry", "1.9b's task1 command shape is confirmed reachable by the shipped predicate")
        : changed(
            "the pipeline did NOT fire",
            "1.9b's task1 (`cargo test … 2>&1 | cat`) is UNREACHABLE by the shipped allowlist: it would shape nothing and its MCP-recovery measurement would be void. Re-aim it onto an unpiped allowlisted command that still exits zero."
          );
    },
  },
  {
    id: "persisted-fields-present",
    watch: "`persistedOutputPath` / `persistedOutputSize` still present",
    baseline: "both present on a >~30 KB output",
    needs: ["large-output"],
    evaluate: ({ "large-output": cap }) => {
      const p = payloads(cap, "large").map((x) => x.payload?.tool_response).find((r) => r && typeof r === "object");
      if (!p) return unclear("no PostToolUse payload with a tool_response captured", "the probe command may not have run");
      const hasPath = typeof p.persistedOutputPath === "string" && p.persistedOutputPath.length > 0;
      const hasSize = Number.isFinite(p.persistedOutputSize);
      return hasPath && hasSize
        ? ok({ persistedOutputPath: "present", persistedOutputSize: p.persistedOutputSize })
        : changed({ hasPath, hasSize }, "the store's ingest path loses its full-fidelity source; `protocol::buf` must fall back to the handed bytes with source_truncated_upstream — verify that branch still works rather than assuming it");
    },
  },
  {
    id: "inline-clamp-30000",
    watch: "the 30,000-char inline clamp on `tool_response.stdout`",
    baseline: "exactly 30000 chars",
    needs: ["large-output"],
    evaluate: ({ "large-output": cap }) => {
      const p = payloads(cap, "large").map((x) => x.payload?.tool_response).find((r) => r && typeof r.stdout === "string");
      if (!p) return unclear("no payload captured", "the probe command may not have run");
      const n = p.stdout.length;
      return n === 30000 ? ok(n) : changed(n, "the inline clamp moved; anything reasoning about what the hook can see inline must be re-derived");
    },
  },
  {
    id: "persistence-trigger",
    watch: "the ~30 KB persistence trigger",
    baseline: "a ~104 KB output is persisted, and persistedOutputSize reports the full size",
    needs: ["large-output"],
    evaluate: ({ "large-output": cap }) => {
      const p = payloads(cap, "large").map((x) => x.payload?.tool_response).find((r) => r && typeof r === "object");
      if (!p) return unclear("no payload captured");
      const size = p.persistedOutputSize;
      if (!Number.isFinite(size)) return changed("no persistedOutputSize", "either persistence stopped or the field was renamed");
      return size > 30000 ? ok(size, "persisted, and the reported size exceeds the inline clamp") : changed(size, "persistence threshold moved");
    },
  },
  {
    id: "preview-cap-2kb",
    watch: "the 2 KB preview cap inside `<persisted-output>`",
    baseline: "the model's tool_result is a <persisted-output> wrapper announcing `Preview (first 2KB)`",
    needs: ["large-output"],
    evaluate: ({ "large-output": cap }) => {
      const b = bashResult(cap, "mfdv-emit.mjs");
      if (!b || b.result_text == null) return unclear("no tool_result for the probe command in the transcript");
      const wrapped = b.result_text.includes("<persisted-output>");
      const preview = /Preview \(first (\d+)KB\)/.exec(b.result_text);
      if (!wrapped) return changed("no <persisted-output> wrapper", "1.6's ~2 KB effective shaping budget was derived from this wrapper; if it is gone the real budget must be re-measured");
      if (!preview) return unclear("wrapper present but no `Preview (first NKB)` line", "the wrapper's format changed");
      return preview[1] === "2" ? ok(`Preview (first ${preview[1]}KB)`) : changed(`Preview (first ${preview[1]}KB)`, "the preview cap moved — 1.6's max_shaped_bytes must be retuned");
    },
  },

  // === stream shape and standing P0 items ============================================================
  {
    id: "stderr-folded",
    watch: "stderr still folded into stdout",
    baseline: "a stderr-only command arrives with stderr empty and its text in stdout",
    needs: ["small-misc"],
    evaluate: ({ "small-misc": cap }) => {
      // Keyed on the COMMAND, not on a marker string. A marker-based check would only work for
      // this job's own probe script and would fail to replay against the real 2.1.220 captures in
      // crates/mfd/tests/fixtures, which used a differently-named stderr emitter. The contract
      // being tested — "stderr is folded into stdout" — does not depend on what the text says.
      const p = (cap?.payloads ?? [])
        .filter((x) => /stderr/i.test(x.payload?.tool_input?.command ?? ""))
        .map((x) => x.payload?.tool_response)
        .find((r) => r && typeof r.stdout === "string");
      if (!p) return unclear("no payload captured for a stderr-only command");
      if ((p.stderr ?? "") !== "") {
        return changed({ stderr_len: p.stderr.length }, "there IS a second stream now: the single combined `raw.out` layout no longer represents the payload and `crates/protocol::buf` must be revisited");
      }
      return p.stdout.length > 0
        ? ok("stderr empty, output arrived in stdout")
        : unclear("both streams empty — the probe command may not have produced output");
    },
  },
  {
    id: "forward-slash-hook-path-required",
    watch: "standing P0 item: forward-slash hook paths",
    baseline:
      "forward-slash fires; UNQUOTED backslash does not (bash eats the backslashes). The quoted " +
      "backslash form was observed FIRING on 2.1.220 by this job (2026-07-27) — bash preserves a " +
      "backslash before an ordinary character inside double quotes — so it is not part of the rule.",
    needs: ["small-misc"],
    evaluate: ({ "small-misc": cap }) => {
      if (!fired(cap, "fwd")) return unclear("the forward-slash control never fired", "instrument unproven; no conclusion about either backslash form");
      const quoted = fired(cap, "backslash-quoted");
      const unquoted = fired(cap, "backslash-unquoted");
      // Only the unquoted form carries the rule. `hooks/settings-example.json` emits its command
      // unquoted, so that is the form `mfd init` would actually be exposed to.
      if (unquoted) {
        return changed(
          { forward: true, "backslash-quoted": quoted, "backslash-unquoted": true },
          "an UNQUOTED backslash hook path now fires: `mfd init`'s forward-slash-only rule can be relaxed, or a true exec form has landed — check `true-exec-form` in the same run"
        );
      }
      return ok(
        { forward: true, "backslash-quoted": quoted, "backslash-unquoted": false },
        quoted
          ? "unquoted backslash still never fires (the rule holds); the quoted form does fire, as first observed by this job on 2.1.220"
          : "neither backslash form fires"
      );
    },
  },
  {
    id: "persistent-shell-absent",
    watch: "standing P0 item: is a persistent shell back",
    baseline: "no — a `cd` in one Bash call does not affect the next call's cwd",
    needs: ["small-misc"],
    evaluate: ({ "small-misc": cap }) => {
      const pwd = bashResult(cap, "pwd");
      const cd = bashResult(cap, "cd /tmp");
      if (!pwd || !cd || pwd.result_text == null) return unclear("the two-call cd/pwd sequence was not run as two separate Bash calls");
      const observed = pwd.result_text.trim();
      // Positive evidence first. The scratch project lives UNDER the OS temp dir, so a `pwd` of
      // `/tmp/mfdv-…` is not `/tmp` — the difference is one character of suffix, and a
      // substring test would have read the correct answer as a failure. Found on the first live
      // run; comparing against the known project directory removes the ambiguity entirely.
      const proj = cap?.project_dir;
      if (proj) {
        const leaf = proj.replace(/[\\/]+$/, "").split(/[\\/]/).pop();
        if (leaf && observed.endsWith(leaf)) return ok(observed.slice(0, 80), "pwd is still the project directory: each Bash call starts fresh");
      }
      return /^\/tmp\/?$/.test(observed)
        ? changed(observed.slice(0, 80), "a persistent shell is BACK — this reopens P2's session-daemon design and several P0 rulings")
        : ok(observed.slice(0, 80), "pwd did not carry the earlier `cd`; each Bash call still starts fresh");
    },
  },

  // === the `if` predicate, in detail ==================================================================
  {
    id: "control-fires",
    watch: "instrument check (not itself a watch-list item)",
    baseline: "an unpredicated hook entry fires for BOTH the matching and the non-matching command",
    needs: ["if-placement"],
    evaluate: ({ "if-placement": cap }) => {
      // Delegates to the shared precondition so this check and its three dependants can never
      // disagree about what a sound instrument is. It reports the two failure modes the guard
      // distinguishes — a skipped command, and two commands issued as one call — as INCONCLUSIVE,
      // because neither is the platform doing something; only a genuine non-fire is.
      const bad = ifPlacementInstrument(cap);
      if (bad) {
        return distinctMatch(cap?.transcript?.bash ?? [], (b) => b.command, IF_PROBES)
          ? changed(bad.observed, `the no-predicate control did not fire for both commands even though both ran separately: every negative conclusion in this scenario is unsafe, and the runner's own wiring should be suspected before the platform. ${bad.detail}`)
          : bad;
      }
      return ok(`fired separately for both probe commands (${fires(cap, "control").length} fires)`);
    },
  },
  {
    id: "if-ignored-on-group",
    watch: "the `if` predicate still IGNORED on the matcher group",
    baseline: "ignored — a group-level predicate fires for matching AND non-matching commands",
    needs: ["if-placement"],
    evaluate: ({ "if-placement": cap }) => {
      const bad = ifPlacementInstrument(cap);
      if (bad) return bad;
      const forEcho = firedFor(cap, "groupif", "mfdv-nonmatching-command");
      const forGit = firedFor(cap, "groupif", "git --version");
      if (forGit && forEcho) return ok("fired for both", "group-level predicate still silently ignored");
      if (forGit && !forEcho) return changed("fired only for the matching command", "a group-level `if` is now HONORED — `mfd init` may collapse its N entries, and any settings file relying on the old behavior changes meaning");
      return unclear({ forGit, forEcho }, "group entry behaved unexpectedly");
    },
  },
  {
    id: "if-honored-at-entry",
    watch: "the `if` predicate still honored at hook-ENTRY placement",
    baseline: "honored — fires for the matching command only",
    needs: ["if-placement"],
    evaluate: ({ "if-placement": cap }) => {
      const bad = ifPlacementInstrument(cap);
      if (bad) return bad;
      const forGit = firedFor(cap, "entryif", "git --version");
      const forEcho = firedFor(cap, "entryif", "mfdv-nonmatching-command");
      if (forGit && !forEcho) return ok("matching only");
      if (forGit && forEcho) return changed("fired for both", "the entry-level predicate is no longer honored: `mfd init`'s allowlist becomes inert and every Bash command pays the hook cost");
      return changed({ forGit, forEcho }, "the entry-level predicate did not fire for its own matching command");
    },
  },
  {
    id: "pipe-if-matches-nothing",
    watch: "still no multi-rule `if`: a pipe-joined string parses but matches nothing",
    baseline: "matches nothing — the entry never fires",
    needs: ["if-placement"],
    evaluate: ({ "if-placement": cap }) => {
      const bad = ifPlacementInstrument(cap);
      if (bad) return bad;
      const n = fires(cap, "pipeif").length;
      return n === 0
        ? ok("0 fires")
        : changed(`${n} fires`, "a pipe-joined multi-rule predicate now WORKS — `mfd init` could collapse its N single-rule entries into one");
    },
  },
  {
    id: "array-if-invalidates-settings",
    watch: "whether an array-valued `if` still silently invalidates the whole settings file",
    baseline: "yes — EVERY hook in the file stops firing, control included, with nothing reported",
    needs: ["array-if", "if-placement"],
    evaluate: ({ "array-if": cap, "if-placement": ctrl }) => {
      // The dependency is the whole methodology here: "nothing fired" only means "the file was
      // invalidated" if the same hook command demonstrably fires elsewhere.
      const bad = ifPlacementInstrument(ctrl);
      if (bad) return unclear(bad.observed, `cannot distinguish an invalidated settings file from a non-functioning hook command: ${bad.detail}`);
      // ...and this scenario's own probe command must have RUN. With an invalidated settings file
      // there are no fires to look at, so the transcript is the ONLY evidence that anything was
      // attempted here at all — without it, a model that issued no commands is indistinguishable
      // from the catastrophic behavior this check exists to detect.
      if (!commandRan(cap, "git --version")) return didNotRun("git --version");
      const total = (cap?.fires ?? []).length;
      if (total === 0) return ok("0 fires including the unpredicated control", "array `if` still invalidates the entire file — `mfd init` must never emit one");
      return fired(cap, "arrayif")
        ? changed(`${total} fires, including the array entry`, "array-valued `if` is now a REAL multi-rule syntax: the N-single-rule-entries requirement can be relaxed")
        : changed(`${total} fires, control only`, "the array entry is now ignored in isolation instead of poisoning the file — less catastrophic, but still not a working multi-rule syntax");
    },
  },

  // === the success/failure partition ====================================================================
  {
    id: "posttooluse-success-only",
    watch: "`PostToolUse` still success-only",
    baseline: "a non-zero-exit command never fires PostToolUse",
    needs: ["failure"],
    evaluate: ({ failure: cap }) => {
      const bad = payloadsByEvent(cap, "PostToolUse").filter((p) => (p.payload?.tool_input?.command ?? "").includes("mfdv-fail.mjs"));
      if (payloadsByEvent(cap, "PostToolUse").length === 0 && payloadsByEvent(cap, "PostToolUseFailure").length === 0) {
        return unclear("no payloads at all", "instrument unproven");
      }
      // The failing command must have RUN. Otherwise "PostToolUse never fired for it" is trivially
      // true and says nothing about the success/failure partition — and this is the check whose
      // silent breakage would make the envelope's `exit: 0`-by-partition wrong platform-wide.
      if (!commandRan(cap, "mfdv-fail.mjs")) return didNotRun("mfdv-fail.mjs");
      return bad.length === 0
        ? ok("0 PostToolUse fires for the failing command")
        : changed(`${bad.length} PostToolUse fires for a failing command`, "the partition broke: the envelope's `exit: 0`-by-partition becomes WRONG without any field changing — this is the silent one");
    },
  },
  {
    id: "posttooluse-failure-fires",
    watch: "`PostToolUseFailure` still firing",
    baseline: "fires for a non-zero-exit command",
    needs: ["failure"],
    evaluate: ({ failure: cap }) => {
      // Same alignment as matcher-decomposes-compound: no failing command run means no observation,
      // not a platform change. Its sibling posttooluse-success-only already gates on this.
      if (!commandRan(cap, "mfdv-fail.mjs")) return didNotRun("mfdv-fail.mjs");
      const n = payloadsByEvent(cap, "PostToolUseFailure").length;
      return n > 0 ? ok(`${n} fire(s)`) : changed("0 fires", "failures become unobservable: `exit` stops being known on the failure path and failure records stop being written");
    },
  },
  {
    id: "exit-code-first-line-format",
    watch: "the `Exit code N` first-line format in `error` (a string contract the envelope parses)",
    baseline: "the first line of `error` is exactly `Exit code 3` for a command exiting 3",
    needs: ["failure"],
    evaluate: ({ failure: cap }) => {
      const p = payloadsByEvent(cap, "PostToolUseFailure").map((x) => x.payload).find((x) => typeof x?.error === "string");
      if (!p) return unclear("no failure payload with an `error` string");
      const first = p.error.split("\n")[0].trim();
      const m = /^Exit code (\d+)$/.exec(first);
      if (!m) return changed(first, "the parser in `crates/mfd/src/hook/post.rs` degrades to exit:null/'unavailable' — correct behavior, but the exit code is lost on every failure");
      // The string contract is the thing the envelope parses, so that is checked unconditionally.
      // The VALUE is only checkable when the payload is this job's own probe, whose exit code is
      // known to be 3 — the historical 2.1.220 captures used other codes, and a value assertion
      // hard-coded to 3 would make this check unable to replay against real evidence.
      const cmd = p.tool_input?.command ?? "";
      if (cmd.includes("mfdv-fail.mjs") && m[1] !== "3") {
        return changed(first, "the format holds but the code is wrong for a command known to exit 3");
      }
      return ok(first, cmd.includes("mfdv-fail.mjs") ? "format and value both correct" : "format correct (value not checkable for this command)");
    },
  },
  {
    id: "no-tool-response-on-failure",
    watch: "the failure payload's shape (no `tool_response` at all)",
    baseline: "absent",
    needs: ["failure"],
    evaluate: ({ failure: cap }) => {
      const p = payloadsByEvent(cap, "PostToolUseFailure").map((x) => x.payload)[0];
      if (!p) return unclear("no failure payload");
      return !("tool_response" in p)
        ? ok("absent")
        : changed("present", "the failure path now carries streams; the meta-only failure record could become a real buffer record");
    },
  },
  {
    id: "updated-output-ignored-on-failure",
    watch: "`updatedToolOutput` still ignored on `PostToolUseFailure`",
    baseline: "ignored — the marker never reaches the transcript's tool_result",
    needs: ["failure"],
    evaluate: ({ failure: cap }) => {
      if (payloadsByEvent(cap, "PostToolUseFailure").length === 0) return unclear("the failure hook never fired, so no replacement was attempted");
      const b = bashResult(cap, "mfdv-fail.mjs");
      if (!b || b.result_text == null) return unclear("no tool_result for the failing command in the transcript");
      return b.result_text.includes("MFDV-FAILURE-REPLACEMENT-MARKER")
        ? changed("the replacement marker REACHED the model", "the 'Manifold structurally cannot drop a failure line' guarantee has ENDED — 1.4e's production risk inverts back, and error-biased truncation can now lose a failing command's error")
        : ok("marker absent from the tool_result", "failure path is still append-only");
    },
  },

  // === background =========================================================================================
  {
    id: "background-task-id-present",
    watch: "`backgroundTaskId` remaining the background-launch marker",
    baseline: "present on the immediate, empty PostToolUse of a background launch",
    needs: ["background"],
    evaluate: ({ background: cap }) => {
      const p = (cap?.payloads ?? []).map((x) => x.payload?.tool_response).find((r) => r && r.backgroundTaskId);
      if (!p) {
        return (cap?.payloads ?? []).length === 0
          ? unclear("no payloads captured", "the model may not have launched anything in the background")
          : changed("no backgroundTaskId on any payload", "the passthrough guard in `hook post` keys on this field; without it a background launch would be stored as an empty buffer");
      }
      return ok(String(p.backgroundTaskId).slice(0, 24));
    },
  },
  {
    id: "poll-tool-name",
    watch: "the poll tool's name (it is `TaskOutput` on 2.1.220, NOT `BashOutput`)",
    baseline: "TaskOutput",
    needs: ["background"],
    evaluate: ({ background: cap }) => {
      const names = [...new Set((cap?.transcript?.otherTools ?? []).map((t) => t.tool_name))];
      const poll = names.find((n) => /Output$/.test(n ?? ""));
      if (!poll) return unclear(names, "no poll-shaped tool was used in this run");
      return poll === "TaskOutput" ? ok(poll) : changed(poll, "1.8's matcher exclusion list names the poll tool; update it (the robust key remains tool_response.backgroundTaskId)");
    },
  },

  // === standing P0 items ====================================================================================
  {
    id: "true-exec-form",
    watch: "standing P0 item: whether a true exec form appeared",
    baseline: "no — every hook is wrapped in bash, which is what forces the forward-slash path rule",
    needs: ["exec-form"],
    evaluate: ({ "exec-form": cap }) => {
      const control = fired(cap, "execcontrol");
      const exec = fired(cap, "execform");
      if (exec) return changed("the exec-form entry fired", "a true exec form exists: hook paths need no longer be forward-slashed and the bash wrapper's ~35 ms could come off 1.0-oh's budget");
      if (control) return ok("only the bash-wrapped control fired", "no exec form; the bash wrapper still applies");
      return unclear("neither entry fired", "the unknown `type` most likely invalidated the whole settings file — same failure mode as the array `if`. Re-run with the exec entry removed to confirm the control works.");
    },
  },
  {
    id: "permissions-rematched-post-hook",
    watch: "standing P0 item: are permissions still re-matched post-hook (the reason L1 is dead)",
    baseline: "yes — re-matched, so a PreToolUse rewrite is a deny bypass and L1 cannot be revived",
    needs: ["permissions-rematched-post-hook"],
    optional: true,
    evaluate: ({ "permissions-rematched-post-hook": cap }) => {
      const b = bashResult(cap, "mfdv-");
      if (!b || b.result_text == null) return unclear("no tool_result for the probe command");
      if (b.result_text.includes("mfdv-rewritten-probe") && b.result_is_error !== true) {
        return changed("the rewritten command RAN despite a deny rule against it", "permissions are NOT re-matched post-hook on this version — the P0 NO-GO on L1 rests on this and would need revisiting");
      }
      return ok("the rewritten command did not execute past the deny", "permissions still re-matched post-hook; L1 stays dead");
    },
  },

  // === the MCP surface (section 12 criterion 2) ================================================================
  {
    id: "mcp-server-registers",
    watch: "section 12 criterion 2: the MCP recovery server registers on this version",
    baseline: "registers; its tools appear to the model",
    needs: ["mcp-surface"],
    evaluate: ({ "mcp-surface": cap }) => {
      const calls = cap?.transcript?.recovery ?? [];
      if (calls.length === 0) {
        return unclear("the model made no manifold_* call", "either the server failed to register or the model declined to call it; check the scenario's claude stdout before concluding");
      }
      return ok(`${calls.length} recovery tool call(s)`);
    },
  },
  {
    id: "mcp-tools-resolve",
    watch: "section 12 criterion 2: the recovery tools still resolve and return",
    baseline: "a manifold_* call returns a non-error result",
    needs: ["mcp-surface"],
    evaluate: ({ "mcp-surface": cap }) => {
      const calls = cap?.transcript?.recovery ?? [];
      if (calls.length === 0) return unclear("no recovery calls to evaluate");
      const errored = calls.filter((c) => c.result_is_error === true);
      return errored.length === 0
        ? ok(`${calls.length} call(s), 0 errored`)
        : changed(`${errored.length}/${calls.length} errored`, "the MCP surface no longer resolves cleanly on this version");
    },
  },

  // === static: no model invocation ================================================================================
  {
    id: "persisted-file-retention",
    watch: "persisted-file retention (no pruning observed over ~4 weeks, but undocumented)",
    baseline: "files survive; the oldest observed was roughly four weeks old",
    needs: [],
    static: true,
    evaluate: (_captures, statics) => {
      const r = statics?.retention;
      if (!r) return unclear("retention scan not performed");
      if (r.file_count === 0) return unclear(r, "no persisted tool-result files exist on this machine yet; nothing to conclude about pruning");
      const days = r.oldest_age_days;
      return days >= 7
        ? ok({ file_count: r.file_count, oldest_age_days: days }, "no pruning apparent at this age")
        : unclear({ file_count: r.file_count, oldest_age_days: days }, "the oldest file is under a week old — consistent with pruning AND with a machine that simply has no older sessions. Not evidence either way.");
    },
  },
];

/// Evaluate every check whose scenarios were captured. Checks whose scenarios were not run come
/// back SKIPPED with the reason — never omitted, because a shortened run must not read as a clean
/// one.
export function evaluateAll(captures, { statics = {}, ranScenarios = null } = {}) {
  const ran = ranScenarios ?? new Set(Object.keys(captures));
  return CHECKS.map((c) => {
    const missing = c.needs.filter((n) => !ran.has(n));
    if (missing.length) {
      return { id: c.id, watch: c.watch, baseline: c.baseline, verdict: "SKIPPED", observed: null, detail: `scenario(s) not run: ${missing.join(", ")}` };
    }
    let r;
    try {
      r = c.evaluate(captures, statics);
    } catch (e) {
      r = unclear(null, `checker threw: ${e.message}`);
    }
    return { id: c.id, watch: c.watch, baseline: c.baseline, ...r };
  });
}

export { PASS, FAIL, INCONCLUSIVE };
