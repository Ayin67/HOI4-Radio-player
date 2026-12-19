//! Integration tests for the `aero` CLI.
//!
//! Spawns the real `aero` binary against an isolated `--data-dir`. The CLI
//! auto-starts a detached `aero-daemon` sibling (both binaries live in the same
//! Cargo target dir), so no daemon is started by the test directly.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

struct Output {
    ok: bool,
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_aero(dir: &Path, args: &[&str], timeout: Duration) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_aero"));
    cmd.arg("--data-dir").arg(dir).args(args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn aero");
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut s) = child.stdout.take() {
        let _ = s.read_to_string(&mut stdout);
    }
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut stderr);
    }
    let code = match &status {
        Some(s) => s.code().unwrap_or(-1),
        None => -1,
    };
    Output { ok: status.is_some(), code, stdout, stderr }
}

struct TestDir(PathBuf);

impl TestDir {
    fn new(tag: &str) -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let mut d = std::env::temp_dir();
        d.push(format!("aero-cli-{tag}-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        TestDir(d)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Best-effort daemon shutdown on test teardown (panic-safe).
struct DaemonGuard(PathBuf);

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_aero"))
            .args(["--data-dir", self.0.to_str().unwrap(), "daemon", "stop"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .output();
    }
}

fn fixture_wav() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio/tone_660_2s.wav")
        .canonicalize()
        .expect("fixture wav missing")
}

#[test]
fn cli_end_to_end() {
    let dir = TestDir::new("e2e");
    let _guard = DaemonGuard(dir.path().to_path_buf());
    let wav = fixture_wav();
    let wav_str = wav.to_str().unwrap();

    // daemon not running yet
    let out = run_aero(dir.path(), &["daemon", "status"], Duration::from_secs(10));
    assert!(out.ok && out.code == 0, "daemon status failed: {}", out.stderr);
    assert!(out.stdout.contains("未运行"), "expected 未运行, got: {}", out.stdout);

    // capabilities --json auto-starts the daemon
    let out = run_aero(dir.path(), &["capabilities", "--json"], Duration::from_secs(30));
    assert!(out.ok && out.code == 0, "capabilities failed: {}", out.stderr);
    let caps: Value = serde_json::from_str(out.stdout.trim()).expect("capabilities not JSON");
    assert_eq!(caps["apiVersion"], "3.0");
    assert_eq!(caps["audio"]["sharedMode"], true);

    // daemon status now reports running
    let out = run_aero(dir.path(), &["daemon", "status"], Duration::from_secs(10));
    assert!(out.ok && out.code == 0);
    assert!(out.stdout.contains("运行中"), "expected 运行中, got: {}", out.stdout);

    // status (human)
    let out = run_aero(dir.path(), &["status"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "status failed: {}", out.stderr);

    // play a real wav, then pause before the short track can end
    let out = run_aero(dir.path(), &["play", wav_str], Duration::from_secs(30));
    assert!(out.ok && out.code == 0, "play failed: {}", out.stderr);

    let out = run_aero(dir.path(), &["status"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0);

    let out = run_aero(dir.path(), &["pause"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "pause failed: {}", out.stderr);

    // seek is valid while paused
    let out = run_aero(dir.path(), &["seek", "0:01"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "seek failed: {}", out.stderr);

    let out = run_aero(dir.path(), &["resume"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "resume failed: {}", out.stderr);

    let out = run_aero(dir.path(), &["volume", "+10"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "volume failed: {}", out.stderr);

    let out = run_aero(dir.path(), &["mode", "repeat-one"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "mode failed: {}", out.stderr);

    let out = run_aero(dir.path(), &["queue", "--json"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "queue failed: {}", out.stderr);
    let q: Value = serde_json::from_str(out.stdout.trim()).expect("queue not JSON");
    assert!(q["items"].as_array().map(|a| !a.is_empty()).unwrap_or(false));

    let out = run_aero(dir.path(), &["remove", "0"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "remove failed: {}", out.stderr);

    let out = run_aero(dir.path(), &["undo"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "undo failed: {}", out.stderr);

    // scan a temp library dir
    let lib = dir.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::copy(&wav, lib.join("tone_660_2s.wav")).unwrap();
    let lib_str = lib.to_str().unwrap();
    let out = run_aero(dir.path(), &["scan", lib_str], Duration::from_secs(30));
    assert!(out.ok && out.code == 0, "scan failed: {}", out.stderr);

    // search should find the scanned track (title = filename)
    let out = run_aero(dir.path(), &["search", "tone"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "search failed: {}", out.stderr);

    let out = run_aero(dir.path(), &["tracks", "--limit", "5"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "tracks failed: {}", out.stderr);

    // daemon stop → stopped + runtime.json removed
    let out = run_aero(dir.path(), &["daemon", "stop"], Duration::from_secs(15));
    assert!(out.ok && out.code == 0, "daemon stop failed: {}", out.stderr);
    assert!(out.stdout.contains("已停止"), "expected 已停止, got: {}", out.stdout);

    let runtime = dir.path().join("runtime.json");
    assert!(!runtime.exists(), "runtime.json still present after stop");

    let out = run_aero(dir.path(), &["daemon", "status"], Duration::from_secs(10));
    assert!(out.ok && out.code == 0);
    assert!(out.stdout.contains("未运行"), "expected 未运行 after stop, got: {}", out.stdout);
}
