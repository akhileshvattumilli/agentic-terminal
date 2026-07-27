# Task 1.0 probe runner. Creates a throwaway Claude Code project, registers a PROJECT-LOCAL
# PostToolUse hook pointing at hook-probe.js, runs one headless `claude -p` turn, and leaves the
# captured payloads + the session transcript path behind for inspection.
#
# User-scope config is never touched: no ~/.claude/settings.json, no ~/.claude.json, no
# `claude mcp add`. The scratch directory is disposable and gitignored.
#
# ASCII only, deliberately: PowerShell 5.1 reads a .ps1 without a BOM as ANSI, so a stray
# non-ASCII character (an em dash in a comment, say) becomes mojibake and can break tokenizing.
#
#   .\run-probe.ps1 -Name p1-truncation -Prompt "..."
#   .\run-probe.ps1 -Name p2-replacement -Prompt "..." -Mode replace -ReplaceFile big.txt
#   .\run-probe.ps1 -Name p4-if -Prompt "..." -If "Bash(git *)"

param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$Prompt,
    [ValidateSet("capture", "replace")][string]$Mode = "capture",
    [string]$ReplaceFile = "",
    [string]$If = "",
    [int]$TimeoutSec = 600
)

$ErrorActionPreference = "Stop"
$probesDir = $PSScriptRoot
# Hook command paths MUST use forward slashes: CC wraps every hook in `/usr/bin/bash -c` on
# Windows and bash eats backslashes, so a backslash path silently never fires (P0 finding).
$probesFwd = $probesDir -replace '\\', '/'
$scratch = Join-Path $probesDir "scratch-$Name"
$scratchFwd = ($scratch -replace '\\', '/')

if (Test-Path $scratch) { Remove-Item -Recurse -Force $scratch }
New-Item -ItemType Directory -Force -Path (Join-Path $scratch ".claude") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $scratch "out") | Out-Null

$node = "C:/Program Files/nodejs/node.exe"
if (-not (Test-Path $node)) { throw "node.exe not found at $node" }

$replaceEnv = ""
if ($Mode -eq "replace") {
    if (-not $ReplaceFile) { throw "-ReplaceFile is required with -Mode replace" }
    $replaceFwd = ((Resolve-Path $ReplaceFile).Path -replace '\\', '/')
    $replaceEnv = " PROBE_MODE=replace PROBE_REPLACE=`"$replaceFwd`""
}

$hookEntry = [ordered]@{
    type    = "command"
    # Every path is quoted: bash expands these, and an unquoted Windows path breaks the moment a
    # scratch or repo directory contains a space.
    command = "PROBE_OUT=`"$scratchFwd/out`"$replaceEnv `"$node`" `"$probesFwd/hook-probe.js`""
    timeout = 60
}
# `if` goes on the HOOK ENTRY, never on the matcher group. Probe P4 established that CC 2.1.220
# silently IGNORES a group-level `if` while honoring an entry-level one, which is almost
# certainly what P0 measured when it concluded the predicate was unsupported. Putting it in the
# wrong place here would let a future re-run (or the 1.10 cross-version job) reproduce that
# false negative verbatim.
if ($If) { $hookEntry["if"] = $If }
$matcherBlock = [ordered]@{ matcher = "Bash"; hooks = @($hookEntry) }

$settings = [ordered]@{
    hooks = [ordered]@{ PostToolUse = @($matcherBlock) }
}
# WriteAllText with a BOM-less encoder, not Out-File -Encoding utf8: PowerShell 5.1 emits a
# UTF-8 BOM, and a settings file nobody can be sure CC parses is not a probe, it is a confound.
[System.IO.File]::WriteAllText(
    (Join-Path $scratch ".claude\settings.json"),
    ($settings | ConvertTo-Json -Depth 10),
    (New-Object System.Text.UTF8Encoding($false))
)

$stamp = Get-Date -Format "o"
# Run as a job so -TimeoutSec is actually enforced. A probe session that hangs would otherwise
# block forever with no output and no diagnosis, and for a measurement harness that is the worst
# failure mode: you cannot tell a hang from a slow model.
$job = Start-Job -ScriptBlock {
    param($dir, $prompt)
    Set-Location $dir
    & claude -p $prompt --permission-mode acceptEdits --allowedTools "Bash" 2>&1 | Out-String
} -ArgumentList $scratch, $Prompt

if (Wait-Job $job -Timeout $TimeoutSec) {
    $out = Receive-Job $job | Out-String
}
else {
    Stop-Job $job
    $out = "PROBE TIMED OUT after $TimeoutSec s. No result; treat any captured payloads as partial."
    Write-Warning $out
}
Remove-Job $job -Force

$out | Out-File -Encoding utf8 (Join-Path $scratch "claude-stdout.txt")
[ordered]@{
    probe      = $Name
    started    = $stamp
    cc_version = (& claude --version) -join " "
    mode       = $Mode
    if_clause  = $If
    prompt     = $Prompt
} | ConvertTo-Json -Depth 5 | Out-File -Encoding utf8 (Join-Path $scratch "run-meta.json")

Write-Output "scratch:  $scratch"
Write-Output "payloads: $(@(Get-ChildItem -Path (Join-Path $scratch 'out') -Filter 'payload-*.json' -ErrorAction SilentlyContinue).Count)"
