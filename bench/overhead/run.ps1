<#
.SYNOPSIS
  Task 1.0-oh -- overhead re-baseline for `mfd hook post` under the PostToolUse-only (L2)
  architecture (docs/roadmap/phase-1-headless-shaping-core.md, ruling (d)).

.DESCRIPTION
  Measures `mfd hook post` invoked the way CC 2.1.220 actually invokes hooks on Windows
  (`bash -c '<cmd>'` -- no true exec form; see bench/overhead/early-findings.md section Live
  hook-registration findings), fed a realistic ~30 KB PostToolUse payload on stdin.

  Three arms (per 1.0-oh's acceptance):
    1. as-is                -- the unsigned dev build, no mitigation. Always runnable.
    2. defender-exclusion   -- requires a Windows Defender path exclusion for mfd.exe to
                              ALREADY exist. This script never adds one (that's a manual,
                              policy-gated step -- see "Manual step" below). It only probes
                              whether an exclusion is present and runs the arm if so.
    3. signed               -- requires mfd.exe to already carry a valid Authenticode
                              signature (task 1.8's Azure Trusted Signing). This script
                              never signs anything; it probes Get-AuthenticodeSignature.

  -MatchedUnmatched is scaffolding for probe P4 (does CC 2.1.220 honor a hook `if`
  predicate?). It is NOT a live measurement path: whether the hook spawns at all for a
  "non-matching" command is decided by CC's own permission-rule matcher before mfd is ever
  invoked, so it cannot be observed by directly exec'ing the binary the way this harness
  does for arms 1-3. Passing -MatchedUnmatched prints the intended matched/unmatched
  command pair and the reasoning for why it is deferred, and exits without fabricating a
  number. Wire this up for real once P4 lands (either via a real CC session trace, or by
  noting the unmatched cost is provably ~0 ms once `if` is confirmed honored, since no
  process spawns at all).

.PARAMETER Runs
  Number of measured (post-warmup) iterations. Default 50 (n>=50 warm per acceptance).

.PARAMETER Warmup
  Number of discarded warmup iterations before measuring. Default 5.

.PARAMETER Arm
  Which arm to run: as-is | defender-exclusion | signed. Default as-is.

.PARAMETER MatchedUnmatched
  Print the P4-gated matched/unmatched sub-arm plan instead of measuring anything.

.PARAMETER MfdPath
  Path to the built mfd binary. Defaults to ../../target/release/mfd.exe relative to this
  script (the workspace's standard release output).

.EXAMPLE
  Verified working under Windows PowerShell 5.1 (pwsh/PowerShell 7 is not installed on this
  machine -- do not assume it is on a dev box):
    powershell.exe -File .\run.ps1 -Arm as-is
    powershell.exe -File .\run.ps1 -Arm defender-exclusion
    powershell.exe -File .\run.ps1 -MatchedUnmatched
  Also runs as `.\run.ps1 ...` from an interactive Windows PowerShell 5.1 session in this
  directory.
#>
[CmdletBinding()]
param(
    [int]$Runs = 50,
    [int]$Warmup = 5,
    [ValidateSet('as-is', 'defender-exclusion', 'signed')]
    [string]$Arm = 'as-is',
    [switch]$MatchedUnmatched,
    [string]$MfdPath
)

$ErrorActionPreference = 'Stop'

# $PSScriptRoot is not reliably populated yet when a param() default value expression is
# evaluated on Windows PowerShell 5.1 (observed: "Join-Path : Cannot bind argument to
# parameter 'Path' because it is an empty string" at bind time) -- resolve the default in
# the body instead, where $PSScriptRoot is guaranteed set.
if (-not $MfdPath) {
    $MfdPath = Join-Path $PSScriptRoot '..\..\target\release\mfd.exe'
}

# ---------------------------------------------------------------------------
# P4-gated matched/unmatched plan (no measurement -- see .DESCRIPTION).
# ---------------------------------------------------------------------------
if ($MatchedUnmatched) {
    Write-Host "MatchedUnmatched sub-arm is gated on probe P4 (docs/roadmap/phase-1-headless-shaping-core.md, task 1.0)."
    Write-Host "P4 has not landed at the time this scaffold was built (2026-07-26)."
    Write-Host ""
    Write-Host "Intended plan once P4 lands and 'if' is confirmed honored on the installed CC version:"
    Write-Host '  matched command   (hook registered with e.g. "if": "Bash(git *)"): git log --oneline -20'
    Write-Host "    -> measure identically to the 'as-is' arm below (the hook DOES spawn)."
    Write-Host "  unmatched command (falls outside the registered prefix allowlist): curl https://example.com"
    Write-Host "    -> not measurable by direct binary invocation: the whole point of a matched 'if'"
    Write-Host "       predicate is that CC's own permission-rule matcher decides NOT to spawn the hook"
    Write-Host "       at all, so there is no mfd process for this harness to time. Once P4 confirms the"
    Write-Host "       predicate is honored, the unmatched cost is provably ~0 ms (no spawn) rather than"
    Write-Host "       something to benchmark; what actually needs re-measuring at that point is the"
    Write-Host "       matched arm, and it is identical to arm (1)/(2)/(3) below run against a command"
    Write-Host "       string that matches the registered prefix."
    exit 0
}

$MfdPath = (Resolve-Path $MfdPath -ErrorAction Stop).Path

# Resolve Git Bash explicitly, not whatever "bash" PATH resolution finds first.
# On this machine PATH puts the WSL launcher stub (C:\Windows\System32\bash.exe)
# ahead of Git Bash, and that stub fails with no WSL distro installed. CC 2.1.220
# wraps every hook in Git Bash's /usr/bin/bash -c (early-findings.md), so that is
# the binary this harness must invoke to measure the real path.
$gitBashCandidates = @(
    "$env:ProgramFiles\Git\bin\bash.exe",
    "${env:ProgramFiles(x86)}\Git\bin\bash.exe",
    "$env:LOCALAPPDATA\Programs\Git\bin\bash.exe"
)
$BashPath = $gitBashCandidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $BashPath) {
    Write-Error "Git Bash not found in any known install location. CC 2.1.220 wraps every hook in Git Bash's '/usr/bin/bash -c' on Windows (see early-findings.md); this harness measures that real path and requires Git Bash, not the WSL bash.exe stub."
    exit 1
}
Write-Host "using bash: $BashPath"

$hyperfine = Get-Command hyperfine -ErrorAction SilentlyContinue

# ---------------------------------------------------------------------------
# Arm gating: never fabricate a mitigation that isn't actually in place.
# ---------------------------------------------------------------------------
function Test-DefenderExclusionPresent {
    param([string]$Path)
    try {
        $prefs = Get-MpPreference -ErrorAction Stop
        if (-not $prefs.ExclusionPath) { return $false }
        return ($prefs.ExclusionPath -contains $Path) -or ($prefs.ExclusionPath | Where-Object { $Path -like "$_*" })
    } catch {
        return $null  # Defender module unavailable / insufficient privilege -- unknown, not false.
    }
}

function Test-BinarySigned {
    param([string]$Path)
    $sig = Get-AuthenticodeSignature -FilePath $Path
    return $sig.Status -eq 'Valid'
}

switch ($Arm) {
    'defender-exclusion' {
        $present = Test-DefenderExclusionPresent -Path $MfdPath
        if ($present -ne $true) {
            Write-Host "Arm 'defender-exclusion' SKIPPED: no Windows Defender path exclusion detected for $MfdPath."
            Write-Host "Manual step (this script deliberately does not do this -- policy-gated, dev-only mitigation):"
            Write-Host "  Add-MpPreference -ExclusionPath '$MfdPath'"
            Write-Host "Re-run '.\run.ps1 -Arm defender-exclusion' after adding the exclusion to get real numbers."
            exit 0
        }
        Write-Host "Defender exclusion confirmed present for $MfdPath -- measuring."
    }
    'signed' {
        $signed = Test-BinarySigned -Path $MfdPath
        if (-not $signed) {
            Write-Host "Arm 'signed' SKIPPED: $MfdPath does not carry a valid Authenticode signature."
            Write-Host "This lands with task 1.8 (Azure Trusted Signing wired into the release pipeline)."
            Write-Host "Re-run '.\run.ps1 -Arm signed' against a signed build to get real numbers."
            exit 0
        }
        Write-Host "Valid Authenticode signature confirmed on $MfdPath -- measuring."
    }
    default { }
}

# ---------------------------------------------------------------------------
# ~30 KB PostToolUse payload, matching the live-captured field set
# (crates/mfd/tests/fixtures/post-payload-sample.json, CC 2.1.220) with the
# bulk padded into tool_response.stdout, since that is where a real large
# command's output lives.
#
# Padded as MANY newline-delimited lines, not one unbroken line: crates/shape/src/lib.rs
# only shapes input that is either >200 lines (LINE_THRESHOLD) or >16 KiB AND has more
# lines than HEAD_LINES+TAIL_LINES (80+80=160) to leave a gap to elide. A single ~30 KB
# line trips the byte threshold but has exactly 1 line, so shape() falls back to
# byte-identical passthrough and `mfd hook post` prints nothing -- the measured path
# would silently skip shaping and serialization entirely. This generator produces
# hundreds of short lines so the real shaping path is what gets timed.
# ---------------------------------------------------------------------------
function New-PostPayloadJson {
    param([int]$TargetBytes = 30KB)

    $obj = [ordered]@{
        session_id       = '00000000-0000-4000-8000-000000000000'
        transcript_path  = 'C:\Users\dev\.claude\projects\scratch\t.jsonl'
        cwd              = 'C:\repo'
        prompt_id        = '00000000-0000-4000-8000-000000000001'
        permission_mode  = 'auto'
        effort           = [ordered]@{ level = 'medium' }
        hook_event_name  = 'PostToolUse'
        tool_name        = 'Bash'
        tool_input       = [ordered]@{ command = 'git log --oneline -20'; description = 'Show last 20 commits' }
        tool_response    = [ordered]@{
            stdout           = ''
            stderr           = ''
            interrupted      = $false
            isImage          = $false
            noOutputExpected = $false
        }
        tool_use_id      = 'toolu_bench000000000000000000'
        duration_ms      = 2354
    }

    $baseBytes = [Text.Encoding]::UTF8.GetByteCount(($obj | ConvertTo-Json -Depth 6 -Compress))
    $padTarget = [Math]::Max(0, $TargetBytes - $baseBytes)

    $lines = New-Object System.Collections.Generic.List[string]
    $builtLen = 0
    $i = 0
    while ($builtLen -lt $padTarget) {
        $line = "line {0:D4}: sample shaped-command output filler for the 1.0-oh payload" -f $i
        $lines.Add($line)
        $builtLen += $line.Length + 1
        $i++
    }
    $obj.tool_response.stdout = [string]::Join("`n", $lines)

    return ($obj | ConvertTo-Json -Depth 6 -Compress)
}

$payloadJson = New-PostPayloadJson
$payloadPath = Join-Path $env:TEMP 'mfd-postonly-payload-30k.json'
[IO.File]::WriteAllText($payloadPath, $payloadJson, [Text.UTF8Encoding]::new($false))
Write-Host "payload bytes: $((Get-Item $payloadPath).Length)"

$mfdFwd = $MfdPath -replace '\\', '/'
$payloadFwd = $payloadPath -replace '\\', '/'
# No inner quoting needed: neither path contains a space (Git Bash's own install path is
# the only one that does, and it is never interpolated inside this inner command string).
$bashCmd = "$mfdFwd hook post < $payloadFwd"
$label = "bash -c 'mfd hook post < 30k' (CC-realistic, arm=$Arm)"

# Validate once, before any timed loop, that this payload actually exercises shaping --
# `mfd hook post` prints an empty stdout (fail-open passthrough) when nothing was shaped,
# and an empty/broken payload would be silently indistinguishable from a working one.
Write-Host "validating: does this payload actually get shaped (non-empty stdout expected)..."
$validateOut = & $BashPath -c $bashCmd 2>$null
if (-not $validateOut) {
    Write-Error "mfd hook post produced EMPTY stdout for this payload -- shaping was not exercised (fail-open passthrough). This payload does not exceed crates/shape/src/lib.rs's thresholds; do not trust any timing measured against it."
    exit 1
}
Write-Host "validation OK: $($validateOut.Length) chars of shaped JSON on stdout (shaping path exercised)."

if ($hyperfine) {
    Write-Host "hyperfine found -- using it."
    $resultsFile = Join-Path $env:TEMP "mfd-postonly-$Arm-results.md"
    # -N: hyperfine shlex-parses this command string itself and execs it directly, with NO
    # extra shell layer of its own -- so the process tree is exactly bash.exe -> mfd.exe,
    # matching CC's real invocation and the PowerShell-loop fallback below. Without -N,
    # hyperfine would wrap this in its own default shell, adding a THIRD process layer and
    # measuring something CC does not do.
    & hyperfine -N --warmup $Warmup --runs $Runs `
        --export-markdown $resultsFile `
        --command-name $label `
        "`"$BashPath`" -c `"$bashCmd`""
    Write-Host "results: $resultsFile"
    exit 0
}

# ---------------------------------------------------------------------------
# No hyperfine on PATH: implemented PowerShell timing-loop fallback (n>=50 warm,
# mean/median/min) as the documented substitute -- see the team-lead task assignment for
# 1.0-oh, which asked for this specific fallback when hyperfine is unavailable. The
# process tree this times is identical to the hyperfine -N branch above: PowerShell's
# call operator spawns $BashPath directly (bash.exe -> mfd.exe), no extra shell layer.
# ---------------------------------------------------------------------------
Write-Host "hyperfine not found on PATH -- using the PowerShell timing-loop fallback."

for ($i = 0; $i -lt $Warmup; $i++) {
    & $BashPath -c $bashCmd *> $null
}

$timesMs = New-Object System.Collections.Generic.List[double]
for ($i = 0; $i -lt $Runs; $i++) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    & $BashPath -c $bashCmd *> $null
    $sw.Stop()
    $timesMs.Add($sw.Elapsed.TotalMilliseconds)
}

$sorted = $timesMs | Sort-Object
$mean = ($timesMs | Measure-Object -Average).Average
$mid = [int][Math]::Floor($Runs / 2)
$median = if ($Runs % 2 -eq 0) { ($sorted[$mid - 1] + $sorted[$mid]) / 2 } else { $sorted[$mid] }
$min = $sorted[0]
$max = $sorted[$sorted.Count - 1]

$row = [PSCustomObject]@{
    Arm    = $Arm
    Runs   = $Runs
    Warmup = $Warmup
    MeanMs = [Math]::Round($mean, 1)
    MedianMs = [Math]::Round($median, 1)
    MinMs  = [Math]::Round($min, 1)
    MaxMs  = [Math]::Round($max, 1)
}
$row | Format-Table -AutoSize

$resultsFile = Join-Path $env:TEMP "mfd-postonly-$Arm-results.md"
@"
| Command | Mean [ms] | Median [ms] | Min [ms] | Max [ms] | N | Warmup |
|:---|---:|---:|---:|---:|---:|---:|
| ``$label`` | $($row.MeanMs) | $($row.MedianMs) | $($row.MinMs) | $($row.MaxMs) | $Runs | $Warmup |
"@ | Set-Content -Path $resultsFile -Encoding utf8

Write-Host "results: $resultsFile"
