<#
.SYNOPSIS
  On-demand Cargo build-cache usage reporter and cleanup script for openagent.

.DESCRIPTION
  Reports disk usage for the workspace target directory (respecting CARGO_TARGET_DIR),
  the standalone spikes/terminal-emulator target directory, and the Cargo dependency
  registry (read-only; never deleted).

  When one or more cleanup switches are supplied, runs Cargo-supported cleanup commands
  (`cargo clean --profile ...` / `cargo clean --manifest-path ...`) instead of manually
  deleting hashed build directories. Always requires explicit confirmation before deleting
  unless -Yes is passed. Never runs automatically before builds.

.PARAMETER Dev
  Clean the dev profile artifacts (`cargo clean --profile dev`).

.PARAMETER Release
  Clean the release profile artifacts (`cargo clean --profile release`).

.PARAMETER Spike
  Clean the standalone terminal-emulator spike target (`spikes/terminal-emulator`).

.PARAMETER CleanSmokeShots
  Remove older PNG screenshots under `<target-dir>/smoke-shots`, keeping the newest
  -KeepSmokeShots file(s) (default: 1).

.PARAMETER KeepSmokeShots
  Number of newest PNG screenshots to preserve when -CleanSmokeShots or -All is used.
  Default: 1.

.PARAMETER All
  Shorthand for -Dev -Release -Spike -CleanSmokeShots. Preserves the Cargo registry
  and the newest -KeepSmokeShots screenshot(s).

.PARAMETER DryRun
  Show the exact cleanup commands and files that would be removed without deleting anything.

.PARAMETER Yes
  Skip the interactive confirmation prompt (for intentional scripted use).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/clean-target.ps1

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/clean-target.ps1 -Release -DryRun

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/clean-target.ps1 -All -DryRun

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/clean-target.ps1 -Release -Spike -CleanSmokeShots
#>
[CmdletBinding()]
param(
    [switch]$Dev,
    [switch]$Release,
    [switch]$Spike,
    [switch]$CleanSmokeShots,
    [ValidateRange(0, 100)]
    [int]$KeepSmokeShots = 1,
    [switch]$All,
    [switch]$DryRun,
    [switch]$Yes
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$manifestPath = Join-Path $root 'Cargo.toml'
$spikeManifest = Join-Path $root 'spikes\terminal-emulator\Cargo.toml'
$spikeTarget = Join-Path $root 'spikes\terminal-emulator\target'

function Resolve-FromRoot {
    param([Parameter(Mandatory = $true)][string]$Path)
    if ([System.IO.Path]::IsPathRooted($Path)) {
        return [System.IO.Path]::GetFullPath($Path)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $root $Path))
}

function Get-DirBytes {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return [int64]0 }
    $measure = Get-ChildItem -LiteralPath $Path -Recurse -File -Force -ErrorAction SilentlyContinue |
        Measure-Object -Property Length -Sum
    if ($null -eq $measure -or $null -eq $measure.Sum) { return [int64]0 }
    return [int64]$measure.Sum
}

function Format-Size {
    param([int64]$Bytes)
    if ($Bytes -ge 1GB) {
        return ('{0:N2} GB ({1:N1} MB)' -f ($Bytes / 1GB), ($Bytes / 1MB))
    }
    return ('{0:N1} MB' -f ($Bytes / 1MB))
}

$targetDir = if ($env:CARGO_TARGET_DIR) {
    Resolve-FromRoot -Path $env:CARGO_TARGET_DIR
} else {
    Join-Path $root 'target'
}
$smokeDir = Join-Path $targetDir 'smoke-shots'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$registryDir = Join-Path $cargoHome 'registry'

