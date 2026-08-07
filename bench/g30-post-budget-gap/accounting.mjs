// Leg g30 — a MEASURED byte-level accounting of the shipping-vs-generic budget gap.
//
// The question (docs/RESUME-2026-08-06.md §3.4 #30): on an identical payload at an identical
// 2,048 B cap, `mfd shape` (the generic instrument) reaches ~2 KB while `mfd hook post` (the
// shipping path) reaches noticeably less. `crates/mfd/src/hook/post.rs` documents a pointer-header
// reserve and a post-redaction re-check, which the record says explains part but not all of it.
//
// This script does not argue. It runs the shipped binary and reports differences between real
// invocations, so every term below is a measured number and the accounting residual is zero by
// construction rather than by assertion.
//
// # The ladder, and what each rung isolates
//
//   R0  `mfd shape`                     profile Generic, budget 2,048, NO header, NO marker stamp
//   R1  `mfd hook post`, Generic cmd    profile Generic, body budget 2,048 - header, stamp applied
//   R1c `mfd hook post`, VcsLog cmd     CONTROL: different thresholds, protect_failure_summary off
//   R2  `mfd hook post`, real cargo cmd profile TestRunnerFailure, protect_failure_summary ON
//
// R0 -> R1 is everything `post.rs` adds as framing. It is decomposed arithmetically from four
// measured quantities (header bytes read off the reply, stamp bytes counted in the body, the
// resulting shape() output length, and R0), so it cannot hide a term.
//
// R1 -> R2 is the profile, and R1c is what makes that attribution measured rather than argued:
// VcsLog and Generic differ in BOTH thresholds, agree in `protect_failure_summary`, and must
// produce byte-identical replies. If they do, thresholds are not the mechanism and the summary
// bridging in `crates/shape/src/stages/truncate.rs::error_regions` is.
//
// # Why the id-width sweep is not a curiosity
//
// The pointer header carries `tool_use_id` TWICE and every stamped marker carries it once, so the
// whole accounting is a function of a string whose width has nothing to do with the payload. The
// sweep measures that dependence directly. The verified production width is 30 B (see REAL_ID below);
// the retention harness uses a synthetic 13-char `toolu_harness`, and the two are not interchangeable.
//
// # Running it
//
//   cargo build --release -p mfd
//   node bench/g30-post-budget-gap/accounting.mjs            # writes output.txt beside this file
//   MFD_BIN=<path> node bench/g30-post-budget-gap/accounting.mjs   # non-default CARGO_TARGET_DIR
//
// Exit 0 only if every arithmetic identity below closes exactly. A non-zero exit means the
// accounting does NOT sum, which is the one outcome this script must not report as success.
//
// It spawns ~170 `mfd` processes (the sweep is 40 widths x 2 fixtures x 2 profiles) and takes a
// couple of minutes; nothing is parallelised because a wrong number is worse than a slow one.
//
// Byte counts are checkout-dependent: the two fixtures carry no `.gitattributes`, so they
// materialise CRLF on a Windows checkout and LF on a POSIX one. The report states which one it
// measured, because every number moves with it.

import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, "..", "..");
const FIXTURES = join(REPO_ROOT, "bench", "injected-errors");
const MFD = process.env.MFD_BIN || join(REPO_ROOT, "target", "release", "mfd.exe");

// Both profiles' `max_shaped_bytes` (crates/shape/src/opts.rs). Both fixtures are under
// CC_PERSISTENCE_FLOOR_BYTES, so `effective_max_shaped_bytes` is a no-op and this IS the cap.
const CAP = 2048;

// A real captured `tool_use_id`, verbatim from `crates/mfd/tests/fixtures/post-failure-payload-large
// .json` — probe P7's captured payload, which carries a real session UUID and transcript path
// (docs/l2-payload-contract.md: every statement there is backed by a captured payload in that dir).
// 30 B, and the width is corroborated independently by the live benchmark run in
// bench/harness/results/smoke-2026-07-27/, which holds SIX distinct ids and every one is 30 B.
//
// An earlier revision of this comment sourced this constant to the smoke run and badged the width as
// "29-30 B". Both were wrong: this id is not in the smoke run, and the 29 B endpoint came from a
// repo-wide sweep whose only 29 B member is `toolu_bench000000000000000000`, a synthetic placeholder
// from bench/overhead/gen-payload.py. A generator's filler had been laundered into a "captured value"
// and widened a single-valued fact into a spurious range. 30 B is a single verified width.
const REAL_ID = "toolu_015uzPeGYUpkm1n4LywdT6gr";
// What bench/injected-errors/harness.mjs sends, and therefore the width every recorded
// shipping-path number was measured at.
const HARNESS_ID = "toolu_harness";

