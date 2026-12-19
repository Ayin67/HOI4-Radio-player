//! Self-contained ID3v2 (2.2 / 2.3 / 2.4) and ID3v1 reader.
//!
//! This exists because `lofty` cannot do legacy CJK encoding detection: ID3
//! frames whose text-encoding byte is `0` nominally hold ISO-8859-1 but very
//! often hold raw GBK / Shift-JIS / Big5 bytes. Text tags for MP3 are therefore
//! read here, with [`crate::encoding`] doing the tolerant decoding. Non-text
//! concerns (audio properties, cover art) are still read through `lofty`.

use crate::encoding::{self, CODEC_ISO88591, CODEC_UTF16, CODEC_UTF8};

/// Raw text fields recovered from an ID3 tag (values are not yet split).
#[derive(Debug, Default, Clone)]
pub struct RawTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    /// Raw `TRCK`/`TPOS` value like `"3/12"`.
    pub track: Option<String>,
    pub disc: Option<String>,
    /// Raw year text (already reduced to a 4-digit string when present).
    pub year: Option<String>,
}

/// A parsed ID3 tag plus the codec label used for the text fields.
#[derive(Debug, Clone)]
pub struct Id3Parse {
    pub tags: RawTags,
    /// `tag_encoding` label (`utf-16`, `gb18030`, …); `None` when untagged.
    pub codec: Option<&'static str>,
    /// `1` for ID3v1, `2`/`3`/`4` for the ID3v2 major version.
    pub version: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Title,
    Artist,
    Album,
    AlbumArtist,
    Genre,
    Track,
    Disc,
    Year,
}

/// Parse an ID3v2 tag from the front of `data`.
pub fn read_id3v2(data: &[u8], allow_detection: bool) -> Option<Id3Parse> {
    if data.len() < 10 || &data[0..3] != b"ID3" {
        return None;
    }
    let major = data[3];
    if !(2..=4).contains(&major) {
        return None;
    }
    let flags = data[5];
    let tag_size = synchsafe_u32(&data[6..10]) as usize;
    let end = (10usize.saturating_add(tag_size)).min(data.len());
    let mut body: Vec<u8> = data[10..end].to_vec();

    if flags & 0x40 != 0 {
        body = skip_extended_header(&body, major)?;
    }
    if flags & 0x80 != 0 {
        body = deunsync(&body);
    }

    let mut tags = RawTags::default();
    let mut codec: Option<&'static str> = None;
    let mut offset = 0usize;
    let header_len = if major == 2 { 6 } else { 10 };
    while offset + header_len <= body.len() {
        let id: &[u8] = if major == 2 { &body[offset..offset + 3] } else { &body[offset..offset + 4] };
        if !id.iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
            break;
        }
        let size = if major == 2 {
            ((body[offset + 3] as usize) << 16) | ((body[offset + 4] as usize) << 8) | (body[offset + 5] as usize)
        } else if major == 4 {
            synchsafe_u32(&body[offset + 4..offset + 8]) as usize
        } else {
            u32::from_be_bytes([body[offset + 4], body[offset + 5], body[offset + 6], body[offset + 7]]) as usize
        };
        if size == 0 || offset + header_len + size > body.len() {
            break;
        }
        let flags2 = if major >= 3 { Some((body[offset + 8], body[offset + 9])) } else { None };
        let mut frame = body[offset + header_len..offset + header_len + size].to_vec();
        offset += header_len + size;

        let (compressed, encrypted, unsync_frame, dli) = match flags2 {
            Some((_, ff)) if major == 3 => (ff & 0x80 != 0, ff & 0x40 != 0, false, false),
            Some((_, ff)) if major == 4 => (ff & 0x40 != 0, ff & 0x20 != 0, ff & 0x10 != 0, ff & 0x08 != 0),
            _ => (false, false, false, false),
        };
        if compressed || encrypted {
            continue;
        }
        if dli && frame.len() >= 4 {
            frame.drain(..4);
        }
        if unsync_frame {
            frame = deunsync(&frame);
        }

        if let Some(kind) = frame_kind(id, major) {
            if let Some((text, c)) = decode_text_frame(&frame, allow_detection) {
                if codec.is_none() || (codec == Some(CODEC_ISO88591) && c != CODEC_ISO88591) {
                    codec = Some(c);
                }
                apply(&mut tags, kind, text);
            }
        }
    }

    Some(Id3Parse { tags, codec, version: major })
}

