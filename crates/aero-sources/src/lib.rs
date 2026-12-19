//! # aero-sources
//!
//! Pluggable, honest online music sources for Aero Music (round 3).
//!
//! * Real adapters only call documented official APIs: Navidrome/OpenSubsonic
//!   (user-authorised salted-token session), Audius public API, Deezer public
//!   API (official previews), Apple iTunes Search API (official previews),
//!   Internet Archive public APIs, plus LRCLIB for online lyrics.
//! * Secrets live only in the OS credential vault (`vault`), never in SQLite,
//!   logs, events or build output. `error::redact` is a second line of defence.
//! * Everything the frontend sees uses the unified `model::*` domain types.
//! * `hub::SourceHub` owns accounts, bounded TTL/LRU search caches, concurrent
//!   aggregate search workers, bounded audio download cache with stream-URL
//!   refresh, artwork proxy, lyrics and an explainable outbound activity log.

pub mod adapters;
pub mod cache;
pub mod error;
pub mod http;
pub mod hub;
pub mod lyrics;
pub mod model;
pub mod oauth;
pub mod vault;

pub use error::{redact, SourceError, SourceResult};
pub use hub::SourceHub;
pub use model::*;
