#![forbid(unsafe_code)]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sevenz_rust2::{ArchiveReader, Password};

use super::natural_sort::{
    is_supported_image_name, natural_cmp, normalized_extension, should_ignore_archive_entry,
};
use super::{ImageEntry, ImageSource, MAX_SINGLE_FILE_BYTES, SourceError, SourceKind};

pub struct SevenZSource {
    archive_path: PathBuf,
    reader: Mutex<ArchiveReader<File>>,
    entries: Vec<ImageEntry>,
    raw_names: Vec<String>,
}

impl SevenZSource {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let reader =
            ArchiveReader::open(path, Password::empty()).map_err(|e| SourceError::Archive {
                path: path.to_path_buf(),
                message: e.to_string(),
            })?;

        let mut items: Vec<(String, u64)> = Vec::new();
        for entry in &reader.archive().files {
            if entry.is_directory {
                continue;
            }
            let name = entry.name().to_owned();
            if should_ignore_archive_entry(&name) || !is_supported_image_name(&name) {
                continue;
            }
            items.push((name, entry.size()));
        }

        items.sort_by(|a, b| natural_cmp(&a.0, &b.0));

        let mut entries = Vec::with_capacity(items.len());
        let mut raw_names = Vec::with_capacity(items.len());
        for (idx, (name, byte_size)) in items.into_iter().enumerate() {
            let display = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_owned();
            let extension = normalized_extension(&display).unwrap_or_default();
            entries.push(ImageEntry {
                index: idx,
                display_name: display,
                location: name.clone(),
                extension,
                byte_size,
            });
            raw_names.push(name);
        }

        Ok(Self {
            archive_path: path.to_path_buf(),
            reader: Mutex::new(reader),
            entries,
            raw_names,
        })
    }
}

impl ImageSource for SevenZSource {
    fn kind(&self) -> SourceKind {
        SourceKind::SevenZ
    }

    fn container_path(&self) -> &Path {
        &self.archive_path
    }

    fn entries(&self) -> &[ImageEntry] {
        &self.entries
    }

    fn read_bytes(&self, index: usize) -> Result<Vec<u8>, SourceError> {
        let Some(name) = self.raw_names.get(index) else {
            return Err(SourceError::IndexOutOfRange {
                index,
                len: self.entries.len(),
            });
        };
        if let Some(entry) = self.entries.get(index)
            && entry.byte_size > MAX_SINGLE_FILE_BYTES
        {
            return Err(SourceError::EntryTooLarge {
                limit: MAX_SINGLE_FILE_BYTES,
                actual: entry.byte_size,
            });
        }

        let mut guard = self.reader.lock().map_err(|_| SourceError::Archive {
            path: self.archive_path.clone(),
            message: "7z archive lock poisoned".to_owned(),
        })?;
        let data = guard.read_file(name).map_err(|e| SourceError::Archive {
            path: self.archive_path.clone(),
            message: e.to_string(),
        })?;

        if (data.len() as u64) > MAX_SINGLE_FILE_BYTES {
            return Err(SourceError::EntryTooLarge {
                limit: MAX_SINGLE_FILE_BYTES,
                actual: data.len() as u64,
            });
        }
        Ok(data)
    }
}
