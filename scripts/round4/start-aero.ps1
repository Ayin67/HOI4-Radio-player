# Aero Music · Round 4 desktop launcher (Electron shell + embedded local gateway + real Rust daemon).
# Usage: pwsh -NoProfile -File scripts/round4/start-aero.ps1 [--data-dir <dir>]
param([Parameter(ValueFromRemainingArguments = $true)] [string[]]$AeroArgs)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$frontend = Join-Path $root 'frontend'
$electron = Join-Path $frontend 'node_modules\electron\dist\electron.exe'
if (-not (Test-Path $electron)) { throw "Electron runtime missing. Run 'npm install' and 'node node_modules/electron/install.js' inside frontend/ first." }
if (-not (Test-Path (Join-Path $frontend 'dist\index.html'))) { Push-Location $frontend; try { npm run build } finally { Pop-Location } }
# Some automation environments inject this; a real desktop window must not run Electron as plain Node.
Remove-Item Env:ELECTRON_RUN_AS_NODE -ErrorAction SilentlyContinue
# Default user data is %LOCALAPPDATA%\AeroMusic\data (shared with the Round-3 backend). Pass --data-dir to isolate.
& $electron $frontend @AeroArgs
