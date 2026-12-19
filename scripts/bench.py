#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Aero Music Round 1 benchmark harness (release binaries, stdlib only).

Measures, against the real release executables and real stdio JSONL protocol:

1. Cold start: spawn `aero-daemon --transport stdio --data-dir <fresh temp dir>` and
   time until the first `app.ping` response; repeated N times (default 10) with a
   brand-new data dir each run (first-run DB creation/migrations included). Also
   measures warm restarts on a pre-initialised data dir. Reports min / p50 / p95 / max.
2. Idle: with no playback, over a 15 s window, the daemon's CPU time (kernel+user),
   average CPU% of one core, and working set (RSS) sampled every 0.25 s.
3. Playing: imports a generated 30 s synthetic WAV into the temp data dir, starts
   real playback through `playback.play`, then measures daemon CPU and working set
   over a 15 s window and checks that the playback position actually advanced.
4. Binary sizes (and sha256) of aero-daemon.exe, aero.exe, aero-audio-probe.exe.
5. Scan throughput (optional, on by default): copies N synthetic fixtures into the
   temp dir, adds it as a root and times `library.scan` until `scan.completed`.

Everything is written under `<project>/.tmp/bench-<stamp>/` and removed at the end
(unless --keep-temp). The script never touches real user data directories and never
writes outside the project's .tmp / the optional --json output path.

Usage:
    python scripts/bench.py [--bin-dir target/release] [--cold-runs 10] [--warm-runs 10]
        [--idle-seconds 15] [--play-seconds 15] [--scan-files 200]
        [--json docs/evidence/benchmark-raw.json] [--skip-scan] [--skip-play]
        [--keep-temp] [--settle-seconds 1.0]
