# External UI Automation verification for the OChart UIA bridge (#47).
#
# Launches the uia_demo example window, inspects it with the .NET UIAutomationClient managed
# client (System.Windows.Automation.AutomationElement), exercises the Invoke, Value, Toggle and
# SelectionItem patterns plus SetFocus, checks that the demo applied every action, closes the
# window and prints the demo's own action log.
#
# Usage (from the repository root, after building the example):
#   cargo build -p ochart-platform-windows --example uia_demo --locked
#   powershell -NoProfile -ExecutionPolicy Bypass -File crates\ochart-platform-windows\examples\uia_demo_verify.ps1
param(
    [string]$Exe = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

if (-not $Exe) {
    $Exe = Join-Path $PSScriptRoot "..\..\..\target\debug\examples\uia_demo.exe"
}
if (-not (Test-Path $Exe)) {
    Write-Output "FAIL: demo binary not found at $Exe (build the uia_demo example first)"
    exit 1
}

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = (Resolve-Path $Exe).Path
$psi.Arguments = "--seconds 30"
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.UseShellExecute = $false
$psi.CreateNoWindow = $true
$proc = [System.Diagnostics.Process]::Start($psi)

$failures = New-Object System.Collections.Generic.List[string]
function Check([string]$label, [bool]$condition) {
    if ($condition) { Write-Output "PASS: $label" } else { Write-Output "FAIL: $label"; $failures.Add($label) }
}

$line = $null
for ($i = 0; $i -lt 50; $i++) {
    $line = $proc.StandardOutput.ReadLine()
    if ($line -ne $null -and $line -match '^READY HWND=(\d+)') { break }
    if ($line -ne $null) { Write-Output "demo: $line" }
}
if ($line -notmatch '^READY HWND=(\d+)') {
    Write-Output "FAIL: no READY line from uia_demo"
    try { $proc.Kill() } catch { }
    exit 1
}
$hwnd = [IntPtr]([long]$Matches[1])
Write-Output "READY line: $line"

Start-Sleep -Milliseconds 300
$ae = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
Write-Output ("ROOT Name=[{0}] Type=[{1}] Rect=[{2}] Offscreen={3}" -f $ae.Current.Name, $ae.Current.ControlType.ProgrammaticName, $ae.Current.BoundingRectangle, $ae.Current.IsOffscreen)
Check "root exposes Window control type and title" (($ae.Current.Name -eq "OChart UIA Demo") -and ($ae.Current.ControlType.ProgrammaticName -eq "ControlType.Window"))

$desc = $ae.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
Write-Output "DESCENDANTS: $($desc.Count)"
foreach ($el in $desc) {
    $c = $el.Current
    Write-Output ("  Name=[{0}] Type=[{1}] Enabled={2} Focusable={3} Focused={4} Offscreen={5}" -f $c.Name, $c.ControlType.ProgrammaticName, $c.IsEnabled, $c.IsKeyboardFocusable, $c.HasKeyboardFocus, $c.IsOffscreen)
}
Check "14 descendant nodes are reachable" ($desc.Count -eq 14)

function Find-ByName([string]$name) {
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)
    return $ae.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
}
function Find-ByNameAndType([string]$name, $controlType) {
    $nameCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)
    $typeCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $controlType)
    $both = New-Object System.Windows.Automation.AndCondition($nameCond, $typeCond)
    return $ae.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $both)
}
function Try-Pattern($el, $pattern) {
    $obj = $null
    if ($el -ne $null -and $el.TryGetCurrentPattern($pattern, [ref]$obj)) { return $obj }
    return $null
}

# Invoke
$save = Find-ByNameAndType "Save" ([System.Windows.Automation.ControlType]::Button)
Check "Save button found with Button control type" ($save -ne $null)
$invoke = Try-Pattern $save ([System.Windows.Automation.InvokePattern]::Pattern)
Check "Save exposes InvokePattern" ($invoke -ne $null)
if ($invoke -ne $null) { $invoke.Invoke(); Write-Output "SAVE invoked" }

# Value (editable text input)
$symbol = Find-ByNameAndType "Symbol" ([System.Windows.Automation.ControlType]::Edit)
Check "Symbol text input found with Edit control type" ($symbol -ne $null)
$value = Try-Pattern $symbol ([System.Windows.Automation.ValuePattern]::Pattern)
Check "Symbol exposes ValuePattern" ($value -ne $null)
Write-Output ("SYMBOL value before: [{0}] readOnly={1}" -f $value.Current.Value, $value.Current.IsReadOnly)
Check "Symbol initial value is BTCUSD" ($value.Current.Value -eq "BTCUSD")
$value.SetValue("ETHUSDT")

# Toggle
$grid = Find-ByNameAndType "Show grid" ([System.Windows.Automation.ControlType]::CheckBox)
Check "Show grid found with CheckBox control type" ($grid -ne $null)
$toggle = Try-Pattern $grid ([System.Windows.Automation.TogglePattern]::Pattern)
Write-Output ("GRID toggle state before: {0}" -f $toggle.Current.ToggleState)
Check "Show grid starts On" ($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On)
$toggle.Toggle()

