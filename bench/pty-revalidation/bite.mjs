#!/usr/bin/env node
// Task 2.6 — the bite battery for THIS harness's own guards.
//
//   node bite.mjs
//
// Why it exists, in one sentence: a comparison harness whose PTY arm silently captured nothing
// reports a beautiful zero-regression result, so "CLEAR" means nothing until each guard has been
// shown to fire on the failure it claims to catch.
//
// A WANT/GOT BATTERY, not a run-the-mutations script. Every row declares the verdict it expects
// BEFORE running, and a row whose mutation produces the wrong verdict fails — including a row that
// produces a PASS where a BITE was wanted, which is the arm that catches a dead check (task 2.5's
// dead alias arm was found exactly this way, `want=BITE got=PASS`).
//
// Isolation: every row runs against its OWN copy of `results/` under a `pty26-bite-*` scratch path.
// Nothing here mutates the committed captures, and no two rows share a directory.
//
// PROVING THE MUTATION LANDED. Each row asserts the mutation changed the thing it meant to change
// before the scorer runs, and aborts the row otherwise. Without that, a mutation that silently
// no-ops produces a green that reads exactly like "this guard is masked by another" — the failure
// mode this repo hit four times in one day.
import { readFileSync, writeFileSync, existsSync, mkdirSync, cpSync, rmSync } from "node:fs";
import { createHash, randomBytes } from "node:crypto";
import { execFileSync } from "node:child_process";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";

const HERE = dirname(fileURLToPath(import.meta.url));
const RESULTS = join(HERE, "results");
const ARM = "narrow";

const sha256 = (b) => createHash("sha256").update(b).digest("hex");

function scoreIn(dir) {
  try {
    const out = execFileSync(process.execPath, [join(HERE, "score.mjs"), "--arm", ARM, "--out", dir], {
      maxBuffer: 64 * 1024 * 1024,
    }).toString();
    return { exit: 0, out };
  } catch (e) {
    return { exit: e.status ?? -1, out: (e.stdout?.toString() ?? "") + (e.stderr?.toString() ?? "") };
  }
}

// exit 0 = CLEAR, 1 = BLOCKED (a criterion failed), 2 = VOID (a liveness control failed).
//
// THE EXIT CODE ALONE IS NOT THE INSTRUMENT, and this battery proved it the hard way on its first
// run. `score.mjs` mishandled an absolute `--out`, threw ENOENT, and exited 1 — so every row read as
// BLOCKED, four of them "passing" because BLOCKED was what they wanted. A crash and a real verdict
// were byte-indistinguishable at the exit code, which is §6's "prove the mutant compiled" wearing a
// different hat: before interpreting an exit code, require the evidence that the run reached the
// place the code is supposed to come from. Here that is the verdict banner.
function classify(r) {
  const reachedVerdict = r.out.includes("=== VERDICT (arm=");
  if (!reachedVerdict) {
    const firstLine = (r.out.split("\n").find((l) => /Error|error:/.test(l)) ?? "no verdict banner").trim();
    return `CRASH(${r.exit}: ${firstLine.slice(0, 60)})`;
  }
  if (r.exit === 0) return "CLEAR";
  if (r.exit === 1) return "BLOCKED";
  return `CRASH(${r.exit})`;
}

// VOID never reaches the verdict banner by design — it exits before scoring — so it is recognised by
// its own printed sentence, not by an exit code that a crash could forge.
function classifyWithVoid(r) {
  if (r.out.includes("row(s) failed liveness — the comparison is VOID") && r.exit === 2) return "VOID";
  return classify(r);
}

const regionPath = (dir, name) => join(dir, "captures", ARM, `${name}.region.txt`);