"""
from __future__ import annotations

import argparse
import array
import ctypes
import ctypes.wintypes as wt
import hashlib
import json
import math
import os
import platform
import queue
import shutil
import statistics
import subprocess
import sys
import threading
import time
import wave
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_BIN_DIR = ROOT / "target" / "release"
FIXTURES_DIR = ROOT / "tests" / "fixtures" / "audio"
CREATE_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)

# ---------------------------------------------------------------------------
# Windows process metrics via kernel32/psapi (ctypes), cross-checked with Get-Process
# ---------------------------------------------------------------------------
K32 = ctypes.WinDLL("kernel32", use_last_error=True)
PSAPI = ctypes.WinDLL("psapi", use_last_error=True)

PROCESS_QUERY_INFORMATION = 0x0400
PROCESS_VM_READ = 0x0010


class FILETIME(ctypes.Structure):
    _fields_ = [("dwLowDateTime", wt.DWORD), ("dwHighDateTime", wt.DWORD)]


class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
    _fields_ = [
        ("cb", wt.DWORD),
        ("PageFaultCount", wt.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
    ]


K32.OpenProcess.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
K32.OpenProcess.restype = wt.HANDLE
K32.GetProcessTimes.argtypes = [wt.HANDLE, ctypes.POINTER(FILETIME), ctypes.POINTER(FILETIME),
                                ctypes.POINTER(FILETIME), ctypes.POINTER(FILETIME)]
K32.GetProcessTimes.restype = wt.BOOL
K32.CloseHandle.argtypes = [wt.HANDLE]
K32.CloseHandle.restype = wt.BOOL
PSAPI.GetProcessMemoryInfo.argtypes = [wt.HANDLE, ctypes.POINTER(PROCESS_MEMORY_COUNTERS), wt.DWORD]
PSAPI.GetProcessMemoryInfo.restype = wt.BOOL


def _ft_seconds(ft: FILETIME) -> float:
    return ((ft.dwHighDateTime << 32) | ft.dwLowDateTime) / 1e7


def open_process(pid: int):
    h = K32.OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, int(pid))
    if not h:
        raise OSError("OpenProcess(%d) failed: winerror %d" % (pid, ctypes.get_last_error()))
    return h


def process_cpu_seconds(h) -> tuple[float, float, float]:
    """Return (kernel_s, user_s, total_s) for an open process handle."""
    creation, exit_, kernel, user = FILETIME(), FILETIME(), FILETIME(), FILETIME()
    ok = K32.GetProcessTimes(h, ctypes.byref(creation), ctypes.byref(exit_), ctypes.byref(kernel), ctypes.byref(user))
    if not ok:
        raise OSError("GetProcessTimes failed: winerror %d" % ctypes.get_last_error())
    k, u = _ft_seconds(kernel), _ft_seconds(user)
    return k, u, k + u


def process_mem_bytes(h) -> dict:
    c = PROCESS_MEMORY_COUNTERS()
    c.cb = ctypes.sizeof(c)
    if not PSAPI.GetProcessMemoryInfo(h, ctypes.byref(c), c.cb):
        raise OSError("GetProcessMemoryInfo failed: winerror %d" % ctypes.get_last_error())
    return {
        "workingSetBytes": int(c.WorkingSetSize),
        "peakWorkingSetBytes": int(c.PeakWorkingSetSize),
        "privateBytes": int(c.PagefileUsage),
        "peakPrivateBytes": int(c.PeakPagefileUsage),
    }


# ---------------------------------------------------------------------------
# Generic helpers
# ---------------------------------------------------------------------------
def run_capture(cmd: list[str], timeout: float = 30.0, cwd: Path | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL,
                          timeout=timeout, cwd=str(cwd) if cwd else None, creationflags=CREATE_NO_WINDOW)


def _ps_exe() -> str | None:
    return shutil.which("powershell") or shutil.which("pwsh")


def ps_json(script: str, timeout: float = 30.0):
    exe = _ps_exe()
    if not exe:
        return None
    full = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'; " + script
    try:
        p = run_capture([exe, "-NoProfile", "-NonInteractive", "-Command", full], timeout=timeout)
    except Exception:
        return None
    out = p.stdout.decode("utf-8", "replace").strip().lstrip("\ufeff")
    if not out:
        return None
    try:
        return json.loads(out)
    except Exception:
        return None


def get_process_snapshot(pid: int):
    """Independent cross-check through PowerShell Get-Process (CPU seconds, WorkingSet64...)."""
    script = (
        "$p = Get-Process -Id %d -ErrorAction Stop; "
        "[pscustomobject]@{cpuSeconds=[double]$p.CPU; workingSetBytes=[int64]$p.WorkingSet64; "
        "peakWorkingSetBytes=[int64]$p.PeakWorkingSet64; privateBytes=[int64]$p.PrivateMemorySize64; "
        "threadCount=@($p.Threads).Count; handleCount=$p.HandleCount} | ConvertTo-Json -Compress" % pid
    )
    return ps_json(script, timeout=20.0)


def percentile(sorted_vals: list[float], q: float) -> float:
    """Linear-interpolation percentile (numpy 'linear' / Excel PERCENTILE.INC), q in [0,1]."""
    n = len(sorted_vals)
    if n == 0:
        raise ValueError("empty sample")
    if n == 1:
        return float(sorted_vals[0])
    h = (n - 1) * q
    lo = int(math.floor(h))
    hi = int(math.ceil(h))
    return float(sorted_vals[lo] + (sorted_vals[hi] - sorted_vals[lo]) * (h - lo))


def summarize_samples(values: list[float]) -> dict:
    s = sorted(values)
    return {
        "runs": len(values),
        "samplesMs": [round(v, 3) for v in values],
        "minMs": round(s[0], 3),
        "p50Ms": round(percentile(s, 0.50), 3),
        "p95Ms": round(percentile(s, 0.95), 3),
        "maxMs": round(s[-1], 3),
        "meanMs": round(statistics.fmean(s), 3),
        "stdevMs": round(statistics.stdev(s), 3) if len(s) > 1 else 0.0,
        "percentileMethod": "linear interpolation between order statistics (Excel PERCENTILE.INC / numpy default)",
    }


def mib(n: float) -> float:
    return n / (1024.0 * 1024.0)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


# ---------------------------------------------------------------------------
# stdio JSONL client for aero-daemon
# ---------------------------------------------------------------------------
class DaemonError(RuntimeError):
    pass


class DaemonApiError(DaemonError):
    def __init__(self, method: str, code: str, message: str):
        super().__init__("%s -> error[%s]: %s" % (method, code, message))
        self.method = method
        self.code = code
        self.message = message


class DaemonSession:
    """Owns one `aero-daemon --transport stdio --data-dir <dir>` process and speaks JSONL."""

    def __init__(self, exe: Path, data_dir: Path, log_level: str | None = None, cwd: Path = ROOT):
        self.exe = str(exe)
        self.data_dir = str(data_dir)
        self.events: list[tuple[float, dict]] = []
        self._lock = threading.Lock()
        self._waiters: dict[str, "queue.Queue[tuple[float, dict]]"] = {}
        self._next_id = 0
        self._stderr_lines: list[str] = []
        self._stdout_lines = 0
        self._unparsed_lines = 0
        cmd = [self.exe, "--transport", "stdio", "--data-dir", self.data_dir]
        if log_level:
            cmd += ["--log-level", log_level]
        self.cmd = cmd
        self.spawn_t0 = time.perf_counter()
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                     cwd=str(cwd), creationflags=CREATE_NO_WINDOW)
        self.spawn_ms = (time.perf_counter() - self.spawn_t0) * 1000.0
        self._t_out = threading.Thread(target=self._read_stdout, name="daemon-stdout", daemon=True)
        self._t_err = threading.Thread(target=self._read_stderr, name="daemon-stderr", daemon=True)
        self._t_out.start()
        self._t_err.start()

    def _read_stdout(self):
        try:
            for raw in iter(self.proc.stdout.readline, b""):
                line = raw.decode("utf-8", "replace").strip()
                if not line:
                    continue
                t = time.perf_counter()
                try:
                    obj = json.loads(line)
                except Exception:
                    with self._lock:
                        self._unparsed_lines += 1
                    continue
                with self._lock:
                    self._stdout_lines += 1
                    if isinstance(obj, dict) and "id" in obj and ("ok" in obj):
                        q = self._waiters.get(obj.get("id"))
                    elif isinstance(obj, dict) and "event" in obj:
                        self.events.append((t, obj))
                        q = None
                    else:
                        q = None
                if q is not None:
                    q.put((t, obj))
        except Exception:
            pass

    def _read_stderr(self):
        try:
            for raw in iter(self.proc.stderr.readline, b""):
                line = raw.decode("utf-8", "replace").rstrip()
                if line:
                    with self._lock:
                        self._stderr_lines.append(line)
                        if len(self._stderr_lines) > 400:
                            del self._stderr_lines[:-400]
        except Exception:
            pass

    def stderr_tail(self, n: int = 12) -> list[str]:
        with self._lock:
            return list(self._stderr_lines[-n:])

    def events_since(self, mark: int) -> list[dict]:
        with self._lock:
            return [ev for _, ev in self.events[mark:]]

    def event_count(self) -> int:
        with self._lock:
            return len(self.events)

    def event_histogram(self, mark: int = 0) -> dict:
        hist: dict[str, int] = {}
        for ev in self.events_since(mark):
            name = ev.get("event", "?")
            hist[name] = hist.get(name, 0) + 1
        return dict(sorted(hist.items()))

    def wait_event(self, name: str, mark: int = 0, timeout: float = 60.0):
        deadline = time.perf_counter() + timeout
        while True:
            with self._lock:
                for t, ev in self.events[mark:]:
                    if ev.get("event") == name:
                        return t, ev
            if time.perf_counter() >= deadline:
                raise DaemonError("timed out after %.1fs waiting for event %r (events since mark: %r); proc poll=%r; stderr tail: %r"
                                  % (timeout, name, self.event_histogram(mark), self.proc.poll(), self.stderr_tail()))
            if self.proc.poll() is not None:
                # drain a last look at events already captured
                with self._lock:
                    for t, ev in self.events[mark:]:
                        if ev.get("event") == name:
                            return t, ev
                raise DaemonError("daemon exited (code %r) while waiting for event %r; stderr tail: %r"
                                  % (self.proc.poll(), name, self.stderr_tail()))
            time.sleep(0.01)

    def request(self, method: str, params: dict | None = None, timeout: float = 15.0):
        """Send one request; returns (result, received_perf_counter). Raises DaemonApiError on ok=false."""
        with self._lock:
            self._next_id += 1
            rid = str(self._next_id)
            q: "queue.Queue[tuple[float, dict]]" = queue.Queue()
            self._waiters[rid] = q
        line = json.dumps({"id": rid, "method": method, "params": params or {}}, ensure_ascii=False, separators=(",", ":")) + "\n"
        try:
            self.proc.stdin.write(line.encode("utf-8"))
            self.proc.stdin.flush()
        except Exception as e:
            with self._lock:
                self._waiters.pop(rid, None)
            raise DaemonError("write %s failed: %r (proc poll=%r, stderr tail: %r)" % (method, e, self.proc.poll(), self.stderr_tail()))
        try:
            t, obj = q.get(timeout=timeout)
        except queue.Empty:
            raise DaemonError("no response to %s within %.1fs (proc poll=%r, stderr tail: %r)"
                              % (method, timeout, self.proc.poll(), self.stderr_tail()))
        finally:
            with self._lock:
                self._waiters.pop(rid, None)
        if not obj.get("ok"):
            err = obj.get("error") or {}
            raise DaemonApiError(method, str(err.get("code", "unknown")), str(err.get("message", "")))
        return obj.get("result"), t

    def ping(self, timeout: float = 15.0):
        res, t = self.request("app.ping", {}, timeout=timeout)
        if not isinstance(res, dict) or res.get("pong") is not True:
            raise DaemonError("app.ping returned unexpected result: %r" % (res,))
        return res, t

    def shutdown(self, timeout: float = 10.0) -> int | None:
        """Graceful `app.shutdown`, wait for exit, join reader threads; returns exit code."""
        try:
            if self.proc.poll() is None:
                try:
                    self.request("app.shutdown", {}, timeout=5.0)
                except DaemonError:
                    pass
            try:
                self.proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5.0)
        finally:
            for stream in (self.proc.stdin,):
                try:
                    stream.close()
                except Exception:
                    pass
            self._t_out.join(timeout=3.0)
            self._t_err.join(timeout=3.0)
        return self.proc.returncode

    def kill(self):
        try:
            if self.proc.poll() is None:
                self.proc.kill()
                try:
                    self.proc.wait(timeout=5.0)
                except Exception:
                    pass
        finally:
            for stream in (self.proc.stdin, self.proc.stdout, self.proc.stderr):
                try:
                    stream.close()
                except Exception:
                    pass


# ---------------------------------------------------------------------------
# Measurement window
# ---------------------------------------------------------------------------
def measure_window(pid: int, seconds: float, sample_interval: float = 0.25) -> dict:
    """Measure one process over a wall-clock window: CPU time delta, avg CPU%, working set samples."""
    h = open_process(pid)
    try:
        t0 = time.perf_counter()
        k0, u0, c0 = process_cpu_seconds(h)
        m0 = process_mem_bytes(h)
        ws_samples = [m0["workingSetBytes"]]
        priv_samples = [m0["privateBytes"]]
        next_sample = t0 + sample_interval
        while True:
            now = time.perf_counter()
            remaining = (t0 + seconds) - now
            if remaining <= 0:
                break
            sleep_for = min(max(0.0, next_sample - now), remaining)
            time.sleep(sleep_for)
            now = time.perf_counter()
            if now >= t0 + seconds:
                break
            if now >= next_sample - 0.005:
                m = process_mem_bytes(h)
                ws_samples.append(m["workingSetBytes"])
                priv_samples.append(m["privateBytes"])
                next_sample += sample_interval
        t1 = time.perf_counter()
        k1, u1, c1 = process_cpu_seconds(h)
        m1 = process_mem_bytes(h)
        ws_samples.append(m1["workingSetBytes"])
        priv_samples.append(m1["privateBytes"])
    finally:
        K32.CloseHandle(h)
    wall = t1 - t0
    cpu_delta = c1 - c0
    getproc = get_process_snapshot(pid)
    return {
        "windowSecondsRequested": seconds,
        "wallMs": round(wall * 1000.0, 1),
        "cpuKernelTimeMs": round((k1 - k0) * 1000.0, 2),
        "cpuUserTimeMs": round((u1 - u0) * 1000.0, 2),
        "cpuTimeDeltaMs": round(cpu_delta * 1000.0, 2),
        "cpuTimeTotalBeforeMs": round(c0 * 1000.0, 1),
        "cpuTimeTotalAfterMs": round(c1 * 1000.0, 1),
        "avgCpuPercentOfOneCore": round(cpu_delta / wall * 100.0, 3) if wall > 0 else None,
        "workingSet": {
            "startBytes": m0["workingSetBytes"],
            "avgBytes": int(round(statistics.fmean(ws_samples))),
            "maxBytes": max(ws_samples),
            "endBytes": m1["workingSetBytes"],
            "peakBytes": m1["peakWorkingSetBytes"],
            "startMiB": round(mib(m0["workingSetBytes"]), 2),
            "avgMiB": round(mib(statistics.fmean(ws_samples)), 2),
            "maxMiB": round(mib(max(ws_samples)), 2),
            "endMiB": round(mib(m1["workingSetBytes"]), 2),
            "peakMiB": round(mib(m1["peakWorkingSetBytes"]), 2),
        },
        "privateBytes": {
            "startBytes": m0["privateBytes"],
            "maxBytes": max(priv_samples),
            "endBytes": m1["privateBytes"],
            "peakBytes": m1["peakPrivateBytes"],
            "endMiB": round(mib(m1["privateBytes"]), 2),
        },
        "workingSetSampleCount": len(ws_samples),
        "workingSetSampleIntervalMs": sample_interval * 1000.0,
        "getProcessCrossCheck": getproc,
    }


# ---------------------------------------------------------------------------
# Fixture / music helpers (all inside .tmp)
# ---------------------------------------------------------------------------
def make_long_tone_wav(path: Path, seconds: float = 30.0, freq: float = 330.0,
                       sample_rate: int = 44100, channels: int = 2, amplitude: float = 0.25) -> None:
    frames = int(round(seconds * sample_rate))
    amp = amplitude * 32767.0
    step = 2.0 * math.pi * freq / sample_rate
    mono = array.array("h", (int(round(amp * math.sin(step * n))) for n in range(frames)))
    if sys.byteorder != "little":
        mono.byteswap()
    if channels == 2:
        inter = array.array("h", [0]) * (frames * 2)
        inter[0::2] = mono
        inter[1::2] = mono
        if sys.byteorder != "little":
            inter.byteswap()
        data = inter.tobytes()
    else:
        data = mono.tobytes()
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as w:
        w.setnchannels(channels)
        w.setsampwidth(2)
        w.setframerate(sample_rate)
        w.writeframes(data)


VALID_SCAN_FIXTURES = [
    "tone_440_1s.wav", "tone_660_2s.wav", "tone_a4_1s.wav",
    "sample_mp3.mp3", "sample_flac.flac", "sample_m4a.m4a", "sample_ogg.ogg", "sample_opus.opus",
    "legacy_gbk.mp3", "legacy_shiftjis.mp3", "legacy_big5.mp3", "legacy_id3v1_gbk.mp3",
    "multidisc_utf16.mp3", "with_cover.mp3", "with_lyrics.mp3",
]


def prepare_scan_music(music_dir: Path, count: int) -> list[str]:
    """Copy `count` synthetic fixtures (cycled) into music_dir under unique names."""
    music_dir.mkdir(parents=True, exist_ok=True)
    names = []
    for i in range(count):
        src_name = VALID_SCAN_FIXTURES[i % len(VALID_SCAN_FIXTURES)]
        src = FIXTURES_DIR / src_name
        if not src.is_file():
            raise FileNotFoundError("fixture missing: %s (run tools/gen_fixtures.py first)" % src)
        ext = src.suffix
        dest = music_dir / ("bench_%04d%s" % (i, ext))
        shutil.copyfile(src, dest)
        names.append(dest.name)
    return names


# ---------------------------------------------------------------------------
# Phases
# ---------------------------------------------------------------------------
def phase_cold_start(daemon: Path, bench_root: Path, runs: int, startup_timeout: float) -> tuple[dict, dict]:
    """Fresh data dir per run (first-run DB creation/migrations included in the measurement)."""
    samples = []
    detail = []
    for i in range(runs):
        data_dir = bench_root / ("data-cold-%02d" % i)
        if data_dir.exists():
            shutil.rmtree(data_dir)
        s = DaemonSession(daemon, data_dir)
        try:
            res, t_pong = s.ping(timeout=startup_timeout)
            ms = (t_pong - s.spawn_t0) * 1000.0
            samples.append(ms)
            detail.append({
                "run": i + 1, "coldStartMs": round(ms, 3), "spawnToPingSendMs": round(s.spawn_ms, 3),
                "appVersion": res.get("appVersion"), "apiVersion": res.get("apiVersion"),
                "dataDirCreatedFresh": True,
            })
            print("  cold run %2d/%d: %8.2f ms  (spawn %.2f ms)" % (i + 1, runs, ms, s.spawn_ms))
        finally:
            s.shutdown()
    summary = summarize_samples(samples)
    summary["description"] = ("spawn `aero-daemon --transport stdio --data-dir <fresh dir>` to first `app.ping` response; "
                              "each run uses a brand-new data dir under .tmp (includes first-run DB create/migrate and audio-engine open)")
    summary["startupTimeoutSeconds"] = startup_timeout
    summary["detail"] = detail
    return summary, {}


def phase_warm_restart(daemon: Path, bench_root: Path, runs: int, startup_timeout: float) -> dict:
    """Repeated restarts against one already-initialised data dir."""
    data_dir = bench_root / "data-warm"
    if data_dir.exists():
        shutil.rmtree(data_dir)
    # initialise the data dir once (not counted)
    s = DaemonSession(daemon, data_dir)
    try:
        s.ping(timeout=startup_timeout)
    finally:
        s.shutdown()
    samples = []
    detail = []
    for i in range(runs):
        s = DaemonSession(daemon, data_dir)
        try:
            _, t_pong = s.ping(timeout=startup_timeout)
            ms = (t_pong - s.spawn_t0) * 1000.0
            samples.append(ms)
            detail.append({"run": i + 1, "warmRestartMs": round(ms, 3), "spawnToPingSendMs": round(s.spawn_ms, 3)})
            print("  warm run %2d/%d: %8.2f ms  (spawn %.2f ms)" % (i + 1, runs, ms, s.spawn_ms))
        finally:
            s.shutdown()
    summary = summarize_samples(samples)
    summary["description"] = ("same measurement as cold start but all runs reuse one already-initialised data dir "
                              "(existing DB/migrations; no first-run schema creation)")
    summary["detail"] = detail
    return summary


def phase_idle_and_playing(daemon: Path, bench_root: Path, idle_seconds: float, play_seconds: float,
                           settle_seconds: float) -> tuple[dict, dict]:
    data_dir = bench_root / "data-steady"
    music_wav = bench_root / "media" / "bench_tone_330_30s.wav"
    make_long_tone_wav(music_wav, seconds=30.0, freq=330.0, sample_rate=44100, channels=2, amplitude=0.25)
    s = DaemonSession(daemon, data_dir)
    try:
        ping_res, _ = s.ping(timeout=20.0)
        info = None
        try:
            info, _ = s.request("app.getInfo", {}, timeout=10.0)
        except DaemonError:
            info = None
        time.sleep(settle_seconds)
        pid = s.proc.pid

        # ---------------- idle window ----------------
        print("  idle window: %.1f s ..." % idle_seconds)
        mark0 = s.event_count()
        idle = measure_window(pid, idle_seconds)
        events_during_idle = s.event_histogram(mark0)
        # responsiveness after the idle window
        ping_after_res, t_pong = s.ping(timeout=10.0)
        ping_after_ms = (t_pong - s.spawn_t0) * 1000.0  # informational (time since spawn)
        # one-shot latency measurement for responsiveness
        t_send = time.perf_counter()
        s.ping(timeout=10.0)
        ping_rtt_ms = (time.perf_counter() - t_send) * 1000.0
        idle.update({
            "settleSeconds": settle_seconds,
            "eventsObservedDuringWindow": events_during_idle,
            "pingRoundTripAfterWindowMs": round(ping_rtt_ms, 3),
            "responsiveAfterWindow": True,
            "appInfo": {k: info.get(k) for k in ("pid", "appVersion", "apiVersion", "protocolVersion", "audioAvailable", "dataDir") if isinstance(info, dict) and k in info} or None,
        })
        g = idle.get("getProcessCrossCheck") or {}
        print("    wall %.1f ms | CPU delta %.1f ms (%.3f%% of one core) | WS avg %.2f MiB / max %.2f MiB / peak %.2f MiB | Get-Process CPU %.3fs WS %.2f MiB"
              % (idle["wallMs"], idle["cpuTimeDeltaMs"], idle["avgCpuPercentOfOneCore"] or 0.0,
                 idle["workingSet"]["avgMiB"], idle["workingSet"]["maxMiB"], idle["workingSet"]["peakMiB"],
                 g.get("cpuSeconds", float("nan")), mib(g.get("workingSetBytes", 0))))

        # ---------------- playing window ----------------
        playing: dict = {"skipped": False}
        if not play_seconds or play_seconds <= 0:
            playing["skipped"] = True
        else:
            print("  importing 30 s generated WAV and starting playback ...")
            imp, _ = s.request("library.importFiles", {"paths": [str(music_wav)]}, timeout=30.0)
            tracks = imp.get("tracks") or []
            failed = imp.get("failed") or []
            if not tracks:
                raise DaemonError("library.importFiles imported 0 tracks; failed=%r" % (failed,))
            track = tracks[0]
            track_id = track.get("id")
            mark1 = s.event_count()
            play_res, t_play = s.request("playback.play", {"trackIds": [track_id]}, timeout=20.0)
            # small settle so the output stream is definitely rendering before the window starts
            time.sleep(0.35)
            pid = s.proc.pid
            print("  playing window: %.1f s (playback status at start: %r) ..." % (play_seconds, play_res.get("status")))
            play_win = measure_window(pid, play_seconds)
            state_after, _ = s.request("playback.getState", {}, timeout=10.0)
            time.sleep(0.05)
            state_after2, _ = s.request("playback.getState", {}, timeout=10.0)
            events_during_play = s.event_histogram(mark1)
            start_pos = play_res.get("positionMs", 0) or 0
            end_pos = state_after2.get("positionMs", 0) or 0
            advance = end_pos - start_pos
            verified = (state_after2.get("status") == "playing") and (advance >= play_seconds * 1000.0 * 0.75)
            playing = {
                "skipped": False,
                "sourceFile": str(music_wav),
                "sourceFileBytes": music_wav.stat().st_size,
                "generatedTone": {"frequencyHz": 330.0, "sampleRateHz": 44100, "channels": 2, "amplitude": 0.25, "seconds": 30.0},
                "imported": {"imported": imp.get("imported"), "failed": failed},
                "trackId": track_id,
                "trackTitle": track.get("title"),
                "trackDurationMs": track.get("durationMs"),
                "playbackResponse": {k: play_res.get(k) for k in ("status", "trackId", "positionMs", "durationMs", "volume", "muted", "mode") if k in play_res},
                "settleBeforeWindowSeconds": 0.35,
                "window": play_win,
                "stateAfterWindow": {k: state_after.get(k) for k in ("status", "trackId", "positionMs", "durationMs") if k in state_after},
                "stateAfterWindowSecondRead": {k: state_after2.get(k) for k in ("status", "trackId", "positionMs", "durationMs") if k in state_after2},
                "positionStartMs": start_pos,
                "positionEndMs": end_pos,
                "positionAdvanceMs": advance,
                "positionAdvanceRatio": round(advance / (play_seconds * 1000.0), 4),
                "playingVerified": bool(verified),
                "eventsObservedDuringPlayback": events_during_play,
            }
            try:
                s.request("playback.stop", {}, timeout=10.0)
            except DaemonError:
                pass
            gp = play_win.get("getProcessCrossCheck") or {}
            print("    wall %.1f ms | CPU delta %.1f ms (%.3f%% of one core) | WS avg %.2f MiB / max %.2f MiB / peak %.2f MiB | position %s -> %s ms (status %r) | verified=%s"
                  % (play_win["wallMs"], play_win["cpuTimeDeltaMs"], play_win["avgCpuPercentOfOneCore"] or 0.0,
                     play_win["workingSet"]["avgMiB"], play_win["workingSet"]["maxMiB"], play_win["workingSet"]["peakMiB"],
                     start_pos, end_pos, state_after2.get("status"), verified))
            print("    Get-Process cross-check: CPU %.3fs, WS %.2f MiB, threads %s" % (gp.get("cpuSeconds", float("nan")), mib(gp.get("workingSetBytes", 0)), gp.get("threadCount")))
            if not verified:
                playing["verificationNote"] = ("Playback position did not advance as expected; the CPU/WS figures only describe the daemon during the window "
                                               "and must not be read as playback evidence.")
        return idle, playing
    finally:
        s.shutdown()


def phase_scan(daemon: Path, bench_root: Path, count: int, scan_timeout: float) -> dict:
    music_dir = bench_root / "music"
    names = prepare_scan_music(music_dir, count)
    data_dir = bench_root / "data-scan"
    s = DaemonSession(daemon, data_dir)
    try:
        s.ping(timeout=20.0)
        root_res, _ = s.request("library.addRoot", {"path": str(music_dir)}, timeout=15.0)
        root_id = root_res.get("id") if isinstance(root_res, dict) else None
        mark = s.event_count()
        t_req = time.perf_counter()
        scan_res, t_resp = s.request("library.scan", {}, timeout=20.0)
        job_id = scan_res.get("jobId") if isinstance(scan_res, dict) else None
        t_done, _ = s.wait_event("scan.completed", mark=mark, timeout=scan_timeout)
        wall_ms = (t_done - t_req) * 1000.0
        completed = None
        for ev in s.events_since(mark):
            if ev.get("event") == "scan.completed":
                completed = ev.get("data")
                break
        if not isinstance(completed, dict):
            raise DaemonError("scan.completed event has no data object")
        if job_id and completed.get("jobId") and completed.get("jobId") != job_id:
            # pick the matching event if multiple jobs (should not happen)
            for ev in s.events_since(mark):
                if ev.get("event") == "scan.completed" and (ev.get("data") or {}).get("jobId") == job_id:
                    completed = ev["data"]
                    break
        summary = {
            "fileCount": count,
            "fixtureSourceCycle": VALID_SCAN_FIXTURES,
            "rootPath": str(music_dir),
            "rootId": root_id,
            "jobId": job_id,
            "scanRequestAcceptedAtMs": round((t_resp - t_req) * 1000.0, 2),
            "wallMs": round(wall_ms, 1),
            "filesPerSecond": round(count / (wall_ms / 1000.0), 2) if wall_ms > 0 else None,
            "summary": completed,
            "serviceReportedDurationMs": completed.get("durationMs"),
            "serviceFilesPerSecond": round(count / (completed["durationMs"] / 1000.0), 2) if completed.get("durationMs") else None,
            "eventsObserved": s.event_histogram(mark),
            "totalMusicBytes": sum((music_dir / n).stat().st_size for n in names),
        }
        # post-scan library stats (if the method is implemented)
        try:
            stats, _ = s.request("library.getStats", {}, timeout=10.0)
            summary["libraryStats"] = stats
        except DaemonError as e:
            summary["libraryStats"] = None
            summary["libraryStatsError"] = str(e)
        print("  scan: %d files in %.1f ms wall = %.1f files/s (service-reported %s ms); added=%s updated=%s unchanged=%s failed=%s restored=%s offline=%s missing=%s skipped=%s"
              % (count, wall_ms, summary["filesPerSecond"] or 0.0, completed.get("durationMs"),
                 completed.get("added"), completed.get("updated"), completed.get("unchanged"), completed.get("failed"),
                 completed.get("restored"), completed.get("offline"), completed.get("missing"), completed.get("skipped")))
        return summary
    finally:
        s.shutdown()


# ---------------------------------------------------------------------------
# Environment info
# ---------------------------------------------------------------------------
def gather_machine_info() -> dict:
    info: dict = {
        "platform": platform.platform(),
        "system": platform.system(),
        "release": platform.release(),
        "version": platform.version(),
        "machine": platform.machine(),
        "processor": platform.processor(),
        "pythonVersion": platform.python_version(),
        "pythonExecutable": sys.executable,
        "logicalCpuCount": os.cpu_count(),
    }
    wmi = ps_json(
        "$ci = Get-CimInstance Win32_Processor | Select-Object -First 1; "
        "$os = Get-CimInstance Win32_OperatingSystem; $cs = Get-CimInstance Win32_ComputerSystem; "
        "[pscustomobject]@{cpuName=$ci.Name; cpuCores=$ci.NumberOfCores; cpuLogical=$ci.NumberOfLogicalProcessors; "
        "cpuMaxClockMHz=$ci.MaxClockSpeed; osCaption=$os.Caption; osVersion=$os.Version; osBuild=$os.BuildNumber; "
        "totalVisibleMemoryKB=[int64]$os.TotalVisibleMemorySize; freePhysicalMemoryKB=[int64]$os.FreePhysicalMemory; "
        "manufacturer=$cs.Manufacturer; model=$cs.Model; totalPhysicalMemoryBytes=[int64]$cs.TotalPhysicalMemory} | ConvertTo-Json -Compress"
    )
    if wmi:
        info["wmi"] = wmi
        if wmi.get("totalPhysicalMemoryBytes"):
            info["totalPhysicalMemoryGiB"] = round(wmi["totalPhysicalMemoryBytes"] / (1024.0 ** 3), 2)
        if wmi.get("totalVisibleMemoryKB"):
            info["totalVisibleMemoryGiB"] = round(wmi["totalVisibleMemoryKB"] / (1024.0 ** 2), 2)
    # rustc version (PATH or the project's portable toolchain)
    rustc = shutil.which("rustc")
    if not rustc:
        cand = Path(r"D:\DevTools\rust\cargo\bin\rustc.exe")
        if cand.is_file():
            rustc = str(cand)
    if rustc:
        try:
            p = run_capture([rustc, "--version"], timeout=10.0)
            info["rustc"] = p.stdout.decode("utf-8", "replace").strip()
        except Exception:
            pass
    try:
        p = run_capture(["git", "rev-parse", "HEAD"], timeout=10.0, cwd=ROOT)
        if p.returncode == 0:
            info["gitHead"] = p.stdout.decode("utf-8", "replace").strip()
        q = run_capture(["git", "status", "--porcelain"], timeout=10.0, cwd=ROOT)
        if q.returncode == 0:
            lines = [l for l in q.stdout.decode("utf-8", "replace").splitlines() if l.strip()]
            info["gitWorkingTreeDirtyEntries"] = len(lines)
    except Exception:
        pass
    return info


def gather_binaries(bin_dir: Path) -> dict:
    result: dict = {}
    for name in ("aero-daemon.exe", "aero.exe", "aero-audio-probe.exe"):
        p = bin_dir / name
        if not p.is_file():
            result[name] = {"present": False, "path": str(p)}
            continue
        st = p.stat()
        result[name] = {
            "present": True,
            "path": str(p),
            "bytes": st.st_size,
            "mib": round(mib(st.st_size), 3),
            "sha256": sha256_file(p),
            "modifiedLocal": datetime.fromtimestamp(st.st_mtime).astimezone().isoformat(timespec="seconds"),
        }
    return result


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------
def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Aero Music Round 1 release benchmark harness (stdlib only).")
    ap.add_argument("--bin-dir", default=str(DEFAULT_BIN_DIR))
    ap.add_argument("--cold-runs", type=int, default=10)
    ap.add_argument("--warm-runs", type=int, default=10)
    ap.add_argument("--idle-seconds", type=float, default=15.0)
    ap.add_argument("--play-seconds", type=float, default=15.0)
    ap.add_argument("--settle-seconds", type=float, default=1.0)
    ap.add_argument("--scan-files", type=int, default=200)
    ap.add_argument("--startup-timeout", type=float, default=15.0, help="seconds allowed for one daemon cold start + ping")
    ap.add_argument("--scan-timeout", type=float, default=120.0)
    ap.add_argument("--json", default=None, help="write raw results JSON to this path")
    ap.add_argument("--skip-scan", action="store_true")
    ap.add_argument("--skip-play", action="store_true")
    ap.add_argument("--skip-warm", action="store_true")
    ap.add_argument("--keep-temp", action="store_true")
    args = ap.parse_args(argv)

    bin_dir = Path(args.bin_dir)
    if not bin_dir.is_absolute():
        bin_dir = (ROOT / bin_dir).resolve()
    daemon = bin_dir / "aero-daemon.exe"
    t_start = time.perf_counter()
    started_local = datetime.now().astimezone()
    machine = gather_machine_info()
    binaries = gather_binaries(bin_dir)
    print("Aero Music benchmark — %s" % started_local.isoformat(timespec="seconds"))
    print("  bin dir: %s" % bin_dir)
    for name, b in binaries.items():
        print("  binary %-22s %s" % (name, ("%d bytes (%.2f MiB)" % (b["bytes"], b["mib"])) if b.get("present") else "MISSING"))
    if not daemon.is_file():
        print("ERROR: aero-daemon.exe not found in %s (build release binaries first: "
              "pwsh -NoProfile -File scripts/cargo.ps1 \"build --release -p aero-daemon -p aero-cli -p aero-audio\")" % bin_dir, file=sys.stderr)
        return 2
    if args.cold_runs < 1 or args.warm_runs < 1:
        print("ERROR: --cold-runs/--warm-runs must be >= 1", file=sys.stderr)
        return 2

    stamp = "%s-%d" % (datetime.now().strftime("%Y%m%d-%H%M%S"), os.getpid())
    bench_root = ROOT / ".tmp" / ("bench-" + stamp)
    bench_root.mkdir(parents=True, exist_ok=False)
    result: dict = {
        "schemaVersion": 1,
        "tool": "scripts/bench.py",
        "startedAtLocal": started_local.isoformat(timespec="seconds"),
        "settings": {
            "binDir": str(bin_dir), "coldRuns": args.cold_runs, "warmRuns": args.warm_runs,
            "idleSeconds": args.idle_seconds, "playSeconds": args.play_seconds, "settleSeconds": args.settle_seconds,
            "scanFiles": args.scan_files, "skipScan": args.skip_scan, "skipPlay": args.skip_play,
            "startupTimeoutSeconds": args.startup_timeout,
        },
        "machine": machine,
        "binaries": binaries,
    }
    ok = True
    try:
        print("\n[1/3] cold start (fresh data dir each run)")
        cold, _ = phase_cold_start(daemon, bench_root, args.cold_runs, args.startup_timeout)
        result["coldStart"] = cold
        print("  => cold start ms: min %.2f | p50 %.2f | p95 %.2f | max %.2f | mean %.2f" % (cold["minMs"], cold["p50Ms"], cold["p95Ms"], cold["maxMs"], cold["meanMs"]))
        if not args.skip_warm:
            print("\n[1b] warm restart (existing data dir)")
            result["warmRestart"] = phase_warm_restart(daemon, bench_root, args.warm_runs, args.startup_timeout)
            w = result["warmRestart"]
            print("  => warm restart ms: min %.2f | p50 %.2f | p95 %.2f | max %.2f | mean %.2f" % (w["minMs"], w["p50Ms"], w["p95Ms"], w["maxMs"], w["meanMs"]))

        print("\n[2/3] idle + playing windows")
        idle, playing = phase_idle_and_playing(daemon, bench_root, args.idle_seconds,
                                               (0.0 if args.skip_play else args.play_seconds), args.settle_seconds)
        result["idle"] = idle
        result["playing"] = playing
        if not playing.get("skipped") and not playing.get("playingVerified"):
            ok = False

        if args.skip_scan:
            print("\n[3/3] scan skipped")
            result["scan"] = {"skipped": True}
        else:
            print("\n[3/3] scan throughput (%d generated copies in .tmp)" % args.scan_files)
            result["scan"] = phase_scan(daemon, bench_root, args.scan_files, args.scan_timeout)
    except Exception as e:
        ok = False
        result["error"] = "%s: %s" % (type(e).__name__, e)
        print("\nERROR: %s" % result["error"], file=sys.stderr)
        raise
    finally:
        removed = False
        if not args.keep_temp:
            target = bench_root.resolve()
            tmp_root = (ROOT / ".tmp").resolve()
            if tmp_root in target.parents and target.name.startswith("bench-"):
                shutil.rmtree(target, ignore_errors=True)
                removed = not target.exists()
        result["cleanup"] = {"benchRoot": str(bench_root), "tempRemoved": removed, "kept": bool(args.keep_temp)}
        result["totalWallSeconds"] = round(time.perf_counter() - t_start, 2)
        result["finishedAtLocal"] = datetime.now().astimezone().isoformat(timespec="seconds")
        result["ok"] = ok
        raw_path = None
        if args.json:
            raw_path = Path(args.json)
            if not raw_path.is_absolute():
                raw_path = ROOT / raw_path
            raw_path.parent.mkdir(parents=True, exist_ok=True)
            raw_path.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    print("\n=== summary ===")
    if "coldStart" in result:
        c = result["coldStart"]
        print("cold start daemon->ping (ms): n=%d min=%.2f p50=%.2f p95=%.2f max=%.2f" % (c["runs"], c["minMs"], c["p50Ms"], c["p95Ms"], c["maxMs"]))
    if "warmRestart" in result:
        w = result["warmRestart"]
        print("warm restart (ms):           n=%d min=%.2f p50=%.2f p95=%.2f max=%.2f" % (w["runs"], w["minMs"], w["p50Ms"], w["p95Ms"], w["maxMs"]))
    if "idle" in result:
        i = result["idle"]
        print("idle %.1fs: CPU %.1f ms = %.3f%% of one core; WS avg %.2f / max %.2f / peak %.2f MiB" % (
            args.idle_seconds, i["cpuTimeDeltaMs"], i["avgCpuPercentOfOneCore"] or 0.0,
            i["workingSet"]["avgMiB"], i["workingSet"]["maxMiB"], i["workingSet"]["peakMiB"]))
    if result.get("playing") and not result["playing"].get("skipped"):
        p = result["playing"]
        print("playing %.1fs: CPU %.1f ms = %.3f%% of one core; WS avg %.2f / max %.2f / peak %.2f MiB; position %s -> %s ms; verified=%s" % (
            args.play_seconds, p["window"]["cpuTimeDeltaMs"], p["window"]["avgCpuPercentOfOneCore"] or 0.0,
            p["window"]["workingSet"]["avgMiB"], p["window"]["workingSet"]["maxMiB"], p["window"]["workingSet"]["peakMiB"],
            p["positionStartMs"], p["positionEndMs"], p["playingVerified"]))
    if result.get("scan") and not result["scan"].get("skipped"):
        sc = result["scan"]
        print("scan %d files: %.1f ms wall = %.1f files/s; added=%s failed=%s" % (sc["fileCount"], sc["wallMs"], sc["filesPerSecond"] or 0.0, sc["summary"].get("added"), sc["summary"].get("failed")))
    for name, b in binaries.items():
        if b.get("present"):
            print("binary %-22s %d bytes (%.2f MiB)" % (name, b["bytes"], b["mib"]))
    print("total wall: %.1fs; temp %s" % (result["totalWallSeconds"], "removed" if result["cleanup"]["tempRemoved"] else ("kept at " + str(bench_root) if args.keep_temp else "NOT removed")))
    if raw_path:
        print("raw JSON: %s" % raw_path)
    return 0 if ok else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except DaemonError as e:
        print("benchmark failed: %s" % e, file=sys.stderr)
        sys.exit(1)
