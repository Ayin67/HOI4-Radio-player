//! Resident hot-search index construction and protocol handlers.

use std::time::Instant;

use aero_core::*;
use aero_search::{EntityKind, SearchDoc, SearchIndex, SearchOptions};
use aero_store::Store;
use serde_json::{json, Value};

use crate::{map_store, Inner, Params};

fn track_common(t: &aero_store::CorpusTrack) -> SearchDoc {
    let mut d = SearchDoc::new(EntityKind::Track, &t.id.0, &t.title);
    d.track_id = Some(t.id.0.clone());
    d.title_pinyin = t.title_pinyin.clone();
    d.title_initials = t.title_initials.clone();
    d.artists = t.artists.iter().map(|a| a.name.clone()).collect();
    d.artist_id = t.artists.first().map(|a| a.id.clone());
    d.artist_pinyin = if t.artists.len() > 1 { String::new() } else { t.artist_pinyin.clone() };
    d.artist_initials = if t.artists.len() > 1 { String::new() } else { t.artist_initials.clone() };
    d.album = t.album.as_ref().map(|a| a.name.clone());
    d.album_id = t.album.as_ref().map(|a| a.id.clone());
    d.album_pinyin = t.album_pinyin.clone();
    d.genres = t.genres.iter().map(|g| g.name.clone()).collect();
    d.genre_id = t.genres.first().map(|g| g.id.clone());
    d.folder_id = Some(t.folder_id.0.clone());
    d.path = Some(t.file_path.clone());
    d.available = t.available;
    d.favorite = t.favorite;
    let mut sub: Vec<String> = d.artists.clone();
    if let Some(a) = &d.album { sub.push(a.clone()); }
    if !sub.is_empty() { d.subtitle = Some(sub.join(" · ")); }
    d
}

pub(crate) fn corpus_docs(store: &Store) -> Vec<SearchDoc> {
    let mut docs: Vec<SearchDoc> = Vec::new();
    if let Ok(tracks) = store.corpus_tracks() {
        for t in tracks {
            let mut d = track_common(&t);
            if let Some(lyrics) = t.lyrics.as_ref().filter(|s| !s.trim().is_empty()) {
                // Lyrics are indexed as a distinct entity kind. Tracks themselves
                // keep metadata search focused; the Lyrics hit carries trackId.
                d.lyrics = None;
                docs.push(d);
                let mut l = SearchDoc::new(EntityKind::Lyrics, format!("lyr_{}", t.id.0), &t.title);
                l.track_id = Some(t.id.0.clone());
                l.title_pinyin = t.title_pinyin.clone();
                l.title_initials = t.title_initials.clone();
                l.artists = t.artists.iter().map(|a| a.name.clone()).collect();
                l.artist_id = t.artists.first().map(|a| a.id.clone());
                l.album_id = t.album.as_ref().map(|a| a.id.clone());
                l.genre_id = t.genres.first().map(|g| g.id.clone());
                l.folder_id = Some(t.folder_id.0.clone());
                l.available = t.available;
                l.favorite = t.favorite;
                l.lyrics = Some(lyrics.clone());
                l.subtitle = Some("歌词".into());
                docs.push(l);
            } else {
                docs.push(d);
            }
        }
    }
    if let Ok(items) = store.corpus_artists() {
        for a in items {
            let mut d = SearchDoc::new(EntityKind::Artist, &a.id, &a.name);
            d.subtitle = Some("歌手".into());
            docs.push(d);
        }
    }
    if let Ok(items) = store.corpus_albums() {
        for a in items {
            let mut d = SearchDoc::new(EntityKind::Album, &a.id, &a.name);
            d.subtitle = a.subtitle.or_else(|| Some("专辑".into()));
            docs.push(d);
        }
    }
    if let Ok(items) = store.corpus_genres() {
        for a in items {
            let mut d = SearchDoc::new(EntityKind::Genre, &a.id, &a.name);
            d.subtitle = Some("流派".into());
            docs.push(d);
        }
    }
    if let Ok(items) = store.list_playlists() {
        for p in items {
            let mut d = SearchDoc::new(EntityKind::Playlist, &p.id.0, &p.name);
            d.subtitle = Some(if p.description.is_empty() { "歌单".into() } else { p.description.clone() });
            docs.push(d);
        }
    }
    // Built-in radio stations are real available local starting points.
    for (id, name, aliases) in [
        ("rad_library", "全部曲库电台", vec!["library radio", "随机漫游"]),
        ("rad_favorites", "我的收藏电台", vec!["favorites radio", "收藏"]),
        ("rad_artist", "歌手电台", vec!["artist radio", "相似歌手"]),
        ("rad_album", "专辑电台", vec!["album radio"]),
        ("rad_genre", "流派电台", vec!["genre radio"]),
    ] {
        let mut d = SearchDoc::new(EntityKind::Radio, id, name);
        d.subtitle = Some("电台".into());
        d.aliases = aliases.into_iter().map(str::to_string).collect();
        docs.push(d);
    }
    if let Ok(items) = store.list_folders() {
        for f in items {
            let mut d = SearchDoc::new(EntityKind::Folder, &f.id.0, &f.path);
            d.subtitle = Some(if f.is_root { "授权文件夹".into() } else { "文件夹".into() });
            d.folder_id = Some(f.id.0.clone());
            docs.push(d);
        }
    }
    docs
}

