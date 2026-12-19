//! # aero-daemon
//!
//! Transport shell around [`aero_service::AeroService`]: a newline-delimited
//! JSON (JSONL) server over either stdio (trusted parent process) or a
//! token-authenticated TCP loopback socket.
//!
//! Architecture (per the round-1 freeze):
//! * one **control-loop thread** owns the [`AeroService`]; it receives parsed
//!   requests from connection reader threads through a bounded mpsc channel and
//!   runs a periodic `recv_timeout` tick (250 ms while playing, 1000 ms idle).
//! * on every tick and after every command it calls `service.pump(now_ms)` and
//!   broadcasts the resulting events (stamped with a global monotonic `seq`) to
//!   every authenticated connection.
//! * every connection has a dedicated **writer thread** fed by a bounded mpsc
//!   channel (capacity 512). Progress events (`playback.progress`,
//!   `scan.progress`) are silently dropped when the channel is full; important
//!   events (`state.changed`, `playback.error`, `scan.completed`,
//!   `library.changed`, `notice`) log a warning and drop. The control loop never
//!   blocks on a slow client.
//! * request *responses* are returned to the reader thread through a one-shot
//!   channel; the reader forwards them to its writer thread (blocking) so the
//!   control loop stays non-blocking while responses are never dropped.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender, TrySendError};
use serde_json::{json, Value};
use uuid::Uuid;

use aero_core::{
    events, methods, ApiError, ErrorCode, Event, Request, RequestId, Response, APP_VERSION,
    PROTOCOL_VERSION,
};
use aero_service::{now_ms, runtime_file, AeroService};

/// Maximum accepted size of a single JSONL line (8 MiB).
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum number of simultaneous TCP connections.
const MAX_CONNECTIONS: usize = 32;
/// Capacity of the per-connection writer channel (events + responses).
const WRITER_CAPACITY: usize = 512;
/// Capacity of the control-loop command channel (reader → control loop).
const COMMAND_CAPACITY: usize = 256;

/// Whether a connection is the trusted stdio parent or a TCP socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnKind {
    Stdio,
    Tcp,
}

/// Per-connection state shared with the control loop.
struct ConnState {
    kind: ConnKind,
    authenticated: bool,
    writer_tx: Sender<String>,
}

/// Maximum number of concurrent blocking network worker threads spawned by
/// the control loop for `source.cover`, `remote.play`, etc.
const MAX_NET_WORKERS: usize = 8;

/// Messages sent from reader threads (and the Ctrl+C handler) to the control loop.
enum Command {
    Request {
        conn: u64,
        req: Request,
        reply: Sender<String>,
        writer: Sender<String>,
    },
    /// A concurrent network worker finished; control loop wakes immediately to
    /// broadcast any newly queued events (e.g. `remote.play` state change).
    NetworkWorkDone,
    Shutdown,
}

/// Minimal stderr logger honoring `--log-level`.
#[derive(Debug, Clone, Copy)]
pub struct Log {
    min: u8,
}

impl Log {
    pub fn new(level: Option<&str>) -> Self {
        let min = match level.unwrap_or("info") {
            "trace" => 0,
            "debug" => 1,
            "info" => 2,
            "warn" => 3,
            "error" => 4,
            _ => 2,
        };
        Log { min }
    }
    pub fn error(&self, msg: &str) {
        eprintln!("[aero-daemon] error: {msg}");
    }
    pub fn warn(&self, msg: &str) {
        if self.min <= 3 {
            eprintln!("[aero-daemon] warn: {msg}");
        }
    }
    pub fn info(&self, msg: &str) {
        if self.min <= 2 {
            eprintln!("[aero-daemon] info: {msg}");
        }
    }
    pub fn debug(&self, msg: &str) {
        if self.min <= 1 {
            eprintln!("[aero-daemon] debug: {msg}");
        }
    }
}

enum LineResult {
    Eof,
    Line(String),
    TooLong,
}

