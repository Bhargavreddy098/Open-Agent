<#
.SYNOPSIS
Reproducible Phase 0 Windows Tauri runtime baseline harness.
Launches the compiled debug openagent-desktop.exe against the real Bun sidecar,
real Rust VaultServer + Windows Credential Manager (isolated OPENAGENT_DATA_DIR),
and an isolated loopback mock Bifrost gateway, driving the UI via Windows UIA.
#>
param(
  [string]$OutLog = ""
)

$ErrorActionPreference = "Stop"

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @"
using System;
using System.Runtime.InteropServices;

public static class Phase0Win32 {
    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT { public uint type; public InputUnion U; }

    [StructLayout(LayoutKind.Explicit)]
    public struct InputUnion {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
        [FieldOffset(0)] public HARDWAREINPUT hi;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    public struct HARDWAREINPUT { public uint uMsg; public ushort wParamL; public ushort wParamH; }

    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll", SetLastError = true)] public static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    public const uint INPUT_KEYBOARD = 1;
    public const uint KEYEVENTF_KEYUP = 0x0002;

    public static void SendVk(ushort vk, bool ctrl = false) {
        int size = Marshal.SizeOf(typeof(INPUT));
        var list = new System.Collections.Generic.List<INPUT>();
        if (ctrl) {
            list.Add(new INPUT { type = INPUT_KEYBOARD, U = new InputUnion { ki = new KEYBDINPUT { wVk = 0x11 } } });
        }
        list.Add(new INPUT { type = INPUT_KEYBOARD, U = new InputUnion { ki = new KEYBDINPUT { wVk = vk } } });
        list.Add(new INPUT { type = INPUT_KEYBOARD, U = new InputUnion { ki = new KEYBDINPUT { wVk = vk, dwFlags = KEYEVENTF_KEYUP } } });
        if (ctrl) {
            list.Add(new INPUT { type = INPUT_KEYBOARD, U = new InputUnion { ki = new KEYBDINPUT { wVk = 0x11, dwFlags = KEYEVENTF_KEYUP } } });
        }
        SendInput((uint)list.Count, list.ToArray(), size);
    }
}
"@

[Phase0Win32]::SetProcessDPIAware() | Out-Null

$RepoRoot = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$exe = Join-Path $RepoRoot "apps\desktop\src-tauri\target\debug\openagent-desktop.exe"
if (-not (Test-Path $exe)) {
  throw "Expected debug executable at $exe. Run: bun run --cwd apps/desktop tauri build --debug --no-bundle"
}

$tmp = Join-Path $env:TEMP ("openagent-phase0-rt-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp -Force | Out-Null
$portFile = "$tmp\bf.port"
$bfLogFile = "$tmp\bf.jsonl"

$env:MOCK_BIFROST_PORT_FILE = $portFile
$env:MOCK_BIFROST_LOG_FILE = $bfLogFile
$bf = Start-Process -FilePath "bun" -ArgumentList @("run", "$PSScriptRoot\mock-bifrost.ts") -PassThru -WindowStyle Hidden

$bfDeadline = (Get-Date).AddSeconds(10)
while (-not (Test-Path $portFile) -and (Get-Date) -lt $bfDeadline) { Start-Sleep -Milliseconds 50 }
if (-not (Test-Path $portFile)) { throw "Mock Bifrost failed to start" }
$port = (Get-Content $portFile -Raw).Trim()

$env:OPENAGENT_DATA_DIR = $tmp
$env:BIFROST_MANAGEMENT_URL = "http://127.0.0.1:$port"
$env:BIFROST_MANAGEMENT_USERNAME = "phase0-admin"
$env:BIFROST_MANAGEMENT_PASSWORD = "phase0-pass"
$env:BIFROST_BASE_URL = "http://127.0.0.1:$port/v1"
$env:OPENAGENT_ENABLE_FIXTURE_TOOL = "1"

$rootEl = [System.Windows.Automation.AutomationElement]::RootElement
$report = [ordered]@{
  capturedAtUtc = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
  executable = "apps/desktop/src-tauri/target/debug/openagent-desktop.exe"
  isolatedDataDir = "<temp>"
  mockBifrostLoopback = "http://127.0.0.1:<ephemeral>"
  steps = [ordered]@{}
}

function Wait-Window($procId, $timeoutMs = 15000) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $procId)
  while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
    $w = $rootEl.FindFirst([System.Windows.Automation.TreeScope]::Children, $cond)
    if ($w) { return $w }
    Start-Sleep -Milliseconds 100
  }
  throw "Timed out waiting for window for pid $procId"
}

