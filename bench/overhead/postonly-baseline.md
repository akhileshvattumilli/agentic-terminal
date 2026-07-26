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

```powershell
pwsh ./run.ps1 -Arm as-is                 # always runnable
pwsh ./run.ps1 -Arm defender-exclusion    # runs only if an exclusion already exists
pwsh ./run.ps1 -Arm signed                # runs only if mfd.exe already carries a valid signature
pwsh ./run.ps1 -MatchedUnmatched          # prints the P4-gated plan; measures nothing
```

Parameters: `-Runs` (default 50), `-Warmup` (default 5), `-MfdPath` (defaults to
`../../target/release/mfd.exe`).

Payload: a ~30 KB JSON document matching the live-captured PostToolUse field set
(`crates/mfd/tests/fixtures/post-payload-sample.json`, CC 2.1.220), padded via
`tool_response.stdout` -- the field where a real large command's output actually lives, unlike
P0's PreToolUse generator which padded `tool_input.description`.

Timing method: the harness probes for `hyperfine` on `PATH` first. **None was installed on this
machine at task time**, so all numbers below come from the PowerShell timing-loop fallback the
acceptance criteria call for: `Warmup` discarded iterations, then `Runs` measured iterations
timed with `System.Diagnostics.Stopwatch` around `& $BashPath -c $bashCmd`, reporting mean,
median (interpolated on even N), min, and max. If `hyperfine` is later installed, the harness
switches to it automatically and writes the same `postonly-<arm>-results.md` filename via
`--export-markdown` -- no flag needed.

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

Machine: `GSS-LT-0167`, Windows 11 Pro 10.0.26200 (corporate-managed, endpoint protection
active) -- same machine as `early-findings.md` and the P0 spawn-bench results.
CC version: 2.1.220 (matches every prior measurement in this directory).
Date: 2026-07-26. Binary: `target/release/mfd.exe`, freshly built for this task
(`cargo build --release -p mfd`), unsigned, no Defender exclusion.

| Arm | Command | Mean [ms] | Median [ms] | Min [ms] | Max [ms] | N | Warmup |
|:---|:---|---:|---:|---:|---:|---:|---:|
| **as-is** | `bash -c 'mfd hook post < 30k'` (CC-realistic) | 189.6 | 181.8 | 157.0 | 294.5 | 50 | 5 |
| defender-exclusion | -- | -- | -- | -- | -- | -- | -- |
| signed | -- | -- | -- | -- | -- | -- | -- |
| matched (if P4: honored) | -- | -- | -- | -- | -- | -- | -- |
| unmatched (if P4: honored) | -- | -- | -- | -- | -- | -- | -- |

**measurements pending probe P4** for the matched/unmatched rows, and pending the manual
mitigation steps above for the `defender-exclusion` and `signed` rows. No number in this table
past the `as-is` row is fabricated or estimated -- they are left blank until they can be measured
for real.

### Derived per-Bash-command budget (as-is arm)

Since v2 dropped the PreToolUse hook (L1 is dead, `docs/roadmap/phase-1-headless-shaping-core.md`
ruling (d)), a Bash command under the shipped L2-only architecture pays **one** hook spawn, not
two. The `as-is` mean above (189.6 ms) *is* that per-command budget as currently measured on this
machine -- no further arithmetic needed, since only `hook post` fires.

### Honest comparison to the P0 (PreToolUse) numbers

This number (189.6 ms mean, single `hook post` spawn) is **higher**, not lower, than P0's
single-hook `hook pre` bash-wrapped mean of 139.2 ms (`spawn-bench-wrapped-results.md`), even
though v2 removed a whole hook registration. Two candidate, unconfirmed explanations, stated as
candidates rather than conclusions:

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
`-Arm as-is` after `hyperfine` is installed will isolate the measurement-method variable; a
same-day re-run isolates the verdict-cache variable. Neither has been done yet -- this is
recorded as a known gap, not resolved.

## Files

- `bench/overhead/run.ps1` -- the harness (this task's owned file).
- `bench/overhead/postonly-payload-30k.json` -- the generated ~30 KB PostToolUse payload
  (regenerated on every run; not hand-edited).
- `bench/overhead/postonly-<arm>-results.md` -- per-arm results table, written by the harness.
