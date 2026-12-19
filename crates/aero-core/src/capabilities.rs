//! Capability declaration returned by `app.getCapabilities`.
//!
//! Frontends MUST feature-detect through this object instead of hard-coding
//! assumptions about the backend build/platform. Fields marked "reserved" are
//! frozen in shape and will flip to `true` in later rounds.

use crate::models::SourceDescriptor;
use crate::protocol::API_VERSION;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioCapabilities {
    /// Output backend, e.g. `wasapi-shared` on Windows.
    pub backend: String,
    /// Shared-mode output (never takes exclusive control of the device).
    pub shared_mode: bool,
    /// Exclusive / bit-perfect output (reserved for round 2; false in round 1).
    pub exclusive_mode: bool,
    pub device_name: String,
    pub sample_rate_hz: u32,
    pub channels: u16,
    /// Device output buffer hint in milliseconds (if known).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_ms: Option<u32>,
    /// Containers/codecs actually verified in this build.
    pub decode_formats: Vec<String>,
    /// DSP hooks wired into the render pipeline in this build.
    pub dsp_hooks: Vec<String>,
    /// DSP features that are only reserved (not implemented) in this round.
    pub dsp_reserved: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LibraryCapabilities {
    pub incremental_scan: bool,
    pub background_scan: bool,
    pub cancellable_scan: bool,
    pub legacy_id3_detection: bool,
    pub offline_availability_tracking: bool,
    pub read_only_source_files: bool,
    pub cover_extraction: bool,
    pub pinyin_index_fields: bool,
    pub embedded_lyrics: bool,
    pub sidecar_lrc: bool,
    pub formats: Vec<String>,
    #[serde(default)]
    pub smart_playlists: bool,
    #[serde(default)]
    pub duplicate_detection: bool,
    #[serde(default)]
    pub file_relocation: bool,
    #[serde(default)]
    pub tag_edit_preview_undo: bool,
    #[serde(default)]
    pub playlist_import_export: bool,
    #[serde(default)]
    pub cue_splitting: bool,
    #[serde(default)]
    pub folder_cover_fallback: bool,
    #[serde(default)]
    pub original_artwork_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackCapabilities {
    pub play_pause_toggle: bool,
    pub seek: bool,
    pub next_previous: bool,
    pub volume: bool,
    pub mute: bool,
    pub modes: Vec<String>,
    pub queue_undo: bool,
    pub shuffle_fair_cycle: bool,
    pub persist_and_restore: bool,
    pub auto_skip_unplayable: bool,
    /// True gapless / crossfade is reserved for round 2.
    pub gapless: bool,
    pub crossfade: bool,
    pub replay_gain: bool,
    pub equalizer: bool,
    pub fft_analysis: bool,
    #[serde(default)]
    pub sleep_timer: bool,
    #[serde(default)]
    pub replay_gain_peak_protection: bool,
    #[serde(default)]
    pub equalizer_presets: bool,
    #[serde(default)]
    pub transition_event: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchCapabilities {
    pub hot_index: bool,
    pub pinyin: bool,
    pub initials: bool,
    pub typo_tolerance: bool,
    pub multi_entity: bool,
    pub saved_queries: bool,
    pub suggestions: bool,
    /// Versioned on-disk hot-index snapshot for fast cold start (round 3).
    #[serde(default)]
    pub snapshot: bool,
    /// Bounded TTL/LRU cache for repeated local queries (round 3).
    #[serde(default)]
    pub query_cache: bool,
}

/// Round-3 online source runtime capabilities. Honest about what is enabled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OnlineCapabilities {
    pub pluggable_sources: bool,
    /// Number of real remote music adapters compiled in (excludes the local library).
    pub remote_adapters: u32,
    pub anonymous_public_sources: bool,
    pub account_sources: bool,
    pub aggregate_search: bool,
    pub streaming_search_results: bool,
    pub bounded_query_cache: bool,
    pub cross_source_dedupe: bool,
    pub remote_playback: bool,
    pub stream_url_refresh_retry: bool,
    pub online_lyrics: bool,
    pub lyrics_provider: String,
    pub os_credential_vault: bool,
    pub credential_vault_backend: String,
    pub pure_offline_switch: bool,
    pub activity_log: bool,
    /// OAuth2 PKCE refresh engine is implemented and fault-injection tested.
    pub oauth_pkce_engine: bool,
    /// Whether a live OAuth provider is enabled (false: no registered app credentials).
    pub oauth_live_provider: bool,
    /// True only when the backend can run without any network access for local library use.
    pub local_playback_independent_of_network: bool,
}

/// Round-3 data resilience capabilities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DataCapabilities {
    pub schema_version: u32,
    pub auto_backup_before_migration: bool,
    pub manual_backup: bool,
    pub restore_from_backup: bool,
    pub corruption_recovery: bool,
    pub export_import_bundle: bool,
    pub integrity_check: bool,
    pub rebuild_derived_index: bool,
    pub mobile_shared_core: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DspCapabilities {
    pub equalizer_bands: u32,
    pub equalizer_presets: bool,
    pub custom_presets: bool,
    pub replay_gain: bool,
    pub gapless: bool,
    pub crossfade: bool,
    pub fft_analysis: bool,
    pub sleep_timer: bool,
    pub winddown: bool,
    pub offline_analysis: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CollectionCapabilities {
    pub generic_engine: bool,
    pub hoi4_adapter: bool,
    pub read_only: bool,
    pub real_install_verified: bool,
    pub synthetic_fixtures_verified: bool,
    pub online_cover_completion: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PersonalizationCapabilities {
    pub local_only: bool,
    pub explainable: bool,
    pub resettable: bool,
    pub radio_roam: bool,
    pub auto_mix: bool,
    pub theme_playlists: bool,
    pub listening_stats: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LyricsCapabilities {
    pub embedded: bool,
    pub sidecar: bool,
    pub legacy_encoding_detection: bool,
    pub translations: bool,
    pub per_track_offset: bool,
    pub timeline_events: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SystemMediaCapabilities {
    /// Windows SMTC / macOS Now Playing / MPRIS bridge.
    pub system_media_controls: bool,
    /// The event model exposes the metadata + command bridge points needed to
    /// attach SMTC in round 2 without changing the protocol.
    pub smtc_metadata_hooks: bool,
    pub smtc_command_hooks: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityLimits {
    pub max_queue_length: u32,
    pub max_playlist_name_chars: u32,
    pub max_cover_bytes: u64,
    pub search_default_limit: u32,
    pub search_max_limit: u32,
    pub undo_depth: u32,
}

impl Default for CapabilityLimits {
    fn default() -> Self {
        Self {
            max_queue_length: 100_000,
            max_playlist_name_chars: 120,
            max_cover_bytes: 8 * 1024 * 1024,
            search_default_limit: 50,
            search_max_limit: 500,
            undo_depth: crate::queue::MAX_UNDO_DEPTH as u32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub api_version: String,
    pub app_version: String,
    pub platform: String,
    pub transports: Vec<String>,
    pub audio: AudioCapabilities,
    pub library: LibraryCapabilities,
    pub playback: PlaybackCapabilities,
    pub system_media: SystemMediaCapabilities,
    pub sources: Vec<SourceDescriptor>,
    pub limits: CapabilityLimits,
    #[serde(default)]
    pub search: SearchCapabilities,
    #[serde(default)]
    pub dsp: DspCapabilities,
    #[serde(default)]
    pub collections: CollectionCapabilities,
    #[serde(default)]
    pub personalization: PersonalizationCapabilities,
    #[serde(default)]
    pub lyrics: LyricsCapabilities,
    #[serde(default)]
    pub online: OnlineCapabilities,
    #[serde(default)]
    pub data: DataCapabilities,
}

impl Capabilities {
    /// Capabilities that do not depend on runtime probing. The service fills in
    /// live audio device data afterwards.
    pub fn baseline(platform: &str) -> Self {
        Self {
            api_version: API_VERSION.to_string(),
            app_version: crate::protocol::APP_VERSION.to_string(),
            platform: platform.to_string(),
            transports: vec!["stdio".into(), "tcp-loopback".into()],
            audio: AudioCapabilities {
                backend: "unknown".into(),
                shared_mode: true,
                exclusive_mode: false,
                device_name: String::new(),
                sample_rate_hz: 0,
                channels: 0,
                buffer_ms: None,
                decode_formats: vec![
                    "mp3".into(),
                    "flac".into(),
                    "m4a".into(),
                    "aac".into(),
                    "ogg".into(),
                    "oga".into(),
                    "opus".into(),
                    "wav".into(),
                ],
                dsp_hooks: vec![
                    "gain".into(), "mute".into(), "volume_ramp".into(), "replay_gain".into(),
                    "equalizer".into(), "crossfade".into(), "gapless".into(), "fft_analysis".into(),
                    "winddown".into(),
                ],
                dsp_reserved: vec![],
            },
            library: LibraryCapabilities {
                incremental_scan: true,
                background_scan: true,
                cancellable_scan: true,
                legacy_id3_detection: true,
                offline_availability_tracking: true,
                read_only_source_files: true,
                cover_extraction: true,
                pinyin_index_fields: true,
                embedded_lyrics: true,
                sidecar_lrc: true,
                formats: vec!["mp3".into(), "flac".into(), "m4a".into(), "aac".into(), "ogg".into(), "oga".into(), "opus".into(), "wav".into()],
                smart_playlists: true,
                duplicate_detection: true,
                file_relocation: true,
                tag_edit_preview_undo: true,
                playlist_import_export: true,
                cue_splitting: false,
                folder_cover_fallback: true,
                original_artwork_fallback: true,
            },
            playback: PlaybackCapabilities {
                play_pause_toggle: true,
                seek: true,
                next_previous: true,
                volume: true,
                mute: true,
                modes: vec!["sequential".into(), "repeatAll".into(), "repeatOne".into(), "shuffle".into()],
                queue_undo: true,
                shuffle_fair_cycle: true,
                persist_and_restore: true,
                auto_skip_unplayable: true,
                gapless: true,
                crossfade: true,
                replay_gain: true,
                equalizer: true,
                fft_analysis: true,
                sleep_timer: true,
                replay_gain_peak_protection: true,
                equalizer_presets: true,
                transition_event: true,
            },
            system_media: SystemMediaCapabilities {
                system_media_controls: false,
                smtc_metadata_hooks: true,
                smtc_command_hooks: true,
            },
            sources: vec![],
            limits: CapabilityLimits::default(),
            search: SearchCapabilities {
                hot_index: true, pinyin: true, initials: true, typo_tolerance: true,
                multi_entity: true, saved_queries: true, suggestions: true, snapshot: true, query_cache: true,
            },
            dsp: DspCapabilities {
                equalizer_bands: 10, equalizer_presets: true, custom_presets: true,
                replay_gain: true, gapless: true, crossfade: true, fft_analysis: true,
                sleep_timer: true, winddown: true, offline_analysis: true,
            },
            collections: CollectionCapabilities {
                generic_engine: true, hoi4_adapter: true, read_only: true,
                real_install_verified: false, synthetic_fixtures_verified: true,
                online_cover_completion: false,
            },
            personalization: PersonalizationCapabilities {
                local_only: true, explainable: true, resettable: true, radio_roam: true,
                auto_mix: true, theme_playlists: true, listening_stats: true,
            },
            lyrics: LyricsCapabilities {
                embedded: true, sidecar: true, legacy_encoding_detection: true,
                translations: true, per_track_offset: true, timeline_events: true,
            },
            online: OnlineCapabilities {
                pluggable_sources: true, remote_adapters: 5, anonymous_public_sources: true, account_sources: true,
                aggregate_search: true, streaming_search_results: true, bounded_query_cache: true, cross_source_dedupe: true,
                remote_playback: true, stream_url_refresh_retry: true, online_lyrics: true, lyrics_provider: "lrclib".into(),
                os_credential_vault: true, credential_vault_backend: "unknown".into(), pure_offline_switch: true, activity_log: true,
                oauth_pkce_engine: true, oauth_live_provider: false, local_playback_independent_of_network: true,
            },
            data: DataCapabilities {
                schema_version: 0, auto_backup_before_migration: true, manual_backup: true, restore_from_backup: true,
                corruption_recovery: true, export_import_bundle: true, integrity_check: true, rebuild_derived_index: true, mobile_shared_core: true,
            },
        }
    }
}
