param(
  [string] $ExePath = (Join-Path $PWD 'release\win-unpacked\O-Chart.exe'),
  [string] $Marker = 'OCHART_PACKAGED_SMOKE_OK',
  [string] $ExpectedTitle = 'O-Chart',
  [int] $WaitSeconds = 30
)
if (-not (Test-Path $ExePath)) { throw "Missing packaged executable: $ExePath" }

function Get-ProcessTree([int] $ProcessId) {
  $tree = @()
  $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$ProcessId" -ErrorAction SilentlyContinue)
  foreach ($child in $children) { $tree += Get-ProcessTree ([int] $child.ProcessId) }
  try { $tree += Get-Process -Id $ProcessId -ErrorAction Stop } catch { }
  return $tree
}

function Stop-ProcessTree([int] $ProcessId) {
  $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$ProcessId" -ErrorAction SilentlyContinue)
  foreach ($child in $children) { Stop-ProcessTree ([int] $child.ProcessId) }
  try { Stop-Process -Id $ProcessId -Force -ErrorAction Stop } catch { }
}

$userData = Join-Path $env:TEMP ("ochart-smoke-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $userData -Force | Out-Null
$p = Start-Process -FilePath $ExePath -ArgumentList "--user-data-dir=`"$userData`"" -PassThru
try {
  $deadline = (Get-Date).AddSeconds($WaitSeconds)
  $title = ''
  while ((Get-Date) -lt $deadline) {
    $p.Refresh()
    if ($p.HasExited) { throw "Executable exited early with code $($p.ExitCode): $ExePath" }
    $tree = Get-ProcessTree ([int] $p.Id)
    $candidate = $tree | ForEach-Object { $_.MainWindowTitle } | Where-Object { $_ } | Select-Object -First 1
    $title = if ($candidate) { [string] $candidate } else { '' }
    if ($title.Contains($ExpectedTitle)) { break }
    Start-Sleep -Milliseconds 500
  }
  if (-not $title.Contains($ExpectedTitle)) {
    throw "Expected window title containing '$ExpectedTitle', got '$title' for $ExePath"
  }
  Write-Output "$Marker pid=$($p.Id) title='$title' exe=$ExePath"
} finally {
  if (-not $p.HasExited) { Stop-ProcessTree ([int] $p.Id) }
  try { Remove-Item -LiteralPath $userData -Recurse -Force -ErrorAction SilentlyContinue } catch { }
}
