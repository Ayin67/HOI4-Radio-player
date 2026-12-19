//! LRC (synchronized lyrics) parsing with legacy-encoding and bilingual support.

use std::collections::BTreeMap;

use aero_core::{LyricLine, Lyrics, LyricsSource, RawLyricLine};
use encoding_rs::{UTF_16BE, UTF_16LE};

use crate::encoding::decode_legacy;

/// Parse already-decoded UTF-8 LRC text (v1-compatible entry point).
pub fn parse_lrc(text: &str) -> Lyrics {
    parse_text(text, LyricsSource::Sidecar, None, vec![])
}

/// Detect the encoding of raw `.lrc` bytes and parse them. Supports UTF-8 (with
/// or without BOM), UTF-16 LE/BE with BOM, GBK/GB18030, Shift-JIS, Big5,
/// EUC-KR and Windows-1252. Malformed bytes degrade lossily and never panic.
pub fn parse_lrc_bytes(raw: &[u8], allow_legacy_detection: bool) -> Lyrics {
    let (text, encoding): (String, String) = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (String::from_utf8_lossy(&raw[3..]).into_owned(), "utf-8-bom".into())
    } else if raw.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = UTF_16LE.decode(&raw[2..]);
        (cow.into_owned(), "utf-16le".into())
    } else if raw.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = UTF_16BE.decode(&raw[2..]);
        (cow.into_owned(), "utf-16be".into())
    } else if let Ok(s) = std::str::from_utf8(raw) {
        (s.to_string(), "utf-8".into())
    } else {
        // Whole lyrics files are long enough for the existing candidate scorer;
        // it maps GBK bytes to GB18030 (the superset used by WHATWG encoding_rs).
        let d = decode_legacy(raw, allow_legacy_detection);
        (d.text, d.codec.to_string())
    };
    let mut out = parse_text(&text, LyricsSource::Sidecar, Some(encoding), vec![]);
    // Preserve untagged plain text too (a `.lrc` with no timestamps).
    if out.lines.is_empty() {
        let plain: Vec<LyricLine> = text
            .trim_start_matches('\u{FEFF}')
            .lines()
            .map(|l| l.trim().trim_end_matches('\r'))
            .filter(|l| !l.is_empty() && !is_metadata_only(l))
            .map(|l| LyricLine { time_ms: None, text: l.to_string() })
            .collect();
        out.lines = plain;
        out.synced = false;
    }
    out
}

#[derive(Default)]
struct Bucket {
    texts: Vec<String>,
}

fn is_metadata_only(line: &str) -> bool {
    line.starts_with('[') && line.ends_with(']') && !parse_timestamp(&line[1..line.len() - 1]).is_some()
}

fn parse_text(text: &str, source: LyricsSource, encoding: Option<String>, _unused: Vec<LyricLine>) -> Lyrics {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut buckets: BTreeMap<u64, Bucket> = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        let mut times: Vec<u64> = Vec::new();
        let mut rest = line;
        while let Some(stripped) = rest.strip_prefix('[') {
            match stripped.find(']') {
                Some(close) => {
                    let tag = &stripped[..close];
                    if let Some(ms) = parse_timestamp(tag) {
                        times.push(ms);
                        rest = &stripped[close + 1..];
                    } else {
                        break;
                    }
                }
                None => break,
            }
        }
        if times.is_empty() {
            continue;
        }
        let content = strip_word_timestamps(rest.trim());
        if content.is_empty() {
            // Instrumental break lines still occupy a timestamp; keep one empty marker.
            continue;
        }
        for ms in times {
            let b = buckets.entry(ms).or_default();
            if !b.texts.iter().any(|t| t == &content) {
                b.texts.push(content.clone());
            }
        }
    }
    if buckets.is_empty() {
        return Lyrics { source, synced: false, encoding, raw_lines: None, ..Default::default() };
    }
    let mut lines = Vec::new();
    let mut translations = Vec::new();
    let mut raw_lines = Vec::new();
    for (ms, b) in buckets {
        let Some(first) = b.texts.first() else { continue };
        let mut iter = b.texts.iter().skip(1);
        let tr = iter.next().cloned();
        lines.push(LyricLine { time_ms: Some(ms), text: first.clone() });
        raw_lines.push(RawLyricLine { time_ms: Some(ms), text: first.clone(), translation: tr.clone() });
        if let Some(tr) = tr {
            translations.push(LyricLine { time_ms: Some(ms), text: tr });
        }
        for extra in iter {
            translations.push(LyricLine { time_ms: Some(ms), text: extra.clone() });
        }
    }
    Lyrics {
        source,
        synced: true,
        lines,
        offset_ms: 0,
        encoding,
        translations,
        raw_lines: Some(raw_lines),
    }
}