function loadIndex(dir) {
  return JSON.parse(readFileSync(join(dir, "captures.json"), "utf8"));
}
function saveIndex(dir, idx) {
  writeFileSync(join(dir, "captures.json"), JSON.stringify(idx, null, 2));
}
function rowOf(idx, name) {
  const r = idx.fixtures.find((f) => f.name === name && f.arm === ARM);
  if (!r) throw new Error(`no ${ARM} row for ${name}`);
  return r;
}
// Rewrite a capture AND its recorded hash — a deliberate, declared change, which is what a bite
// mutation is. The row that does NOT update the hash is a separate test, below.
function rewriteRegion(dir, name, text) {
  const idx = loadIndex(dir);
  writeFileSync(regionPath(dir, name), Buffer.from(text, "utf8"));
  rowOf(idx, name).region_hashes[0] = sha256(Buffer.from(text, "utf8"));
  saveIndex(dir, idx);
}

const rows = [
  {
    id: "control",
    want: "CLEAR",
    why: "the unmutated committed captures. If this is not CLEAR, every BITE below is meaningless.",
    mutate: () => ({ ok: true, evidence: "no mutation" }),
  },
  {
    id: "empty-pty-arm",
    want: "VOID",
    why: "THE headline failure this task is exposed to: an arm that captured nothing scores as zero regression.",
    mutate: (dir) => {
      const before = readFileSync(regionPath(dir, "cargo-test-long"), "utf8");
      rewriteRegion(dir, "cargo-test-long", "");
      return { ok: before.length > 0 && readFileSync(regionPath(dir, "cargo-test-long"), "utf8").length === 0,
               evidence: `cargo-test-long region ${before.length} B -> 0 B` };
    },
  },
  {
    id: "probe-absent-from-pty",
    want: "VOID",
    why: "content missing from the PTY arm while the file is still non-empty — a partial capture.",
    mutate: (dir) => {
      const t = readFileSync(regionPath(dir, "vcs-log"), "utf8");
      const probe = "commit 4fb3005405ba80c312647856006";
      if (!t.includes(probe)) return { ok: false, evidence: "probe not in the capture to begin with" };
      const m = t.split(probe).join("XXXXXXXXXXXXXXXXXXXXXXXXXXXXXX");
      rewriteRegion(dir, "vcs-log", m);
      return { ok: !readFileSync(regionPath(dir, "vcs-log"), "utf8").includes(probe),
               evidence: `probe ${JSON.stringify(probe)} removed from vcs-log` };
    },
  },
  {
    id: "region-edited-hash-not-updated",
    want: "VOID",
    why: "the committed capture no longer matches the hash the capture run recorded.",
    mutate: (dir) => {
      const p = regionPath(dir, "jest-test-long");
      const t = readFileSync(p, "utf8");
      writeFileSync(p, Buffer.from(t + "an extra line nobody captured\r\n", "utf8")); // hash NOT updated
      return { ok: readFileSync(p, "utf8") !== t, evidence: "jest-test-long region appended, captures.json untouched" };
    },
  },
  {
    id: "dropped-bytes-nonzero",
    want: "VOID",
    why: "the output tap overflowed, so the capture is a prefix of the truth.",
    mutate: (dir) => {
      const idx = loadIndex(dir);
      const r = rowOf(idx, "cargo-build-clean");
      const before = r.reports[0].dropped_bytes;
      r.reports[0].dropped_bytes = "512";
      saveIndex(dir, idx);
      return { ok: before === "0" && loadIndex(dir).fixtures.find((f) => f.name === "cargo-build-clean" && f.arm === ARM).reports[0].dropped_bytes === "512",
               evidence: `cargo-build-clean dropped_bytes ${before} -> 512` };
    },
  },
  {
    id: "end-marker-never-seen",
    want: "VOID",
    why: "the capture never saw its end marker, so the region boundary is a guess.",
    mutate: (dir) => {
      const idx = loadIndex(dir);
      const r = rowOf(idx, "container-build");
      const before = r.reports[0].end_marker_seen;
      r.reports[0].end_marker_seen = "false";
      saveIndex(dir, idx);
      return { ok: before === "true", evidence: `container-build end_marker_seen ${before} -> false` };
    },
  },
  {
    id: "unstable-across-runs",
    want: "VOID",
    why: "the three capture runs disagreed, so there is no single PTY payload to score.",
    mutate: (dir) => {
      const idx = loadIndex(dir);
      const r = rowOf(idx, "vcs-log");
      const before = r.stable;
      r.stable = false;
      saveIndex(dir, idx);
      return { ok: before === true, evidence: `vcs-log stable ${before} -> false` };
    },
  },
  {
    id: "sideloaded-conpty-host",
    want: "VOID",
    why: "a capture taken under a host that is not the OS implementation is not the pinned measurement.",
    mutate: (dir) => {
      const idx = loadIndex(dir);
      const r = rowOf(idx, "vcs-log");
      const before = r.reports[0].host_is_os;
      r.reports[0].host_is_os = "false";
      saveIndex(dir, idx);
      return { ok: before === "true", evidence: `vcs-log host_is_os ${before} -> false` };
    },
  },
  {
    id: "inherit-cursor-on",
    want: "VOID",
    why: "PSEUDOCONSOLE_INHERIT_CURSOR changes the byte stream; a fixture taken with it on is a different measurement (2.4 ruling).",
    mutate: (dir) => {
      const idx = loadIndex(dir);
      const r = rowOf(idx, "vcs-log");
      const before = r.reports[0].flag_inherit_cursor;
      r.reports[0].flag_inherit_cursor = "true";
      saveIndex(dir, idx);
      return { ok: before === "false", evidence: `vcs-log flag_inherit_cursor ${before} -> true` };
    },
  },
  {
    id: "criterion2-marker-dropped-on-pty",
    want: "BLOCKED",
    why: "POSITIVE CONTROL for criterion 2: a marker that survives on pipe must FAIL the run if it dies on PTY.",
    mutate: (dir) => {
      const marker = "test test_010_marker_early ... FAILED";
      const t = readFileSync(regionPath(dir, "cargo-test-long"), "utf8");
      if (!t.includes(marker)) return { ok: false, evidence: "marker absent before mutation" };
      // Replaced with an equal-length string so the payload's size and line structure are untouched
      // and ONLY the marker's presence changes — otherwise a size change could trip a different
      // guard and the row would pass for the wrong reason.
      const m = t.split(marker).join("test test_010_marker_early ... PASSED");
      rewriteRegion(dir, "cargo-test-long", m);
      return { ok: !readFileSync(regionPath(dir, "cargo-test-long"), "utf8").includes(marker),
               evidence: `cargo-test-long [early] marker text removed from the PTY arm` };
    },
  },
  {
    id: "criterion1-reduction-collapse",
    want: "BLOCKED",
    why: "POSITIVE CONTROL for criterion 1: a class whose PTY reduction collapses must FAIL the 10pp bar.",
    mutate: (dir) => {
      // Shrink the PTY arm under BOTH Generic thresholds so shaping passes it through: reduction
      // goes 92.9% -> 0.0%, a ~93pp drop. The probe lives in the first lines, so liveness still
      // passes and the row fails on the criterion rather than on the control.
      const t = readFileSync(regionPath(dir, "compiler-build-verbose"), "utf8");
      const lines = t.split("\r\n").slice(0, 80).join("\r\n");
      if (Buffer.byteLength(lines) >= 16 * 1024) return { ok: false, evidence: "still over the byte threshold" };
      rewriteRegion(dir, "compiler-build-verbose", lines);
      return { ok: Buffer.byteLength(lines) < Buffer.byteLength(t),
               evidence: `compiler-build-verbose PTY ${Buffer.byteLength(t)} B -> ${Buffer.byteLength(lines)} B (under both Generic thresholds)` };
    },
  },
  {
    id: "criterion3-false-positive-on-pty",
    want: "BLOCKED",
    why: "POSITIVE CONTROL for criterion 3: a benign fixture the detector flags only on the PTY arm must FAIL.",
    mutate: (dir) => {
      const t = readFileSync(regionPath(dir, "git-log-clean"), "utf8");
      const injected = "error[E0308]: mismatched types";
      const m = (t.endsWith("\r\n") ? t : t + "\r\n") + injected + "\r\n";
      rewriteRegion(dir, "git-log-clean", m);
      // "Longer than before" was the original proof and it was too weak: the region did not end in
      // a newline (the emitter defect this row exposed), so the injected text FUSED onto the last
      // line and the detector — which anchors at line start — correctly did not flag it. The row
      // reported the guard dead when the mutation had simply not landed as a line. The proof now
      // asserts the structural property the detector actually keys on.
      const after = readFileSync(regionPath(dir, "git-log-clean"), "utf8");
      const isOwnLine = after.split("\r\n").includes(injected);
      return { ok: isOwnLine, evidence: `git-log-clean PTY arm gained ${JSON.stringify(injected)} as its own line` };
    },
  },
  {
    id: "all-classes-passthrough",
    want: "BLOCKED",
    why: "NO EVIDENCE must not render as CLEAR: if no class was shaped in either arm, nothing was measured.",
    mutate: (dir) => {
      // Cut the two evidence-bearing classes under the Generic thresholds in BOTH arms by cutting
      // the PTY side and pointing the pipe side at a truncated copy is not possible (the pipe arm
      // is the frozen corpus and is read from the repo). So this row cuts the PTY side only and
      // asserts the weaker but sufficient thing: with the shipping path also collapsed, the run
      // must not clear. Both evidence classes are shrunk under every threshold.
      let evidence = [];
      for (const name of ["compiler-build-verbose", "vcs-log"]) {
        const t = readFileSync(regionPath(dir, name), "utf8");
        const lines = t.split("\r\n").slice(0, 60).join("\r\n");
        rewriteRegion(dir, name, lines);
        evidence.push(`${name} ${Buffer.byteLength(t)} -> ${Buffer.byteLength(lines)} B`);
      }
      return { ok: true, evidence: evidence.join("; ") };
    },
  },
];