pub(crate) fn build_search_index(store: &Store) -> SearchIndex { SearchIndex::from_docs(corpus_docs(store)) }

fn kind_from_str(s: &str) -> Result<EntityKind, ApiError> {
    match s {
        "track" | "tracks" => Ok(EntityKind::Track),
        "artist" | "artists" => Ok(EntityKind::Artist),
        "album" | "albums" => Ok(EntityKind::Album),
        "genre" | "genres" => Ok(EntityKind::Genre),
        "playlist" | "playlists" => Ok(EntityKind::Playlist),
        "radio" | "radios" => Ok(EntityKind::Radio),
        "folder" | "folders" => Ok(EntityKind::Folder),
        "lyrics" => Ok(EntityKind::Lyrics),
        _ => Err(ApiError::invalid_params(format!("unknown search type `{s}`"))),
    }
}

fn parse_options(p: &Params<'_>) -> Result<SearchOptions, ApiError> {
    let limit = p.u32_or("limit", 50)?.min(500) as usize;
    let mut o = SearchOptions::new(limit);
    o.offset = p.u32_or("offset", 0)? as usize;
    if let Some(types) = p.opt_str_vec("types")? { o.types = Some(types.iter().map(|s| kind_from_str(s)).collect::<Result<Vec<_>, _>>()?); }
    o.fuzzy = p.opt_bool("fuzzy")?.unwrap_or(true);
    if let Some(filters) = p.raw("filters") {
        let map = filters.as_object().ok_or_else(|| ApiError::invalid_params("`filters` must be an object"))?;
        for (k, v) in map {
            match k.as_str() {
                "includeUnavailable" => o.include_unavailable = v.as_bool().ok_or_else(|| ApiError::invalid_params("filters.includeUnavailable must be boolean"))?,
                "favoritesOnly" => o.favorites_only = v.as_bool().ok_or_else(|| ApiError::invalid_params("filters.favoritesOnly must be boolean"))?,
                "artistId" => o.artist_id = v.as_str().map(str::to_string),
                "albumId" => o.album_id = v.as_str().map(str::to_string),
                "genreId" => o.genre_id = v.as_str().map(str::to_string),
                "folderId" => o.folder_id = v.as_str().map(str::to_string),
                _ => return Err(ApiError::invalid_params(format!("unknown search filter `{k}`"))),
            }
        }
    }
    Ok(o)
}

