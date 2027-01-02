#![forbid(unsafe_code)]

//! Per-folder / per-archive reading memory with bounded LRU eviction and SSD-friendly atomic writes.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::{AppConfig, ConfigError};
use crate::source::ImageEntry;
use crate::viewport::ViewMode;

/// Hard upper bound on remembered folders/archives so history file stays tiny and fast.
pub const MAX_HISTORY_ENTRIES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HistoryViewMode {
    #[default]
    Single,
    DoubleRtl,
    DoubleLtr,
    Strip,
}

impl HistoryViewMode {
    #[must_use]
    pub const fn from_view_mode(mode: ViewMode) -> Self {
        match mode {
            ViewMode::Single => Self::Single,
            ViewMode::DoubleRtl { .. } => Self::DoubleRtl,
            ViewMode::DoubleLtr { .. } => Self::DoubleLtr,
            ViewMode::Strip => Self::Strip,
        }
    }

    #[must_use]
    pub const fn to_view_mode(self, cover_alone: bool) -> ViewMode {
        match self {
            Self::Single => ViewMode::Single,
            Self::DoubleRtl => ViewMode::DoubleRtl { cover_alone },
            Self::DoubleLtr => ViewMode::DoubleLtr { cover_alone },
            Self::Strip => ViewMode::Strip,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingState {
    pub path_key: String,
    pub last_page_index: usize,
    pub last_entry_name: Option<String>,
    pub view_mode: HistoryViewMode,
    pub double_page_cover_alone: bool,
    pub double_page_offset: bool,
    pub strip_scroll_y: f32,
    pub strip_page_offset_frac: f32,
    pub updated_at_secs: u64,
}

impl Default for ReadingState {
    fn default() -> Self {
        Self {
            path_key: String::new(),
            last_page_index: 0,
            last_entry_name: None,
            view_mode: HistoryViewMode::Single,
            double_page_cover_alone: true,
            double_page_offset: false,
            strip_scroll_y: 0.0,
            strip_page_offset_frac: 0.0,
            updated_at_secs: 0,
        }
    }
}

impl ReadingState {
    pub fn sanitize(&mut self) {
        if !self.strip_scroll_y.is_finite() || self.strip_scroll_y < 0.0 {
            self.strip_scroll_y = 0.0;
        }
        if !self.strip_page_offset_frac.is_finite() {
            self.strip_page_offset_frac = 0.0;
        } else {
            self.strip_page_offset_frac = self.strip_page_offset_frac.clamp(0.0, 1.0);
        }
    }

    /// Resolves the best target page index against current `entries`: prefers exact `last_entry_name`
    /// match to prevent page drift when files are added or deleted, falling back to clamped index.
    #[must_use]
    pub fn resolve_page_index(&self, entries: &[ImageEntry]) -> usize {
        if entries.is_empty() {
            return 0;
        }
        if let Some(name) = &self.last_entry_name
            && let Some(pos) = entries
                .iter()
                .position(|e| e.display_name.eq_ignore_ascii_case(name))
        {
            return pos;
        }
        self.last_page_index.min(entries.len().saturating_sub(1))
    }
}

/// Normalizes a folder or archive path into a canonical lookup key (Windows-safe, case-insensitive).
#[must_use]
pub fn normalize_source_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);
    let mut normalized = trimmed.replace('/', "\\");
    while normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized.to_lowercase()
}

/// Bounded MRU/LRU store persisted separately in `%LOCALAPPDATA%\SwiftView\reading_history.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingHistory {
    pub entries: Vec<ReadingState>,
}

impl ReadingHistory {
    pub fn sanitize(&mut self) {
        for entry in &mut self.entries {
            entry.sanitize();
        }
        self.entries.retain(|e| !e.path_key.is_empty());
        self.entries.truncate(MAX_HISTORY_ENTRIES);
    }

    #[must_use]
    pub fn get(&self, path: &Path) -> Option<&ReadingState> {
        let key = normalize_source_key(path);
        self.entries.iter().find(|e| e.path_key == key)
    }

    /// Inserts or refreshes a source's reading state at MRU head, evicting oldest entries past cap.
    pub fn upsert(&mut self, mut state: ReadingState) {
        state.sanitize();
        if state.path_key.is_empty() {
            return;
        }
        if state.updated_at_secs == 0 {
            state.updated_at_secs = current_unix_secs();
        }
        self.entries.retain(|e| e.path_key != state.path_key);
        self.entries.insert(0, state);
        self.entries.truncate(MAX_HISTORY_ENTRIES);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Resolves `%LOCALAPPDATA%\SwiftView\reading_history.toml`.
    pub fn default_history_path() -> Result<PathBuf, ConfigError> {
        Ok(AppConfig::app_data_dir()?.join("reading_history.toml"))
    }

    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let mut hist: Self = toml::from_str(&raw)?;
        hist.sanitize();
        Ok(hist)
    }

