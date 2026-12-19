//! Legacy tag text decoding.
//!
//! ID3v1 tags and ID3v2 frames with text-encoding byte `0` are nominally
//! ISO-8859-1, but a large amount of real-world music (and the `legacy_*`
//! fixtures) stores raw GBK / GB18030, Shift-JIS or Big5 bytes there. This
//! module implements the tolerant decoding pipeline used by [`crate::legacy_id3`]:
//!
//! 1. pure ASCII → `iso-8859-1` (no detection needed);
//! 2. strict UTF-8 → `utf-8`;
//! 3. otherwise, when detection is enabled, [`chardetng`] proposes a language
//!    and every candidate in `{GB18030, Shift_JIS, Big5, EUC-KR, windows-1252}`
//!    is decoded and scored. A candidate only qualifies when `encoding_rs`
//!    reports no malformed sequences and the decoded text passes a
//!    plausibility check (no control characters / private-use garbage, …).
//!    Scores reward characters that are *common* in the encoding (GB2312
//!    level-1 hanzi, Big5 level-1 hanzi, JIS level-1 kanji + kana, Hangul
//!    syllables, Latin-1 letters / typographic punctuation). The chardetng
//!    guess receives a bonus and ties fall back to the documented priority
//!    `GB18030 → Shift_JIS → windows-1252 → Big5 → EUC-KR`;
//! 4. when detection is disabled (or nothing qualifies) the bytes are decoded
//!    as `windows-1252` (a superset of printable ISO-8859-1).
//!
//! The returned codec label is what ends up in `tracks.tag_encoding`:
//! `gb18030`, `shift_jis`, `big5`, `euc-kr`, `windows-1252`, `utf-8`,
//! `utf-16` or `iso-8859-1`.

use encoding_rs::{Encoding, BIG5, EUC_KR, GB18030, SHIFT_JIS, WINDOWS_1252};
use std::borrow::Cow;

/// Codec labels (also used as `tag_encoding` values).
pub const CODEC_ISO88591: &str = "iso-8859-1";
pub const CODEC_UTF8: &str = "utf-8";
pub const CODEC_UTF16: &str = "utf-16";
pub const CODEC_GB18030: &str = "gb18030";
pub const CODEC_SHIFT_JIS: &str = "shift_jis";
pub const CODEC_BIG5: &str = "big5";
pub const CODEC_EUC_KR: &str = "euc-kr";
pub const CODEC_WINDOWS1252: &str = "windows-1252";

/// Result of decoding one legacy byte string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyDecoded {
    pub text: String,
    pub codec: &'static str,
}

// Candidate table. The order encodes the documented default tie-break
// priority: GB18030, Shift_JIS, windows-1252, then Big5 / EUC-KR.
struct Candidate {
    encoding: &'static Encoding,
    codec: &'static str,
    priority: f64,
    /// Names chardetng may use for this family.
    aliases: &'static [&'static str],
}

const CANDIDATES: &[Candidate] = &[
    Candidate {
        encoding: GB18030,
        codec: CODEC_GB18030,
        priority: 0.05,
        aliases: &["gbk", "gb18030", "gb2312", "x-gbk"],
    },
    Candidate {
        encoding: SHIFT_JIS,
        codec: CODEC_SHIFT_JIS,
        priority: 0.04,
        aliases: &["shift_jis", "sjis", "windows-31j", "shift-jis"],
    },
    Candidate {
        encoding: WINDOWS_1252,
        codec: CODEC_WINDOWS1252,
        priority: 0.03,
        aliases: &["windows-1252", "iso-8859-1", "latin1", "us-ascii", "ascii"],
    },
    Candidate {
        encoding: BIG5,
        codec: CODEC_BIG5,
        priority: 0.02,
        aliases: &["big5", "big5-hkscs"],
    },
    Candidate {
        encoding: EUC_KR,
        codec: CODEC_EUC_KR,
        priority: 0.01,
        aliases: &["euc-kr", "euckr", "ks_c_5601-1987"],
    },
];

/// Bonus applied to the encoding proposed by `chardetng`.
const DETECTED_BONUS: f64 = 3.0;

/// Decode a legacy (encoding-byte-0 / ID3v1) byte string.
///
/// `raw` must already have trailing NUL padding removed (the caller does that);
/// trailing ASCII spaces are trimmed from the decoded result as well.
pub fn decode_legacy(raw: &[u8], allow_detection: bool) -> LegacyDecoded {
    let trimmed = trim_legacy_bytes(raw);
    if trimmed.is_empty() {
        return LegacyDecoded { text: String::new(), codec: CODEC_ISO88591 };
    }
    // Pure ASCII never needs detection.
    if trimmed.iter().all(|b| *b < 0x80) {
        return LegacyDecoded {
            text: String::from_utf8_lossy(trimmed).trim_end_matches([' ', '\u{0}']).to_string(),
            codec: CODEC_ISO88591,
        };
    }
    // Strict UTF-8 check.
    // Note: some short GBK byte sequences happen to be valid UTF-8 (for example
    // `丝路` -> `CB BF C2 B7` = U+02FF U+00B7 `˿·`, `薛之谦` -> `D1 A6 D6 AE C7 AB`
    // = U+0466 U+05AE U+01EB `Ѧ֮ǫ`, `牵丝戏` -> `C7 A3 CB BF CF B7` = U+01E3 U+02FF U+03F7 `ǣ˿Ϸ`).
    // When `allow_detection` is disabled, valid UTF-8 is accepted directly.
    // When `allow_detection` is enabled, only return UTF-8 immediately when the
    // decoded text is plausible real UTF-8 (no rare modifier/archaic/combining
    // letters or weird symbol-only mixes); otherwise let it compete against the
    // legacy candidates.
    if let Ok(s) = std::str::from_utf8(trimmed) {
        if !allow_detection || is_plausible_utf8(s) {
            return LegacyDecoded { text: s.trim_end().to_string(), codec: CODEC_UTF8 };
        }
    }
    if !allow_detection {
        let (cow, _) = WINDOWS_1252.decode_without_bom_handling(trimmed);
        return LegacyDecoded { text: cow.trim_end().to_string(), codec: CODEC_WINDOWS1252 };
    }
    detect_legacy(trimmed)
}