function main() {
  if (!existsSync(join(RESULTS, "captures.json"))) {
    throw new Error(`no captures at ${RESULTS} — run capture.mjs first`);
  }
  const base = join(tmpdir(), `pty26-bite-${randomBytes(4).toString("hex")}`);
  mkdirSync(base, { recursive: true });
  const table = [];
  try {
    for (const row of rows) {
      const dir = join(base, row.id);
      cpSync(RESULTS, dir, { recursive: true });
      const applied = row.mutate(dir);
      if (!applied.ok) {
        table.push({ id: row.id, want: row.want, got: "MUTATION DID NOT LAND", pass: false, evidence: applied.evidence });
        continue;
      }
      const got = classifyWithVoid(scoreIn(dir));
      table.push({ id: row.id, want: row.want, got, pass: got === row.want, evidence: applied.evidence });
    }
  } finally {
    rmSync(base, { recursive: true, force: true });
  }

  console.log("=== BITE BATTERY (harness guards) ===");
  console.log("  row                                | want    | got     | verdict | mutation proof");
  let failures = 0;
  for (const r of table) {
    if (!r.pass) failures++;
    console.log(
      `  ${r.id.padEnd(34)} | ${r.want.padEnd(7)} | ${r.got.padEnd(7)} | ${(r.pass ? "ok" : "FAIL").padEnd(7)} | ${r.evidence}`,
    );
  }
  console.log(`\n${table.length - failures}/${table.length} rows behaved as declared.`);
  if (failures > 0) {
    console.error("BITE BATTERY: FAIL — a guard did not fire on the failure it claims to catch.");
    process.exit(1);
  }
  console.log("BITE BATTERY: PASS");
}

main();
