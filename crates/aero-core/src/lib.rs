//! # aero-core
//!
//! Pure, I/O-free foundation of Aero Music:
//!
//! * [`ids`] — stable, prefixed entity identifiers.
//! * [`models`] — the unified domain model (track, artist, album, playlist,
//!   history, folder, radio, lyrics, source adapter, …).
//! * [`queue`] — playback queue state machine: atomic edits, undo, play modes,
//!   fair shuffle, navigation.
//! * [`state`] — authoritative playback / settings / view / auth / app state
//!   (the single source of truth shape).
//! * [`protocol`] — frozen JSON wire envelopes, error codes, event & method names.
//! * [`capabilities`] — capability declaration + limits.
//!
//! This crate performs no file, database, audio or network I/O so it can be
//! reused unchanged by the desktop shell, the mobile binding and tests.

pub mod capabilities;
pub mod ids;
pub mod models;
pub mod protocol;
pub mod queue;
pub mod state;

pub use capabilities::*;
pub use ids::*;
pub use models::*;
pub use protocol::*;
pub use queue::*;
pub use state::*;
