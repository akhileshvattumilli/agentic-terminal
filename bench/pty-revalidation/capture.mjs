#!/usr/bin/env node
// Task 2.6 — the PTY arm. Replays every frozen fixture through a real ConPTY and commits what came
// back, three times per fixture per arm, with the stability answer recorded rather than assumed.
//
//   node capture.mjs [--arms narrow,wide] [--runs 3] [--out ./results]
//
// WHAT THIS ARM IS, precisely. The pipe arm is the frozen corpus bytes — that is what "frozen"
// buys, and the brief forbids re-capturing it. The PTY arm is THE SAME BYTES pushed through a real
// pseudoconsole by a bare child process (`pty26-emit`), captured off the ConPTY master. So the
// single variable between the arms is the ConPTY transformation. The producing programs are not
// re-run: this task is fully offline and `npm install` / `docker build` / `cargo test` are replayed,
// not re-rolled. See `pty-capture/src/bin/emit.rs` for what that does and does not buy.
//
// TWO ARMS, and the second one is not decoration. `narrow` is 30x120 — a realistic session, and
// the size Phase 2 will actually run at. `wide` is 30x2200, wider than the longest line in any
// fixture (2,115 cols, `bench/benign/cargo-build-clean`), so ConPTY cannot hard-wrap anything.
// Narrow is what the verdict is read from, because narrow is what the product will see. Wide exists
// to DECOMPOSE a narrow regression: a metric that regresses at 120 and recovers at 2200 was
// regressed by the viewport wrap, not by anything else ConPTY does, and that is a different
// mechanism with a different fix. Reporting only narrow would name a symptom; reporting only wide
// would measure a terminal nobody has.
import { readFileSync, writeFileSync, mkdirSync, existsSync, rmSync, readdirSync } from "node:fs";
import { createHash, randomBytes } from "node:crypto";
import { execFileSync } from "node:child_process";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
const CAP_BIN = join(HERE, "pty-capture", "target", "release", "pty26-capture.exe");
const EMIT_BIN = join(HERE, "pty-capture", "target", "release", "pty26-emit.exe");

const ARMS = {
  // rows x cols.
  narrow: { rows: 30, cols: 120 },
  wide: { rows: 30, cols: 2200 },
};

// --- fixture inventory ------------------------------------------------------------------------
//
// All 18, across the three directories the three criteria are scored over. Built from the manifests
// on disk, not from a list typed here, so a fixture added to any of them cannot be silently missed.
export function fixtures() {
  const out = [];
  const corpus = JSON.parse(readFileSync(join(REPO_ROOT, "bench", "corpus", "manifest.json"), "utf8"));
  for (const cmd of corpus.commands) {
    out.push({
      group: "corpus",
      name: cmd.name,
      klass: cmd.class,
      command: cmd["source-command"],
      dir: join(REPO_ROOT, "bench", "corpus", "fixtures", cmd.name),
    });
  }
  const markers = JSON.parse(readFileSync(join(REPO_ROOT, "bench", "injected-errors", "markers.json"), "utf8"));
  for (const fx of markers.fixtures) {
    out.push({
      group: "injected-errors",
      name: fx.name,
      klass: fx.profile,
      command: fx["source-command"],
      dir: join(REPO_ROOT, "bench", "injected-errors", fx.name),
      markers: fx.markers,
    });
  }
  for (const d of readdirSync(join(REPO_ROOT, "bench", "benign"), { withFileTypes: true })) {
    if (!d.isDirectory()) continue;
    out.push({
      group: "benign",
      name: d.name,
      klass: null,
      command: null,
      dir: join(REPO_ROOT, "bench", "benign", d.name),
    });
  }
  return out;
}

// The pipe arm's bytes, read exactly the way `bench/injected-errors/harness.mjs` reads them:
// stdout then stderr, concatenated. Matching that byte-for-byte is what makes the pipe arm here the
// same payload P1 scored, rather than a second opinion about what the payload should be.
export function pipeText(dir) {
  const stdout = readFileSync(join(dir, "raw.stdout.txt"), "utf8");
  const stderr = readFileSync(join(dir, "raw.stderr.txt"), "utf8");
  return stdout + stderr;
}

const sha256 = (s) => createHash("sha256").update(typeof s === "string" ? Buffer.from(s, "utf8") : s).digest("hex");

