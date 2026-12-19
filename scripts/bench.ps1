# Aero Music Round 1 benchmark wrapper.
#
# Thin PowerShell entry point around scripts/bench.py (Python 3.12 stdlib only; no
# third-party modules). All arguments are forwarded unchanged:
#
#   pwsh -NoProfile -File scripts/bench.ps1
#   pwsh -NoProfile -File scripts/bench.ps1 --json docs/evidence/benchmark-raw.json
#   pwsh -NoProfile -File scripts/bench.ps1 --cold-runs 10 --warm-runs 10 --idle-seconds 15 --play-seconds 15 --scan-files 200
#
# What it does (see scripts/bench.py for details):
#   1. times `aero-daemon --transport stdio --data-dir <.tmp/...>` cold start -> `app.ping`
#      over >= 8 runs (fresh data dir each run) and warm restarts, reporting p50/p95/max;
#   2. measures daemon CPU time / avg CPU% / working set over 15 s idle;
#   3. starts real playback of a generated 30 s WAV and measures 15 s of playback CPU/WS;
#   4. reports binary sizes (+sha256) of aero-daemon.exe / aero.exe / aero-audio-probe.exe;
#   5. times a library scan of N generated copies in .tmp.
# All temporary data lives under <project>/.tmp/bench-*/ and is removed afterwards.
#
# Override the Python interpreter with $env:AERO_PYTHON if needed.
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$Rest
)
$ErrorActionPreference = 'Stop'
$py = $env:AERO_PYTHON
if (-not $py) {
    if (Test-Path 'D:\Python\python.exe') { $py = 'D:\Python\python.exe' } else { $py = 'python' }
}
$script = Join-Path $PSScriptRoot 'bench.py'
& $py -X utf8 $script @Rest
exit $LASTEXITCODE
