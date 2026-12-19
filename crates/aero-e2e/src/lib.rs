//! Shared helpers for end-to-end tests: isolated temp dirs, synthetic WAV
//! generation, protocol-driving helper around `AeroService`.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aero_core::{ApiError, ErrorCode};
use aero_service::{AeroService, OutgoingEvent};
use serde_json::{json, Value};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Real-audio tests take this lock so timing assertions are not disturbed by
/// other tests opening output streams concurrently.
pub static AUDIO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn audio_lock() -> std::sync::MutexGuard<'static, ()> {
    AUDIO_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

pub fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap().to_path_buf()
}

pub fn fixture(name: &str) -> PathBuf {
    workspace_root().join("tests").join("fixtures").join("audio").join(name)
}

/// Fresh isolated directory inside the system temp dir; removed on drop.
pub struct TempDir {
    pub path: PathBuf,
}

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("aero-e2e-{}-{}-{}-{}", tag, std::process::id(), now_ms(), n));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
    pub fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best effort; retry once for Windows file handles being released.
        for _ in 0..3 {
            if std::fs::remove_dir_all(&self.path).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }
}

/// Write a mono 16-bit PCM WAV of a sine tone. `freq_hz == 0.0` writes silence.
pub fn write_wav(path: &Path, freq_hz: f32, duration_ms: u32, sample_rate: u32) {
    write_wav_ex(path, freq_hz, duration_ms, sample_rate, 1, 0.4);
}

pub fn write_wav_ex(path: &Path, freq_hz: f32, duration_ms: u32, sample_rate: u32, channels: u16, amplitude: f32) {
    let frames = (sample_rate as u64 * duration_ms as u64 / 1000) as usize;
    let mut samples: Vec<i16> = Vec::with_capacity(frames * channels as usize);
    for i in 0..frames {
        let t = i as f32 / sample_rate as f32;
        let v = if freq_hz > 0.0 {
            (2.0 * std::f32::consts::PI * freq_hz * t).sin() * amplitude
        } else {
            0.0
        };
        let s = (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        for _ in 0..channels {
            samples.push(s);
        }
    }
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in &samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, out).unwrap();
}

pub fn sha256_file(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).unwrap();
    let mut h = Sha256::new();
    h.update(&bytes);
    let out = h.finalize();
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// Test driver around the real `AeroService`: returns raw JSON values and
/// also records pumped events so tests can assert on the push stream.
pub struct Harness {
    pub svc: Option<AeroService>,
    pub data_dir: PathBuf,
    pub events: Vec<OutgoingEvent>,
}

impl Harness {
    pub fn open(data_dir: &Path) -> Self {
        let svc = AeroService::open(data_dir).expect("service must open");
        Self { svc: Some(svc), data_dir: data_dir.to_path_buf(), events: Vec::new() }
    }

    pub fn svc(&self) -> &AeroService {
        self.svc.as_ref().expect("service still open")
    }

    /// Dispatch and immediately pump (like a transport would).
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, ApiError> {
        let r = self.svc().dispatch(method, params);
        let evs = self.svc().pump(now_ms());
        self.events.extend(evs);
        r
    }

    /// Dispatch and expect success.
    pub fn ok(&mut self, method: &str, params: Value) -> Value {
        self.call(method, params).unwrap_or_else(|e| panic!("{method} failed: {e}"))
    }

    /// Dispatch and expect a specific error code.
    pub fn err(&mut self, method: &str, params: Value, code: ErrorCode) -> ApiError {
        match self.call(method, params) {
            Ok(v) => panic!("{method} unexpectedly succeeded: {}", short(&v)),
            Err(e) => {
                assert_eq!(e.code, code, "{method} wrong error code: {e}");
                e
            }
        }
    }

    pub fn pump(&mut self) -> Vec<OutgoingEvent> {
        let evs = self.svc().pump(now_ms());
        self.events.extend(evs);
        self.events.clone()
    }

    pub fn state(&mut self) -> Value {
        self.ok("app.getState", json!({}))
    }

    pub fn playback(&mut self) -> Value {
        self.state()["playback"].clone()
    }

    pub fn count_events(&self, name: &str) -> usize {
        self.events.iter().filter(|e| e.name == name).count()
    }

    pub fn last_event(&self, name: &str) -> Option<&OutgoingEvent> {
        self.events.iter().rev().find(|e| e.name == name)
    }

    pub fn close(&mut self) {
        if let Some(s) = self.svc.take() {
            s.shutdown();
        }
    }

    pub fn reopen(&mut self) {
        self.close();
        self.svc = Some(AeroService::open(&self.data_dir).expect("service must reopen"));
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(s) = self.svc.take() {
            s.shutdown();
        }
    }
}

pub fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.len() > 400 {
        format!("{}…", &s[..400])
    } else {
        s
    }
}

/// Poll `playback.getState` until `pred(state)` is true or timeout elapses.
pub fn wait_state(h: &mut Harness, timeout_ms: u64, pred: impl Fn(&Value) -> bool) -> Value {
    let start = std::time::Instant::now();
    loop {
        let st = h.ok("playback.getState", json!({}));
        if pred(&st) {
            return st;
        }
        if start.elapsed().as_millis() as u64 > timeout_ms {
            panic!("timed out waiting for state predicate; last state: {}", short(&st));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Copy a fixture into `dst`, or fail with a clear message when fixtures have
/// not been generated yet.
pub fn copy_fixture(name: &str, dst: &Path) {
    let src = fixture(name);
    assert!(src.is_file(), "missing fixture {} — run tools/gen_fixtures.py", src.display());
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::copy(&src, dst).unwrap();
}
