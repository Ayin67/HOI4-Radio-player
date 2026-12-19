//! Authoritative playback state + application settings + UI/view state.
//!
//! The backend is the single source of truth (SSOT): frontends read these
//! structures from `app.getState` / `state.changed` events and never keep a
//! second competing copy of queue, playback, filter, theme or auth state.

use crate::ids::TrackId;
use crate::protocol::ErrorCode;
use crate::queue::{PlayMode, QueueView};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackStatus {
    /// No audio is being rendered. `positionMs` is 0 or the end of the last track.
    #[default]
    Stopped,
    /// Audio is actively being rendered through the output device.
    Playing,
    /// A track is loaded at `positionMs` but output is silent (stream paused).
    Paused,
    /// The last play request failed and nothing is playing; see `error`.
    Error,
}

impl PlaybackStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            PlaybackStatus::Stopped => "stopped",
            PlaybackStatus::Playing => "playing",
            PlaybackStatus::Paused => "paused",
            PlaybackStatus::Error => "error",
        }
    }
}

/// Structured description of the most recent playback failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackErrorInfo {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<TrackId>,
    /// True when the failing track was skipped automatically and playback
    /// continues (or was attempted) with the following track.
    #[serde(default)]
    pub auto_skipped: bool,
}

/// Authoritative playback state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackState {
    pub status: PlaybackStatus,
    #[serde(default)]
    pub track_id: Option<TrackId>,
    /// Position of the audio clock in milliseconds. While playing this tracks
    /// the real rendered audio clock, not a wall-clock timer.
    pub position_ms: u64,
    pub duration_ms: u64,
    /// Output gain in `0.0..=1.0` (perceptual curve is a frontend concern; the
    /// backend applies this linear gain in the audio callback).
    pub volume: f32,
    pub muted: bool,
    pub mode: PlayMode,
    #[serde(default)]
    pub error: Option<PlaybackErrorInfo>,
    /// Present only while the engine is rendering a remote (online) track fetched
    /// through a source adapter. Absent for local playback (backward compatible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteNowPlaying>,
}

/// Metadata of the online track currently rendered by the shared audio engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteNowPlaying {
    pub source_id: String,
    /// Unified remote track id, e.g. `aud_80mlZM9`.
    pub track_id: String,
    pub title: String,
    pub artists: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// `full` | `preview`
    pub stream_kind: String,
    /// True when only an official ~30 s preview is played.
    pub preview: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Stopped,
            track_id: None,
            position_ms: 0,
            duration_ms: 0,
            volume: 0.8,
            muted: false,
            mode: PlayMode::Sequential,
            error: None,
            remote: None,
        }
    }
}

impl PlaybackState {
    pub fn is_playing(&self) -> bool {
        self.status == PlaybackStatus::Playing
    }
}

// ------------------------------------------------------------------ settings

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ThemeMode {
    /// Follow the operating system's light/dark preference (frontend resolves).
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiSettings {
    pub theme: ThemeMode,
    /// Accent colour token as `#RRGGBB`. Defaults to the Aero "signal" accent.
    pub accent: String,
    /// Honour the OS "reduce motion" preference; frontends must disable
    /// non-essential animation when true.
    pub reduce_motion: bool,
    /// BCP-47 UI language tag. Round 1 ships `zh-CN` strings only.
    pub language: String,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent: "#C26B4E".to_string(),
            reduce_motion: false,
            language: "zh-CN".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LibrarySettings {
    /// Reserved: automatic rescan of known roots on start-up (round 1 default off;
    /// scanning is always explicitly triggered or follows the previous session's roots).
    pub scan_on_startup: bool,
    /// Follow directory symlinks/junctions while scanning. Off by default to
    /// avoid cycles and escaping the authorized roots.
    pub follow_symlinks: bool,
    /// Legacy (non-UTF-8) ID3 text decoding fallback: GB18030, Shift_JIS, …
    pub legacy_encoding_detection: bool,
    /// Upper bound for the extracted cover cache, in MiB.
    pub cover_cache_max_mb: u32,
    /// Maximum number of consecutive unplayable tracks auto-skipped in a row.
    pub max_consecutive_failures: u32,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self {
            scan_on_startup: false,
            follow_symlinks: false,
            legacy_encoding_detection: true,
            cover_cache_max_mb: 128,
            max_consecutive_failures: 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StorageSettings {
    /// Upper bound for the rebuildable cache directory (covers, future artwork), MiB.
    pub cache_max_mb: u32,
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self { cache_max_mb: 512 }
    }
}

/// Persisted application settings. Playback volume / mute / mode are part of
/// `PlaybackState` (not duplicated here) so there is exactly one authority.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub ui: UiSettings,
    pub library: LibrarySettings,
    pub storage: StorageSettings,
}

// -------------------------------------------------------------- view / auth

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LibraryFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    pub favorites_only: bool,
    /// Whether tracks whose files are offline/missing are included in listings.
    pub include_unavailable: bool,
    /// Optional role filter: radio_music | vanilla_sfx | mod_sfx | personal_music.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_kind: Option<String>,
}

impl Default for LibraryFilter {
    // `#[derive(Default)]` would set include_unavailable=false; we want offline
    // tracks visible (greyed out) by default so users understand they still exist.
    fn default() -> Self {
        Self {
            artist_id: None,
            album_id: None,
            genre_id: None,
            folder_id: None,
            favorites_only: false,
            include_unavailable: true,
            media_kind: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SortField {
    #[default]
    Title,
    Artist,
    Album,
    DateAdded,
    PlayCount,
    LastPlayed,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SortOrder {
    #[default]
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewState {
    pub filter: LibraryFilter,
    pub sort: SortField,
    pub order: SortOrder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AuthStatus {
    #[default]
    Anonymous,
    SignedIn,
}

/// Login/session state authority. Round 1 is entirely local and anonymous;
/// the shape is reserved so a future cloud account slots in without a second
/// state store on the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AuthState {
    pub status: AuthStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// Complete authoritative snapshot pushed on every `state.changed` event and
/// returned by `app.getState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    /// Monotonic backend revision; increases with every authoritative change.
    pub revision: u64,
    pub playback: PlaybackState,
    pub queue: QueueView,
    pub view: ViewState,
    pub auth: AuthState,
    pub settings: AppSettings,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_stable() {
        let s = AppSettings::default();
        assert_eq!(s.ui.accent, "#C26B4E");
        assert_eq!(s.library.cover_cache_max_mb, 128);
        assert!(s.library.legacy_encoding_detection);
        let f = LibraryFilter::default();
        assert!(f.include_unavailable);
        let p = PlaybackState::default();
        assert_eq!(p.status, PlaybackStatus::Stopped);
        assert_eq!(p.mode, PlayMode::Sequential);
    }

    #[test]
    fn settings_partial_json_uses_defaults() {
        let s: AppSettings = serde_json::from_str(r#"{"ui":{"theme":"dark"}}"#).unwrap();
        assert_eq!(s.ui.theme, ThemeMode::Dark);
        assert_eq!(s.ui.language, "zh-CN");
        assert_eq!(s.library.max_consecutive_failures, 8);
    }
}
