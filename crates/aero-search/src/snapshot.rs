//! Versioned, checksummed, deterministic binary snapshot for [`SearchIndex`].
//!
//! The snapshot stores the complete precomputed index (normalized stored
//! documents, trigram/short posting tables, single-character rank lists and the
//! vocabulary + BK-tree adjacency) so a cold process never re-runs tokenization,
//! normalization, pinyin conversion, ranking precompute or BK-tree insertion.
//! Encoded documents are materialized lazily from the validated payload on
//! first access; this is pure deserialization, never recomputation.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{
    AStr, BkEdge, CharHit, CharRankTable, EntityKind, PostingTable, SearchIndex, StoredDoc, StoredSrc, Vocab,
};

/// Magic bytes at the start of every snapshot file.
pub const SNAPSHOT_MAGIC: &[u8; 8] = b"AEROSNAP";
/// Current snapshot format version.
pub const SNAPSHOT_FORMAT_VERSION: u32 = 1;

const HEADER_LEN: usize = 48;
const NONE_LEN: u32 = u32::MAX;

/// Errors returned when writing, reading or validating a snapshot. Corrupt or
/// hostile input is always reported as an error, never as a panic.
#[derive(Debug)]
pub enum SnapshotError {
    Io(io::Error),
    InvalidMagic,
    UnsupportedVersion(u32),
    InvalidHeader(String),
    Truncated { expected: u64, actual: u64 },
    TrailingBytes { expected: u64, actual: u64 },
    HeaderChecksumMismatch { expected: u32, actual: u32 },
    PayloadChecksumMismatch { expected: u32, actual: u32 },
    Corrupt(String),
    FingerprintMismatch { expected: String, found: String },
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "snapshot I/O error: {e}"),
            Self::InvalidMagic => write!(f, "invalid snapshot magic"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported snapshot format version {v} (supported: {SNAPSHOT_FORMAT_VERSION})"),
            Self::InvalidHeader(s) => write!(f, "invalid snapshot header: {s}"),
            Self::Truncated { expected, actual } => write!(f, "truncated snapshot: expected {expected} bytes, got {actual}"),
            Self::TrailingBytes { expected, actual } => write!(f, "snapshot has {} trailing bytes (expected {expected}, got {actual})", actual.saturating_sub(*expected)),
            Self::HeaderChecksumMismatch { expected, actual } => write!(f, "snapshot header checksum mismatch: expected {expected:08x}, got {actual:08x}"),
            Self::PayloadChecksumMismatch { expected, actual } => write!(f, "snapshot payload checksum mismatch: expected {expected:08x}, got {actual:08x}"),
            Self::Corrupt(s) => write!(f, "corrupt snapshot payload: {s}"),
            Self::FingerprintMismatch { expected, found } => write!(f, "snapshot fingerprint mismatch: expected {expected:?}, found {found:?}"),
        }
    }
}

impl std::error::Error for SnapshotError {}

impl From<io::Error> for SnapshotError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

/// Metadata and timing statistics for a saved or loaded snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotMeta {
    pub format_version: u32,
    pub created_at_unix_ms: u64,
    pub fingerprint: String,
    pub payload_crc32: u32,
    pub file_bytes: u64,
    pub payload_bytes: u64,
    pub docs: usize,
    pub tracks: usize,
    pub terms: usize,
    pub grams: usize,
    pub vocabulary: usize,
    /// Snapshot file read time (0 for a freshly saved snapshot).
    pub read_ms: f64,
    /// Header validation + full payload CRC32 verification time.
    pub checksum_ms: f64,
    /// Table decoding / index assembly time (documents stay lazily decoded).
    pub decode_ms: f64,
    /// Total `load_snapshot` wall time.
    pub load_ms: f64,
}

impl SnapshotMeta {
    /// Lower-case hex CRC32 of the payload (deterministic for the same docs).
    pub fn checksum_hex(&self) -> String {
        format!("{:08x}", self.payload_crc32)
    }

    fn missing(fingerprint: &str, stats: &crate::SearchStats) -> Self {
        Self {
            format_version: SNAPSHOT_FORMAT_VERSION,
            created_at_unix_ms: 0,
            fingerprint: fingerprint.to_string(),
            payload_crc32: 0,
            file_bytes: 0,
            payload_bytes: 0,
            docs: stats.docs,
            tracks: stats.tracks,
            terms: stats.terms,
            grams: stats.grams,
            vocabulary: stats.vocabulary,
            read_ms: 0.0,
            checksum_ms: 0.0,
            decode_ms: 0.0,
            load_ms: 0.0,
        }
    }
}

