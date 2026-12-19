//! # aero-cli
//!
//! TCP JSONL client for the `aero-daemon` transport, plus the human-readable
//! formatting helpers used by the `aero` binary. The CLI never touches the
//! service/store directly: every command is a protocol request.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use aero_service::runtime_file;

/// Parsed contents of `<data_dir>/runtime.json`.
#[derive(Debug, Clone)]
pub struct RuntimeInfo {
    pub pid: u32,
    pub port: u16,
    pub token: String,
}

/// Fatal error classification for the CLI, mapped to process exit codes.
#[derive(Debug)]
pub enum CliError {
    /// Bad usage / arguments → exit 2.
    Usage(String),
    /// Cannot connect / start the daemon → exit 2.
    Connection(String),
    /// The daemon returned an `ApiError` → exit 1.
    Protocol { code: String, message: String },
}

impl CliError {
    pub fn exit_code(&self) -> i32 {
        match self {
            CliError::Protocol { .. } => 1,
            _ => 2,
        }
    }
    pub fn report(&self) {
        match self {
            CliError::Usage(m) => eprintln!("用法错误: {m}"),
            CliError::Connection(m) => eprintln!("连接错误: {m}"),
            CliError::Protocol { code, message } => eprintln!("错误[{code}]: {message}"),
        }
    }
}

impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self {
        CliError::Connection(e.to_string())
    }
}

struct Shared {
    responses: Mutex<HashMap<String, Value>>,
    events: Mutex<VecDeque<Value>>,
    cv: Condvar,
    reader_gone: AtomicBool,
}

/// A single authenticated connection to a running daemon.
pub struct Client {
    stream: TcpStream,
    next_id: u64,
    shared: Arc<Shared>,
    _reader: Option<thread::JoinHandle<()>>,
    token: String,
}

impl Client {
    pub fn connect(port: u16, token: &str) -> Result<Self, CliError> {
        let addr = format!("127.0.0.1:{port}");
        let stream = TcpStream::connect(&addr)
            .map_err(|e| CliError::Connection(format!("connect {addr}: {e}")))?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let reader_stream = stream.try_clone()?;
        let shared = Arc::new(Shared {
            responses: Mutex::new(HashMap::new()),
            events: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            reader_gone: AtomicBool::new(false),
        });
        let reader = thread::spawn({
            let shared = shared.clone();
            move || reader_loop(reader_stream, shared)
        });
        Ok(Client {
            stream,
            next_id: 1,
            shared,
            _reader: Some(reader),
            token: token.to_string(),
        })
    }

    pub fn authenticate(&mut self) -> Result<(), CliError> {
        let v = self.request_with_timeout(
            "session.authenticate",
            json!({"token": self.token}),
            Duration::from_secs(5),
        )?;
        if v.get("authenticated") != Some(&Value::Bool(true)) {
            return Err(CliError::Connection("authentication failed".into()));
        }
        Ok(())
    }

    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, CliError> {
        self.request_with_timeout(method, params, Duration::from_secs(30))
    }

    pub fn request_with_timeout(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CliError> {
        let id = self.next_id.to_string();
        self.next_id += 1;
        let req = json!({"id": id, "method": method, "params": params});
        let line = serde_json::to_string(&req)
            .map_err(|e| CliError::Usage(format!("serialize request: {e}")))?;
        writeln!(self.stream, "{line}")?;
        self.stream.flush()?;

        let deadline = Instant::now() + timeout;
        let mut map = self.shared.responses.lock().unwrap();
        loop {
            if let Some(v) = map.remove(&id) {
                return parse_response(v);
            }
            if self.shared.reader_gone.load(Ordering::SeqCst) {
                if let Some(v) = map.remove(&id) {
                    return parse_response(v);
                }
                return Err(CliError::Connection("daemon connection closed".into()));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(CliError::Connection("request timed out".into()));
            }
            let wait = deadline - now;
            let (new_map, _) = self.shared.cv.wait_timeout(map, wait).unwrap();
            map = new_map;
        }
    }

    pub fn drain_events(&self) -> Vec<Value> {
        let mut q = self.shared.events.lock().unwrap();
        q.drain(..).collect()
    }
}

fn reader_loop(stream: TcpStream, shared: Arc<Shared>) {
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        match r.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let v: Value = match serde_json::from_str(&line) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if v.get("event").is_some() {
                    shared.events.lock().unwrap().push_back(v);
                } else {
                    let id = v
                        .get("id")
                        .and_then(|i| match i {
                            Value::String(s) => Some(s.clone()),
                            Value::Number(n) => Some(n.to_string()),
                            _ => Some("null".to_string()),
                        })
                        .unwrap_or_default();
                    let mut map = shared.responses.lock().unwrap();
                    map.insert(id, v);
                    shared.cv.notify_all();
                }
            }
            Err(_) => break,
        }
    }
    shared.reader_gone.store(true, Ordering::SeqCst);
    shared.cv.notify_all();
}