/// Parse a trailing 128-byte ID3v1 tag (title/artist/album + year).
pub fn read_id3v1(data: &[u8], allow_detection: bool) -> Option<Id3Parse> {
    if data.len() < 128 {
        return None;
    }
    let tail = &data[data.len() - 128..];
    if &tail[0..3] != b"TAG" {
        return None;
    }
    let mut tags = RawTags::default();
    let mut codec: Option<&'static str> = None;
    let mut put = |slot: &mut Option<String>, bytes: &[u8]| {
        let d = encoding::decode_legacy(bytes, allow_detection);
        if !d.text.is_empty() {
            if codec.is_none() || (codec == Some(CODEC_ISO88591) && d.codec != CODEC_ISO88591) {
                codec = Some(d.codec);
            }
            *slot = Some(d.text);
        }
    };
    put(&mut tags.title, &tail[3..33]);
    put(&mut tags.artist, &tail[33..63]);
    put(&mut tags.album, &tail[63..93]);
    let year_raw = String::from_utf8_lossy(&tail[93..97]).into_owned();
    if let Some(y) = first_year(year_raw.trim()) {
        tags.year = Some(y);
    }
    // ID3v1 genre byte (tail[127]) is intentionally not mapped in round 1.
    Some(Id3Parse { tags, codec, version: 1 })
}

fn apply(tags: &mut RawTags, kind: FrameKind, text: String) {
    match kind {
        FrameKind::Title => {
            tags.title.get_or_insert(text);
        }
        FrameKind::Artist => {
            tags.artist.get_or_insert(text);
        }
        FrameKind::Album => {
            tags.album.get_or_insert(text);
        }
        FrameKind::AlbumArtist => {
            tags.album_artist.get_or_insert(text);
        }
        FrameKind::Genre => {
            tags.genre.get_or_insert(text);
        }
        FrameKind::Track => {
            tags.track.get_or_insert(text);
        }
        FrameKind::Disc => {
            tags.disc.get_or_insert(text);
        }
        FrameKind::Year => {
            if let Some(y) = first_year(&text) {
                tags.year.get_or_insert(y);
            }
        }
    }
}

fn frame_kind(id: &[u8], major: u8) -> Option<FrameKind> {
    if major == 2 {
        match id {
            b"TT2" => Some(FrameKind::Title),
            b"TP1" => Some(FrameKind::Artist),
            b"TAL" => Some(FrameKind::Album),
            b"TP2" => Some(FrameKind::AlbumArtist),
            b"TCO" => Some(FrameKind::Genre),
            b"TRK" => Some(FrameKind::Track),
            b"TPA" => Some(FrameKind::Disc),
            b"TYE" => Some(FrameKind::Year),
            _ => None,
        }
    } else {
        match id {
            b"TIT2" => Some(FrameKind::Title),
            b"TPE1" => Some(FrameKind::Artist),
            b"TALB" => Some(FrameKind::Album),
            b"TPE2" => Some(FrameKind::AlbumArtist),
            b"TCON" => Some(FrameKind::Genre),
            b"TRCK" => Some(FrameKind::Track),
            b"TPOS" => Some(FrameKind::Disc),
            b"TYER" | b"TDRC" | b"TORY" => Some(FrameKind::Year),
            _ => None,
        }
    }
}

/// Decode the body (everything after the encoding byte) of an ID3v2 text frame
/// into a single string, plus the codec label.
fn decode_text_frame(body: &[u8], allow_detection: bool) -> Option<(String, &'static str)> {
    if body.is_empty() {
        return None;
    }
    let enc = body[0];
    let payload = &body[1..];
    let (text, codec) = match enc {
        0 => {
            let d = encoding::decode_legacy(payload, allow_detection);
            (d.text, d.codec)
        }
        3 => {
            let s = String::from_utf8_lossy(payload).into_owned();
            let s = s.trim_end_matches('\u{0}').trim_end_matches(' ').to_string();
            (s, CODEC_UTF8)
        }
        1 | 2 => {
            let s = encoding::decode_utf16_text(enc, payload);
            (s.trim_end().to_string(), CODEC_UTF16)
        }
        _ => (String::new(), CODEC_ISO88591),
    };
    let text = text.trim_end().to_string();
    if text.is_empty() {
        None
    } else {
        Some((text, codec))
    }
}

fn first_year(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 4 <= b.len() {
        if b[i..i + 4].iter().all(|x| x.is_ascii_digit()) {
            return Some(s[i..i + 4].to_string());
        }
        i += 1;
    }
    None
}

fn synchsafe_u32(b: &[u8]) -> u32 {
    ((b[0] as u32 & 0x7F) << 21) | ((b[1] as u32 & 0x7F) << 14) | ((b[2] as u32 & 0x7F) << 7) | (b[3] as u32 & 0x7F)
}

fn synchsafe_u32_bytes(v: u32) -> [u8; 4] {
    [
        ((v >> 21) & 0x7F) as u8,
        ((v >> 14) & 0x7F) as u8,
        ((v >> 7) & 0x7F) as u8,
        (v & 0x7F) as u8,
    ]
}