fn strip_word_timestamps(text: &str) -> String {
    // Enhanced LRC word tags like `<00:01.20>` are presentation hints; keep the words.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('<') {
        let after = &rest[pos + 1..];
        if let Some(end) = after.find('>') {
            if parse_timestamp(&after[..end]).is_some() {
                out.push_str(&rest[..pos]);
                rest = &after[end + 1..];
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or('<');
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Parse `[mm:ss.xx]` / `[mm:ss]` / `[mm:ss:xx]` to milliseconds.
fn parse_timestamp(tag: &str) -> Option<u64> {
    let (mm, rest) = tag.split_once(':')?;
    let minutes: u64 = mm.trim().parse().ok()?;
    let (sec, frac) = match rest.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => match rest.split_once(':') {
            Some((a, b)) => (a, Some(b)),
            None => (rest, None),
        },
    };
    let seconds: u64 = sec.trim().parse().ok()?;
    if seconds >= 60 {
        return None;
    }
    let mut ms = minutes.saturating_mul(60_000).saturating_add(seconds.saturating_mul(1000));
    if let Some(f) = frac {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let fv: u64 = f.parse().ok()?;
        let denom = 10u64.saturating_pow(f.len() as u32);
        if denom != 0 {
            ms = ms.saturating_add(fv.saturating_mul(1000) / denom);
        }
    }
    Some(ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_six_timed_lines_including_multi_timestamp() {
        let text = "[ti:星海拾遗]\n[ar:测试歌手]\n[al:证据集]\n\
                    [00:00.00]星海拾遗\n[00:00.40]沿着航线出发\n[00:00.80]回声穿过夜空\n\
                    [00:01.20]在星河尽头相遇\n[00:01.60][00:01.80]副歌：星海拾遗\n";
        let l = parse_lrc(text);
        assert_eq!(l.source, LyricsSource::Sidecar);
        assert!(l.synced);
        assert_eq!(l.lines.len(), 6);
        assert_eq!(l.lines[0].time_ms, Some(0));
        assert_eq!(l.lines[0].text, "星海拾遗");
        assert_eq!(l.lines[4].time_ms, Some(1600));
        assert_eq!(l.lines[5].time_ms, Some(1800));
        assert_eq!(l.lines[4].text, "副歌：星海拾遗");
        assert_eq!(l.lines[5].text, "副歌：星海拾遗");
    }

    #[test]
    fn strips_bom_and_skips_metadata() {
        let text = "\u{FEFF}[ti:x]\n[00:10]hello\n";
        let l = parse_lrc(text);
        assert_eq!(l.lines.len(), 1);
        assert_eq!(l.lines[0].time_ms, Some(10_000));
        assert_eq!(l.lines[0].text, "hello");
    }

    #[test]
    fn sorts_out_of_order_and_pairs_same_timestamp_translation() {
        let text = "[00:12.50]Good night\n[00:01.00]Hello\n[00:01.00]你好\n[00:20.00]Bye\n[00:12.50]晚安";
        let l = parse_lrc(text);
        assert_eq!(l.lines.len(), 3);
        assert_eq!(l.lines[0].time_ms, Some(1000));
        assert_eq!(l.lines[1].time_ms, Some(12_500));
        assert_eq!(l.lines[2].time_ms, Some(20_000));
        assert_eq!(l.translations.len(), 2);
        assert_eq!(l.translations[0].text, "你好");
        assert_eq!(l.translations[1].text, "晚安");
        assert_eq!(l.raw_lines.as_ref().unwrap()[0].translation.as_deref(), Some("你好"));
    }

    #[test]
    fn gbk_shift_jis_utf16_bom_and_malformed_are_safe() {
        let gbk = encoding_rs::GBK.encode("[00:01.20]星尘漫游\r\n[00:05.50]你好，世界\r\n").0.into_owned();
        let l = parse_lrc_bytes(&gbk, true);
        assert_eq!(l.encoding.as_deref(), Some("gb18030"));
        assert_eq!(l.lines[0].text, "星尘漫游");
        assert_eq!(l.lines[1].text, "你好，世界");

        let sjis_text = "[00:00.50]星の航路\n[00:02.00]夜に歌う\n";
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode(sjis_text);
        let l = parse_lrc_bytes(&sjis, true);
        assert_eq!(l.encoding.as_deref(), Some("shift_jis"));
        assert_eq!(l.lines[0].text, "星の航路");
        assert_eq!(l.lines[1].text, "夜に歌う");

        let mut u16b = vec![0xFF, 0xFE];
        for c in "夜航".encode_utf16() { u16b.extend_from_slice(&c.to_le_bytes()); }
        let l = parse_lrc_bytes(&u16b, true);
        assert_eq!(l.encoding.as_deref(), Some("utf-16le"));
        assert_eq!(l.lines[0].text, "夜航");

        let bad = parse_lrc_bytes(&[0xFF, 0x00, 0x80, 0x81, 0x41], true);
        let _ = bad;
        let invalid_time = parse_lrc("[00:99.00]skip\n[bad]skip\n[00:01.00]keep\n");
        assert_eq!(invalid_time.lines.len(), 1);
    }
}