/// Read one `\n`-terminated line while capping memory at [`MAX_LINE_BYTES`].
/// If a line exceeds the cap, the rest of the line is consumed and
/// [`LineResult::TooLong`] is returned (so a hostile client cannot force
/// unbounded allocation).
fn read_line_capped<R: BufRead>(r: &mut R) -> io::Result<LineResult> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut overflow = false;
    loop {
        let chunk = r.fill_buf()?;
        let chunk_len = chunk.len();
        if chunk.is_empty() {
            if overflow {
                return Ok(LineResult::TooLong);
            }
            if buf.is_empty() {
                return Ok(LineResult::Eof);
            }
            return Ok(LineResult::Line(String::from_utf8_lossy(&buf).into_owned()));
        }
        if let Some(nl) = chunk.iter().position(|&b| b == b'\n') {
            if overflow {
                r.consume(nl + 1);
                return Ok(LineResult::TooLong);
            }
            if buf.len() + nl > MAX_LINE_BYTES {
                r.consume(nl + 1);
                return Ok(LineResult::TooLong);
            }
            buf.extend_from_slice(&chunk[..nl]);
            r.consume(nl + 1);
            return Ok(LineResult::Line(String::from_utf8_lossy(&buf).into_owned()));
        }
        if !overflow {
            if buf.len() + chunk_len > MAX_LINE_BYTES {
                overflow = true;
                buf.clear();
            } else {
                buf.extend_from_slice(chunk);
            }
        }
        r.consume(chunk_len);
    }
}

fn respond(req: &Request, result: Result<Value, ApiError>) -> String {
    let resp = match result {
        Ok(v) => Response::success(req.id.clone(), v),
        Err(e) => Response::failure(req.id.clone(), e),
    };
    serde_json::to_string(&resp).unwrap_or_else(|_| {
        r#"{"id":null,"ok":false,"error":{"code":"internal","message":"serialization failed"}}"#
            .to_string()
    })
}

/// Process a request against the service, handling transport-level concerns
/// (`session.authenticate`, `app.shutdown`) itself. Returns the serialized
/// response line and whether shutdown was requested.
fn process_request(
    service: &AeroService,
    conns: &Arc<Mutex<HashMap<u64, ConnState>>>,
    conn_id: u64,
    req: &Request,
    token: Option<&str>,
) -> (String, bool) {
    let method = req.method.as_str();

    if method == methods::SESSION_AUTHENTICATE {
        let mut map = conns.lock().unwrap();
        let conn = match map.get_mut(&conn_id) {
            Some(c) => c,
            None => return (respond(req, Err(ApiError::internal("unknown connection"))), false),
        };
        return match conn.kind {
            ConnKind::Stdio => {
                conn.authenticated = true;
                (
                    respond(
                        req,
                        Ok(json!({"authenticated": true, "alreadyTrusted": true, "protocolVersion": PROTOCOL_VERSION})),
                    ),
                    false,
                )
            }
            ConnKind::Tcp => {
                let given = req.params.get("token").and_then(|t| t.as_str()).unwrap_or("");
                if !given.is_empty() && Some(given) == token {
                    conn.authenticated = true;
                    (
                        respond(
                            req,
                            Ok(json!({"authenticated": true, "protocolVersion": PROTOCOL_VERSION})),
                        ),
                        false,
                    )
                } else {
                    (
                        respond(req, Err(ApiError::new(ErrorCode::Forbidden, "invalid or missing token"))),
                        false,
                    )
                }
            }
        };
    }

    // Non-auth request: TCP connections must authenticate first.
    {
        let map = conns.lock().unwrap();
        match map.get(&conn_id) {
            Some(c) if c.kind == ConnKind::Tcp && !c.authenticated => {
                return (
                    respond(req, Err(ApiError::new(ErrorCode::Unauthenticated, "connection not authenticated"))),
                    false,
                );
            }
            None => return (respond(req, Err(ApiError::internal("unknown connection"))), false),
            _ => {}
        }
    }

    if method == methods::APP_SHUTDOWN {
        match service.dispatch(method, req.params.clone()) {
            Ok(v) => (respond(req, Ok(v)), true),
            Err(e) => (respond(req, Err(e)), false),
        }
    } else {
        (respond(req, service.dispatch(method, req.params.clone())), false)
    }
}