/// Result of [`SearchIndex::load_or_build`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadOutcome {
    /// True when the index came from a validated fingerprint-matching snapshot.
    pub loaded_from_snapshot: bool,
    /// Why the snapshot was not used (None when loaded from snapshot).
    pub rebuilt_reason: Option<String>,
    /// Snapshot metadata for the loaded file, or the freshly saved file.
    /// When the rebuild could not be saved, `file_bytes == 0`.
    pub meta: SnapshotMeta,
    /// Total elapsed for the load or rebuild+save operation.
    pub load_ms: f64,
    /// `from_docs` build time (0 when loaded from snapshot).
    pub build_ms: f64,
    /// Snapshot save time (0 when loaded from snapshot).
    pub save_ms: f64,
    /// Whether a rebuilt index was successfully persisted.
    pub saved: bool,
    pub save_error: Option<String>,
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn now_unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Binary payload encoding
// ---------------------------------------------------------------------------

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}
fn put_opt_str(out: &mut Vec<u8>, s: &Option<AStr>) {
    match s {
        None => put_u32(out, NONE_LEN),
        Some(v) => {
            put_u32(out, v.len() as u32);
            out.extend_from_slice(v.as_bytes());
        }
    }
}
fn put_strs(out: &mut Vec<u8>, v: &[AStr]) {
    put_u32(out, v.len() as u32);
    for s in v {
        put_u32(out, s.len() as u32);
        out.extend_from_slice(s.as_bytes());
    }
}
fn kind_code(kind: EntityKind) -> u8 {
    match kind {
        EntityKind::Track => 0,
        EntityKind::Artist => 1,
        EntityKind::Album => 2,
        EntityKind::Genre => 3,
        EntityKind::Playlist => 4,
        EntityKind::Radio => 5,
        EntityKind::Folder => 6,
        EntityKind::Lyrics => 7,
    }
}
fn kind_from_code(code: u8) -> Result<EntityKind, SnapshotError> {
    Ok(match code {
        0 => EntityKind::Track,
        1 => EntityKind::Artist,
        2 => EntityKind::Album,
        3 => EntityKind::Genre,
        4 => EntityKind::Playlist,
        5 => EntityKind::Radio,
        6 => EntityKind::Folder,
        7 => EntityKind::Lyrics,
        other => return Err(SnapshotError::Corrupt(format!("invalid entity kind {other}"))),
    })
}

/// One-byte document flag word: bits 0/1 = available/favorite, bits 2..4 = kind.
pub(crate) fn encode_flags(doc: &StoredDoc) -> u8 {
    let src = &doc.src;
    let mut flags = kind_code(src.kind) << 2;
    if src.available {
        flags |= 1;
    }
    if src.favorite {
        flags |= 2;
    }
    flags
}

/// Encode one stored document into the compact deterministic doc record.
pub(crate) fn encode_stored_doc(doc: &StoredDoc, out: &mut Vec<u8>) {
    let src = &doc.src;
    let flags = encode_flags(doc);
    out.push(flags);
    put_str(out, &src.id);
    put_str(out, &src.title);
    put_opt_str(out, &src.subtitle);
    put_opt_str(out, &src.track_id);
    put_str(out, &src.title_pinyin);
    put_str(out, &src.title_initials);
    put_strs(out, &src.artists);
    put_str(out, &src.artist_pinyin);
    put_str(out, &src.artist_initials);
    put_opt_str(out, &src.album);
    put_str(out, &src.album_pinyin);
    put_strs(out, &src.genres);
    put_opt_str(out, &src.lyrics);
    put_opt_str(out, &src.path);
    put_opt_str(out, &src.playlist);
    put_strs(out, &src.aliases);
    put_opt_str(out, &src.artist_id);
    put_opt_str(out, &src.album_id);
    put_opt_str(out, &src.genre_id);
    put_opt_str(out, &src.folder_id);
    // Derived / normalized data is persisted verbatim (never recomputed).
    put_str(out, &doc.n_title);
    put_strs(out, &doc.n_artists);
    put_str(out, &doc.n_artist_all);
    put_str(out, &doc.n_album);
    put_strs(out, &doc.n_genres);
    put_str(out, &doc.n_lyrics);
    put_str(out, &doc.n_path);
    put_str(out, &doc.n_playlist);
    put_strs(out, &doc.n_aliases);
    put_str(out, &doc.n_subtitle);
    put_str(out, &doc.title_py);
    put_str(out, &doc.title_ini);
    put_str(out, &doc.artist_py);
    put_str(out, &doc.artist_ini);
    put_str(out, &doc.album_py);
}

/// Encode a slice of stored documents into `(docs_bytes, doc_offsets)`.
pub(crate) fn encode_docs(stored: &[StoredDoc]) -> (Vec<u8>, Vec<u32>) {
    let mut raw = Vec::with_capacity(stored.len().saturating_mul(320));
    let mut offsets = Vec::with_capacity(stored.len() + 1);
    offsets.push(0u32);
    for doc in stored {
        encode_stored_doc(doc, &mut raw);
        offsets.push(raw.len() as u32);
    }
    (raw, offsets)
}

