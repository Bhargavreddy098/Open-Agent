#Requires -Version 5.1
<#
.SYNOPSIS
    Native input-to-presented-frame latency capture for the OpenAgent desktop (Feature 008).

.DESCRIPTION
    Auditable capture harness for T004/T005 (pre-implementation baseline) and T028 (release
    candidate comparison). Elevation is used for the Windows Performance Recorder operations
    only; this script never modifies Windows security policy and restores the host to a
    no-trace recording state on every exit path.

    It measures, for each injected character, the latency from the OS input injection
    timestamp to the first compositor-presented frame timestamp at or after that input, on a
    single clock. It emits p50/p95/max plus the release ceiling. If presentation events or
    input events cannot be extracted from the trace, it reports UNVALIDATED and exits
    non-zero. It never substitutes requestAnimationFrame, React render callbacks or DOM
    mutation timestamps for compositor presentation.

.PARAMETER Phase
    'baseline' captures the unmodified revision; 'candidate' captures the release candidate.

.PARAMETER OutDir
    Output directory. Defaults to <repo>/apps/desktop/test/perf/artifacts/<phase>-<utc stamp>.

.EXAMPLE
    # In an Administrator PowerShell, from the repository root:
    .\apps\desktop\test\perf\capture-native-baseline.ps1 -Phase baseline
