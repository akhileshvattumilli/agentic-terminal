# Wave 3 briefs — tasks 2.7, 2.9a, 2.11 (one file, three sections)

Ordered 2026-08-04, after 2.6 cleared (`docs/p1-step1-rulings.md` final section — READ IT: the
threshold-crossing mechanism, L2's still-open isatty question, and the Wave 2 handoff notes are
context for all three legs). Base: `p1-l2-mcp` @ `8095992`. Three concurrent legs, file-disjoint
by the ownership below; you never coordinate with the other legs; conflicts are the
orchestrator's problem. Everything in `docs/agent-workflow.md` applies in full (scratch prefixes:
`pty27-*` / `pty29-*` / `pty211-*`; landed-AND-compiled proofs; want/got batteries; freeze-under-
review; the reconcile-before-acting rule for message crossings). Suite baseline at base:
**442/0/4** workspace, clippy `-D warnings` clean (also with `-p manifoldd --features
win32-fault-injection`: 98/0/3), Linux typecheck clean — all stay green at every reported commit.
LOCAL-ONLY; never the `claude` CLI; kill everything you spawn incl. console hosts.

Shared platform facts (do not re-derive): the frozen 2.4/2.5 surface is your input —
`Terminal::subscribe() -> EventStream` of `PtyEvent::{Output(Arc<[u8]>), Resized{epoch,size}}`,
`vt_grid::{GridCore, VtGrid, GridHealth, Snapshot}`. There is NO startup DSR query
(INHERIT_CURSOR off — spike 2.2's deadlock was flag-induced; see `spawn/mod.rs`'s amendment).
Modes 2048/2026 are unsupported by ConPTY. A lagged grid is a counted hole (`GridHealth`), never
silent. ConPTY deletes blank lines and rewrites viewports (2.6's record) — fixtures must name
host AND flags, and byte-level assumptions about "what the program printed" must survive that.

---

## Task 2.7 — OSC133 A/B/C/D anchors (`crates/manifoldd/src/osc133.rs`)

Roadmap 2.7, Size L. The scanner runs on the RAW byte stream beside the grid — deliberately NOT
through the VT crate, so the 2.5 crate choice stays reversible.

Build: an incremental scanner consuming `PtyEvent::Output` chunks (carry state across chunk
boundaries — the 2.4 DSR responder's 3-byte carry is the pattern, but OSC sequences are longer:
handle a sequence split at ANY byte position, and prove it with a split-at-every-offset test) that
recognizes OSC 133;A (prompt start), B (prompt end), C (pre-execution), D;exit (command end) with
both ST (`ESC \`) and BEL terminators. Output: bounded command envelopes {prompt span, command
span, output span, exit code} exposed as a stream/accessor for 2.8 to consume — design the
envelope type as the thing `diff-since-mark` will anchor on.

Acceptance (roadmap): a fixture stream carrying OSC133 around 3 bash commands yields exactly 3
bounded envelopes with correct D exit codes. Fixtures: synthesize the bash/zsh shapes from the
OSC133 spec (document which shell emitted the pattern you synthesize — cite the spec/reference
emitters); malformed/hostile arms (unterminated OSC, interleaved output, D without C, nested A
after A) must degrade to explicit `Malformed`/orphan states, never panic, never silently swallow
an envelope. "Does anything conclude from an absence": an envelope that never closes must be
reportable as open/aborted — silence is not completion.

THE POWERSHELL SPIKE (promote from descoped to spike-then-decide): investigate what PSReadLine /
Windows Terminal shell-integration actually emit on this machine — capture a real PowerShell
session through the 2.4 machinery with any available OSC133 integration enabled (PSReadLine's
`Enable-ExperimentalFeature`/profile hooks or Windows Terminal's shellIntegration escapes — read
their docs via WebFetch/WebSearch, cite versions). DECIDE: support now / support with documented
caveats / keep descoped with the evidence recorded. The decision is yours; log the evidence in
`daemon/spikes/osc133-powershell.md`.

Also yours (the 2.5 handoff item): add the comment on `vt_grid.rs`'s `GridCore::resize` clamp —
it guards a currently-public API against a currently-constructible value (`TermSize` fields are
pub; 2.7/2.9 are direct callers); any "unused guard" pruning must argue against that live path.
One comment, no code change.

YOURS: `src/osc133.rs` (+ submodule dir if needed), one `pub mod` line in `lib.rs`, tests,
`daemon/spikes/osc133-powershell.md`, the one vt_grid.rs comment. NOT YOURS: everything else —
notably `src/input_state*` (2.9a's namespace), `src/recorder.rs` (2.11's), `spawn/**`,
`vt_grid.rs` beyond the one comment, `crates/protocol/**`.

---

## Task 2.9a — input-state feasibility spike (`daemon/spikes/input-state-2.9a/`)

Roadmap 2.9a, Size S — a SPIKE: fixtures + a finding, not a product module. 2.9b (the real
module) is ordered separately on your finding.

The question: can the layered signal — OSC133 phase (C=executing, D+A/B=at-prompt) + cursor
position + output quiescence, read over the grid — distinguish `running` / `awaiting-input` /
`at-prompt` on the three capped wedges: **password prompt, y/N confirm, pager**? Hardest first;
the roadmap caps 2.9b at these three, so your job is to establish whether the signals suffice
and WHICH signal disambiguates each wedge, against static fixtures.

Method: capture real fixtures through the 2.4 machinery (host+flags named, 3-run stability per
the 2.6 protocol) for each wedge: a password-style prompt (e.g. a small Rust/Node fixture bin
reading without echo — you own your fixture programs), a y/N confirm, a pager (`more.com` is
native; document what you use), **and ≥1 PowerShell/Windows-native prompt (Read-Host, a
credential prompt if capturable headlessly, `pause`)** — the roadmap mandates the PowerShell arm.
Feed the captures through `GridCore` and record, per fixture, the observable trajectory:
cursor position, quiescence timing, screen tail text, OSC133 phase (present only if the shell
integration emits it — for bare fixtures there will be none; SAY SO, that is a finding about the
layered signal's availability, not a gap to hide). Then the verdict per wedge: which signal(s)
distinguish it from `running`, with the fixture data as evidence — and the negative fixture
(a busy program that LOOKS quiet) the roadmap's regression note implies.

Deliverables: `daemon/spikes/input-state-2.9a/` (fixtures + capture tooling, detached crate if
Rust) and `daemon/spikes/input-state-2.9a.md` (the finding: per-wedge verdict table, signal
availability matrix, the negative fixture, and your recommended 2.9b detector shape). STOP AND
REPORT rather than stretch: if a wedge cannot be distinguished from static fixtures, that is the
finding — 2.9b's design needs to know it, not have it papered over.

YOURS: `daemon/spikes/input-state-2.9a/**`, `daemon/spikes/input-state-2.9a.md`. NOT YOURS:
`crates/**` (you consume vt_grid read-only from tests/tools in your spike dir), everything else.

---

## Task 2.11 — asciicast v3 recorder (`crates/manifoldd/src/recorder.rs`)

Roadmap 2.11, Size M. A hand-rolled NDJSON writer over serde_json — research-verified: NO v3
crate exists (the `asciicast` crate is v2-only). Format: header line (v3: `{"version": 3, "term":
{"cols", "rows", ...}, "timestamp", ...}` — verify the current v3 spec via WebFetch of the
asciinema docs, cite the revision) + event lines `[interval, code, data]` with DELTA timing and
error diffusion per the spec's own guidance (accumulate the rounding error, don't drop it).
Consumes a session's `PtyEvent` stream: Output → `"o"` events; Resized → the v3 resize event
(`"r"`, per spec); marker events `"m"` are the seam 2.7's envelopes will feed — build the API
(`note_marker(label)`) but do NOT depend on 2.7's types (it is a concurrent leg).

Timing source: the recorder is driven by the daemon, so take timestamps via an injected clock
(`FnMut() -> Duration` or equivalent) — the project bans `Date::now`-style ambient time in tests
for determinism; your tests drive the clock by hand and assert exact intervals including the
error-diffusion behavior at sub-millisecond precision (the spec's own example is the test).

Acceptance: output validates against the v3 schema — write the validator as a test (parse every
line, assert header fields, event shapes, monotonic time). Replay in the real asciinema player is
best-effort: if it needs installs/accounts, SKIP IT and record why — the schema validation is the
hard gate; a committed sample cast (from a real short PTY session via the 2.4 machinery,
host+flags named) is the artifact a human can drag into the web player later.

YOURS: `src/recorder.rs`, one `pub mod` line in `lib.rs`, tests, one committed sample cast under
`tests/fixtures/casts/`. NOT YOURS: `src/osc133.rs` (2.7's), `daemon/spikes/input-state*`
(2.9a's), `spawn/**`, `vt_grid.rs`, `crates/protocol/**`.

---

## Reports (all three)

Via SendMessage to "main": status; SHAs; per-acceptance verification with pasted output;
bite/battery table (want/got form) with landed-AND-compiled proofs; product-diff audit
(`git diff 8095992 --stat`) against your ownership; concluding-from-absence answer; anything
noticed but deliberately not changed. Escalate rather than guess. Freeze on report.