    #[must_use]
    pub fn load_or_default() -> Self {
        let Ok(path) = Self::default_history_path() else {
            return Self::default();
        };
        Self::load_from(&path).unwrap_or_default()
    }

    pub fn serialize_pretty(&self) -> Result<String, ConfigError> {
        let mut clean = self.clone();
        clean.sanitize();
        Ok(toml::to_string_pretty(&clean)?)
    }

    /// Atomically persists pre-serialized TOML via sibling temp file + replace,
    /// skipping disk writes when on-disk content is already identical.
    pub fn save_serialized_to(serialized: &str, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if let Ok(existing) = fs::read_to_string(path)
            && existing == serialized
        {
            return Ok(());
        }

        let pid = std::process::id();
        let tmp_path = path.with_file_name(format!("reading_history.toml.tmp.{pid}"));
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.sync_all()?;
        drop(file);

        if let Err(err) = fs::rename(&tmp_path, path) {
            let _cleanup = fs::remove_file(&tmp_path);
            return Err(ConfigError::Io(err));
        }
        Ok(())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        let serialized = self.serialize_pretty()?;
        Self::save_serialized_to(&serialized, path)
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries(names: &[&str]) -> Vec<ImageEntry> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| ImageEntry {
                index: i,
                display_name: (*n).to_owned(),
                location: (*n).to_owned(),
                extension: "jpg".to_owned(),
                byte_size: 1024,
            })
            .collect()
    }

    #[test]
    fn normalize_key_unifies_slashes_trailing_and_case() {
        assert_eq!(
            normalize_source_key(Path::new(r"\\?\D:/Comics/Vol_01///")),
            r"d:\comics\vol_01"
        );
        assert_eq!(normalize_source_key(Path::new(r"C:\")), r"c:\");
    }

    #[test]
    fn lru_evicts_oldest_past_500_cap_and_promotes_recent() {
        let mut hist = ReadingHistory::default();
        for i in 0..(MAX_HISTORY_ENTRIES + 25) {
            hist.upsert(ReadingState {
                path_key: format!("d:\\vol_{i}"),
                last_page_index: i,
                ..ReadingState::default()
            });
        }
        assert_eq!(hist.len(), MAX_HISTORY_ENTRIES);
        assert!(hist.get(Path::new("d:\\vol_0")).is_none());
        assert!(hist.get(Path::new("d:\\vol_524")).is_some());

        // Re-inserting an older retained entry promotes it to MRU head.
        hist.upsert(ReadingState {
            path_key: "d:\\vol_30".to_owned(),
            last_page_index: 99,
            ..ReadingState::default()
        });
        assert_eq!(hist.entries[0].path_key, "d:\\vol_30");
        assert_eq!(hist.entries[0].last_page_index, 99);
    }

    #[test]
    fn resolve_page_index_tracks_entry_name_across_insertions() {
        let state = ReadingState {
            path_key: "d:\\manga".to_owned(),
            last_page_index: 1,
            last_entry_name: Some("page_02.jpg".to_owned()),
            ..ReadingState::default()
        };
        let shifted = sample_entries(&["cover.jpg", "page_01.jpg", "page_02.jpg", "page_03.jpg"]);
        assert_eq!(state.resolve_page_index(&shifted), 2);

        let missing = sample_entries(&["a.jpg", "b.jpg"]);
        assert_eq!(state.resolve_page_index(&missing), 1);

        let tiny = sample_entries(&["only.jpg"]);
        assert_eq!(state.resolve_page_index(&tiny), 0);
        assert_eq!(state.resolve_page_index(&[]), 0);
    }

    #[test]
    fn round_trip_atomic_save_and_sanitize() {
        let dir = std::env::temp_dir().join(format!("swiftview_hist_test_{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        let path = dir.join("reading_history.toml");

        let mut hist = ReadingHistory::default();
        hist.upsert(ReadingState {
            path_key: normalize_source_key(Path::new(r"D:\Manga\Ch01.cbz")),
            last_page_index: 14,
            last_entry_name: Some("015.webp".to_owned()),
            view_mode: HistoryViewMode::DoubleRtl,
            double_page_cover_alone: false,
            double_page_offset: true,
            strip_scroll_y: -50.0,
            strip_page_offset_frac: 2.5,
            updated_at_secs: 1_700_000_000,
        });

        hist.save_to(&path).unwrap();
        // Second save hits dirty-check fast path.
        hist.save_to(&path).unwrap();

        let loaded = ReadingHistory::load_from(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        let st = &loaded.entries[0];
        assert_eq!(st.last_page_index, 14);
        assert_eq!(st.view_mode, HistoryViewMode::DoubleRtl);
        assert!(!st.double_page_cover_alone);
        assert!(st.double_page_offset);
        assert_eq!(st.strip_scroll_y, 0.0);
        assert_eq!(st.strip_page_offset_frac, 1.0);

        drop(fs::remove_dir_all(&dir));
    }
}