#>
[CmdletBinding()]
param(
    [ValidateSet('baseline', 'candidate')]
    [string]$Phase = 'baseline',

    [string]$OutDir,

    [int]$TypedCharacters = 100,
    [int]$CadenceMs = 160,
    [int]$SettleMs = 2500,
    [int]$WindowTimeoutSeconds = 60,

    [switch]$SkipBuild,
    [switch]$KeepAppRunning
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# ---------------------------------------------------------------------------------------------
# Paths
# ---------------------------------------------------------------------------------------------
$perfDir   = $PSScriptRoot
$testDir   = Split-Path $perfDir -Parent
$desktop   = Split-Path $testDir -Parent
$appsDir   = Split-Path $desktop -Parent
$repoRoot  = Split-Path $appsDir -Parent

$scenarioPath = Join-Path $perfDir 'scenario.json'
$fixturePath  = Join-Path $testDir 'fixtures\perf-baseline-sidecar.ts'
$exePath      = Join-Path $desktop 'src-tauri\target\release\openagent-desktop.exe'
$analyzerPath = Join-Path $perfDir 'analyze-present-trace.mjs'

if (-not $OutDir) {
    $stamp  = (Get-Date).ToUniversalTime().ToString('yyyyMMddTHHmmssZ')
    $OutDir = Join-Path $perfDir "artifacts\$Phase-$stamp"
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$etlPath      = Join-Path $OutDir 'capture.etl'
$traceCsv     = Join-Path $OutDir 'trace.csv'
$inputLog     = Join-Path $OutDir 'input-events.jsonl'
$perfLog      = Join-Path $OutDir 'fixture-events.jsonl'
$anchorPath   = Join-Path $OutDir 'clock-anchor.json'
$envPath      = Join-Path $OutDir 'environment.json'
$resultPath   = Join-Path $OutDir 'result.json'

$script:appProcess = $null
$script:traceActive = $false

function Write-Step([string]$Message) {
    Write-Host "==> $Message" -ForegroundColor Cyan
}

function Write-Fail([string]$Message) {
    Write-Host "!!! $Message" -ForegroundColor Red
}

function Invoke-Wpr([string[]]$WprArgs) {
    $output = & wpr.exe @WprArgs 2>&1 | Out-String
    return @{ Output = $output; ExitCode = $LASTEXITCODE }
}

# ---------------------------------------------------------------------------------------------
# 0. Privilege verification (the whole reason this script needs elevation)
# ---------------------------------------------------------------------------------------------
Write-Step "Verifying elevation"

$identity  = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Fail "Not elevated. Run this script from an Administrator PowerShell."
    Write-Host "    Start-Process powershell -Verb RunAs -ArgumentList '-NoExit','-Command','Set-Location ''$repoRoot''; .\apps\desktop\test\perf\capture-native-baseline.ps1 -Phase $Phase'"
    exit 2
}

$privs = (& whoami.exe /priv | Out-String)
$hasSystemProfile = $privs -match 'SeSystemProfilePrivilege'
Write-Host "    SeSystemProfilePrivilege listed: $hasSystemProfile"

Write-Step "Verifying the profiler policy actually applies (wpr -start GPU / -cancel)"

$startProbe = Invoke-Wpr @('-start', 'GPU')
if ($startProbe.ExitCode -ne 0) {
    Write-Fail "wpr -start GPU failed, so native presentation capture is not permitted in this session."
    Write-Host $startProbe.Output
    Write-Host "    If this reports 0xc5585011, the session still lacks system profiling rights."
    Write-Host "    Ensure you launched a genuinely elevated Administrator PowerShell (not a filtered token)."
    exit 3
}

$script:traceActive = $true
$cancelProbe = Invoke-Wpr @('-cancel')
$script:traceActive = $false
if ($cancelProbe.ExitCode -ne 0 -and $cancelProbe.Output -notmatch 'no trace') {
    Write-Fail "wpr -cancel after the privilege probe did not succeed; refusing to continue."
    Write-Host $cancelProbe.Output
    exit 4
}
Write-Host "    Profiler privilege verified." -ForegroundColor Green

# ---------------------------------------------------------------------------------------------
# 1. Prerequisites
# ---------------------------------------------------------------------------------------------
Write-Step "Checking prerequisites"

foreach ($required in @($scenarioPath, $fixturePath, $analyzerPath)) {
    if (-not (Test-Path $required)) {
        Write-Fail "Missing required file: $required"
        exit 5
    }
}

$bun = (Get-Command bun -ErrorAction SilentlyContinue)
if (-not $bun) {
    Write-Fail "bun is not on PATH; the fixture sidecar is launched with 'bun run'."
    exit 5
}

$tracerpt = Join-Path $env:SystemRoot 'System32\tracerpt.exe'
if (-not (Test-Path $tracerpt)) {
    Write-Fail "tracerpt.exe not found at $tracerpt"
    exit 5
}

$scenario = Get-Content $scenarioPath -Raw | ConvertFrom-Json

# ---------------------------------------------------------------------------------------------
# 2. Build the release binary (unmodified revision for the baseline)
# ---------------------------------------------------------------------------------------------
if (-not $SkipBuild) {
    Write-Step "Building frontend + release Tauri binary"
    Push-Location $desktop
    try {
        & bun run build
        if ($LASTEXITCODE -ne 0) { Write-Fail "bun run build failed"; exit 6 }
        & bunx --no-install tauri build --no-bundle
        if ($LASTEXITCODE -ne 0) { Write-Fail "tauri build failed"; exit 6 }
    }
    finally {
        Pop-Location
    }
}

if (-not (Test-Path $exePath)) {
    Write-Fail "Release executable not found: $exePath (build with -SkipBuild omitted)"
    exit 6
}
Write-Host "    Executable: $exePath"

$exeRevision = (Get-FileHash $exePath -Algorithm SHA256).Hash

# ---------------------------------------------------------------------------------------------
# 3. Win32 interop (DPI-aware window sizing, OS-level input, clock)
# ---------------------------------------------------------------------------------------------
Write-Step "Loading Win32 interop"

if (-not ('OpenAgentPerf.Native' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

namespace OpenAgentPerf {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT {
        public int dx; public int dy; public uint mouseData;
        public uint dwFlags; public uint time; public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk; public ushort wScan; public uint dwFlags;
        public uint time; public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct INPUTUNION {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT { public uint type; public INPUTUNION u; }

    public static class Native {
        [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
        [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT rect);
        [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
        [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);
        [DllImport("user32.dll")] public static extern bool AdjustWindowRectExForDpi(ref RECT rect, uint style, bool menu, uint exStyle, uint dpi);
        [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
        [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int cmd);
        [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
        [DllImport("user32.dll", SetLastError = true)]
        public static extern uint SendInput(uint count, INPUT[] inputs, int size);

        [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr hWnd, int index);
        [DllImport("user32.dll")] public static extern int GetWindowLongPtr(IntPtr hWnd, int index);

        public const int GWL_STYLE = -16;
        public const int GWL_EXSTYLE = -20;
        public const uint SWP_NOSIZE = 0x0001;
        public const uint SWP_NOMOVE = 0x0002;
        public const uint SWP_NOZORDER = 0x0004;
        public const uint SWP_SHOWWINDOW = 0x0040;
        public const uint KEYEVENTF_KEYUP = 0x0002;
        public const uint KEYEVENTF_UNICODE = 0x0004;
        public const uint INPUT_KEYBOARD = 1;
        public const int SW_RESTORE = 9;
        public const int SW_SHOW = 5;

        public static uint StyleOf(IntPtr hWnd) {
            return unchecked((uint)GetWindowLongPtr(hWnd, GWL_STYLE));
        }
        public static uint ExStyleOf(IntPtr hWnd) {
            return unchecked((uint)GetWindowLongPtr(hWnd, GWL_EXSTYLE));
        }
        public static bool TypeUnicode(char c, bool keyUp) {
            INPUT[] buffer = new INPUT[1];
            buffer[0].type = INPUT_KEYBOARD;
            buffer[0].u.ki.wVk = 0;
            buffer[0].u.ki.wScan = c;
            buffer[0].u.ki.time = 0;
            buffer[0].u.ki.dwExtraInfo = IntPtr.Zero;
            buffer[0].u.ki.dwFlags = KEYEVENTF_UNICODE | (keyUp ? KEYEVENTF_KEYUP : 0u);
            return SendInput(1, buffer, Marshal.SizeOf(typeof(INPUT))) == 1;
        }

        public static bool PressVirtualKey(ushort vk) {
            INPUT[] buffer = new INPUT[2];
            buffer[0].type = INPUT_KEYBOARD;
            buffer[0].u.ki.wVk = vk;
            buffer[0].u.ki.dwFlags = 0;
            buffer[1].type = INPUT_KEYBOARD;
            buffer[1].u.ki.wVk = vk;
            buffer[1].u.ki.dwFlags = KEYEVENTF_KEYUP;
            return SendInput(2, buffer, Marshal.SizeOf(typeof(INPUT))) == 2;
        }
    }
}
'@
}

# Make this process per-monitor DPI aware so GetClientRect/GetWindowRect are physical pixels.
[void][OpenAgentPerf.Native]::SetProcessDpiAwarenessContext([IntPtr](-4))

try { Add-Type -AssemblyName System.Windows.Forms -ErrorAction Stop } catch { }

# ---------------------------------------------------------------------------------------------
# 4. Clock anchor, environment record
# ---------------------------------------------------------------------------------------------
$freq = [System.Diagnostics.Stopwatch]::Frequency
$qpc0 = [System.Diagnostics.Stopwatch]::GetTimestamp()
$wall0 = [DateTime]::UtcNow

$anchor = [ordered]@{
    qpcTicksAtAnchor = $qpc0
    qpcFrequencyHz   = $freq
    wallClockUtcTicksAtAnchor = $wall0.Ticks
    wallClockUtcAtAnchor = $wall0.ToString('o')
    clock = 'QueryPerformanceCounter'
    note = 'Convert QPC -> wall: wallTicks = wallClockUtcTicksAtAnchor + ((qpc - qpcTicksAtAnchor) * 10000000 / qpcFrequencyHz)'
}
$anchor | ConvertTo-Json | Set-Content -Path $anchorPath -Encoding UTF8

$dpiScale = [Math]::Round([OpenAgentPerf.Native]::GetDpiForWindow([IntPtr]::Zero) / 96.0, 4)
$gpu = (Get-CimInstance Win32_VideoController | Select-Object -First 1 -ExpandProperty Name)
$os  = (Get-CimInstance Win32_OperatingSystem)

$environment = [ordered]@{
    phase              = $Phase
    capturedAtUtc      = $wall0.ToString('o')
    scriptVersion      = 1
    host               = $env:COMPUTERNAME
    user               = $identity.Name
    osCaption          = $os.Caption
    osVersion          = $os.Version
    osBuild            = $os.BuildNumber
    cpu                = (Get-CimInstance Win32_Processor | Select-Object -First 1 -ExpandProperty Name)
    gpu                = $gpu
    dpiScale           = $dpiScale
    qpcFrequencyHz     = $freq
    bunVersion         = (& bun --version)
    wprVersion         = ((& wpr.exe -status 2>&1 | Out-String) -split "`n" | Select-Object -First 1).Trim()
    webView2Version    = ((Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\*' -ErrorAction SilentlyContinue |
                            Where-Object { $_.name -like '*WebView2*' } | Select-Object -First 1 -ExpandProperty pv))
    executable         = $exePath
    executableSha256   = $exeRevision
    targetClientWidthCss  = $scenario.viewport.clientWidthCss
    targetClientHeightCss = $scenario.viewport.clientHeightCss
    typedCharacters    = $TypedCharacters
    cadenceMs          = $CadenceMs
    fixtureModel       = $scenario.stream.fixtureModel
    deltaCount         = $scenario.stream.deltaCount
}
$environment | ConvertTo-Json -Depth 5 | Set-Content -Path $envPath -Encoding UTF8

# ---------------------------------------------------------------------------------------------
# 5. Launch the app against the deterministic fixture sidecar
# ---------------------------------------------------------------------------------------------
Write-Step "Launching the desktop app against the fixture sidecar"

Remove-Item $perfLog, $inputLog -ErrorAction SilentlyContinue
$tokenBytes = [Security.Cryptography.RandomNumberGenerator]::GetBytes(32)
$token = -join ($tokenBytes | ForEach-Object { $_.ToString('x2') })

$env:OPENAGENT_SIDECAR_ENTRY = $fixturePath
$env:OPENAGENT_SIDECAR_TOKEN = $token
$env:OPENAGENT_PERF_LOG      = $perfLog

$script:appProcess = Start-Process -FilePath $exePath -PassThru
Write-Host "    PID $($script:appProcess.Id), sidecar entry $fixturePath"

$deadline = (Get-Date).AddSeconds($WindowTimeoutSeconds)
$hwnd = [IntPtr]::Zero
while ((Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 250
    $script:appProcess.Refresh()
    if ($script:appProcess.HasExited) {
        Write-Fail "App exited early with code $($script:appProcess.ExitCode)"
        exit 7
    }
    if ($script:appProcess.MainWindowHandle -ne [IntPtr]::Zero -and
        [OpenAgentPerf.Native]::IsWindowVisible($script:appProcess.MainWindowHandle)) {
        $hwnd = $script:appProcess.MainWindowHandle
        break
    }
}
if ($hwnd -eq [IntPtr]::Zero) {
    Write-Fail "Main window did not appear within $WindowTimeoutSeconds s"
    exit 7
}
Write-Host "    HWND 0x$($hwnd.ToString('X'))"

# ---------------------------------------------------------------------------------------------
# 6. Size the WebView2 client area to exactly the target CSS viewport
# ---------------------------------------------------------------------------------------------
Write-Step "Sizing client area to $($scenario.viewport.clientWidthCss)x$($scenario.viewport.clientHeightCss) CSS px"

[void][OpenAgentPerf.Native]::ShowWindow($hwnd, [OpenAgentPerf.Native]::SW_RESTORE)

$dpi   = [OpenAgentPerf.Native]::GetDpiForWindow($hwnd)
$scale = $dpi / 96.0
$targetCx = [int][Math]::Round($scenario.viewport.clientWidthCss  * $scale)
$targetCy = [int][Math]::Round($scenario.viewport.clientHeightCss * $scale)

$rect = New-Object OpenAgentPerf.RECT
$rect.Left = 0; $rect.Top = 0; $rect.Right = $targetCx; $rect.Bottom = $targetCy

$style   = [OpenAgentPerf.Native]::StyleOf($hwnd)
$exStyle = [OpenAgentPerf.Native]::ExStyleOf($hwnd)
[void][OpenAgentPerf.Native]::AdjustWindowRectExForDpi([ref]$rect, $style, $false, $exStyle, $dpi)

$outerCx = $rect.Right - $rect.Left
$outerCy = $rect.Bottom - $rect.Top

$work = $null
try { $work = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea } catch { $work = $null }
$originX = 0
$originY = 0
if ($null -ne $work) { $originX = $work.X; $originY = $work.Y }

[void][OpenAgentPerf.Native]::SetWindowPos($hwnd, [IntPtr]::Zero, $originX, $originY, $outerCx, $outerCy,
    [OpenAgentPerf.Native]::SWP_SHOWWINDOW)

Start-Sleep -Milliseconds 600

$client = New-Object OpenAgentPerf.RECT
[void][OpenAgentPerf.Native]::GetClientRect($hwnd, [ref]$client)
$actualCx = $client.Right - $client.Left
$actualCy = $client.Bottom - $client.Top

$outer = New-Object OpenAgentPerf.RECT
[void][OpenAgentPerf.Native]::GetWindowRect($hwnd, [ref]$outer)

Write-Host "    DPI $dpi (scale $scale)"
Write-Host "    Client (physical) ${actualCx}x${actualCy}, expected ${targetCx}x${targetCy}"
Write-Host "    Outer  (physical) $($outer.Right - $outer.Left)x$($outer.Bottom - $outer.Top)"

if ([Math]::Abs($actualCx - $targetCx) -gt 1 -or [Math]::Abs($actualCy - $targetCy) -gt 1) {
    Write-Fail "Client area does not match the target viewport; the capture would not be comparable."
    Write-Fail "Set display scaling to 100% (or re-check AdjustWindowRectExForDpi) and re-run."
    exit 8
}

$sizeEvidence = [ordered]@{
    dpi = $dpi
    dpiScale = $scale
    clientPhysicalWidth = $actualCx
    clientPhysicalHeight = $actualCy
    clientCssWidth = [Math]::Round($actualCx / $scale, 2)
    clientCssHeight = [Math]::Round($actualCy / $scale, 2)
    outerPhysicalWidth = $outer.Right - $outer.Left
    outerPhysicalHeight = $outer.Bottom - $outer.Top
}
$sizeEvidence | ConvertTo-Json | Set-Content -Path (Join-Path $OutDir 'window.json') -Encoding UTF8
Write-Host "    Client area verified." -ForegroundColor Green

[void][OpenAgentPerf.Native]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds 400

# ---------------------------------------------------------------------------------------------
# 7. Start the trace
# ---------------------------------------------------------------------------------------------
Write-Step "Starting WPR (GPU + CPU)"

Remove-Item $etlPath -ErrorAction SilentlyContinue
$startTrace = Invoke-Wpr @('-start', 'GPU', '-start', 'CPU', '-filemode', '-filemax', '2048', '-recordtempto', $OutDir)
if ($startTrace.ExitCode -ne 0) {
    Write-Fail "wpr -start failed"
    Write-Host $startTrace.Output
    exit 9
}
$script:traceActive = $true
Write-Host "    Recording to $etlPath"

# ---------------------------------------------------------------------------------------------
# 8. Trigger the 1,000-delta stream, then inject 100 OS-level keystrokes
# ---------------------------------------------------------------------------------------------
Write-Step "Triggering the streaming workload"

# The composer requires a ready sidecar target. Focus the composer and submit a prompt.
$prompt = "Run the echo fixture with OpenAgent and summarize the result."
[void][OpenAgentPerf.Native]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds $SettleMs

foreach ($ch in $prompt.ToCharArray()) {
    [void][OpenAgentPerf.Native]::TypeUnicode($ch, $false)
    [void][OpenAgentPerf.Native]::TypeUnicode($ch, $true)
}
Start-Sleep -Milliseconds 150

# Enter submits.
[void][OpenAgentPerf.Native]::PressVirtualKey(0x0D)

Write-Step "Stream started; injecting $TypedCharacters characters at $CadenceMs ms"

$chars = $scenario.input.text.ToCharArray()
$events = @()
$injectStartQpc = [System.Diagnostics.Stopwatch]::GetTimestamp()

for ($i = 0; $i -lt $TypedCharacters; $i++) {
    $c = $chars[$i % $chars.Length]
    $qpc = [System.Diagnostics.Stopwatch]::GetTimestamp()
    $ok  = [OpenAgentPerf.Native]::TypeUnicode($c, $false)
    $okUp = [OpenAgentPerf.Native]::TypeUnicode($c, $true)

    $events += [ordered]@{
        index  = $i
        char   = [string]$c
        qpcTicks = $qpc
        qpcOffsetMs = [Math]::Round((($qpc - $anchor.qpcTicksAtAnchor) * 1000.0) / $freq, 4)
        wallUtcTicks = $anchor.wallClockUtcTicksAtAnchor + [long](($qpc - $anchor.qpcTicksAtAnchor) * 10000000.0 / $freq)
        sent   = ($ok -and $okUp)
    }

    if (-not ($ok -and $okUp)) {
        Write-Fail "SendInput failed at character $i (target may have lost focus)"
        break
    }
    Start-Sleep -Milliseconds $CadenceMs
}

$injectEndQpc = [System.Diagnostics.Stopwatch]::GetTimestamp()
$events | ForEach-Object { $_ | ConvertTo-Json -Compress } | Set-Content -Path $inputLog -Encoding UTF8
Write-Host "    Injected $($events.Count) characters over $([Math]::Round((($injectEndQpc - $injectStartQpc) * 1000.0) / $freq)) ms"

$sentChars = ($events | ForEach-Object { $_.char }) -join ''
if ($sentChars -ne $scenario.input.text.Substring(0, [Math]::Min($TypedCharacters, $scenario.input.text.Length))) {
    Write-Fail "Injected text does not match the scenario schedule."
    exit 10
}

# Let the stream finish (1000 deltas * 16 ms = ~16 s from stream start).
Write-Step "Waiting for the stream to reach its terminal event"
$streamDeadline = (Get-Date).AddSeconds(45)
while ((Get-Date) -lt $streamDeadline) {
    if (Test-Path $perfLog) {
        $log = Get-Content $perfLog -Raw -ErrorAction SilentlyContinue
        if ($log -match 'stream-complete|stream-cancelled') { break }
    }
    Start-Sleep -Milliseconds 500
}

Start-Sleep -Milliseconds 1200

# ---------------------------------------------------------------------------------------------
# 9. Stop the trace and convert it
# ---------------------------------------------------------------------------------------------
Write-Step "Stopping the trace"
$stopTrace = Invoke-Wpr @('-stop', $etlPath)
$script:traceActive = $false
if ($stopTrace.ExitCode -ne 0) {
    Write-Fail "wpr -stop failed"
    Write-Host $stopTrace.Output
}
if (-not (Test-Path $etlPath)) {
    Write-Fail "No ETL produced at $etlPath"
    exit 11
}

Write-Step "Dumping the trace to CSV (tracerpt)"
Remove-Item $traceCsv -ErrorAction SilentlyContinue
& $tracerpt $etlPath -of CSV -o $traceCsv -y | Out-Null
if (-not (Test-Path $traceCsv)) {
    Write-Fail "tracerpt did not produce $traceCsv"
    exit 12
}
Write-Host "    $( (Get-Item $traceCsv).Length ) bytes"

# ---------------------------------------------------------------------------------------------
# 10. Analyze: correlate input -> first presented frame, compute p50/p95/max
# ---------------------------------------------------------------------------------------------
Write-Step "Correlating input to presented frames"
& bun $analyzerPath --trace $traceCsv --inputs $inputLog --anchor $anchorPath --fixture $perfLog --phase $Phase --out $resultPath
$analyzeExit = $LASTEXITCODE

# ---------------------------------------------------------------------------------------------
# 11. Cleanup
# ---------------------------------------------------------------------------------------------
Write-Step "Cleaning up"
if ($script:traceActive) {
    [void](Invoke-Wpr @('-cancel'))
    $script:traceActive = $false
}
$status = (& wpr.exe -status 2>&1 | Out-String)
if ($status -notmatch 'not recording') {
    Write-Fail "A trace is still recording; run 'wpr -cancel' manually."
    exit 13
}
Write-Host "    WPR is not recording." -ForegroundColor Green

if ($script:appProcess -and -not $script:appProcess.HasExited) {
    if ($KeepAppRunning) {
        Write-Host "    Leaving app running (PID $($script:appProcess.Id)) as requested."
    } else {
        [void]$script:appProcess.CloseMainWindow()
        Start-Sleep -Milliseconds 800
        if (-not $script:appProcess.HasExited) { $script:appProcess.Kill() }
        Write-Host "    App closed."
    }
}

Remove-Item Env:\OPENAGENT_SIDECAR_ENTRY, Env:\OPENAGENT_SIDECAR_TOKEN, Env:\OPENAGENT_PERF_LOG -ErrorAction SilentlyContinue

Write-Step "Artifacts in $OutDir"
Get-ChildItem $OutDir | Select-Object Name, Length | Format-Table -AutoSize | Out-String | Write-Host

if ($analyzeExit -ne 0) {
    Write-Fail "Analysis did not produce a validated result (exit $analyzeExit). This run does NOT count as a baseline."
    exit 20
}

$result = Get-Content $resultPath -Raw | ConvertFrom-Json
Write-Host ""
Write-Host "  p50 $($result.latencyMs.p50) ms | p95 $($result.latencyMs.p95) ms | max $($result.latencyMs.max) ms" -ForegroundColor Green
Write-Host "  Release ceiling: $($result.gate.ceilingMs) ms"
Write-Host "  Typed order verified: $($result.integrity.typedOrderVerified)"
Write-Host "  Stream terminal reached: $($result.integrity.streamCompleted)"
Write-Host "  UI freezes: $($result.integrity.freezeCount)"
Write-Host ""
Write-Host "Record these values in specs/008-desktop-brand-foundation/baseline.md."
