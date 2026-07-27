# Expands a multi-registration probe settings template into a scratch project.
#
# run-probe.ps1 builds its own single-hook settings, but P4 (three `if` placements) and P7
# (PostToolUse + PostToolUseFailure) need several registrations at once, which is easier to read
# as a committed template than to assemble in PowerShell. The templates carry two placeholders,
# __PROBES__ and __SCRATCH__, so no absolute path is baked into a committed file and re-running a
# probe from a different checkout cannot silently point the hooks at someone else's directory.
#
# ASCII only, for the same reason run-probe.ps1 is: PowerShell 5.1 reads a BOM-less .ps1 as ANSI.
#
#   .\gen-probe-settings.ps1 -Template p4-settings.json -Name p4-if -OutDirs out-control,out-group,out-entry
#   .\gen-probe-settings.ps1 -Template p7-settings.json -Name p7-failure -OutDirs out-success,out-failure

param(
    [Parameter(Mandatory = $true)][string]$Template,
    [Parameter(Mandatory = $true)][string]$Name,
    [string[]]$OutDirs = @("out")
)

$ErrorActionPreference = "Stop"
$probesDir = $PSScriptRoot
$scratch = Join-Path $probesDir "scratch-$Name"

New-Item -ItemType Directory -Force -Path (Join-Path $scratch ".claude") | Out-Null
foreach ($d in $OutDirs) { New-Item -ItemType Directory -Force -Path (Join-Path $scratch $d) | Out-Null }

$body = (Get-Content (Join-Path $probesDir $Template) -Raw).
    Replace("__PROBES__", ($probesDir -replace '\\', '/')).
    Replace("__SCRATCH__", ($scratch -replace '\\', '/'))

# BOM-less, for the same reason run-probe.ps1 is: a settings file nobody can be sure CC parses is
# not a probe, it is a confound.
[System.IO.File]::WriteAllText(
    (Join-Path $scratch ".claude\settings.json"),
    $body,
    (New-Object System.Text.UTF8Encoding($false))
)

Write-Output $scratch