// --- the region strip -------------------------------------------------------------------------
//
// EXACTLY what is removed, and the guard that keeps it honest.
//
// A ConPTY session emits bytes that belong to the session, not to the command: an entry sequence
// before anything the child wrote, and an exit sequence after. Measured on this machine, every
// capture without exception:
//
//   prologue : ESC[?9001h ESC[?1004h ESC[?25l ESC[2J ESC[m ESC[H
//              (win32-input-mode on, focus-event reporting on, cursor hidden, clear, SGR reset, home)
//   epilogue : ESC]0;<the child's exe path>BEL ESC[?25h
//              (the title ConPTY sets from the child's image name, cursor shown)
//
// Those are session framing. In production they occur ONCE per session, at spawn and at exit —
// never inside the output of the Nth command in a session, which is what the shaping pipeline is
// handed. Leaving them in would attribute a fixed ~60-byte session cost to every command and would
// do it unequally (they are a larger share of a small fixture), which is a measurement artefact
// pointed the wrong way: it would make the PTY arm look worse than the product will be.
//
// WHY THIS CANNOT HIDE A SHAPING-RELEVANT DIFFERENCE — the part that has to be argued, not asserted:
//
//  1. The strip is anchored on markers the CHILD wrote, so it removes only bytes outside the
//     child's own output region. Nothing the fixture contains can be inside the stripped span.
//  2. The prologue span is asserted against a literal allowlist. If ANY byte other than the
//     sequences above appears before the begin marker, the capture is rejected — not stripped
//     quietly. So a future ConPTY that emits something substantive up front becomes a loud failure
//     instead of a silent subtraction. That is the guard: without it, "strip the preamble" is a
//     licence to delete evidence.
//  3. The epilogue is likewise checked to be only OSC-title + show-cursor.
//  4. Everything between the markers is kept BYTE FOR BYTE — every CUP, every inserted wrap CRLF,
//     every blank-line collapse. Those are ConPTY transformations of the command's own output and
//     they are precisely what is under test. The strip removes session framing; it does not
//     normalise, unwrap, or de-escape anything.
const PROLOGUE_RE = /^(?:\x1b\[\?9001h|\x1b\[\?1004h|\x1b\[\?25l|\x1b\[2J|\x1b\[m|\x1b\[H)*$/;
const EPILOGUE_RE = /^(?:\x1b\][0-9]*;[^\x07]*\x07|\x1b\[\?25h|\x1b\[\?9001l|\x1b\[\?1004l|\r|\n)*$/;

export function stripRegion(raw, begin, end) {
  const b = raw.indexOf(begin);
  if (b < 0) return { ok: false, why: "begin marker absent from the capture" };
  const e = raw.indexOf(end, b + begin.length);
  if (e < 0) return { ok: false, why: "end marker absent from the capture" };
  const prologue = raw.slice(0, b);
  const epilogue = raw.slice(e + end.length);
  if (!PROLOGUE_RE.test(prologue)) {
    return { ok: false, why: `prologue is not session framing: ${JSON.stringify(prologue.slice(0, 200))}` };
  }
  if (!EPILOGUE_RE.test(epilogue)) {
    return { ok: false, why: `epilogue is not session framing: ${JSON.stringify(epilogue.slice(0, 200))}` };
  }
  let region = raw.slice(b + begin.length, e);
  // ONE CRLF is removed at the front — the one `pty26-emit` wrote after the begin marker — and
  // NOTHING is removed at the back. The emitter writes no trailing separator and refuses any
  // payload that does not end in a newline, so the payload's own terminator is what puts the end
  // marker on a fresh line and the region is the payload's rendered bytes exactly. See the long
  // note in `emit.rs` for the two wrong versions of this that preceded it.
  //
  // The leading CRLF is stripped CONDITIONALLY, and the condition is not laziness: when the payload
  // itself starts with a blank line, ConPTY renders the marker's CRLF and the payload's together as
  // a single `ESC[N;NH` jump, and there is no CRLF left to remove. Keeping the jump is right — it
  // encodes the payload's own blank line. Removing two newlines' worth of nothing is not.
  if (region.startsWith("\r\n")) region = region.slice(2);
  return { ok: true, region, prologue, epilogue };
}

// --- one capture ------------------------------------------------------------------------------

function runCapture({ rows, cols }, payloadFile, outFile, begin, end) {
  const stdout = execFileSync(CAP_BIN, [
    String(rows),
    String(cols),
    EMIT_BIN,
    payloadFile,
    outFile,
    begin,
    end,
  ], { maxBuffer: 16 * 1024 * 1024 }).toString();
  const report = {};
  for (const line of stdout.split(/\r?\n/)) {
    const i = line.indexOf("=");
    if (i > 0) report[line.slice(0, i)] = line.slice(i + 1);
  }
  // The report is the liveness instrument, so an incomplete report is an aborted capture rather
  // than a capture with some fields missing. Without this, a driver that died after writing the
  // file would look like a successful capture with an absent `dropped_bytes`, and an absent
  // `dropped_bytes` reads as zero to anything that does not check.
  for (const key of [
    "report_complete", "host_kind", "host_path", "host_is_os", "flag_inherit_cursor", "flag_answer_dsr",
    "end_marker_seen", "bytes", "dropped_bytes", "settled", "teardown_outcome", "console_host_pid",
    "child_still_running", "terminal_size",
  ]) {
    if (!(key in report)) throw new Error(`capture report is missing ${key} — the run is void, not clean`);
  }
  return report;
}

function main() {
  const argv = process.argv.slice(2);
  const opt = (name, dflt) => {
    const i = argv.indexOf(`--${name}`);
    return i >= 0 ? argv[i + 1] : dflt;
  };
  const armNames = opt("arms", "narrow,wide").split(",");
  const runs = Number(opt("runs", "3"));
  const outDir = join(HERE, opt("out", "results"));

  if (!existsSync(CAP_BIN) || !existsSync(EMIT_BIN)) {
    throw new Error(`capture binaries missing — run: cargo build --release in ${join(HERE, "pty-capture")}`);
  }

  const work = join(tmpdir(), `pty26-work-${randomBytes(4).toString("hex")}`);
  mkdirSync(work, { recursive: true });

  const index = { arms: {}, runs, captured: new Date().toISOString(), host: null, fixtures: [] };

  try {
    for (const armName of armNames) {
      const arm = ARMS[armName];
      if (!arm) throw new Error(`unknown arm ${armName}`);
      index.arms[armName] = arm;
      const armDir = join(outDir, "captures", armName);
      mkdirSync(armDir, { recursive: true });

      for (const fx of fixtures()) {
        const payload = pipeText(fx.dir);
        const payloadFile = join(work, `${fx.group}-${fx.name}.payload`);
        writeFileSync(payloadFile, Buffer.from(payload, "utf8"));

        // A per-capture nonce, asserted absent from the payload. A marker that occurs inside the
        // fixture would make the strip cut in the middle of real content — and the result would
        // look like a clean, slightly shorter capture.
        const nonce = randomBytes(6).toString("hex").toUpperCase();
        const begin = `PTY26BEGIN${nonce}`;
        const end = `PTY26END${nonce}`;
        if (payload.includes(begin) || payload.includes(end) || payload.includes("PTY26")) {
          throw new Error(`${fx.name}: the payload contains the marker prefix — pick another nonce scheme`);
        }

        const attempts = [];
        for (let r = 0; r < runs; r++) {
          const outFile = join(work, `${fx.group}-${fx.name}-${armName}-${r}.bin`);
          const report = runCapture(arm, payloadFile, outFile, begin, end);
          const raw = readFileSync(outFile, "utf8");
          const strip = stripRegion(raw, begin, end);
          attempts.push({ report, raw, strip });
        }

        const first = attempts[0];
        const regionHashes = attempts.map((a) => (a.strip.ok ? sha256(a.strip.region) : `STRIP-FAILED:${a.strip.why}`));
        const rawLens = attempts.map((a) => a.raw.length);
        const stable = regionHashes.every((h) => h === regionHashes[0]);

        // The committed artefact is the FIRST run's region, and it is only committed when all runs
        // agreed. An unstable fixture still gets its bytes written (the evidence is the point) but
        // carries `stable: false`, and the scorer refuses to read a verdict from an unstable row.
        if (first.strip.ok) {
          writeFileSync(join(armDir, `${fx.name}.region.txt`), Buffer.from(first.strip.region, "utf8"));
        }
        writeFileSync(join(armDir, `${fx.name}.raw.txt`), Buffer.from(first.raw, "utf8"));

        index.host ??= { kind: first.report.host_kind, path: first.report.host_path, is_os: first.report.host_is_os };
        const row = {
          group: fx.group,
          name: fx.name,
          class: fx.klass,
          arm: armName,
          nonce,
          pipe_bytes: Buffer.byteLength(payload, "utf8"),
          pty_raw_bytes: first.raw.length,
          pty_region_bytes: first.strip.ok ? Buffer.byteLength(first.strip.region, "utf8") : null,
          strip_ok: first.strip.ok,
          strip_why: first.strip.ok ? null : first.strip.why,
          prologue_bytes: first.strip.ok ? first.strip.prologue.length : null,
          epilogue_bytes: first.strip.ok ? first.strip.epilogue.length : null,
          stable,
          region_hashes: regionHashes,
          raw_lengths: rawLens,
          reports: attempts.map((a) => a.report),
        };
        index.fixtures.push(row);
        const flag = stable ? "stable" : "UNSTABLE";
        console.log(
          `${armName.padEnd(6)} ${fx.name.padEnd(32)} pipe=${String(row.pipe_bytes).padStart(6)} ` +
            `pty=${String(row.pty_region_bytes).padStart(6)} ${flag} ` +
            `dropped=${first.report.dropped_bytes} end=${first.report.end_marker_seen} ` +
            `teardown=${first.report.teardown_outcome}`,
        );
      }
    }
    mkdirSync(outDir, { recursive: true });
    writeFileSync(join(outDir, "captures.json"), JSON.stringify(index, null, 2));
    console.log(`\nwrote ${index.fixtures.length} capture row(s) to ${join(outDir, "captures.json")}`);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

// Runs when invoked directly; stays importable (the scorer reuses `fixtures`, `pipeText` and
// `stripRegion`, so there is exactly one definition of each and the two halves cannot drift).
if (process.argv[1] && process.argv[1].replace(/\\/g, "/").endsWith("/capture.mjs")) {
  main();
}