// The two fixtures that can produce a shipping-path reply at all: `mfd hook post` only shapes on
// `PostToolUse`, which CC fires only for exit 0, and these are the only exit-0 fixtures with
// markers.
const CASES = [
  {
    fixture: "cargo-test-workspace-long",
    command: "cargo test --workspace --no-fail-fast --verbose || true",
  },
  {
    fixture: "cargo-test-workspace-single-mid",
    command: "cargo test --workspace --no-fail-fast --verbose || true",
  },
];

// Classifies to `Generic` (no rule knows it) and to `VcsLog`. The pair is the control described in
// the header: same `protect_failure_summary`, different thresholds.
const GENERIC_COMMAND = "frobnicate --all";
const VCSLOG_COMMAND = "git log --stat";

const out = [];
const failures = [];
function say(line = "") {
  out.push(line);
}
function check(ok, detail) {
  if (!ok) failures.push(detail);
  return ok;
}

const B = (s) => Buffer.byteLength(s, "utf8");

function rawOf(fixture) {
  return (
    readFileSync(join(FIXTURES, fixture, "raw.stdout.txt"), "utf8") +
    readFileSync(join(FIXTURES, fixture, "raw.stderr.txt"), "utf8")
  );
}

// EOL materialisation of the text actually measured, counted at the byte level rather than assumed
// from the platform — agent-workflow.md §6's fifth gotcha is that the convenient census lies.
function eolCensus(text) {
  const bytes = Buffer.from(text, "utf8");
  let crlf = 0;
  let bare = 0;
  for (let i = 0; i < bytes.length; i++) {
    if (bytes[i] !== 0x0a) continue;
    if (i > 0 && bytes[i - 1] === 0x0d) crlf++;
    else bare++;
  }
  return { crlf, bare };
}

