#![forbid(unsafe_code)]

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use zip::ZipArchive;

use super::natural_sort::{
    is_supported_image_name, natural_cmp, normalized_extension, should_ignore_archive_entry,
};
use super::{ImageEntry, ImageSource, MAX_SINGLE_FILE_BYTES, SourceError, SourceKind};

pub struct ZipSource {
    archive_path: PathBuf,
    archive: Mutex<ZipArchive<File>>,
    entries: Vec<ImageEntry>,
    raw_indices: Vec<usize>,
}

impl ZipSource {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let file = File::open(path).map_err(|e| SourceError::Io {
            path: path.to_path_buf(),
            source: e,
        })?;
        let mut archive = ZipArchive::new(file).map_err(|e| SourceError::Archive {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;

        let mut items: Vec<(String, usize, u64)> = Vec::new();
        for raw_idx in 0..archive.len() {
            let Ok(entry) = archive.by_index_raw(raw_idx) else {
                continue;
            };
            let Ok(name_cow) = entry.name() else {
                continue;
            };
            let name = name_cow.into_owned();
            if should_ignore_archive_entry(&name) || !is_supported_image_name(&name) {
                continue;
            }
            items.push((name, raw_idx, entry.size()));
        }

        items.sort_by(|a, b| natural_cmp(&a.0, &b.0));

        let mut entries = Vec::with_capacity(items.len());
        let mut raw_indices = Vec::with_capacity(items.len());
        for (idx, (name, raw_idx, byte_size)) in items.into_iter().enumerate() {
            let display = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_owned();
            let extension = normalized_extension(&display).unwrap_or_default();
            entries.push(ImageEntry {
                index: idx,
                display_name: display,
                location: name,
                extension,
                byte_size,
            });
            raw_indices.push(raw_idx);
        }

        Ok(Self {
            archive_path: path.to_path_buf(),
            archive: Mutex::new(archive),
            entries,
            raw_indices,
        })
    }
}

impl ImageSource for ZipSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Zip
    }

    fn container_path(&self) -> &Path {
        &self.archive_path
    }

    fn entries(&self) -> &[ImageEntry] {
        &self.entries
    }

    fn read_bytes(&self, index: usize) -> Result<Vec<u8>, SourceError> {
        let Some(&raw_idx) = self.raw_indices.get(index) else {
            return Err(SourceError::IndexOutOfRange {
                index,
                len: self.entries.len(),
            });
        };

        let mut guard = self.archive.lock().map_err(|_| SourceError::Archive {
            path: self.archive_path.clone(),
            message: "archive lock poisoned".to_owned(),
        })?;
        let entry = guard.by_index(raw_idx).map_err(|e| SourceError::Archive {
            path: self.archive_path.clone(),
            message: e.to_string(),
        })?;

        let declared = entry.size();
        if declared > MAX_SINGLE_FILE_BYTES {
            return Err(SourceError::EntryTooLarge {
                limit: MAX_SINGLE_FILE_BYTES,
                actual: declared,
            });
        }

        let capacity = usize::try_from(declared).unwrap_or(0).min(4 * 1024 * 1024);
        let mut buf = Vec::with_capacity(capacity);
        let limit = MAX_SINGLE_FILE_BYTES.saturating_add(1);
        entry
            .take(limit)
            .read_to_end(&mut buf)
            .map_err(|e| SourceError::Archive {
                path: self.archive_path.clone(),
                message: e.to_string(),
            })?;

        if (buf.len() as u64) > MAX_SINGLE_FILE_BYTES {
            return Err(SourceError::EntryTooLarge {
                limit: MAX_SINGLE_FILE_BYTES,
                actual: buf.len() as u64,
            });
        }
        Ok(buf)
    }
}
