//! Online lyrics provider: LRCLIB (https://lrclib.net, open community lyrics API,
//! no account or API key). Only title/artist/album/duration supplied by the
//! caller are sent. Results are returned as a unified [`OnlineLyrics`] model.

use std::sync::atomic::AtomicBool;

use serde_json::Value;

use crate::adapters::CallCtx;
use crate::error::{SourceError, SourceResult};
use crate::http::{encode_query, HttpTransport};
use crate::model::{OnlineLyricLine, OnlineLyrics};

pub const PROVIDER_ID: &str = "lrclib";
const BASE: &str = "https://lrclib.net/api";

/// Parse standard LRC text into timed lines. Enhanced word tags are stripped.
pub fn parse_lrc(text: &str) -> Vec<OnlineLyricLine> {
    let mut out: Vec<(u64, usize, String)> = Vec::new();
    for (order, raw) in text.lines().enumerate() {
        let mut rest = raw.trim();
        let mut stamps: Vec<u64> = Vec::new();
        loop {
            if !rest.starts_with('[') { break; }
            let Some(end) = rest.find(']') else { break };
            let tag = &rest[1..end];
            let parsed = parse_stamp(tag);
            match parsed {
                Some(ms) => { stamps.push(ms); rest = rest[end + 1..].trim_start(); }
                None => break, // metadata tag like [ar:...] or malformed
            }
        }
        if stamps.is_empty() { continue; }
        let text = strip_word_tags(rest);
        for ms in stamps { out.push((ms, order, text.clone())); }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    out.into_iter().map(|(ms, _, text)| OnlineLyricLine { time_ms: Some(ms), text }).collect()
}

fn strip_word_tags(mut s: &str) -> String {
    let mut out = String::new();
    loop {
        if let Some(start) = s.find('<') {
            if let Some(rel_end) = s[start..].find('>') {
                let tag = &s[start + 1..start + rel_end];
                if tag.contains(':') && tag.chars().any(|c| c.is_ascii_digit()) {
                    out.push_str(&s[..start]);
                    s = &s[start + rel_end + 1..];
                    continue;
                }
            }
        }
        out.push_str(s);
        break;
    }
    out.trim().to_string()
}

fn parse_stamp(tag: &str) -> Option<u64> {
    let (mm, ss) = tag.split_once(':')?;
    if mm.is_empty() || !mm.chars().all(|c| c.is_ascii_digit()) { return None; }
    let minutes: u64 = mm.parse().ok()?;
    let (sec_str, frac) = match ss.split_once(['.', ':']) {
        Some((a, b)) => (a, Some(b)),
        None => (ss, None),
    };
    if sec_str.len() != 2 || !sec_str.chars().all(|c| c.is_ascii_digit()) { return None; }
    let secs: u64 = sec_str.parse().ok()?;
    if secs >= 60 { return None; }
    let ms = match frac {
        None => 0,
        Some(f) => {
            if f.is_empty() || f.len() > 3 || !f.chars().all(|c| c.is_ascii_digit()) { return None; }
            let n: u64 = f.parse().ok()?;
            match f.len() { 1 => n * 100, 2 => n * 10, _ => n }
        }
    };
    Some(minutes * 60_000 + secs * 1000 + ms)
}

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(|x| x.as_str()).map(str::to_string) }

pub fn choose_best<'a>(records: &'a [Value], want_duration_ms: Option<u64>) -> Option<&'a Value> {
    let score = |r: &Value| -> (u8, u64) {
        let synced = r.get("syncedLyrics").and_then(|x| x.as_str()).map(|x| !x.trim().is_empty()).unwrap_or(false);
        let dur_diff = match (want_duration_ms, r.get("duration").and_then(|d| d.as_f64())) {
            (Some(w), Some(d)) => ((w as f64 / 1000.0 - d).abs() * 1000.0) as u64,
            _ => u64::MAX / 4,
        };
        (if synced { 0 } else { 1 }, dur_diff)
    };
    records.iter().min_by_key(|r| score(r))
}

pub fn lyrics_from_record(r: &Value) -> OnlineLyrics {
    let synced_raw = s(r, "syncedLyrics").unwrap_or_default();
    let lines = if synced_raw.trim().is_empty() { Vec::new() } else { parse_lrc(&synced_raw) };
    let plain = s(r, "plainLyrics").filter(|x| !x.trim().is_empty());
    let mut out_lines = lines;
    if out_lines.is_empty() {
        if let Some(p) = &plain {
            out_lines = p.lines().map(|l| OnlineLyricLine { time_ms: None, text: l.to_string() }).collect();
        }
    }
    OnlineLyrics {
        provider: PROVIDER_ID.into(),
        found: !out_lines.is_empty() || r.get("instrumental").and_then(|x| x.as_bool()).unwrap_or(false),
        synced: !out_lines.is_empty() && out_lines[0].time_ms.is_some(),
        lines: out_lines,
        plain_lyrics: plain,
        track_name: s(r, "trackName"),
        artist_name: s(r, "artistName"),
        album_name: s(r, "albumName"),
        instrumental: r.get("instrumental").and_then(|x| x.as_bool()).unwrap_or(false),
    }
}

