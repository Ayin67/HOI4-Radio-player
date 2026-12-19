//! Artist / genre multi-value splitting.

/// Split an artist field.
///
/// Separators (always): NUL, `;`, `；`, `、`, `" / "`, `" feat. "`, `" ft. "`,
/// `" & "`. When `allow_slash` is set (ID3v2.3 `TPE1`), a bare `/` is also a
/// separator. Every part is trimmed and empty parts are dropped.
pub fn split_artists(input: &str, allow_slash: bool) -> Vec<String> {
    let mut s = input
        .replace(" feat. ", ";")
        .replace(" ft. ", ";")
        .replace(" & ", ";")
        .replace(" / ", ";")
        .replace('；', ";")
        .replace('、', ";")
        .replace('\u{0}', ";");
    if allow_slash {
        s = s.replace('/', ";");
    }
    split_clean(&s)
}

/// Split a genre field on NUL, `;`, `/`, `、` (and the CJK comma variant `；`).
pub fn split_genres(input: &str) -> Vec<String> {
    let s = input
        .replace('；', ";")
        .replace('、', ";")
        .replace('/', ";")
        .replace('\u{0}', ";");
    split_clean(&s)
}

fn split_clean(s: &str) -> Vec<String> {
    s.split(';').map(str::trim).filter(|p| !p.is_empty()).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artists_split_on_all_separators() {
        assert_eq!(split_artists("林深; 苏晚", true), vec!["林深", "苏晚"]);
        assert_eq!(split_artists("Alpha / Beta", true), vec!["Alpha", "Beta"]);
        assert_eq!(split_artists("A/B", true), vec!["A", "B"]);
        assert_eq!(split_artists("A/B", false), vec!["A/B"]);
        assert_eq!(split_artists("A feat. B", false), vec!["A", "B"]);
        assert_eq!(split_artists("A ft. B", false), vec!["A", "B"]);
        assert_eq!(split_artists("A & B", false), vec!["A", "B"]);
        assert_eq!(split_artists("A、B、C", false), vec!["A", "B", "C"]);
    }

    #[test]
    fn genres_split() {
        assert_eq!(split_genres("Rock;Pop"), vec!["Rock", "Pop"]);
        assert_eq!(split_genres("Rock/Pop"), vec!["Rock", "Pop"]);
        assert_eq!(split_genres("Rock、Pop"), vec!["Rock", "Pop"]);
    }
}