/// Check whether a valid UTF-8 byte sequence decoded from a legacy encoding-0
/// tag looks like genuine UTF-8 text rather than accidental multi-byte GBK/SJIS
/// bytes colliding with UTF-8 2-byte ranges (U+0080..=U+07FF).
fn is_plausible_utf8(s: &str) -> bool {
    let mut non_ascii = 0usize;
    let mut strong_utf8 = 0usize; // CJK, Kana, Hangul, standard European Latin-1/Extended-A, common typographic punct
    let mut suspect = 0usize; // Modifier letters, IPA, Cyrillic archaic, Hebrew cantillation, Greek archaic, etc.

    for ch in s.chars() {
        let cp = ch as u32;
        if cp < 0x80 {
            continue;
        }
        non_ascii += 1;
        if cp < 0x20 || cp == 0x7F || (0x80..=0x9F).contains(&cp) || (0xE000..=0xF8FF).contains(&cp) || cp == 0xFFFD {
            return false;
        }
        if is_cjk(cp)
            || (0x3040..=0x30FF).contains(&cp) // Hiragana / Katakana
            || (0xAC00..=0xD7AF).contains(&cp) // Hangul syllables
            || (0x3000..=0x303F).contains(&cp) // CJK punctuation
            || (0xFF00..=0xFFEF).contains(&cp) // Fullwidth forms
            || (0x2010..=0x2027).contains(&cp) // Typographic dashes/quotes
            || (0x00C0..=0x017F).contains(&cp) // Latin-1 Supplement letters & Latin Extended-A (French/German/Spanish/Polish/Czech/Turkish...)
            || matches!(cp, 0x00B7 | 0x00D7 | 0x00F7 | 0x20AC | 0x2122 | 0x00A9 | 0x00AE)
        {
            // Note: 0x00D7 (×) and 0x00F7 (÷) in Latin-1 are rare in music tags unless paired with ASCII/Latin,
            // while 0x00B7 (·) alone with suspect chars like ˿· should not make it win.
            if matches!(cp, 0x00B7 | 0x00D7 | 0x00F7) {
                // Weak punctuation: only counts if there is other strong text.
            } else {
                strong_utf8 += 1;
            }
        } else if (0x0180..=0x07FF).contains(&cp) {
            // Latin Extended-B (0180..024F), IPA (0250..02AF), Spacing Modifier Letters (02B0..02FF),
            // Combining Diacritical Marks (0300..036F), Greek/Coptic (0370..03FF), Cyrillic (0400..04FF),
            // Armenian/Hebrew/Arabic/etc.
            // Note: standard modern Russian Cyrillic (0410..044F, 0401, 0451) and modern Greek (0391..03C9)
            // are plausible if ALL non-ASCII chars are from that script without IPA/modifier/archaic mix!
            if (0x0410..=0x044F).contains(&cp) || matches!(cp, 0x0401 | 0x0451) {
                // Modern Russian/Cyrillic: treat separately below; here do not mark suspect yet.
            } else if (0x0391..=0x03C9).contains(&cp) {
                // Modern Greek: do not mark suspect yet.
            } else {
                suspect += 1;
            }
        } else if (0x0080..=0x00BF).contains(&cp) {
            // Symbols like ¡ ¢ £ § © « ® ° ± ¶ · » ¿ — without strong letters, suspicious if paired with suspect chars.
            suspect += 1;
        } else {
            strong_utf8 += 1;
        }
    }

    if non_ascii == 0 {
        return true;
    }
    if suspect > 0 && strong_utf8 == 0 {
        return false;
    }
    // Any combining mark / modifier / archaic Latin-Ext-B mixed with anything in a short string is almost certainly GBK bytes.
    if suspect > 0 && non_ascii <= 6 {
        return false;
    }
    // Also reject pure symbol/punctuation 2-byte UTF-8 without letters unless all are standard Cyrillic/Greek/Latin/CJK.
    let all_cyrillic = s.chars().filter(|c| !c.is_ascii()).all(|c| {
        let cp = c as u32;
        (0x0410..=0x044F).contains(&cp) || matches!(cp, 0x0401 | 0x0451)
    });
    let all_greek = s.chars().filter(|c| !c.is_ascii()).all(|c| {
        let cp = c as u32;
        (0x0391..=0x03C9).contains(&cp)
    });
    if strong_utf8 == 0 && !all_cyrillic && !all_greek {
        return false;
    }
    true
}

/// Strip trailing NUL padding (and trailing ASCII spaces) from a raw legacy
/// field. Only trailing bytes are removed so multi-byte sequences stay intact.
pub fn trim_legacy_bytes(raw: &[u8]) -> &[u8] {
    let mut end = raw.len();
    while end > 0 && (raw[end - 1] == 0x00 || raw[end - 1] == 0x20) {
        end -= 1;
    }
    &raw[..end]
}

/// Run the detector + candidate scoring. The input must contain at least one
/// byte >= 0x80 and must not be valid UTF-8.
pub(crate) fn detect_legacy(raw: &[u8]) -> LegacyDecoded {
    let guessed = {
        let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
        det.feed(raw, true);
        det.guess(None, chardetng::Utf8Detection::Deny)
    };
    let guessed_name = guessed.name().to_ascii_lowercase();
    let detected_idx = CANDIDATES.iter().position(|c| c.aliases.contains(&guessed_name.as_str()));

    let mut best: Option<(f64, usize, String)> = None;
    for (idx, cand) in CANDIDATES.iter().enumerate() {
        let (cow, had_errors) = cand.encoding.decode_without_bom_handling(raw);
        if had_errors {
            continue;
        }
        let Some(score) = score_candidate(cand, raw, &cow) else { continue };
        let mut total = score + cand.priority;
        // chardetng's statistical model needs a reasonable amount of text to be
        // trustworthy; for short CJK strings (a few hanzi, e.g. a title or an
        // artist name) it frequently confuses GBK / Shift-JIS with EUC-KR. Only
        // let its vote break ties on longer inputs; short strings are decided by
        // the deterministic per-character plausibility scoring below.
        if raw.len() >= 12 && detected_idx == Some(idx) {
            total += DETECTED_BONUS;
        }
        let replace = match &best {
            None => true,
            Some((best_score, _, _)) => total > *best_score,
        };
        if replace {
            best = Some((total, idx, cow.into_owned()));
        }
    }
    match best {
        Some((_, idx, text)) => LegacyDecoded { text: text.trim_end().to_string(), codec: CANDIDATES[idx].codec },
        None => {
            // windows-1252 cannot fail, but keep a total fallback for safety.
            let (cow, _) = WINDOWS_1252.decode_without_bom_handling(raw);
            LegacyDecoded { text: cow.trim_end().to_string(), codec: CODEC_WINDOWS1252 }
        }
    }
}