fn not_found(provider: &str) -> OnlineLyrics {
    OnlineLyrics { provider: provider.into(), found: false, synced: false, lines: Vec::new(), plain_lyrics: None, track_name: None, artist_name: None, album_name: None, instrumental: false }
}

pub fn search_online(transport: &dyn HttpTransport, timeout_ms: u64, cancel: &AtomicBool, now_ms: i64, title: &str, artist: &str, album: Option<&str>, duration_ms: Option<u64>) -> SourceResult<OnlineLyrics> {
    let title = title.trim();
    let artist = artist.trim();
    if title.is_empty() || artist.is_empty() { return Err(SourceError::invalid("both title and artist are required for online lyrics")); }
    if title.chars().count() > 200 || artist.chars().count() > 200 { return Err(SourceError::invalid("title/artist is too long")); }
    let ctx = CallCtx { transport, timeout_ms, cancel, now_ms };
    ctx.check_cancel()?;
    // Prefer exact-ish lookup by track/artist; fall back to free search endpoint.
    let mut pairs: Vec<(&str, String)> = vec![("track_name", title.to_string()), ("artist_name", artist.to_string())];
    if let Some(a) = album.filter(|a| !a.trim().is_empty()) { pairs.push(("album_name", a.trim().to_string())); }
    if let Some(ms) = duration_ms { pairs.push(("duration", (ms / 1000).to_string())); }
    let query_pairs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // Try the get endpoint first (exact match); 404 is a normal not-found, not an error.
    let get_url = format!("{BASE}/get?{}", encode_query(&query_pairs));
    ctx.check_cancel()?;
    let resp = transport.execute(&crate::http::HttpRequest::get(&get_url, timeout_ms, 2 * 1024 * 1024)).map_err(|e| e.to_source_error())?;
    ctx.check_cancel()?;
    match resp.status {
        200 => {
            let v = resp.json()?;
            return Ok(lyrics_from_record(&v));
        }
        404 => {}
        429 => return Err(SourceError::rate_limited(resp.header("retry-after").and_then(|s| s.trim().parse::<u64>().ok()).map(|s| s.saturating_mul(1000)))),
        401 | 403 => return Err(SourceError::upstream(resp.status, "LRCLIB rejected the request")),
        other if other >= 500 => return Err(SourceError::upstream(other, "LRCLIB is temporarily unavailable")),
        other if other >= 400 => return Err(SourceError::upstream(other, "LRCLIB rejected the lookup parameters")),
        _ => {}
    }
    // Fallback: free search endpoint.
    let q = format!("{artist} {title}");
    let mut search_pairs: Vec<(&str, &str)> = vec![("track_name", title), ("artist_name", artist), ("q", &q)];
    let album_owned = album.unwrap_or("").trim().to_string();
    if !album_owned.is_empty() { search_pairs.push(("album_name", &album_owned)); }
    let search_url = format!("{BASE}/search?{}", encode_query(&search_pairs));
    ctx.check_cancel()?;
    let resp = transport.execute(&crate::http::HttpRequest::get(&search_url, timeout_ms, 3 * 1024 * 1024)).map_err(|e| e.to_source_error())?;
    ctx.check_cancel()?;
    match resp.status {
        200 => {
            let v = resp.json()?;
            let Some(arr) = v.as_array() else { return Ok(not_found(PROVIDER_ID)); };
            if arr.is_empty() { return Ok(not_found(PROVIDER_ID)); }
            match choose_best(arr, duration_ms) { Some(r) => Ok(lyrics_from_record(r)), None => Ok(not_found(PROVIDER_ID)) }
        }
        404 => Ok(not_found(PROVIDER_ID)),
        429 => Err(SourceError::rate_limited(None)),
        other => Err(SourceError::upstream(other, format!("LRCLIB returned HTTP {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lrc_parsing_handles_offsets_word_tags_and_ordering() {
        let lrc = "[ar:Someone]\n[00:12.50]Second line\n[00:02.5]<00:02.50>First <00:03.00>line\n[00:12.50][00:30.00]Chorus\n[ti:Title]\nbad line";
        let out = parse_lrc(lrc);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0].time_ms, Some(2500)); assert_eq!(out[0].text, "First line");
        assert_eq!(out[1].time_ms, Some(12500)); assert_eq!(out[1].text, "Second line");
        assert_eq!(out[2].text, "Chorus"); assert_eq!(out[3].time_ms, Some(30000));
    }
    #[test]
    fn prefers_synced_and_closest_duration() {
        let recs = vec![
            serde_json::json!({"duration":200,"plainLyrics":"plain only","syncedLyrics":null}),
            serde_json::json!({"duration":205,"plainLyrics":"p","syncedLyrics":"[00:01.00]near"}),
            serde_json::json!({"duration":260,"plainLyrics":"p","syncedLyrics":"[00:01.00]far"}),
        ];
        let r = choose_best(&recs, Some(204_000)).unwrap();
        assert_eq!(r["duration"], 205);
        let l = lyrics_from_record(r);
        assert!(l.found && l.synced && l.lines.len() == 1 && l.lines[0].text == "near");
        let u = lyrics_from_record(&recs[0]);
        assert!(u.found && !u.synced && u.lines[0].time_ms.is_none());
    }
}
