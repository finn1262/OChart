$exe = Join-Path $PWD 'release\win-unpacked\O-Chart.exe'
if (-not (Test-Path $exe)) { throw "Missing packaged executable: $exe" }
$p = Start-Process -FilePath $exe -PassThru
Start-Sleep -Seconds 5
$alive = -not $p.HasExited
if ($alive) { Stop-Process -Id $p.Id -Force }
if (-not $alive) { throw "Packaged executable exited early with code $($p.ExitCode)" }
Write-Output "OCHART_PACKAGED_SMOKE_OK pid=$($p.Id)"