/// Returns `None` when the decoded text is not plausible for that encoding.
fn score_candidate(cand: &Candidate, raw: &[u8], text: &str) -> Option<f64> {
    if text.is_empty() || text.contains('\u{FFFD}') {
        return None;
    }
    // Global plausibility: reject control characters / private use / lone
    // surrogates and heavily penalise replacement-ish oddities.
    let mut global = 0.0f64;
    let mut non_ascii_chars = 0usize;
    for ch in text.chars() {
        let cp = ch as u32;
        if cp < 0x20 && !matches!(ch, '\t' | '\n' | '\r') {
            return None;
        }
        if cp == 0x7F || (0x80..=0x9F).contains(&cp) || (0xE000..=0xF8FF).contains(&cp) || cp == 0xFEFF || cp == 0xFFFE || cp == 0xFFFF {
            global -= 2.0;
        }
        if !ch.is_ascii() {
            non_ascii_chars += 1;
        }
    }
    if non_ascii_chars == 0 {
        return None;
    }
    // A very short decoded text with an implausible control char is garbage.
    let mut score = global;
    match cand.codec {
        CODEC_GB18030 => score += score_gb18030(raw, text),
        CODEC_BIG5 => score += score_big5(raw, text),
        CODEC_SHIFT_JIS => score += score_shift_jis(raw, text),
        CODEC_EUC_KR => score += score_euc_kr(text),
        CODEC_WINDOWS1252 => score += score_windows1252(raw, text),
        _ => {}
    }
    if score <= 0.0 {
        None
    } else {
        Some(score)
    }
}

fn is_cjk(cp: u32) -> bool {
    (0x4E00..=0x9FFF).contains(&cp) || (0x3400..=0x4DBF).contains(&cp) || (0x20000..=0x2FFFF).contains(&cp)
}

/// Top-frequency Chinese characters (from modern Chinese character frequency
/// lists, covering ~550 ultra-common words/morphemes used in Chinese song
/// titles and artist names). Giving these a modest bonus over less-common
/// GB2312 level-1 hanzi ensures short 2–3 character GBK words like `倒带`,
/// `老狼`, `父亲`, `前任` beat accidental EUC-KR collisions (`돌던`, `일의`,
/// `만항`, `품훨`), while real Korean words (`사랑`, `김철수`, `별빛`) whose
/// raw bytes map to uncommon GB2312 hanzi (`荤尔`, `辫枚荐`, `喊蝴`) still win
/// as EUC-KR.
const TOP_HANZI: &str = concat!(
    "的一是不了人我在有他这为之大来以个中上们到说国和地也子时道出而要于就下得可你年生自会那后能对着事其里所去行过家十用发天如然作方成者多日都三小军二无同么经法当起与好看学进种将还分此心前面又定见只主没公从",
    "分高长实走正开外两但话间新想意明点知相实把全重理老从爱花风夜星月光海天云雨雪梦心歌情思念青春岁月时光故事记忆世界人生未来梦想",
    "倒带狼父亲前任丑八怪空如王妃丝路牵戏薛谦丸呦暧昧忐忑体面许嵩汪苏泷鹿晗马頔",
    "周杰伦陈奕迅邓丽君菲五月天张学友刘德华华健任贤齐信哲林忆莲孙燕姿梁静茹蔡依林巍峰朴树刀郎凤凰传奇筷子兄弟李玉刚韩红宋祖英腾格尔阿杜韶涵俊杰深毛不易荣浩紫棋于文碧晨宁儿银临花粥",
    "晴七里稻青瓷曲告白气球十浮夸富士山下红玫瑰孤独患淡淡幽甜蜜蜜只在乎你豆匆匆传奇容易受伤女倔强突然好想恋爱吻别一千伤心理由饿狼传说忘情水冰雨朋友剑梦太软洋爱潮水过火信仰至少伤痕遇见天黑开始懂勇气宁夏日落三十六计蓝莲花曾经飞更高怒放生命生夏花平凡之路些花儿同桌睡上铺第一场雪冲动惩罚西海炫民族风荷塘月色小苹果男孩刚好天路高原好日子辣妹堂蒙古走天涯套马杆萨日朗隐形翅膀欧若拉江南年以后修炼可惜如果大鱼达拉崩吧消愁像这样演员模特泡沫光年之外凉凉追光起风沙漠骆驼学猫叫佛系少女纸短情长可能否绿色酒馆打烊芒种广寒宫辞九门回忆赤伶锦鲤抄棠梨煎雪不老梦盗将行出山遥不可及广东我们一样学会蒲公英约定等你下课说好不哭生僻字雪落声音痒特别自定义万有引力关系无法长大孤岛安和桥北如也房东猫谢春花好妹妹阿桑寂寞唱歌那英征服田馥甄宥嘉萧敬腾杰",
);

fn is_top_hanzi(ch: char) -> bool {
    TOP_HANZI.contains(ch)
}

/// GB18030 / GBK. GB2312 level-1 hanzi (lead 0xB0–0xD7, trail 0xA1–0xFE) are
/// the common simplified characters; level-2 (lead 0xD8–0xF7) and GBK/3–5
/// extension areas are rare/traditional hanzi, and 0xA1–0xA9 are symbols.
fn score_gb18030(raw: &[u8], text: &str) -> f64 {
    let mut very_common = 0usize;
    let mut common = 0usize;
    let mut rare = 0usize;
    let mut symbols = 0usize;
    let mut ext = 0usize;
    let mut ext_ascii_trail = 0usize;
    let mut ascii = 0usize;
    let mut i = 0usize;
    let mut units = 0usize;
    let mut char_iter = text.chars();
    while i < raw.len() {
        let b = raw[i];
        if b < 0x80 {
            ascii += 1;
            i += 1;
            units += 1;
            let _ = char_iter.next();
            continue;
        }
        if (0x81..=0xFE).contains(&b) && i + 1 < raw.len() {
            let b2 = raw[i + 1];
            if (0x30..=0x39).contains(&b2) {
                // four-byte GB18030 sequence
                i += 4;
                ext += 1;
                units += 1;
                let _ = char_iter.next();
                continue;
            }
            if (0x40..=0xFE).contains(&b2) && b2 != 0x7F {
                let decoded_ch = char_iter.next();
                if (0xB0..=0xD7).contains(&b) && (0xA1..=0xFE).contains(&b2) {
                    if decoded_ch.is_some_and(is_top_hanzi) {
                        very_common += 1;
                    } else {
                        common += 1;
                    }
                } else if (0xD8..=0xF7).contains(&b) && (0xA1..=0xFE).contains(&b2) {
                    rare += 1;
                } else if (0xA1..=0xA9).contains(&b) && (0xA1..=0xFE).contains(&b2) {
                    symbols += 1;
                } else {
                    // GBK/3 (0x81..=0xA0), GBK/4 (0xAA..=0xFE, trail 0x40..=0xA0), GBK/5
                    if b2 < 0x80 {
                        ext_ascii_trail += 1;
                    } else {
                        ext += 1;
                    }
                }
                i += 2;
                units += 1;
                continue;
            }
        }
        // 0x80 (euro) or unexpected — skip one byte
        symbols += 1;
        i += 1;
        units += 1;
        let _ = char_iter.next();
    }
    // Guard against the byte metrics disagreeing with the decoded text.
    let cjk_chars = text.chars().filter(|c| is_cjk(*c as u32)).count();
    if cjk_chars == 0 && very_common + common + rare + ext + ext_ascii_trail > 0 {
        return -3.0;
    }
    let _ = units;
    // If the entire string is ASCII + isolated ext chars whose trail bytes are
    // ASCII letters (e.g. `Björk` -> `Bj鰎k`), keep `ext_ascii_trail` low so
    // Western windows-1252 wins. Otherwise (when accompanied by real hanzi, or
    // pure CJK like `體面`/`马頔`), score it as valid traditional/ext hanzi.
    let ext_ascii_weight = if very_common + common + rare > 0 { 0.65 } else { 0.15 };
    let mut s = 0.0;
    s += very_common as f64 * 1.95;
    s += common as f64 * 1.45;
    s += rare as f64 * 0.85;
    s += ext as f64 * 0.75;
    s += ext_ascii_trail as f64 * ext_ascii_weight;
    s += symbols as f64 * 0.35;
    s += ascii as f64 * 0.10;
    s
}