// The committed envelope, which is what proves the hook READ this payload rather than failing open:
// empty stdout with exit 0 is what both passthrough and a fail-open produce (§7).
function committedEnvelope(home) {
  const buf = join(home, "buf");
  if (!existsSync(buf)) return null;
  for (const entry of readdirSync(buf, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const meta = join(buf, entry.name, "meta.json");
    if (existsSync(meta)) return JSON.parse(readFileSync(meta, "utf8"));
  }
  return null;
}

// -> { reply, header, body, envelope } | { reply: null, declineReason, envelope }
function hookPost(command, stdoutText, id) {
  const payload = {
    session_id: "g30",
    transcript_path: "t",
    cwd: REPO_ROOT,
    hook_event_name: "PostToolUse",
    tool_name: "Bash",
    tool_input: { command },
    tool_use_id: id,
    duration_ms: 1234,
    tool_response: {
      stdout: stdoutText,
      stderr: "",
      interrupted: false,
      isImage: false,
      noOutputExpected: false,
    },
  };
  const home = mkdtempSync(join(tmpdir(), "g30-post-"));
  try {
    const stdout = execFileSync(MFD, ["hook", "post"], {
      input: JSON.stringify(payload),
      maxBuffer: 64 * 1024 * 1024,
      env: { ...process.env, MANIFOLD_HOME: home },
    }).toString();
    const envelope = committedEnvelope(home);
    if (envelope === null) {
      throw new Error("the hook committed no envelope — it failed open, so nothing here is a measurement");
    }
    if (envelope.bytes_raw !== B(stdoutText)) {
      throw new Error(
        `envelope bytes_raw=${envelope.bytes_raw}, expected ${B(stdoutText)} — the hook did not read this payload`
      );
    }
    if (stdout.trim() === "") {
      return { reply: null, declineReason: envelope.decline_reason ?? null, envelope };
    }
    const reply = JSON.parse(stdout).hookSpecificOutput.updatedToolOutput.stdout;
    const split = reply.indexOf("\n") + 1;
    return { reply, header: reply.slice(0, split), body: reply.slice(split), envelope };
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
}

function shapeCli(text) {
  return execFileSync(MFD, ["shape"], { input: text, maxBuffer: 64 * 1024 * 1024 }).toString();
}

// Bytes the shipping body spends carrying the buffer id inside markers. `stamp_markers` rewrites
// `[manifold` + rest into `[manifold` + `:<id>` + rest, so each stamped marker costs 1 + len(id).
// Counted by splitting on the literal, not by regex, so no escaping question arises.
function stampAccounting(body, id) {
  const stamped = body.split("[manifold:" + id).length - 1;
  const allMarkers = body.split("[manifold").length - 1;
  const redactions = body.split("[manifold:redacted]").length - 1;
  return {
    stamped,
    unstamped: allMarkers - stamped - redactions,
    redactions,
    stampBytes: stamped * (1 + B(id)),
  };
}

if (!existsSync(MFD)) {
  console.error(`mfd not built at ${MFD} — run: cargo build --release -p mfd`);
  process.exit(2);
}

say("=== g30 — post.rs shipping-vs-generic budget accounting ===");
// Reported relative to the repo root, never as the absolute path. This report is a committed
// artifact and a §6-seventh-gotcha regeneration proof compares it byte for byte against a fresh
// clone — an absolute path is different in every checkout, so printing one would make the artifact
// unregenerable by construction. Found exactly that way: the first clone run differed on this line
// and on nothing else.
say(`mfd:  ${MFD.startsWith(REPO_ROOT) ? MFD.slice(REPO_ROOT.length).replace(/\\/g, "/").replace(/^\/+/, "") : "(outside the repo, via MFD_BIN)"}`);
say(`mfd --version: ${execFileSync(MFD, ["--version"]).toString().trim()}`);
say(`cap:  ${CAP} B for both profiles (crates/shape/src/opts.rs; both fixtures are under`);
say("      CC_PERSISTENCE_FLOOR_BYTES, so effective_max_shaped_bytes is a no-op)");
say();

for (const { fixture, command } of CASES) {
  const raw = rawOf(fixture);
  const eol = eolCensus(raw);
  say("-".repeat(78));
  say(`FIXTURE  ${fixture}`);
  const lines = eol.crlf + eol.bare + (raw.endsWith("\n") ? 0 : 1);
  say(`  raw            ${B(raw)} B, ${lines} lines`);
  say(`  EOL (measured) CRLF ${eol.crlf} / bare LF ${eol.bare} -> ${eol.bare === 0 ? "CRLF checkout" : eol.crlf === 0 ? "LF checkout" : "MIXED"}`);
  say(`  command        ${command}`);
  say();

  const r0 = shapeCli(raw);
  check(
    r0 !== raw,
    `${fixture}: \`mfd shape\` returned the input byte for byte — the generic rung is passthrough, ` +
      `so there is no generic number to compare against and every difference below is meaningless`
  );
  say(`  R0  mfd shape (Generic, ${CAP} B, no header, no stamp)   = ${B(r0)} B  (${((100 * B(r0)) / CAP).toFixed(1)}% of cap)`);
  say();

  for (const id of [REAL_ID, HARNESS_ID]) {
    const label = id === REAL_ID ? "PRODUCTION-WIDTH id" : "HARNESS-WIDTH id";
    say(`  ### ${label}: ${JSON.stringify(id)} (${B(id)} B)`);

    const r1 = hookPost(GENERIC_COMMAND, raw, id);
    const r1c = hookPost(VCSLOG_COMMAND, raw, id);
    const r2 = hookPost(command, raw, id);

    if (r1.reply === null || r2.reply === null) {
      say(`      PASSTHROUGH — R1 decline=${r1.declineReason} R2 decline=${r2.declineReason}`);
      check(
        false,
        `${fixture} @ id ${B(id)} B: a rung declined (R1=${r1.declineReason} R2=${r2.declineReason}); ` +
          `an absent reply is not a smaller reply and cannot be differenced`
      );
      say();
      continue;
    }

    // CONTROL. Two profiles that differ only in thresholds must agree to the byte, or the
    // attribution of R1->R2 to `protect_failure_summary` is not established.
    check(
      r1.reply === r1c.reply,
      `${fixture} @ id ${B(id)} B: the Generic and VcsLog replies differ (${B(r1.reply)} vs ${B(r1c.reply)} B). ` +
        `They share protect_failure_summary=false and differ only in thresholds, so a difference here ` +
        `means the R1->R2 term is NOT attributable to summary bridging alone`
    );

    const reserve = B(r1.header);
    const bodyBudget = CAP - reserve;
    const s1 = stampAccounting(r1.body, id);
    const s2 = stampAccounting(r2.body, id);
    // `finish_body` = stamp then redact. With zero redaction placeholders the only growth is the
    // stamp, so shape()'s own output length is recoverable by subtraction.
    const shapeOut1 = B(r1.body) - s1.stampBytes;
    const shapeOut2 = B(r2.body) - s2.stampBytes;

    say(`      header (reserve)      ${reserve} B   -> body budget ${bodyBudget} B`);
    check(
      B(r2.header) === reserve,
      `${fixture} @ id ${B(id)} B: R1 and R2 headers differ in width (${reserve} vs ${B(r2.header)} B), ` +
        `so the two rungs did not shape against the same body budget and R2-R1 is not the profile alone`
    );
    say(`      R1  hook, Generic     reply ${B(r1.reply)} B = header ${reserve} + body ${B(r1.body)}`);
    say(`      R1c hook, VcsLog      reply ${B(r1c.reply)} B  (control: must equal R1)`);
    say(`      R2  hook, TestRunner  reply ${B(r2.reply)} B = header ${reserve} + body ${B(r2.body)}`);
    say();
    say(`      markers in R1 body: ${s1.stamped} stamped, ${s1.unstamped} unstamped, ${s1.redactions} redaction placeholders`);
    say(`      markers in R2 body: ${s2.stamped} stamped, ${s2.unstamped} unstamped, ${s2.redactions} redaction placeholders`);
    say(`      stamp tax           R1 ${s1.stampBytes} B, R2 ${s2.stampBytes} B  (= stamped x (1 + ${B(id)}))`);
    say();

    // ---- the accounting, as differences between measured invocations ----
    // Redaction: zero placeholders means `read_time_pass` matched nothing, so it contributed no
    // length change and `shapeOut*` above is exact. The liveness probe at the end of this report is
    // what stops that zero being read as a dead stage (§7).
    check(
      s1.redactions === 0 && s2.redactions === 0,
      `${fixture} @ id ${B(id)} B: a redaction placeholder is present, so shape()'s output length ` +
        `cannot be recovered by subtracting the stamp tax alone and the decomposition below is wrong`
    );

    // The retry at post.rs:342 fires only when `reserve + body.len() > budget`, i.e. only when the
    // finished body exceeded the body budget. Reported as a measured fact, not assumed quiet.
    const retry1 = B(r1.body) > bodyBudget;
    const retry2 = B(r2.body) > bodyBudget;

    const budgetCost1 = B(r0) - shapeOut1;
    const budgetCost2 = B(r0) - shapeOut2;

    say(`      ACCOUNTING, ${fixture} @ id width ${B(id)} B`);
    say(`      ${"term".padEnd(56)} ${"bytes".padStart(7)}`);
    say(`      ${"-".repeat(56)} ${"-".repeat(7)}`);
    say(`      ${"R0  generic mfd shape".padEnd(56)} ${String(B(r0)).padStart(7)}`);
    say(`      ${`(a) body loses budget to the header reserve (${CAP}->${bodyBudget})`.padEnd(56)} ${String(-budgetCost1).padStart(7)}`);
    say(`      ${"(b) marker stamp tax added to the body".padEnd(56)} ${String(s1.stampBytes).padStart(7)}`);
    say(`      ${"(c) redaction length change".padEnd(56)} ${String(0).padStart(7)}`);
    say(`      ${"(d) pointer header prepended to the reply".padEnd(56)} ${String(reserve).padStart(7)}`);
    say(`      ${"=   R1  hook post under profile Generic".padEnd(56)} ${String(B(r1.reply)).padStart(7)}`);
    say(`      ${"(e) TestRunnerFailure summary bridging (R2-R1)".padEnd(56)} ${String(B(r2.reply) - B(r1.reply)).padStart(7)}`);
    say(`      ${"=   R2  hook post under the real profile (SHIPPING)".padEnd(56)} ${String(B(r2.reply)).padStart(7)}`);
    say(`      ${"-".repeat(56)} ${"-".repeat(7)}`);
    say(`      ${"OBSERVED GAP  R0 - R2".padEnd(56)} ${String(B(r0) - B(r2.reply)).padStart(7)}`);
    say();
    say(`      retry at post.rs:342 fired?  R1 ${retry1 ? "YES" : "no"}, R2 ${retry2 ? "YES" : "no"}`);
    say(`         (fires iff the finished body exceeds the ${bodyBudget} B body budget; R1 body ${B(r1.body)}, R2 body ${B(r2.body)})`);
    say(`      shape() output length, recovered: R1 ${shapeOut1} B at a ${bodyBudget} B budget; R2 ${shapeOut2} B`);
    say(`      budget-reduction cost: R1 ${budgetCost1} B of body for ${reserve} B of budget` +
      ` (${(budgetCost1 / reserve).toFixed(2)}x); R2 ${budgetCost2} B (${(budgetCost2 / reserve).toFixed(2)}x)`);
    say();

    // Residual: the four terms must reconstruct R1 exactly, and R1 + (e) must be R2 exactly.
    const r1Rebuilt = B(r0) - budgetCost1 + s1.stampBytes + 0 + reserve;
    check(
      r1Rebuilt === B(r1.reply),
      `${fixture} @ id ${B(id)} B: terms (a)-(d) rebuild R1 as ${r1Rebuilt} B but R1 measured ` +
        `${B(r1.reply)} B — residual ${B(r1.reply) - r1Rebuilt} B is UNACCOUNTED`
    );
    say(`      residual after (a)-(d):  ${B(r1.reply) - r1Rebuilt} B   (must be 0)`);
    say(`      NOTE term (e) is DEFINED as R2 - R1, so it closes by construction and is not a test.`);
    say(`           What (e) buys is attribution, and the R1c control above is what earns that.`);
    say();
  }
}

// ---------------------------------------------------------------------------
// The id-width sweep. The header carries the id twice and each stamped marker carries it once, so
// this is the payload-independent variable the whole accounting rides on.
// ---------------------------------------------------------------------------
say("=".repeat(78));
say("ID-WIDTH SWEEP — reply bytes as a function of tool_use_id length");
say();
say("  Verified production width: 30 B — probe P7's captured payload, corroborated by the six ids in");
say("  bench/harness/results/smoke-2026-07-27/, all of which are 30 B.");
say("  bench/injected-errors/harness.mjs sends a synthetic 13 B id.");
say();
const sweepRaw = CASES.map(({ fixture }) => rawOf(fixture));
const sweepR0 = sweepRaw.map((r) => B(shapeCli(r)));
// Both profiles are swept, because that is what settles whether the non-monotonicity belongs to
// `TestRunnerFailure` or to the allocator's sensitivity to its cap. `genR1` is the Generic-profile
// rung at the same body budget, so a swing present in BOTH columns is a cap-sensitivity finding
// about `truncate.rs` and not a profile finding about `post.rs`.
say(
  `  ${"idlen".padStart(5)} ${"header".padStart(6)} | ${"long R1".padStart(8)} ${"long R2".padStart(8)} ${"long gap".padStart(8)}` +
    ` | ${"mid R1".padStart(8)} ${"mid R2".padStart(8)} ${"mid gap".padStart(7)}`
);
const sweep = [];
for (let n = 1; n <= 40; n++) {
  const id = "i".repeat(n);
  const trf = CASES.map(({ command }, i) => hookPost(command, sweepRaw[i], id));
  const gen = CASES.map((_, i) => hookPost(GENERIC_COMMAND, sweepRaw[i], id));
  const header = trf[0].reply === null ? 0 : B(trf[0].header);
  const cells = trf.map((r, i) => ({
    r1: gen[i].reply === null ? null : B(gen[i].reply),
    r1Decline: gen[i].reply === null ? gen[i].declineReason : null,
    reply: r.reply === null ? null : B(r.reply),
    r2Decline: r.reply === null ? r.declineReason : null,
    gap: r.reply === null ? null : sweepR0[i] - B(r.reply),
  }));
  sweep.push({ n, header, cells });
  // A declined rung emits NOTHING to the model. Printed as the reason rather than as a dash,
  // because "no reply" and "a small reply" are opposite outcomes and must not share a glyph.
  const cell = (v, d, w) => String(v ?? (d ? "DECLINED" : "?")).padStart(w);
  say(
    `  ${String(n).padStart(5)} ${String(header).padStart(6)} | ` +
      `${cell(cells[0].r1, cells[0].r1Decline, 8)} ${cell(cells[0].reply, cells[0].r2Decline, 8)} ${String(cells[0].gap ?? "-").padStart(8)}` +
      ` | ${cell(cells[1].r1, cells[1].r1Decline, 8)} ${cell(cells[1].reply, cells[1].r2Decline, 8)} ${String(cells[1].gap ?? "-").padStart(7)}`
  );
}
say();
{
  const reasons = new Map();
  for (const s of sweep) {
    for (let i = 0; i < CASES.length; i++) {
      for (const [rung, why] of [
        ["R1", s.cells[i].r1Decline],
        ["R2", s.cells[i].r2Decline],
      ]) {
        if (!why) continue;
        const key = `${CASES[i].fixture} ${rung} ${why}`;
        reasons.set(key, (reasons.get(key) ?? []).concat(s.n));
      }
    }
  }
  if (reasons.size === 0) {
    say("  No rung declined at any id width in 1-40.");
  } else {
    say("  DECLINES — id widths at which the hook emitted NOTHING, and the reason it recorded:");
    for (const [key, widths] of reasons) say(`    ${key}  at id widths [${widths.join(", ")}]`);
  }
}
say();
for (let i = 0; i < CASES.length; i++) {
  const r1s = sweep.map((s) => s.cells[i].r1).filter((v) => v !== null);
  say(
    `  ${CASES[i].fixture}: Generic-profile rung (R1) itself swings ${Math.min(...r1s)} .. ${Math.max(...r1s)} B` +
      ` (spread ${Math.max(...r1s) - Math.min(...r1s)} B) across the same id widths`
  );
}
say();
for (let i = 0; i < CASES.length; i++) {
  const gaps = sweep.map((s) => s.cells[i].gap).filter((g) => g !== null);
  const at13 = sweep.find((s) => s.n === 13).cells[i].gap;
  // Width 30 only. There is no 29 B production id — see REAL_ID's comment for the placeholder that
  // was mistaken for one, and why quoting a two-width range here was the error rather than the data.
  const at30 = sweep.find((s) => s.n === 30).cells[i].gap;
  say(`  ${CASES[i].fixture}: gap ranges ${Math.min(...gaps)} .. ${Math.max(...gaps)} B over id widths 1-40`);
  say(`      gap at the harness width (13) = ${at13} B; at the verified production width (30) = ${at30} B`);
  // The point of the sweep: the gap is not a property of (payload, cap) alone.
  check(
    Math.max(...gaps) - Math.min(...gaps) > 0,
    `${CASES[i].fixture}: the gap did not vary with id width at all, which contradicts the header ` +
      `and stamp both carrying the id — the sweep instrument is not measuring what it claims`
  );
}
say();

// ---------------------------------------------------------------------------
// MARKER RETENTION at each id width.
//
// Bytes are the metric this leg was asked about, but bytes are a proxy: §12 criterion 3 is about
// whether the agent still learns which assertion failed. A byte accounting that stopped at the
// totals would leave the reader to assume the extra bytes bought content, which is the assumption
// this repo keeps getting burned by. So the markers `bench/injected-errors/markers.json` scores are
// checked here directly, by plain substring against the shipping reply, at both id widths.
//
// This is NOT a re-run of the retention harness and does not supersede its ratio: it scores only the
// two exit-0 fixtures, and only through the TestRunnerFailure rung.
// ---------------------------------------------------------------------------
say("=".repeat(78));
say("MARKER RETENTION THROUGH THE SHIPPING RUNG (R2), by id width");
say();
{
  const manifest = JSON.parse(readFileSync(join(FIXTURES, "markers.json"), "utf8"));
  for (const { fixture, command } of CASES) {
    const entry = manifest.fixtures.find((f) => f.name === fixture);
    check(entry !== undefined, `${fixture} has no entry in markers.json, so nothing can be scored`);
    if (!entry) continue;
    const raw = rawOf(fixture);
    const lfNorm = (s) => s.replace(/\r\n/g, "\n");
    say(`  ${fixture} — ${entry.markers.length} scored marker(s)`);

    // POSITIVE CONTROL, and the whole retention block is worthless without it. A scorer that can
    // never say KEPT reports 0/N for a healthy binary and for a broken instrument identically (§7).
    // The generic rung is the arm gap-20 recorded as RETAINING single-mid's marker, so at least one
    // KEPT must appear here or nothing below may be read as a retention result.
    const r0Body = shapeCli(raw);
    const r0Kept = entry.markers.map((m) => lfNorm(r0Body).includes(lfNorm(m.text)));
    say(
      `    CONTROL R0 generic mfd shape (${B(r0Body)} B): retained ${r0Kept.filter(Boolean).length}/${r0Kept.length}` +
        `  [${entry.markers.map((m, i) => `${m.position ?? i}:${r0Kept[i] ? "KEPT" : "DROPPED"}`).join(" ")}]`
    );
    // ENFORCED, not merely printed. The comment above calls this a gate and the write-up cites it as
    // one; until this line existed it was a number on a page, and a scorer that had silently stopped
    // matching would have printed 0/N here and 0/N below and been read as a retention result.
    check(
      r0Kept.some(Boolean),
      `${fixture}: the generic control retained NOTHING, so the scorer never says KEPT on this fixture ` +
        `and every 0/N in this block is indistinguishable from a dead scorer — the retention section ` +
        `may not be read at all`
    );
    // Also proves the marker text is FINDABLE in the payload at all: a typo'd or stale `text` is
    // unmatchable everywhere, which is the other way a scorer reads 0/N while working perfectly.
    const inRaw = entry.markers.map((m) => lfNorm(raw).includes(lfNorm(m.text)));
    check(
      inRaw.every(Boolean),
      `${fixture}: marker text [${entry.markers
        .map((m, i) => m.position ?? i)
        .filter((_, i) => !inRaw[i])
        .join(", ")}] is not present in the raw payload, so it can never be scored KEPT anywhere and ` +
        `every 0/N below is an instrument failure, not a retention result`
    );

    // The R0 control still differs from the shipping rung in TWO ways (framing and profile), so it
    // cannot isolate either. R1 through the hook holds framing constant — same header, same stamp,
    // same body budget — and varies only the profile, which is what makes a KEPT/DROPPED difference
    // between R1 and R2 attributable to summary bridging.
    for (const id of [REAL_ID, HARNESS_ID]) {
      const genRun = hookPost(GENERIC_COMMAND, raw, id);
      if (genRun.reply === null) {
        say(`    id ${String(B(id)).padStart(2)} B, profile Generic:  DECLINED (${genRun.declineReason})`);
      } else {
        const k = entry.markers.map((m) => lfNorm(genRun.body).includes(lfNorm(m.text)));
        say(
          `    id ${String(B(id)).padStart(2)} B, profile Generic:  reply ${B(genRun.reply)} B, retained ${k.filter(Boolean).length}/${k.length}` +
            `  [${entry.markers.map((m, i) => `${m.position ?? i}:${k[i] ? "KEPT" : "DROPPED"}`).join(" ")}]`
        );
      }
      const run = hookPost(command, raw, id);
      if (run.reply === null) {
        say(`    id ${String(B(id)).padStart(2)} B, profile TestRunner: DECLINED (${run.declineReason}) — the model receives the raw ${B(raw)} B payload`);
        continue;
      }
      // Scored two ways. Strict is what the retention harness does. The EOL-normalised score exists
      // because a marker's `text` in markers.json embeds CRLF, so on an LF checkout the strict match
      // fails on line endings alone and reads identically to a dropped marker — §6's trap, pointed at
      // a scoring instrument rather than at a patch anchor.
      const strict = entry.markers.map((m) => run.body.includes(m.text));
      const loose = entry.markers.map((m) => lfNorm(run.body).includes(lfNorm(m.text)));
      say(
        `    id ${String(B(id)).padStart(2)} B, profile TestRunner: reply ${B(run.reply)} B, retained ${strict.filter(Boolean).length}/${strict.length}` +
          ` strict, ${loose.filter(Boolean).length}/${loose.length} EOL-normalised` +
          `  [${entry.markers.map((m, i) => `${m.position ?? i}:${loose[i] ? "KEPT" : "DROPPED"}`).join(" ")}]`
      );
    }
    say();
  }
}

// ---------------------------------------------------------------------------
// Instrument liveness for the two zeros this accounting relies on (§7): prove the redaction stage
// CAN fire on this path, so "0 redaction placeholders" reads as "nothing matched" rather than as a
// dead stage; and prove the sweep's PASSTHROUGH cells are a real verdict.
// ---------------------------------------------------------------------------
say("=".repeat(78));
say("INSTRUMENT LIVENESS");
say();
{
  const base = rawOf("cargo-test-workspace-single-mid");
  const secret = "ghp_" + "A".repeat(36);
  const seeded = base.replace("\n", "\n" + secret + "\n");
  check(seeded !== base, "the redaction liveness probe failed to seed a secret into the payload");
  const seededRun = hookPost(CASES[1].command, seeded, REAL_ID);
  const fired = seededRun.reply !== null && seededRun.body.includes("[manifold:redacted]");
  const leaked = seededRun.reply !== null && seededRun.reply.includes(secret);
  say(`  redaction: seeded a GitHub-token-shaped 40 B string into the payload`);
  say(`     reply emitted        ${seededRun.reply !== null}`);
  say(`     placeholder present  ${fired}`);
  say(`     secret leaked        ${leaked}`);
  check(
    fired,
    "the redaction stage did not fire on a seeded secret, so the 0 B redaction term above is NOT " +
      "evidence that nothing matched — it is indistinguishable from a dead stage"
  );
  check(!leaked, "the seeded secret survived into the reply");
}
say();

// The R1c control is a claim about two profiles agreeing, and an agreement proves nothing if the two
// commands never reached different profiles in the first place. A `git log --stat` that classified as
// `Generic` would make R1c pass trivially and would make §1's attribution worthless — the control and
// a broken control are byte-identical (§7).
//
// So: a payload sized into the band where VcsLog and Generic DISAGREE. 150 lines x 80 B = 12,000 B is
// over VcsLog's 8 KiB byte threshold and under Generic's 16 KiB one, and under both line thresholds
// (120 vs 200). VcsLog must therefore shape it and Generic must decline it. If both do the same thing,
// `git log --stat` is not reaching VcsLog and the control above is vacuous.
{
  const band = Array.from({ length: 150 }, (_, i) => `line ${String(i).padStart(4, "0")} ` + "x".repeat(66)).join("\n");
  say(`  profile selection: a ${B(band)} B / 150-line payload, between VcsLog's 8 KiB and Generic's 16 KiB threshold`);
  const asVcs = hookPost(VCSLOG_COMMAND, band, REAL_ID);
  const asGen = hookPost(GENERIC_COMMAND, band, REAL_ID);
  say(`     ${JSON.stringify(VCSLOG_COMMAND)}     -> ${asVcs.reply === null ? `DECLINED (${asVcs.declineReason})` : `shaped, reply ${B(asVcs.reply)} B`}`);
  say(`     ${JSON.stringify(GENERIC_COMMAND)}   -> ${asGen.reply === null ? `DECLINED (${asGen.declineReason})` : `shaped, reply ${B(asGen.reply)} B`}`);
  check(
    asVcs.reply !== null && asGen.reply === null,
    "in the band where VcsLog and Generic must disagree they did not: VcsLog " +
      `${asVcs.reply === null ? "declined" : "shaped"} and Generic ${asGen.reply === null ? "declined" : "shaped"}. ` +
      "So the two control commands are not reaching two different profiles, and the R1c control above " +
      "is vacuous — every attribution of R2-R1 to summary bridging rests on it"
  );
}
say();

say("=".repeat(78));
if (failures.length === 0) {
  say("ACCOUNTING CLOSES — every identity above holds and every zero has a live instrument.");
} else {
  say(`ACCOUNTING DID NOT CLOSE — ${failures.length} failed check(s):`);
  for (const f of failures) say(`  FAIL  ${f}`);
}

const text = out.join("\n") + "\n";
writeFileSync(join(HERE, "output.txt"), text);
process.stdout.write(text);
process.exit(failures.length === 0 ? 0 : 1);
