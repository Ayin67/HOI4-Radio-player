//! Playlists, favourites, playback history and radio station generation.

use aero_core::*;
use aero_store::Page;
use serde_json::{json, Value};

use crate::{map_store, Inner, Params};

fn to_value<T: serde::Serialize>(v: &T) -> Result<Value, ApiError> {
    serde_json::to_value(v).map_err(crate::json_err)
}

fn validate_playlist_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(ApiError::invalid_params("playlist name must not be empty"));
    }
    if name.chars().count() > 120 {
        return Err(ApiError::invalid_params("playlist name is too long (max 120 characters)"));
    }
    Ok(name.to_string())
}

impl Inner {
    // ========================================================== playlists

    pub(crate) fn h_playlist_list(&mut self, _p: &Params) -> Result<Value, ApiError> {
        let items = self.store.list_playlists().map_err(|e| map_store(e, "list playlists"))?;
        let total = items.len();
        Ok(json!({"items": items, "total": total}))
    }

    pub(crate) fn h_playlist_get(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = PlaylistId::from_raw(p.str("playlistId")?);
        match self.store.get_playlist_detail(&id).map_err(|e| map_store(e, "get playlist"))? {
            Some(detail) => to_value(&detail),
            None => Err(ApiError::not_found(format!("playlist {id} not found"))),
        }
    }

    pub(crate) fn h_playlist_create(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let name = validate_playlist_name(&p.str("name")?)?;
        let description = p.opt_str("description")?.unwrap_or_default();
        let pl = self.store.create_playlist(&name, &description, now).map_err(|e| map_store(e, "create playlist"))?;
        self.commit_library(now);
        to_value(&pl)
    }

    pub(crate) fn h_playlist_rename(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let id = PlaylistId::from_raw(p.str("playlistId")?);
        let name = validate_playlist_name(&p.str("name")?)?;
        let pl = self.store.rename_playlist(&id, &name, now).map_err(|e| map_store(e, "rename playlist"))?;
        self.commit_library(now);
        to_value(&pl)
    }

    pub(crate) fn h_playlist_delete(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let id = PlaylistId::from_raw(p.str("playlistId")?);
        self.store.delete_playlist(&id).map_err(|e| map_store(e, "delete playlist"))?;
        self.commit_library(now);
        Ok(json!({"deleted": true}))
    }

    fn parse_track_ids(&self, p: &Params) -> Result<Vec<TrackId>, ApiError> {
        let ids: Vec<TrackId> = p.str_vec("trackIds")?.into_iter().map(TrackId::from_raw).collect();
        if ids.is_empty() {
            return Err(ApiError::invalid_params("`trackIds` must not be empty"));
        }
        Ok(ids)
    }

    pub(crate) fn h_playlist_add_tracks(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let id = PlaylistId::from_raw(p.str("playlistId")?);
        let ids = self.parse_track_ids(p)?;
        let position = p.opt_u32("position")?;
        let pl = self.store.add_playlist_tracks(&id, &ids, position, now).map_err(|e| map_store(e, "add tracks"))?;
        self.commit_library(now);
        to_value(&pl)
    }

    pub(crate) fn h_playlist_remove_item(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let id = PlaylistId::from_raw(p.str("playlistId")?);
        let position = p.u32("position")?;
        let pl = self.store.remove_playlist_item(&id, position, now).map_err(|e| map_store(e, "remove item"))?;
        self.commit_library(now);
        to_value(&pl)
    }

    pub(crate) fn h_playlist_move_item(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let id = PlaylistId::from_raw(p.str("playlistId")?);
        let from = p.u32("from")?;
        let to = p.u32("to")?;
        let pl = self.store.move_playlist_item(&id, from, to, now).map_err(|e| map_store(e, "move item"))?;
        self.commit_library(now);
        to_value(&pl)
    }

    // ========================================================== favorites

    pub(crate) fn h_favorites_list(&mut self, p: &Params) -> Result<Value, ApiError> {
        let offset = p.u32_or("offset", 0)?;
        let limit = p.u32_or("limit", 200)?.min(5000);
        let page: Page<Track> = self.store.list_favorites(offset, limit).map_err(|e| map_store(e, "list favorites"))?;
        to_value(&page)
    }

