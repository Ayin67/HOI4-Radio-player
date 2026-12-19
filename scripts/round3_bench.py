#!/usr/bin/env python3
"""Round-3 release measurements driven over the REAL daemon TCP protocol.

Usage (repo root, bundled CPython 3.x, stdlib only):
  python scripts/round3_bench.py --parts startup,online,scan,soak --out docs/evidence/round3/release-daemon-bench.json

What is measured (no mocked responses, no artificial sleeps in the backend):
  * startup      spawn -> authenticated app.ping ready, on fresh (cold) and existing (hot) data dirs,
                 plus a populated 50k library whose hot-index snapshot is loaded;
  * online       real HTTPS aggregate search against Audius / Deezer / iTunes public APIs:
                 cold per-source latency, then 50 repeated identical queries served from the bounded cache;
  * scan         first full scan of 1000 real audio files vs unchanged incremental rescans;
  * soak         idle CPU / working-set samples of the release daemon and graceful shutdown cleanup.
"""
import argparse, ctypes, json, os, queue, shutil, socket, statistics, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DAEMON = ROOT / "target" / "release" / "aero-daemon.exe"
WORK = ROOT / ".tmp" / "round3-bench"
FIXTURES = ROOT / "tests" / "fixtures" / "audio"

def now_ms():
    return int(time.time() * 1000)

