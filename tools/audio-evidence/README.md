# audio-evidence — WASAPI loopback recorder + WAV tone analyzer

Independent evidence tooling for Aero Music Round 1. It never touches or imports the
audio engine under test; it only listens to the **system mix** that Windows renders to
the default output endpoint and measures what actually came out.

```
tools/audio-evidence/
├── Cargo.toml            standalone project with its own [workspace] (NOT a workspace member)
├── Cargo.lock            pinned (windows 0.54, already used by the main workspace via cpal)
├── src/main.rs           `record` (WASAPI loopback) + `analyze` (RMS / peak / FFT peak)
├── analyze_wav.py        independent stdlib-only cross-check analyzer (own FFT + Goertzel + zero crossings)
├── .gitignore            ignores /target/ and /out/
└── out/                  raw captures & JSON (gitignored; evidence summaries live in docs/evidence/)
```

## Build

```powershell
pwsh -NoProfile -File scripts/cargo.ps1 "build --release --manifest-path tools/audio-evidence/Cargo.toml"
# binary: tools/audio-evidence/target/release/audio-evidence.exe
```

The crate depends only on `windows = "0.54"` (Win32 COM/WASAPI bindings) and builds offline
from the local registry cache used by the main workspace. Because it is standalone, it is
never compiled by the root `cargo build`/`cargo test`.

## Record the default output device (WASAPI loopback)

```powershell
tools\audio-evidence\target\release\audio-evidence.exe record --seconds 4 --out tools\audio-evidence\out\cap.wav --json tools\audio-evidence\out\cap.record.json
# optional: --ready-file <path> is written as soon as the loopback client has started
# (used by run_loopback_evidence.py to launch playback at a known offset after capture starts)
```

* Opens the **default render endpoint** (`eRender`/`eConsole`) via
  `IMMDeviceEnumerator::GetDefaultAudioEndpoint`, activates `IAudioClient` and initializes it
  with `AUDCLNT_SHAREMODE_SHARED | AUDCLNT_STREAMFLAGS_LOOPBACK` in the endpoint's own mix
  format. Shared mode only; exclusive mode is never requested. `AUTOCONVERTPCM` is not used.
* Captures for N wall-clock seconds, converts each sample to signed 16-bit PCM (the mix
  format on this machine is 48 kHz / 2 ch / 32-bit float, WAVEFORMATEXTENSIBLE), pads/truncates
  to exactly `round(N × sampleRate)` frames and writes a canonical PCM16 RIFF/WAVE file.
* The JSON summary records the mix format, packet/frame counters, silent-flag packets,
  discontinuities, device position, requested/elapsed wall time and the output WAV facts.
* WASAPI loopback delivers frames only while the endpoint is mixing; idle gaps may be
  omitted, so the WAV timeline is the captured stream, not wall-clock aligned. The analyzer
  therefore reports leading/trailing silence of the captured stream and evaluates the
  active region separately.

## Analyze a WAV

```powershell
tools\audio-evidence\target\release\audio-evidence.exe analyze tools\audio-evidence\out\cap.wav --json tools\audio-evidence\out\cap.analysis.json
python tools\audio-evidence\analyze_wav.py tools\audio-evidence\out\cap.wav --expect-hz 440 --json tools\audio-evidence\out\cap.py.json
```

`audio-evidence analyze` reports, for a PCM16 WAV (dBFS re full scale 32768):

* whole-file peak sample / peak dBFS / RMS dBFS, per channel and combined, DC offset;
* the **active region**: frames where any channel reaches the threshold (default −60 dBFS),
  its span in ms, active RMS/peak, leading/trailing silence;
* **dominant frequency**: Hann-windowed radix-2 FFT of the active mono mix (zero-padded to a
  power of two, up to 2^20 samples), largest bin in 20 Hz–20 kHz with parabolic interpolation
  on log magnitude, plus the strongest distinct local peaks (≥ 15 Hz apart) and the
  peak-to-median-floor ratio in dB;
* exit codes: 0 success, 1 runtime error, 2 usage error.

`analyze_wav.py` is an independent pure-stdlib implementation used as a cross-check: its own
complex FFT, a Hann-windowed Goertzel magnitude at the expected frequency versus off-target
probes, and a time-domain positive-going zero-crossing frequency estimate. Both analyzers
agree on the fixtures and on the loopback captures (see `docs/evidence/audio-loopback.md`).

No measurement is ever synthesized: an idle endpoint yields silence (all-zero WAV / no active
region / no dominant frequency), and that is what the tools report.

## End-to-end run against the real engine

```powershell
D:\Python\python.exe tools\audio-evidence\run_loopback_evidence.py --probe target\debug\aero-audio-probe.exe
```

For each case it starts a 5 s loopback recording, waits for the recorder's ready file, runs
`aero-audio-probe play <fixture> --ms <cap>`, analyzes the captured WAV with both analyzers,
writes a 0.5 s excerpt of the active region to `docs/evidence/captures/` and saves the full
raw summary to `docs/evidence/loopback-raw.json`. Raw 5 s WAVs and intermediate files stay in
`tools/audio-evidence/out/loopback/` (gitignored).

## Evidence

* `docs/evidence/fixtures.md` — synthetic fixture inventory, hashes, expected metadata and
  decoded-PCM verification.
* `docs/evidence/audio-loopback.md` + `docs/evidence/loopback-raw.json` +
  `docs/evidence/captures/` — end-to-end loopback captures of `aero-audio-probe` playing
  real fixtures, with measured RMS and dominant frequency.
* `docs/evidence/benchmark.md` + `docs/evidence/benchmark-raw.json` — release-binary
  cold-start / idle / playback / scan benchmark (produced by `scripts/bench.ps1` / `bench.py`).
