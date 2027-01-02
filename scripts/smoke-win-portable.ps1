$version = (Get-Content (Join-Path $PWD 'package.json') -Raw | ConvertFrom-Json).version
$exe = Join-Path $PWD "release\O-Chart-$version-win-x64-portable.exe"
& (Join-Path $PWD 'scripts\smoke-win.ps1') -ExePath $exe -Marker 'OCHART_PORTABLE_SMOKE_OK'
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
