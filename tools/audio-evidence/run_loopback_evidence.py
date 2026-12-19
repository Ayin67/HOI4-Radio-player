#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""End-to-end loopback evidence run for Aero Music Round 1.

For each case (fixture, expected tone frequency, playback duration):

1. starts `audio-evidence record --seconds <capture> --out <raw.wav> --json <record.json> --ready-file <ready>`
   in the background (WASAPI shared-mode loopback of the default render endpoint);
2. waits until the recorder signals that the loopback client has started;
3. runs the real Aero audio engine probe: `<aero-audio-probe> play <fixture> --ms <play_ms>`;
4. waits for the recorder to finish, then analyzes the capture with the Rust analyzer and with
   the independent stdlib Python analyzer, and saves a 0.5 s excerpt of the active region to
   `docs/evidence/captures/` (small, committed) while the full raw WAV stays under the
   gitignored `tools/audio-evidence/out/loopback/`;
5. checks that the probe exited 0, the capture is non-silent, the measured dominant frequency
   is within tolerance of the fixture's tone, and both analyzers agree.

The script is honest by construction: it records only what WASAPI loopback delivered. If the
engine or the device produced silence, the checks fail and the raw silence is reported.

Usage:
    python tools/audio-evidence/run_loopback_evidence.py --probe target/debug/aero-audio-probe.exe
    python tools/audio-evidence/run_loopback_evidence.py --probe target/release/aero-audio-probe.exe \
        --raw-json docs/evidence/loopback-raw.json
