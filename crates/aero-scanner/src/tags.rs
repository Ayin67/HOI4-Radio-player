//! File parsing orchestration: MP3 text tags from [`crate::id3`], everything
//! else (audio properties, cover art) from `lofty`.

use std::path::Path;
use std::time::UNIX_EPOCH;

use aero_core::{CoverId, FolderId, LyricLine, Lyrics, LyricsSource};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::tag::{Accessor, ItemKey, Tag};

use crate::cover;
use crate::error::ScanError;
use crate::id3::{self, RawTags};
use crate::lrc;
use crate::pinyin;
use crate::split;
use crate::{DEFAULT_MAX_COVER_BYTES, ParsedTrack, TagOptions};

/// Fully parsed audio file (scanner-internal, not the store input).
#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedAudio {
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genres: Vec<String>,
    pub track_no: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_no: Option<u32>,
    pub disc_total: Option<u32>,
    pub year: Option<i32>,
    pub duration_ms: u64,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub channels: Option<u16>,
    pub format: String,
    pub tag_encoding: Option<String>,
    pub encoding_detail: String,
    pub cover: Option<CoverData>,
    pub lyrics: Option<Lyrics>,
    pub rg_track_gain_db: Option<f32>,
    pub rg_track_peak: Option<f32>,
    pub rg_album_gain_db: Option<f32>,
    pub rg_album_peak: Option<f32>,
}

/// In-memory cover image.
#[derive(Debug, Clone)]
pub(crate) struct CoverData {
    pub data: Vec<u8>,
    pub mime: String,
}