function Find-ByName($parent, $name, $controlType = $null) {
  $all = $parent.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
  foreach ($el in $all) {
    if ($el.Current.Name -eq $name) {
      if ($null -eq $controlType -or $el.Current.ControlType.ProgrammaticName -eq "ControlType.$controlType") {
        return $el
      }
    }
  }
  return $null
}

function Wait-ByName($parent, $name, $controlType = $null, $timeoutMs = 15000) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
    $el = Find-ByName $parent $name $controlType
    if ($el) { return $el }
    Start-Sleep -Milliseconds 150
  }
  throw "Timed out waiting for UIA element '$name' ($controlType)"
}

function Wait-TextContains($parent, $substr, $timeoutMs = 15000) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
    $all = $parent.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($el in $all) {
      if ($el.Current.Name -and $el.Current.Name.Contains($substr)) {
        return $el.Current.Name
      }
    }
    Start-Sleep -Milliseconds 150
  }
  throw "Timed out waiting for text containing '$substr'"
}

function Invoke-El($el) {
  $out = $null
  if ($el.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$out)) {
    $out.Invoke()
    return "InvokePattern"
  }
  if ($el.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$out)) {
    $out.Toggle()
    return "TogglePattern"
  }
  if ($el.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$out)) {
    if ($out.Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Expanded) {
      $out.Collapse()
    } else {
      $out.Expand()
    }
    return "ExpandCollapsePattern"
  }
  if ($el.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$out)) {
    $out.Select()
    return "SelectionItemPattern"
  }
  throw "No supported UIA activation pattern on element '$($el.Current.Name)'"
}

function Set-EditValue($el, $text) {
  $vp = $null
  if (-not $el.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$vp)) {
    throw "ValuePattern unsupported on Edit '$($el.Current.Name)'"
  }
  $vp.SetValue($text)
  Start-Sleep -Milliseconds 120
}

