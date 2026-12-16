<#
.SYNOPSIS
Minimal Windows UI Automation driver for the release `openagent-native.exe`.

The GPUI Kit stdin driver only runs in debug builds, so release rehearsals
drive the shipped window through Windows UI Automation: it exposes the same
accessible names (`Settings`, `Connect…`, `Anthropic / anthropic-chat-model`)
and the composer's `chat-input` automation id.

Actions (one per invocation, prints one line per result):
  dump                              list every named descendant
  count <name>                      number of descendants with that name
  statuses                          every StatusBar name (runtime and chat state)
  close                             WindowPattern.Close on the main window
  scroll <percent>                  ScrollPattern.SetScrollPercent on the first scrollable
  invoke <name> [index]             Invoke/SelectionItem on the nth match
  invoke-child <parent> <child>     invoke <child> inside the first <parent>
  setvalue <name> <value> [index]   ValuePattern.SetValue on the nth match
  getvalue <name> [index]           ValuePattern.Current.Value on the nth match
  enabled <name> [index]            IsEnabled of the nth match
  patterns <name> [index]           supported UI Automation patterns
  focus <name> [index]              SetFocus on the nth match
#>
param(
  [Parameter(Mandatory = $true)][int]$ProcessId,
  [Parameter(Mandatory = $true)][string]$Action,
  [string]$Name = "",
  [string]$Child = "",
  [string]$Value = "",
  [int]$Index = 0
)

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$root = [System.Windows.Automation.AutomationElement]::RootElement
$processCondition = New-Object System.Windows.Automation.PropertyCondition(
  [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
$window = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, $processCondition)
if ($null -eq $window) {
  Write-Output "NOWINDOW"
  exit 1
}

function Get-ByName([string]$wanted, $scope) {
  $condition = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::NameProperty, $wanted)
  return @($scope.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition))
}

function Invoke-Element($element) {
  $pattern = $null
  if ($element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
    $pattern.Invoke()
    return "INVOKED"
  }
  if ($element.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) {
    $pattern.Select()
    return "SELECTED"
  }
  # A popover trigger reports ExpandCollapse, the same way the legacy WebView
  # trigger did (aria-haspopup on a button).
  if ($element.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$pattern)) {
    $pattern.Expand()
    return "EXPANDED"
  }
  return "NOPATTERN"
}

switch ($Action) {
  "dump" {
    $all = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants,
      [System.Windows.Automation.Condition]::TrueCondition)
    Write-Output ("TOTAL=" + $all.Count)
    foreach ($element in $all) {
      $info = $element.Current
      if (-not $info.Name) { continue }
      Write-Output ($info.ControlType.ProgrammaticName + " | " + $info.Name + " | id=" + $info.AutomationId)
    }
  }
  "statuses" {
    # Every StatusBar name, one per line: cheap polling for runtime and chat state.
    $condition = New-Object System.Windows.Automation.PropertyCondition(
      [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
      [System.Windows.Automation.ControlType]::StatusBar)
    foreach ($element in $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)) {
      Write-Output ("STATUS=" + $element.Current.Name)
    }
  }
  "close" {
    $pattern = $null
    if ($window.TryGetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern, [ref]$pattern)) {
      $pattern.Close()
      Write-Output "CLOSED"
    } else {
      Write-Output "NOWINDOWPATTERN"
      exit 2
    }
  }
  "scroll" {
    # Scroll the first element that supports ScrollPattern to a vertical percent.
    $all = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants,
      [System.Windows.Automation.Condition]::TrueCondition)
    $percent = [double]$Value
    foreach ($element in $all) {
      $pattern = $null
      if ($element.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern, [ref]$pattern)) {
        if ($pattern.Current.VerticallyScrollable) {
          $pattern.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, $percent)
          Write-Output ("SCROLLED " + $pattern.Current.VerticalScrollPercent)
          exit 0
        }
      }
    }
    Write-Output "NOSCROLLPATTERN"
    exit 2
  }
  "count" {
    $matches = Get-ByName $Name $window
    Write-Output ("COUNT=" + $matches.Count)
  }
  "invoke" {
    $matches = Get-ByName $Name $window
    if ($matches.Count -le $Index) {
      Write-Output ("MISS count=" + $matches.Count)
      exit 2
    }
    Write-Output (Invoke-Element $matches[$Index])
  }
  "invoke-child" {
    $parents = Get-ByName $Name $window
    if ($parents.Count -eq 0) {
      Write-Output "MISS parent"
      exit 2
    }
    $children = Get-ByName $Child $parents[0]
    if ($children.Count -eq 0) {
      Write-Output "MISS child"
      exit 2
    }
    Write-Output (Invoke-Element $children[0])
  }
  "patterns" {
    $matches = Get-ByName $Name $window
    if ($matches.Count -le $Index) {
      Write-Output ("MISS count=" + $matches.Count)
      exit 2
    }
    $names = @()
    foreach ($entry in $matches[$Index].GetSupportedPatterns()) {
      $names += $entry.ProgrammaticName
    }
    Write-Output ("PATTERNS=" + ($names -join ","))
  }
  "enabled" {
    $matches = Get-ByName $Name $window
    if ($matches.Count -le $Index) {
      Write-Output ("MISS count=" + $matches.Count)
      exit 2
    }
    Write-Output ("ENABLED=" + $matches[$Index].Current.IsEnabled.ToString().ToLower())
  }
  "focus" {
    $matches = Get-ByName $Name $window
    if ($matches.Count -le $Index) {
      Write-Output ("MISS count=" + $matches.Count)
      exit 2
    }
    $pattern = $null
    if ($matches[$Index].TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
      $matches[$Index].SetFocus()
      Write-Output "FOCUSED"
    } else {
      $matches[$Index].SetFocus()
      Write-Output "FOCUSED"
    }
  }
  "getvalue" {
    $matches = Get-ByName $Name $window
    if ($matches.Count -le $Index) {
      Write-Output ("MISS count=" + $matches.Count)
      exit 2
    }
    $pattern = $null
    if ($matches[$Index].TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
      Write-Output ("VALUE=" + $pattern.Current.Value)
    } else {
      Write-Output "NOVALUEPATTERN"
    }
  }
  "setvalue" {
    $matches = Get-ByName $Name $window
    if ($matches.Count -le $Index) {
      Write-Output ("MISS count=" + $matches.Count)
      exit 2
    }
    $pattern = $null
    if ($matches[$Index].TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
      $pattern.SetValue($Value)
      Write-Output "SET"
    } else {
      Write-Output "NOVALUEPATTERN"
    }
  }
  default {
    Write-Output ("UNKNOWN ACTION " + $Action)
    exit 3
  }
}