function Show-UsageReport {
    param([string]$Heading)
    Write-Host "`n=== $Heading ==="
    Write-Host ("Target dir    : {0} -> {1}" -f $targetDir, (Format-Size (Get-DirBytes $targetDir)))
    foreach ($sub in @('debug', 'release', 'doc', 'criterion', 'smoke-shots')) {
        $subPath = Join-Path $targetDir $sub
        if (Test-Path -LiteralPath $subPath) {
            $bytes = Get-DirBytes $subPath
            Write-Host ("  {0,-12}: {1}" -f $sub, (Format-Size $bytes))
            $incPath = Join-Path $subPath 'incremental'
            if (Test-Path -LiteralPath $incPath) {
                $incBytes = Get-DirBytes $incPath
                if ($incBytes -gt 0) {
                    Write-Host ("    incremental: {0}" -f (Format-Size $incBytes))
                }
            }
        }
    }
    Write-Host ("Spike target  : {0} -> {1}" -f $spikeTarget, (Format-Size (Get-DirBytes $spikeTarget)))
    Write-Host ("Cargo registry: {0} -> {1} (preserved)" -f $registryDir, (Format-Size (Get-DirBytes $registryDir)))

    $driveRoot = [System.IO.Path]::GetPathRoot($targetDir)
    if ($driveRoot) {
        $driveLetter = $driveRoot.TrimEnd('\', ':')
        $psDrive = Get-PSDrive -Name $driveLetter -ErrorAction SilentlyContinue
        if ($null -ne $psDrive) {
            Write-Host ("Drive {0}: free  : {1:N2} GB" -f $driveLetter, ($psDrive.Free / 1GB))
        }
    }
}

if ($All) {
    $Dev = $true
    $Release = $true
    $Spike = $true
    $CleanSmokeShots = $true
}

Show-UsageReport -Heading 'Cargo Build-Cache Usage'

if (-not ($Dev -or $Release -or $Spike -or $CleanSmokeShots)) {
    Write-Host "`nNo cleanup switches specified (report only)."
    Write-Host 'Pass -Dev, -Release, -Spike, -CleanSmokeShots, or -All (optionally with -DryRun).'
    exit 0
}

$cargoActions = New-Object System.Collections.ArrayList
if ($Release) {
    [void]$cargoActions.Add([pscustomobject]@{
        Label = "release target ($(Format-Size (Get-DirBytes (Join-Path $targetDir 'release'))))"
        Args  = @('clean', '--profile', 'release', '--manifest-path', $manifestPath)
    })
}
if ($Dev) {
    [void]$cargoActions.Add([pscustomobject]@{
        Label = "dev target ($(Format-Size (Get-DirBytes (Join-Path $targetDir 'debug'))))"
        Args  = @('clean', '--profile', 'dev', '--manifest-path', $manifestPath)
    })
}
if ($Spike -and (Test-Path -LiteralPath $spikeManifest)) {
    [void]$cargoActions.Add([pscustomobject]@{
        Label = "spike target ($(Format-Size (Get-DirBytes $spikeTarget)))"
        Args  = @('clean', '--manifest-path', $spikeManifest, '--target-dir', $spikeTarget)
    })
}

$oldShots = @()
if ($CleanSmokeShots -and (Test-Path -LiteralPath $smokeDir)) {
    $allShots = @(Get-ChildItem -LiteralPath $smokeDir -Filter '*.png' -File -ErrorAction SilentlyContinue |
        Sort-Object -Property LastWriteTime -Descending)
    if ($allShots.Count -gt $KeepSmokeShots) {
        $oldShots = @($allShots | Select-Object -Skip $KeepSmokeShots)
    }
}

Write-Host "`n=== Planned Cleanup ==="
if ($cargoActions.Count -eq 0 -and $oldShots.Count -eq 0) {
    Write-Host 'Nothing to clean.'
    exit 0
}
foreach ($action in $cargoActions) {
    Write-Host ("  [cargo] cargo {0}  -> {1}" -f ($action.Args -join ' '), $action.Label)
}
foreach ($shot in $oldShots) {
    Write-Host ("  [file]  {0} ({1:N1} KB)" -f $shot.FullName, ($shot.Length / 1KB))
}

if ($DryRun) {
    Write-Host "`nDRY RUN: no files or build artifacts were deleted."
    exit 0
}

if (-not $Yes) {
    $reply = Read-Host "`nProceed with cleanup? [y/N]"
    if ($reply -notin @('y', 'Y', 'yes', 'YES')) {
        Write-Host 'Cancelled: no files or build artifacts were deleted.'
        exit 0
    }
}

Write-Host "`n=== Running Cleanup ==="
foreach ($action in $cargoActions) {
    Write-Host ("Running: cargo {0}" -f ($action.Args -join ' '))
    & cargo @($action.Args)
    if ($LASTEXITCODE -ne 0) {
        throw "cargo $($action.Args -join ' ') failed with exit code $LASTEXITCODE"
    }
}
foreach ($shot in $oldShots) {
    Write-Host "Removing old screenshot: $($shot.Name)"
    Remove-Item -LiteralPath $shot.FullName -Force
}

Show-UsageReport -Heading 'Cargo Build-Cache Usage (After Cleanup)'
exit 0