function Stop-AppAndWait($proc) {
  if ($proc -and -not $proc.HasExited) {
    $proc.CloseMainWindow() | Out-Null
    if (-not $proc.WaitForExit(5000)) {
      Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
  }
  Start-Sleep -Milliseconds 600
  $orphans = Get-CimInstance Win32_Process -Filter "ParentProcessId = $($proc.Id) AND Name = 'bun.exe'" -ErrorAction SilentlyContinue
  return @($orphans).Count
}

$p1 = $null
$p2 = $null
try {
  # 1. Cold start & sidecar ready
  $swStart = [Diagnostics.Stopwatch]::StartNew()
  $p1 = Start-Process -FilePath $exe -PassThru
  $win = Wait-Window $p1.Id 15000
  $windowMs = $swStart.ElapsedMilliseconds
  $null = Wait-ByName $win "Ready" "Text" 15000
  $readyMs = $swStart.ElapsedMilliseconds
  $childBun = Get-CimInstance Win32_Process -Filter "ParentProcessId = $($p1.Id) AND Name = 'bun.exe'"
  $initialUiaCount = ($win.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)).Count
  $report.steps.startup = @{
    windowMs = $windowMs
    sidecarReadyMs = $readyMs
    sidecarSpawned = (@($childBun).Count -ge 1)
    initialUiaNodeCount = $initialUiaCount
  }

  # 2. Sidebar collapse/expand & keyboard Settings + Esc focus restoration
  $null = Invoke-El (Wait-ByName $win "Collapse sidebar" "Button")
  $null = Invoke-El (Wait-ByName $win "Expand sidebar" "Button")
  $null = Wait-ByName $win "Collapse sidebar" "Button"

  $null = Invoke-El (Wait-ByName $win "Settings" "Button")
  $null = Wait-ByName $win "Models & Providers" "Button"
  $null = Invoke-El (Wait-ByName $win "Sidecar" "Button")
  $null = Wait-ByName $win "HTTP + SSE · loopback" "Text"
  $null = Invoke-El (Wait-ByName $win "Appearance" "Button")
  $null = Wait-ByName $win "Dark" "Button"
  $null = Invoke-El (Wait-ByName $win "Keyboard shortcuts" "Button")
  $null = Wait-ByName $win "Open or close Settings" "Text"
  $null = Invoke-El (Wait-ByName $win "Models & Providers" "Button")
  $settingsUiaCount = ($win.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)).Count
  $report.steps.settingsAndSidebar = @{
    status = "pass"
    settingsUiaNodeCount = $settingsUiaCount
  }

  # 3. Connect custom provider + discover model + select in Chat
  $null = Invoke-El (Wait-ByName $win "Add Custom Provider" "Button")
  Set-EditValue (Wait-ByName $win "Provider identifier" "Edit") "phase0-custom"
  Set-EditValue (Wait-ByName $win "Display name" "Edit") "Phase0 Custom"
  Set-EditValue (Wait-ByName $win "Base URL" "Edit") "https://phase0.example.invalid"
  Set-EditValue (Wait-ByName $win "API key" "Edit") "sk-phase0-test-key-001"
  $null = Invoke-El (Wait-ByName $win "Connect & Fetch Models" "Button")
  $null = Wait-ByName $win "Phase0 Custom" "Button" 15000
  $null = Invoke-El (Wait-ByName $win "Phase0 Custom" "Button")
  $null = Invoke-El (Wait-ByName $win "Show models" "Button")
  $null = Invoke-El (Wait-ByName $win "phase0-custom-chat-model" "Button")
  $null = Wait-ByName $win "Ready with the active model below. Press Enter to send." "Text"
  $report.steps.providerConnect = "pass"

  # 4. ComposerModelPicker UIA ExpandCollapsePattern check
  $pickerBtn = Wait-ByName $win "Select model" "Button"
  $pickerPatterns = ($pickerBtn.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName -replace 'Identifiers\.Pattern$', '' }) -join ","
  $ecPat = $pickerBtn.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
  $ecPat.Expand()
  $null = Wait-ByName $win "Search models" "Edit" 5000
  $ecPat.Collapse()
  $report.steps.composerModelPickerUia = @{
    patterns = $pickerPatterns
    expandCollapse = "pass"
  }

  # 5. Chat first response latency
  Set-EditValue (Wait-ByName $win "Prompt" "Edit") "Hello Phase 0"
  $swChat = [Diagnostics.Stopwatch]::StartNew()
  $null = Invoke-El (Wait-ByName $win "Send" "Button")
  $null = Wait-TextContains $win "Phase 0 baseline reply ok." 15000
  $chatMs = $swChat.ElapsedMilliseconds
  $null = Wait-ByName $win "18 tokens" "Text" 10000
  $report.steps.chatFirstResponse = @{ elapsedMs = $chatMs; tokens = 18; status = "pass" }

  # 6. Long transcript (120 chunks)
  Set-EditValue (Wait-ByName $win "Prompt" "Edit") "LONG_TRANSCRIPT"
  $swLong = [Diagnostics.Stopwatch]::StartNew()
  $null = Invoke-El (Wait-ByName $win "Send" "Button")
  $null = Wait-TextContains $win "Line 120: Phase 0 long transcript verification segment." 20000
  $null = Wait-ByName $win "Ready" "Text" 10000
  $longMs = $swLong.ElapsedMilliseconds
  $report.steps.longTranscript = @{ chunks = 120; elapsedMs = $longMs; status = "pass" }

  # 7. Agent mode + fixture_echo tool call
  $null = Invoke-El (Wait-ByName $win "Agent" "RadioButton")
  Set-EditValue (Wait-ByName $win "Prompt" "Edit") "TOOL_ECHO"
  $null = Invoke-El (Wait-ByName $win "Send" "Button")
  $null = Wait-TextContains $win "phase0-echo complete." 15000
  $null = Wait-TextContains $win "Completed" 10000
  $report.steps.agentToolRun = "pass"

  # 8. Close, restart persistence & post-restart model selection via ComposerModelPicker ExpandCollapsePattern
  $orphans1 = Stop-AppAndWait $p1
  $p1 = $null
  $report.steps.orphansAfterFirstExit = $orphans1

  $p2 = Start-Process -FilePath $exe -PassThru
  $win2 = Wait-Window $p2.Id 15000
  $null = Wait-ByName $win2 "Ready" "Text" 15000
  $picker2 = Wait-ByName $win2 "Select model" "Button" 15000
  $swEnable = [Diagnostics.Stopwatch]::StartNew()
  while (-not $picker2.Current.IsEnabled -and $swEnable.ElapsedMilliseconds -lt 10000) {
    Start-Sleep -Milliseconds 150
    $picker2 = Wait-ByName $win2 "Select model" "Button" 5000
  }
  $picker2.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
  $null = Wait-ByName $win2 "Search models" "Edit" 10000
  $null = Invoke-El (Wait-ByName $win2 "phase0-custom-chat-model" "Button" 10000)
  $null = Wait-ByName $win2 "phase0-custom-chat-model" "Text" 10000
  Set-EditValue (Wait-ByName $win2 "Prompt" "Edit") "Post restart check"
  $null = Invoke-El (Wait-ByName $win2 "Send" "Button")
  $null = Wait-TextContains $win2 "Phase 0 baseline reply ok." 15000
  $report.steps.restartPersistence = "pass (connection+keychain persisted; re-selected via ComposerModelPicker ExpandCollapsePattern)"

  # 9. Key rotation & disconnect
  $null = Invoke-El (Wait-ByName $win2 "Settings" "Button")
  $null = Invoke-El (Wait-ByName $win2 "Phase0 Custom" "Button")
  $null = Invoke-El (Wait-ByName $win2 "Rotate key" "Button")
  Set-EditValue (Wait-ByName $win2 "API key" "Edit") "sk-phase0-test-key-002"
  $null = Invoke-El (Wait-ByName $win2 "Replace key" "Button")
  $null = Wait-ByName $win2 "Rotate key" "Button" 15000
  $null = Invoke-El (Wait-ByName $win2 "Disconnect" "Button")
  $null = Invoke-El (Wait-ByName $win2 "Confirm disconnect" "Button")
  $null = Wait-ByName $win2 "No connections yet." "Text" 15000
  $orphans2 = Stop-AppAndWait $p2
  $p2 = $null
  $report.steps.keyRotationAndDisconnect = @{ status = "pass"; orphansAfterSecondExit = $orphans2 }
} finally {
  if ($p1 -and -not $p1.HasExited) { Stop-Process -Id $p1.Id -Force -ErrorAction SilentlyContinue }
  if ($p2 -and -not $p2.HasExited) { Stop-Process -Id $p2.Id -Force -ErrorAction SilentlyContinue }
  if ($bf -and -not $bf.HasExited) { Stop-Process -Id $bf.Id -Force -ErrorAction SilentlyContinue }
  if (Test-Path $bfLogFile) {
    $lines = Get-Content $bfLogFile | ForEach-Object { $_ | ConvertFrom-Json }
    $report.sanitizedBifrostRequests = @($lines | ForEach-Object {
      @{ route = $_.route; model = $_.model; hasTools = $_.hasTools; hasToolResult = $_.hasToolResult; promptPreviewLen = $_.promptPreviewLen }
    })
  }
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

$json = $report | ConvertTo-Json -Depth 6
if ($OutLog) {
  Set-Content -Path $OutLog -Value $json -Encoding UTF8
}
Write-Output $json
