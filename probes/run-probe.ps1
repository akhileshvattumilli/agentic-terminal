# Task 1.0 probe runner. Creates a throwaway Claude Code project, registers a PROJECT-LOCAL
# PostToolUse hook pointing at hook-probe.js, runs one headless `claude -p` turn, and leaves the
# captured payloads + the session transcript path behind for inspection.
#
# User-scope config is never touched: no ~/.claude/settings.json, no ~/.claude.json, no
# `claude mcp add`. The scratch directory is disposable and gitignored.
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

$envPrefix = "PROBE_OUT=$scratchFwd/out"
if ($Mode -eq "replace") {
    if (-not $ReplaceFile) { throw "-ReplaceFile is required with -Mode replace" }
    $replaceFwd = ((Resolve-Path $ReplaceFile).Path -replace '\\', '/')
    $envPrefix += " PROBE_MODE=replace PROBE_REPLACE=$replaceFwd"
}

$hookEntry = [ordered]@{
    type    = "command"
    command = "$envPrefix `"$node`" $probesFwd/hook-probe.js"
    timeout = 60
}
$matcherBlock = [ordered]@{ matcher = "Bash"; hooks = @($hookEntry) }
if ($If) { $matcherBlock["if"] = $If }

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

Push-Location $scratch
try {
    $stamp = Get-Date -Format "o"
    # --allowedTools is a CLI flag, so it survives the untrusted-workspace rule that makes CC
    # ignore `permissions.allow` from a project-local settings.json. Hooks from that same file
    # ARE honored (verified), so the probe's instrument works while its permissions would not.
    $out = & claude -p $Prompt --permission-mode acceptEdits --allowedTools "Bash" 2>&1 | Out-String
    $out | Out-File -Encoding utf8 (Join-Path $scratch "claude-stdout.txt")
    [ordered]@{
        probe       = $Name
        started     = $stamp
        cc_version  = (& claude --version) -join " "
        mode        = $Mode
        if_clause   = $If
        prompt      = $Prompt
    } | ConvertTo-Json -Depth 5 | Out-File -Encoding utf8 (Join-Path $scratch "run-meta.json")
}
finally { Pop-Location }

Write-Output "scratch:  $scratch"
Write-Output "payloads: $(@(Get-ChildItem -Path (Join-Path $scratch 'out') -Filter 'payload-*.json' -ErrorAction SilentlyContinue).Count)"