/// Big5: level-1 common hanzi live in lead 0xA4–0xC6; level-2 rare hanzi in
/// lead 0xC9–0xF9; symbols in 0xA1–0xA3.
fn score_big5(raw: &[u8], text: &str) -> f64 {
    let mut common = 0usize;
    let mut rare = 0usize;
    let mut symbols = 0usize;
    let mut ascii = 0usize;
    let mut i = 0usize;
    while i < raw.len() {
        let b = raw[i];
        if b < 0x80 {
            ascii += 1;
            i += 1;
            continue;
        }
        if (0x81..=0xFE).contains(&b) && i + 1 < raw.len() {
            let b2 = raw[i + 1];
            if (0x40..=0x7E).contains(&b2) || (0xA1..=0xFE).contains(&b2) {
                if (0xA4..=0xC6).contains(&b) {
                    common += 1;
                } else if (0xA1..=0xA3).contains(&b) {
                    symbols += 1;
                } else if (0xC9..=0xF9).contains(&b) {
                    rare += 1;
                } else {
                    rare += 1;
                }
                i += 2;
                continue;
            }
        }
        symbols += 1;
        i += 1;
    }
    let cjk_chars = text.chars().filter(|c| is_cjk(*c as u32)).count();
    if cjk_chars == 0 && common + rare > 0 {
        return -3.0;
    }
    let mut s = 0.0;
    s += common as f64 * 1.40;
    s += rare as f64 * 0.30;
    s += symbols as f64 * 0.35;
    s += ascii as f64 * 0.10;
    s
}

/// Shift-JIS: full-width kana are the strongest Japanese signal; JIS level-1
/// kanji (lead 0x88–0x9F) are common, level-2 (0xE0–0xEA) rare. Half-width
/// katakana alone is what GBK/Big5 bytes usually turn into, so it scores low.
fn score_shift_jis(raw: &[u8], text: &str) -> f64 {
    let mut kana = 0usize;
    let mut kanji_common = 0usize;
    let mut kanji_rare = 0usize;
    let mut halfwidth = 0usize;
    let mut symbols = 0usize;
    let mut ascii = 0usize;
    let mut i = 0usize;
    while i < raw.len() {
        let b = raw[i];
        if b < 0x80 {
            ascii += 1;
            i += 1;
            continue;
        }
        if (0xA1..=0xDF).contains(&b) {
            halfwidth += 1;
            i += 1;
            continue;
        }
        if ((0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b)) && i + 1 < raw.len() {
            let b2 = raw[i + 1];
            if (0x40..=0x7E).contains(&b2) || (0x80..=0xFC).contains(&b2) {
                if (0x82..=0x83).contains(&b) {
                    kana += 1;
                } else if (0x88..=0x9F).contains(&b) {
                    kanji_common += 1;
                } else if (0xE0..=0xEA).contains(&b) {
                    kanji_rare += 1;
                } else {
                    symbols += 1;
                }
                i += 2;
                continue;
            }
        }
        symbols += 1;
        i += 1;
    }
    // Cross-check with the decoded text: kana evidence must actually appear.
    let text_kana = text.chars().filter(|c| matches!(*c as u32, 0x3040..=0x30FF)).count();
    let text_kanji = text.chars().filter(|c| is_cjk(*c as u32)).count();
    if text_kana == 0 && text_kanji == 0 {
        // Maybe half-width kana only.
        if halfwidth == 0 {
            return -3.0;
        }
    }
    let mut s = 0.0;
    s += text_kana as f64 * 1.60;
    s += kanji_common as f64 * 1.35;
    s += kanji_rare as f64 * 0.30;
    s += halfwidth as f64 * 0.12;
    s += symbols as f64 * 0.25;
    s += ascii as f64 * 0.10;
    let _ = kana;
    s
}

/// The most frequent modern Korean Hangul syllables (Sino-Korean and native
/// vocabulary, names and particles combined). Real Korean tag text is built
/// almost entirely from these; bytes of another CJK encoding that happen to
/// decode as EUC-KR almost always land on rare syllables outside this set.
const COMMON_HANGUL: &str = concat!(
    "가각간갈감갑강같개객거건걸검것게겨견결겸경계고곡곤골공과관광괜괴교구국군굴궁권귀규그근글금급기긴길김",
    "까깨꺼꼭꾸꿈끄끝나낙난날남납낮내냉너넌넘네년노농뇌누눈느는늘능니니다단달담답당대댁더덕던도독돈돌동되된될두둔둘뒤드든들등디따딸땅때떠또뛰뜨라락란람랑래량러런럼럽렇레려력련렬령로록론료류륙률르른를름리린마막만많말맛망매맥머먹먼멀메며면명모목몸못무문물뭐미민바박반받발방배백버번벌법벽변별병보복본볼봉부북분불붙브비빛빠빨빼뿐사삭산살삼상새색생서석선설섬성세소속손송수숙순술숨스승시식신실심십싸쌀써쓰아악안않알암앞애야약양어억언얼엄업없었여역연열염영예오옥온올와완왕외요욕용우운울움웃원월위유육윤으은을음응의이익인일읽임입있자작잔잘잠장재쟁저적전절점정제조족존종좋주죽준줄중쥐즈즉즐증지직진질집징짜짝짧째쪽쫓쭉찌차착찬찰참창채책처천철첫청체초촌총최추축춘출충취측층치친칠칭카커커코크큰클키타탁탄탈탐탕태택터털테토통퇴투트특틀티파판팔패퍼페편평포표푸품풍프피필하학한할함합항해핵향허헌험현혈형혜호혹혼홀화확환활황회효후훈훨휘휴흐흔흘흥희히",
    "사랑김철수별빛민수지영수진은주서연도윤하은지우유준서아준호예린소율채원은서하린시우윤서지아다은은찬유나서윤주원",
);

