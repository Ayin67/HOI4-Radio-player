# Search index snapshot (round 3)

## Goal and result
`aero_service::AeroService::open` rebuilt `aero_search::SearchIndex::from_docs(corpus_docs(&store))` on every start (~5.9 s for 50k tracks). `aero-search` now persists the complete precomputed index in a versioned, checksummed binary snapshot and restores it without re-running normalization, pinyin, char-rank precompute or BK-tree insertion. Cold first search on the persisted 50,000-track SQLite library: **wall p50 142.4 ms, p95 172.4 ms** (target ≤ 200 ms; round 2 p95 ≈ 6,173 ms).

## Public API (crate root re-exports, module `aero_search::snapshot`)
- `pub const SNAPSHOT_FORMAT_VERSION: u32 = 1; pub const SNAPSHOT_MAGIC: &[u8; 8] = b"AEROSNAP";`
- `SearchIndex::save_snapshot(&self, path: &Path, fingerprint: &str) -> Result<SnapshotMeta, SnapshotError>` — encodes payload, writes `.<name>.<pid>.<n>.tmp` in the destination directory, flushes + `sync_all`, renames over `path` (small retry for Windows sharing); temp file is removed on failure.
- `SearchIndex::load_snapshot(path: &Path) -> Result<(SearchIndex, SnapshotMeta), SnapshotError>` — full structural/checksum validation; returns `Err` (never panics) on corrupt, truncated or crafted input.
- `SearchIndex::load_snapshot_checked(path: &Path, fingerprint: &str) -> Result<(SearchIndex, SnapshotMeta), SnapshotError>` — also enforces `FingerprintMismatch`.
- `SearchIndex::load_or_build(snapshot_path: &Path, fingerprint: &str, build: impl FnOnce() -> SearchIndex) -> (SearchIndex, LoadOutcome)`.
- `SnapshotMeta { format_version, created_at_unix_ms, fingerprint, payload_crc32, file_bytes, payload_bytes, docs, tracks, terms, grams, vocabulary, read_ms, checksum_ms, decode_ms, load_ms }` + `checksum_hex() -> String` (8 hex digits, CRC32 of payload).
- `LoadOutcome { loaded_from_snapshot, rebuilt_reason, meta, load_ms, build_ms, save_ms, saved, save_error }`.
- `SnapshotError { Io, InvalidMagic, UnsupportedVersion, InvalidHeader, Truncated, TrailingBytes, HeaderChecksumMismatch, PayloadChecksumMismatch, Corrupt, FingerprintMismatch }` (implements `Display`/`Error`).

## Binary format v1 (all little-endian)
Header (48 bytes): `0..8` magic `AEROSNAP`; `8..12` version; `12..16` flags (0); `16..24` created_at_unix_ms; `24..32` payload_len; `32..36` payload_crc32; `36..40` fingerprint_len; `40..44` meta_crc32; `44..48` reserved (0). Then UTF-8 fingerprint bytes, then payload (exact file length = 48 + fp_len + payload_len).

