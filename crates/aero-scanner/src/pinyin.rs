//! Pinyin / initials computation for CJK search fields.

use pinyin::ToPinyin;

/// Lower-case pinyin full form + first-letter initials for a display string.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PinyinFields {
    pub full: String,
    pub initials: String,
}

/// Compute the pinyin search fields for `s`.
///
/// * `full` — CJK characters become their lower-case pinyin syllable; ASCII
///   letters/digits are kept lower-case; every other character (spaces,
///   punctuation, CJK punctuation, emoji) is dropped.
/// * `initials` — first pinyin letter of each CJK character plus the
///   lower-cased ASCII alphanumerics.
pub fn pinyin_fields(s: &str) -> PinyinFields {
    let mut full = String::with_capacity(s.len());
    let mut initials = String::with_capacity(s.len());
    for (ch, py) in s.chars().zip(s.to_pinyin()) {
        match py {
            Some(p) => {
                full.push_str(p.plain());
                initials.push_str(p.first_letter());
            }
            None => {
                if ch.is_ascii_alphanumeric() {
                    let c = ch.to_ascii_lowercase();
                    full.push(c);
                    initials.push(c);
                }
            }
        }
    }
    PinyinFields { full, initials }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_full_and_initials() {
        let f = pinyin_fields("星尘漫游");
        assert!(f.full.contains("xingchen"));
        assert_eq!(f.initials, "xcmy");
    }

    #[test]
    fn ascii_kept_lowercase() {
        let f = pinyin_fields("AB12cd");
        assert_eq!(f.full, "ab12cd");
        assert_eq!(f.initials, "ab12cd");
    }

    #[test]
    fn separators_dropped() {
        let f = pinyin_fields("林深; 苏晚");
        assert_eq!(f.full, "linshensuwan");
        assert_eq!(f.initials, "lssw");
    }
}