struct DocReader<'a> {
    b: &'a [u8],
    pos: usize,
}
impl<'a> DocReader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], SnapshotError> {
        let end = self.pos.checked_add(n).ok_or_else(|| SnapshotError::Corrupt("doc length overflow".into()))?;
        if end > self.b.len() {
            return Err(SnapshotError::Corrupt("document record truncated".into()));
        }
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, SnapshotError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, SnapshotError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn string(&mut self) -> Result<AStr, SnapshotError> {
        let len = self.u32()?;
        if len == NONE_LEN {
            return Err(SnapshotError::Corrupt("unexpected null string".into()));
        }
        let s = self.take(len as usize)?;
        std::str::from_utf8(s).map(AStr::from).map_err(|_| SnapshotError::Corrupt("invalid UTF-8 in document string".into()))
    }
    fn opt_string(&mut self) -> Result<Option<AStr>, SnapshotError> {
        let len = self.u32()?;
        if len == NONE_LEN {
            return Ok(None);
        }
        let s = self.take(len as usize)?;
        std::str::from_utf8(s).map(|v| Some(AStr::from(v))).map_err(|_| SnapshotError::Corrupt("invalid UTF-8 in document string".into()))
    }
    fn strings(&mut self) -> Result<Vec<AStr>, SnapshotError> {
        let n = self.u32()? as usize;
        if n > self.b.len().saturating_sub(self.pos) / 4 {
            return Err(SnapshotError::Corrupt("document string list overruns record".into()));
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.string()?);
        }
        Ok(out)
    }
}

/// Decode one lazily-materialized stored document from the snapshot payload.
pub(crate) fn decode_stored_doc(raw: &[u8], offsets: &[u32], di: usize) -> Result<StoredDoc, SnapshotError> {
    if di + 1 >= offsets.len() {
        return Err(SnapshotError::Corrupt("document index out of range".into()));
    }
    let s = offsets[di] as usize;
    let e = offsets[di + 1] as usize;
    if s > e || e > raw.len() {
        return Err(SnapshotError::Corrupt("document extent out of range".into()));
    }
    let mut r = DocReader::new(&raw[s..e]);
    let flags = r.u8()?;
    let kind = kind_from_code(flags >> 2)?;
    let available = flags & 1 != 0;
    let favorite = flags & 2 != 0;
    let src = StoredSrc {
        id: r.string()?,
        kind,
        title: r.string()?,
        subtitle: r.opt_string()?,
        track_id: r.opt_string()?,
        title_pinyin: r.string()?,
        title_initials: r.string()?,
        artists: r.strings()?,
        artist_pinyin: r.string()?,
        artist_initials: r.string()?,
        album: r.opt_string()?,
        album_pinyin: r.string()?,
        genres: r.strings()?,
        lyrics: r.opt_string()?,
        path: r.opt_string()?,
        playlist: r.opt_string()?,
        aliases: r.strings()?,
        available,
        favorite,
        artist_id: r.opt_string()?,
        album_id: r.opt_string()?,
        genre_id: r.opt_string()?,
        folder_id: r.opt_string()?,
        ..StoredSrc::default()
    };
    let doc = StoredDoc {
        src,
        n_title: r.string()?,
        n_artists: r.strings()?,
        n_artist_all: r.string()?,
        n_album: r.string()?,
        n_genres: r.strings()?,
        n_lyrics: r.string()?,
        n_path: r.string()?,
        n_playlist: r.string()?,
        n_aliases: r.strings()?,
        n_subtitle: r.string()?,
        title_py: r.string()?,
        title_ini: r.string()?,
        artist_py: r.string()?,
        artist_ini: r.string()?,
        album_py: r.string()?,
    };
    if r.pos != r.b.len() {
        return Err(SnapshotError::Corrupt("trailing bytes inside document record".into()));
    }
    Ok(doc)
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }
    fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.pos)
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], SnapshotError> {
        let end = self.pos.checked_add(n).ok_or_else(|| SnapshotError::Corrupt("payload length overflow".into()))?;
        if end > self.b.len() {
            return Err(SnapshotError::Corrupt("payload section truncated".into()));
        }
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn ensure(&self, count: usize, min_elem: usize, what: &str) -> Result<(), SnapshotError> {
        let bytes = count.checked_mul(min_elem).ok_or_else(|| SnapshotError::Corrupt(format!("{what} count overflow")))?;
        if bytes > self.remaining() {
            return Err(SnapshotError::Corrupt(format!("{what} count exceeds payload size")));
        }
        Ok(())
    }
    fn u32(&mut self) -> Result<u32, SnapshotError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u64(&mut self) -> Result<u64, SnapshotError> {
        let s = self.take(8)?;
        Ok(u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    }
}

fn to_u32(v: usize, what: &str) -> Result<u32, SnapshotError> {
    u32::try_from(v).map_err(|_| SnapshotError::Corrupt(format!("{what} does not fit in u32")))
}

fn decode_u32_vec(r: &mut Reader, count: usize, what: &str) -> Result<Vec<u32>, SnapshotError> {
    r.ensure(count, 4, what)?;
    let bytes = r.take(count * 4)?;
    let mut out = Vec::with_capacity(count);
    let mut chunks = bytes.chunks_exact(8);
    for c in &mut chunks {
        let v = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        out.push(v as u32);
        out.push((v >> 32) as u32);
    }
    if let [c0, c1, c2, c3] = chunks.remainder() {
        out.push(u32::from_le_bytes([*c0, *c1, *c2, *c3]));
    }
    Ok(out)
}

fn decode_posting(r: &mut Reader, n_keys: usize, pool_len: usize, what: &str) -> Result<PostingTable, SnapshotError> {
    r.ensure(n_keys, 8, what)?;
    let key_bytes = r.take(n_keys * 8)?;
    let mut keys = Vec::with_capacity(n_keys);
    for s in key_bytes.chunks_exact(8) {
        keys.push(u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]));
    }
    let starts = decode_u32_vec(r, n_keys + 1, what)?;
    let pool = decode_u32_vec(r, pool_len, what)?;
    PostingTable::from_parts(keys, starts, pool).map_err(SnapshotError::Corrupt)
}

