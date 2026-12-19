//! Round-2 persistence: hot-index corpus snapshots, saved searches, smart
//! playlists, tag-edit log, relocation primitives and honest listening stats.

use std::collections::HashMap;

use aero_core::*;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{name_norm, normalize_path, u64_to_i64, CoverRef, NewCover, Store, StoreError};

#[derive(Debug, Clone)]
pub struct ThemeTrackSummary {
    pub id: TrackId,
    pub title: String,
    pub album_name: String,
    pub artists: Vec<String>,
    pub genres: Vec<String>,
    pub play_count: u32,
    pub favorite: bool,
}

#[derive(Debug, Clone)]
pub struct CorpusTrack {
    pub id: TrackId,
    pub title: String,
    pub artists: Vec<RefRow>,
    pub album: Option<RefRow>,
    pub album_artist: Option<String>,
    pub genres: Vec<RefRow>,
    pub folder_id: FolderId,
    pub file_path: String,
    pub available: bool,
    pub favorite: bool,
    pub title_pinyin: String,
    pub title_initials: String,
    pub artist_pinyin: String,
    pub artist_initials: String,
    pub album_pinyin: String,
    pub lyrics: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RefRow {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CorpusEntity {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchHistoryEntry {
    pub query: String,
    pub searched_at_ms: i64,
    pub result_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedSearch {
    pub id: String,
    pub name: String,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<serde_json::Value>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartPlaylist {
    pub id: String,
    pub name: String,
    pub description: String,
    pub rules: serde_json::Value,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Full replacement metadata for one track (application DB only).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditableTags {
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genres: Vec<String>,
    pub year: Option<i32>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagEditLogEntry {
    pub undo_id: String,
    pub edit_id: String,
    pub applied_at_ms: i64,
    pub undone_at_ms: Option<i64>,
    pub updated: u32,
    pub summary: String,
    pub before_json: String,
    pub after_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListeningStats {
    pub generated_at_ms: i64,
    pub total_sessions: u32,
    pub total_listened_ms: u64,
    pub completed_sessions: u32,
    pub unique_tracks_played: u32,
    pub total_play_count: u64,
    pub top_tracks: Vec<TopTrackStat>,
    pub top_artists: Vec<TopNameStat>,
    pub top_genres: Vec<TopNameStat>,
    pub by_hour_utc: [u64; 24],
    pub by_weekday_utc: [u64; 7],
    pub recent_days: Vec<RecentDayStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TopTrackStat {
    pub track_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub play_count: u32,
    pub played_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TopNameStat {
    pub name: String,
    pub play_count: u64,
    #[serde(default)]
    pub listened_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecentDayStat {
    pub day: String,
    pub sessions: u32,
    pub listened_ms: u64,
}

fn dedupe(input: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in input {
        let s = raw.trim();
        if !s.is_empty() && seen.insert(s.to_lowercase()) {
            out.push(s.to_string());
        }
    }
    out
}

impl Store {
    /// Stored ReplayGain tags for one track: (track_gain_db, track_peak, album_gain_db, album_peak).
    pub fn get_track_replay_gain(&self, track_id: &TrackId) -> Result<Option<(Option<f32>, Option<f32>, Option<f32>, Option<f32>)>, StoreError> {
        self.conn
            .query_row(
                "SELECT rg_track_gain_db, rg_track_peak, rg_album_gain_db, rg_album_peak FROM tracks WHERE id=?1",
                params![track_id.0],
                |r| Ok((r.get::<_, Option<f64>>(0)?.map(|v| v as f32), r.get::<_, Option<f64>>(1)?.map(|v| v as f32), r.get::<_, Option<f64>>(2)?.map(|v| v as f32), r.get::<_, Option<f64>>(3)?.map(|v| v as f32))),
            )
            .optional()
            .map_err(Into::into)
    }

    /// Complete track rows in a lightweight form for building the resident hot index.
    pub fn corpus_tracks(&self) -> Result<Vec<CorpusTrack>, StoreError> {
        let mut tracks: Vec<CorpusTrack> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT t.id, t.title, t.album_artist, t.folder_id, t.file_path, t.availability, EXISTS(SELECT 1 FROM favorites fav WHERE fav.track_id=t.id) AS is_favorite,
                        t.title_pinyin, t.title_initials, t.artist_pinyin, t.artist_initials, t.album_pinyin,
                        al.id AS album_id, al.name AS album_name, COALESCE(l.lines_json, '') AS lyrics_json
                 FROM tracks t LEFT JOIN albums al ON al.id = t.album_id
                 LEFT JOIN lyrics l ON l.track_id = t.id
                 ORDER BY t.id ASC",
            )?;
            let rows = stmt.query_map([], |r: &rusqlite::Row<'_>| -> rusqlite::Result<CorpusTrack> {
                let album_id: Option<String> = r.get(12)?;
                let album_name: Option<String> = r.get(13)?;
                let lyrics_json: String = r.get(14)?;
                let lyrics = if lyrics_json.is_empty() {
                    None
                } else {
                    serde_json::from_str::<Vec<LyricLine>>(&lyrics_json)
                        .ok()
                        .map(|ls| ls.into_iter().map(|l| l.text).collect::<Vec<_>>().join(" "))
                };
                Ok(CorpusTrack {
                    id: TrackId::from_raw(r.get::<_, String>(0)?),
                    title: r.get(1)?,
                    album_artist: r.get(2)?,
                    folder_id: FolderId::from_raw(r.get::<_, String>(3)?),
                    file_path: r.get(4)?,
                    available: r.get::<_, String>(5)? == "available",
                    favorite: r.get::<_, i64>(6)? != 0,
                    title_pinyin: r.get(7)?,
                    title_initials: r.get(8)?,
                    artist_pinyin: r.get(9)?,
                    artist_initials: r.get(10)?,
                    album_pinyin: r.get(11)?,
                    album: match (album_id, album_name) {
                        (Some(id), Some(name)) => Some(RefRow { id, name }),
                        _ => None,
                    },
                    lyrics,
                    artists: Vec::new(),
                    genres: Vec::new(),
                })
            })?;
            for row in rows {
                let t = row?;
                index.insert(t.id.0.clone(), tracks.len());
                tracks.push(t);
            }
        }
        {
            let mut stmt = self.conn.prepare(
                "SELECT ta.track_id, ar.id, ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id
                 WHERE ta.role = 'artist' ORDER BY ta.track_id ASC, ta.position ASC",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                let (tid, id, name) = row?;
                if let Some(&i) = index.get(&tid) {
                    tracks[i].artists.push(RefRow { id, name });
                }
            }
        }
        {
            let mut stmt = self.conn.prepare(
                "SELECT tg.track_id, g.id, g.name FROM track_genres tg JOIN genres g ON g.id = tg.genre_id
                 ORDER BY tg.track_id ASC, tg.position ASC",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                let (tid, id, name) = row?;
                if let Some(&i) = index.get(&tid) {
                    tracks[i].genres.push(RefRow { id, name });
                }
            }
        }
        Ok(tracks)
    }

    pub fn corpus_artists(&self) -> Result<Vec<CorpusEntity>, StoreError> {
        let mut st = self.conn.prepare("SELECT id, name FROM artists ORDER BY name COLLATE NOCASE, id")?;
        let rows = st.query_map([], |r| Ok(CorpusEntity { id: r.get(0)?, name: r.get(1)?, subtitle: Some("artist".into()) }))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
    pub fn corpus_albums(&self) -> Result<Vec<CorpusEntity>, StoreError> {
        let mut st = self.conn.prepare("SELECT id, name, album_artist FROM albums ORDER BY name COLLATE NOCASE, id")?;
        let rows = st.query_map([], |r| {
            let aa: Option<String> = r.get(2)?;
            Ok(CorpusEntity { id: r.get(0)?, name: r.get(1)?, subtitle: aa.filter(|s| !s.is_empty()) })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
    pub fn corpus_genres(&self) -> Result<Vec<CorpusEntity>, StoreError> {
        let mut st = self.conn.prepare("SELECT id, name FROM genres ORDER BY name COLLATE NOCASE, id")?;
        let rows = st.query_map([], |r| Ok(CorpusEntity { id: r.get(0)?, name: r.get(1)?, subtitle: Some("genre".into()) }))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn all_tracks(&self) -> Result<Vec<Track>, StoreError> {
        let mut tracks: Vec<Track> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        {
            let sql = format!("{} ORDER BY t.id ASC", crate::TRACK_SELECT);
            let mut st = self.conn.prepare(&sql)?;
            let rows = st.query_map([], crate::parse_track_row)?;
            for row in rows {
                let t = row?;
                index.insert(t.id.0.clone(), tracks.len());
                tracks.push(t);
            }
        }
        if tracks.is_empty() {
            return Ok(tracks);
        }
        {
            let mut st = self.conn.prepare(
                "SELECT ta.track_id, ar.id, ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id WHERE ta.role = 'artist' ORDER BY ta.track_id ASC, ta.position ASC, ar.name ASC",
            )?;
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    ArtistRef { id: ArtistId::from_raw(r.get::<_, String>(1)?), name: r.get::<_, String>(2)? },
                ))
            })?;
            for row in rows {
                let (tid, ar) = row?;
                if let Some(&idx) = index.get(&tid) {
                    tracks[idx].artists.push(ar);
                }
            }
        }
        {
            let mut st = self.conn.prepare(
                "SELECT tg.track_id, g.id, g.name FROM track_genres tg JOIN genres g ON g.id = tg.genre_id ORDER BY tg.track_id ASC, tg.position ASC, g.name ASC",
            )?;
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    GenreRef { id: GenreId::from_raw(r.get::<_, String>(1)?), name: r.get::<_, String>(2)? },
                ))
            })?;
            for row in rows {
                let (tid, g) = row?;
                if let Some(&idx) = index.get(&tid) {
                    tracks[idx].genres.push(g);
                }
            }
        }
        Ok(tracks)
    }

    /// Lightweight available-track text/stat summary for fast theme playlist
    /// counting and selection without hydrating full Track / Cover / Path structs.
    pub fn available_theme_summaries(&self) -> Result<Vec<ThemeTrackSummary>, StoreError> {
        let mut tracks: Vec<ThemeTrackSummary> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        {
            let mut st = self.conn.prepare(
                "SELECT t.id, t.title, COALESCE(al.name, ''), t.play_count,
                        EXISTS(SELECT 1 FROM favorites f WHERE f.track_id = t.id) AS fav
                 FROM tracks t
                 LEFT JOIN albums al ON al.id = t.album_id
                 WHERE t.availability = 'available'
                 ORDER BY t.id ASC",
            )?;
            let rows = st.query_map([], |r| {
                Ok(ThemeTrackSummary {
                    id: TrackId::from_raw(r.get::<_, String>(0)?),
                    title: r.get(1)?,
                    album_name: r.get(2)?,
                    artists: Vec::new(),
                    genres: Vec::new(),
                    play_count: r.get::<_, i64>(3)?.max(0) as u32,
                    favorite: r.get::<_, i64>(4)? != 0,
                })
            })?;
            for row in rows {
                let t = row?;
                index.insert(t.id.0.clone(), tracks.len());
                tracks.push(t);
            }
        }
        if tracks.is_empty() {
            return Ok(tracks);
        }
        {
            let mut st = self.conn.prepare(
                "SELECT ta.track_id, ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id WHERE ta.role = 'artist' ORDER BY ta.track_id ASC, ta.position ASC",
            )?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (tid, name) = row?;
                if let Some(&idx) = index.get(&tid) {
                    tracks[idx].artists.push(name);
                }
            }
        }
        {
            let mut st = self.conn.prepare(
                "SELECT tg.track_id, g.name FROM track_genres tg JOIN genres g ON g.id = tg.genre_id ORDER BY tg.track_id ASC, tg.position ASC",
            )?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (tid, name) = row?;
                if let Some(&idx) = index.get(&tid) {
                    tracks[idx].genres.push(name);
                }
            }
        }
        Ok(tracks)
    }

    // --------------------------------------------------------- search history
    pub fn record_search(&mut self, query: &str, result_count: u32, now_ms: i64, keep: u32) -> Result<(), StoreError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let norm = trimmed.to_lowercase();
        let tx = self.write_tx()?;
        tx.execute(
            "INSERT INTO search_history (query_norm, query, searched_at_ms, result_count) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(query_norm) DO UPDATE SET query = excluded.query, searched_at_ms = excluded.searched_at_ms, result_count = excluded.result_count",
            params![norm, trimmed, now_ms, result_count as i64],
        )?;
        tx.execute(
            "DELETE FROM search_history WHERE query_norm NOT IN (SELECT query_norm FROM search_history ORDER BY searched_at_ms DESC LIMIT ?1)",
            params![keep.max(1) as i64],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn list_search_history(&self, limit: u32) -> Result<Vec<SearchHistoryEntry>, StoreError> {
        let mut st = self.conn.prepare("SELECT query, searched_at_ms, result_count FROM search_history ORDER BY searched_at_ms DESC LIMIT ?1")?;
        let rows = st.query_map(params![limit as i64], |r| {
            Ok(SearchHistoryEntry { query: r.get(0)?, searched_at_ms: r.get(1)?, result_count: r.get::<_, i64>(2)?.max(0) as u32 })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
    pub fn remove_search_history(&mut self, query: &str) -> Result<u32, StoreError> {
        let norm = query.trim().to_lowercase();
        let tx = self.write_tx()?;
        let n = tx.execute("DELETE FROM search_history WHERE query_norm = ?1", params![norm])?;
        tx.commit()?;
        Ok(n as u32)
    }
    pub fn clear_search_history(&mut self) -> Result<u32, StoreError> {
        let tx = self.write_tx()?;
        let n = tx.execute("DELETE FROM search_history", [])?;
        tx.commit()?;
        Ok(n as u32)
    }

    // ---------------------------------------------------------- saved searches
    pub fn list_saved_searches(&self) -> Result<Vec<SavedSearch>, StoreError> {
        let mut st = self.conn.prepare("SELECT id, name, query, filters_json, created_at_ms, updated_at_ms FROM saved_searches ORDER BY updated_at_ms DESC, id")?;
        let rows = st.query_map([], |r| {
            let f: Option<String> = r.get(3)?;
            Ok(SavedSearch {
                id: r.get(0)?, name: r.get(1)?, query: r.get(2)?,
                filters: f.and_then(|s| serde_json::from_str(&s).ok()),
                created_at_ms: r.get(4)?, updated_at_ms: r.get(5)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn save_search(&mut self, id: Option<&str>, name: &str, query: &str, filters: Option<&serde_json::Value>, now_ms: i64) -> Result<SavedSearch, StoreError> {
        let name_trim = name.trim();
        let norm = name_norm(name_trim);
        let filters_json = match filters { Some(v) if !v.is_null() => Some(serde_json::to_string(v).map_err(|e| StoreError::Invalid(e.to_string()))?), _ => None };
        let tx = self.write_tx()?;
        let existing_by_name: Option<String> = tx.query_row("SELECT id FROM saved_searches WHERE name_norm = ?1", params![norm], |r| r.get(0)).optional()?;
        let target_id: Option<String> = match id {
            Some(raw) => {
                let exists: Option<String> = tx.query_row("SELECT id FROM saved_searches WHERE id = ?1", params![raw], |r| r.get(0)).optional()?;
                if exists.is_none() { return Err(StoreError::NotFound(format!("saved search {raw}"))); }
                if let Some(other) = &existing_by_name { if other != raw { return Err(StoreError::Conflict(format!("saved search name already exists: {name_trim}"))); } }
                Some(raw.to_string())
            }
            None => {
                if existing_by_name.is_some() { return Err(StoreError::Conflict(format!("saved search name already exists: {name_trim}"))); }
                None
            }
        };
        let final_id = if let Some(idv) = target_id {
            tx.execute("UPDATE saved_searches SET name=?1,name_norm=?2,query=?3,filters_json=?4,updated_at_ms=?5 WHERE id=?6", params![name_trim, norm, query.trim(), filters_json, now_ms, idv])?;
            idv
        } else {
            let idv = format!("sq_{}", uuid::Uuid::new_v4().simple());
            tx.execute("INSERT INTO saved_searches (id,name,name_norm,query,filters_json,created_at_ms,updated_at_ms) VALUES (?1,?2,?3,?4,?5,?6,?6)", params![idv, name_trim, norm, query.trim(), filters_json, now_ms])?;
            idv
        };
        let out = tx.query_row("SELECT id,name,query,filters_json,created_at_ms,updated_at_ms FROM saved_searches WHERE id=?1", params![final_id], |r| {
            let f: Option<String> = r.get(3)?;
            Ok(SavedSearch { id: r.get(0)?, name: r.get(1)?, query: r.get(2)?, filters: f.and_then(|s| serde_json::from_str(&s).ok()), created_at_ms: r.get(4)?, updated_at_ms: r.get(5)? })
        })?;
        tx.commit()?;
        Ok(out)
    }
    pub fn delete_saved_search(&mut self, id: &str) -> Result<bool, StoreError> {
        let tx = self.write_tx()?;
        let n = tx.execute("DELETE FROM saved_searches WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(n > 0)
    }

    // ---------------------------------------------------------- smart playlists
    pub fn list_smart_playlists(&self) -> Result<Vec<SmartPlaylist>, StoreError> {
        let mut st = self.conn.prepare("SELECT id,name,description,rules_json,created_at_ms,updated_at_ms FROM smart_playlists ORDER BY created_at_ms, id")?;
        let rows = st.query_map([], |r| {
            let js: String = r.get(3)?;
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, js, r.get::<_, i64>(4)?, r.get::<_, i64>(5)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, description, js, created_at_ms, updated_at_ms) = row?;
            let rules = serde_json::from_str(&js).map_err(|e| StoreError::Sqlite(format!("smart playlist {id} rules corrupt: {e}")))?;
            out.push(SmartPlaylist { id, name, description, rules, created_at_ms, updated_at_ms });
        }
        Ok(out)
    }
    pub fn create_smart_playlist(&mut self, name: &str, description: &str, rules: &serde_json::Value, now_ms: i64) -> Result<SmartPlaylist, StoreError> {
        let name = name.trim();
        let norm = name_norm(name);
        let rules_json = serde_json::to_string(rules).map_err(|e| StoreError::Invalid(e.to_string()))?;
        let id = format!("spl_{}", uuid::Uuid::new_v4().simple());
        let tx = self.write_tx()?;
        let dup: Option<String> = tx.query_row("SELECT id FROM smart_playlists WHERE name_norm=?1", params![norm], |r| r.get(0)).optional()?;
        if dup.is_some() { return Err(StoreError::Conflict(format!("smart playlist name already exists: {name}"))); }
        tx.execute("INSERT INTO smart_playlists (id,name,name_norm,description,rules_json,created_at_ms,updated_at_ms) VALUES (?1,?2,?3,?4,?5,?6,?6)", params![id,name,norm,description,rules_json,now_ms])?;
        tx.commit()?;
        Ok(SmartPlaylist { id, name: name.into(), description: description.into(), rules: rules.clone(), created_at_ms: now_ms, updated_at_ms: now_ms })
    }
    pub fn update_smart_playlist(&mut self, id: &str, name: Option<&str>, description: Option<&str>, rules: Option<&serde_json::Value>, now_ms: i64) -> Result<SmartPlaylist, StoreError> {
        let tx = self.write_tx()?;
        let current: Option<(String, String, String, String, i64)> = tx.query_row("SELECT name,description,rules_json,id,created_at_ms FROM smart_playlists WHERE id=?1", params![id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?;
        let Some((cname,cdesc,crules,cid,created)) = current else { return Err(StoreError::NotFound(format!("smart playlist {id}"))); };
        let nname = name.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&cname).to_string();
        let nn = name_norm(&nname);
        let dup: Option<String> = tx.query_row("SELECT id FROM smart_playlists WHERE name_norm=?1 AND id<>?2", params![nn,id], |r| r.get(0)).optional()?;
        if dup.is_some() { return Err(StoreError::Conflict(format!("smart playlist name already exists: {nname}"))); }
        let ndesc = description.unwrap_or(&cdesc).to_string();
        let nrules = rules.cloned().unwrap_or(serde_json::from_str(&crules).map_err(|e| StoreError::Sqlite(e.to_string()))?);
        let rules_json = serde_json::to_string(&nrules).map_err(|e| StoreError::Invalid(e.to_string()))?;
        tx.execute("UPDATE smart_playlists SET name=?1,name_norm=?2,description=?3,rules_json=?4,updated_at_ms=?5 WHERE id=?6", params![nname,nn,ndesc,rules_json,now_ms,cid])?;
        tx.commit()?;
        Ok(SmartPlaylist { id: id.into(), name: nname, description: ndesc, rules: nrules, created_at_ms: created, updated_at_ms: now_ms })
    }
    pub fn delete_smart_playlist(&mut self, id: &str) -> Result<bool, StoreError> {
        let tx = self.write_tx()?;
        let n = tx.execute("DELETE FROM smart_playlists WHERE id=?1", params![id])?;
        tx.commit()?;
        Ok(n > 0)
    }

    // ------------------------------------------------------------ tag edits
    /// Apply complete editable-tag snapshots in one transaction (application DB only).
    pub fn apply_tag_snapshots(&mut self, updates: &[(TrackId, EditableTags)]) -> Result<u32, StoreError> {
        if updates.is_empty() { return Ok(0); }
        let tx = self.write_tx()?;
        let mut count = 0u32;
        for (tid, tags) in updates {
            let exists: Option<String> = tx.query_row("SELECT id FROM tracks WHERE id=?1", params![tid.0], |r| r.get(0)).optional()?;
            if exists.is_none() { return Err(StoreError::NotFound(format!("track {tid}"))); }
            let title = tags.title.trim();
            if title.is_empty() { return Err(StoreError::Invalid("title must not be empty".into())); }
            let artists = dedupe(&tags.artists);
            let genres = dedupe(&tags.genres);
            let album_name = tags.album.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let album_artist = tags.album_artist.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let mut artist_ids = Vec::new();
            for name in &artists {
                let norm = name_norm(name);
                let id: Option<String> = tx.query_row("SELECT id FROM artists WHERE name_norm=?1", params![norm], |r| r.get(0)).optional()?;
                let aid = match id { Some(v) => v, None => { let v = ArtistId::new().0; tx.execute("INSERT INTO artists (id,name,name_norm,pinyin,initials) VALUES (?1,?2,?3,?4,?4)", params![v,name,norm,name.to_lowercase()])?; v } };
                artist_ids.push(aid);
            }
            let mut album_id: Option<String> = None;
            if let Some(aname) = album_name {
                let anorm = name_norm(aname);
                let aanorm = album_artist.map(name_norm).unwrap_or_default();
                let existing: Option<String> = tx.query_row("SELECT id FROM albums WHERE name_norm=?1 AND album_artist_norm=?2", params![anorm,aanorm], |r| r.get(0)).optional()?;
                let id = match existing { Some(v) => { tx.execute("UPDATE albums SET year=COALESCE(?1,year) WHERE id=?2", params![tags.year, v])?; v }, None => { let v=AlbumId::new().0; tx.execute("INSERT INTO albums (id,name,name_norm,album_artist,album_artist_norm,year) VALUES (?1,?2,?3,?4,?5,?6)", params![v,aname,anorm,album_artist,aanorm,tags.year])?; v } };
                album_id = Some(id);
            }
            let mut genre_ids = Vec::new();
            for gname in &genres {
                let norm = name_norm(gname);
                let existing: Option<String> = tx.query_row("SELECT id FROM genres WHERE name_norm=?1", params![norm], |r| r.get(0)).optional()?;
                let id = match existing { Some(v)=>v, None=>{let v=GenreId::new().0; tx.execute("INSERT INTO genres (id,name,name_norm) VALUES (?1,?2,?3)", params![v,gname,norm])?; v} };
                genre_ids.push(id);
            }
            let artist_text = artists.join(" ");
            let album_text = album_name.unwrap_or("");
            tx.execute(
                "UPDATE tracks SET title=?1,album_id=?2,album_artist=?3,track_no=?4,disc_no=?5,year=?6,title_pinyin=?7,title_initials=?8,artist_pinyin=?9,artist_initials=?10,album_pinyin=?11 WHERE id=?12",
                params![title,album_id,album_artist,tags.track_no.map(i64::from),tags.disc_no.map(i64::from),tags.year,title.to_lowercase(),title.to_lowercase(),artist_text.to_lowercase(),artist_text.to_lowercase(),album_text.to_lowercase(),tid.0],
            )?;
            tx.execute("DELETE FROM track_artists WHERE track_id=?1", params![tid.0])?;
            for (pos,aid) in artist_ids.iter().enumerate() {
                tx.execute("INSERT OR IGNORE INTO track_artists (track_id,artist_id,role,position) VALUES (?1,?2,'artist',?3)", params![tid.0,aid,pos as i64])?;
            }
            if let Some(aa) = album_artist {
                let norm=name_norm(aa);
                let id: Option<String> = tx.query_row("SELECT id FROM artists WHERE name_norm=?1", params![norm], |r| r.get(0)).optional()?;
                let aid = match id {Some(v)=>v,None=>{let v=ArtistId::new().0; tx.execute("INSERT INTO artists (id,name,name_norm,pinyin,initials) VALUES (?1,?2,?3,?4,?4)",params![v,aa,norm,aa.to_lowercase()])?; v}};
                tx.execute("INSERT OR IGNORE INTO track_artists (track_id,artist_id,role,position) VALUES (?1,?2,'album_artist',?3)",params![tid.0,aid,artist_ids.len() as i64])?;
            }
            tx.execute("DELETE FROM track_genres WHERE track_id=?1", params![tid.0])?;
            for (pos,gid) in genre_ids.iter().enumerate() { tx.execute("INSERT OR IGNORE INTO track_genres (track_id,genre_id,position) VALUES (?1,?2,?3)",params![tid.0,gid,pos as i64])?; }
            count += 1;
        }
        tx.execute("DELETE FROM artists WHERE NOT EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id=artists.id)", [])?;
        tx.execute("DELETE FROM genres WHERE NOT EXISTS (SELECT 1 FROM track_genres tg WHERE tg.genre_id=genres.id)", [])?;
        tx.execute("DELETE FROM albums WHERE NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id=albums.id)", [])?;
        tx.commit()?;
        Ok(count)
    }
    pub fn record_tag_edit(&mut self, undo_id: &str, edit_id: &str, applied_at_ms: i64, updated: u32, summary: &str, before_json: &str, after_json: &str) -> Result<(), StoreError> {
        let tx = self.write_tx()?;
        tx.execute("INSERT INTO tag_edit_log (undo_id,edit_id,applied_at_ms,updated,summary,before_json,after_json) VALUES (?1,?2,?3,?4,?5,?6,?7)", params![undo_id,edit_id,applied_at_ms,updated as i64,summary,before_json,after_json])?;
        tx.execute("DELETE FROM tag_edit_log WHERE undo_id NOT IN (SELECT undo_id FROM tag_edit_log ORDER BY applied_at_ms DESC LIMIT 30)", [])?;
        tx.commit()?;
        Ok(())
    }
    pub fn get_tag_edit(&self, undo_id: &str) -> Result<Option<TagEditLogEntry>, StoreError> {
        self.conn.query_row("SELECT undo_id,edit_id,applied_at_ms,undone_at_ms,updated,summary,before_json,after_json FROM tag_edit_log WHERE undo_id=?1", params![undo_id], |r| Ok(TagEditLogEntry {
            undo_id:r.get(0)?, edit_id:r.get(1)?, applied_at_ms:r.get(2)?, undone_at_ms:r.get(3)?, updated:r.get::<_,i64>(4)?.max(0) as u32, summary:r.get(5)?, before_json:r.get(6)?, after_json:r.get(7)?,
        })).optional().map_err(Into::into)
    }
    pub fn mark_tag_edit_undone(&mut self, undo_id: &str, now_ms: i64) -> Result<bool, StoreError> {
        let tx=self.write_tx()?;
        let n=tx.execute("UPDATE tag_edit_log SET undone_at_ms=?1 WHERE undo_id=?2 AND undone_at_ms IS NULL",params![now_ms,undo_id])?;
        tx.commit()?;
        Ok(n>0)
    }
    pub fn list_tag_edits(&self, limit: u32) -> Result<Vec<TagEditLogEntry>, StoreError> {
        let mut st=self.conn.prepare("SELECT undo_id,edit_id,applied_at_ms,undone_at_ms,updated,summary,before_json,after_json FROM tag_edit_log ORDER BY applied_at_ms DESC LIMIT ?1")?;
        let rows=st.query_map(params![limit as i64],|r|Ok(TagEditLogEntry{undo_id:r.get(0)?,edit_id:r.get(1)?,applied_at_ms:r.get(2)?,undone_at_ms:r.get(3)?,updated:r.get::<_,i64>(4)?.max(0) as u32,summary:r.get(5)?,before_json:r.get(6)?,after_json:r.get(7)?}))?;
        rows.collect::<Result<Vec<_>,_>>().map_err(Into::into)
    }

    // ------------------------------------------------------------- lyrics offset
    pub fn set_lyrics_offset(&mut self, track_id: &TrackId, offset_ms: i64) -> Result<Option<Lyrics>, StoreError> {
        let exists: Option<String> = self.conn.query_row("SELECT id FROM tracks WHERE id=?1",params![track_id.0],|r|r.get(0)).optional()?;
        if exists.is_none() { return Err(StoreError::NotFound(format!("track {track_id}"))); }
        self.conn.execute("UPDATE lyrics SET offset_ms=?1 WHERE track_id=?2",params![offset_ms,track_id.0])?;
        self.get_lyrics(track_id)
    }

    // ------------------------------------------------------------- relocation
    /// Repoint an existing track to its verified new file path, preserving ID and all associations.
    pub fn relocate_track(&mut self, track_id: &TrackId, new_path: &str, folder_id: &FolderId, now_ms: i64, mtime_ns: i64) -> Result<(), StoreError> {
        let normalized = normalize_path(new_path);
        let path = std::path::Path::new(&normalized);
        let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let tx = self.write_tx()?;
        let exists: Option<String> = tx.query_row("SELECT id FROM tracks WHERE id=?1",params![track_id.0],|r|r.get(0)).optional()?;
        if exists.is_none() { return Err(StoreError::NotFound(format!("track {track_id}"))); }
        let occupied: Option<String> = tx.query_row("SELECT id FROM tracks WHERE file_path=?1 AND id<>?2",params![normalized,track_id.0],|r|r.get(0)).optional()?;
        if occupied.is_some() { return Err(StoreError::Conflict(format!("path is already owned by another track: {normalized}"))); }
        let folder_exists: i64=tx.query_row("SELECT COUNT(*) FROM folders WHERE id=?1",params![folder_id.0],|r|r.get(0))?;
        if folder_exists==0 { return Err(StoreError::NotFound(format!("folder {folder_id}"))); }
        let n=tx.execute("UPDATE tracks SET file_path=?1,folder_id=?2,file_size=?3,mtime_ns=?4,availability='available',availability_reason=NULL WHERE id=?5",params![normalized,folder_id.0,size,mtime_ns,track_id.0])?;
        let _ = now_ms;
        if n==0 { return Err(StoreError::NotFound(format!("track {track_id}"))); }
        tx.commit()?;
        Ok(())
    }

    /// Insert a cover row already written into the application cache.
    pub fn upsert_cover_record(&mut self, c: &NewCover, now_ms: i64) -> Result<CoverRef, StoreError> {
        let byte_size=u64_to_i64(c.byte_size,"cover.byte_size")?;
        let tx=self.write_tx()?;
        tx.execute("INSERT INTO covers (id,mime,byte_size,width,height,cache_rel_path,created_at_ms,last_used_at_ms) VALUES (?1,?2,?3,?4,?5,?6,?7,?7) ON CONFLICT(id) DO UPDATE SET last_used_at_ms=excluded.last_used_at_ms",params![c.id.0,c.mime,byte_size,c.width.map(i64::from),c.height.map(i64::from),c.cache_rel_path,now_ms])?;
        tx.commit()?;
        Ok(CoverRef{id:c.id.clone(),mime:c.mime.clone(),byte_size:c.byte_size,width:c.width,height:c.height})
    }
    pub fn set_track_cover(&mut self, track_id: &TrackId, cover_id: Option<&CoverId>) -> Result<(), StoreError> {
        let tx = self.write_tx()?;
        let n = tx.execute("UPDATE tracks SET cover_id=?1 WHERE id=?2", params![cover_id.map(|c| c.0.as_str()), track_id.0])?;
        if n == 0 { return Err(StoreError::NotFound(format!("track {track_id}"))); }
        tx.commit()?;
        Ok(())
    }

    // ---------------------------------------------------------- listening stats
    pub fn listening_stats(&self, now_ms: i64) -> Result<ListeningStats, StoreError> {
        let mut out=ListeningStats{generated_at_ms:now_ms,..Default::default()};
        let (sessions, total_ms, completed, unique_tracks):(i64,i64,i64,i64)=self.conn.query_row("SELECT COUNT(*),COALESCE(SUM(listened_ms),0),COALESCE(SUM(CASE WHEN completed<>0 THEN 1 ELSE 0 END),0),COUNT(DISTINCT track_id) FROM play_history",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        out.total_sessions=sessions.max(0) as u32; out.total_listened_ms=total_ms.max(0) as u64; out.completed_sessions=completed.max(0) as u32; out.unique_tracks_played=unique_tracks.max(0) as u32;
        out.total_play_count=self.conn.query_row("SELECT COALESCE(SUM(play_count),0) FROM tracks",[],|r|r.get::<_,i64>(0))?.max(0) as u64;
        out.top_artists=self.top_names(
            "SELECT ar.name, COUNT(*) AS plays, COALESCE(SUM(ph.listened_ms),0) AS ms FROM play_history ph JOIN track_artists ta ON ta.track_id=ph.track_id AND ta.role='artist' JOIN artists ar ON ar.id=ta.artist_id GROUP BY ar.id ORDER BY plays DESC, ar.name ASC LIMIT 10",
        )?;
        out.top_genres=self.top_names(
            "SELECT g.name, COUNT(*) AS plays, COALESCE(SUM(ph.listened_ms),0) AS ms FROM play_history ph JOIN track_genres tg ON tg.track_id=ph.track_id JOIN genres g ON g.id=tg.genre_id GROUP BY g.id ORDER BY plays DESC, g.name ASC LIMIT 10",
        )?;
        {
            let mut st = self.conn.prepare(
                "SELECT t.id, t.title, t.play_count, t.played_ms
                 FROM tracks t
                 ORDER BY t.play_count DESC, t.played_ms DESC, t.title COLLATE NOCASE ASC, t.id ASC
                 LIMIT 10",
            )?;
            let rows = st.query_map([], |r| {
                Ok(TopTrackStat {
                    track_id: r.get(0)?,
                    title: r.get(1)?,
                    artists: Vec::new(),
                    play_count: r.get::<_, i64>(2)?.max(0) as u32,
                    played_ms: r.get::<_, i64>(3)?.max(0) as u64,
                })
            })?;
            out.top_tracks = rows.collect::<Result<Vec<_>, _>>()?;
            if !out.top_tracks.is_empty() {
                let ph = crate::placeholders(out.top_tracks.len());
                let sql = format!(
                    "SELECT ta.track_id, ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id WHERE ta.role = 'artist' AND ta.track_id IN ({ph}) ORDER BY ta.track_id ASC, ta.position ASC, ar.name ASC"
                );
                let ids: Vec<String> = out.top_tracks.iter().map(|t| t.track_id.clone()).collect();
                let mut artist_map: HashMap<String, Vec<String>> = HashMap::new();
                let mut ast = self.conn.prepare(&sql)?;
                let arows = ast.query_map(rusqlite::params_from_iter(ids.iter()), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in arows {
                    let (tid, name) = row?;
                    artist_map.entry(tid).or_default().push(name);
                }
                for t in out.top_tracks.iter_mut() {
                    if let Some(a) = artist_map.remove(&t.track_id) {
                        t.artists = a;
                    }
                }
            }
        }
        {
            let mut st=self.conn.prepare("SELECT started_at_ms, listened_ms FROM play_history")?;
            let rows=st.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?.max(0) as u64)))?;
            let mut days:HashMap<String,RecentDayStat>=HashMap::new();
            for row in rows {
                let (ms,listened)=row?;
                let sec=ms.div_euclid(1000);
                let days_since=sec.div_euclid(86400);
                let sod=sec.rem_euclid(86400);
                let hour=(sod/3600) as usize;
                if hour<24 {out.by_hour_utc[hour]+=listened;}
                let weekday=((days_since+4).rem_euclid(7)) as usize;
                if weekday<7 {out.by_weekday_utc[weekday]+=listened;}
                let key=utc_day_string(days_since);
                let e=days.entry(key.clone()).or_insert_with(||RecentDayStat{day:key,sessions:0,listened_ms:0});
                e.sessions+=1;e.listened_ms+=listened;
            }
            let mut v:Vec<_>=days.into_values().collect();
            v.sort_by(|a,b|b.day.cmp(&a.day));
            v.truncate(14);
            out.recent_days=v;
        }
        Ok(out)
    }
    fn top_names(&self, sql:&str)->Result<Vec<TopNameStat>,StoreError>{
        let mut st=self.conn.prepare(sql)?;
        let rows=st.query_map([],|r|Ok(TopNameStat{name:r.get(0)?,play_count:r.get::<_,i64>(1)?.max(0) as u64,listened_ms:r.get::<_,i64>(2)?.max(0) as u64}))?;
        rows.collect::<Result<Vec<_>,_>>().map_err(Into::into)
    }
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
fn utc_day_string(days_since_epoch:i64)->String{
    let z=days_since_epoch+719468;
    let era=if z>=0 {z}else {z-146096}/146097;
    let doe=z-era*146097;
    let yoe=(doe-doe/1460+doe/36524-doe/146096)/365;
    let mut y=yoe+era*400;
    let doy=doe-(365*yoe+yoe/4-yoe/100);
    let mp=(5*doy+2)/153;
    let d=doy-(153*mp+2)/5+1;
    let m=mp+if mp<10 {3}else{-9};
    if m<=2 {y+=1;}
    format!("{y:04}-{m:02}-{d:02}")
}
