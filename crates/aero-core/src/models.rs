//! Unified domain model — the single vocabulary shared by storage, scanner,
//! playback service, protocol and (future) frontends.
//!
//! Every persisted entity and every protocol payload is expressed with these
//! types. Field names on the wire are `camelCase`; Rust code uses `snake_case`.

use crate::ids::*;
use serde::{Deserialize, Serialize};

/// Whether a track's audio file can currently be reached.
///
/// * `available`  — file exists and is readable; playable.
/// * `offline`    — the containing library root is temporarily unreachable
///                  (removable drive / network share unplugged). The track row,
///                  favourites, playlists, play counts and history are kept
///                  untouched and are restored automatically when the root returns.
/// * `missing`    — the root is reachable but the file is gone. Kept as a
///                  tombstone (never hard-deleted by a scan) so user associations survive.
/// * `unreadable` — the file exists but metadata could not be read (locked / permission).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Availability {
    #[default]
    Available,
    Offline,
    Missing,
    Unreadable,
}

impl Availability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Availability::Available => "available",
            Availability::Offline => "offline",
            Availability::Missing => "missing",
            Availability::Unreadable => "unreadable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistRef {
    pub id: ArtistId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumRef {
    pub id: AlbumId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenreRef {
    pub id: GenreId,
    pub name: String,
}

/// Metadata of an extracted cover image stored in the application cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverRef {
    pub id: CoverId,
    pub mime: String,
    pub byte_size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// Classify a local audio file for the library's media-kind views.
/// The category is deliberately based on role/path, never on whether a file is
/// merely decodable: HOI4's UI/event cues live in the same game trees as songs.
pub fn classify_media_kind(file_path: &str, duration_ms: u64, title: &str) -> &'static str {
    let p = file_path.replace('\\', "/").to_lowercase();
    let t = title.to_lowercase();
    let is_mod = p.contains("/steamapps/workshop/content/394360/")
        || p.contains("/hearts of iron iv/mod/")
        || p.contains("/hoi4/mod/");
    let is_hoi4 = is_mod || p.contains("/hearts of iron iv/") || p.contains("/steamapps/workshop/content/394360/");
    // Sounds bundled with the Steam client or launcher (friend presence,
    // resource beeps, UI) are platform effects, not personal music.
    if p.contains("/steamui/") || p.contains("/friends/") || p.contains("/resource/") || p.contains("/wallpaper_engine/") { return "vanilla_sfx"; }
    if !is_hoi4 { return "personal_music"; }
    // Mod and vanilla sound-effect trees are never music, even when a large
    // root scan indexed them as generic audio.
    let sfx_tree = p.contains("/sound/") || p.contains("/sounds/") || p.contains("/sfx/")
        || p.contains("/voice/") || p.contains("/voiceover/") || p.contains("/audiofiles/")
        || p.contains("/animations/") || p.contains("/super_events/") || p.contains("/superevents/");
    if is_mod && sfx_tree { return "mod_sfx"; }
    if !is_mod && sfx_tree { return "vanilla_sfx"; }
    // Some mods place event stingers beside radio songs inside music/. They are
    // short cues, not station music. Keep the rules explicit and reviewable.
    let music_tree = p.contains("/music/");
    let cue_path = p.contains("super_event") || p.contains("superevent") || p.contains("super event")
        || p.contains("event_sound") || p.contains("event sound") || p.contains("/music/sfx")
        || p.contains("/music/sound") || p.contains("/music/effects/") || p.contains("/music/ui/")
        || p.contains("/music/jingle") || p.contains("/music/stinger") || p.contains("/music/notify")
        || p.contains("/music/alert") || p.contains("/music/menu/") || p.contains("/music/battle_sound");
    let cue_name = t.contains("super event") || t.contains("superevent") || t.contains("super_event")
        || t.contains("ui_click") || t.contains("ui click") || t.contains("notification") || t.contains("jingle") || t.contains("stinger");
    let tiny_cue = music_tree && duration_ms > 0 && duration_ms < 30_000 && (cue_path || cue_name);
    if is_mod && (cue_path || tiny_cue) { return "mod_sfx"; }
    if !is_mod && (cue_path || tiny_cue) { return "vanilla_sfx"; }
    if is_mod && (music_tree || p.contains("soundtrack") || p.contains("/radio/")) { return "radio_music"; }
    if !is_mod && (music_tree || p.contains("soundtrack") || p.contains("/radio/") || p.contains("/mp3/")) { return "radio_music"; }
    // Anything else under a HOI4/mod tree without a music role is auxiliary
    // game audio, not a user's personal song.
    if is_mod { return "mod_sfx"; }
    if p.contains("/sound/") || p.contains("/sfx/") || p.contains("/media/") { return "vanilla_sfx"; }
    // HOI4 can also install scripted radio mods outside the conventional trees.
    if p.ends_with(".ogg") && duration_ms > 0 && duration_ms < 30_000 { return "vanilla_sfx"; }
    "radio_music"
}