fn decode_char_rank(r: &mut Reader, n_keys: usize, n_hits: usize, docs_count: usize) -> Result<CharRankTable, SnapshotError> {
    let raw_chars = decode_u32_vec(r, n_keys, "char rank keys")?;
    let counts = decode_u32_vec(r, n_keys, "char rank counts")?;
    let mut chars = Vec::with_capacity(n_keys);
    let mut starts = Vec::with_capacity(n_keys + 1);
    starts.push(0u32);
    let mut total: u32 = 0;
    for (i, &cp) in raw_chars.iter().enumerate() {
        let c = char::from_u32(cp).ok_or_else(|| SnapshotError::Corrupt(format!("invalid char rank key {cp:#x}")))?;
        chars.push(c);
        total = total.checked_add(counts[i]).ok_or_else(|| SnapshotError::Corrupt("char rank hit count overflow".into()))?;
        starts.push(total);
    }
    if total as usize != n_hits {
        return Err(SnapshotError::Corrupt(format!("char rank hit count mismatch: table says {total}, preamble says {n_hits}")));
    }
    let packed = decode_u32_vec(r, n_hits, "char rank packed hits")?;
    let scores = decode_u32_vec(r, n_hits, "char rank score")?;
    let mut hits = Vec::with_capacity(n_hits);
    for (p, s) in packed.into_iter().zip(scores) {
        let idx = p >> 4;
        if idx as usize >= docs_count {
            return Err(SnapshotError::Corrupt("char rank document index out of range".into()));
        }
        hits.push(CharHit { idx, score: f32::from_bits(s), code: (p & 0x0f) as u8 });
    }
    CharRankTable::from_parts(chars, starts, hits).map_err(SnapshotError::Corrupt)
}

fn decode_vocab(
    r: &mut Reader,
    n: usize,
    token_bytes_len: usize,
    doc_posts_len: usize,
) -> Result<Vocab, SnapshotError> {
    let token_starts = decode_u32_vec(r, n + 1, "vocab token starts")?;
    r.ensure(token_bytes_len, 1, "vocab token bytes")?;
    let token_bytes_src = r.take(token_bytes_len)?;
    let token_bytes_str = std::str::from_utf8(token_bytes_src).map_err(|_| SnapshotError::Corrupt("invalid UTF-8 in vocabulary".into()))?;
    if token_starts.first().copied() != Some(0) || token_starts.last().copied().map(|v| v as usize) != Some(token_bytes_len) {
        return Err(SnapshotError::Corrupt("vocabulary token offsets inconsistent".into()));
    }
    let mut prev = 0u32;
    for &s in &token_starts {
        if s < prev || s as usize > token_bytes_len || !token_bytes_str.is_char_boundary(s as usize) {
            return Err(SnapshotError::Corrupt("vocabulary token offsets not monotonic".into()));
        }
        prev = s;
    }
    let doc_starts = decode_u32_vec(r, n + 1, "vocab doc starts")?;
    if doc_starts.first().copied() != Some(0) || doc_starts.last().copied().map(|v| v as usize) != Some(doc_posts_len) {
        return Err(SnapshotError::Corrupt("vocabulary doc offsets inconsistent".into()));
    }
    let mut prev = 0u32;
    for &s in &doc_starts {
        if s < prev || s as usize > doc_posts_len {
            return Err(SnapshotError::Corrupt("vocabulary doc offsets not monotonic".into()));
        }
        prev = s;
    }
    let doc_pool = decode_u32_vec(r, doc_posts_len, "vocab doc postings")?;
    Ok(Vocab { token_bytes: token_bytes_str.to_owned(), token_starts, doc_pool, doc_starts })
}

