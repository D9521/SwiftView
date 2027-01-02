pub mod folder;
pub mod list_src;
pub mod natural_sort;
pub mod rar;
pub mod sevenz_src;
pub mod sibling;
pub mod zip_src;

pub use self::list_src::FileListSource;
pub use self::sibling::find_adjacent_source;

use std::path::{Path, PathBuf};

use thiserror::Error;

use self::folder::FolderSource;
use self::natural_sort::is_supported_archive_path;
use self::rar::RarSource;
use self::sevenz_src::SevenZSource;
use self::zip_src::ZipSource;

/// Hard upper bound for a single encoded image payload (256 MiB) to guard against zip bombs.
pub const MAX_SINGLE_FILE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Folder,
    Zip,
    SevenZ,
    Rar,
    Memory,
    FileList,
}

/// Single in-memory image source (used for clipboard paste `Ctrl+V`).
pub struct MemorySource {
    container_path: PathBuf,
    entries: Vec<ImageEntry>,
    bytes: Vec<u8>,
}

impl MemorySource {
    #[must_use]
    pub fn new(display_name: String, extension: String, bytes: Vec<u8>) -> Self {
        let byte_size = bytes.len() as u64;
        Self {
            container_path: PathBuf::from(&display_name),
            entries: vec![ImageEntry {
                index: 0,
                display_name,
                location: "clipboard".to_owned(),
                extension,
                byte_size,
            }],
            bytes,
        }
    }
}

impl ImageSource for MemorySource {
    fn kind(&self) -> SourceKind {
        SourceKind::Memory
    }

    fn container_path(&self) -> &Path {
        &self.container_path
    }

    fn entries(&self) -> &[ImageEntry] {
        &self.entries
    }

    fn read_bytes(&self, index: usize) -> Result<Vec<u8>, SourceError> {
        if index != 0 {
            return Err(SourceError::IndexOutOfRange { index, len: 1 });
        }
        Ok(self.bytes.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageEntry {
    pub index: usize,
    pub display_name: String,
    pub location: String,
    pub extension: String,
    pub byte_size: u64,
}

#[derive(Debug, Error)]
pub enum SourceError {
    #[error("path does not exist: {0}")]
    NotFound(PathBuf),
    #[error("archive reading is disabled in settings")]
    ArchivesDisabled,
    #[error("unsupported file or container: {0}")]
    Unsupported(PathBuf),
    #[error("UnRAR64.dll not found; place UnRAR64.dll next to swiftview.exe to read RAR/CBR")]
    UnrarDllMissing,
    #[error("entry index {index} out of range (len {len})")]
    IndexOutOfRange { index: usize, len: usize },
    #[error("entry size {actual} exceeds safety limit of {limit} bytes")]
    EntryTooLarge { limit: u64, actual: u64 },
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("archive error on {path}: {message}")]
    Archive { path: PathBuf, message: String },
}

pub trait ImageSource: Send + Sync {
    fn kind(&self) -> SourceKind;
    fn container_path(&self) -> &Path;
    fn entries(&self) -> &[ImageEntry];
    fn read_bytes(&self, index: usize) -> Result<Vec<u8>, SourceError>;

    /// Returns the direct filesystem path for folder-backed images (None for archives).
    fn fs_path_for_entry(&self, _index: usize) -> Option<PathBuf> {
        None
    }

    fn len(&self) -> usize {
        self.entries().len()
    }

    fn is_empty(&self) -> bool {
        self.entries().is_empty()
    }
}

use crate::config::SortOrder;

/// Opens a folder, image file (scanning sibling images), or supported archive.
pub fn open_source(
    path: &Path,
    allow_archives: bool,
) -> Result<(Box<dyn ImageSource>, usize), SourceError> {
    open_source_sorted(path, allow_archives, SortOrder::NaturalName)
}

/// Opens a folder, image file, or archive applying `sort_order` to folder listings.
pub fn open_source_sorted(
    path: &Path,
    allow_archives: bool,
    sort_order: SortOrder,
) -> Result<(Box<dyn ImageSource>, usize), SourceError> {
    if !path.exists() {
        return Err(SourceError::NotFound(path.to_path_buf()));
    }

    if path.is_dir() {
        let (src, idx) = FolderSource::open_dir_sorted(path, None, sort_order)?;
        return Ok((Box::new(src), idx));
    }

    if is_supported_archive_path(path) {
        if !allow_archives {
            return Err(SourceError::ArchivesDisabled);
        }
        return open_archive(path);
    }

    let Some(parent) = path.parent() else {
        return Err(SourceError::Unsupported(path.to_path_buf()));
    };
    let (src, idx) = FolderSource::open_dir_sorted(parent, Some(path), sort_order)?;
    Ok((Box::new(src), idx))
}

fn open_archive(path: &Path) -> Result<(Box<dyn ImageSource>, usize), SourceError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    match ext.as_str() {
        "zip" | "cbz" => Ok((Box::new(ZipSource::open(path)?), 0)),
        "7z" | "cb7" => Ok((Box::new(SevenZSource::open(path)?), 0)),
        "rar" | "cbr" => Ok((Box::new(RarSource::open(path)?), 0)),
        _ => Err(SourceError::Unsupported(path.to_path_buf())),
    }
}