/// Pump the service and broadcast every produced event to authenticated
/// connections, stamping a global monotonic `seq` (starting at 1).
fn broadcast(
    service: &AeroService,
    conns: &Arc<Mutex<HashMap<u64, ConnState>>>,
    seq: &mut u64,
    log: Log,
) {
    let events = service.pump(now_ms());
    if events.is_empty() {
        return;
    }
    let map = conns.lock().unwrap();
    let ts = now_ms();
    for ev in events {
        *seq += 1;
        let frame = Event { event: ev.name.clone(), seq: *seq, ts_ms: ts, data: ev.data };
        let line = match serde_json::to_string(&frame) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let is_progress =
            frame.event == events::PLAYBACK_PROGRESS || frame.event == events::SCAN_PROGRESS;
        for c in map.values() {
            if !c.authenticated {
                continue;
            }
            match c.writer_tx.try_send(line.clone()) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    if !is_progress {
                        log.warn(&format!("event channel full, dropping event {}", frame.event));
                    }
                }
                Err(TrySendError::Disconnected(_)) => {}
            }
        }
    }
}

/// The actor: owns the service and the event sequence number. Runs until a
/// `Command::Shutdown` arrives, `app.shutdown` is dispatched, the command
/// channel disconnects (all readers gone), or the process is torn down.
fn control_loop(
    service: AeroService,
    cmd_rx: Receiver<Command>,
    conns: Arc<Mutex<HashMap<u64, ConnState>>>,
    token: Option<String>,
    data_dir: Option<PathBuf>,
    log: Log,
) {
    let mut seq: u64 = 0;
    loop {
        let tick = if service.wants_fast_tick() {
            // Remote search workers are active or their events are still queued:
            // wake frequently only for this short window so streamed results arrive
            // promptly (especially cache hits) without idle busy-polling.
            Duration::from_millis(10)
        } else if service.is_playing() {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(1000)
        };
        match cmd_rx.recv_timeout(tick) {
            Ok(Command::Request { conn, req, reply, writer: _ }) => {
                let (line, want_shutdown) = process_request(&service, &conns, conn, &req, token.as_deref());
                let _ = reply.send(line);
                broadcast(&service, &conns, &mut seq, log);
                if want_shutdown {
                    break;
                }
            }
            Ok(Command::Shutdown) => {
                broadcast(&service, &conns, &mut seq, log);
                break;
            }
            Ok(Command::NetworkWorkDone) => {
                broadcast(&service, &conns, &mut seq, log);
            }
            Err(RecvTimeoutError::Timeout) => {
                broadcast(&service, &conns, &mut seq, log);
            }
            Err(RecvTimeoutError::Disconnected) => {
                broadcast(&service, &conns, &mut seq, log);
                break;
            }
        }
    }
    service.shutdown();
    if let Some(dir) = data_dir {
        remove_runtime_if_owned(&dir);
    }
}