    pub(crate) fn h_favorites_set(&mut self, p: &Params, force: Option<bool>, now: i64) -> Result<Value, ApiError> {
        let tid = TrackId::from_raw(p.str("trackId")?);
        let force = match force {
            Some(v) => Some(v),
            None => p.opt_bool("favorite")?,
        };
        let track = self.store.get_track(&tid).map_err(|e| map_store(e, "get track"))?;
        let Some(track) = track else {
            return Err(ApiError::not_found(format!("track {tid} not found")));
        };
        let target = force.unwrap_or(!track.favorite);
        let fav = self.store.set_favorite(&tid, target, now).map_err(|e| map_store(e, "set favorite"))?;
        self.commit_library(now);
        Ok(json!({"trackId": tid, "favorite": fav}))
    }

    // ============================================================ history

    pub(crate) fn h_history_list(&mut self, p: &Params) -> Result<Value, ApiError> {
        let offset = p.u32_or("offset", 0)?;
        let limit = p.u32_or("limit", 50)?.min(5000);
        let page: Page<HistoryEntry> = self.store.list_history(offset, limit).map_err(|e| map_store(e, "history"))?;
        to_value(&page)
    }

    pub(crate) fn h_history_clear(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        let cleared = self.store.clear_history().map_err(|e| map_store(e, "clear history"))?;
        self.commit_library(now);
        Ok(json!({"cleared": cleared}))
    }

    // ============================================================== radio

    pub(crate) fn h_radio_start(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let kind_raw = p.str("kind")?;
        let kind = match kind_raw.as_str() {
            "library" => RadioKind::Library,
            "favorites" => RadioKind::Favorites,
            "artist" => RadioKind::Artist,
            "album" => RadioKind::Album,
            "genre" => RadioKind::Genre,
            other => return Err(ApiError::invalid_params(format!("unknown radio kind `{other}`"))),
        };
        let seed_id = p.opt_str("seedId")?.or_else(|| match kind {
            RadioKind::Library | RadioKind::Favorites => None,
            _ => None,
        });
        let limit = p.u32_or("limit", 50)?.clamp(1, 1000) as usize;
        let play = p.opt_bool("play")?.unwrap_or(true);

        let mut filter = LibraryFilter { include_unavailable: false, ..Default::default() };
        match kind {
            RadioKind::Library | RadioKind::Favorites => {
                if kind == RadioKind::Favorites {
                    filter.favorites_only = true;
                }
            }
            RadioKind::Artist => {
                let seed = seed_id.ok_or_else(|| ApiError::invalid_params("`seedId` (artistId) is required for artist radio"))?;
                let aid = ArtistId::from_raw(seed);
                let artist = self.store.get_artist(&aid).map_err(|e| map_store(e, "get artist"))?;
                if artist.is_none() {
                    return Err(ApiError::not_found(format!("artist {aid} not found")));
                }
                filter.artist_id = Some(aid.0);
            }
            RadioKind::Album => {
                let seed = seed_id.ok_or_else(|| ApiError::invalid_params("`seedId` (albumId) is required for album radio"))?;
                let alid = AlbumId::from_raw(seed);
                let album = self.store.get_album(&alid).map_err(|e| map_store(e, "get album"))?;
                if album.is_none() {
                    return Err(ApiError::not_found(format!("album {alid} not found")));
                }
                filter.album_id = Some(alid.0);
            }
            RadioKind::Genre => {
                let seed = seed_id.ok_or_else(|| ApiError::invalid_params("`seedId` (genreId) is required for genre radio"))?;
                let gid = GenreId::from_raw(seed);
                let genre = self.store.get_genre(&gid).map_err(|e| map_store(e, "get genre"))?;
                if genre.is_none() {
                    return Err(ApiError::not_found(format!("genre {gid} not found")));
                }
                filter.genre_id = Some(gid.0);
            }
        }

        let mut ids = self.store.list_available_track_ids(&filter).map_err(|e| map_store(e, "radio candidates"))?;
        if ids.is_empty() {
            return Err(ApiError::not_found("no available tracks for this radio"));
        }
        {
            use rand::seq::SliceRandom;
            ids.shuffle(&mut self.rng);
        }
        ids.truncate(limit);
        // Start the queue in shuffle mode over the generated pool. Replacing the
        // queue records an undo step; the radio itself is not persisted as a
        // named station (round 1).
        self.sample_stats(now);
        self.close_session(now, false);
        self.engine_stop();
        self.queue.set_mode(PlayMode::Shuffle, &mut self.rng);
        self.queue.replace(ids, Some(0), &mut self.rng);
        self.playback.mode = PlayMode::Shuffle;
        self.playback.error = None;
        if play {
            let res = self.play_current_with_autoskip(0, now);
            self.commit_state(now);
            return match res {
                Ok(()) => to_value(&self.playback),
                Err(e) => Err(e),
            };
        }
        self.load_current_paused(now);
        self.commit_state(now);
        to_value(&self.playback)
    }
}