fn deunsync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0usize;
    while i < data.len() {
        out.push(data[i]);
        if data[i] == 0xFF && i + 1 < data.len() && data[i + 1] == 0x00 {
            i += 1;
        }
        i += 1;
    }
    out
}

fn skip_extended_header(body: &[u8], major: u8) -> Option<Vec<u8>> {
    if major == 3 {
        if body.len() < 4 {
            return None;
        }
        let size = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
        let skip = 4usize.saturating_add(size);
        if body.len() < skip {
            return None;
        }
        Some(body[skip..].to_vec())
    } else if major == 4 {
        if body.len() < 4 {
            return None;
        }
        let size = synchsafe_u32(&body[0..4]) as usize;
        if size < 4 || body.len() < size {
            return None;
        }
        Some(body[size..].to_vec())
    } else {
        Some(body.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gbk_bytes(s: &str) -> Vec<u8> {
        let (b, _, had) = encoding_rs::GB18030.encode(s);
        assert!(!had);
        b.into_owned()
    }

    fn pad30(b: &[u8]) -> Vec<u8> {
        let mut v = b.to_vec();
        while v.len() < 30 {
            v.push(0x20);
        }
        v.truncate(30);
        v
    }

    fn build_frame(id: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut f = id.to_vec();
        f.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        f.extend_from_slice(&[0, 0]);
        f.extend_from_slice(payload);
        f
    }

    fn tag_v23(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        for f in frames {
            body.extend_from_slice(f);
        }
        let mut tag = b"ID3".to_vec();
        tag.extend_from_slice(&[3, 0, 0]);
        tag.extend_from_slice(&synchsafe_u32_bytes(body.len() as u32));
        tag.extend_from_slice(&body);
        tag
    }

    #[test]
    fn synchsafe_roundtrip() {
        assert_eq!(synchsafe_u32(&[0, 0, 0, 255]), 127);
        assert_eq!(synchsafe_u32(&[0, 0, 1, 0]), 128);
        assert_eq!(synchsafe_u32(&synchsafe_u32_bytes(123456)), 123456);
    }

    #[test]
    fn deunsync_removes_escaped_zero() {
        assert_eq!(deunsync(&[0xFF, 0x00, 0xE0]), vec![0xFF, 0xE0]);
        assert_eq!(deunsync(&[0x00, 0xFF, 0x01]), vec![0x00, 0xFF, 0x01]);
    }

    #[test]
    fn first_year_extracts_4_digits() {
        assert_eq!(first_year("2026").as_deref(), Some("2026"));
        assert_eq!(first_year("2026-01-01").as_deref(), Some("2026"));
        assert_eq!(first_year("abc").as_deref(), None);
    }

    #[test]
    fn read_id3v2_utf16_title() {
        let mut payload = vec![1u8, 0xFF, 0xFE];
        for u in "星尘漫游".encode_utf16() {
            payload.extend_from_slice(&u.to_le_bytes());
        }
        let tag = tag_v23(&[build_frame(b"TIT2", &payload)]);
        let p = read_id3v2(&tag, true).unwrap();
        assert_eq!(p.tags.title.as_deref(), Some("星尘漫游"));
        assert_eq!(p.codec, Some(CODEC_UTF16));
        assert_eq!(p.version, 3);
    }

    #[test]
    fn read_id3v2_gbk_title() {
        let mut payload = vec![0u8];
        payload.extend_from_slice(&gbk_bytes("夜航星图"));
        let tag = tag_v23(&[build_frame(b"TIT2", &payload)]);
        let p = read_id3v2(&tag, true).unwrap();
        assert_eq!(p.tags.title.as_deref(), Some("夜航星图"));
        assert_eq!(p.codec, Some(encoding::CODEC_GB18030));
    }

    #[test]
    fn read_id3v1_gbk() {
        let mut tag = b"TAG".to_vec();
        tag.extend_from_slice(&pad30(&gbk_bytes("旧时光")));
        tag.extend_from_slice(&pad30(&gbk_bytes("老歌")));
        tag.extend_from_slice(&pad30(&[]));
        tag.extend_from_slice(b"    ");
        tag.extend_from_slice(&[0u8; 30]);
        tag.push(0xFF);
        let p = read_id3v1(&tag, true).unwrap();
        assert_eq!(p.tags.title.as_deref(), Some("旧时光"));
        assert_eq!(p.tags.artist.as_deref(), Some("老歌"));
        assert_eq!(p.codec, Some(encoding::CODEC_GB18030));
        assert_eq!(p.version, 1);
    }
}
