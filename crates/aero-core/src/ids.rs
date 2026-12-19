//! Strongly typed, stable identifiers.
//!
//! All entity ids are opaque, prefixed strings so that they are self-describing
//! in protocol traces while remaining cheap to store and compare. Ids are
//! generated with UUID v4 and are stable for the lifetime of the entity — in
//! particular a track keeps its id when its storage medium goes offline.

use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Generate a fresh, globally unique id with the entity prefix.
            pub fn new() -> Self {
                Self(format!(concat!($prefix, "_{}"), Uuid::new_v4().simple()))
            }
            /// Borrow the raw id string.
            pub fn as_str(&self) -> &str {
                &self.0
            }
            /// Wrap an already stored id without validation.
            pub fn from_raw(value: impl Into<String>) -> Self {
                Self(value.into())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_string())
            }
        }
        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
    };
}

id_type!(
    /// Stable identifier of a track in the unified library (independent of file presence).
    TrackId, "trk"
);
id_type!(
    /// Stable identifier of an artist.
    ArtistId, "art"
);
id_type!(
    /// Stable identifier of an album.
    AlbumId, "alb"
);
id_type!(
    /// Stable identifier of a genre.
    GenreId, "gen"
);
id_type!(
    /// Stable identifier of a playlist.
    PlaylistId, "pls"
);
id_type!(
    /// Stable identifier of an authorized folder / library root.
    FolderId, "fld"
);
id_type!(
    /// Stable identifier of a generated radio station definition.
    RadioId, "rad"
);
id_type!(
    /// Stable identifier of a cover record. The raw id is the content hash, not a UUID.
    CoverId, "cov"
);
id_type!(
    /// Stable identifier of a media source adapter (e.g. `local`).
    SourceId, "src"
);

impl CoverId {
    /// Cover ids are content-addressed: `cov_<sha256-hex-prefix>`.
    pub fn from_content_hash(hex_hash: &str) -> Self {
        Self(format!("cov_{hex_hash}"))
    }
}

impl SourceId {
    pub fn local() -> Self {
        Self("src_local".to_string())
    }
}

/// Monotonically increasing identifier of an entry inside the playback queue.
/// Queue entry uids stay stable when the queue is reordered.
pub type QueueUid = u64;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_prefixed_and_unique() {
        let a = TrackId::new();
        let b = TrackId::new();
        assert!(a.as_str().starts_with("trk_"));
        assert_ne!(a, b);
        let pls = PlaylistId::new();
        assert!(pls.as_str().starts_with("pls_"));
    }

    #[test]
    fn ids_roundtrip_as_transparent_strings() {
        let id = TrackId::from_raw("trk_abc");
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, "\"trk_abc\"");
        let back: TrackId = serde_json::from_str(&json).unwrap();
        assert_eq!(id, back);
    }
}