/// A track in the unified library. `id` is the single stable identity even
/// while the underlying file moves between `available` / `offline` / `missing`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: TrackId,
    pub title: String,
    #[serde(default)]
    pub artists: Vec<ArtistRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default)]
    pub genres: Vec<GenreRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_no: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_no: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate_hz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    /// Lower-case container/codec hint: `mp3`, `flac`, `m4a`, `ogg`, `opus`, `wav`.
    pub format: String,
    /// Role used by the library's category views: `personal_music`,
    /// `radio_music`, `vanilla_sfx` or `mod_sfx`.
    #[serde(default)]
    pub media_kind: String,
    /// Absolute path of the source file (read-only; never modified by Aero).
    pub file_path: String,
    pub folder_id: FolderId,
    pub file_size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<CoverRef>,
    #[serde(default)]
    pub lyrics_available: bool,
    pub availability: Availability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_reason: Option<String>,
    #[serde(default)]
    pub play_count: u32,
    /// Real accumulated playback time (ms) rendered for this track.
    #[serde(default)]
    pub played_ms: u64,
    #[serde(default)]
    pub favorite: bool,
    pub date_added_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played_at_ms: Option<i64>,
    #[serde(default)]
    pub source_id: String,
    /// How text tags were decoded, e.g. `utf-8`, `utf-16`, `gb18030`, `shift_jis`
    /// (also recorded for legacy ID3 fallbacks so the behaviour is auditable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_encoding: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub id: AlbumId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<CoverRef>,
    pub track_count: u32,
    pub duration_ms: u64,
    #[serde(default)]
    pub artists: Vec<ArtistRef>,
    /// Number of distinct discs present among the album's tracks (v2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artist {
    pub id: ArtistId,
    pub name: String,
    pub album_count: u32,
    pub track_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<CoverRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    pub id: PlaylistId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub track_count: u32,
    pub duration_ms: u64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    /// Built-in playlists (future: smart lists) are read-only for rename/delete.
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistItem {
    /// Zero-based position inside the playlist.
    pub position: u32,
    pub track_id: TrackId,
    pub added_at_ms: i64,
    /// Resolved track; `None` only if the library row is missing (should not happen).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDetail {
    pub playlist: Playlist,
    pub items: Vec<PlaylistItem>,
}

/// One real playback session (a single pass through a track that actually
/// rendered audio). History rows are kept even when a track later goes offline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    pub track_id: TrackId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
    pub listened_ms: u64,
    pub completed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FolderStatus {
    #[default]
    Online,
    Offline,
}

/// An authorized library root (folder) or a directory discovered underneath one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: FolderId,
    pub path: String,
    /// True for user-authorized roots; false for sub-directories derived from tracks.
    pub is_root: bool,
    pub authorized: bool,
    pub status: FolderStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scan_at_ms: Option<i64>,
    pub track_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RadioKind {
    Library,
    Favorites,
    Artist,
    Album,
    Genre,
}

