//! Pure path and name normalisation helpers (no I/O).
//!
//! # `normalize_path` contract
//!
//! Paths are stored and returned as absolute strings in the platform's native
//! separator style. `normalize_path` is a purely lexical transformation:
//!
//! * surrounding whitespace is trimmed; an empty / whitespace-only input yields `""`;
//! * **Windows**: both `/` and `\` are accepted as separators and stored as `\`
//!   (backslashes are preserved, never converted to `/`); repeated separators are
//!   collapsed; a UNC prefix `\\server\share` keeps its leading double backslash;
//!   the drive letter is upper-cased (`c:\music` → `C:\music`); `.` segments are
//!   dropped and `..` segments are resolved lexically (never above the root);
//!   trailing separators are removed **except** for a bare drive root (`C:\`) or
//!   a bare `\` root;
//! * **Unix**: `/` is the only separator; trailing `/` is removed except for `/`;
//!   `.` / `..` are resolved lexically.
//!
//! The result is what is stored in `folders.path` (and what `Folder.path`
//! returns). `folders.path_norm` is `normalize_path(path).to_lowercase()` and is
//! the case-insensitive uniqueness key. Relative paths are *not* rejected by
//! `normalize_path` itself; [`crate::Store::upsert_root`] rejects anything that
//! is not absolute.

/// Trim, collapse separators, drop `.` / resolve `..`, upper-case the Windows
/// drive letter, drop trailing separators (except at a filesystem root).
pub fn normalize_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    #[cfg(windows)]
    {
        normalize_windows(trimmed)
    }
    #[cfg(not(windows))]
    {
        normalize_unix(trimmed)
    }
}

#[cfg(windows)]
fn normalize_windows(path: &str) -> String {
    // Accept both separator styles; store native backslashes.
    let s: String = path
        .chars()
        .map(|c| if c == '/' { '\\' } else { c })
        .collect();

    if let Some(rest) = s.strip_prefix("\\\\") {
        // UNC path (`\\server\share\...`) or verbatim/extended prefix (`\\?\...`).
        let rest = rest.trim_start_matches('\\');
        let mut parts: Vec<&str> = Vec::new();
        for comp in rest.split('\\') {
            match comp {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        if parts.is_empty() {
            return "\\\\".to_string();
        }
        return format!("\\\\{}", parts.join("\\"));
    }

    let mut parts: Vec<&str> = Vec::new();
    let mut root = String::new();
    let mut iter = s.split('\\').peekable();
    // A drive prefix is `X:` as the first component (e.g. `C:\Music`).
    if let Some(first) = iter.peek().copied() {
        if is_drive(first) {
            let b = first.as_bytes();
            root.push(b[0].to_ascii_uppercase() as char);
            root.push(':');
            root.push('\\');
            iter.next();
        }
    }
    let had_leading_sep = s.starts_with('\\') && root.is_empty();
    if had_leading_sep {
        // Root-relative path like `\Music`: keep a single leading backslash.
        root.push('\\');
    }

    for comp in iter {
        match comp {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }

    if root.is_empty() {
        return parts.join("\\");
    }
    // `root` ends with a separator already (drive root or lone `\`).
    if parts.is_empty() {
        return root;
    }
    if root == "\\" {
        // Root-relative: avoid doubling the leading separator.
        return format!("\\{}", parts.join("\\"));
    }
    format!("{}{}", root, parts.join("\\"))
}

#[cfg(windows)]
fn is_drive(component: &str) -> bool {
    let b = component.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

#[cfg(not(windows))]
fn normalize_unix(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if absolute {
        if parts.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", parts.join("/"))
        }
    } else {
        parts.join("/")
    }
}

/// True when an already-normalised path is absolute on the current platform.
pub fn is_absolute_normalized(path: &str) -> bool {
    #[cfg(windows)]
    {
        let bytes = path.as_bytes();
        // Drive-absolute: `X:\...` (normalize always emits the backslash for drive paths).
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
            return true;
        }
        // UNC / extended: `\\server\share...` / `\\?\...`.
        if let Some(rest) = path.strip_prefix("\\\\") {
            return !rest.is_empty();
        }
        false
    }
    #[cfg(not(windows))]
    {
        path.starts_with('/')
    }
}

/// Name grouping key used for artists / albums / genres / playlists:
/// `trimmed lowercase`. Empty input → empty string.
pub fn name_norm(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Escape `%`, `_` and the escape character `\` for use inside a SQL
/// `LIKE ? ESCAPE '\'` pattern (the caller wraps the result in `%…%`).
pub fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '%' => out.push_str("\\%"),
            '_' => out.push_str("\\_"),
            other => out.push(other),
        }
    }
    out
}

/// Lower-case + trim a pinyin / initials field; empty becomes the supplied fallback.
#[allow(dead_code)]
pub(crate) fn pinyin_or(value: &str, fallback: &str) -> String {
    let v = value.trim();
    if v.is_empty() {
        fallback.trim().to_lowercase()
    } else {
        v.to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_whitespace_become_empty() {
        assert_eq!(normalize_path(""), "");
        assert_eq!(normalize_path("   \t "), "");
    }

    #[test]
    fn name_norm_trims_and_lowercases() {
        assert_eq!(name_norm("  Lin Shen "), "lin shen");
        assert_eq!(name_norm("林深"), "林深");
        assert_eq!(name_norm("   "), "");
    }

    #[test]
    fn escape_like_escapes_wildcards_and_escape_char() {
        assert_eq!(escape_like("100%"), "100\\%");
        assert_eq!(escape_like("a_b"), "a\\_b");
        assert_eq!(escape_like("c\\d"), "c\\\\d");
        assert_eq!(escape_like("plain"), "plain");
    }

    #[cfg(windows)]
    #[test]
    fn windows_normalisation() {
        assert_eq!(normalize_path("c:\\Music\\"), "C:\\Music");
        assert_eq!(normalize_path("C:/Music/Rock/"), "C:\\Music\\Rock");
        assert_eq!(normalize_path("D:\\\\A\\\\B\\\\"), "D:\\A\\B");
        assert_eq!(normalize_path("C:\\"), "C:\\");
        assert_eq!(normalize_path("c:/"), "C:\\");
        assert_eq!(normalize_path("C:\\Music\\.\\Rock\\..\\Jazz"), "C:\\Music\\Jazz");
        assert_eq!(normalize_path("C:\\..\\..\\Music"), "C:\\Music");
        assert_eq!(normalize_path("\\\\Server\\Share\\Music\\"), "\\\\Server\\Share\\Music");
        assert_eq!(normalize_path("  D:\\Music  "), "D:\\Music");
        assert_eq!(normalize_path("D:\\音乐\\星尘"), "D:\\音乐\\星尘");
        assert!(is_absolute_normalized(&normalize_path("D:\\Music")));
        assert!(is_absolute_normalized(&normalize_path("\\\\Server\\Share")));
        assert!(!is_absolute_normalized(&normalize_path("Music\\Sub")));
        assert!(!is_absolute_normalized(&normalize_path("\\Music")));
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_normalisation() {
        assert_eq!(normalize_path("/home/u/Music/"), "/home/u/Music");
        assert_eq!(normalize_path("/home//u/./Music/../Jazz"), "/home/u/Jazz");
        assert_eq!(normalize_path("/"), "/");
        assert!(is_absolute_normalized("/home/u"));
        assert!(!is_absolute_normalized("home/u"));
    }
}
