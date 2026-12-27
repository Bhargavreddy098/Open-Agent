<#
.SYNOPSIS
  cua-driver desktop smoke test for the openagent Windows app.

.DESCRIPTION
  Launches the built desktop executable, waits for its main top-level window using
  cua-driver's list_windows tool, captures one window screenshot with get_window_state
  into -OutDir, asserts the PNG exists and is non-empty, prints a PASS summary (window
  title + screenshot path), and always terminates the launched process tree.

  This is a smoke test only: it does not OCR or assert on pixel content.

  The GPUI desktop window has an empty Win32 title by design (the app draws its own
  title bar). cua-driver only enumerates titled top-level windows, so when the app's
  window is not yet visible to cua-driver, the script finds the largest visible
  top-level window owned by the launched process through Win32 EnumWindows and, if it
  is untitled, labels it with SetWindowText("openagent (cua-smoke)"). The script still
  waits for and captures the window exclusively through cua-driver tools
  (list_windows, get_window_state); failure to appear in cua-driver is a FAIL.

  If cua-driver is not on PATH the script prints an explicit SKIP notice and exits 0
  without claiming a pass.

.PARAMETER ExePath
  Desktop executable to launch. Relative paths resolve from the repository root.
  Default: target/debug/openagent.exe

.PARAMETER Build
  Run `cargo build -j 1 -p openagent-desktop` from the repository root first.

.PARAMETER OutDir
  Directory for captured screenshots. Relative paths resolve from the repository root.
  Default: target/smoke-shots

.PARAMETER TimeoutSec
  Seconds to wait for the main window to appear. Default: 60

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/cua-smoke.ps1 -Build

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/cua-smoke.ps1 -ExePath target/debug/openagent.exe

.NOTES
  Exit codes: 0 = PASS or explicit SKIP (cua-driver missing), 1 = smoke failure.
#>
[CmdletBinding()]
param(
    [string]$ExePath = 'target/debug/openagent.exe',
    [switch]$Build,
    [string]$OutDir = 'target/smoke-shots',
    [ValidateRange(1, 3600)]
    [int]$TimeoutSec = 60
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot

function Resolve-FromRoot {
    param([string]$Path)
    if ([System.IO.Path]::IsPathRooted($Path)) {
        return [System.IO.Path]::GetFullPath($Path)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $root $Path))
}

function Find-CuaDriver {
    foreach ($name in @('cua-driver', 'cua-driver.exe')) {
        $cmd = Get-Command -Name $name -ErrorAction SilentlyContinue
        if ($null -ne $cmd -and $cmd.Source) {
            return $cmd.Source
        }
    }
    return $null
}

$cuaExe = Find-CuaDriver
if (-not $cuaExe) {
    Write-Host 'SKIP: cua-driver was not found on PATH; desktop smoke was not run and no pass is claimed.'
    exit 0
}