fn parse_response(v: Value) -> Result<Value, CliError> {
    if v.get("ok") == Some(&Value::Bool(true)) {
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    } else {
        let code = v["error"]["code"].as_str().unwrap_or("internal").to_string();
        let message = v["error"]["message"].as_str().unwrap_or("").to_string();
        Err(CliError::Protocol { code, message })
    }
}

/// Read `<data_dir>/runtime.json` into `{pid, port, token}`.
pub fn read_runtime(data_dir: &Path) -> Result<RuntimeInfo, CliError> {
    let path = runtime_file(data_dir);
    let content = std::fs::read_to_string(&path)
        .map_err(|_| CliError::Connection(format!("{} missing", path.display())))?;
    let v: Value = serde_json::from_str(&content)
        .map_err(|_| CliError::Connection(format!("{} corrupt", path.display())))?;
    let port = v["port"]
        .as_u64()
        .ok_or_else(|| CliError::Connection("runtime.json missing port".into()))?
        as u16;
    let token = v["token"]
        .as_str()
        .ok_or_else(|| CliError::Connection("runtime.json missing token".into()))?
        .to_string();
    let pid = v["pid"].as_u64().unwrap_or(0) as u32;
    Ok(RuntimeInfo { pid, port, token })
}

/// Try to connect, authenticate and ping. Returns the connected client.
pub fn connect_and_ping(data_dir: &Path) -> Result<Client, CliError> {
    let rt = read_runtime(data_dir)?;
    let mut c = Client::connect(rt.port, &rt.token)?;
    c.authenticate()?;
    c.request_with_timeout("app.ping", json!({}), Duration::from_secs(3))?;
    Ok(c)
}

/// Connect to the daemon, auto-starting it (as a detached TCP daemon) if needed.
pub fn ensure_daemon(data_dir: &Path) -> Result<Client, CliError> {
    if let Ok(c) = connect_and_ping(data_dir) {
        return Ok(c);
    }
    start_daemon(data_dir)?;
    match poll_connect(data_dir, Duration::from_secs(5)) {
        Ok(c) => Ok(c),
        Err(_) => {
            // Stale runtime (crashed daemon left a file): remove and retry once.
            let _ = std::fs::remove_file(runtime_file(data_dir));
            start_daemon(data_dir)?;
            poll_connect(data_dir, Duration::from_secs(5))
        }
    }
}