def pct(values, p):
    if not values:
        return 0.0
    s = sorted(values)
    idx = int(-(-len(s) * p // 1)) - 1  # ceil(n*p)-1
    return round(s[min(max(idx, 0), len(s) - 1)], 3)

def summarize(values):
    if not values:
        return {"n": 0}
    v = [float(x) for x in values]
    return {"n": len(v), "p50Ms": pct(v, 0.50), "p90Ms": pct(v, 0.90), "p95Ms": pct(v, 0.95), "maxMs": round(max(v), 3),
            "meanMs": round(statistics.fmean(v), 3), "rawMs": [round(x, 3) for x in v]}

class Daemon:
    def __init__(self, data_dir, exe=DAEMON, env_extra=None):
        self.data_dir = Path(data_dir)
        self.data_dir.mkdir(parents=True, exist_ok=True)
        runtime = self.data_dir / "runtime.json"
        if runtime.exists():
            runtime.unlink()
        env = dict(os.environ)
        env.pop("AERO_EVIDENCE_OUT", None)
        if env_extra:
            env.update(env_extra)
        self.spawn_t = time.perf_counter()
        self.err_log = open(self.data_dir / "daemon-stderr.log", "ab")
        self.proc = subprocess.Popen([str(exe), "--transport", "tcp", "--port", "0", "--data-dir", str(self.data_dir)],
                                     stdout=subprocess.DEVNULL, stderr=self.err_log, env=env)
        info = None
        deadline = time.time() + 20
        while time.time() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError(f"daemon exited early rc={self.proc.returncode}: {(self.data_dir / 'daemon-stderr.log').read_text(errors='replace')[-800:]}")
            try:
                j = json.loads(runtime.read_text(encoding="utf-8"))
                if j.get("pid") == self.proc.pid:
                    info = j
                    break
            except Exception:
                pass
            time.sleep(0.002)
        if not info:
            raise RuntimeError("runtime.json did not appear")
        self.port, self.token = info["port"], info["token"]
        self.sock = socket.create_connection(("127.0.0.1", self.port), timeout=15)
        self.sock.settimeout(None)  # reader thread blocks indefinitely; request timeouts are enforced by the queue wait
        self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.q = queue.Queue()
        self.backlog = []
        self.next_id = 0
        self.reader = threading.Thread(target=self._reader, daemon=True)
        self.reader.start()
        self._write({"id": "auth", "method": "session.authenticate", "params": {"token": self.token}})
        r = self._wait_response("auth", 10)
        if not r.get("ok"):
            raise RuntimeError(f"authentication failed: {r}")
        self.ready_t = time.perf_counter()
        self.spawn_to_ready_ms = (self.ready_t - self.spawn_t) * 1000.0

    def _write(self, obj):
        self.sock.sendall((json.dumps(obj, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8"))

    def _reader(self):
        buf = b""
        try:
            while True:
                chunk = self.sock.recv(65536)
                if not chunk:
                    break
                buf += chunk
                while b"\n" in buf:
                    line, buf = buf.split(b"\n", 1)
                    if not line.strip():
                        continue
                    t = time.perf_counter()
                    try:
                        obj = json.loads(line.decode("utf-8"))
                    except Exception:
                        continue
                    self.q.put((t, obj))
        except Exception:
            pass
        self.q.put((time.perf_counter(), {"_eof": True}))

    def _wait_response(self, rid, timeout):
        end = time.perf_counter() + timeout
        while True:
            remain = end - time.perf_counter()
            if remain <= 0:
                raise TimeoutError(f"no response for request {rid}")
            t, obj = self.q.get(timeout=remain)
            if "_eof" in obj:
                raise ConnectionError(f"daemon closed connection before responding to request {rid}")
            if obj.get("id") == rid:
                return obj
            if "event" in obj:
                self.backlog.append((t, obj))

    def request(self, method, params=None, timeout=30):
        self.next_id += 1
        rid = self.next_id
        t0 = time.perf_counter()
        self._write({"id": rid, "method": method, "params": params or {}})
        r = self._wait_response(rid, timeout)
        return r, t0, time.perf_counter()

    def ok(self, method, params=None, timeout=30):
        r, t0, t1 = self.request(method, params, timeout)
        if not r.get("ok"):
            raise RuntimeError(f"{method} failed: {r.get('error')}")
        return r["result"], t0, t1

    def drain_until(self, pred, timeout=30):
        """Collect events (with reader timestamps) until pred(event-obj) is true."""
        out = []
        # events that arrived while waiting for a response were stashed in order
        backlog, self.backlog = self.backlog, []
        for t, obj in backlog:
            if "event" in obj:
                out.append((t, obj))
                if pred(obj):
                    return out
        end = time.perf_counter() + timeout
        while True:
            remain = end - time.perf_counter()
            if remain <= 0:
                raise TimeoutError("event wait timeout")
            t, obj = self.q.get(timeout=remain)
            if "_eof" in obj:
                raise RuntimeError("daemon connection closed")
            if "event" in obj:
                out.append((t, obj))
                if pred(obj):
                    return out

    def shutdown(self, timeout=10):
        t0 = time.perf_counter()
        try:
            r, _, _ = self.request("app.shutdown", {}, timeout=timeout)
        except Exception as e:
            r = {"ok": False, "error": str(e)}
        try:
            rc = self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            self.proc.kill(); rc = self.proc.wait(timeout=5)
        t_exit = time.perf_counter()
        try:
            self.sock.close()
        except Exception:
            pass
        self.err_log.close()
        return {"shutdownOk": bool(r.get("ok")), "shutdownReply": r.get("result") if r.get("ok") else r.get("error", r.get("_raw")), "exitCode": rc, "exitMs": round((t_exit - t0) * 1000.0, 3),
                "runtimeJsonRemoved": not (self.data_dir / "runtime.json").exists(), "processGone": self.proc.poll() is not None}

def part_startup():
    out = {}
    # ---- cold: brand-new empty data directory each run ----
    cold = []
    for i in range(7):
        d = WORK / f"startup-cold-{i}"
        if d.exists(): shutil.rmtree(d)
        dm = Daemon(d)
        cold.append(dm.spawn_to_ready_ms)
        sd = dm.shutdown()
        assert sd["runtimeJsonRemoved"] and sd["processGone"], sd
        shutil.rmtree(d, ignore_errors=True)
    out["coldEmptyDataDir"] = {"note": "spawn process -> runtime.json discovery -> TCP connect -> session.authenticate + app-ready; includes SQLite schema creation/migrations, source hub, audio engine, snapshot build for empty library", **summarize(cold), "targetColdMs": 4000, "meetsTarget": pct(cold, 0.95) <= 4000}
    # ---- hot: existing data dir (warm SQLite/snapshot, new process each time) ----
    d = WORK / "startup-hot"
    if d.exists(): shutil.rmtree(d)
    dm = Daemon(d); dm.shutdown(); dm = None
    hot = []
    for i in range(7):
        dm = Daemon(d)
        hot.append(dm.spawn_to_ready_ms)
        sd = dm.shutdown()
        assert sd["runtimeJsonRemoved"] and sd["processGone"], sd
    out["hotExistingDataDir"] = {"note": "same existing data dir, fresh process each run", **summarize(hot), "targetHotMs": 1500, "meetsTarget": pct(hot, 0.95) <= 1500}
    shutil.rmtree(d, ignore_errors=True)
    # ---- populated 50k library with persisted snapshot ----
    big = ROOT / ".tmp" / "r3-50k"
    if (big / "aero.sqlite").exists() and (big / "search.snapshot").exists():
        vals = []; first_search = []
        for i in range(5):
            dm = Daemon(big)
            vals.append(dm.spawn_to_ready_ms)
            r, t0, t1 = dm.request("search.query", {"query": "陈默", "limit": 50}, timeout=15)
            assert r.get("ok"), r
            first_search.append((t1 - t0) * 1000.0)
            sd = dm.shutdown()
            assert sd["runtimeJsonRemoved"] and sd["processGone"], sd
        out["populated50k"] = {"note": "real populated 50k-track library with valid hot-index snapshot; spawn->ready and first search.query RTT", "ready": summarize(vals), "firstSearchRtt": summarize(first_search), "targetColdMs": 4000, "meetsTarget": pct(vals, 0.95) <= 4000}
    return out

def part_online():
    d = WORK / "online-data"
    if d.exists(): shutil.rmtree(d)
    dm = Daemon(d, env_extra={"AERO_REQUEST_TIMEOUT_MS": "12000"})
    cfg, _, _ = dm.ok("sources.config.get")
    sources = ["audius", "deezer", "itunes"]
    params = {"query": "love", "limit": 5, "remoteLimit": 3, "sources": sources, "timeoutMs": 12000}
    out = {"note": "REAL public HTTPS APIs through the release daemon. Warm rounds reuse identical responses from the bounded in-memory LRU/TTL cache; no latency is injected anywhere.", "sources": sources, "transport": cfg.get("transport"), "cacheConfig": {k: cfg.get(k) for k in ["onlineEnabled", "effectiveOnline", "cacheTtlMs", "cacheMaxEntries", "requestTimeoutMs"]}}
    # cold
    resp, t0, t_resp = dm.ok("search.aggregate", params)
    rid = resp["requestId"]
    cold_first = {}
    events = dm.drain_until(lambda e: e.get("event") == "search.remote.done" and e["data"]["requestId"] == rid, timeout=40)
    cold_sources = {}
    for t, e in events:
        if e["event"] == "search.remote.results" and e["data"]["requestId"] == rid:
            sid = e["data"]["sourceId"]
            cold_first[sid] = (t - t0) * 1000.0
            cold_sources[sid] = {"status": "ok", "items": len(e["data"]["items"]), "fromCache": e["data"]["fromCache"], "upstreamMs": e["data"]["upstreamMs"], "firstBatchMs": round(cold_first[sid], 3), "firstTitle": (e["data"]["items"] or [{}])[0].get("title")}
        if e["event"] == "search.remote.error" and e["data"]["requestId"] == rid:
            sid = e["data"]["sourceId"]
            cold_first[sid] = (t - t0) * 1000.0
            cold_sources[sid] = {"status": "error", "error": e["data"]["error"], "firstBatchMs": round(cold_first[sid], 3)}
    out["coldQuery"] = {"query": params["query"], "localDispatchMs": round((t_resp - t0) * 1000.0, 3), "localTookMs": resp.get("localTookMs"), "sources": cold_sources, "doneWallMs": round((events[-1][0] - t0) * 1000.0, 3)}
    out["coldSourceLatencyMs"] = {k: round(v, 3) for k, v in cold_first.items()}
    # warm rounds
    lat = []; all_cached = 0; per_round = []
    for i in range(50):
        q = "love" if i % 2 == 0 else "  LOVE  "
        r, t0, _ = dm.ok("search.aggregate", {"query": q, "limit": 5, "remoteLimit": 3, "sources": sources, "timeoutMs": 12000})
        rid = r["requestId"]
        evs = dm.drain_until(lambda e: e.get("event") == "search.remote.done" and e["data"]["requestId"] == rid, timeout=10)
        batch = []
        cached = 0; network = 0
        for t, e in evs:
            if e["event"] == "search.remote.results" and e["data"]["requestId"] == rid:
                batch.append((t - t0) * 1000.0)
                if e["data"]["fromCache"]:
                    cached += 1
                else:
                    network += 1
        first = min(batch) if batch else (evs[0][0] - t0) * 1000.0
        lat.append(first)
        if cached == len(sources) and network == 0:
            all_cached += 1
        per_round.append({"query": q.strip(), "firstBatchMs": round(first, 3), "cachedSources": cached})
    stats, _, _ = dm.ok("search.cache.stats")
    out["repeatedQueryCache"] = {"rounds": len(lat), "queries": ["love", "  LOVE  "], "allThreeSourcesFromCacheRounds": all_cached,
                                 "firstBatchMs": summarize(lat), "targetFirstBatchP95Ms": 50, "meetsTarget": pct(lat, 0.95) <= 50.0,
                                 "cacheStats": stats, "definition": "time from sending the repeated search.aggregate frame to the first streamed search.remote.results event for that request (includes local search + daemon tick delivery)"}
    # Prove stale/unbounded protection for distinct queries: 24 distinct real queries would hit network; skip (already fault-injected). Report live stats after warm set only.
    sd = dm.shutdown()
    out["shutdown"] = sd
    shutil.rmtree(d, ignore_errors=True)
    return out

def part_scan():
    # 1000 real audio files (copies of a real synthetic fixture; content read-only).
    corpus = WORK / "scan-corpus"
    src = FIXTURES / "sample_mp3.mp3"
    if not corpus.exists() or len(list(corpus.glob("*.mp3"))) != 1000:
        if corpus.exists(): shutil.rmtree(corpus)
        corpus.mkdir(parents=True)
        data = src.read_bytes()
        for i in range(1000):
            (corpus / f"track_{i:04d}.mp3").write_bytes(data)
    d = WORK / "scan-data"
    if d.exists(): shutil.rmtree(d)
    dm = Daemon(d)
    out = {"note": "REAL release daemon scanning 1000 copied audio files on local disk (NTFS). First run is a full parse; incremental runs are ordinary library.scan with unchanged files.", "files": 1000, "corpusBytes": sum(p.stat().st_size for p in corpus.glob("*.mp3"))}
    dm.ok("library.addRoot", {"path": str(corpus)})
    def scan_once(full, label):
        t0 = time.perf_counter()
        r, _, t_dispatch = dm.ok("library.scan", {"full": full})
        job = r["jobId"]
        end = time.perf_counter() + 120
        while True:
            s, _, _ = dm.ok("library.scanStatus")
            if not s.get("running") and s.get("lastSummary"):
                break
            if time.perf_counter() > end: raise TimeoutError("scan timeout")
            time.sleep(0.01)
        # drain scan.completed if present but not required
        summ = s["lastSummary"]
        wall = (time.perf_counter() - t0) * 1000.0
        return {"label": label, "jobId": job, "full": full, "summaryDurationMs": summ["durationMs"], "wallMs": round(wall, 3), "totalFiles": summ["totalFiles"], "added": summ["added"], "updated": summ["updated"], "unchanged": summ["unchanged"], "failed": summ["failed"], "coversExtracted": summ["coversExtracted"], "state": summ["state"]}
    runs = []
    runs.append(scan_once(True, "firstFull"))
    for i in range(4):
        runs.append(scan_once(False, f"incrementalUnchanged-{i+1}"))
    runs.append(scan_once(True, "fullAgainWarm"))
    first = runs[0]; incs = [r for r in runs if r["label"].startswith("incremental")]
    med_inc = statistics.median([r["summaryDurationMs"] for r in incs])
    reduction = (1.0 - med_inc / first["summaryDurationMs"]) * 100.0 if first["summaryDurationMs"] else 0.0
    out["runs"] = runs
    out["firstFullMs"] = first["summaryDurationMs"]
    out["incrementalMedianMs"] = med_inc
    out["reductionPercent"] = round(reduction, 2)
    out["targetReductionPercent"] = 50
    out["meetsTarget"] = reduction >= 50.0
    out["unchangedAllFiles"] = all(r["unchanged"] == 1000 and r["added"] == 0 and r["updated"] == 0 and r["failed"] == 0 for r in incs)
    st, _, _ = dm.ok("library.getStats")
    out["libraryTracksAfter"] = st.get("tracks")
    out["shutdown"] = dm.shutdown()
    shutil.rmtree(d, ignore_errors=True)
    return out

# ---- Windows process sampling ----
class FILETIME(ctypes.Structure):
    _fields_ = [("lo", ctypes.c_uint32), ("hi", ctypes.c_uint32)]
class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
    _fields_ = [("cb", ctypes.c_uint32), ("PageFaultCount", ctypes.c_uint32),
                ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
                ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
                ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t)]
k32 = ctypes.windll.kernel32
psapi = ctypes.windll.psapi

def proc_cpu_seconds(pid):
    h = k32.OpenProcess(0x1000, False, int(pid))
    if not h: return None
    try:
        c, e, k, u = FILETIME(), FILETIME(), FILETIME(), FILETIME()
        ok = k32.GetProcessTimes(h, ctypes.byref(c), ctypes.byref(e), ctypes.byref(k), ctypes.byref(u))
        if not ok: return None
        return (((k.hi << 32) | k.lo) + ((u.hi << 32) | u.lo)) / 1e7
    finally:
        k32.CloseHandle(h)

def proc_mem(pid):
    h = k32.OpenProcess(0x1000 | 0x10, False, int(pid))
    if not h: return None
    try:
        pmc = PROCESS_MEMORY_COUNTERS(); pmc.cb = ctypes.sizeof(pmc)
        if not psapi.GetProcessMemoryInfo(h, ctypes.byref(pmc), pmc.cb): return None
        return {"workingSetBytes": int(pmc.WorkingSetSize), "peakWorkingSetBytes": int(pmc.PeakWorkingSetSize), "privateBytes": int(pmc.PagefileUsage)}
    finally:
        k32.CloseHandle(h)

def part_soak(seconds=20):
    d = WORK / "soak-data"
    if d.exists(): shutil.rmtree(d)
    dm = Daemon(d)
    pid = dm.proc.pid
    # Touch the service once with a normal read-only capability query so it is fully initialised, then stay idle.
    dm.ok("app.getCapabilities")
    time.sleep(1.0)
    samples = []
    c0 = proc_cpu_seconds(pid); w0 = time.perf_counter()
    for i in range(int(seconds)):
        time.sleep(1.0)
        c = proc_cpu_seconds(pid); m = proc_mem(pid); w = time.perf_counter()
        samples.append({"tSec": round(w - w0, 3), "cpuSeconds": round(c - c0, 5), "workingSetBytes": m["workingSetBytes"], "privateBytes": m["privateBytes"], "peakWorkingSetBytes": m["peakWorkingSetBytes"]})
    wall = time.perf_counter() - w0
    cpu_total = proc_cpu_seconds(pid) - c0
    ws = [s["workingSetBytes"] for s in samples]
    out = {"note": "HONEST SCOPE: short idle soak (~%ds) on a fresh release daemon after one read-only request; not an hour-scale soak. CPU sampled from GetProcessTimes, memory from GetProcessMemoryInfo." % seconds, "durationSec": round(wall, 3), "samples": samples,
           "avgSingleCorePercent": round(cpu_total / wall * 100.0, 4), "targetAvgSingleCorePercent": 1.0, "meetsCpuTarget": cpu_total / wall * 100.0 <= 1.0,
           "workingSetStartBytes": ws[0], "workingSetEndBytes": ws[-1], "workingSetMinBytes": min(ws), "workingSetMaxBytes": max(ws), "workingSetDeltaBytes": ws[-1] - ws[0],
           "workingSetPctChange": round((ws[-1] - ws[0]) / ws[0] * 100.0, 3),
           "monotonicIncreaseEverySample": all(b >= a for a, b in zip(ws, ws[1:])), "gpu": "backend performs zero GPU work (no GPU APIs, no rendering) — architectural fact, not hardware-counter metered"}
    out["shutdown"] = dm.shutdown()
    out["walShmLeftAfterExit"] = sorted([p.name for p in d.glob("aero.sqlite*")])
    out["orphanProcess"] = dm.proc.poll() is None
    time.sleep(0.2)
    shutil.rmtree(d, ignore_errors=True)
    return out

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--parts", default="startup,online,scan,soak")
    ap.add_argument("--out", default=str(ROOT / "docs" / "evidence" / "round3" / "release-daemon-bench.json"))
    ap.add_argument("--soak-seconds", type=int, default=20)
    a = ap.parse_args()
    WORK.mkdir(parents=True, exist_ok=True)
    report = {"schema": "aero-round3-release-bench/v1", "generatedAtMs": now_ms(), "daemon": str(DAEMON.relative_to(ROOT)), "daemonBytes": DAEMON.stat().st_size, "python": sys.version.split()[0]}
    for part in [p.strip() for p in a.parts.split(",") if p.strip()]:
        print(f"[round3_bench] {part} ...", flush=True)
        t0 = time.perf_counter()
        if part == "startup": report["startup"] = part_startup()
        elif part == "online": report["online"] = part_online()
        elif part == "scan": report["scan"] = part_scan()
        elif part == "soak": report["soak"] = part_soak(a.soak_seconds)
        else: raise SystemExit(f"unknown part {part}")
        print(f"[round3_bench] {part} done in {time.perf_counter()-t0:.1f}s", flush=True)
        # write incrementally so partial evidence survives failures
        out = Path(a.out); out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    return 0

if __name__ == "__main__":
    sys.exit(main())
