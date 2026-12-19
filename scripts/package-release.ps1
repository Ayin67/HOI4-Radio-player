# Aero Music — one-click backend release packaging (round 3).
# Usage: pwsh -NoProfile -File scripts/package-release.ps1 [-SkipBuild]
# Produces: dist/aero-music-backend-<version>-windows-x64/ and .zip + .sha256
[CmdletBinding()]
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root
$cargoToml = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw -Encoding UTF8
if ($cargoToml -notmatch '(?ms)\[workspace\.package\].*?version\s*=\s*"([^"]+)"') { throw 'Cannot read workspace version' }
$version = $Matches[1]
$pkgName = "aero-music-backend-$version-windows-x64"
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist $pkgName
$zipPath = Join-Path $dist "$pkgName.zip"
$shaPath = "$zipPath.sha256"
if (-not $SkipBuild) {
    Write-Host "Building release backend $version (locked dependencies, LTO thin, stripped, path-remapped)..."
    # Reproducible/clean binaries: never embed this developer machine's absolute
    # Rust toolchain, cargo registry or project paths in panic/debug location strings.
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $rustBase = Split-Path -Parent $cargoHome.TrimEnd('\', '/')
    if (-not $rustBase) { $rustBase = $cargoHome }
    $projectRoot = $root.TrimEnd('\', '/')
    $remaps = @("--remap-path-prefix=$rustBase=rust-toolchain", "--remap-path-prefix=$projectRoot=.")
    if ($env:RUSTFLAGS) { $remaps = @($env:RUSTFLAGS) + $remaps }
    $env:RUSTFLAGS = ($remaps -join ' ')
    Write-Host "RUSTFLAGS=$($env:RUSTFLAGS)"
    & pwsh -NoProfile -File (Join-Path $root 'scripts\cargo.ps1') 'build --release --locked -p aero-daemon -p aero-cli -p aero-mobile-core'
    if ($LASTEXITCODE -ne 0) { throw "release build failed ($LASTEXITCODE)" }
    Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
}
$requiredBin = @('aero-daemon.exe', 'aero.exe', 'aero_mobile_core.dll')
$requiredDocs = @{
    'docs\API_CONTRACT.md' = 'docs\contracts\api-contract-v3.md'
    'docs\API_CONTRACT_V2_DELTA.md' = 'docs\contracts\api-contract-v2-delta.md'
    'docs\SOURCE_MATRIX.md' = 'docs\sources-capability-matrix.md'
    'docs\THIRD_PARTY_LICENSES.md' = 'docs\licenses.md'
}
foreach ($f in $requiredBin) { if (-not (Test-Path -LiteralPath (Join-Path $root "target\release\$f"))) { throw "missing release artifact target\release\$f" } }
foreach ($k in $requiredDocs.Keys) { if (-not (Test-Path -LiteralPath (Join-Path $root $requiredDocs[$k]))) { throw "missing documentation $($requiredDocs[$k])" } }
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
if (Test-Path -LiteralPath $shaPath) { Remove-Item -LiteralPath $shaPath -Force }
foreach ($d in @('bin', 'lib', 'include', 'docs', 'scripts')) { New-Item -ItemType Directory -Force -Path (Join-Path $stage $d) | Out-Null }
Copy-Item -LiteralPath (Join-Path $root 'target\release\aero-daemon.exe') -Destination (Join-Path $stage 'bin\aero-daemon.exe') -Force
Copy-Item -LiteralPath (Join-Path $root 'target\release\aero.exe') -Destination (Join-Path $stage 'bin\aero.exe') -Force
Copy-Item -LiteralPath (Join-Path $root 'target\release\aero_mobile_core.dll') -Destination (Join-Path $stage 'lib\aero_mobile_core.dll') -Force
Copy-Item -LiteralPath (Join-Path $root 'crates\aero-mobile-core\include\aero_mobile.h') -Destination (Join-Path $stage 'include\aero_mobile.h') -Force
foreach ($k in $requiredDocs.Keys) { Copy-Item -LiteralPath (Join-Path $root $requiredDocs[$k]) -Destination (Join-Path $stage $k) -Force }
Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $stage 'LICENSE') -Force
Copy-Item -LiteralPath (Join-Path $root 'packaging\README-BACKEND.md') -Destination (Join-Path $stage 'README-BACKEND.md') -Force
Copy-Item -LiteralPath (Join-Path $root 'scripts\install-backend.ps1') -Destination (Join-Path $stage 'scripts\install-backend.ps1') -Force
Copy-Item -LiteralPath (Join-Path $root 'scripts\uninstall-backend.ps1') -Destination (Join-Path $stage 'scripts\uninstall-backend.ps1') -Force
function Get-Sha256([string]$p) { (Get-FileHash -Algorithm SHA256 -LiteralPath $p).Hash.ToLowerInvariant() }
function Get-Git([string[]]$a) { try { $o = & git -C $root @a 2>$null; return (($o -join "`n").Trim()) } catch { return '' } }
$artifacts = @()
foreach ($rel in @('bin/aero-daemon.exe', 'bin/aero.exe', 'lib/aero_mobile_core.dll', 'include/aero_mobile.h', 'docs/API_CONTRACT.md', 'docs/API_CONTRACT_V2_DELTA.md', 'docs/SOURCE_MATRIX.md', 'docs/THIRD_PARTY_LICENSES.md', 'LICENSE', 'README-BACKEND.md', 'scripts/install-backend.ps1', 'scripts/uninstall-backend.ps1')) {
    $p = Join-Path $stage ($rel -replace '/', '\')
    $item = Get-Item -LiteralPath $p
    $artifacts += [ordered]@{ path = $rel; bytes = $item.Length; sha256 = (Get-Sha256 $p) }
}
$rustc = ((& rustc --version) -join '').Trim()
$cargo = ((& cargo --version) -join '').Trim()
$gitCommit = Get-Git @('rev-parse','HEAD')
$gitDirty = ((Get-Git @('status','--porcelain','--untracked-files=no')) -ne '')
$manifest = [ordered]@{
    schema = 'aero-backend-release-manifest/v1'
    name = 'Aero Music Backend'
    package = $pkgName
    version = $version
    apiVersion = '3.0'
    protocolVersion = '1'
    schemaVersion = 4
    target = 'x86_64-pc-windows-msvc'
    kind = 'portable-backend-release'
    builtAtUtc = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
    profile = 'release: opt-level=3, lto=thin, codegen-units=1, strip=symbols, panic=unwind'
    buildCommand = 'pwsh -NoProfile -File scripts/cargo.ps1 "build --release --locked -p aero-daemon -p aero-cli -p aero-mobile-core"'
    reproducibility = [ordered]@{ lockedDependencies = $true; cargoLockSha256 = (Get-Sha256 (Join-Path $root 'Cargo.lock')); rustc = $rustc; cargo = $cargo; gitCommit = $gitCommit; gitWorkingTreeDirtyAtBuild = $gitDirty; note = 'Same source + Cargo.lock + toolchain + script reproduces the pipeline; PE/zip container timestamps may differ byte-for-byte.' }
    resources = [ordered]@{ nameInjected = $true; iconInjected = 'assets/aero.ico (original project artwork)'; versionResourceInjected = '0.3.0.0' }
    codeSigned = $false
    mobileCore = [ordered]@{ library = 'lib/aero_mobile_core.dll'; header = 'include/aero_mobile.h'; hostTarget = 'x86_64-pc-windows-msvc'; verifiedOn = 'Windows host real audio output + real in-process FFI tests'; androidIosBuilt = $false; note = 'Same Rust sources; Android/iOS targets require NDK/Xcode toolchains not present in this round environment.' }
    externalToolsRequiredByEndUser = @()
    artifacts = $artifacts
}
$manifest | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $stage 'VERSION.json') -Encoding UTF8
$sumLines = @()
foreach ($a in $artifacts) { $sumLines += ("{0}  {1}" -f $a.sha256, $a.path) }
$sumLines += ("{0}  {1}" -f (Get-Sha256 (Join-Path $stage 'VERSION.json')), 'VERSION.json')
$sumLines | Set-Content -LiteralPath (Join-Path $stage 'SHA256SUMS.txt') -Encoding ASCII
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($stage, $zipPath, [System.IO.Compression.CompressionLevel]::Optimal, $false)
$zipHash = Get-Sha256 $zipPath
"$zipHash  $pkgName.zip" | Set-Content -LiteralPath $shaPath -Encoding ASCII
Write-Host "Package folder : $stage"
Write-Host "Package zip    : $zipPath ($((Get-Item $zipPath).Length) bytes)"
Write-Host "Zip SHA-256    : $zipHash"
Get-ChildItem -LiteralPath $stage -Recurse -File | Sort-Object FullName | ForEach-Object { "{0,12}  {1}" -f $_.Length, $_.FullName.Substring($stage.Length + 1) }
