//! Integration tests for the `aero-daemon` transport.
//!
//! Exercises both transports (stdio and token-authenticated TCP loopback) by
//! spawning the real binary via `CARGO_BIN_EXE_aero-daemon` and speaking JSONL.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crossbeam_channel::{unbounded, Receiver};

/// Reads newline-delimited frames from a child stdout or socket on a background
/// thread, so tests can use a bounded `recv` timeout instead of blocking forever.
struct LineReader {
    rx: Receiver<String>,
    _handle: Option<std::thread::JoinHandle<()>>,
}

impl LineReader {
    fn new<R: BufRead + Send + 'static>(r: R) -> Self {
        let (tx, rx) = unbounded();
        let handle = std::thread::spawn(move || {
            let mut r = r;
            let mut line = String::new();
            loop {
                line.clear();
                match r.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if tx.send(line.clone()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        LineReader { rx, _handle: Some(handle) }
    }

    fn recv(&self, timeout: Duration) -> Option<String> {
        self.rx.recv_timeout(timeout).ok()
    }
}

struct TestDir(PathBuf);

impl TestDir {
    fn new(tag: &str) -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let mut d = std::env::temp_dir();
        d.push(format!("aero-daemon-{tag}-{}-{nonce}", std::process::id()));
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

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn daemon_bin() -> &'static str {
    env!("CARGO_BIN_EXE_aero-daemon")
}

fn send_line<W: Write>(w: &mut W, line: &str) {
    writeln!(w, "{line}").unwrap();
    w.flush().unwrap();
}

fn read_until_id(lr: &LineReader, id: &str) -> Value {
    loop {
        let line = lr
            .recv(Duration::from_secs(5))
            .expect("timeout waiting for daemon response");
        let v: Value = serde_json::from_str(line.trim()).expect("invalid JSON from daemon");
        if v.get("event").is_some() {
            continue;
        }
        if v.get("id").and_then(|i| i.as_str()) == Some(id) {
            return v;
        }
    }
}

fn read_until_predicate(lr: &LineReader, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or(Duration::from_millis(10));
        let line = lr
            .recv(remaining)
            .expect("timeout waiting for daemon frame");
        let v: Value = serde_json::from_str(line.trim()).expect("invalid JSON from daemon");
        if pred(&v) {
            return v;
        }
    }
}

fn wait_exit(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "daemon exited with failure: {status}");
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn stdio_transport_roundtrip() {
    let dir = TestDir::new("stdio");
    let mut child = Command::new(daemon_bin())
        .args(["--data-dir", dir.path().to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut child = ChildGuard(child);
    let mut stdin = child.0.stdin.take().unwrap();
    let stdout = child.0.stdout.take().unwrap();
    let lr = LineReader::new(BufReader::new(stdout));

    // ping
    send_line(&mut stdin, r#"{"id":"1","method":"app.ping","params":{}}"#);
    let r = read_until_id(&lr, "1");
    assert_eq!(r["ok"], true);
    assert_eq!(r["result"]["pong"], true);

    // getCapabilities
    send_line(&mut stdin, r#"{"id":"2","method":"app.getCapabilities","params":{}}"#);
    let r = read_until_id(&lr, "2");
    assert_eq!(r["result"]["apiVersion"], "3.0");
    assert_eq!(r["result"]["audio"]["sharedMode"], true);

    // getState
    send_line(&mut stdin, r#"{"id":"3","method":"app.getState","params":{}}"#);
    let r = read_until_id(&lr, "3");
    assert_eq!(r["ok"], true);
    assert!(r["result"]["playback"].is_object());

    // unknown method
    send_line(&mut stdin, r#"{"id":"4","method":"no.such.method","params":{}}"#);
    let r = read_until_id(&lr, "4");
    assert_eq!(r["ok"], false);
    assert_eq!(r["error"]["code"], "method_not_found");

    // numeric id is echoed verbatim
    send_line(&mut stdin, r#"{"id":7,"method":"app.ping","params":{}}"#);
    let r = read_until_predicate(&lr, |v| v.get("id").and_then(|i| i.as_i64()) == Some(7));
    assert_eq!(r["ok"], true);
    assert_eq!(r["id"], json!(7));

    // invalid JSON line → invalid_request with id null, and the connection lives on
    send_line(&mut stdin, "this is not json");
    let r = read_until_predicate(&lr, |v| {
        v.get("id").map(|i| i.is_null()) == Some(true) && v["error"]["code"] == "invalid_request"
    });
    assert_eq!(r["ok"], false);

    // session.authenticate on stdio is already-trusted
    send_line(&mut stdin, r#"{"id":"6","method":"session.authenticate","params":{}}"#);
    let r = read_until_id(&lr, "6");
    assert_eq!(r["result"]["authenticated"], true);
    assert_eq!(r["result"]["alreadyTrusted"], true);
    assert_eq!(r["result"]["protocolVersion"], "1");

    // state-changing command: settings.update dark theme → state.changed event
    send_line(
        &mut stdin,
        r#"{"id":"9","method":"settings.update","params":{"patch":{"ui":{"theme":"dark"}}}}"#,
    );
    let mut got_response = false;
    let mut found_event = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !(got_response && found_event) {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or(Duration::from_millis(10));
        let line = lr.recv(remaining).expect("timeout waiting for settings update");
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        if v.get("event").is_some() {
            if v["event"] == "state.changed"
                && v["data"]["settings"]["ui"]["theme"] == "dark"
            {
                assert!(v["seq"].as_u64().unwrap() >= 1);
                assert!(v["tsMs"].as_i64().unwrap() > 0);
                found_event = true;
            }
        } else if v.get("id").and_then(|i| i.as_str()) == Some("9") {
            assert_eq!(v["ok"], true);
            got_response = true;
        }
    }
    assert!(got_response && found_event, "state.changed with dark theme not observed");

    // app.shutdown → response then graceful exit within 3s
    send_line(&mut stdin, r#"{"id":"10","method":"app.shutdown","params":{}}"#);
    let r = read_until_id(&lr, "10");
    assert_eq!(r["result"]["shuttingDown"], true);
    assert!(wait_exit(&mut child.0, Duration::from_secs(3)), "daemon did not exit");
}

#[test]
fn tcp_transport_auth_and_events() {
    let dir = TestDir::new("tcp");
    let mut child = Command::new(daemon_bin())
        .args([
            "--data-dir",
            dir.path().to_str().unwrap(),
            "--transport",
            "tcp",
            "--port",
            "0",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut child = ChildGuard(child);

    // poll runtime.json
    let runtime_path = dir.path().join("runtime.json");
    let deadline = Instant::now() + Duration::from_secs(5);
    let runtime: Value = loop {
        if let Ok(content) = std::fs::read_to_string(&runtime_path) {
            if let Ok(v) = serde_json::from_str(&content) {
                break v;
            }
        }
        assert!(Instant::now() < deadline, "runtime.json did not appear");
        std::thread::sleep(Duration::from_millis(50));
    };
    let port = runtime["port"].as_u64().unwrap() as u16;
    let token = runtime["token"].as_str().unwrap().to_string();

    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_nodelay(true).unwrap();
    let reader = stream.try_clone().unwrap();
    let mut writer = stream;
    let lr = LineReader::new(BufReader::new(reader));

    // ping before auth → unauthenticated
    send_line(&mut writer, r#"{"id":"1","method":"app.ping","params":{}}"#);
    let r = read_until_id(&lr, "1");
    assert_eq!(r["ok"], false);
    assert_eq!(r["error"]["code"], "unauthenticated");

    // authenticate with wrong token → forbidden, stays unauthenticated
    send_line(
        &mut writer,
        r#"{"id":"2","method":"session.authenticate","params":{"token":"wrong"}}"#,
    );
    let r = read_until_id(&lr, "2");
    assert_eq!(r["ok"], false);
    assert_eq!(r["error"]["code"], "forbidden");

    // authenticate with correct token → ok
    let auth = json!({"id": "3", "method": "session.authenticate", "params": {"token": token}});
    send_line(&mut writer, &auth.to_string());
    let r = read_until_id(&lr, "3");
    assert_eq!(r["ok"], true);
    assert_eq!(r["result"]["authenticated"], true);
    assert_eq!(r["result"]["protocolVersion"], "1");

    // ping now works
    send_line(&mut writer, r#"{"id":"4","method":"app.ping","params":{}}"#);
    let r = read_until_id(&lr, "4");
    assert_eq!(r["result"]["pong"], true);

    // playback.setVolume → state.changed event with seq >= 1 and tsMs
    send_line(
        &mut writer,
        r#"{"id":"5","method":"playback.setVolume","params":{"volume":0.5}}"#,
    );
    let mut got_response = false;
    let mut found_event = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !(got_response && found_event) {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or(Duration::from_millis(10));
        let line = lr.recv(remaining).expect("timeout waiting for volume event");
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        if v.get("event").is_some() {
            if v["event"] == "state.changed" {
                assert!(v["seq"].as_u64().unwrap() >= 1);
                assert!(v["tsMs"].as_i64().unwrap() > 0);
                found_event = true;
            }
        } else if v.get("id").and_then(|i| i.as_str()) == Some("5") {
            assert_eq!(v["ok"], true);
            got_response = true;
        }
    }
    assert!(got_response && found_event, "state.changed event not observed");

    // app.shutdown → exit & runtime.json removed
    send_line(&mut writer, r#"{"id":"6","method":"app.shutdown","params":{}}"#);
    let r = read_until_id(&lr, "6");
    assert_eq!(r["result"]["shuttingDown"], true);
    assert!(wait_exit(&mut child.0, Duration::from_secs(3)), "daemon did not exit");

    // runtime.json must be removed (poll a little for the async removal)
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if !runtime_path.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(!runtime_path.exists(), "runtime.json was not removed");
}
