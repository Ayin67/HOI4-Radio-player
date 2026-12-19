#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Independent pure-stdlib WAV analyzer (cross-check for the Rust `audio-evidence analyze`).

Reads a PCM16 RIFF/WAVE file (the format written by `audio-evidence record` and by
tools/gen_fixtures.py) and reports, with no third-party dependencies:

* sample peak (abs sample + dBFS re full scale 32768) and RMS (whole file and
  active region), per channel and combined;
* the active region (frames whose any-channel |sample| >= threshold, default -60
  dBFS) so leading/trailing silence does not dilute the tone measurement;
* dominant frequency from a Hann-windowed radix-2 FFT of the active mono mix,
  with parabolic interpolation on log magnitude;
* an independent time-domain positive-going zero-crossing estimate of frequency;
* optional Hann-windowed Goertzel magnitudes at a target frequency (e.g. 440 Hz)
  and at deliberately off-target frequencies, reported relative to the target.

Usage:
    python tools/audio-evidence/analyze_wav.py FILE.wav [--json OUT.json]
        [--expect-hz 440] [--top 6] [--threshold-dbfs -60]

This is a measurement tool, not a fixture generator; it never modifies its input.
"""
from __future__ import annotations

import argparse
import array
import cmath
import json
import math
import sys
import wave
from pathlib import Path

FULL_SCALE = 32768.0


def db(amp: float) -> float | None:
    return 20.0 * math.log10(amp / FULL_SCALE) if amp > 0 else None


def fft(a: list[complex]) -> list[complex]:
    """Iterative radix-2 Cooley-Tukey FFT (in-place on a copy). len(a) must be a power of two."""
    n = len(a)
    if n & (n - 1):
        raise ValueError("FFT length must be a power of two")
    a = list(a)
    j = 0
    for i in range(1, n):
        bit = n >> 1
        while j & bit:
            j ^= bit
            bit >>= 1
        j ^= bit
        if i < j:
            a[i], a[j] = a[j], a[i]
    length = 2
    while length <= n:
        ang = -2.0 * math.pi / length
        wlen = complex(math.cos(ang), math.sin(ang))
        half = length >> 1
        for start in range(0, n, length):
            w = 1 + 0j
            for k in range(half):
                u = a[start + k]
                v = a[start + k + half] * w
                a[start + k] = u + v
                a[start + k + half] = u - v
                w *= wlen
        length <<= 1
    return a


def goertzel_magnitude(x: list[float], freq: float, sample_rate: int) -> float:
    """Hann-windowed Goertzel magnitude at an arbitrary frequency (non-integer bins allowed)."""
    n = len(x)
    if n == 0:
        return 0.0
    coeff = 2.0 * math.cos(2.0 * math.pi * freq / sample_rate)
    s1 = s2 = 0.0
    for i, v in enumerate(x):
        w = 0.5 - 0.5 * math.cos(2.0 * math.pi * i / n)  # periodic Hann
        s = v * w + coeff * s1 - s2
        s2 = s1
        s1 = s
    power = s1 * s1 + s2 * s2 - coeff * s1 * s2
    return math.sqrt(max(power, 0.0))


def analyze(path: Path, threshold_dbfs: float = -60.0, min_freq: float = 20.0,
            max_freq: float = 20000.0, top: int = 6, peak_sep_hz: float = 15.0,
            expect_hz: float | None = None) -> dict:
    with wave.open(str(path), "rb") as w:
        channels = w.getnchannels()
        width = w.getsampwidth()
        sample_rate = w.getframerate()
        nframes = w.getnframes()
        raw = w.readframes(nframes)
    if width != 2:
        raise SystemExit("analyze_wav.py only supports 16-bit PCM WAV (got %d-bit)" % (width * 8))
    samples = array.array("h")
    samples.frombytes(raw)
    if sys.byteorder != "little":
        samples.byteswap()
    # channel-major views, kept in raw signed-16-bit LSB units (full scale = 32768 LSB)
    chans = [[float(samples[f * channels + c]) for f in range(nframes)] for c in range(channels)]

    # ---- whole file stats --------------------------------------------------
    peak_abs = 0
    sum_sq = 0.0
    per_channel = []
    for c in range(channels):
        x = chans[c]
        cp = max((abs(v) for v in x), default=0.0)
        peak_abs = max(peak_abs, cp)
        cs = sum(v * v for v in x) / max(1, nframes)
        sum_sq += cs
        per_channel.append({
            "channel": c,
            "peakSampleAbs": int(round(cp)),
            "peakDbfs": db(cp),
            "rmsDbfs": db(math.sqrt(cs)),
            "dcOffsetSamples": sum(x) / max(1, nframes),
        })
    rms_linear = math.sqrt(sum_sq / channels)

    # ---- active region -----------------------------------------------------
    threshold_amp = 10.0 ** (threshold_dbfs / 20.0)
    first = last = None
    above = 0
    for f in range(nframes):
        v = max(abs(chans[c][f]) for c in range(channels))
        if v >= threshold_amp:
            above += 1
            if first is None:
                first = f
            last = f
    active = None
    mono = [(sum(chans[c][f] for c in range(channels)) / channels) for f in range(nframes)]
    if first is not None:
        seg = mono[first:last + 1]
        span = len(seg)
        a_rms = math.sqrt(sum(v * v for v in seg) / span)
        a_peak = max(abs(v) for v in seg)
        active = {
            "startFrame": first,
            "endFrame": last,
            "spanFrames": span,
            "framesAtOrAboveThreshold": above,
            "spanMs": span * 1000.0 / sample_rate,
            "leadingSilenceMs": first * 1000.0 / sample_rate,
            "trailingSilenceMs": (nframes - 1 - last) * 1000.0 / sample_rate,
            "rmsDbfs": db(a_rms),
            "rmsLinear": a_rms,
            "peakDbfs": db(a_peak),
            "peakSampleAbs": int(round(a_peak)),
        }
        seg_frames = (first, span, seg)
    else:
        seg_frames = (0, nframes, mono)

    # ---- FFT on the active mono mix ---------------------------------------
    start, span, seg = seg_frames
    # Cap to 2^18 samples for pure-Python speed (tones are stationary; 5.46 s at 48 kHz).
    max_len = 1 << 18
    if span > max_len:
        start += (span - max_len) // 2
        seg = mono[start:start + max_len]
        span = max_len
    nfft = 1 << max(4, (span - 1).bit_length())
    windowed = [seg[i] * (0.5 - 0.5 * math.cos(2.0 * math.pi * i / span)) for i in range(span)]
    buf = [complex(v, 0.0) for v in windowed] + [0j] * (nfft - span)
    spec = fft(buf)
    half = nfft // 2
    mags = [abs(spec[k]) for k in range(half + 1)]
    bin_hz = sample_rate / nfft
    kmin = max(1, math.ceil(min_freq / bin_hz))
    kmax = min(half - 1, math.floor(min(max_freq, sample_rate / 2.0 - bin_hz) / bin_hz))
    dominant = None
    peaks = []
    peak_to_floor = None
    if kmin < kmax and max(mags[kmin:kmax + 1]) > 1e-9:
        best_k = max(range(kmin, kmax + 1), key=lambda k: mags[k])
        best_m = mags[best_k]
        delta = 0.0
        if 0 < best_k < half:
            a, b, c = mags[best_k - 1], mags[best_k], mags[best_k + 1]
            if a > 0 and b > 0 and c > 0:
                la, lb, lc = math.log(a), math.log(b), math.log(c)
                den = la - 2 * lb + lc
                if abs(den) > 1e-15:
                    d = 0.5 * (la - lc) / den
                    if math.isfinite(d) and abs(d) <= 0.5:
                        delta = d
        dominant = {"frequencyHz": (best_k + delta) * bin_hz, "bin": best_k, "magnitude": best_m}
        band = sorted(mags[kmin:kmax + 1])
        median = band[len(band) // 2]
        if median > 0:
            peak_to_floor = 20.0 * math.log10(best_m / median)
        cands = []
        for k in range(max(1, kmin), min(half - 1, kmax) + 1):
            m = mags[k]
            if m > 1e-12 and m > mags[k - 1] and m >= mags[k + 1]:
                cands.append((k, m))
        cands.sort(key=lambda t: -t[1])
        for k, m in cands:
            f = k * bin_hz
            if any(abs(p["frequencyHz"] - f) < peak_sep_hz for p in peaks):
                continue
            peaks.append({"frequencyHz": f, "relativeDb": 20.0 * math.log10(m / best_m), "magnitude": m})
            if len(peaks) >= top:
                break

    # ---- independent time-domain zero-crossing frequency -------------------
    zc_freq = None
    if active is not None and span > 2:
        ap = max(abs(v) for v in seg)
        hyst = 0.05 * ap
        crossings = []  # interpolated fractional sample positions of positive-going crossings
        state = 0  # -1 below -hyst, +1 above +hyst, 0 in between
        prev = seg[0]
        for i in range(1, len(seg)):
            cur = seg[i]
            if state <= 0 and cur > hyst and prev <= hyst:
                # positive-going crossing between i-1 and i (linear interpolation of the +hyst level)
                denom = cur - prev
                frac = (hyst - prev) / denom if denom != 0 else 0.0
                crossings.append((i - 1) + frac)
                state = 1
            elif state >= 0 and cur < -hyst and prev >= -hyst:
                state = -1
            prev = cur
        if len(crossings) >= 2 and crossings[-1] > crossings[0]:
            zc_freq = (len(crossings) - 1) / ((crossings[-1] - crossings[0]) / sample_rate)

    # ---- targeted Goertzel check (optional) --------------------------------
    goertzel = None
    if expect_hz is not None and active is not None:
        target_mag = goertzel_magnitude(seg, expect_hz, sample_rate)
        probes = []
        for off in (-40.0, -30.0, -20.0, -10.0, 10.0, 20.0, 30.0, 40.0):
            f = expect_hz + off
            m = goertzel_magnitude(seg, f, sample_rate)
            probes.append({
                "frequencyHz": f,
                "magnitude": m,
                "relativeToTargetDb": (20.0 * math.log10(m / target_mag)) if (m > 0 and target_mag > 0) else None,
            })
        goertzel = {
            "window": "hann(periodic)",
            "targetFrequencyHz": expect_hz,
            "targetMagnitude": target_mag,
            # normalized: magnitude of a full-scale (amplitude 1.0 = 32768 LSB) sine after Hann window = span/4 * 32768
            "targetMagnitudeFractionOfFullScaleSine": (target_mag / ((span / 4.0) * FULL_SCALE)) if span else None,
            "offTargetProbes": probes,
        }

    return {
        "tool": "tools/audio-evidence/analyze_wav.py",
        "file": str(path),
        "sampleRateHz": sample_rate,
        "channels": channels,
        "bitsPerSample": 16,
        "frames": nframes,
        "durationMs": nframes * 1000.0 / sample_rate,
        "fullScaleReference": 32768,
        "wholeFile": {
            "peakSampleAbs": int(round(peak_abs)),
            "peakDbfs": db(peak_abs),
            "rmsDbfs": db(rms_linear),
            "rmsLinear": rms_linear,
            "perChannel": per_channel,
        },
        "activeThresholdDbfs": threshold_dbfs,
        "activeRegion": active,
        "spectrum": {
            "window": "hann(periodic)",
            "analysisStartFrame": start,
            "analysisFrames": span,
            "fftSize": nfft,
            "binResolutionHz": bin_hz,
            "dominantFrequencyHz": dominant["frequencyHz"] if dominant else None,
            "dominantBin": dominant["bin"] if dominant else None,
            "peakToMedianFloorDb": peak_to_floor,
            "peaks": peaks,
        },
        "zeroCrossingFrequencyHz": zc_freq,
        "goertzel": goertzel,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Independent stdlib WAV analyzer (cross-check for audio-evidence analyze).")
    ap.add_argument("wav")
    ap.add_argument("--json", default=None)
    ap.add_argument("--expect-hz", type=float, default=None)
    ap.add_argument("--top", type=int, default=6)
    ap.add_argument("--threshold-dbfs", type=float, default=-60.0)
    ap.add_argument("--min-freq", type=float, default=20.0)
    ap.add_argument("--max-freq", type=float, default=20000.0)
    a = ap.parse_args()
    r = analyze(Path(a.wav), threshold_dbfs=a.threshold_dbfs, min_freq=a.min_freq, max_freq=a.max_freq,
                top=a.top, expect_hz=a.expect_hz)
    wf = r["wholeFile"]
    fmt = lambda v: ("%.3f" % v) if v is not None else "-inf"
    print("analyze_wav.py: %s" % r["file"])
    print("  format        : %d Hz, %d ch, 16-bit PCM, %d frames, %.3f ms" % (r["sampleRateHz"], r["channels"], r["frames"], r["durationMs"]))
    print("  whole file    : RMS %s dBFS, peak %s dBFS (abs sample %d)" % (fmt(wf["rmsDbfs"]), fmt(wf["peakDbfs"]), wf["peakSampleAbs"]))
    for c in wf["perChannel"]:
        print("    ch%d         : RMS %s dBFS, peak %s dBFS (abs sample %d)" % (c["channel"], fmt(c["rmsDbfs"]), fmt(c["peakDbfs"]), c["peakSampleAbs"]))
    ar = r["activeRegion"]
    if ar is None:
        print("  active region : NONE (silent at threshold %.1f dBFS)" % r["activeThresholdDbfs"])
    else:
        print("  active region : frames %d..=%d (%d frames, %.1f ms, %d at/above %.1f dBFS); RMS %s dBFS, peak %s dBFS; lead/trail silence %.1f / %.1f ms"
              % (ar["startFrame"], ar["endFrame"], ar["spanFrames"], ar["spanMs"], ar["framesAtOrAboveThreshold"], r["activeThresholdDbfs"],
                 fmt(ar["rmsDbfs"]), fmt(ar["peakDbfs"]), ar["leadingSilenceMs"], ar["trailingSilenceMs"]))
    sp = r["spectrum"]
    if sp["dominantFrequencyHz"] is not None:
        print("  dominant freq : %.3f Hz (FFT size %d, bin %.4f Hz, %s window, peak-to-median floor %.2f dB)"
              % (sp["dominantFrequencyHz"], sp["fftSize"], sp["binResolutionHz"], sp["window"], sp["peakToMedianFloorDb"]))
        print("  zero-crossing : %s Hz" % (("%.3f" % r["zeroCrossingFrequencyHz"]) if r["zeroCrossingFrequencyHz"] else "n/a"))
        print("  strongest peaks: " + ", ".join("%.2f Hz (%+.1f dB)" % (p["frequencyHz"], p["relativeDb"]) for p in sp["peaks"]))
    else:
        print("  dominant freq : none")
    g = r["goertzel"]
    if g is not None:
        print("  goertzel @ %.1f Hz (Hann): target %.1f dBFS-equivalent, off-target probes: %s"
              % (g["targetFrequencyHz"], 20 * math.log10(g["targetMagnitudeFractionOfFullScaleSine"]) if g["targetMagnitudeFractionOfFullScaleSine"] else float("-inf"),
                 ", ".join("%+.0fHz %.1f dB" % (p["frequencyHz"] - g["targetFrequencyHz"], p["relativeToTargetDb"]) for p in g["offTargetProbes"])))
    if a.json:
        p = Path(a.json)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(r, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print("  json          : %s" % a.json)
    return 0


if __name__ == "__main__":
    sys.exit(main())