/// Parse one audio file's tags + properties + cover + lyrics (no DB writes).
pub(crate) fn parse_audio_file(path: &Path, opts: &TagOptions, max_cover_bytes: u64) -> Result<ParsedAudio, ScanError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let format = match ext.as_str() {
        "mp3" => "mp3",
        "flac" => "flac",
        "m4a" => "m4a",
        "aac" => "aac",
        "ogg" => "ogg",
        "oga" => "oga",
        "opus" => "opus",
        "wav" => "wav",
        _ => return Err(ScanError::Unsupported(format!("unsupported extension .{ext}"))),
    };
    let is_mp3 = format == "mp3";
    let allow = opts.legacy_encoding_detection;

    let data = std::fs::read(path)?;
    // `lofty::read_from_path` rejects `.oga` by extension even when the bytes
    // are standard Ogg Vorbis / Opus; probe as Ogg Vorbis/Opus via FileType::Vorbis
    // or `Probe::new(Cursor)` with `.oga` fallback to `Ogg`.
    let lofty = if format == "oga" {
        use std::io::Cursor;
        let probed = lofty::probe::Probe::new(Cursor::new(data.as_slice()))
            .guess_file_type()
            .ok();
        match probed {
            Some(p) if p.file_type().is_some() => p.read(),
            _ => lofty::ogg::VorbisFile::read_from(&mut Cursor::new(data.as_slice()), lofty::config::ParseOptions::new())
                .map(|vf| vf.into())
                .or_else(|_| {
                    lofty::ogg::OpusFile::read_from(&mut Cursor::new(data.as_slice()), lofty::config::ParseOptions::new())
                        .map(|of| of.into())
                }),
        }
    } else {
        lofty::read_from_path(path)
    };

    let mut out = ParsedAudio { format: format.to_string(), ..Default::default() };

    // Audio properties come from lofty for every format.
    if let Ok(tf) = &lofty {
        let props = AudioFile::properties(tf);
        out.duration_ms = props.duration().as_millis() as u64;
        out.bitrate_kbps = props
            .audio_bitrate()
            .or_else(|| props.overall_bitrate())
            .map(|b| (b / 1000) as u32);
        out.sample_rate_hz = props.sample_rate();
        out.channels = props.channels().map(|c| c as u16);
    } else {
        return Err(ScanError::TagRead(format!("lofty could not parse {}", path.display())));
    }

    // Text tags.
    if is_mp3 {
        let mut codec: Option<String> = None;
        let mut detail = "filename-fallback".to_string();
        let mut raw = RawTags::default();
        if let Some(p) = id3::read_id3v2(&data, allow) {
            detail = match p.codec {
                Some(c) => format!("id3v2.{}:{}", p.version, c),
                None => format!("id3v2.{}", p.version),
            };
            codec = p.codec.map(str::to_string);
            raw = p.tags;
        } else if let Some(p) = id3::read_id3v1(&data, allow) {
            detail = match p.codec {
                Some(c) => format!("id3v1:{}", c),
                None => "id3v1".to_string(),
            };
            codec = p.codec.map(str::to_string);
            raw = p.tags;
        }
        out.title = raw.title.unwrap_or_default();
        let artist_raw = raw.artist.unwrap_or_default();
        out.artists = split::split_artists(&artist_raw, true);
        out.album = raw.album.filter(|s| !s.is_empty());
        out.album_artist = raw.album_artist.filter(|s| !s.is_empty());
        out.genres = raw.genre.as_deref().map(split::split_genres).unwrap_or_default();
        out.track_no = raw.track.as_deref().and_then(parse_number);
        out.track_total = raw.track.as_deref().and_then(parse_total);
        out.disc_no = raw.disc.as_deref().and_then(parse_number);
        out.disc_total = raw.disc.as_deref().and_then(parse_total);
        out.year = raw.year.as_deref().and_then(parse_year);
        out.tag_encoding = codec;
        out.encoding_detail = detail;
    } else if let Ok(tf) = &lofty {
        if let Some(tag) = TaggedFileExt::primary_tag(tf) {
            let title = tag.title().map(|s| s.to_string());
            let artist = tag.artist().map(|s| s.to_string());
            out.title = title.unwrap_or_default();
            out.artists = split::split_artists(&artist.unwrap_or_default(), false);
            out.album = tag.album().map(|s| s.to_string()).filter(|s| !s.is_empty());
            out.album_artist = tag.get_string(ItemKey::AlbumArtist).map(|s| s.to_string()).filter(|s| !s.is_empty());
            out.genres = tag.genre().map(|s| split::split_genres(&s.to_string())).unwrap_or_default();
            out.track_no = tag.track();
            out.track_total = tag.track_total();
            out.disc_no = tag.disk();
            out.disc_total = tag.disk_total();
            out.year = tag_year(tag);
            out.tag_encoding = Some("utf-8".to_string());
            out.encoding_detail = "utf-8".to_string();
        } else {
            out.encoding_detail = "filename-fallback".to_string();
        }
    }

    // Title fallback: file stem.
    if out.title.trim().is_empty() {
        out.title = file_stem(path);
    }

    // Cover art.
    if let Ok(tf) = &lofty {
        out.cover = extract_cover(tf, max_cover_bytes);
        if let Some(tag) = TaggedFileExt::primary_tag(tf).or_else(|| TaggedFileExt::first_tag(tf)) {
            out.rg_track_gain_db = tag.get_string(ItemKey::ReplayGainTrackGain).and_then(parse_gain_db);
            out.rg_track_peak = tag.get_string(ItemKey::ReplayGainTrackPeak).and_then(parse_peak);
            out.rg_album_gain_db = tag.get_string(ItemKey::ReplayGainAlbumGain).and_then(parse_gain_db);
            out.rg_album_peak = tag.get_string(ItemKey::ReplayGainAlbumPeak).and_then(parse_peak);
        }
    }

    // Lyrics: sidecar first, then embedded (best effort).
    if let Some(l) = load_sidecar_lyrics(path) {
        out.lyrics = Some(l);
    } else if let Ok(tf) = &lofty {
        if let Some(tag) = TaggedFileExt::primary_tag(tf) {
            if let Some(text) = tag.get_string(ItemKey::Lyrics) {
                let lines = text.lines().map(|l| LyricLine { time_ms: None, text: l.to_string() }).collect();
                out.lyrics = Some(Lyrics { source: LyricsSource::Embedded, synced: false, lines, ..Default::default() });
            }
        }
    }

    Ok(out)
}

/// Build a [`aero_store::NewTrack`] from a parsed file, writing the cover into
/// `covers_dir` when present.
pub(crate) fn build_new_track(p: &ParsedAudio, covers_dir: &Path, path: &Path, folder_id: &FolderId) -> Result<aero_store::NewTrack, ScanError> {
    let meta = std::fs::metadata(path)?;
    let file_size = meta.len();
    let file_path = path.to_string_lossy().to_string();

    let title_py = pinyin::pinyin_fields(&p.title);
    let artist_py = pinyin::pinyin_fields(&p.artists.join(" "));
    let album_py = p.album.as_deref().map(|a| pinyin::pinyin_fields(a).full).unwrap_or_default();

    let cover = match &p.cover {
        Some(c) => Some(write_cover(covers_dir, &c.data, &c.mime)?),
        None => None,
    };

    Ok(aero_store::NewTrack {
        title: p.title.clone(),
        artists: p.artists.clone(),
        album: p.album.clone(),
        album_artist: p.album_artist.clone(),
        genres: p.genres.clone(),
        track_no: p.track_no,
        disc_no: p.disc_no,
        year: p.year,
        duration_ms: p.duration_ms,
        bitrate_kbps: p.bitrate_kbps,
        sample_rate_hz: p.sample_rate_hz,
        channels: p.channels,
        format: p.format.clone(),
        file_path,
        folder_id: folder_id.clone(),
        file_size,
        mtime_ns: mtime_ns(&meta),
        cover,
        lyrics: p.lyrics.clone(),
        tag_encoding: p.tag_encoding.clone(),
        title_pinyin: title_py.full,
        title_initials: title_py.initials,
        artist_pinyin: artist_py.full,
        artist_initials: artist_py.initials,
        album_pinyin: album_py,
        rg_track_gain_db: p.rg_track_gain_db,
        rg_track_peak: p.rg_track_peak,
        rg_album_gain_db: p.rg_album_gain_db,
        rg_album_peak: p.rg_album_peak,
    })
}

