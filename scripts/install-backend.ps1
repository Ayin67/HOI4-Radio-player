# Aero Music backend installer/upgrader (portable package helper).
# Installs only into the app's own directory; never touches %LOCALAPPDATA%\AeroMusic\data or the user's music.
[CmdletBinding()]
param(
    [string]$InstallDir = "",
    [switch]$AddToPath
)
$ErrorActionPreference = 'Stop'
$PackageRoot = Split-Path -Parent $PSScriptRoot
$local = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { [Environment]::GetFolderPath('LocalApplicationData') }
if (-not $InstallDir) { $InstallDir = Join-Path $local 'AeroMusic\app' }
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
function Test-ExistingAeroInstall([string]$p) {
    return ((Test-Path -LiteralPath (Join-Path $p 'bin\aero.exe') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $p 'bin\aero-daemon.exe') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $p 'VERSION.json') -PathType Leaf))
}
# Refuse to overwrite an existing folder that is neither empty nor recognisably
# an earlier Aero backend install. The default %LOCALAPPDATA%\AeroMusic\app is
# a dedicated app directory; explicit -InstallDir overrides get a positive guard
# so a typo like -InstallDir D:\my-project cannot destroy bin/lib/docs/scripts.
if (Test-Path -LiteralPath $InstallDir -PathType Container) {
    $existing = @(Get-ChildItem -LiteralPath $InstallDir -Force -ErrorAction SilentlyContinue)
    if ($existing.Count -gt 0 -and -not (Test-ExistingAeroInstall $InstallDir)) {
        throw "Refusing to install over an unrecognised non-empty directory: $InstallDir"
    }
} elseif ((Test-Path -LiteralPath $InstallDir) -and -not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
    throw "Refusing to install: target exists and is not a directory: $InstallDir"
}
$manifestPath = Join-Path $PackageRoot 'VERSION.json'
if (-not (Test-Path $manifestPath)) { throw "VERSION.json not found. Run this script from an extracted Aero Music backend package." }
$manifest = Get-Content $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
Write-Host "Aero Music backend $($manifest.version) — verifying package checksums..."
$sums = Get-Content (Join-Path $PackageRoot 'SHA256SUMS.txt') -Encoding UTF8
$checked = 0
foreach ($line in $sums) {
    if ($line -notmatch '^([0-9a-fA-F]{64})\s+\*?(.+)$') { continue }
    $expected = $Matches[1].ToLowerInvariant(); $rel = $Matches[2].Trim()
    $file = Join-Path $PackageRoot ($rel -replace '/', '\')
    if (-not (Test-Path -LiteralPath $file)) { throw "Package file missing: $rel" }
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash.ToLowerInvariant()
    if ($actual -ne $expected) { throw "Checksum mismatch for ${rel}: expected $expected got $actual" }
    $checked++
}
if ($checked -lt 3) { throw 'Package checksum list is incomplete.' }
Write-Host "Checksums OK ($checked files). Installing to $InstallDir"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$pathMarker = Join-Path $InstallDir '.path-added'
$previousPathAdded = Test-Path $pathMarker
foreach ($dir in @('bin', 'lib', 'include', 'docs', 'scripts')) {
    $src = Join-Path $PackageRoot $dir
    if (Test-Path -LiteralPath $src) {
        $dst = Join-Path $InstallDir $dir
        if (Test-Path -LiteralPath $dst) { Remove-Item -LiteralPath $dst -Recurse -Force }
        Copy-Item -LiteralPath $src -Destination $dst -Recurse -Force
    }
}
foreach ($f in @('VERSION.json', 'SHA256SUMS.txt', 'LICENSE', 'README-BACKEND.md')) {
    $src = Join-Path $PackageRoot $f
    if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src -Destination (Join-Path $InstallDir $f) -Force }
}
if ($previousPathAdded) { Set-Content -LiteralPath $pathMarker -Value 'added' -Encoding ASCII }
Write-Host "Installed. User data (library index, playlists, favourites, history) is kept under $local\\AeroMusic\\data and is not modified by install or upgrade."
if ($AddToPath) {
    $bin = Join-Path $InstallDir 'bin'
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = @(); if ($userPath) { $parts = $userPath -split ';' | Where-Object { $_ -ne '' } }
    if ($parts -notcontains $bin) {
        $newPath = (@($parts) + $bin) -join ';'
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
        Set-Content -LiteralPath $pathMarker -Value 'added' -Encoding ASCII
        Write-Host "Added $bin to the current user's PATH (new terminals only)."
    }
}
Write-Host "Run: `"$InstallDir\bin\aero.exe`" --help"
exit 0