fn poll_connect(data_dir: &Path, timeout: Duration) -> Result<Client, CliError> {
    let deadline = Instant::now() + timeout;
    let mut last_err: Option<CliError> = None;
    while Instant::now() < deadline {
        match connect_and_ping(data_dir) {
            Ok(c) => return Ok(c),
            Err(e) => last_err = Some(e),
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(last_err.unwrap_or_else(|| CliError::Connection("daemon start timed out".into())))
}

/// Spawn the sibling `aero-daemon` executable as a detached, windowless TCP
/// daemon with stdout/stderr redirected to `<data_dir>/daemon.log`.
pub fn start_daemon(data_dir: &Path) -> Result<(), CliError> {
    std::fs::create_dir_all(data_dir)?;
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| CliError::Connection("cannot resolve executable directory".into()))?;
    let daemon = dir.join(if cfg!(windows) { "aero-daemon.exe" } else { "aero-daemon" });
    if !daemon.exists() {
        return Err(CliError::Connection(format!(
            "daemon binary not found: {}",
            daemon.display()
        )));
    }

    let log_path = data_dir.join("daemon.log");
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();
    let data_dir_str = data_dir.to_string_lossy().to_string();

    let mut cmd = Command::new(&daemon);
    cmd.args([
        "--data-dir",
        data_dir_str.as_str(),
        "--transport",
        "tcp",
        "--port",
        "0",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: run without a visible console window.
        cmd.creation_flags(0x0800_0000);
    }
    cmd.stdin(Stdio::null());
    match log {
        Some(f) => {
            let cloned = f.try_clone().ok();
            cmd.stdout(Stdio::from(f));
            cmd.stderr(Stdio::from(cloned.unwrap_or_else(|| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .unwrap()
            })));
        }
        None => {
            cmd.stdout(Stdio::null());
            cmd.stderr(Stdio::null());
        }
    }
    cmd.spawn().map_err(|e| CliError::Connection(format!("spawn daemon: {e}")))?;
    Ok(())
}

/// Poll for `<data_dir>/runtime.json` to appear.
pub fn poll_runtime(data_dir: &Path, timeout: Duration) -> Result<RuntimeInfo, CliError> {
    let deadline = Instant::now() + timeout;
    let mut last_err: Option<CliError> = None;
    while Instant::now() < deadline {
        match read_runtime(data_dir) {
            Ok(rt) => return Ok(rt),
            Err(e) => last_err = Some(e),
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(last_err.unwrap_or_else(|| CliError::Connection("runtime.json did not appear".into())))
}

// ---------------------------------------------------------------- formatting

pub fn fmt_mmss(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}", s / 60, s % 60)
}

pub fn artists_str(track: &Value) -> String {
    track["artists"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a["name"].as_str())
                .collect::<Vec<_>>()
                .join("、")
        })
        .unwrap_or_default()
}

pub fn mode_label(mode: &str) -> &'static str {
    match mode {
        "repeatAll" => "列表循环",
        "repeatOne" => "单曲循环",
        "shuffle" => "随机",
        _ => "顺序",
    }
}

pub fn status_icon(status: &str) -> &'static str {
    match status {
        "playing" => "▶",
        "paused" => "⏸",
        "error" => "⚠",
        _ => "⏹",
    }
}

/// Absolute path helper for file arguments (lexical, does not require existence).
pub fn abs_path(p: &str) -> Result<String, CliError> {
    std::path::absolute(p)
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| CliError::Usage(format!("invalid path {p}: {e}")))
}

/// Parse a seek argument: plain milliseconds, `mm:ss` or `hh:mm:ss`.
pub fn parse_seek(s: &str) -> Result<u64, CliError> {
    if s.chars().all(|c| c.is_ascii_digit()) {
        return s
            .parse::<u64>()
            .map_err(|_| CliError::Usage(format!("invalid seek: {s}")));
    }
    let parts: Vec<&str> = s.split(':').collect();
    let num = |x: &str| {
        x.parse::<u64>()
            .map_err(|_| CliError::Usage(format!("invalid seek: {s}")))
    };
    match parts.len() {
        2 => Ok(num(parts[0])? * 60_000 + num(parts[1])? * 1000),
        3 => Ok(num(parts[0])? * 3_600_000 + num(parts[1])? * 60_000 + num(parts[2])? * 1000),
        _ => Err(CliError::Usage(format!("invalid seek: {s} (expected ms, mm:ss or hh:mm:ss)"))),
    }
}

/// Normalize a play-mode argument to the protocol enum string.
pub fn normalize_mode(s: &str) -> Result<&'static str, CliError> {
    match s {
        "sequential" | "顺序" => Ok("sequential"),
        "repeat-all" | "repeatAll" | "repeat_all" | "列表循环" => Ok("repeatAll"),
        "repeat-one" | "repeatOne" | "repeat_one" | "单曲循环" => Ok("repeatOne"),
        "shuffle" | "随机" => Ok("shuffle"),
        _ => Err(CliError::Usage(format!(
            "invalid mode: {s} (expected sequential|repeatAll|repeatOne|shuffle)"
        ))),
    }
}