Payload: 56-byte preamble of 13 `u32` counts (docs, tracks, tri keys/pool, short keys/pool, char keys/hits, vocab count/token-bytes/doc-posts, bk edges/roots) + `docs_bytes_len: u64`, then:
1. **Trigram postings**, **short (unigram/bigram) postings**: sorted `u64` keys, `u32` CSR offsets (keys+1), one `u32` posting pool each. Runtime `PostingTable` also builds a power-of-two open-addressed index of keys.
2. **Char rank**: `u32` char scalar keys, `u32` hit counts, `u32` packed hits `(doc_idx << 4) | match_code` (doc_idx < 2^28), `u32` score bits (exact f32 bits). Runtime `CharRankTable` = chars/starts + flat `Vec<CharHit>` + lookup map.
3. **Vocabulary**: `u32` token byte starts (n+1), concatenated UTF-8 token bytes, `u32` doc-posting starts (n+1), `u32` doc-posting pool. Rank stays first-occurrence build order. Indexed BK-tree nodes are vocabulary ids; no token/char/posting duplication.
4. **BK-tree**: CSR child offsets (vocab_count+1), edges `(dist u32, child u32)` sorted by `(dist, child)`, length roots `(len u32, node u32)` sorted by len. Restored adjacency is the exact prebuilt tree; no insertion/osa work on load (token scalars are decoded to a reusable scratch buffer only for nodes visited by a typo lookup).
5. **Documents**: `u32` doc offsets (docs+1, relative to docs section), `u8` doc flags per doc (`kind<<2 | available | favorite`), then concatenated deterministic doc records: flags byte, length-prefixed strings (`u32` len; `u32::MAX` = None for options), count-prefixed string lists; `src` fields followed by all persisted derived/normalized/pinyin fields (`n_*`, `title_py`, `title_ini`, `artist_py`, `artist_ini`, `album_py`). Text is never recomputed from source fields.
6. **Runtime loading**: table/offset arrays are decoded into flat vectors; `StoredDoc` values are materialized lazily on first access from the validated persisted record bytes (cached per doc in `OnceLock<Box<StoredDoc>>`; pure deserialization, not recomputation). `AStr` stores ≤22-byte strings inline. The validated file buffer itself backs the document region (`docs_raw` + `docs_base`), avoiding a second ~40 MB copy on load. Eager `doc_flags` lets the single-character fast path filter/rank/count without decoding documents; only the requested page is materialized (id filters fall back to full docs).

## Integrity, determinism, invalidation
- Load order: length ≥48 → magic → version/flags/reserved → header extent/truncation → header CRC32 (header `0..40` + `44..48` + fingerprint) → exact length vs trailing bytes → payload CRC32 → decode with bounds/count checks (no huge allocations before checks), UTF-8 checks, strictly sorted keys, monotonic offsets, in-range document/BK/vocab ids, non-empty doc records, exact payload consumption. Any failure returns `SnapshotError`; no panic.
- Payload bytes and `payload_crc32` are deterministic for the same docs (fixed section order, sorted maps/roots, deterministic BK edges, vocabulary insertion order). `created_at_unix_ms` is outside the payload and is the only non-deterministic header field; meta CRC covers it.
- Fingerprint is caller-owned opaque UTF-8, stored verbatim and compared exactly. `load_or_build`: valid snapshot + equal fingerprint → `loaded_from_snapshot=true` (build closure not called). Missing file, any `load_snapshot_checked` error (corruption, version, mismatch) → calls `build()`, atomically saves the new snapshot with the supplied fingerprint (failure recorded in `saved`/`save_error`, never panics), returns the fresh index. `rebuild_search_index`/`upsert`/`clear` semantics are unchanged.
- Bench fingerprint is `bench-snapshot-v1:seed={seed}:size={size}:schema={schema}` (cheap PRAGMA; harness corpus is deterministic from seed/size). The real service should pass its own revision/schema/doc-count fingerprint (snippet below).

