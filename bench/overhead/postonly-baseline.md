# Task 1.0-oh -- overhead re-baseline under PostToolUse-only (L2)

Measures `mfd hook post` the way CC 2.1.220 actually invokes it on Windows: wrapped in Git
Bash (`bash -c '<cmd>'` -- no true exec form; see `bench/overhead/early-findings.md`
Live hook-registration findings), fed a realistic ~30 KB PostToolUse payload on stdin. This
supersedes the P0 `hook pre` (PreToolUse) numbers in `spawn-bench-*-results.md` for the
purpose of the section 12 gate: v2 dropped L1, so PreToolUse no longer registers at all and only
`hook post`'s cost is real per `docs/roadmap/phase-1-headless-shaping-core.md` ruling (d).

No code change is gated on this task -- it exists to give the section 12 gate a real number to
weigh the token win against.

## Harness

`bench/overhead/run.ps1`. Reuses the P0 method (scratch-project realism, ~30 KB payload,
n>=50 warm) against the new PostToolUse-only invocation path.

Verified working under **Windows PowerShell 5.1** (`pwsh`/PowerShell 7 is not installed on this
machine -- do not assume it is on a dev box):

```powershell
powershell.exe -File .\run.ps1 -Arm as-is                 # always runnable
powershell.exe -File .\run.ps1 -Arm defender-exclusion    # runs only if an exclusion already exists
powershell.exe -File .\run.ps1 -Arm signed                # runs only if mfd.exe already carries a valid signature
powershell.exe -File .\run.ps1 -MatchedUnmatched          # prints the P4-gated plan; measures nothing
```
(Also runs as `.\run.ps1 ...` from an interactive Windows PowerShell 5.1 session in this
directory.)

Parameters: `-Runs` (default 50), `-Warmup` (default 5), `-MfdPath` (defaults to
`../../target/release/mfd.exe`, resolved in the script **body**, not the `param()` default
expression -- `$PSScriptRoot` was observed empty at parameter-bind time on this machine's
Windows PowerShell 5.1, which crashed `Join-Path` before the script even started).

Payload: a ~30 KB JSON document matching the live-captured PostToolUse field set
(`crates/mfd/tests/fixtures/post-payload-sample.json`, CC 2.1.220), padded via
`tool_response.stdout` -- the field where a real large command's output actually lives, unlike
P0's PreToolUse generator which padded `tool_input.description`. **The padding is hundreds of
newline-delimited lines, not one unbroken line:** `crates/shape/src/lib.rs` only truncates input
that either exceeds 200 lines or exceeds 16 KiB *and* has more lines than
`HEAD_LINES+TAIL_LINES` (160) to leave a gap to elide. A single giant line trips the byte
threshold but has exactly one line, so `shape()` falls back to byte-identical passthrough and
`mfd hook post` prints nothing -- an earlier version of this payload made exactly that mistake
(see "Correction" below). The harness now **validates once, before any timed loop**, that the
invocation produces non-empty stdout (i.e. shaping actually fired) and refuses to measure
otherwise.

Timing method: the harness probes for `hyperfine` on `PATH` first. **None was installed on this
machine at task time**, so all numbers below come from the PowerShell timing-loop fallback:
`Warmup` discarded iterations, then `Runs` measured iterations timed with
`System.Diagnostics.Stopwatch` around `& $BashPath -c $bashCmd`, reporting mean, median
(interpolated on even N), min, and max. If `hyperfine` is later installed, the harness switches
to it automatically (invoked with `-N` -- see "Process tree" below) and writes results to the
same `%TEMP%\mfd-postonly-<arm>-results.md` path -- no flag needed. Generated payload and results
files are written to `$env:TEMP`, never into this tracked directory (this task does not own
`.gitignore`, so nothing generated is left for git to see).

**Process tree, and why it matters:** both the `hyperfine` branch (`-N`, which makes hyperfine
shlex-parse the command itself and exec it directly, with no shell layer of its own) and the
PowerShell-loop fallback (`& $BashPath -c $bashCmd`, PowerShell's call operator spawning
`bash.exe` directly) produce the *same* two-process tree: `bash.exe -> mfd.exe`. That is exactly
CC's real invocation (`bash -c '<hookcommand>'`, one shell, one child) -- neither path adds an
extra intermediary shell that would inflate the number relative to production.

**Git Bash, not PATH `bash`:** on this machine, `bash` resolves first to the WSL launcher stub
(`C:\Windows\System32\bash.exe`), which fails outright with no WSL distro installed. CC 2.1.220
wraps hooks in Git Bash specifically (per the 0.1 live finding), so the harness resolves Git
Bash explicitly from known install locations rather than trusting `PATH` order.

## Arms

1. **as-is** -- the unsigned dev build (`cargo build --release -p mfd`), no mitigation. Always
   runnable; this is the number below.
2. **defender-exclusion** -- requires a Windows Defender path exclusion for `mfd.exe` to
   *already* exist. **The harness never adds one** -- that is a manual, policy-gated step (this
   is a corporate-managed endpoint):
   ```powershell
   Add-MpPreference -ExclusionPath 'C:\path\to\mfd.exe'
   ```
   The harness only probes `Get-MpPreference` for an existing match and runs the arm if present;
   otherwise it prints the manual step and exits without a number.