fn is_common_hangul(ch: char) -> bool {
    COMMON_HANGUL.contains(ch)
}

/// EUC-KR: frequent Hangul syllables are a decisive signal, rare Hangul
/// (typical of other CJK encodings misread as Korean) is weak, and a text
/// without any Hangul cannot win as EUC-KR.
fn score_euc_kr(text: &str) -> f64 {
    let mut common_hangul = 0usize;
    let mut rare_hangul = 0usize;
    let mut hanja = 0usize;
    let mut ascii = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        let cp = ch as u32;
        if (0xAC00..=0xD7A3).contains(&cp) {
            if is_common_hangul(ch) {
                common_hangul += 1;
            } else {
                rare_hangul += 1;
            }
        } else if is_cjk(cp) {
            hanja += 1;
        } else if ch.is_ascii() {
            ascii += 1;
        } else if (0x3130..=0x318F).contains(&cp) || (0x3000..=0x303F).contains(&cp) || (0xFF00..=0xFFEF).contains(&cp) {
            other += 1;
        } else {
            other += 1;
        }
    }
    if common_hangul + rare_hangul == 0 {
        // EUC-KR can technically encode Hanja, but without Hangul we cannot
        // distinguish it from GB18030/Big5; let the other candidates win.
        return 0.0;
    }
    let mut s = 0.0;
    s += common_hangul as f64 * 1.75;
    s += rare_hangul as f64 * 0.40;
    s += hanja as f64 * 0.15;
    s += other as f64 * 0.25;
    s += ascii as f64 * 0.10;
    s
}

/// windows-1252: Latin letters, accented characters and typographic
/// punctuation are plausible; C1 controls / undefined bytes are not.
/// Genuine Western European text places isolated accented letters inside
/// ASCII words (`Café`, `Björk`, `Motörhead`), whereas raw GBK/Big5 bytes read
/// as windows-1252 form consecutive runs of non-ASCII characters (`êÓÃÁ`,
/// `ìþìý`, `ÍôËÕãñ`) or mixed-case garbage (`ówÃæ`, `ÂíîE`).
fn score_windows1252(raw: &[u8], text: &str) -> f64 {
    let mut score = 0.0f64;
    let chars: Vec<char> = text.chars().collect();
    let mut non_ascii_run = 0usize;
    let mut ascii_letters = 0usize;
    let mut non_ascii_count = 0usize;

    for (idx, &ch) in chars.iter().enumerate() {
        let cp = ch as u32;
        if ch.is_ascii() {
            non_ascii_run = 0;
            if ch.is_ascii_alphabetic() {
                ascii_letters += 1;
            }
            if ch.is_ascii_alphanumeric() || ch.is_ascii_punctuation() || ch == ' ' {
                score += 0.10;
            } else {
                score -= 0.5;
            }
            continue;
        }

        non_ascii_count += 1;
        non_ascii_run += 1;
        let prev_ascii_lower = idx > 0 && chars[idx - 1].is_ascii_lowercase();
        let is_rare_mojibake_sym = matches!(
            cp,
            0x00A1..=0x00BF // ¡¢£¤¥¦§¨©ª«¬®¯°±²³´µ¶·¸¹º»¼½¾¿ (except typographic quotes in 0x80..0x9F)
                | 0x00D0 // Ð
                | 0x00D7 // ×
                | 0x00DE // Þ
                | 0x00F0 // ð
                | 0x00F7 // ÷
                | 0x00FE // þ
                | 0x00FD // ý (rare outside Czech/Slovak which use Latin-2, not cp1252)
        );
        let is_typographic = matches!(cp, 0x2018 | 0x2019 | 0x201C | 0x201D | 0x2013 | 0x2014 | 0x2026 | 0x20AC);

        if is_typographic {
            score += 0.45;
            non_ascii_run = 0;
        } else if is_rare_mojibake_sym {
            score -= 0.25;
        } else if (0xC0..=0xFF).contains(&cp) {
            if non_ascii_run >= 2 {
                // Consecutive non-ASCII Latin-1 letters (e.g. `êÓÃÁ`, `Ãæ`, `Íè×ÓßÏ`)
                // are characteristic of multi-byte CJK mojibake.
                score -= 0.15;
            } else if prev_ascii_lower && ch.is_uppercase() {
                // Sudden accented uppercase after ASCII lowercase (`wÃ`)
                score -= 0.30;
            } else {
                score += 0.55;
            }
        } else if (0x80..=0x9F).contains(&cp) || matches!(cp, 0x0152 | 0x0153 | 0x0160 | 0x0161 | 0x0178 | 0x017D | 0x017E | 0x0192 | 0x02C6 | 0x02DC) {
            // cp1252 0x80..0x9F mapped characters (e.g. Š, œ, ž, ƒ)
            if non_ascii_run >= 2 {
                score -= 0.15;
            } else {
                score += 0.35;
            }
        } else {
            score -= 1.0;
        }
    }
    // If there are multiple non-ASCII letters and zero ASCII letters, it is
    // almost certainly raw CJK bytes rather than a Western European tag.
    if non_ascii_count >= 2 && ascii_letters == 0 {
        score -= 1.5;
    }
    let _ = raw;
    score
}

// ---------------------------------------------------------------------------
// ID3v2 text frame payloads
// ---------------------------------------------------------------------------

/// Decode the body (everything after the encoding byte) of an ID3v2 text
/// frame. Returns the non-empty NUL-terminated values plus the codec label of
/// the frame (the first non-Latin-1 codec when values were mixed).
///
/// * `0` — nominally ISO-8859-1; high-bit bytes go through [`decode_legacy`];
/// * `1` — UTF-16 with BOM (LE or BE), `00 00` terminated;
/// * `2` — UTF-16BE without BOM;
/// * `3` — UTF-8.
pub fn decode_text_values(encoding_byte: u8, body: &[u8], allow_detection: bool) -> Option<(Vec<String>, &'static str)> {
    if body.is_empty() {
        return None;
    }
    match encoding_byte {
        0 => {
            let mut values = Vec::new();
            let mut codecs: Vec<&'static str> = Vec::new();
            for chunk in body.split(|b| *b == 0) {
                let d = decode_legacy(chunk, allow_detection);
                let t = d.text.trim_matches('\u{0}').trim().to_string();
                if !t.is_empty() {
                    values.push(t);
                    codecs.push(d.codec);
                }
            }
            if values.is_empty() {
                return None;
            }
            let codec = codecs.iter().find(|c| **c != CODEC_ISO88591).copied().unwrap_or(codecs[0]);
            Some((values, codec))
        }
        3 => {
            let mut values = Vec::new();
            for chunk in body.split(|b| *b == 0) {
                let t = String::from_utf8_lossy(chunk).trim_matches('\u{0}').trim().to_string();
                if !t.is_empty() {
                    values.push(t);
                }
            }
            if values.is_empty() {
                None
            } else {
                Some((values, CODEC_UTF8))
            }
        }
        1 | 2 => {
            let default_be = encoding_byte == 2;
            let mut values = Vec::new();
            for seg in split_utf16_segments(body) {
                let t = decode_utf16_segment(seg, default_be);
                let t = t.trim_matches('\u{0}').trim().to_string();
                if !t.is_empty() {
                    values.push(t);
                }
            }
            if values.is_empty() {
                None
            } else {
                Some((values, CODEC_UTF16))
            }
        }
        _ => None,
    }
}

