//! Wire protocol v1 — transport-neutral JSON envelopes.
//!
//! A transport is a stream of newline-delimited JSON frames (JSONL):
//!
//! * client → server: `{"id":"1","method":"playback.play","params":{...}}`
//! * server → client: `{"id":"1","ok":true,"result":{...}}`
//! * server → client: `{"id":"1","ok":false,"error":{"code":"...","message":"...","retryable":false}}`
//! * server → client (push): `{"event":"state.changed","seq":12,"tsMs":1700000000000,"data":{...}}`
//!
//! The same envelopes are carried over stdio (trusted parent process) and over
//! TCP loopback (authenticated with a per-launch token).
//! See `docs/contracts/api-contract.md` for the frozen method catalogue.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// Protocol version spoken by this build.
pub const PROTOCOL_VERSION: &str = "1";
/// API contract version (semantic). v2 is a backward-compatible superset of v1.
pub const API_VERSION: &str = "3.0";
/// Daemon/application semantic version.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Request identifier. Clients SHOULD use strings; numbers are accepted and
/// echoed back verbatim so simple clients can use a counter.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Str(String),
    Num(i64),
    Null,
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RequestId::Str(s) => f.write_str(s),
            RequestId::Num(n) => write!(f, "{n}"),
            RequestId::Null => f.write_str("null"),
        }
    }
}

impl From<&str> for RequestId {
    fn from(v: &str) -> Self {
        RequestId::Str(v.to_string())
    }
}
impl From<String> for RequestId {
    fn from(v: String) -> Self {
        RequestId::Str(v)
    }
}
impl From<i64> for RequestId {
    fn from(v: i64) -> Self {
        RequestId::Num(v)
    }
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

/// A client request frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub id: RequestId,
    pub method: String,
    #[serde(default = "empty_object")]
    pub params: Value,
}

/// Canonical machine-readable error codes (frozen v1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Frame was not valid JSON or did not match the request envelope.
    InvalidRequest,
    /// A parameter was missing, of the wrong type, or out of range.
    InvalidParams,
    /// The requested method does not exist in this API version.
    MethodNotFound,
    /// A referenced entity (track, playlist, …) does not exist.
    NotFound,
    /// Operation conflicts with current state (e.g. duplicate playlist name).
    Conflict,
    /// TCP transport: connection is not authenticated yet.
    Unauthenticated,
    /// The operation is not allowed in the current context / authorization policy.
    Forbidden,
    /// Method exists but the capability is not available on this build/platform.
    Unsupported,
    /// The scan directory is not an authorized library root.
    RootNotAuthorized,
    /// A different scan job is already running.
    ScanInProgress,
    /// No usable audio output device (or the device could not be opened).
    AudioDeviceUnavailable,
    /// The track's file is missing, offline or unreadable.
    TrackUnavailable,
    /// The file is present but could not be decoded (corrupt or unsupported codec).
    DecodeFailed,
    /// Persistent storage failed (SQLite I/O, schema, …).
    StorageError,
    /// Unexpected internal failure. Details are logged server-side.
    Internal,
}

impl ErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::InvalidRequest => "invalid_request",
            ErrorCode::InvalidParams => "invalid_params",
            ErrorCode::MethodNotFound => "method_not_found",
            ErrorCode::NotFound => "not_found",
            ErrorCode::Conflict => "conflict",
            ErrorCode::Unauthenticated => "unauthenticated",
            ErrorCode::Forbidden => "forbidden",
            ErrorCode::Unsupported => "unsupported",
            ErrorCode::RootNotAuthorized => "root_not_authorized",
            ErrorCode::ScanInProgress => "scan_in_progress",
            ErrorCode::AudioDeviceUnavailable => "audio_device_unavailable",
            ErrorCode::TrackUnavailable => "track_unavailable",
            ErrorCode::DecodeFailed => "decode_failed",
            ErrorCode::StorageError => "storage_error",
            ErrorCode::Internal => "internal",
        }
    }
}

/// Unified error payload used by every failed response and by playback errors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    #[serde(default)]
    pub retryable: bool,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), details: None, retryable: false }
    }
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidParams, message)
    }
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidRequest, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unsupported, message)
    }
    pub fn method_not_found(method: &str) -> Self {
        Self::new(ErrorCode::MethodNotFound, format!("unknown method: {method}"))
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code.as_str(), self.message)
    }
}
impl std::error::Error for ApiError {}

/// Successful or failed response frame. `result` and `error` are mutually
/// exclusive; `ok` mirrors which one is present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub id: RequestId,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

impl Response {
    pub fn success(id: RequestId, result: Value) -> Self {
        Self { id, ok: true, result: Some(result), error: None }
    }
    pub fn failure(id: RequestId, error: ApiError) -> Self {
        Self { id, ok: false, result: None, error: Some(error) }
    }
}

/// Server-push event frame (no `id` field, distinguished by `event`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub event: String,
    pub seq: u64,
    pub ts_ms: i64,
    pub data: Value,
}