///Consume parsed requests from one connection and forward them to the control
/// loop. `eof_is_shutdown` marks the stdio transport: EOF on stdio triggers a
/// graceful daemon exit, whereas a TCP disconnect just closes that connection.
///
/// NOTE: On a single socket (such as the UI gateway), a client can issue
/// concurrent requests (e.g. `source.cover` fetches alongside `search.query`).
/// Blocking the reader thread on `reply_rx.recv()` would create head-of-line
/// blocking on the gateway's single TCP socket! Instead, responses are forwarded
/// to `writer_tx` asynchronously by a small responder or directly by the
/// worker/control loop, while keeping stdio/tcp shutdown order intact.
fn forward_reply(reply_rx: Receiver<String>, writer_tx: Sender<String>, conn_id: u64, log: Log) {
    match reply_rx.recv() {
        Ok(resp_line) => {
            if !resp_line.is_empty() && writer_tx.send(resp_line).is_err() {
                log.debug(&format!("conn {conn_id}: writer channel closed"));
            }
        }
        Err(_) => {
            log.debug(&format!("conn {conn_id}: reply channel closed"));
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn reader_loop<R: BufRead>(
    r: &mut R,
    conn_id: u64,
    cmd_tx: &Sender<Command>,
    conns: &Arc<Mutex<HashMap<u64, ConnState>>>,
    writer_tx: &Sender<String>,
    eof_is_shutdown: bool,
    log: Log,
) {
    loop {
        match read_line_capped(r) {
            Ok(LineResult::Eof) => {
                log.debug(&format!("conn {conn_id}: reader EOF"));
                if eof_is_shutdown {
                    let _ = cmd_tx.send(Command::Shutdown);
                }
                break;
            }
            Ok(LineResult::TooLong) => {
                log.debug(&format!("conn {conn_id}: line too long"));
                let resp = Response::failure(
                    RequestId::Null,
                    ApiError::invalid_request("request line exceeds 8 MiB"),
                );
                if let Ok(line) = serde_json::to_string(&resp) {
                    let _ = writer_tx.send(line);
                }
                // stdio: skip the (already consumed) over-long line and continue;
                // tcp: close the connection.
                if !eof_is_shutdown {
                    break;
                }
            }
            Ok(LineResult::Line(raw)) => {
                if raw.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<Request>(&raw) {
                    Ok(req) => {
                        let (reply_tx, reply_rx) = bounded::<String>(1);
                        if cmd_tx
                            .send(Command::Request { conn: conn_id, req, reply: reply_tx, writer: writer_tx.clone() })
                            .is_err()
                        {
                            break;
                        }
                        match reply_rx.recv() {
                            Ok(resp_line) => {
                                if resp_line.is_empty() {
                                    // The control loop delivered a shutdown reply directly to the writer queue.
                                    continue;
                                }
                                if writer_tx.send(resp_line).is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    Err(_) => {
                        let resp = Response::failure(
                            RequestId::Null,
                            ApiError::invalid_request("invalid JSON frame"),
                        );
                        if let Ok(line) = serde_json::to_string(&resp) {
                            let _ = writer_tx.send(line);
                        }
                    }
                }
            }
            Err(_) => {
                if eof_is_shutdown {
                    let _ = cmd_tx.send(Command::Shutdown);
                }
                break;
            }
        }
    }
    conns.lock().unwrap().remove(&conn_id);
    let _ = log;
}

fn generate_token() -> String {
    Uuid::new_v4().simple().to_string()
}

fn write_runtime(data_dir: &Path, port: u16, token: &str) -> io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let obj = json!({
        "pid": std::process::id(),
        "port": port,
        "token": token,
        "startedAtMs": now_ms(),
        "appVersion": APP_VERSION,
        "dataDir": data_dir.to_string_lossy(),
    });
    let content = serde_json::to_string(&obj)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
    let path = runtime_file(data_dir);
    let tmp = data_dir.join(format!("runtime.json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, content)?;
    match std::fs::rename(&tmp, &path) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Windows `rename` does not overwrite an existing destination.
            let _ = std::fs::remove_file(&path);
            std::fs::rename(&tmp, &path)
        }
    }
}

fn remove_runtime_if_owned(data_dir: &Path) {
    let path = runtime_file(data_dir);
    let owned = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("pid").and_then(|p| p.as_u64()))
        .map(|pid| pid == std::process::id() as u64)
        .unwrap_or(false);
    if owned {
        let _ = std::fs::remove_file(&path);
    }
}

fn spawn_writer<W: Write + Send + 'static>(mut out: W, writer_rx: Receiver<String>) {
    thread::spawn(move || {
        for line in writer_rx {
            if writeln!(out, "{line}").is_err() {
                eprintln!("[aero-daemon] warn: writer write failed");
                break;
            }
            if out.flush().is_err() {
                eprintln!("[aero-daemon] warn: writer flush failed");
                break;
            }
        }
    });
}

/// Run the daemon over stdio: stdin carries request lines, stdout carries
/// response/event lines, stderr carries logs.
pub fn run_stdio(data_dir: &Path, log_level: Option<&str>) -> Result<(), String> {
    let log = Log::new(log_level);
    let service = AeroService::open(data_dir).map_err(|e| format!("open service: {e}"))?;

    let conns: Arc<Mutex<HashMap<u64, ConnState>>> = Arc::new(Mutex::new(HashMap::new()));
    let (cmd_tx, cmd_rx) = bounded::<Command>(COMMAND_CAPACITY);
    let (writer_tx, writer_rx) = bounded::<String>(WRITER_CAPACITY);

    conns.lock().unwrap().insert(
        0,
        ConnState { kind: ConnKind::Stdio, authenticated: true, writer_tx: writer_tx.clone() },
    );

    spawn_writer(io::stdout(), writer_rx);

    ctrlc::set_handler({
        let cmd_tx = cmd_tx.clone();
        move || {
            let _ = cmd_tx.send(Command::Shutdown);
        }
    })
    .map_err(|e| format!("install ctrlc handler: {e}"))?;

    thread::spawn({
        let cmd_tx = cmd_tx.clone();
        let conns = conns.clone();
        let writer_tx = writer_tx.clone();
        move || {
            let stdin = io::stdin();
            let mut r = stdin.lock();
            reader_loop(&mut r, 0, &cmd_tx, &conns, &writer_tx, true, log);
        }
    });

    let ctrl = thread::spawn(move || {
        control_loop(service, cmd_rx, conns.clone(), None, None, log);
    });

    let _ = ctrl.join();
    // Give the stdio writer a brief window to flush the final frames before the
    // process is torn down (the reader thread may still be blocked on stdin).
    thread::sleep(Duration::from_millis(120));
    std::process::exit(0);
}

/// Run the daemon over TCP loopback with token authentication and a runtime.json
/// discovery file.
pub fn run_tcp(data_dir: &Path, port: u16, log_level: Option<&str>) -> Result<(), String> {
    let log = Log::new(log_level);
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("bind: {e}"))?;
    let local_port = listener.local_addr().map_err(|e| format!("local_addr: {e}"))?.port();
    let token = generate_token();
    let service = AeroService::open(data_dir).map_err(|e| format!("open service: {e}"))?;

    let conns: Arc<Mutex<HashMap<u64, ConnState>>> = Arc::new(Mutex::new(HashMap::new()));
    let (cmd_tx, cmd_rx) = bounded::<Command>(COMMAND_CAPACITY);
    let shutdown = Arc::new(AtomicBool::new(false));
    let next_id = Arc::new(AtomicU64::new(1));

    write_runtime(data_dir, local_port, &token).map_err(|e| format!("write runtime.json: {e}"))?;
    log.info(&format!("tcp listening on 127.0.0.1:{local_port}"));

    ctrlc::set_handler({
        let cmd_tx = cmd_tx.clone();
        let shutdown = shutdown.clone();
        move || {
            shutdown.store(true, Ordering::SeqCst);
            let _ = cmd_tx.send(Command::Shutdown);
        }
    })
    .map_err(|e| format!("install ctrlc handler: {e}"))?;

    let accept = {
        let conns = conns.clone();
        let cmd_tx = cmd_tx.clone();
        let shutdown = shutdown.clone();
        let next_id = next_id.clone();
        let listener = listener.try_clone().map_err(|e| format!("clone listener: {e}"))?;
        listener.set_nonblocking(true).ok();
        thread::spawn(move || {
            accept_loop(listener, &conns, &cmd_tx, &shutdown, &next_id, log);
        })
    };

    let data_dir_owned = data_dir.to_path_buf();
    let ctrl = thread::spawn(move || {
        control_loop(service, cmd_rx, conns.clone(), Some(token), Some(data_dir_owned), log);
    });

    let _ = ctrl.join();
    shutdown.store(true, Ordering::SeqCst);
    let _ = accept.join();
    std::process::exit(0);
}

fn accept_loop(
    listener: TcpListener,
    conns: &Arc<Mutex<HashMap<u64, ConnState>>>,
    cmd_tx: &Sender<Command>,
    shutdown: &Arc<AtomicBool>,
    next_id: &Arc<AtomicU64>,
    log: Log,
) {
    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                // On Windows, a socket accepted from a non-blocking listener inherits
                // the non-blocking mode. Connection readers use blocking `read_line`
                // semantics, so switch the accepted socket back to blocking mode.
                let _ = stream.set_nonblocking(false);
                let count = conns.lock().unwrap().len();
                if count >= MAX_CONNECTIONS {
                    log.warn("max connections reached, rejecting new connection");
                    drop(stream);
                    continue;
                }
                let id = next_id.fetch_add(1, Ordering::SeqCst);
                spawn_tcp_conn(id, stream, conns, cmd_tx, log);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break,
        }
    }
}

fn spawn_tcp_conn(
    id: u64,
    stream: TcpStream,
    conns: &Arc<Mutex<HashMap<u64, ConnState>>>,
    cmd_tx: &Sender<Command>,
    log: Log,
) {
    let _ = stream.set_nodelay(true);
    let writer_stream = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let (writer_tx, writer_rx) = bounded::<String>(WRITER_CAPACITY);
    conns.lock().unwrap().insert(
        id,
        ConnState { kind: ConnKind::Tcp, authenticated: false, writer_tx: writer_tx.clone() },
    );

    spawn_writer(BufWriter::new(writer_stream), writer_rx);

    let conns2 = conns.clone();
    let cmd_tx2 = cmd_tx.clone();
    thread::spawn(move || {
        let mut r = BufReader::new(stream);
        reader_loop(&mut r, id, &cmd_tx2, &conns2, &writer_tx, false, log);
    });
}
