#![forbid(unsafe_code)]

use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};

use super::natural_sort::{is_supported_archive_path, is_supported_image_name, natural_cmp};
use super::open_source;

#[cfg(windows)]
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
#[cfg(windows)]
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

/// Finds the previous (`delta < 0`) or next (`delta > 0`) non-empty sibling folder or supported
/// archive relative to `current` in its parent directory, sorted by natural order.
///
/// Empty folders (containing no supported images), empty/unreadable archives, and hidden/system
/// entries are automatically skipped.
#[must_use]
pub fn find_adjacent_source(current: &Path, delta: i32, enable_archives: bool) -> Option<PathBuf> {
    if delta == 0 {
        return None;
    }

    let container = resolve_container_path(current)?;
    let parent = container.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }

    let canonical_cur = fs::canonicalize(&container).ok();
    let cur_name_lower = container
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_lowercase);

    let mut siblings = collect_sibling_candidates(
        parent,
        enable_archives,
        canonical_cur.as_deref(),
        cur_name_lower.as_deref(),
    )?;
    siblings.sort_by(|a, b| natural_cmp(&a.0, &b.0));

    let cur_idx = siblings.iter().position(|(name, path, _)| {
        is_same_entry(
            path,
            name,
            canonical_cur.as_deref(),
            cur_name_lower.as_deref(),
        )
    })?;

    step_to_valid_sibling(&siblings, cur_idx, delta, enable_archives)
}

fn resolve_container_path(current: &Path) -> Option<PathBuf> {
    if current.is_dir() || is_supported_archive_path(current) {
        return Some(current.to_path_buf());
    }
    if current.is_file() {
        return current.parent().map(Path::to_path_buf);
    }
    Some(current.to_path_buf())
}

fn collect_sibling_candidates(
    parent: &Path,
    enable_archives: bool,
    canonical_cur: Option<&Path>,
    cur_name_lower: Option<&str>,
) -> Option<Vec<(String, PathBuf, bool)>> {
    let read_dir = fs::read_dir(parent).ok()?;
    let mut siblings = Vec::new();

    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };

        let is_current = is_same_entry(&path, name, canonical_cur, cur_name_lower);
        let is_dir = meta.is_dir();
        let is_archive = meta.is_file() && enable_archives && is_supported_archive_path(&path);
        if !is_dir && !is_archive && !is_current {
            continue;
        }
        if !is_current && should_ignore_sibling(name, &meta) {
            continue;
        }
        siblings.push((name.to_owned(), path, is_dir));
    }

    Some(siblings)
}

fn step_to_valid_sibling(
    siblings: &[(String, PathBuf, bool)],
    start_idx: usize,
    delta: i32,
    enable_archives: bool,
) -> Option<PathBuf> {
    let step: isize = if delta > 0 { 1 } else { -1 };
    let mut remaining = delta.unsigned_abs();
    let mut idx = start_idx as isize + step;

    while idx >= 0 && (idx as usize) < siblings.len() {
        if let Some((_, path, is_dir)) = siblings.get(idx as usize)
            && is_non_empty_source(path, *is_dir, enable_archives)
        {
            remaining = remaining.saturating_sub(1);
            if remaining == 0 {
                return Some(path.clone());
            }
        }
        idx += step;
    }
    None
}

fn is_same_entry(
    path: &Path,
    name: &str,
    canonical_cur: Option<&Path>,
    cur_name_lower: Option<&str>,
) -> bool {
    if let Some(target) = canonical_cur
        && fs::canonicalize(path).ok().as_deref() == Some(target)
    {
        return true;
    }
    cur_name_lower.is_some_and(|cur| name.to_lowercase() == cur)
}

fn should_ignore_sibling(name: &str, meta: &Metadata) -> bool {
    if name.is_empty()
        || name.starts_with('.')
        || name.eq_ignore_ascii_case("__MACOSX")
        || name.eq_ignore_ascii_case("$RECYCLE.BIN")
        || name.eq_ignore_ascii_case("System Volume Information")
        || name.eq_ignore_ascii_case("Thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
    {
        return true;
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let attrs = meta.file_attributes();
        if (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0 {
            return true;
        }
    }

    #[cfg(not(windows))]
    let _ = meta;

    false
}

fn is_non_empty_source(path: &Path, is_dir: bool, enable_archives: bool) -> bool {
    if is_dir {
        return folder_has_supported_image(path);
    }
    if !enable_archives || !is_supported_archive_path(path) {
        return false;
    }
    open_source(path, enable_archives).is_ok_and(|(src, _)| !src.is_empty())
}

fn folder_has_supported_image(dir: &Path) -> bool {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return false;
    };
    for entry in read_dir.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str()
            && is_supported_image_name(name)
        {
            return true;
        }
    }
    false
}