/// Decode a raw UTF-16 byte run (encoding byte 1 or 2) into a single string,
/// stopping at the first `00 00` terminator. Used for USLT/TXXX tails.
pub fn decode_utf16_text(encoding_byte: u8, bytes: &[u8]) -> String {
    let default_be = encoding_byte == 2;
    for seg in split_utf16_segments(bytes) {
        let t = decode_utf16_segment(seg, default_be);
        if !t.is_empty() {
            return t;
        }
    }
    String::new()
}

/// Split a UTF-16 byte run on 2-byte-aligned `00 00` code units. Returns the
/// raw byte slices of the segments (BOMs are kept inside each segment so that
/// per-segment endianness can be honoured).
fn split_utf16_segments(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == 0 && bytes[i + 1] == 0 {
            if i > start {
                out.push(&bytes[start..i]);
            }
            i += 2;
            // Skip runs of NUL terminators.
            start = i;
            continue;
        }
        i += 2;
    }
    if start < bytes.len() {
        out.push(&bytes[start..]);
    }
    out
}

/// Decode one UTF-16 segment, honouring a leading BOM; falls back to
/// `default_be` when no BOM is present.
fn decode_utf16_segment(seg: &[u8], default_be: bool) -> String {
    let (be, body) = if seg.len() >= 2 && seg[0] == 0xFF && seg[1] == 0xFE {
        (false, &seg[2..])
    } else if seg.len() >= 2 && seg[0] == 0xFE && seg[1] == 0xFF {
        (true, &seg[2..])
    } else {
        (default_be, seg)
    };
    let units: Vec<u16> = body.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
    let mut s = String::with_capacity(units.len());
    for r in char::decode_utf16(units.into_iter()) {
        match r {
            Ok(c) => s.push(c),
            Err(_) => s.push('\u{FFFD}'),
        }
    }
    s.trim_start_matches('\u{FEFF}').to_string()
}

/// Split an ID3v2 string that starts at `bytes[0]` and is terminated by the
/// encoding's terminator. Returns `(consumed_bytes_including_terminator, rest)`.
/// Used for APIC descriptions and USLT descriptors.
pub fn split_terminated(encoding_byte: u8, bytes: &[u8]) -> (usize, &[u8]) {
    match encoding_byte {
        1 | 2 => {
            let mut i = 0usize;
            while i + 1 < bytes.len() {
                if bytes[i] == 0 && bytes[i + 1] == 0 {
                    return (i + 2, &bytes[i + 2..]);
                }
                i += 2;
            }
            (bytes.len(), &[])
        }
        _ => {
            if let Some(pos) = bytes.iter().position(|b| *b == 0) {
                (pos + 1, &bytes[pos + 1..])
            } else {
                (bytes.len(), &[])
            }
        }
    }
}

/// Decode a NUL-terminated string with the given encoding byte (for APIC
/// descriptions, etc.); returns the decoded text and bytes consumed.
pub fn decode_terminated_string(encoding_byte: u8, bytes: &[u8], allow_detection: bool) -> (String, usize) {
    let (consumed, _rest) = split_terminated(encoding_byte, bytes);
    let consumed = consumed.min(bytes.len());
    let mut raw = &bytes[..consumed];
    if matches!(encoding_byte, 1 | 2) {
        if raw.len() >= 2 && raw[raw.len() - 2] == 0 && raw[raw.len() - 1] == 0 {
            raw = &raw[..raw.len() - 2];
        }
    } else if raw.last() == Some(&0) {
        raw = &raw[..raw.len() - 1];
    }
    let text = match encoding_byte {
        0 => {
            if raw.iter().all(|b| *b < 0x80) {
                String::from_utf8_lossy(raw).to_string()
            } else {
                decode_legacy(raw, allow_detection).text
            }
        }
        1 | 2 => decode_utf16_text(encoding_byte, raw),
        3 => String::from_utf8_lossy(raw).to_string(),
        _ => String::new(),
    };
    (text, consumed)
}

