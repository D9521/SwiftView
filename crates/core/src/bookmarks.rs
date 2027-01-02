#![forbid(unsafe_code)]

//! Bookmark management and legacy Honeyview bookmark importer (`Bookmarks.txt` / INI / path lists).

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use crate::config::history::normalize_source_key;

/// Hard cap on stored bookmarks to keep config fast and bounded.
pub const MAX_BOOKMARKS: usize = 500;

/// Max import file size (4 MiB) to guard against accidental huge non-text files.
const MAX_BOOKMARK_FILE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedBookmarks {
    pub added: Vec<String>,
    pub skipped_missing: usize,
    pub skipped_duplicate: usize,
}

/// Parses legacy Honeyview bookmark text (plain paths, `Path0=...` / `0=...` INI entries,
/// or tab/pipe delimited lines) into candidate path strings.
#[must_use]
pub fn parse_honeyview_bookmarks(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in raw.lines() {
        if let Some(candidate) = extract_bookmark_path(raw_line) {
            out.push(candidate);
        }
    }
    out
}

/// Reads and imports bookmarks from a legacy Honeyview file (supporting UTF-8, UTF-8 BOM, and UTF-16LE),
/// deduplicating case-insensitively against `existing` and optionally filtering missing paths.
pub fn import_honeyview_bookmarks_from_file(
    file_path: &Path,
    existing: &[String],
    check_exists: bool,
) -> Result<ImportedBookmarks, io::Error> {
    let meta = fs::metadata(file_path)?;
    if meta.len() > MAX_BOOKMARK_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "書籤檔案超過 4 MB 安全上限",
        ));
    }
    let bytes = fs::read(file_path)?;
    let text = decode_text_with_bom(&bytes)?;
    let candidates = parse_honeyview_bookmarks(&text);
    Ok(merge_bookmark_candidates(
        existing,
        &candidates,
        check_exists,
    ))
}

/// Merges `candidates` against `existing`, applying case-insensitive dedupe, optional existence
/// verification, and `MAX_BOOKMARKS` cap.
#[must_use]
pub fn merge_bookmark_candidates(
    existing: &[String],
    candidates: &[String],
    check_exists: bool,
) -> ImportedBookmarks {
    let mut seen: HashSet<String> = existing
        .iter()
        .map(|s| normalize_source_key(Path::new(s)))
        .collect();
    let mut added = Vec::new();
    let mut skipped_missing = 0usize;
    let mut skipped_duplicate = 0usize;
    let remaining_cap = MAX_BOOKMARKS.saturating_sub(existing.len());

    for cand in candidates {
        if added.len() >= remaining_cap {
            break;
        }
        let key = normalize_source_key(Path::new(cand));
        if key.is_empty() || !seen.insert(key) {
            skipped_duplicate += 1;
            continue;
        }
        if check_exists && !Path::new(cand).exists() {
            skipped_missing += 1;
            continue;
        }
        added.push(cand.clone());
    }

    ImportedBookmarks {
        added,
        skipped_missing,
        skipped_duplicate,
    }
}

fn decode_text_with_bom(bytes: &[u8]) -> Result<String, io::Error> {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let payload = bytes.get(2..).unwrap_or(&[]);
        let units: Vec<u16> = payload
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return Ok(String::from_utf16_lossy(&units));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let payload = bytes.get(2..).unwrap_or(&[]);
        let units: Vec<u16> = payload
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return Ok(String::from_utf16_lossy(&units));
    }
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    Ok(String::from_utf8_lossy(trimmed).into_owned())
}

fn extract_bookmark_path(raw_line: &str) -> Option<String> {
    let trimmed = raw_line.trim().trim_start_matches('\u{FEFF}');
    if trimmed.is_empty()
        || trimmed.starts_with('[')
        || trimmed.starts_with('#')
        || trimmed.starts_with(';')
    {
        return None;
    }

    let value = if let Some((lhs, rhs)) = trimmed.split_once('=') {
        let k = lhs.trim();
        let is_ini_key = !k.is_empty()
            && k.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if is_ini_key { rhs.trim() } else { trimmed }
    } else {
        trimmed
    };

    // Handle tab or pipe separated metadata (`path\tlabel` or `label|path`).
    let candidate = if let Some((a, b)) = value.split_once('\t') {
        pick_path_segment(a, b)
    } else if let Some((a, b)) = value.split_once('|') {
        pick_path_segment(a, b)
    } else {
        value
    };

    let unquoted = candidate.trim().trim_matches('"').trim();
    if looks_like_filesystem_path(unquoted) {
        Some(unquoted.to_owned())
    } else {
        None
    }
}

fn pick_path_segment<'a>(a: &'a str, b: &'a str) -> &'a str {
    let ta = a.trim().trim_matches('"');
    let tb = b.trim().trim_matches('"');
    if looks_like_filesystem_path(ta) {
        ta
    } else {
        tb
    }
}

fn looks_like_filesystem_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    s.starts_with(r"\\") || s.starts_with('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_ini_and_delimited_honeyview_formats() {
        let sample = "\
[Bookmarks]
# comment line
; semicolon comment
Count=3
Path0=D:\\Comics\\Vol01\\001.jpg
1=\"C:\\Photos\\Vacation\\beach.png\"
D:\\Archive\\Book.cbz\tMy Book
Cover|E:\\Art\\cover.webp
invalid_line_without_path
";
        let parsed = parse_honeyview_bookmarks(sample);
        assert_eq!(
            parsed,
            vec![
                r"D:\Comics\Vol01\001.jpg",
                r"C:\Photos\Vacation\beach.png",
                r"D:\Archive\Book.cbz",
                r"E:\Art\cover.webp",
            ]
        );
    }

    #[test]
    fn imports_utf16le_file_and_deduplicates_with_existence_filter() {
        let base = std::env::temp_dir().join(format!("swiftview_bm_test_{}", std::process::id()));
        drop(fs::remove_dir_all(&base));
        fs::create_dir_all(&base).unwrap();

        let real_a = base.join("a.jpg");
        let real_b = base.join("b.png");
        let missing = base.join("gone.webp");
        fs::write(&real_a, b"a").unwrap();
        fs::write(&real_b, b"b").unwrap();

        let content = format!(
            "[Bookmarks]\r\nPath0={}\r\nPath1={}\r\nPath2={}\r\n",
            real_a.display(),
            real_b.display(),
            missing.display()
        );
        let mut utf16_bytes = vec![0xFFu8, 0xFEu8];
        for u in content.encode_utf16() {
            utf16_bytes.extend_from_slice(&u.to_le_bytes());
        }
        let bm_file = base.join("Bookmarks.ini");
        fs::write(&bm_file, &utf16_bytes).unwrap();

        let existing = vec![real_a.to_string_lossy().into_owned()];
        let res = import_honeyview_bookmarks_from_file(&bm_file, &existing, true).unwrap();
        assert_eq!(res.added, vec![real_b.to_string_lossy().into_owned()]);
        assert_eq!(res.skipped_duplicate, 1);
        assert_eq!(res.skipped_missing, 1);

        drop(fs::remove_dir_all(&base));
    }
}