/// Parse one file, write its cover into `covers_dir` and upsert it into `store`.
pub fn parse_and_store_file(
    store: &mut aero_store::Store,
    covers_dir: &Path,
    path: &Path,
    folder_id: &FolderId,
    opts: &TagOptions,
    now_ms: i64,
) -> Result<(ParsedTrack, aero_store::UpsertOutcome), ScanError> {
    let parsed = parse_audio_file(path, opts, DEFAULT_MAX_COVER_BYTES)?;
    let new_track = build_new_track(&parsed, covers_dir, path, folder_id)?;
    let outcome = store.upsert_scanned_track(&new_track, now_ms)?;
    let encoding_detail = parsed.encoding_detail.clone();
    Ok((ParsedTrack { new_track, encoding_detail }, outcome))
}

/// Modified time of a file in nanoseconds since the Unix epoch.
pub(crate) fn mtime_ns(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

fn extract_cover(tf: &lofty::file::TaggedFile, max_bytes: u64) -> Option<CoverData> {
    let tag = TaggedFileExt::primary_tag(tf).or_else(|| TaggedFileExt::first_tag(tf))?;
    let chosen = tag.get_picture_type(PictureType::CoverFront).or_else(|| tag.pictures().first())?;
    if chosen.data().len() as u64 > max_bytes {
        return None;
    }
    let data = chosen.data().to_vec();
    let mime = cover::sniff_mime(&data).to_string();
    Some(CoverData { data, mime })
}

fn write_cover(covers_dir: &Path, data: &[u8], mime: &str) -> Result<aero_store::NewCover, ScanError> {
    let hex = cover::sha256_hex(data);
    let ext = cover::mime_to_ext(mime);
    let rel = format!("{hex}.{ext}");
    let abs = covers_dir.join(&rel);
    if !abs.exists() {
        std::fs::create_dir_all(covers_dir)?;
        let nanos = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let tmp = covers_dir.join(format!(".{hex}.{}.{}.tmp", std::process::id(), nanos));
        std::fs::write(&tmp, data)?;
        match std::fs::rename(&tmp, &abs) {
            Ok(()) => {}
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                if !abs.exists() {
                    return Err(ScanError::Io(e));
                }
            }
        }
    }
    let (width, height) = cover::probe_image_dims(data);
    Ok(aero_store::NewCover {
        id: CoverId::from_content_hash(&hex),
        mime: mime.to_string(),
        byte_size: data.len() as u64,
        width,
        height,
        cache_rel_path: rel,
    })
}

fn load_sidecar_lyrics(path: &Path) -> Option<Lyrics> {
    let lrc_path = path.with_extension("lrc");
    let bytes = std::fs::read(&lrc_path).ok()?;
    Some(lrc::parse_lrc_bytes(&bytes, true))
}

fn parse_gain_db(raw: &str) -> Option<f32> {
    let s = raw.trim();
    let s = s.strip_suffix("dB").or_else(|| s.strip_suffix("db")).unwrap_or(s).trim();
    let v: f32 = s.parse().ok()?;
    if v.is_finite() && (-100.0..=100.0).contains(&v) { Some(v) } else { None }
}

fn parse_peak(raw: &str) -> Option<f32> {
    let v: f32 = raw.trim().parse().ok()?;
    if v.is_finite() && v >= 0.0 { Some(v) } else { None }
}

fn tag_year(tag: &Tag) -> Option<i32> {
    for key in [ItemKey::Year, ItemKey::RecordingDate] {
        if let Some(s) = tag.get_string(key) {
            if let Some(y) = parse_year(s) {
                return Some(y);
            }
        }
    }
    None
}

fn parse_year(s: &str) -> Option<i32> {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 4 <= b.len() {
        if b[i..i + 4].iter().all(|x| x.is_ascii_digit()) {
            return s[i..i + 4].parse().ok();
        }
        i += 1;
    }
    None
}

fn parse_number(s: &str) -> Option<u32> {
    s.split('/').next()?.trim().parse().ok()
}

fn parse_total(s: &str) -> Option<u32> {
    let mut it = s.split('/');
    it.next();
    it.next()?.trim().parse().ok()
}

fn file_stem(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string()
}