3. **signed** -- requires `mfd.exe` to already carry a valid Authenticode signature (lands with
   task 1.8's Azure Trusted Signing pipeline). The harness never signs anything; it probes
   `Get-AuthenticodeSignature` and runs the arm only if `Status -eq 'Valid'`.

**Matched-vs-unmatched sub-arms** (`-MatchedUnmatched`): scaffolded per the acceptance criteria,
gated on probe P4 (does CC 2.1.220 honor a hook `if` predicate?). P4 has not landed as of this
writing. This sub-arm is not a live measurement path even once P4 resolves: whether the hook
spawns at all for a "non-matching" command is decided by CC's own permission-rule matcher
*before* `mfd` is ever invoked, so a harness that directly execs the binary cannot observe the
non-spawn case -- it can only assert that an unmatched command costs ~0 ms once `if` is
confirmed honored (no process spawns). Running `-MatchedUnmatched` prints this reasoning and the
intended matched/unmatched command pair; it does not fabricate numbers.

## Results

Machine: dev laptop, Windows 11 Pro 10.0.26200 (corporate-managed, endpoint protection
active) -- same machine as `early-findings.md` and the P0 spawn-bench results.
CC version: 2.1.220 (matches every prior measurement in this directory).
Date: 2026-07-26. Binary: `target/release/mfd.exe`, freshly built for this task
(`cargo build --release -p mfd`), unsigned, no Defender exclusion.

| Arm | Command | Mean [ms] | Median [ms] | Min [ms] | Max [ms] | N | Warmup |
|:---|:---|---:|---:|---:|---:|---:|---:|
| **as-is** | `bash -c 'mfd hook post < 30k'` (CC-realistic, shaping path validated non-empty) | 170.5 | 168.1 | 157.6 | 194.0 | 50 | 5 |
| defender-exclusion | -- | -- | -- | -- | -- | -- | -- |
| signed | -- | -- | -- | -- | -- | -- | -- |
| matched (if P4: honored) | -- | -- | -- | -- | -- | -- | -- |
| unmatched (if P4: honored) | -- | -- | -- | -- | -- | -- | -- |

**measurements pending probe P4** for the matched/unmatched rows, and pending the manual
mitigation steps above for the `defender-exclusion` and `signed` rows. No number in this table
past the `as-is` row is fabricated or estimated -- they are left blank until they can be measured
for real.

### Correction (post-review)

The number first recorded here (mean 189.6 ms) was measured against a payload that did **not**
actually exercise shaping: the padding was one unbroken ~30 KB line, which trips
`crates/shape/src/lib.rs`'s byte threshold but has only one line, so `shape()` fell back to
byte-identical passthrough and `mfd hook post` printed nothing. That number was therefore timing
JSON parsing + a no-op shape check + fail-open passthrough, not the real shaping + re-serialization
path a genuinely noisy command would trigger. The harness was fixed to pad with hundreds of
newline-delimited lines and to validate non-empty stdout before timing anything; **170.5 ms mean
is the corrected, shaping-exercised number** and supersedes 189.6 ms. The gap between the two
(170.5 ms vs. 189.6 ms -- the shaped run is actually *faster* on this small a payload) says
shaping's own CPU cost is not the dominant term here; process-spawn overhead is, consistent with
`early-findings.md`'s conclusion that this machine's spawn floor (~35 ms, doubled across two
processes here) dominates over anything `mfd` computes in-process.

### Derived per-Bash-command budget (as-is arm)

Since v2 dropped the PreToolUse hook (L1 is dead, `docs/roadmap/phase-1-headless-shaping-core.md`
ruling (d)), a Bash command under the shipped L2-only architecture pays **one** hook spawn, not
two. The `as-is` mean above (170.5 ms) *is* that per-command budget as currently measured on this
machine -- no further arithmetic needed, since only `hook post` fires.

### Honest comparison to the P0 (PreToolUse) numbers

This number (170.5 ms mean, single `hook post` spawn, shaping path exercised) is still **higher**,
not lower, than P0's single-hook `hook pre` bash-wrapped mean of 139.2 ms
(`spawn-bench-wrapped-results.md`), even though v2 removed a whole hook registration. Two
candidate, unconfirmed explanations, stated as candidates rather than conclusions:

- **Cold verdict, not warm:** `mfd.exe` was rebuilt fresh for this task; endpoint protection has
  not yet accumulated any reputation/verdict cache for this exact binary, unlike the P0 build
  which had been on disk longer by the time 0.7 ran. `early-findings.md` itself predicts Defender
  verdict caching "may close some of this naturally over days" -- this run is day 0 for the new
  binary.
- **Measurement-method overhead:** this harness times `& $BashPath -c $bashCmd` from inside a
  PowerShell host via `Stopwatch`, whereas the P0 wrapped number came from `hyperfine` invoking
  the same shape of command directly. Any difference between "PowerShell's own process-launch
  path to `bash.exe`" and "hyperfine's own runner" is unmeasured here and could account for part
  of the gap.

Do not average these two numbers or treat either as superseding the other silently: they were
taken on different days, against different binaries, with different measurement tools. Re-running
`-Arm as-is` after `hyperfine` is installed will isolate the measurement-method variable (the
harness already uses `hyperfine -N` when present, for exactly this reason); a same-day re-run
isolates the verdict-cache variable. Neither has been done yet -- this is recorded as a known
gap, not resolved.

## Files

- `bench/overhead/run.ps1` -- the harness (this task's owned file).
- `%TEMP%\mfd-postonly-payload-30k.json` -- the generated ~30 KB PostToolUse payload
  (regenerated on every run; never written into this tracked directory).
- `%TEMP%\mfd-postonly-<arm>-results.md` -- per-arm results table, written by the harness.
