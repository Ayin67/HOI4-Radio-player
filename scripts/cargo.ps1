# Dev helper: run cargo with the machine's portable MSVC Build Tools environment.
# Usage (pass the cargo command as ONE quoted string, so -p / --package are not
# parsed as PowerShell parameters):
#   pwsh -NoProfile -File scripts/cargo.ps1 "build"
#   pwsh -NoProfile -File scripts/cargo.ps1 "test -p aero-core"
#   pwsh -NoProfile -File scripts/cargo.ps1 "build --release -p aero-daemon"
# Override the VS location with $env:AERO_VS_BUILD_TOOLS if needed.
param(
    [Parameter(Position = 0)]
    [string]$Command = '--version',
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$Rest
)
$ErrorActionPreference = 'Stop'
$candidates = @()
if ($env:AERO_VS_BUILD_TOOLS) { $candidates += $env:AERO_VS_BUILD_TOOLS }
$candidates += @(
    'D:\DevTools\VSBuildTools',
    'C:\Program Files\Microsoft Visual Studio\2022\BuildTools',
    'C:\Program Files\Microsoft Visual Studio\2022\Community',
    'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools',
    'C:\Program Files\Microsoft Visual Studio\2022\Enterprise'
)
$vcvars = $null
foreach ($c in $candidates) {
    $p = Join-Path $c 'VC\Auxiliary\Build\vcvars64.bat'
    if (Test-Path $p) { $vcvars = $p; break }
}
if (-not $vcvars) {
    Write-Error 'MSVC Build Tools (vcvars64.bat) not found. Set AERO_VS_BUILD_TOOLS to the VS installation root.'
    exit 2
}
$full = ('cargo ' + $Command + ' ' + ($Rest -join ' ')).Trim()
$line = 'call "' + $vcvars + '" >nul 2>nul && ' + $full
cmd /c $line
exit $LASTEXITCODE
