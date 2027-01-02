#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::path::Path;

/// Supported image extensions (lowercase, without leading dot).
pub const SUPPORTED_IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "jfif", "webp", "jxl", "gif", "avif", "heic", "heif", "hif",
    "bmp", "dib", "tif", "tiff", "ico", "jxr", "wdp", "hdp", "qoi", "tga", "dds", "psd", "psb",
    "svg", "svgz", "dng", "cr2", "cr3", "nef", "arw", "orf", "raf", "rw2", "pef", "srw",
];

/// Supported archive extensions (lowercase, without leading dot).
pub const SUPPORTED_ARCHIVE_EXTS: &[&str] = &["zip", "cbz", "7z", "cb7", "rar", "cbr"];

#[must_use]
pub fn normalized_extension(name: &str) -> Option<String> {
    let ext = Path::new(name).extension()?.to_str()?;
    Some(ext.to_ascii_lowercase())
}

#[must_use]
pub fn is_supported_image_name(name: &str) -> bool {
    let Some(ext) = normalized_extension(name) else {
        return false;
    };
    SUPPORTED_IMAGE_EXTS.contains(&ext.as_str())
}

#[must_use]
pub fn is_supported_image_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SUPPORTED_IMAGE_EXTS.contains(&lower.as_str())
}

#[must_use]
pub fn is_supported_archive_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SUPPORTED_ARCHIVE_EXTS.contains(&lower.as_str())
}

/// Filters macOS metadata, Windows thumbnail caches, and dot-hidden files in archives.
#[must_use]
pub fn should_ignore_archive_entry(raw_name: &str) -> bool {
    if raw_name.is_empty() || raw_name.ends_with('/') || raw_name.ends_with('\\') {
        return true;
    }

    for segment in raw_name.split(['/', '\\']) {
        if segment.is_empty() {
            continue;
        }
        if segment.eq_ignore_ascii_case("__MACOSX")
            || segment.starts_with('.')
            || segment.eq_ignore_ascii_case("thumbs.db")
            || segment.eq_ignore_ascii_case("desktop.ini")
        {
            return true;
        }
    }
    false
}

/// Overflow-safe, UTF-8-safe natural sort comparison (`2.jpg` < `10.jpg`).
#[must_use]
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ca = a.chars().peekable();
    let mut cb = b.chars().peekable();

    loop {
        match (ca.peek().copied(), cb.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let ord = compare_digit_runs(&mut ca, &mut cb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                ca.next();
                cb.next();
                let ord = compare_char_case_insensitive(x, y);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn compare_char_case_insensitive(a: char, b: char) -> Ordering {
    let la = a.to_lowercase();
    let lb = b.to_lowercase();
    la.cmp(lb)
}

fn consume_digits(iter: &mut std::iter::Peekable<std::str::Chars<'_>>) -> (usize, Vec<u8>) {
    let mut leading_zeros = 0usize;
    let mut significant = Vec::new();

    while let Some(&ch) = iter.peek() {
        if !ch.is_ascii_digit() {
            break;
        }
        iter.next();
        if significant.is_empty() && ch == '0' {
            leading_zeros = leading_zeros.saturating_add(1);
        } else {
            significant.push(ch as u8);
        }
    }
    (leading_zeros, significant)
}

fn compare_digit_runs(
    ca: &mut std::iter::Peekable<std::str::Chars<'_>>,
    cb: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Ordering {
    let (za, da) = consume_digits(ca);
    let (zb, db) = consume_digits(cb);

    let len_ord = da.len().cmp(&db.len());
    if len_ord != Ordering::Equal {
        return len_ord;
    }
    let val_ord = da.cmp(&db);
    if val_ord != Ordering::Equal {
        return val_ord;
    }
    // Tie-break same numerical value (`01` vs `1`) by fewer leading zeros first.
    za.cmp(&zb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_numbers_naturally_and_handles_cjk() {
        let mut names = vec![
            "10.jpg",
            "2.jpg",
            "1.jpg",
            "第10話_ページ2.png",
            "第2話_ページ10.png",
            "第2話_ページ2.png",
            "99999999999999999999999999999.jpg",
            "100000000000000000000000000000.jpg",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            vec![
                "1.jpg",
                "2.jpg",
                "10.jpg",
                "99999999999999999999999999999.jpg",
                "100000000000000000000000000000.jpg",
                "第2話_ページ2.png",
                "第2話_ページ10.png",
                "第10話_ページ2.png",
            ]
        );
    }

    #[test]
    fn filters_macos_and_hidden_entries() {
        assert!(should_ignore_archive_entry("__MACOSX/._01.jpg"));
        assert!(should_ignore_archive_entry("folder/.DS_Store"));
        assert!(should_ignore_archive_entry("folder/Thumbs.db"));
        assert!(should_ignore_archive_entry("folder/"));
        assert!(!should_ignore_archive_entry("漫畫/01.jpg"));
    }
}
