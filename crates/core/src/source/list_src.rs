#![forbid(unsafe_code)]

//! Virtual file-list image source supporting `Shift + Drag-and-Drop` appending and multi-file drops.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::history::normalize_source_key;
use crate::source::natural_sort::{is_supported_image_path, natural_cmp};
use crate::source::{ImageEntry, ImageSource, MAX_SINGLE_FILE_BYTES, SourceError, SourceKind};

/// Hard upper bound on entries in a virtual browsing list.
pub const MAX_FILE_LIST_ENTRIES: usize = 50_000;

pub struct FileListSource {
    container_path: PathBuf,
    paths: Vec<PathBuf>,
    entries: Vec<ImageEntry>,
}

impl FileListSource {
    /// Builds a virtual browsing list from `initial_paths`, expanding directories 1-level deep,
    /// filtering to supported images, and deduplicating by normalized path.
    #[must_use]
    pub fn from_paths(initial_paths: &[PathBuf]) -> Self {
        let (src, _) = Self::merged_with_existing(Vec::new(), initial_paths);
        src
    }

    /// Merges `existing_paths` with newly dropped `added_paths` (files or folders), deduplicating
    /// case-insensitively and returning `(new_source, count_newly_added)`.
    #[must_use]
    pub fn merged_with_existing(
        existing_paths: Vec<PathBuf>,
        added_paths: &[PathBuf],
    ) -> (Self, usize) {
        let mut seen: HashSet<String> = HashSet::with_capacity(existing_paths.len() + 16);
        let mut merged_paths = Vec::with_capacity(existing_paths.len() + added_paths.len());

        for p in existing_paths {
            if merged_paths.len() >= MAX_FILE_LIST_ENTRIES {
                break;
            }
            let key = normalize_source_key(&p);
            if seen.insert(key) {
                merged_paths.push(p);
            }
        }

        let before_len = merged_paths.len();
        let expanded = expand_dropped_paths(added_paths);
        for p in expanded {
            if merged_paths.len() >= MAX_FILE_LIST_ENTRIES {
                break;
            }
            let key = normalize_source_key(&p);
            if seen.insert(key) {
                merged_paths.push(p);
            }
        }
        let added_count = merged_paths.len().saturating_sub(before_len);

        let container_path = merged_paths
            .first()
            .and_then(|p| p.parent())
            .map_or_else(|| PathBuf::from("自訂瀏覽清單"), Path::to_path_buf);

        let entries = build_entries(&merged_paths);
        (
            Self {
                container_path,
                paths: merged_paths,
                entries,
            },
            added_count,
        )
    }

    /// Removes the entry at `index`, returning a refreshed `FileListSource` (used after Move/Delete).
    #[must_use]
    pub fn without_index(&self, index: usize) -> Self {
        let mut next_paths = self.paths.clone();
        if index < next_paths.len() {
            next_paths.remove(index);
        }
        let entries = build_entries(&next_paths);
        Self {
            container_path: self.container_path.clone(),
            paths: next_paths,
            entries,
        }
    }
}

impl ImageSource for FileListSource {
    fn kind(&self) -> SourceKind {
        SourceKind::FileList
    }

    fn container_path(&self) -> &Path {
        &self.container_path
    }

    fn entries(&self) -> &[ImageEntry] {
        &self.entries
    }

    fn read_bytes(&self, index: usize) -> Result<Vec<u8>, SourceError> {
        let Some(path) = self.paths.get(index) else {
            return Err(SourceError::IndexOutOfRange {
                index,
                len: self.paths.len(),
            });
        };
        let meta = fs::metadata(path).map_err(|source| SourceError::Io {
            path: path.clone(),
            source,
        })?;
        if meta.len() > MAX_SINGLE_FILE_BYTES {
            return Err(SourceError::EntryTooLarge {
                limit: MAX_SINGLE_FILE_BYTES,
                actual: meta.len(),
            });
        }
        fs::read(path).map_err(|source| SourceError::Io {
            path: path.clone(),
            source,
        })
    }

    fn fs_path_for_entry(&self, index: usize) -> Option<PathBuf> {
        self.paths.get(index).cloned()
    }
}

fn expand_dropped_paths(dropped: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in dropped {
        if out.len() >= MAX_FILE_LIST_ENTRIES {
            break;
        }
        if path.is_dir() {
            collect_dir_images(path, &mut out);
        } else if path.is_file() && is_supported_image_path(path) {
            out.push(path.clone());
        }
    }
    out
}

fn collect_dir_images(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|entry| {
            let p = entry.path();
            if p.is_file() && is_supported_image_path(&p) {
                let name = entry.file_name().to_string_lossy().into_owned();
                Some((name, p))
            } else {
                None
            }
        })
        .collect();
    children.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    for (_, p) in children {
        if out.len() >= MAX_FILE_LIST_ENTRIES {
            break;
        }
        out.push(p);
    }
}

fn build_entries(paths: &[PathBuf]) -> Vec<ImageEntry> {
    paths
        .iter()
        .enumerate()
        .map(|(idx, p)| {
            let display_name = p
                .file_name()
                .and_then(|n| n.to_str())
                .map_or_else(|| p.display().to_string(), str::to_owned);
            let extension = p
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let byte_size = fs::metadata(p).map_or(0, |m| m.len());
            ImageEntry {
                index: idx,
                display_name,
                location: p.display().to_string(),
                extension,
                byte_size,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_deduplicates_filters_non_images_and_expands_dirs() {
        let base = std::env::temp_dir().join(format!("swiftview_list_test_{}", std::process::id()));
        drop(fs::remove_dir_all(&base));
        let sub = base.join("sub");
        fs::create_dir_all(&sub).unwrap();

        let img_a = base.join("a.png");
        let img_b = sub.join("b.jpg");
        let txt = base.join("readme.txt");
        fs::write(&img_a, b"png").unwrap();
        fs::write(&img_b, b"jpg").unwrap();
        fs::write(&txt, b"hello").unwrap();

        let (src, added) = FileListSource::merged_with_existing(
            vec![img_a.clone()],
            &[img_a.clone(), txt, sub.clone()],
        );
        assert_eq!(added, 1);
        assert_eq!(src.len(), 2);
        assert_eq!(src.kind(), SourceKind::FileList);
        assert_eq!(src.fs_path_for_entry(0), Some(img_a));
        assert_eq!(src.fs_path_for_entry(1), Some(img_b));
        assert_eq!(src.read_bytes(1).unwrap(), b"jpg");

        let trimmed = src.without_index(0);
        assert_eq!(trimmed.len(), 1);
        assert_eq!(trimmed.entries()[0].display_name, "b.jpg");

        drop(fs::remove_dir_all(&base));
    }
}