/// Frozen event names (see contract for payload shapes).
pub mod events {
    /// Full authoritative snapshot (`AppState`). Emitted on every authoritative
    /// state change (playback status, current track, queue, volume/mute/mode,
    /// view filter, settings, theme, auth). Frontends MUST replace their state
    /// with this snapshot rather than deriving a second copy.
    pub const STATE_CHANGED: &str = "state.changed";
    /// High-frequency playback progress while playing (throttled ≈4 Hz):
    /// `{trackId, positionMs, durationMs}`. Does not carry the full state.
    pub const PLAYBACK_PROGRESS: &str = "playback.progress";
    /// A track failed to load/decode: `{code, message, trackId, autoSkipped, consecutiveFailures}`.
    pub const PLAYBACK_ERROR: &str = "playback.error";
    /// Background scan progress (throttled): `ScanProgress`.
    pub const SCAN_PROGRESS: &str = "scan.progress";
    /// Scan finished (success or failure): `ScanSummary`.
    pub const SCAN_COMPLETED: &str = "scan.completed";
    /// Library contents changed (tracks/albums/playlists/favourites): `{revision}`.
    pub const LIBRARY_CHANGED: &str = "library.changed";
    /// A human-readable notification for UI toasts: `{level, message, code?}`.
    pub const NOTICE: &str = "notice";
    /// Automatic transition between two tracks (v2): `{fromTrackId,toTrackId,mode,...}`.
    pub const PLAYBACK_TRANSITION: &str = "playback.transition";
    /// Current lyric line changed (v2).
    pub const PLAYBACK_LYRIC_LINE: &str = "playback.lyricLine";
    /// Sleep timer state/progress (v2).
    pub const PLAYBACK_SLEEP: &str = "playback.sleep";
}

/// Method names referenced from code. The authoritative catalogue lives in the
/// contract document; these constants keep daemon & CLI in sync.
pub mod methods {
    pub const APP_GET_STATE: &str = "app.getState";
    pub const APP_GET_CAPABILITIES: &str = "app.getCapabilities";
    pub const APP_PING: &str = "app.ping";
    pub const APP_SHUTDOWN: &str = "app.shutdown";
    pub const SESSION_AUTHENTICATE: &str = "session.authenticate";
    pub const SETTINGS_GET: &str = "settings.get";
    pub const SETTINGS_UPDATE: &str = "settings.update";
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_and_response_envelopes() {
        let req: Request = serde_json::from_str(r#"{"id":"abc","method":"app.ping"}"#).unwrap();
        assert_eq!(req.id, RequestId::Str("abc".into()));
        assert_eq!(req.params, json!({}));
        let resp = Response::success(req.id.clone(), json!({"pong": true}));
        let v = serde_json::to_value(&resp).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["id"], "abc");
        assert!(v.get("error").is_none());
        let err = Response::failure(RequestId::Num(7), ApiError::invalid_params("bad"));
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"]["code"], "invalid_params");
        assert_eq!(v["error"]["retryable"], false);
        assert!(v.get("result").is_none());
    }

    #[test]
    fn numeric_id_is_echoed() {
        let req: Request = serde_json::from_str(r#"{"id":42,"method":"x","params":{}}"#).unwrap();
        assert_eq!(req.id, RequestId::Num(42));
        assert_eq!(serde_json::to_string(&req.id).unwrap(), "42");
    }

    #[test]
    fn event_frame_roundtrip() {
        let ev = Event { event: events::STATE_CHANGED.into(), seq: 3, ts_ms: 123, data: json!({"revision": 4}) };
        let line = serde_json::to_string(&ev).unwrap();
        let back: Event = serde_json::from_str(&line).unwrap();
        assert_eq!(back, ev);
        assert!(line.contains("\"event\":\"state.changed\""));
    }

    #[test]
    fn all_error_codes_have_snake_case_wire_names() {
        let codes = [
            (ErrorCode::InvalidRequest, "invalid_request"),
            (ErrorCode::InvalidParams, "invalid_params"),
            (ErrorCode::MethodNotFound, "method_not_found"),
            (ErrorCode::NotFound, "not_found"),
            (ErrorCode::Conflict, "conflict"),
            (ErrorCode::Unauthenticated, "unauthenticated"),
            (ErrorCode::Forbidden, "forbidden"),
            (ErrorCode::Unsupported, "unsupported"),
            (ErrorCode::RootNotAuthorized, "root_not_authorized"),
            (ErrorCode::ScanInProgress, "scan_in_progress"),
            (ErrorCode::AudioDeviceUnavailable, "audio_device_unavailable"),
            (ErrorCode::TrackUnavailable, "track_unavailable"),
            (ErrorCode::DecodeFailed, "decode_failed"),
            (ErrorCode::StorageError, "storage_error"),
            (ErrorCode::Internal, "internal"),
        ];
        for (c, s) in codes {
            assert_eq!(serde_json::to_string(&c).unwrap(), format!("\"{s}\""));
            assert_eq!(c.as_str(), s);
        }
    }
}