## Measured evidence (release, Windows, 10 fresh processes; `docs/evidence/round3/`)
Command: `aero-search-bench snapshot-build --data-dir .tmp/r3-50k --size 50000 --seed 20261217` then `cold-snapshot --data-dir .tmp/r3-50k --size 50000 --seed 20261217 --runs 10`.
- Corpus: 59,621 docs (50,000 tracks + lyrics/artists/albums/genres/radios/folders) from real `Store::open(.tmp/r3-50k/aero.sqlite)`; mapping copied verbatim from `aero-service/src/search.rs` (`corpus_docs`/`track_common`) into `aero-bench` (service not modified).
- Build (one-off): corpus+build 6,366.5 ms, save 176.0 ms, snapshot **111,164,731 bytes** (payload 111,164,632; CRC32 `0787b98b`; ~40.7 MB doc records, ~70 MB tables).
- Cold 10/10 runs loaded from snapshot on the load path (0 rebuilds): **wall p50 142.372 ms, p95 172.400 ms, max 172.400 ms, mean 146.833 ms** (spawn→exit incl. child startup and OS teardown).
- Inside: open p50 1.796 / p95 2.327 ms; snapshot load p50 68.808 / p95 71.456 ms (read ~35 ms, CRC ~5–7 ms, decode ~25–29 ms); first query p50 6.969 / p95 37.802 ms (largest-candidate queries pay lazy doc materialization); inside total p50 77.773 / p95 108.949 ms.
- Memory (Windows `K32GetProcessMemoryInfo`): working set after first query p50 203,419,648 B (194 MiB), p95 221,655,040 B (211 MiB); peak working set p50 194 MiB, p95 212 MiB. After a build/rebuild, peak is higher (transient payload encoding + decoded docs for scoring).
- Semantic check: `snapshot-verify --queries 100` → loaded snapshot vs fresh build from corpus: 0 mismatches; loaded snapshot vs real unmodified `AeroService::open` via serialized `search.query`: 0 mismatches (full `SearchResponse` excluding `tookMs`). `snapshot-verify-50k.json`.
- Tests: `cargo test -p aero-search -p aero-bench` → 9 passed in aero-search (existing 6 + 3 snapshot tests: roundtrip equivalence on existing/randomized docs incl. filters/highlights/suggestions/mutations/determinism; magic/version/truncation/trailing/header+payload bit flips/hostile valid-CRC counts rejected without panic; missing/stale/corrupt fallback + rebuild + atomic overwrite with no `.tmp` leftovers).
- Hot regression on final code (`search-50k.json`, `search-200k.json`): 50k batch50 p95 20.98 ms / p99 26.889 ms, complete p95 31.671 ms; 200k batch50 p95 41.028 ms / p99 64.43 ms, complete p95 89.339 ms — all under round-2 gates (50/100/120, 80/200 ms).

## Caveats
- Wall time includes ~55–65 ms of OS process creation/teardown for a fresh 13 MB binary on this Windows host; inside time is reported separately. OS page cache is not flushed (no privileged purge), so read time assumes the 111 MB snapshot is cache-warm like the SQLite file in round 2.
- The child exits without tearing down the resident index (mirrors a long-lived service; OS reclaims memory, teardown is inside wall). Measuring cold `spawn→answer` wall requires keeping the snapshot built (`snapshot-build`); if the snapshot is absent/stale, the first `cold-snapshot` run rebuilds (~6.5 s) and reports `rebuiltRuns>0` honestly.
- A loaded index keeps the whole validated file buffer (~111 MB) as the backing store to avoid a copy; peak/working set numbers above reflect that trade for latency.
- `save_snapshot` currently encodes the payload into one ~111 MB buffer before writing; it is a one-off path (not on cold load). Format v1 is fixed; any layout change must bump `SNAPSHOT_FORMAT_VERSION` (unknown versions rejected).
- Bench `cold-snapshot` query sequence is the existing `service_query(seed,size,k)` generator (first query per run, k=0..runs-1) against the copied real corpus mapping; it measures the index/store level without changing `aero-service`. After Lead integrates, rerun the service-level `service` / `cold` modes for end-to-end evidence.
- Lazy document materialization means first-query cost depends on candidate count (e.g. `o` fast path 0.4 ms, `heng` 9,398 candidates ≈ 12 ms decode + scoring); repeat queries are faster.

## Exact aero-service integration snippet (Lead applies; this crate's ownership excludes aero-service)
In `crates/aero-service/src/lib.rs`, inside `AeroService::open` after `library_revision` is read and just before building `Inner`, add:
```rust
let search_snapshot_path = data_dir.join("search.snapshot");
let search_fingerprint = format!(
    "{library_revision}:{}:{}",
    store.schema_version().unwrap_or(0),
    store.library_stats().map(|s| s.tracks).unwrap_or(0),
);
let (search_index, search_outcome) = aero_search::SearchIndex::load_or_build(
    &search_snapshot_path,
    &search_fingerprint,
    || search::build_search_index(&store),
);
```
Then replace `search_index: search::build_search_index(&store),` in the `Inner { .. }` literal with `search_index,` (and optionally set `search_last_rebuild_ms: search_outcome.load_ms.round() as u64` or log/include `search_outcome.meta`/`rebuilt_reason` in `h_search_stats`). `search::rebuild_search_index` can keep rebuilding in memory; it will be persisted on next start. If the service uses a different revision counter, keep it in the fingerprint; any change regenerates the snapshot automatically.
