# Aero Music backend uninstaller. Removes ONLY the installed program directory and
# explicitly listed Aero-owned files inside the app data directory. It never reads
# or follows music paths and never deletes user music, exports or personal files.
[CmdletBinding()]
param(
    [string]$InstallDir = "",
    [string]$DataDir = "",
    [switch]$KeepUserData,
    [switch]$NoPrompt
)
$ErrorActionPreference = 'Stop'
$local = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { [Environment]::GetFolderPath('LocalApplicationData') }
$appRoot = [System.IO.Path]::GetFullPath((Join-Path $local 'AeroMusic'))
if (-not $InstallDir) { $InstallDir = Join-Path $appRoot 'app' }
if (-not $DataDir) { $DataDir = Join-Path $appRoot 'data' }
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
$DataDir = [System.IO.Path]::GetFullPath($DataDir)
function Test-SafeDirToDelete([string]$p) {
    if (-not $p -or $p.Length -le 3) { return $false }
    $full = [System.IO.Path]::GetFullPath($p).TrimEnd('\')
    $root = [System.IO.Path]::GetPathRoot($full).TrimEnd('\')
    if ($full -ieq $root) { return $false }
    $forbidden = @($env:LOCALAPPDATA, $env:APPDATA, $env:USERPROFILE, $env:SystemDrive, (Join-Path $env:USERPROFILE 'Documents'), (Join-Path $env:USERPROFILE 'Music'), (Join-Path $env:USERPROFILE 'Desktop'))
    foreach ($f in $forbidden) { if ($f -and ($full -ieq ([System.IO.Path]::GetFullPath($f).TrimEnd('\')))) { return $false } }
    return $true
}
function Test-AeroInstallDir([string]$p) {
    # Positive ownership proof: an arbitrary folder passed as -InstallDir must
    # never be deleted recursively merely because it is not a drive root.
    if (-not (Test-Path -LiteralPath $p -PathType Container)) { return $false }
    return ((Test-Path -LiteralPath (Join-Path $p 'bin\aero.exe') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $p 'bin\aero-daemon.exe') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $p 'VERSION.json') -PathType Leaf))
}
function Test-AeroDataDir([string]$p) {
    # Positive ownership proof before touching cache/backups/secrets. The
    # default Aero data location is always trusted; a custom -DataDir must
    # contain a recognisable Aero data file. A random user folder that merely
    # has its own cache/backups subdirectories is refused.
    $defaultData = [System.IO.Path]::GetFullPath((Join-Path $appRoot 'data')).TrimEnd('\')
    if ($p.TrimEnd('\') -ieq $defaultData) { return $true }
    if (-not (Test-Path -LiteralPath $p -PathType Container)) { return $false }
    function Test-Prefix([string]$file, [byte[]]$expected) {
        try {
            $fs = [System.IO.File]::Open($file, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
            try {
                $buf = New-Object byte[] $expected.Length
                $n = $fs.Read($buf, 0, $buf.Length)
                if ($n -lt $expected.Length) { return $false }
                for ($i = 0; $i -lt $expected.Length; $i++) { if ($buf[$i] -ne $expected[$i]) { return $false } }
                return $true
            } finally { $fs.Dispose() }
        } catch { return $false }
    }
    # Recognise real Aero artefacts, not just any file with the same name.
    $db = Join-Path $p 'aero.sqlite'
    if ((Test-Path -LiteralPath $db -PathType Leaf) -and (Test-Prefix $db ([Text.Encoding]::ASCII.GetBytes("SQLite format 3`0")))) { return $true }
    $snap = Join-Path $p 'search.snapshot'
    if ((Test-Path -LiteralPath $snap -PathType Leaf) -and (Test-Prefix $snap ([byte[]](0x41,0x45,0x52,0x4F,0x53,0x4E,0x41,0x50,0x01)))) { return $true }
    $rt = Join-Path $p 'runtime.json'
    if (Test-Path -LiteralPath $rt -PathType Leaf) {
        try {
            $obj = Get-Content -LiteralPath $rt -Raw -Encoding UTF8 | ConvertFrom-Json
            if ($obj.pid -and $obj.port -and $obj.token -and $obj.dataDir) { return $true }
        } catch {}
    }
    return $false
}
if (-not (Test-SafeDirToDelete $InstallDir)) { throw "Refusing unsafe install directory: $InstallDir" }
if ($DataDir.Length -le 3) { throw "Refusing unsafe data directory: $DataDir" }
if ((Test-Path -LiteralPath $InstallDir -PathType Container) -and -not (Test-AeroInstallDir $InstallDir)) {
    throw "Refusing to remove unrecognised program directory (missing bin\aero.exe / bin\aero-daemon.exe / VERSION.json): $InstallDir"
}
if (-not $KeepUserData -and (Test-Path -LiteralPath $DataDir -PathType Container) -and -not (Test-AeroDataDir $DataDir)) {
    throw "Refusing to clean an unrecognised data directory (no Aero data files found); nothing was deleted: $DataDir"
}
Write-Host "Aero Music backend uninstall"
Write-Host "  Program directory : $InstallDir"
Write-Host "  App data directory: $DataDir $(if ($KeepUserData) { '(will be kept)' } else { '(only Aero-owned files will be removed)' })"
if (-not $NoPrompt) {
    $answer = Read-Host 'Proceed? [y/N]'
    if ($answer -notmatch '^(y|yes)$') { Write-Host 'Cancelled.'; exit 0 }
}
# 1) Best-effort: remove app-owned OS credential-vault entries via the installed backend, then stop the daemon gracefully.
$aero = Join-Path $InstallDir 'bin\aero.exe'
if ((Test-Path -LiteralPath $aero) -and (Test-Path -LiteralPath (Join-Path $DataDir 'aero.sqlite'))) {
    try { & $aero --data-dir $DataDir raw source.logoutAll '{}' *> $null } catch {}
    try { & $aero --data-dir $DataDir daemon stop *> $null } catch {}
    Start-Sleep -Milliseconds 300
}
# 2) Remove the installed program directory (only its own files; PATH entry optional).
if (Test-Path -LiteralPath $InstallDir) {
    $marker = Join-Path $InstallDir '.path-added'
    if (Test-Path -LiteralPath $marker) {
        try {
            $bin = Join-Path $InstallDir 'bin'
            $cur = [Environment]::GetEnvironmentVariable('Path', 'User')
            if ($cur) {
                $kept = @($cur -split ';' | Where-Object { $_ -ne '' -and ($_ -ine $bin) })
                [Environment]::SetEnvironmentVariable('Path', ($kept -join ';'), 'User')
            }
        } catch {}
    }
    Remove-Item -LiteralPath $InstallDir -Recurse -Force
    Write-Host "Removed program directory."
} else { Write-Host "Program directory not present (already removed?)." }
# 3) Remove only explicitly named Aero-owned data inside DataDir; leave every other file untouched.
$removed = 0; $leftUnknown = 0
if (-not $KeepUserData -and (Test-Path -LiteralPath $DataDir)) {
    $files = @('aero.sqlite', 'aero.sqlite-wal', 'aero.sqlite-shm', 'aero.sqlite-journal', 'search.snapshot', 'runtime.json', 'daemon-stderr.log', 'daemon.log', 'gpu-disabled-fallback.flag', '.path-added')
    foreach ($f in $files) {
        $p = Join-Path $DataDir $f
        if (Test-Path -LiteralPath $p -PathType Leaf) { Remove-Item -LiteralPath $p -Force; $removed++ }
    }
    foreach ($d in @('cache', 'backups', 'secrets')) {
        $p = Join-Path $DataDir $d
        if (Test-Path -LiteralPath $p -PathType Container) {
            # Guard: cache/backups/secrets must be direct children of DataDir, never symlinks/junctions elsewhere.
            $item = Get-Item -LiteralPath $p -Force
            if ($item.LinkType -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { Write-Warning "Skipping reparse point $p"; continue }
            Remove-Item -LiteralPath $p -Recurse -Force; $removed++
        }
    }
    # Atomic runtime writes leave runtime.json.<pid>.tmp only after an unclean
    # shutdown; they are Aero-owned temp files inside an authenticated data dir.
    foreach ($tmp in @(Get-ChildItem -LiteralPath $DataDir -Filter 'runtime.json.*.tmp' -File -Force -ErrorAction SilentlyContinue)) {
        Remove-Item -LiteralPath $tmp.FullName -Force; $removed++
    }
    $remaining = @(Get-ChildItem -LiteralPath $DataDir -Force -ErrorAction SilentlyContinue)
    $leftUnknown = $remaining.Count
    if ($remaining.Count -eq 0) {
        Remove-Item -LiteralPath $DataDir -Force
        $parent = Split-Path -Parent $DataDir
        if ($parent -ieq $appRoot) {
            $rest = @(Get-ChildItem -LiteralPath $parent -Force -ErrorAction SilentlyContinue)
            if ($rest.Count -eq 0) { Remove-Item -LiteralPath $parent -Force -ErrorAction SilentlyContinue }
        }
        Write-Host "Removed Aero-owned application data ($removed entries)."
    } else {
        Write-Host "Removed Aero-owned application data ($removed entries). $leftUnknown unrelated item(s) remain in the data directory and were left untouched."
    }
}
Write-Host 'Uninstall complete. User music files and personal exports were never touched.'
exit 0