impl Inner {
    pub(crate) fn rebuild_search_index(&mut self) -> (u32, u64) {
        let started = Instant::now();
        self.search_index = build_search_index(&self.store);
        let ms = started.elapsed().as_millis() as u64;
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_built_at_ms = crate::now_ms();
        self.search_last_rebuild_ms = ms;
        self.search_snapshot_dirty = true;
        self.search_snapshot_meta = None;
        self.dirty = true;
        (self.search_index.len() as u32, ms)
    }
    pub(crate) fn h_library_rebuild_index(&mut self) -> Result<Value, ApiError> {
        let (docs, ms) = self.rebuild_search_index();
        Ok(json!({"rebuilt": true, "docs": docs, "tookMs": ms, "generation": self.search_generation}))
    }
    pub(crate) fn h_search_query(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let query = p.str("query")?;
        let o = parse_options(p)?;
        let started = Instant::now();
        let mut resp = self.search_index.query(&query, &o);
        if !query.trim().is_empty() { let _ = self.store.record_search(&query, resp.total, crate::now_ms(), 30); }
        resp.took_ms = started.elapsed().as_millis() as u64;
        serde_json::to_value(&resp).map_err(crate::json_err)
    }
    pub(crate) fn h_search_suggest(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let q = p.opt_str("query")?.unwrap_or_default();
        let limit = p.u32_or("limit", 8)?.min(50) as usize;
        let items: Vec<Value> = self.search_index.suggest(&q, limit).into_iter().enumerate().map(|(i,s)| json!({"text": s, "kind":"track", "score": (limit - i) as f32})).collect();
        Ok(json!({"items": items}))
    }
    pub(crate) fn h_search_stats(&mut self) -> Result<Value, ApiError> {
        let s = self.search_index.stats();
        let open = self.search_open_outcome.as_ref().map(|o| json!({
            "loadedFromSnapshot": o.loaded_from_snapshot, "rebuiltReason": o.rebuilt_reason,
            "loadMs": (o.load_ms * 1000.0).round() / 1000.0, "buildMs": (o.build_ms * 1000.0).round() / 1000.0,
            "saveMs": (o.save_ms * 1000.0).round() / 1000.0, "saved": o.saved, "saveError": o.save_error,
        }));
        let meta = self.search_snapshot_meta.as_ref().map(|m| json!({
            "formatVersion": m.format_version, "createdAtUnixMs": m.created_at_unix_ms, "fingerprint": m.fingerprint,
            "payloadCrc32": m.checksum_hex(), "fileBytes": m.file_bytes, "payloadBytes": m.payload_bytes,
            "docs": m.docs, "tracks": m.tracks, "terms": m.terms, "grams": m.grams, "vocabulary": m.vocabulary,
            "readMs": (m.read_ms * 1000.0).round() / 1000.0, "checksumMs": (m.checksum_ms * 1000.0).round() / 1000.0,
            "decodeMs": (m.decode_ms * 1000.0).round() / 1000.0, "loadMs": (m.load_ms * 1000.0).round() / 1000.0,
        }));
        Ok(json!({"docs": s.docs, "tracks": s.tracks, "terms": s.terms, "grams": s.grams, "vocabulary": s.vocabulary, "builtAtMs": self.search_built_at_ms, "lastRebuildMs": self.search_last_rebuild_ms, "generation": self.search_generation, "snapshot": {"dirty": self.search_snapshot_dirty, "meta": meta, "open": open}}))
    }
    pub(crate) fn h_search_history(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let limit = p.u32_or("limit", 20)?.min(100);
        let items = self.store.list_search_history(limit).map_err(|e| map_store(e, "search history"))?;
        Ok(json!({"items": items}))
    }
    pub(crate) fn h_search_history_remove(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let q = p.str("query")?;
        let removed = self.store.remove_search_history(&q).map_err(|e| map_store(e, "search history"))?;
        Ok(json!({"removed": removed}))
    }
    pub(crate) fn h_search_history_clear(&mut self) -> Result<Value, ApiError> {
        let cleared = self.store.clear_search_history().map_err(|e| map_store(e, "search history"))?;
        Ok(json!({"cleared": cleared}))
    }
    pub(crate) fn h_search_saved_list(&mut self) -> Result<Value, ApiError> {
        let items = self.store.list_saved_searches().map_err(|e| map_store(e, "saved searches"))?;
        Ok(json!({"items": items}))
    }
    pub(crate) fn h_search_saved_save(&mut self, p: &Params<'_>, now: i64) -> Result<Value, ApiError> {
        let name = p.str("name")?;
        let query = p.str("query")?;
        if name.trim().is_empty() || name.trim().chars().count() > 80 { return Err(ApiError::invalid_params("saved search name must be 1..=80 characters")); }
        if query.trim().is_empty() { return Err(ApiError::invalid_params("saved search query must not be empty")); }
        let filters = p.raw("filters").cloned();
        if let Some(f) = &filters { if !f.is_object() { return Err(ApiError::invalid_params("`filters` must be an object")); } }
        let id = p.opt_str("id")?;
        let saved = self.store.save_search(id.as_deref(), &name, &query, filters.as_ref(), now).map_err(|e| map_store(e, "save search"))?;
        serde_json::to_value(saved).map_err(crate::json_err)
    }
    pub(crate) fn h_search_saved_delete(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let id = p.str("id")?;
        if !self.store.delete_saved_search(&id).map_err(|e| map_store(e, "delete saved search"))? { return Err(ApiError::not_found(format!("saved search {id} not found"))); }
        Ok(json!({"deleted": true}))
    }
    pub(crate) fn library_search_v2(&mut self, query: &str, limit: u32, offset: u32) -> Result<Value, ApiError> {
        let started = Instant::now();
        let mut o = SearchOptions::new(limit as usize);
        o.offset = offset as usize;
        o.types = Some(vec![EntityKind::Track]);
        let resp = self.search_index.query(query, &o);
        let ids: Vec<TrackId> = resp.items.iter().filter(|h| h.kind == EntityKind::Track).map(|h| TrackId::from_raw(h.id.clone())).collect();
        let items: Vec<Track> = self.store.get_tracks(&ids).map_err(|e| map_store(e, "search tracks"))?.into_iter().flatten().collect();
        if !query.trim().is_empty() { let _ = self.store.record_search(query, resp.total, crate::now_ms(), 30); }
        let _ = started;
        Ok(json!({"query": query, "total": resp.total, "offset": offset, "limit": limit, "items": items}))
    }
}
