<#
.SYNOPSIS
Phase 3 Windows runtime harness for the native GPUI Kit shell.

Drives the real debug binary through the GPUI Kit stdin driver:
  1. opens the window and Settings,
  2. waits for the vault bridge and supervised Bun sidecar to report ready,
  3. verifies both loopback ports accept connections and a Bun child exists,
  4. kills the Bun child and proves bounded crash recovery,
  5. restarts the sidecar from the UI,
  6. screenshots, quits, then proves no child process or listener survived.

Build nothing here. Prepare the driver build first:
  cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver

Usage (repo root):
  powershell -ExecutionPolicy Bypass -File docs/gpui-migration/evidence/run-phase-3-runtime.ps1
#>
param(
  [string]$OutLog = "",
  [string]$Screenshot = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$exe = Join-Path $RepoRoot "apps\desktop\native\target\debug\openagent-native.exe"
if (-not (Test-Path $exe)) {
  throw "Expected driver debug build at $exe. Run: cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver"
}
if (-not $OutLog) { $OutLog = Join-Path $PSScriptRoot "phase-3-runtime.json" }
if (-not $Screenshot) { $Screenshot = Join-Path $PSScriptRoot "phase-3-native-runtime.png" }

$WorkDir = Join-Path $env:TEMP "openagent-phase-3"
New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
$scriptFile = Join-Path $WorkDir "driver-script.txt"
$outFile = Join-Path $WorkDir "driver-out.txt"
$errFile = Join-Path $WorkDir "driver-err.txt"
$screenshotDriverPath = $Screenshot.Replace("\", "/")

$scriptLines = @(
  "windows"
  "find label:Settings"
  "click label:Settings"
  "wait 25000"
  "find id:runtime-status"
  "wait 8000"
  "find id:runtime-status"
  "screenshot $screenshotDriverPath"
  "click label:Restart sidecar"
  "wait 25000"
  "find id:runtime-status"
  "quit"
)
Set-Content -Path $scriptFile -Value $scriptLines -Encoding ascii
Set-Content -Path $outFile -Value "" -Encoding ascii

function Get-SidecarPids {
  @(Get-CimInstance Win32_Process -Filter "Name = 'bun.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -and $_.CommandLine -match 'apps[\\/]sidecar[\\/]src[\\/]main\.ts' } |
    ForEach-Object { [int]$_.ProcessId })
}

function Get-Replies {
  if (-not (Test-Path $outFile)) { return @() }
  @(Get-Content -Path $outFile -ErrorAction SilentlyContinue |
    Where-Object { $_.Trim().StartsWith("{") } |
    ForEach-Object { try { $_ | ConvertFrom-Json } catch { $null } } |
    Where-Object { $_ })
}

function Test-PortOpen([int]$port) {
  $client = New-Object System.Net.Sockets.TcpClient
  try {
    $task = $client.ConnectAsync("127.0.0.1", $port)
    if (-not $task.Wait(500)) { return $false }
    return $client.Connected
  } catch {
    return $false
  } finally {
    $client.Dispose()
  }
}

function Wait-ForReplyCount([int]$count, [int]$timeoutMs = 90000) {
  $watch = [Diagnostics.Stopwatch]::StartNew()
  while ($watch.ElapsedMilliseconds -lt $timeoutMs) {
    $replies = Get-Replies
    if ($replies.Count -ge $count) { return $replies }
    Start-Sleep -Milliseconds 250
  }
  throw "Timed out waiting for driver reply #$count. Log: $outFile"
}

function Get-StatusLabel($reply) {
  if (-not $reply.ok) { throw "driver reply failed: $($reply.error)" }
  $element = @($reply.elements) | Select-Object -First 1
  if (-not $element) { throw "no status element in reply" }
  [string]$element.label
}

$beforeSidecars = Get-SidecarPids
$report = [ordered]@{
  capturedAtUtc = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
  executable = "apps/desktop/native/target/debug/openagent-native.exe"
  driverScript = @($scriptLines)
  steps = [ordered]@{}
}

$batchFile = Join-Path $WorkDir "launch.cmd"
$batchLines = @(
  "@echo off"
  "set GPUI_KIT_DRIVER=stdin"
  "set GPUI_KIT_DRIVER_SIZE=1080x720"
  """$exe"" < ""$scriptFile"" > ""$outFile"" 2> ""$errFile"""
  "exit /b %ERRORLEVEL%"
)
Set-Content -Path $batchFile -Value $batchLines -Encoding ascii

$startInfo = New-Object System.Diagnostics.ProcessStartInfo
$startInfo.FileName = "cmd.exe"
$startInfo.Arguments = "/c """"$batchFile"""""
$startInfo.WorkingDirectory = $RepoRoot
$startInfo.UseShellExecute = $false

$appProcess = $null
try {
  $launcher = [System.Diagnostics.Process]::Start($startInfo)

  $watch = [Diagnostics.Stopwatch]::StartNew()
  while ($watch.ElapsedMilliseconds -lt 30000 -and -not $appProcess) {
    $appProcess = Get-Process -Name "openagent-native" -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $appProcess) { Start-Sleep -Milliseconds 250 }
  }
  if (-not $appProcess) { throw "openagent-native.exe never started" }

  $replies = Wait-ForReplyCount 1 30000
  $windowReply = $replies[0]
  $report.steps.window = @{
    opened = [bool]$windowReply.ok
    windowCount = @($windowReply.windows).Count
    width = @($windowReply.windows)[0].width
    height = @($windowReply.windows)[0].height
    visible = @($windowReply.windows)[0].visible
    applicationPid = $appProcess.Id
  }

  $replies = Wait-ForReplyCount 3 30000
  if (-not $replies[2].ok) { throw "Settings click failed: $($replies[2].error)" }

  $replies = Wait-ForReplyCount 4 90000
  $readyLabel = Get-StatusLabel $replies[3]
  $ports = [regex]::Matches($readyLabel, "127\.0\.0\.1:(\d+)") | ForEach-Object { [int]$_.Groups[1].Value }
  if ($ports.Count -lt 2) { throw "expected vault and sidecar ports in: $readyLabel" }
  $vaultPort = $ports[0]
  $sidecarPort = $ports[1]

  $children = @(Get-SidecarPids | Where-Object { $beforeSidecars -notcontains $_ })
  $report.steps.launch = @{
    vaultReady = $readyLabel.Contains("Vault bridge Ready on 127.0.0.1:$vaultPort")
    sidecarRunning = $readyLabel.Contains("Sidecar Running on 127.0.0.1:$sidecarPort")
    statusLabel = $readyLabel
    newBunChildren = $children.Count
    childPids = $children
    vaultPortOpen = (Test-PortOpen $vaultPort)
    sidecarPortOpen = (Test-PortOpen $sidecarPort)
  }
  if (-not $report.steps.launch.vaultReady) { throw "vault never reported ready: $readyLabel" }
  if (-not $report.steps.launch.sidecarRunning) { throw "sidecar never reported running: $readyLabel" }
  if ($children.Count -lt 1) { throw "no Bun child process under the native app" }

  # Crash recovery: kill the supervised child while the app is waiting.
  $crashPid = [int]$children[0]
  Stop-Process -Id $crashPid -Force

  $replies = Wait-ForReplyCount 7 60000
  $recoveredLabel = Get-StatusLabel $replies[6]
  $recoveredPorts = [regex]::Matches($recoveredLabel, "127\.0\.0\.1:(\d+)") | ForEach-Object { [int]$_.Groups[1].Value }
  $report.steps.crashRecovery = @{
    killedPid = $crashPid
    statusLabel = $recoveredLabel
    sidecarRunning = $recoveredLabel.Contains("Sidecar Running on 127.0.0.1:")
    newPort = if ($recoveredPorts.Count -ge 2) { $recoveredPorts[1] } else { $null }
    restartedChildCount = @(Get-SidecarPids | Where-Object { $beforeSidecars -notcontains $_ }).Count
  }
  if (-not $report.steps.crashRecovery.sidecarRunning) { throw "sidecar did not recover after a crash: $recoveredLabel" }
  if ($report.steps.crashRecovery.restartedChildCount -lt 1) { throw "no replacement Bun child after the crash" }

  $replies = Wait-ForReplyCount 8 60000
  $report.steps.screenshot = @{
    ok = [bool]$replies[7].ok
    path = "docs/gpui-migration/evidence/phase-3-native-runtime.png"
    error = if ($replies[7].ok) { $null } else { [string]$replies[7].error }
  }

  $replies = Wait-ForReplyCount 10 120000
  if (-not $replies[8].ok) { throw "restart click failed: $($replies[8].error)" }
  $restartedLabel = Get-StatusLabel $replies[9]
  $report.steps.manualRestart = @{
    statusLabel = $restartedLabel
    sidecarRunning = $restartedLabel.Contains("Sidecar Running on 127.0.0.1:")
    childCount = @(Get-SidecarPids | Where-Object { $beforeSidecars -notcontains $_ }).Count
  }
  if (-not $report.steps.manualRestart.sidecarRunning) { throw "sidecar did not restart from the UI: $restartedLabel" }

  $replies = Wait-ForReplyCount 12 60000
  $report.steps.quit = @{
    ok = [bool]$replies[11].ok
    launcherExited = $launcher.WaitForExit(30000)
    exitCode = if ($launcher.HasExited) { $launcher.ExitCode } else { $null }
  }
  if (-not $launcher.WaitForExit(30000)) { throw "the app did not exit after the quit command" }

  Start-Sleep -Milliseconds 800
  $sidebarAfter = @(Get-SidecarPids | Where-Object { $beforeSidecars -notcontains $_ })
  $report.steps.shutdown = @{
    survivingChildren = $sidebarAfter.Count
    survivingChildPids = $sidebarAfter
    sidecarPortClosed = -not (Test-PortOpen $sidecarPort)
    restartedPortClosed = if ($report.steps.crashRecovery.newPort) { -not (Test-PortOpen $report.steps.crashRecovery.newPort) } else { $null }
    vaultPortClosed = -not (Test-PortOpen $vaultPort)
    appStillRunning = [bool](Get-Process -Id $appProcess.Id -ErrorAction SilentlyContinue)
  }
  if ($report.steps.shutdown.survivingChildren -gt 0) { throw "orphan Bun child survived app exit" }
  if (-not $report.steps.shutdown.vaultPortClosed) { throw "vault listener survived app exit" }
  if (-not $report.steps.shutdown.sidecarPortClosed) { throw "sidecar listener survived app exit" }
} finally {
  if ($launcher -and -not $launcher.HasExited) {
    Stop-Process -Id $launcher.Id -Force -ErrorAction SilentlyContinue
  }
  if ($appProcess -and (Get-Process -Id $appProcess.Id -ErrorAction SilentlyContinue)) {
    Stop-Process -Id $appProcess.Id -Force -ErrorAction SilentlyContinue
  }
  foreach ($pidToKill in @(Get-SidecarPids | Where-Object { $beforeSidecars -notcontains $_ })) {
    Stop-Process -Id $pidToKill -Force -ErrorAction SilentlyContinue
  }
}

$report.verdict = "PASS"
$report.appStderrTail = @(Get-Content -Path $errFile -ErrorAction SilentlyContinue | Select-Object -Last 20)
$json = $report | ConvertTo-Json -Depth 8
Set-Content -Path $OutLog -Value $json -Encoding UTF8
Write-Output $json