impl SearchIndex {
    /// Serialize the complete index payload (deterministic for the same docs).
    fn encode_payload(&self) -> Result<Vec<u8>, SnapshotError> {
        let docs_count = self.docs.len();
        let n_vocab = self.vocab.len();
        if docs_count >= (1usize << 28) {
            return Err(SnapshotError::Corrupt("too many documents for packed char rank hits".into()));
        }
        let tri = &self.tri;
        let short = &self.short;
        let cr = &self.char_rank;
        let docs_bytes = self.docs_raw.get(self.docs_base..).ok_or_else(|| SnapshotError::Corrupt("in-memory document base out of range".into()))?;
        if self.doc_offsets.len() != docs_count + 1 || self.doc_offsets.last().copied() != Some(docs_bytes.len() as u32) {
            return Err(SnapshotError::Corrupt("in-memory document offsets inconsistent".into()));
        }
        if self.doc_flags.len() != docs_count {
            return Err(SnapshotError::Corrupt("in-memory document flags inconsistent".into()));
        }
        if tri.starts.len() != tri.keys.len() + 1 || short.starts.len() != short.keys.len() + 1 {
            return Err(SnapshotError::Corrupt("in-memory posting offsets inconsistent".into()));
        }
        if cr.starts.len() != cr.chars.len() + 1 {
            return Err(SnapshotError::Corrupt("in-memory char rank offsets inconsistent".into()));
        }
        if self.bk_offsets.len() != n_vocab + 1 || self.vocab.token_starts.len() != n_vocab + 1 {
            return Err(SnapshotError::Corrupt("in-memory vocabulary offsets inconsistent".into()));
        }
        if self.vocab.doc_starts.len() != n_vocab + 1 {
            return Err(SnapshotError::Corrupt("in-memory vocabulary doc offsets inconsistent".into()));
        }
        if self.doc_offsets.iter().any(|&v| v as usize > docs_bytes.len()) {
            return Err(SnapshotError::Corrupt("in-memory document offsets out of range".into()));
        }
        let cap = 64
            + tri.keys.len() * 8
            + (tri.keys.len() + 1 + tri.pool.len()) * 4
            + short.keys.len() * 8
            + (short.keys.len() + 1 + short.pool.len()) * 4
            + cr.chars.len() * 8
            + cr.hits.len() * 8
            + (n_vocab + 1) * 8
            + self.vocab.token_bytes.len()
            + (n_vocab + 1) * 4
            + self.vocab.doc_pool.len() * 4
            + (n_vocab + 1) * 4
            + self.bk_edges.len() * 8
            + self.bk_roots.len() * 8
            + (docs_count + 1) * 4
            + docs_count
            + docs_bytes.len();
        let mut out = Vec::with_capacity(cap);
        // Preamble: counts for every section.
        for v in [
            docs_count,
            self.track_count,
            tri.keys.len(),
            tri.pool.len(),
            short.keys.len(),
            short.pool.len(),
            cr.chars.len(),
            cr.hits.len(),
            n_vocab,
            self.vocab.token_bytes.len(),
            self.vocab.doc_pool.len(),
            self.bk_edges.len(),
            self.bk_roots.len(),
        ] {
            put_u32(&mut out, to_u32(v, "snapshot count")?);
        }
        put_u64(&mut out, docs_bytes.len() as u64);

        // Trigram and short-query posting tables.
        for table in [tri, short] {
            for &k in &table.keys {
                put_u64(&mut out, k);
            }
            for &s in &table.starts {
                put_u32(&mut out, s);
            }
            for &p in &table.pool {
                put_u32(&mut out, p);
            }
        }

        // Single-character rank lists.
        for &c in &cr.chars {
            put_u32(&mut out, c as u32);
        }
        for i in 0..cr.chars.len() {
            put_u32(&mut out, cr.starts[i + 1] - cr.starts[i]);
        }
        for h in &cr.hits {
            put_u32(&mut out, (h.idx << 4) | (h.code as u32 & 0x0f));
        }
        for h in &cr.hits {
            put_u32(&mut out, h.score.to_bits());
        }

        // Vocabulary: token byte arena + token offsets, doc postings + offsets.
        for &s in &self.vocab.token_starts {
            put_u32(&mut out, s);
        }
        out.extend_from_slice(self.vocab.token_bytes.as_bytes());
        for &s in &self.vocab.doc_starts {
            put_u32(&mut out, s);
        }
        for &d in &self.vocab.doc_pool {
            put_u32(&mut out, d);
        }

        // BK-tree adjacency (CSR) and length roots.
        for &o in &self.bk_offsets {
            put_u32(&mut out, o);
        }
        for e in &self.bk_edges {
            put_u32(&mut out, e.dist);
            put_u32(&mut out, e.child);
        }
        let mut roots: Vec<(usize, usize)> = self.bk_roots.iter().map(|(&l, &n)| (l, n)).collect();
        roots.sort_unstable();
        for (len, node) in roots {
            put_u32(&mut out, to_u32(len, "bk root length")?);
            put_u32(&mut out, to_u32(node, "bk root node")?);
        }

        // Documents: offsets + raw encoded document records.
        for &o in &self.doc_offsets {
            put_u32(&mut out, o);
        }
        out.extend_from_slice(&self.doc_flags);
        out.extend_from_slice(docs_bytes);
        Ok(out)
    }

    /// Atomically write a versioned, checksummed snapshot of the complete
    /// index to `path`. The caller owns `fingerprint` (for example
    /// `libraryRevision:schema:docCount`); it is stored and later compared by
    /// [`Self::load_or_build`]. Writing goes to a unique temporary file in the
    /// same directory, is flushed + fsynced, then renamed over `path`.
    pub fn save_snapshot(&self, path: &Path, fingerprint: &str) -> Result<SnapshotMeta, SnapshotError> {
        let payload = self.encode_payload()?;
        let fp = fingerprint.as_bytes();
        let fp_len = to_u32(fp.len(), "fingerprint length")?;
        let created_at_unix_ms = now_unix_ms();
        let payload_len = payload.len() as u64;
        let payload_crc32 = crc32fast::hash(&payload);

        let mut header = [0u8; HEADER_LEN];
        header[0..8].copy_from_slice(SNAPSHOT_MAGIC);
        header[8..12].copy_from_slice(&SNAPSHOT_FORMAT_VERSION.to_le_bytes());
        header[12..16].copy_from_slice(&0u32.to_le_bytes()); // flags
        header[16..24].copy_from_slice(&created_at_unix_ms.to_le_bytes());
        header[24..32].copy_from_slice(&payload_len.to_le_bytes());
        header[32..36].copy_from_slice(&payload_crc32.to_le_bytes());
        header[36..40].copy_from_slice(&fp_len.to_le_bytes());
        // header[40..44] = header/meta checksum (computed below)
        header[44..48].copy_from_slice(&0u32.to_le_bytes()); // reserved

        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&header[0..40]);
        hasher.update(&header[44..48]);
        hasher.update(fp);
        let meta_crc32 = hasher.finalize();
        header[40..44].copy_from_slice(&meta_crc32.to_le_bytes());