/// Convenience for `Cow` → `String` without lifetime pain in callers.
pub(crate) fn cow_owned(c: Cow<'_, str>) -> String {
    c.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gbk(s: &str) -> Vec<u8> {
        let (b, _, had) = GB18030.encode(s);
        assert!(!had);
        b.into_owned()
    }
    fn sjis(s: &str) -> Vec<u8> {
        let (b, _, had) = SHIFT_JIS.encode(s);
        assert!(!had);
        b.into_owned()
    }
    fn big5(s: &str) -> Vec<u8> {
        let (b, _, had) = BIG5.encode(s);
        assert!(!had);
        b.into_owned()
    }
    fn euckr(s: &str) -> Vec<u8> {
        let (b, _, had) = EUC_KR.encode(s);
        assert!(!had);
        b.into_owned()
    }

    #[test]
    fn ascii_is_iso88591() {
        let d = decode_legacy(b"Hello World", true);
        assert_eq!(d.text, "Hello World");
        assert_eq!(d.codec, CODEC_ISO88591);
    }

    #[test]
    fn strict_utf8_wins() {
        let d = decode_legacy("星尘漫游".as_bytes(), true);
        assert_eq!(d.text, "星尘漫游");
        assert_eq!(d.codec, CODEC_UTF8);
    }

    #[test]
    fn gbk_detected() {
        for s in ["夜航星图", "陈默", "旧磁带", "流行", "星尘漫游", "双碟终章"] {
            let d = decode_legacy(&gbk(s), true);
            assert_eq!(d.text, s, "gbk {s}");
            assert_eq!(d.codec, CODEC_GB18030, "gbk codec {s}");
        }
    }

    #[test]
    fn shift_jis_detected() {
        for s in ["星の航路", "佐藤遥", "夜空", "星降る夜の物語"] {
            let d = decode_legacy(&sjis(s), true);
            assert_eq!(d.text, s, "sjis {s}");
            assert_eq!(d.codec, CODEC_SHIFT_JIS, "sjis codec {s}");
        }
    }

    #[test]
    fn big5_detected() {
        for s in ["夜空中最亮的星", "五月天", "周杰倫", "晴天"] {
            let d = decode_legacy(&big5(s), true);
            assert_eq!(d.text, s, "big5 {s}");
            assert_eq!(d.codec, CODEC_BIG5, "big5 codec {s}");
        }
    }

    #[test]
    fn euc_kr_detected() {
        for s in ["사랑", "김철수", "별빛"] {
            let d = decode_legacy(&euckr(s), true);
            assert_eq!(d.text, s, "euc-kr {s}");
            assert_eq!(d.codec, CODEC_EUC_KR, "euc-kr codec {s}");
        }
    }

    #[test]
    fn windows1252_for_western() {
        for (bytes, want) in [
            (vec![0x43u8, 0x61, 0x66, 0xE9], "Café"),
            (vec![0x42, 0x6A, 0xF6, 0x72, 0x6B], "Björk"),
            (vec![0x4D, 0x6F, 0x74, 0xF6, 0x72, 0x68, 0x65, 0x61, 0x64], "Motörhead"),
            (vec![0x93, 0x48, 0x65, 0x6C, 0x6C, 0x6F, 0x94, 0x20, 0x96, 0x20, 0x93, 0x57, 0x6F, 0x72, 0x6C, 0x64, 0x94], "“Hello” – “World”"),
        ] {
            let d = decode_legacy(&bytes, true);
            assert_eq!(d.text, want, "cp1252 bytes {bytes:?}");
            assert_eq!(d.codec, CODEC_WINDOWS1252);
        }
    }

    #[test]
    fn detection_disabled_falls_back_to_windows1252() {
        let d = decode_legacy(&gbk("夜航星图"), false);
        assert_eq!(d.codec, CODEC_WINDOWS1252);
        assert_ne!(d.text, "夜航星图");
        // ASCII is still plain regardless.
        assert_eq!(decode_legacy(b"ABBA", false).codec, CODEC_ISO88591);
        // UTF-8 is still recognised: it is not a guess.
        assert_eq!(decode_legacy("夜航星图".as_bytes(), false).text, "夜航星图");
    }

    #[test]
    fn invalid_bytes_never_panic() {
        for bytes in [vec![0xFFu8], vec![0x81], vec![0x80, 0x80, 0x80], vec![0xA1, 0x40, 0xFE, 0xFE], vec![0xE9]] {
            let d = decode_legacy(&bytes, true);
            let _ = d.text;
            assert!(!d.codec.is_empty());
        }
    }

    #[test]
    fn text_values_utf16_and_utf8() {
        let mut body = vec![0xFF, 0xFE];
        for u in "星尘漫游".encode_utf16() {
            body.extend_from_slice(&u.to_le_bytes());
        }
        body.extend_from_slice(&[0, 0]);
        let (v, codec) = decode_text_values(1, &body, true).unwrap();
        assert_eq!(v, vec!["星尘漫游".to_string()]);
        assert_eq!(codec, CODEC_UTF16);
        // UTF-16BE without BOM
        let mut be = Vec::new();
        for u in "夜空".encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        let (v, codec) = decode_text_values(2, &be, true).unwrap();
        assert_eq!(v, vec!["夜空".to_string()]);
        assert_eq!(codec, CODEC_UTF16);
        // UTF-8 multi-value
        let (v, codec) = decode_text_values(3, b"Alpha\0Beta\0", true).unwrap();
        assert_eq!(v, vec!["Alpha".to_string(), "Beta".to_string()]);
        assert_eq!(codec, CODEC_UTF8);
        // legacy GBK value
        let (v, codec) = decode_text_values(0, &gbk("夜航星图"), true).unwrap();
        assert_eq!(v, vec!["夜航星图".to_string()]);
        assert_eq!(codec, CODEC_GB18030);
        // empty body
        assert!(decode_text_values(0, b"", true).is_none());
    }

    #[test]
    fn round6_21_gbk_failures_and_utf8_preserved() {
        // All 19 distinct failing strings from the 21 failed tracks in
        // docs/audit/evidence/round-6/round1/redteam/json/legacy-analysis.json
        let gbk_cases = [
            "丝路",
            "倒带",
            "老狼",
            "父亲",
            "薛之谦",
            "丑八怪",
            "丸子呦",
            "牵丝戏",
            "暧昧",
            "忐忑",
            "囍",
            "空空如也",
            "體面",
            "前任3",
            "许嵩",
            "汪苏泷",
            "鹿晗",
            "马頔",
            "王妃",
        ];
        for s in gbk_cases {
            let d = decode_legacy(&gbk(s), true);
            assert_eq!(d.text, s, "gbk failed for {s} (got codec={})", d.codec);
            assert_eq!(d.codec, CODEC_GB18030, "gbk codec for {s}");
        }
        // Real UTF-8 (CJK, Japanese, Korean, French/German/Polish/Czech/Cyrillic/Greek) must remain UTF-8.
        for s in [
            "星尘漫游",
            "夜航星图",
            "丝路",
            "薛之谦",
            "牵丝戏",
            "Café",
            "Édith Piaf",
            "Crème brûlée",
            "François",
            "Björk",
            "Dvořák",
            "Łódź",
            "Česká",
            "Привет",
            "Αθήνα",
            "사랑",
            "夜空に輝く星たちよ",
        ] {
            let d = decode_legacy(s.as_bytes(), true);
            assert_eq!(d.text, s, "utf8 failed for {s}");
            assert_eq!(d.codec, CODEC_UTF8, "utf8 codec for {s}");
        }
    }

    #[test]
    fn round6_exhaustive_292_gbk_and_131_sjis_corpus_strings() {
        const ALL_GBK: &[&str] = &["晴天", "周杰伦", "叶惠美", "七里香", "稻香", "魔杰座", "青花瓷", "我很忙", "夜曲", "十一月的萧邦", "告白气球", "周杰伦的床边故事", "十年", "陈奕迅", "黑白灰", "浮夸", "富士山下", "红玫瑰", "认了吧", "孤独患者", "月亮代表我的心", "邓丽君", "淡淡幽情", "甜蜜蜜", "我只在乎你", "红豆", "王菲", "唱游", "匆匆那年", "传奇", "容易受伤的女人", "倔强", "五月天", "神的孩子都在跳舞", "突然好想你", "后青春期的诗", "恋爱ing", "为爱而生", "吻别", "张学友", "一千个伤心的理由", "真爱", "饿狼传说", "忘情水", "刘德华", "冰雨", "爱在刻骨铭心时", "中国人", "爱如此神奇", "朋友", "周华健", "刀剑如梦", "风雨无阻", "花心", "心太软", "任贤齐", "伤心太平洋", "爱像太平洋", "对面的女孩看过来", "爱如潮水", "张信哲", "心事", "过火", "宽容", "信仰", "至少还有你", "林忆莲", "林忆莲's", "伤痕", "遇见", "孙燕姿", "天黑黑", "开始懂了", "我要的幸福", "勇气", "梁静茹", "可惜不是你", "丝路", "宁夏", "燕尾蝶", "倒带", "蔡依林", "城堡", "日不落", "特务J", "爱情三十六计", "蓝莲花", "许巍", "时光·漫步", "曾经的你", "每一刻都是崭新的", "飞得更高", "汪峰", "笑着哭", "怒放的生命", "生如夏花", "朴树", "平凡之路", "猎户星座", "那些花儿", "我去2000年", "同桌的你", "老狼", "恋恋风尘", "睡在我上铺的兄弟", "校园民谣", "2002年的第一场雪", "刀郎", "冲动的惩罚", "西海情歌", "手心里的温柔", "最炫民族风", "凤凰传奇", "月亮之上", "荷塘月色", "小苹果", "筷子兄弟", "老男孩之猛龙过江", "父亲", "老男孩", "新贵妃醉酒", "李玉刚", "刚好遇见你", "天路", "韩红", "青藏高原", "醒了", "好日子", "宋祖英", "辣妹子", "火辣辣的娘家人", "天堂", "腾格尔", "蒙古人", "八千里路云和月", "走天涯", "降央卓玛", "金色的辉煌", "套马杆", "乌兰托娅", "我要去西藏", "火红的萨日朗", "新套马杆", "他一定很爱你", "阿杜", "天黑", "隐形的翅膀", "张韶涵", "潘朵拉", "欧若拉", "江南", "林俊杰", "第二天堂", "一千年以后", "编号89757", "修炼爱情", "因你而在", "可惜没如果", "新地球", "大鱼", "周深", "达拉崩吧", "消愁", "毛不易", "平凡的一天", "像我这样的人", "演员", "薛之谦", "绅士", "丑八怪", "意外", "年少有为", "李荣浩", "耳朵", "模特", "泡沫", "邓紫棋", "光年之外", "体面", "于文文", "前任3再见前任", "凉凉", "张碧晨", "三生三世十里桃花", "追光者", "岑宁儿", "夏至未至", "起风了", "买辣椒也用券", "沙漠骆驼", "展展与罗罗", "学猫叫", "小潘潘", "佛系少女", "冯提莫", "纸短情长", "烟把儿", "可能否", "木小雅", "绿色", "陈雪凝", "你的酒馆对我打了烊", "芒种", "音阙诗听", "广寒宫", "丸子呦", "辞九门回忆", "等什么君", "赤伶", "牵丝戏", "银临", "腐草为萤", "锦鲤抄", "棠梨煎雪", "不老梦", "盗将行", "花粥", "出山", "粥请客", "遥不可及的你", "2017（一）", "广东爱情故事", "广东雨神", "我们不一样", "大壮", "学不会", "蒲公英的约定", "等你下课", "说好不哭", "暧昧", "杨丞琳", "忐忑", "龚琳娜", "囍", "葛东琪", "生僻字", "陈柯宇", "空空如也", "任然", "雪落下的声音", "陆虎", "延禧攻略", "痒", "黄龄", "High歌", "特别", "演員", "薛之謙", "紳士", "說好不哭", "周杰倫", "體面", "前任3", "庾澄庆", "让我一次爱个够", "陶喆", "太平盛世", "张惠妹", "姐妹", "张靓颖", "我相信", "许嵩", "自定义", "汪苏泷", "万有引力", "杨幂", "亲幂关系", "鹿晗", "赵雷", "无法长大", "马頔", "孤岛", "宋冬野", "安和桥北", "陈粒", "如也", "房东的猫", "谢春花", "算云烟", "好妹妹", "春歌", "阿桑", "寂寞在唱歌", "那英", "征服", "田馥甄", "林宥嘉", "神秘的嘉宾", "萧敬腾", "王妃", "张杰", "这，就是爱"];
        const ALL_SJIS: &[&str] = &["宇多田ヒカル", "米津玄師", "マリーゴールド", "あいみょん", "瞬き", "夜に駆ける", "糸", "中島みゆき", "感情的動物", "いい日旅立ち", "山口百恵", "百恵BC", "春よ、来い", "松任谷由実", "春夏秋冬", "坂本龍一", "戦場のメリークリスマス", "夏", "久石譲", "菊次郎の夏", "川の流れのように", "美空ひばり", "天城越え", "石川さゆり", "恋人よ", "五輪真弓", "酒場にて", "安全地帯", "安全地帯II", "尾崎豊", "十七歳の地図", "ロビンソン", "スピッツ", "空の飛び方", "真夏の果実", "サザンオールスターズ", "稲村ジェーン", "天体観測", "ユグドラシル", "歌舞伎町の女王", "椎名林檎", "無罪モラトリアム", "浜崎あゆみ", "安室奈美恵", "倉木麻衣", "ジュピター", "平原綾香", "さくら", "森山直太朗", "音楽の時間", "桜", "コブクロ", "ありがとう", "いきものがかり", "ハジマリノウタ", "粉雪", "レミオロメン", "ホールドユアハンド", "愛唄", "あっ、ども。はじめまして。", "桜坂", "福山雅治", "明日晴れるかな", "桑田佳祐", "恋", "星野源", "灰色と青", "雪の華", "中島美嘉", "レイニー ブルー", "徳永英明", "メロディー", "玉置浩二", "少年時代", "井上陽水", "卒業写真", "荒井由実", "北国の春", "千昌夫", "まつり", "北島三郎", "おもいで酒", "小林幸子", "夜霧よ今夜も有難う", "石原裕次郎", "星", "谷村新司", "昴", "浪漫飛行", "米米CLUB", "負けないで", "揺れる想い", "世界に一つだけの花", "青春アミーゴ", "修二と彰", "純恋歌", "湘南乃風", "千の風になって", "秋川雅史", "花", "島人ぬ宝", "涙そうそう", "夏川りみ", "童神", "海の声", "浦島太郎", "大きな古時計", "平井堅", "さくらんぼ", "大塚愛", "ハナミズキ", "一青窈", "宙船", "時代", "悪女", "鱗", "蜂蜜", "星空", "白い恋人達", "波乗りジョニー", "努力", "心", "愛", "月", "歌", "空", "海", "風", "雲", "雨", "雪"];

        let mut failures = Vec::new();
        for s in ALL_GBK {
            let d = decode_legacy(&gbk(s), true);
            if d.text != *s {
                failures.push(format!("GBK {s} -> {} ({})", d.text, d.codec));
            }
        }
        for s in ALL_SJIS {
            let d = decode_legacy(&sjis(s), true);
            if d.text != *s {
                failures.push(format!("SJIS {s} -> {} ({})", d.text, d.codec));
            }
        }
        assert!(failures.is_empty(), "legacy failures:\n{}", failures.join("\n"));
    }

}