# SelectionItem (tab and list row)
$tab = Find-ByNameAndType "Appearance" ([System.Windows.Automation.ControlType]::TabItem)
Check "Appearance tab found with TabItem control type" ($tab -ne $null)
$sel = Try-Pattern $tab ([System.Windows.Automation.SelectionItemPattern]::Pattern)
Check "Appearance tab exposes SelectionItemPattern" ($sel -ne $null)
Check "Appearance tab starts unselected" (-not $sel.Current.IsSelected)
$sel.Select()

$row = Find-ByNameAndType "SOLUSDT" ([System.Windows.Automation.ControlType]::ListItem)
Check "SOLUSDT row found with ListItem control type" ($row -ne $null)
$rowSel = Try-Pattern $row ([System.Windows.Automation.SelectionItemPattern]::Pattern)
Check "SOLUSDT row starts unselected" (-not $rowSel.Current.IsSelected)
$rowSel.Select()

# Value on combo box
$combo = Find-ByNameAndType "Timeframe" ([System.Windows.Automation.ControlType]::ComboBox)
Check "Timeframe found with ComboBox control type" ($combo -ne $null)
$comboValue = Try-Pattern $combo ([System.Windows.Automation.ValuePattern]::Pattern)
Write-Output ("TIMEFRAME value before: [{0}]" -f $comboValue.Current.Value)
$comboValue.SetValue("5m")

# Disabled control
$disabled = Find-ByNameAndType "Disabled action" ([System.Windows.Automation.ControlType]::Button)
Check "Disabled button reports IsEnabled = false" (($disabled -ne $null) -and (-not $disabled.Current.IsEnabled))

# SetFocus
$symbol.SetFocus()

Start-Sleep -Milliseconds 600

$desc2 = $ae.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
Write-Output "AFTER ACTIONS DESCENDANTS: $($desc2.Count)"
foreach ($el in $desc2) {
    $c = $el.Current
    Write-Output ("  Name=[{0}] Type=[{1}] Focused={2}" -f $c.Name, $c.ControlType.ProgrammaticName, $c.HasKeyboardFocus)
}

$symbol2 = Find-ByNameAndType "Symbol" ([System.Windows.Automation.ControlType]::Edit)
$value2 = Try-Pattern $symbol2 ([System.Windows.Automation.ValuePattern]::Pattern)
Write-Output ("SYMBOL value after: [{0}] focused={1}" -f $value2.Current.Value, $symbol2.Current.HasKeyboardFocus)
Check "SetValue delivered to the app and re-read as ETHUSDT" ($value2.Current.Value -eq "ETHUSDT")
Check "SetFocus delivered to the app (Symbol reports focus)" ($symbol2.Current.HasKeyboardFocus)

$grid2 = Find-ByNameAndType "Show grid" ([System.Windows.Automation.ControlType]::CheckBox)
$toggle2 = Try-Pattern $grid2 ([System.Windows.Automation.TogglePattern]::Pattern)
Write-Output ("GRID toggle state after: {0}" -f $toggle2.Current.ToggleState)
Check "Toggle delivered (Show grid is Off)" ($toggle2.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off)

$tab2 = Find-ByNameAndType "Appearance" ([System.Windows.Automation.ControlType]::TabItem)
$sel2 = Try-Pattern $tab2 ([System.Windows.Automation.SelectionItemPattern]::Pattern)
Check "Tab Select delivered (Appearance selected)" ($sel2.Current.IsSelected)

$row2 = Find-ByNameAndType "SOLUSDT" ([System.Windows.Automation.ControlType]::ListItem)
$rowSel2 = Try-Pattern $row2 ([System.Windows.Automation.SelectionItemPattern]::Pattern)
Check "List Select delivered (SOLUSDT selected)" ($rowSel2.Current.IsSelected)

$combo2 = Find-ByNameAndType "Timeframe" ([System.Windows.Automation.ControlType]::ComboBox)
$comboValue2 = Try-Pattern $combo2 ([System.Windows.Automation.ValuePattern]::Pattern)
Write-Output ("TIMEFRAME value after: [{0}]" -f $comboValue2.Current.Value)
Check "ComboBox SetValue delivered (5m)" ($comboValue2.Current.Value -eq "5m")

$status = Find-ByNameAndType "Saved 1 time(s)" ([System.Windows.Automation.ControlType]::Text)
Check "Invoke delivered (status text is now Saved 1 time(s))" ($status -ne $null)

# Close the demo window and collect its stdout.
$proc.CloseMainWindow() | Out-Null
if (-not $proc.WaitForExit(4000)) { $proc.Kill(); Write-Output "NOTE: demo killed after timeout" }
Write-Output "--- DEMO STDOUT ---"
Write-Output $proc.StandardOutput.ReadToEnd()
$err = $proc.StandardError.ReadToEnd()
if ($err) { Write-Output "--- DEMO STDERR ---"; Write-Output $err }
Write-Output "EXITCODE: $($proc.ExitCode)"
Write-Output "FAILURES: $($failures.Count)"
if ($failures.Count -gt 0) { exit 1 }
exit 0
