//! Structured lyric timeline, per-track offsets and playback lyric-line events.

use aero_core::*;
use serde_json::{json, Value};

use crate::{map_store, Inner, Params};

fn translation_at(lyrics: &Lyrics, time_ms: Option<u64>) -> Option<String> {
    let t = time_ms?;
    lyrics.translations.iter().find(|l| l.time_ms == Some(t)).map(|l| l.text.clone())
}

fn line_json(idx: usize, line: &LyricLine, translation: Option<String>) -> Value {
    let mut v = json!({"index": idx, "timeMs": line.time_ms, "text": line.text});
    if let Some(t) = translation { v["translation"] = json!(t); }
    v
}

impl Inner {
    pub(crate) fn h_set_lyrics_offset(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let tid = TrackId::from_raw(p.str("trackId")?);
        if self.store.get_track(&tid).map_err(|e| map_store(e, "get track"))?.is_none() { return Err(ApiError::not_found(format!("track {tid} not found"))); }
        let off = p.raw("offsetMs").and_then(|v| v.as_i64()).ok_or_else(|| ApiError::invalid_params("`offsetMs` must be an integer"))?;
        if !(-600_000..=600_000).contains(&off) { return Err(ApiError::invalid_params("`offsetMs` must be within -600000..=600000")); }
        let out = self.store.set_lyrics_offset(&tid, off).map_err(|e| map_store(e, "set lyrics offset"))?;
        let l = out.unwrap_or(Lyrics { offset_ms: off, ..Default::default() });
        self.last_lyric_track = None;
        serde_json::to_value(l).map_err(crate::json_err)
    }
    pub(crate) fn h_lyrics_timeline(&mut self, p: &Params<'_>) -> Result<Value, ApiError> {
        let tid = TrackId::from_raw(p.str("trackId")?);
        if self.store.get_track(&tid).map_err(|e| map_store(e, "get track"))?.is_none() { return Err(ApiError::not_found(format!("track {tid} not found"))); }
        let pos = match p.opt_u64("positionMs")? { Some(v) => v, None => if self.playback.track_id.as_ref()==Some(&tid) { self.live_position_ms() } else { 0 } };
        let lyrics = self.store.get_lyrics(&tid).map_err(|e| map_store(e, "lyrics"))?.unwrap_or_default();
        let mut current = None; let mut next = None;
        if lyrics.synced {
            let timed: Vec<(usize,&LyricLine)> = lyrics.lines.iter().enumerate().filter(|(_,l)|l.time_ms.is_some()).collect();
            let cur_pos = timed.iter().rposition(|(_,l)| l.time_ms.unwrap_or(0) <= pos);
            if let Some(ci) = cur_pos {
                let (idx,line)=timed[ci]; current=Some(line_json(idx,line,translation_at(&lyrics,line.time_ms)));
                if let Some((ni,nl))=timed.get(ci+1){ next=Some(line_json(*ni,nl,translation_at(&lyrics,nl.time_ms))); }
            } else if let Some((idx,line))=timed.first() { next=Some(line_json(*idx,line,translation_at(&lyrics,line.time_ms))); }
        }
        Ok(json!({"trackId": tid, "positionMs": pos, "offsetMs": lyrics.offset_ms, "synced": lyrics.synced, "current": current, "next": next, "lines": lyrics.lines, "translations": lyrics.translations}))
    }
    /// Emit playback.lyricLine only when the real audio clock moves into a new line.
    pub(crate) fn pump_lyric(&mut self) {
        if self.playback.status != PlaybackStatus::Playing { return; }
        let Some(tid) = self.playback.track_id.clone() else { return; };
        let Ok(Some(lyrics)) = self.store.get_lyrics(&tid) else { return; };
        if !lyrics.synced || lyrics.lines.is_empty() { return; }
        let pos = self.playback.position_ms;
        let Some((idx,line)) = lyrics.lines.iter().enumerate().rev().find(|(_,l)|l.time_ms.unwrap_or(u64::MAX) <= pos) else { return; };
        if self.last_lyric_track.as_ref() == Some(&(tid.clone(), idx)) { return; }
        self.last_lyric_track = Some((tid.clone(), idx));
        let next_time = lyrics.lines.get(idx+1).and_then(|l|l.time_ms);
        let mut data = json!({"trackId": tid, "index": idx, "timeMs": line.time_ms.unwrap_or(0), "text": line.text, "offsetMs": lyrics.offset_ms});
        if let Some(t)=translation_at(&lyrics,line.time_ms){data["translation"]=json!(t);}
        if let Some(n)=next_time{data["nextTimeMs"]=json!(n);}
        self.push_event(events::PLAYBACK_LYRIC_LINE,data);
    }
}