        let mut bytes = Vec::with_capacity(HEADER_LEN + fp.len() + payload.len());
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(fp);
        bytes.extend_from_slice(&payload);
        let file_bytes = bytes.len() as u64;
        write_atomic(path, &bytes)?;
        Ok(SnapshotMeta {
            format_version: SNAPSHOT_FORMAT_VERSION,
            created_at_unix_ms,
            fingerprint: fingerprint.to_string(),
            payload_crc32,
            file_bytes,
            payload_bytes: payload_len,
            docs: self.docs.len(),
            tracks: self.track_count,
            terms: self.vocab.len(),
            grams: self.tri.len(),
            vocabulary: self.vocab.len(),
            read_ms: 0.0,
            checksum_ms: 0.0,
            decode_ms: 0.0,
            load_ms: 0.0,
        })
    }

    /// Load and fully validate a snapshot, restoring the precomputed index.
    /// Magic, format version, header checksum, payload length, trailing bytes
    /// and payload CRC32 are checked before any table is decoded. A file whose
    /// stored fingerprint differs is still structurally loadable here; use
    /// [`Self::load_snapshot_checked`] or [`Self::load_or_build`] to enforce it.
    pub fn load_snapshot(path: &Path) -> Result<(SearchIndex, SnapshotMeta), SnapshotError> {
        let started = Instant::now();
        let bytes = fs::read(path)?;
        let read_ms = elapsed_ms(started);
        let (index, mut meta) = Self::decode_snapshot_bytes(bytes)?;
        meta.read_ms = read_ms;
        meta.load_ms = elapsed_ms(started);
        Ok((index, meta))
    }

    /// Like [`Self::load_snapshot`] but returns
    /// [`SnapshotError::FingerprintMismatch`] when the stored fingerprint is
    /// not exactly `fingerprint`.
    pub fn load_snapshot_checked(path: &Path, fingerprint: &str) -> Result<(SearchIndex, SnapshotMeta), SnapshotError> {
        let (index, meta) = Self::load_snapshot(path)?;
        if meta.fingerprint != fingerprint {
            return Err(SnapshotError::FingerprintMismatch { expected: fingerprint.to_string(), found: meta.fingerprint });
        }
        Ok((index, meta))
    }

    fn decode_snapshot_bytes(bytes: Vec<u8>) -> Result<(SearchIndex, SnapshotMeta), SnapshotError> {
        let checksum_started = Instant::now();
        let actual_len = bytes.len() as u64;
        if bytes.len() < HEADER_LEN {
            return Err(SnapshotError::Truncated { expected: HEADER_LEN as u64, actual: actual_len });
        }
        if &bytes[0..8] != SNAPSHOT_MAGIC {
            return Err(SnapshotError::InvalidMagic);
        }
        let u32_at = |off: usize| -> u32 { u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) };
        let u64_at = |off: usize| -> u64 {
            u64::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3], bytes[off + 4], bytes[off + 5], bytes[off + 6], bytes[off + 7]])
        };
        let version = u32_at(8);
        if version != SNAPSHOT_FORMAT_VERSION {
            return Err(SnapshotError::UnsupportedVersion(version));
        }
        let flags = u32_at(12);
        let reserved = u32_at(44);
        if flags != 0 || reserved != 0 {
            return Err(SnapshotError::InvalidHeader(format!("unsupported flags/reserved bits {flags:#x}/{reserved:#x}")));
        }
        let created_at_unix_ms = u64_at(16);
        let payload_len = u64_at(24);
        let payload_crc32 = u32_at(32);
        let fp_len = u32_at(36) as usize;
        let expected_meta_crc = u32_at(40);
        let header_end = HEADER_LEN.checked_add(fp_len).ok_or_else(|| SnapshotError::InvalidHeader("fingerprint length overflow".into()))?;
        if actual_len < header_end as u64 {
            return Err(SnapshotError::Truncated { expected: header_end as u64, actual: actual_len });
        }
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&bytes[0..40]);
        hasher.update(&bytes[44..48]);
        hasher.update(&bytes[HEADER_LEN..header_end]);
        let actual_meta_crc = hasher.finalize();
        if actual_meta_crc != expected_meta_crc {
            return Err(SnapshotError::HeaderChecksumMismatch { expected: expected_meta_crc, actual: actual_meta_crc });
        }
        let fingerprint = std::str::from_utf8(&bytes[HEADER_LEN..header_end])
            .map_err(|_| SnapshotError::InvalidHeader("fingerprint is not valid UTF-8".into()))?
            .to_string();
        let expected_len = (header_end as u64).checked_add(payload_len).ok_or_else(|| SnapshotError::InvalidHeader("payload length overflow".into()))?;
        if actual_len < expected_len {
            return Err(SnapshotError::Truncated { expected: expected_len, actual: actual_len });
        }
        if actual_len > expected_len {
            return Err(SnapshotError::TrailingBytes { expected: expected_len, actual: actual_len });
        }
        let payload = &bytes[header_end..];
        let found_crc = crc32fast::hash(payload);
        if found_crc != payload_crc32 {
            return Err(SnapshotError::PayloadChecksumMismatch { expected: payload_crc32, actual: found_crc });
        }
        let checksum_ms = elapsed_ms(checksum_started);
        let decode_started = Instant::now();

        let mut r = Reader::new(payload);
        let docs_count = r.u32()? as usize;
        let track_count = r.u32()? as usize;
        let tri_keys = r.u32()? as usize;
        let tri_pool = r.u32()? as usize;
        let short_keys = r.u32()? as usize;
        let short_pool = r.u32()? as usize;
        let char_key_count = r.u32()? as usize;
        let char_hit_count = r.u32()? as usize;
        let vocab_count = r.u32()? as usize;
        let vocab_token_bytes = r.u32()? as usize;
        let vocab_doc_posts = r.u32()? as usize;
        let bk_edge_count = r.u32()? as usize;
        let bk_root_count = r.u32()? as usize;
        let docs_bytes_u64 = r.u64()?;
        let docs_bytes_len = usize::try_from(docs_bytes_u64).map_err(|_| SnapshotError::Corrupt("document bytes length overflow".into()))?;
        if track_count > docs_count {
            return Err(SnapshotError::Corrupt("track count exceeds document count".into()));
        }
        // Cheap up-front sanity: every document has at least one byte, table
        // counts must fit the remaining payload so hostile headers cannot
        // trigger huge allocations before bounds checks.
        if docs_count > docs_bytes_len {
            return Err(SnapshotError::Corrupt("document count exceeds document bytes".into()));
        }
        if docs_count >= (1usize << 28) || vocab_count >= u32::MAX as usize {
            return Err(SnapshotError::Corrupt("too many entries for 32-bit snapshot offsets".into()));
        }
        if char_key_count > r.remaining() / 8 || tri_keys > r.remaining() / 12 || short_keys > r.remaining() / 12 {
            return Err(SnapshotError::Corrupt("table counts exceed payload size".into()));
        }

        let tri = decode_posting(&mut r, tri_keys, tri_pool, "trigram postings")?;
        let short = decode_posting(&mut r, short_keys, short_pool, "short postings")?;
        let char_rank = decode_char_rank(&mut r, char_key_count, char_hit_count, docs_count)?;
        let vocab = decode_vocab(&mut r, vocab_count, vocab_token_bytes, vocab_doc_posts)?;

        let bk_offsets = decode_u32_vec(&mut r, vocab_count + 1, "bk offsets")?;
        if bk_offsets.first().copied() != Some(0) || bk_offsets.last().copied() != Some(to_u32(bk_edge_count, "bk edges")?) {
            return Err(SnapshotError::Corrupt("bk-tree offsets inconsistent".into()));
        }
        let mut prev = 0u32;
        for &o in &bk_offsets {
            if o < prev || o as usize > bk_edge_count {
                return Err(SnapshotError::Corrupt("bk-tree offsets not monotonic".into()));
            }
            prev = o;
        }
        r.ensure(bk_edge_count, 8, "bk edges")?;
        let edge_bytes = r.take(bk_edge_count * 8)?;
        let mut bk_edges = Vec::with_capacity(bk_edge_count);
        for c in edge_bytes.chunks_exact(8) {
            let dist = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            let child = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
            if child as usize >= vocab_count {
                return Err(SnapshotError::Corrupt("bk-tree child out of range".into()));
            }
            bk_edges.push(BkEdge { dist, child });
        }
        r.ensure(bk_root_count, 8, "bk roots")?;
        let mut bk_roots: HashMap<usize, usize> = HashMap::with_capacity(bk_root_count);
        for _ in 0..bk_root_count {
            let len = r.u32()? as usize;
            let node = r.u32()? as usize;
            if node >= vocab_count {
                return Err(SnapshotError::Corrupt("bk-tree root out of range".into()));
            }
            if bk_roots.insert(len, node).is_some() {
                return Err(SnapshotError::Corrupt("duplicate bk-tree root length".into()));
            }
        }
        let doc_offsets = decode_u32_vec(&mut r, docs_count + 1, "document offsets")?;
        if doc_offsets.first().copied() != Some(0) || doc_offsets.last().copied().map(|v| v as usize) != Some(docs_bytes_len) {
            return Err(SnapshotError::Corrupt("document offsets inconsistent".into()));
        }
        let mut prev = 0u32;
        for &o in &doc_offsets {
            if o < prev || o as usize > docs_bytes_len {
                return Err(SnapshotError::Corrupt("document offsets not monotonic".into()));
            }
            prev = o;
        }
        r.ensure(docs_count, 1, "document flags")?;
        let doc_flags_bytes = r.take(docs_count)?;
        if doc_flags_bytes.iter().any(|&f| f & !0x1f != 0) {
            return Err(SnapshotError::Corrupt("invalid document flag bits".into()));
        }
        if r.remaining() != docs_bytes_len {
            return Err(SnapshotError::Corrupt("unexpected data between sections".into()));
        }
        // The validated file buffer itself becomes the document backing store;
        // StoredDoc values are materialized lazily from its document region.
        let docs_abs_start = header_end.checked_add(r.pos).ok_or_else(|| SnapshotError::Corrupt("document offset overflow".into()))?;
        if docs_abs_start.checked_add(docs_bytes_len) != Some(bytes.len()) {
            return Err(SnapshotError::Corrupt("document extent does not reach end of snapshot".into()));
        }
        let doc_flags: Vec<u8> = doc_flags_bytes.to_vec();
        // Move the validated file buffer in as the document backing store; all
        // borrows of `bytes` end above.
        let docs_raw = bytes;
        for i in 0..docs_count {
            let s = doc_offsets[i] as usize;
            let e = doc_offsets[i + 1] as usize;
            if s >= e || e > docs_bytes_len {
                return Err(SnapshotError::Corrupt("empty or out-of-range document record".into()));
            }
        }
        let mut docs = Vec::with_capacity(docs_count);
        for _ in 0..docs_count {
            docs.push(OnceLock::new());
        }
        let index = SearchIndex { docs, docs_raw, docs_base: docs_abs_start, doc_offsets, doc_flags, track_count, tri, short, char_rank, vocab, bk_offsets, bk_edges, bk_roots };
        let decode_ms = elapsed_ms(decode_started);
        let meta = SnapshotMeta {
            format_version: SNAPSHOT_FORMAT_VERSION,
            created_at_unix_ms,
            fingerprint,
            payload_crc32,
            file_bytes: actual_len,
            payload_bytes: payload_len,
            docs: docs_count,
            tracks: track_count,
            terms: vocab_count,
            grams: tri_keys,
            vocabulary: vocab_count,
            read_ms: 0.0,
            checksum_ms,
            decode_ms,
            load_ms: 0.0,
        };
        Ok((index, meta))
    }

    /// Load a snapshot when it is valid and its fingerprint matches; otherwise
    /// rebuild with `build`, atomically save the fresh snapshot (best effort)
    /// and return it. Never panics on corrupt/missing snapshot files.
    pub fn load_or_build(snapshot_path: &Path, fingerprint: &str, build: impl FnOnce() -> SearchIndex) -> (SearchIndex, LoadOutcome) {
        let overall = Instant::now();
        let rebuild_reason = match Self::load_snapshot_checked(snapshot_path, fingerprint) {
            Ok((index, meta)) => {
                let load_ms = meta.load_ms;
                return (
                    index,
                    LoadOutcome {
                        loaded_from_snapshot: true,
                        rebuilt_reason: None,
                        meta,
                        load_ms,
                        build_ms: 0.0,
                        save_ms: 0.0,
                        saved: true,
                        save_error: None,
                    },
                );
            }
            Err(e) => e.to_string(),
        };
        let build_started = Instant::now();
        let index = build();
        let build_ms = elapsed_ms(build_started);
        let save_started = Instant::now();
        let (meta, saved, save_error) = match index.save_snapshot(snapshot_path, fingerprint) {
            Ok(meta) => (meta, true, None),
            Err(e) => {
                let stats = index.stats();
                (SnapshotMeta::missing(fingerprint, &stats), false, Some(e.to_string()))
            }
        };
        let save_ms = elapsed_ms(save_started);
        let load_ms = elapsed_ms(overall);
        (index, LoadOutcome { loaded_from_snapshot: false, rebuilt_reason: Some(rebuild_reason), meta, load_ms, build_ms, save_ms, saved, save_error })
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent: PathBuf = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    if !parent.exists() {
        fs::create_dir_all(&parent)?;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "snapshot".to_string());
    let mut last_err: Option<io::Error> = None;
    for _ in 0..8 {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), n));
        let mut f = match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
                continue;
            }
            Err(e) => return Err(e),
        };
        let result = (|| -> io::Result<()> {
            f.write_all(bytes)?;
            f.flush()?;
            f.sync_all()?;
            drop(f);
            let mut last_err = None;
            for attempt in 0..6 {
                match fs::rename(&tmp, path) {
                    Ok(()) => return Ok(()),
                    Err(e) => last_err = Some(e),
                }
                if attempt < 5 {
                    std::thread::sleep(Duration::from_millis(4));
                }
            }
            Err(last_err.unwrap_or_else(|| io::Error::other("snapshot rename failed")))
        })();
        if result.is_ok() {
            // Best-effort sync of the rename on the parent directory (no-op
            // failure on platforms where directories cannot be opened).
            #[cfg(unix)]
            if let Ok(dir) = fs::File::open(&parent) {
                let _ = dir.sync_all();
            }
            return Ok(());
        }
        let _ = fs::remove_file(&tmp);
        return result;
    }
    Err(last_err.unwrap_or_else(|| io::Error::new(io::ErrorKind::AlreadyExists, "could not allocate snapshot temp file")))
}