"""
from __future__ import annotations

import argparse
import array
import hashlib
import json
import math
import os
import shutil
import subprocess
import sys
import time
import wave
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
TOOL_DIR = Path(__file__).resolve().parent
AUDIO_EVIDENCE = TOOL_DIR / "target" / "release" / "audio-evidence.exe"
FIXTURES = ROOT / "tests" / "fixtures" / "audio"
OUT_DIR = TOOL_DIR / "out" / "loopback"
EVIDENCE_DIR = ROOT / "docs" / "evidence"
CAPTURES_DIR = EVIDENCE_DIR / "captures"

# fixture:expected-frequency-Hz:--ms safety cap. The cap is deliberately longer than the
# fixture so the engine reaches its natural TrackEnded; --ms only bounds the probe runtime.
DEFAULT_CASES = "tone_a4_1s.wav:440:1500,sample_mp3.mp3:440:2500,tone_660_2s.wav:660:2500"


def now_local() -> str:
    return datetime.now().astimezone().isoformat(timespec="milliseconds")


def now_unix_ms() -> int:
    return int(time.time() * 1000)


def sha256_file(p: Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def rel(p: Path) -> str:
    try:
        return str(p.resolve().relative_to(ROOT)).replace("\\", "/")
    except Exception:
        return str(p)


def run(cmd: list[str], timeout: float = 60.0, cwd: Path = ROOT) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL,
                          timeout=timeout, cwd=str(cwd), creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))


def ps_info() -> dict:
    exe = shutil.which("powershell") or shutil.which("pwsh")
    if not exe:
        return {}
    script = ("[Console]::OutputEncoding=[Text.Encoding]::UTF8; "
              "$ci=Get-CimInstance Win32_Processor | Select-Object -First 1; "
              "$os=Get-CimInstance Win32_OperatingSystem; "
              "$devs = Get-CimInstance Win32_SoundDevice | ForEach-Object { [pscustomobject]@{name=$_.Name; status=$_.Status} }; "
              "[pscustomobject]@{cpuName=$ci.Name; cpuCores=$ci.NumberOfCores; cpuLogical=$ci.NumberOfLogicalProcessors; "
              "osCaption=$os.Caption; osVersion=$os.Version; osBuild=$os.BuildNumber; soundDevices=@($devs)} | ConvertTo-Json -Depth 4 -Compress")
    try:
        p = run([exe, "-NoProfile", "-NonInteractive", "-Command", script], timeout=25.0)
        return json.loads(p.stdout.decode("utf-8", "replace").strip().lstrip("\ufeff"))
    except Exception:
        return {}


def make_excerpt(wav_path: Path, out_path: Path, seconds: float = 0.5, threshold_dbfs: float = -60.0) -> dict:
    """Copy a 0.5 s PCM16 excerpt centred on the active region into out_path."""
    with wave.open(str(wav_path), "rb") as w:
        channels, width, rate, nframes = w.getnchannels(), w.getsampwidth(), w.getframerate(), w.getnframes()
        params = w.getparams()
        raw = w.readframes(nframes)
    if width != 2:
        raise ValueError("excerpt helper expects PCM16 WAV")
    samples = array.array("h")
    samples.frombytes(raw)
    if sys.byteorder != "little":
        samples.byteswap()
    thr = 32768.0 * 10.0 ** (threshold_dbfs / 20.0)
    first = last = None
    for f in range(nframes):
        base = f * channels
        if max(abs(samples[base + c]) for c in range(channels)) >= thr:
            if first is None:
                first = f
            last = f
    if first is None:
        center = nframes // 2
    else:
        center = (first + last) // 2
    take = min(nframes, int(round(seconds * rate)))
    start = max(0, min(nframes - take, center - take // 2))
    seg = samples[start * channels:(start + take) * channels]
    if sys.byteorder != "little":
        seg.byteswap()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(out_path), "wb") as w:
        w.setnchannels(channels)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(seg.tobytes())
    return {
        "frames": take,
        "startFrameInCapture": start,
        "durationMs": round(take * 1000.0 / rate, 3),
        "bytes": out_path.stat().st_size,
        "sha256": sha256_file(out_path),
        "centeredOnActiveRegion": first is not None,
    }


def analyze(audio_evidence: Path, wav: Path, json_out: Path) -> tuple[dict, str]:
    p = run([str(audio_evidence), "analyze", str(wav), "--json", str(json_out)], timeout=120.0)
    text = p.stdout.decode("utf-8", "replace") + p.stderr.decode("utf-8", "replace")
    if p.returncode != 0 or not json_out.is_file():
        raise RuntimeError("audio-evidence analyze failed (rc=%d):\n%s" % (p.returncode, text))
    return json.loads(json_out.read_text(encoding="utf-8")), text


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="End-to-end WASAPI loopback evidence for Aero Music.")
    ap.add_argument("--audio-evidence", default=str(AUDIO_EVIDENCE))
    ap.add_argument("--probe", default=str(ROOT / "target" / "debug" / "aero-audio-probe.exe"), help="aero-audio-probe.exe path")
    ap.add_argument("--cases", default=DEFAULT_CASES, help="comma list of fixture.wav:expectedHz:playMs")
    ap.add_argument("--capture-seconds", type=float, default=5.0)
    ap.add_argument("--max-ready-wait", type=float, default=6.0)
    ap.add_argument("--delay-after-ready", type=float, default=0.35, help="extra settle time after the recorder is ready before starting playback")
    ap.add_argument("--play-ms", type=int, default=None, help="override --ms for every case (default: per-case value)")
    ap.add_argument("--capture-timeout", type=float, default=30.0)
    ap.add_argument("--tolerance-hz", type=float, default=2.0)
    ap.add_argument("--out-dir", default=str(OUT_DIR))
    ap.add_argument("--captures-dir", default=str(CAPTURES_DIR))
    ap.add_argument("--raw-json", default=str(EVIDENCE_DIR / "loopback-raw.json"))
    ap.add_argument("--python", default=sys.executable)
    args = ap.parse_args(argv)

    audio_evidence = Path(args.audio_evidence)
    probe = Path(args.probe)
    out_dir = Path(args.out_dir)
    captures_dir = Path(args.captures_dir)
    raw_json = Path(args.raw_json)
    for label, p in (("audio-evidence.exe", audio_evidence), ("aero-audio-probe.exe", probe)):
        if not p.is_file():
            print("ERROR: %s not found at %s" % (label, p), file=sys.stderr)
            return 2
    cases = []
    for spec in args.cases.split(","):
        spec = spec.strip()
        if not spec:
            continue
        parts = spec.split(":")
        if len(parts) != 3:
            print("ERROR: bad --cases entry %r (want fixture:expectedHz:playMs)" % spec, file=sys.stderr)
            return 2
        fixture, hz, ms = parts[0], float(parts[1]), int(parts[2])
        if args.play_ms is not None:
            ms = args.play_ms
        cases.append((fixture, hz, ms))
    out_dir.mkdir(parents=True, exist_ok=True)
    captures_dir.mkdir(parents=True, exist_ok=True)
    raw_json.parent.mkdir(parents=True, exist_ok=True)

    started_local = now_local()
    machine = {
        "platform": sys.platform,
        "python": sys.version.split()[0],
        "localTimeZone": time.strftime("%Z"),
        **ps_info(),
    }
    summary: dict = {
        "schemaVersion": 1,
        "tool": "tools/audio-evidence/run_loopback_evidence.py",
        "startedAtLocal": started_local,
        "machine": machine,
        "audioEvidence": {"path": rel(audio_evidence), "bytes": audio_evidence.stat().st_size, "sha256": sha256_file(audio_evidence)},
        "probe": {"path": rel(probe), "bytes": probe.stat().st_size, "sha256": sha256_file(probe)},
        "settings": {"captureSeconds": args.capture_seconds, "delayAfterReadySeconds": args.delay_after_ready, "toleranceHz": args.tolerance_hz, "cases": [{"fixture": c[0], "expectedHz": c[1], "playMs": c[2]} for c in cases]},
        "cases": [],
    }
    all_passed = True
    for fixture, expect_hz, play_ms in cases:
        stem = Path(fixture).stem
        src = FIXTURES / fixture
        if not src.is_file():
            print("ERROR: fixture missing: %s" % src, file=sys.stderr)
            return 2
        print("\n=== case %s (expect %.1f Hz, play %d ms) ===" % (fixture, expect_hz, play_ms))
        wav = out_dir / ("%s.loopback.wav" % stem)
        ready = out_dir / ("%s.ready" % stem)
        rec_json = out_dir / ("%s.record.json" % stem)
        probe_txt = out_dir / ("%s.probe.txt" % stem)
        for p in (wav, ready, rec_json, probe_txt):
            if p.exists():
                p.unlink()
        cmd = [str(audio_evidence), "record", "--seconds", str(args.capture_seconds), "--out", str(wav), "--json", str(rec_json), "--ready-file", str(ready)]
        case: dict = {"fixture": fixture, "fixtureBytes": src.stat().st_size, "fixtureSha256": sha256_file(src), "expectedFrequencyHz": expect_hz, "toleranceHz": args.tolerance_hz, "playMs": play_ms, "recordCommand": cmd, "timeline": {}}
        t0_local = now_local()
        rec = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL, cwd=str(ROOT), creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        probe_proc = None
        try:
            # 1) wait until capture has really started
            deadline = time.perf_counter() + args.max_ready_wait
            while not ready.exists():
                if rec.poll() is not None:
                    out, err = rec.communicate()
                    raise RuntimeError("recorder exited before ready (rc=%s): %s %s" % (rec.returncode, out.decode("utf-8", "replace"), err.decode("utf-8", "replace")))
                if time.perf_counter() > deadline:
                    raise RuntimeError("recorder did not signal ready within %.1fs" % args.max_ready_wait)
                time.sleep(0.01)
            t_ready = time.perf_counter()
            ready_text = ready.read_text(encoding="utf-8", errors="replace").strip()
            case["timeline"].update({"captureReadyLocal": now_local(), "captureReadyText": ready_text})
            if args.delay_after_ready > 0:
                time.sleep(args.delay_after_ready)
            # 2) play the fixture through the real Aero audio engine probe
            probe_argv = [str(probe), "play", str(src), "--ms", str(play_ms)]
            t_play_local = now_local()
            t_play0 = time.perf_counter()
            probe_proc = subprocess.run(probe_argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL, timeout=40.0, cwd=str(ROOT), creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            t_play1 = time.perf_counter()
            probe_stdout = probe_proc.stdout.decode("utf-8", "replace")
            probe_stderr = probe_proc.stderr.decode("utf-8", "replace")
            probe_txt.write_text("$ " + " ".join(probe_argv) + "\n[exit code %d]\n--- stdout ---\n%s\n--- stderr ---\n%s\n" % (probe_proc.returncode, probe_stdout, probe_stderr), encoding="utf-8")
            case["probeCommand"] = probe_argv
            case["probe"] = {"exitCode": probe_proc.returncode, "durationMs": round((t_play1 - t_play0) * 1000.0, 1), "startedLocal": t_play_local, "finishedLocal": now_local(), "stdout": probe_stdout, "stderr": probe_stderr, "stdoutFile": rel(probe_txt)}
            case["timeline"]["playStartLocal"] = t_play_local
            case["timeline"]["playStartOffsetAfterReadyMs"] = round((t_play0 - t_ready) * 1000.0, 1)
            print("  probe exit=%d, ran %.1f ms; stdout %d chars, stderr %d chars" % (probe_proc.returncode, case["probe"]["durationMs"], len(probe_stdout), len(probe_stderr)))
            # 3) wait for the recorder to finish
            rec_stdout, rec_stderr = rec.communicate(timeout=args.capture_timeout)
            rec_end = now_local()
            case["timeline"]["captureStartLocal"] = t0_local
            case["timeline"]["captureEndLocal"] = rec_end
            rec_out = rec_stdout.decode("utf-8", "replace")
            rec_err = rec_stderr.decode("utf-8", "replace")
            case["record"] = {"exitCode": rec.returncode, "stdout": rec_out, "stderr": rec_err, "summary": json.loads(rec_json.read_text(encoding="utf-8")) if rec_json.is_file() else None}
            print("  recorder exit=%d, raw wav %s (%d bytes)" % (rec.returncode, rel(wav), wav.stat().st_size if wav.is_file() else -1))
        except Exception as e:
            case["error"] = "%s: %s" % (type(e).__name__, e)
            try:
                if rec.poll() is None:
                    rec.kill()
                rec.communicate(timeout=5)
            except Exception:
                pass
            case["pass"] = False
            summary["cases"].append(case)
            all_passed = False
            print("  CASE FAILED: %s" % case["error"], file=sys.stderr)
            continue

        # 4) analyses
        rust_json = out_dir / ("%s.analysis.json" % stem)
        py_json = out_dir / ("%s.python-analysis.json" % stem)
        analysis, rust_text = analyze(audio_evidence, wav, rust_json)
        py_proc = run([args.python, "-X", "utf8", str(TOOL_DIR / "analyze_wav.py"), str(wav), "--expect-hz", str(expect_hz), "--json", str(py_json)], timeout=180.0)
        py_text = py_proc.stdout.decode("utf-8", "replace") + py_proc.stderr.decode("utf-8", "replace")
        if py_proc.returncode != 0 or not py_json.is_file():
            raise RuntimeError("python analyzer failed (rc=%d):\n%s" % (py_proc.returncode, py_text))
        py = json.loads(py_json.read_text(encoding="utf-8"))
        case["captureWav"] = {"path": rel(wav), "bytes": wav.stat().st_size, "sha256": sha256_file(wav), "frames": analysis["frames"], "sampleRateHz": analysis["sampleRateHz"], "channels": analysis["channels"], "durationMs": analysis["durationMs"]}
        case["analysis"] = analysis
        case["pythonAnalysis"] = py
        # 5) excerpt into docs/evidence/captures
        ex_path = captures_dir / ("%s_loopback_excerpt.wav" % stem)
        ex_meta = make_excerpt(wav, ex_path, seconds=0.5)
        ex_an, _ = analyze(audio_evidence, ex_path, out_dir / ("%s.excerpt.analysis.json" % stem))
        ex_meta["dominantFrequencyHz"] = ex_an["spectrum"]["dominantFrequencyHz"]
        ex_meta["rmsDbfs"] = ex_an["wholeFile"]["rmsDbfs"]
        ex_meta["peakDbfs"] = ex_an["wholeFile"]["peakDbfs"]
        ex_meta["activeSpanMs"] = ex_an["activeRegion"]["spanMs"]
        case["excerpt"] = ex_meta

        # 6) checks
        dom = analysis["spectrum"]["dominantFrequencyHz"]
        py_dom = py["spectrum"]["dominantFrequencyHz"]
        zc = py.get("zeroCrossingFrequencyHz")
        checks = {
            "probeExitZero": probe_proc.returncode == 0,
            "recorderExitZero": rec.returncode == 0,
            "recorderSawNonSilentFrames": bool(case["record"]["summary"] and case["record"]["summary"]["capture"]["nonSilentFrames"] > 0),
            "captureNonSilent": dom is not None and analysis["wholeFile"]["peakDbfs"] is not None,
            "dominantWithinTolerance": dom is not None and abs(dom - expect_hz) <= args.tolerance_hz,
            "pythonAgreesWithinHalfHz": dom is not None and py_dom is not None and abs(py_dom - dom) <= 0.5,
            "zeroCrossingWithinTolerance": zc is not None and abs(zc - expect_hz) <= max(args.tolerance_hz, 1.0),
            "excerptDominantWithinTolerance": ex_meta["dominantFrequencyHz"] is not None and abs(ex_meta["dominantFrequencyHz"] - expect_hz) <= args.tolerance_hz,
        }
        case["checks"] = checks
        passed = all(checks.values())
        case["pass"] = passed
        all_passed = all_passed and passed

        # 7) console summary
        act = analysis["activeRegion"]
        print("  capture: %d frames @ %d Hz / %d ch, %.1f ms; whole-file RMS %s dBFS, peak %s dBFS" % (
            analysis["frames"], analysis["sampleRateHz"], analysis["channels"], analysis["durationMs"],
            ("%.2f" % analysis["wholeFile"]["rmsDbfs"]) if analysis["wholeFile"]["rmsDbfs"] is not None else "-inf",
            ("%.2f" % analysis["wholeFile"]["peakDbfs"]) if analysis["wholeFile"]["peakDbfs"] is not None else "-inf"))
        if act["startFrame"] is None:
            print("  active region: NONE (silent capture)")
        else:
            print("  active region: frames %d..=%d, %.1f ms, RMS %.2f dBFS, peak %.2f dBFS" % (
                act["startFrame"], act["endFrame"], act["spanMs"],
                act["rmsDbfs"] if act["rmsDbfs"] is not None else float("-inf"),
                act["peakDbfs"] if act["peakDbfs"] is not None else float("-inf")))
        print("  dominant frequency: Rust %s Hz | Python FFT %s Hz | Python zero-crossing %s Hz | expected %.1f Hz" % (
            ("%.3f" % dom) if dom is not None else "none", ("%.3f" % py_dom) if py_dom is not None else "none",
            ("%.3f" % zc) if zc is not None else "none", expect_hz))
        print("  excerpt: %s (%d bytes, sha256 %s…)" % (rel(ex_path), ex_meta["bytes"], ex_meta["sha256"][:16]))
        print("  checks: %s => %s" % (", ".join("%s=%s" % (k, v) for k, v in checks.items()), "PASS" if passed else "FAIL"))
        summary["cases"].append(case)

    summary["allPassed"] = all_passed
    summary["finishedAtLocal"] = now_local()
    summary["rawCapturesDir"] = rel(out_dir)
    raw_json.write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print("\n=== %s === raw summary: %s" % ("ALL CASES PASSED" if all_passed else "SOME CHECKS FAILED", rel(raw_json)))
    return 0 if all_passed else 1


if __name__ == "__main__":
    sys.exit(main())