# Invokes `cua-driver call <Tool>` with the argument object written as JSON to stdin.
# PowerShell 5.1 strips double quotes from multi-field native arguments, so stdin is
# required (see cua-driver's own hint).
function Invoke-Cua {
    param(
        [Parameter(Mandatory = $true)][string]$Tool,
        [Parameter(Mandatory = $true)][hashtable]$Arguments,
        [int]$TimeoutMs = 60000
    )
    $json = $Arguments | ConvertTo-Json -Compress -Depth 8

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $cuaExe
    $psi.Arguments = "call $Tool"
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    [void]$proc.Start()
    $proc.StandardInput.Write($json)
    $proc.StandardInput.Close()
    $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
    $stderrTask = $proc.StandardError.ReadToEndAsync()

    if (-not $proc.WaitForExit($TimeoutMs)) {
        try { $proc.Kill() } catch { }
        throw "cua-driver call $Tool timed out after $TimeoutMs ms"
    }
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    if ($proc.ExitCode -ne 0) {
        throw "cua-driver call $Tool failed (exit $($proc.ExitCode)): $($stderr.Trim())"
    }
    $trimmed = $stdout.Trim()
    if (-not $trimmed) {
        throw "cua-driver call $Tool returned no output"
    }
    try {
        return ($trimmed | ConvertFrom-Json)
    } catch {
        $preview = $trimmed.Substring(0, [Math]::Min(300, $trimmed.Length))
        throw "cua-driver call $Tool returned non-JSON output: $preview"
    }
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class OpenAgentSmokeNative {
    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [DllImport("user32.dll")]
    public static extern bool EnumWindows(EnumProc callback, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowText(IntPtr hWnd, StringBuilder text, int maxCount);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern bool SetWindowText(IntPtr hWnd, string text);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
}
'@

# Returns the largest visible top-level window owned by $ProcessId, or $null.
# Used only to locate an untitled GPUI window so it can be labelled for cua-driver.
function Find-NativeWindow {
    param([int]$ProcessId)
    $script:NativeBest = $null
    $callback = [OpenAgentSmokeNative+EnumProc]{
        param($hwnd, $lParam)
        try {
            [uint32]$owner = 0
            [void][OpenAgentSmokeNative]::GetWindowThreadProcessId($hwnd, [ref]$owner)
            if ([int]$owner -ne $ProcessId) { return $true }
            if (-not [OpenAgentSmokeNative]::IsWindowVisible($hwnd)) { return $true }
            $rect = New-Object OpenAgentSmokeNative+RECT
            if (-not [OpenAgentSmokeNative]::GetWindowRect($hwnd, [ref]$rect)) { return $true }
            $width = [int]($rect.Right - $rect.Left)
            $height = [int]($rect.Bottom - $rect.Top)
            $area = [long]$width * [long]$height
            if ($area -le 0) { return $true }
            if ($null -ne $script:NativeBest -and $script:NativeBest.Area -ge $area) { return $true }
            $text = New-Object System.Text.StringBuilder 512
            [void][OpenAgentSmokeNative]::GetWindowText($hwnd, $text, 512)
            $script:NativeBest = [pscustomobject]@{
                Hwnd   = [long]$hwnd.ToInt64()
                Title  = $text.ToString()
                Width  = $width
                Height = $height
                Area   = $area
            }
        } catch {
        }
        return $true
    }
    [void][OpenAgentSmokeNative]::EnumWindows($callback, [IntPtr]::Zero)
    return $script:NativeBest
}

# Picks the main window for a pid: prefer titled windows, then the largest on-screen one.
function Select-MainWindow {
    param($Windows, [int]$ProcessId)
    $candidates = @()
    foreach ($w in @($Windows)) {
        if ($null -eq $w) { continue }
        if ([int]$w.pid -ne $ProcessId) { continue }
        if ($null -eq $w.window_id) { continue }
        $title = ''
        if ($w.PSObject.Properties.Name -contains 'title' -and $null -ne $w.title) {
            $title = [string]$w.title
        }
        $area = 0.0
        if ($null -ne $w.bounds) {
            $area = [double]$w.bounds.width * [double]$w.bounds.height
        }
        $candidates += [pscustomobject]@{
            WindowId = [long]$w.window_id
            Title    = $title
            Area     = $area
            OnScreen = [bool]($w.PSObject.Properties.Name -contains 'is_on_screen' -and $w.is_on_screen)
        }
    }
    if ($candidates.Count -eq 0) {
        return $null
    }
    $titled = @($candidates | Where-Object { $_.Title.Trim().Length -gt 0 })
    $pool = if ($titled.Count -gt 0) { $titled } else { $candidates }
    $sorted = @($pool | Sort-Object -Property @{ Expression = 'OnScreen'; Descending = $true }, @{ Expression = 'Area'; Descending = $true })
    return $sorted[0]
}

$targetBase = if ($env:CARGO_TARGET_DIR) {
    Resolve-FromRoot $env:CARGO_TARGET_DIR
} else {
    Join-Path $root 'target'
}
$exeFull = if (-not $PSBoundParameters.ContainsKey('ExePath') -and $env:CARGO_TARGET_DIR) {
    Join-Path $targetBase 'debug/openagent.exe'
} else {
    Resolve-FromRoot $ExePath
}
$outFull = if (-not $PSBoundParameters.ContainsKey('OutDir') -and $env:CARGO_TARGET_DIR) {
    Join-Path $targetBase 'smoke-shots'
} else {
    Resolve-FromRoot $OutDir
}
$session = 'openagent-smoke'

if ($Build) {
    Write-Host "cua-smoke: building openagent-desktop (cargo build -j 1 -p openagent-desktop)..."
    & cargo build -j 1 -p openagent-desktop --manifest-path (Join-Path $root 'Cargo.toml')
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAIL cua-smoke: cargo build failed (exit $LASTEXITCODE)"
        exit 1
    }
}

if (-not (Test-Path -LiteralPath $exeFull -PathType Leaf)) {
    Write-Host "FAIL cua-smoke: executable not found: $exeFull (build it first or pass -Build)"
    exit 1
}

New-Item -ItemType Directory -Force -Path $outFull | Out-Null

$app = $null
$exitCode = 0

try {
    Write-Host "cua-smoke: launching $exeFull"
    $app = Start-Process -FilePath $exeFull -WorkingDirectory $root -PassThru
    $appPid = [int]$app.Id

    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $mainWindow = $null
    $lastSeen = 0
    $nativeLabeled = $false
    while ((Get-Date) -lt $deadline) {
        if ($app.HasExited) {
            throw "openagent exited before showing a window (exit code $($app.ExitCode))"
        }
        $remainingMs = [int][Math]::Max(5000, ($deadline - (Get-Date)).TotalMilliseconds)
        $callTimeout = [Math]::Min($remainingMs, 30000)
        $listed = Invoke-Cua -Tool 'list_windows' -Arguments @{ pid = $appPid; session = $session } -TimeoutMs $callTimeout
        $windows = @()
        if ($listed.PSObject.Properties.Name -contains 'windows') {
            $windows = @($listed.windows)
        }
        $lastSeen = $windows.Count
        $mainWindow = Select-MainWindow -Windows $windows -ProcessId $appPid
        if ($null -ne $mainWindow -and $mainWindow.Title.Trim().Length -gt 0) {
            break
        }
        # cua-driver hides untitled windows. The GPUI shell has an empty Win32 title,
        # so label its visible top-level window once and let cua-driver enumerate it.
        $native = Find-NativeWindow -ProcessId $appPid
        if ($null -ne $native -and $native.Title.Trim().Length -eq 0) {
            [void][OpenAgentSmokeNative]::SetWindowText([IntPtr]$native.Hwnd, 'openagent (cua-smoke)')
            $nativeLabeled = $true
        }
        Start-Sleep -Milliseconds 300
    }
    if ($null -eq $mainWindow) {
        $nativeHint = ''
        $native = Find-NativeWindow -ProcessId $appPid
        if ($null -ne $native) {
            $nativeHint = " (native window 0x$('{0:X}' -f $native.Hwnd) area=$($native.Area) titled=$($native.Title.Trim().Length -gt 0) labeled=$nativeLabeled)"
        }
        throw "no top-level window appeared in cua-driver for pid $appPid within $TimeoutSec s (list_windows last saw $lastSeen window(s))$nativeHint"
    }

    Write-Host "cua-smoke: found window ""$($mainWindow.Title)"" (pid=$appPid, window_id=$($mainWindow.WindowId))"

    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $shotPath = Join-Path $outFull ("cua-smoke-$stamp.png")
    $shotForCua = $shotPath.Replace('\', '/')
    $remainingMs = [int][Math]::Max(5000, ($deadline - (Get-Date)).TotalMilliseconds)
    $state = Invoke-Cua -Tool 'get_window_state' -Arguments @{
        pid                           = $appPid
        window_id                     = $mainWindow.WindowId
        session                       = $session
        include_accessibility_tree    = $false
        max_image_dimension           = 1600
        screenshot_out_file           = $shotForCua
    } -TimeoutMs ([Math]::Min($remainingMs, 60000))

    if (-not (Test-Path -LiteralPath $shotPath -PathType Leaf)) {
        throw "get_window_state did not write screenshot file: $shotPath"
    }
    $bytes = (Get-Item -LiteralPath $shotPath).Length
    if ($bytes -le 0) {
        throw "screenshot file is empty: $shotPath"
    }

    $title = $mainWindow.Title
    if ($state.PSObject.Properties.Name -contains 'window_title' -and $state.window_title) {
        $title = [string]$state.window_title
    }
    Write-Host "PASS cua-smoke: window=""$title"" pid=$appPid window_id=$($mainWindow.WindowId) screenshot=""$shotPath"" bytes=$bytes"
}
catch {
    Write-Host "FAIL cua-smoke: $($_.Exception.Message)"
    $exitCode = 1
}
finally {
    if ($null -ne $app) {
        try {
            if (-not $app.HasExited) {
                & taskkill /PID $app.Id /T /F 2>$null | Out-Null
            }
        } catch {
            # Fall back to stopping only the process we started.
        }
        try {
            if (-not $app.HasExited) {
                Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
            }
        } catch {
        }
    }
}

exit $exitCode
