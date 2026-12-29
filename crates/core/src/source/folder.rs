#![forbid(unsafe_code)]

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::SortOrder;

use super::natural_sort::{is_supported_image_name, natural_cmp, normalized_extension};
use super::{ImageEntry, ImageSource, MAX_SINGLE_FILE_BYTES, SourceError, SourceKind};

pub struct FolderSource {
    root_dir: PathBuf,
    entries: Vec<ImageEntry>,
    file_paths: Vec<PathBuf>,
}

impl FolderSource {
    pub fn open_dir(dir: &Path, focus_file: Option<&Path>) -> Result<(Self, usize), SourceError> {
        Self::open_dir_sorted(dir, focus_file, SortOrder::NaturalName)
    }

    pub fn open_dir_sorted(
        dir: &Path,
        focus_file: Option<&Path>,
        sort_order: SortOrder,
    ) -> Result<(Self, usize), SourceError> {
        let read_dir = fs::read_dir(dir).map_err(|e| SourceError::Io {
            path: dir.to_path_buf(),
            source: e,
        })?;

        let mut items: Vec<(String, PathBuf, u64, SystemTime)> = Vec::new();
        for entry_res in read_dir {
            let Ok(entry) = entry_res else {
                continue;
            };
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_supported_image_name(name) {
                continue;
            }
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            items.push((name.to_owned(), path, meta.len(), mtime));
        }

        sort_folder_items(&mut items, sort_order);

        let mut entries = Vec::with_capacity(items.len());
        let mut file_paths = Vec::with_capacity(items.len());
        let mut focus_index = 0usize;
        let canonical_focus = focus_file.and_then(|p| fs::canonicalize(p).ok());

        for (idx, (name, path, byte_size, _)) in items.into_iter().enumerate() {
            if let Some(target) = &canonical_focus
                && fs::canonicalize(&path).ok().as_ref() == Some(target)
            {
                focus_index = idx;
            }
            let extension = normalized_extension(&name).unwrap_or_default();
            entries.push(ImageEntry {
                index: idx,
                display_name: name,
                location: path.to_string_lossy().into_owned(),
                extension,
                byte_size,
            });
            file_paths.push(path);
        }

        Ok((
            Self {
                root_dir: dir.to_path_buf(),
                entries,
                file_paths,
            },
            focus_index,
        ))
    }
}

fn sort_folder_items(items: &mut [(String, PathBuf, u64, SystemTime)], order: SortOrder) {
    match order {
        SortOrder::NaturalName => items.sort_by(|a, b| natural_cmp(&a.0, &b.0)),
        SortOrder::NameDesc => items.sort_by(|a, b| natural_cmp(&b.0, &a.0)),
        SortOrder::ModifiedDesc => {
            items.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| natural_cmp(&a.0, &b.0)));
        }
        SortOrder::SizeDesc => {
            items.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| natural_cmp(&a.0, &b.0)));
        }
    }
}

impl ImageSource for FolderSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Folder
    }

    fn container_path(&self) -> &Path {
        &self.root_dir
    }

    fn entries(&self) -> &[ImageEntry] {
        &self.entries
    }

    fn read_bytes(&self, index: usize) -> Result<Vec<u8>, SourceError> {
        let Some(path) = self.file_paths.get(index) else {
            return Err(SourceError::IndexOutOfRange {
                index,
                len: self.entries.len(),
            });
        };

        let file = fs::File::open(path).map_err(|e| SourceError::Io {
            path: path.clone(),
            source: e,
        })?;
        let meta_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if meta_len > MAX_SINGLE_FILE_BYTES {
            return Err(SourceError::EntryTooLarge {
                limit: MAX_SINGLE_FILE_BYTES,
                actual: meta_len,
            });
        }

        let capacity = usize::try_from(meta_len).unwrap_or(0).min(4 * 1024 * 1024);
        let mut buf = Vec::with_capacity(capacity);
        let limit = MAX_SINGLE_FILE_BYTES.saturating_add(1);
        file.take(limit)
            .read_to_end(&mut buf)
            .map_err(|e| SourceError::Io {
                path: path.clone(),
                source: e,
            })?;

        if (buf.len() as u64) > MAX_SINGLE_FILE_BYTES {
            return Err(SourceError::EntryTooLarge {
                limit: MAX_SINGLE_FILE_BYTES,
                actual: buf.len() as u64,
            });
        }
        Ok(buf)
    }

    fn fs_path_for_entry(&self, index: usize) -> Option<PathBuf> {
        self.file_paths.get(index).cloned()
    }
}