impl RadioKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            RadioKind::Library => "library",
            RadioKind::Favorites => "favorites",
            RadioKind::Artist => "artist",
            RadioKind::Album => "album",
            RadioKind::Genre => "genre",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RadioStation {
    pub kind: RadioKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum LyricsSource {
    #[default]
    None,
    Sidecar,
    Embedded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    /// Start timestamp for synced lyrics; `None` for plain text lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
    pub text: String,
}

/// One parsed original lyric line with its optional bilingual translation.
/// `raw_lines` keeps the pre-offset timestamps for repeatable offset changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawLyricLine {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Lyrics {
    #[serde(default)]
    pub source: LyricsSource,
    #[serde(default)]
    pub synced: bool,
    #[serde(default)]
    pub lines: Vec<LyricLine>,
    /// Effective per-track user offset in milliseconds (never written to source files).
    #[serde(default)]
    pub offset_ms: i64,
    /// Detected/declared source encoding (e.g. `utf-8`, `gb18030`, `shift_jis`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// Structured translation lines sharing the original timeline (v2).
    #[serde(default)]
    pub translations: Vec<LyricLine>,
    /// Raw original + optional translation before offset is applied (v2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_lines: Option<Vec<RawLyricLine>>,
}

impl Lyrics {
    /// Return a copy with the per-track offset applied to lines/translations.
    pub fn with_offset(&self, offset_ms: i64) -> Lyrics {
        let mut out = self.clone();
        out.offset_ms = offset_ms;
        let has_synced = out.lines.iter().any(|l| l.time_ms.is_some());
        if has_synced {
            let mut pairs: Vec<(u64, usize, LyricLine)> = out
                .lines
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, mut l)| {
                    let t = l.time_ms.map(|t| ((t as i128 + offset_ms as i128).max(0)) as u64);
                    l.time_ms = t;
                    (t.unwrap_or(0), i, l)
                })
                .collect();
            pairs.sort_by_key(|(t, i, _)| (*t, *i));
            out.lines = pairs.into_iter().map(|(_, _, l)| l).collect();
            for t in out.translations.iter_mut() {
                t.time_ms = t.time_ms.map(|v| ((v as i128 + offset_ms as i128).max(0)) as u64);
            }
        }
        out
    }
}

/// A media source adapter. Round 1 ships the built-in `local` adapter; the
/// shape is frozen so round 2+ can add network / cloud / radio adapters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDescriptor {
    pub id: SourceId,
    pub kind: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub builtin: bool,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_serializes_camel_case() {
        assert_eq!(serde_json::to_string(&Availability::Offline).unwrap(), "\"offline\"");
    }

    #[test]
    fn track_roundtrips() {
        let t = Track {
            id: TrackId::new(),
            title: "星尘漫游".into(),
            artists: vec![ArtistRef { id: ArtistId::new(), name: "A".into() }],
            album: None,
            album_artist: None,
            genres: vec![],
            track_no: Some(1),
            disc_no: Some(1),
            year: Some(2026),
            duration_ms: 1000,
            bitrate_kbps: Some(320),
            sample_rate_hz: Some(44100),
            channels: Some(2),
            format: "mp3".into(),
            file_path: "C:/x.mp3".into(),
            folder_id: FolderId::new(),
            file_size: 123,
            cover: None,
            lyrics_available: false,
            availability: Availability::Available,
            availability_reason: None,
            play_count: 0,
            played_ms: 0,
            favorite: false,
            date_added_ms: 1,
            last_played_at_ms: None,
            source_id: "src_local".into(),
            tag_encoding: Some("gb18030".into()),
        };
        let json = serde_json::to_string(&t).unwrap();
        let back: Track = serde_json::from_str(&json).unwrap();
        assert_eq!(t, back);
        assert!(json.contains("\"tagEncoding\":\"gb18030\""));
    }
}
