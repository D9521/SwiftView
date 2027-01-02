#![forbid(unsafe_code)]

pub mod history;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_CACHE_BUDGET_MB: u32 = 512;
pub const MIN_CACHE_BUDGET_MB: u32 = 64;
pub const MAX_CACHE_BUDGET_MB: u32 = 4096;
pub const MAX_RECENT_FILES: usize = 10;
pub const MAX_COPY_FOLDERS: usize = 8;
pub const PHOTO_FOLDER_SLOT_COUNT: usize = 4;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to resolve configuration directory")]
    DirUnavailable,
    #[error("failed to read configuration file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse configuration TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize configuration TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DoubleClickAction {
    #[default]
    ToggleFit100,
    ToggleFullscreen,
    CloseWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MiddleClickAction {
    #[default]
    ToggleFullscreen,
    FitWindow,
    Original100,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WheelBehavior {
    #[default]
    SmartScrollAndTurn,
    AlwaysTurnPage,
    AlwaysZoom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EdgeTurnDebounce {
    Instant0ms,
    #[default]
    Fast60ms,
    Gentle150ms,
    Disabled,
}

impl EdgeTurnDebounce {
    #[must_use]
    pub const fn as_ms(self) -> Option<u64> {
        match self {
            Self::Instant0ms => Some(0),
            Self::Fast60ms => Some(60),
            Self::Gentle150ms => Some(150),
            Self::Disabled => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DefaultZoomPreset {
    #[default]
    FitWindow,
    FitWidth,
    FitHeight,
    Original100,
    RememberLast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DefaultViewPreset {
    #[default]
    Single,
    DoubleRtl,
    DoubleLtr,
    Strip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    NaturalName,
    NameDesc,
    ModifiedDesc,
    SizeDesc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PillScale {
    Compact,
    #[default]
    Standard,
    Large,
}

impl PillScale {
    #[must_use]
    pub const fn scale_factor(self) -> f32 {
        match self {
            Self::Compact => 0.88,
            Self::Standard => 1.0,
            Self::Large => 1.18,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub esc_to_exit: bool,
    pub confirm_delete: bool,
    pub always_on_top: bool,
    pub reopen_last_on_start: bool,
    pub sort_order: SortOrder,
    pub skip_save_recent: bool,
    pub arrow_keys_pan_only: bool,
    pub remember_reading_progress: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            esc_to_exit: true,
            confirm_delete: false,
            always_on_top: false,
            reopen_last_on_start: false,
            sort_order: SortOrder::NaturalName,
            skip_save_recent: false,
            arrow_keys_pan_only: false,
            remember_reading_progress: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MouseConfig {
    pub double_click_action: DoubleClickAction,
    pub middle_click_action: MiddleClickAction,
    pub wheel_behavior: WheelBehavior,
    pub edge_turn_debounce: EdgeTurnDebounce,
    pub wheel_scroll_step_px: u32,
    pub invert_wheel_turn: bool,
    pub click_edges_to_turn: bool,
}

impl Default for MouseConfig {
    fn default() -> Self {
        Self {
            double_click_action: DoubleClickAction::ToggleFit100,
            middle_click_action: MiddleClickAction::ToggleFullscreen,
            wheel_behavior: WheelBehavior::SmartScrollAndTurn,
            edge_turn_debounce: EdgeTurnDebounce::Fast60ms,
            wheel_scroll_step_px: 120,
            invert_wheel_turn: false,
            click_edges_to_turn: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewConfig {
    pub default_zoom: DefaultZoomPreset,
    pub last_zoom_preset: DefaultZoomPreset,
    pub stretch_small_images: bool,
    pub default_view_mode: DefaultViewPreset,
    pub double_page_rtl: bool,
    pub double_page_cover_alone: bool,
    pub double_page_detect_wide: bool,
    pub pin_top_bar: bool,
    pub pin_bottom_bar: bool,
    pub pill_scale: PillScale,
    pub show_title_details: bool,
    pub show_alpha_checkerboard: bool,
    pub show_toast: bool,
    pub strip_gap_px: u32,
    pub canvas_bg_rgb: [u8; 3],
    pub bookmarks: Vec<String>,
}

impl Default for ViewConfig {
    fn default() -> Self {
        Self {
            default_zoom: DefaultZoomPreset::FitWindow,
            last_zoom_preset: DefaultZoomPreset::FitWindow,
            stretch_small_images: false,
            default_view_mode: DefaultViewPreset::Single,
            double_page_rtl: true,
            double_page_cover_alone: true,
            double_page_detect_wide: true,
            pin_top_bar: true,
            pin_bottom_bar: true,
            pill_scale: PillScale::Standard,
            show_title_details: true,
            show_alpha_checkerboard: true,
            show_toast: true,
            strip_gap_px: 8,
            canvas_bg_rgb: [0x1E, 0x1E, 0x1E],
            bookmarks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColorManagementMode {
    #[default]
    AutoMonitorIcc,
    SrgbOnly,
    Disabled,
}

impl ColorManagementMode {
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::AutoMonitorIcc => Self::SrgbOnly,
            Self::SrgbOnly => Self::Disabled,
            Self::Disabled => Self::AutoMonitorIcc,
        }
    }

    #[must_use]
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::AutoMonitorIcc => "自動多螢幕 ICC",
            Self::SrgbOnly => "僅 sRGB",
            Self::Disabled => "關閉 ICC",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceConfig {
    pub enable_icc: bool,
    pub color_management: ColorManagementMode,
    pub prefer_raw_preview: bool,
    pub enable_hdr: bool,
    pub high_quality_scaling: bool,
    pub auto_rotate_exif: bool,
    pub release_gpu_on_minimize: bool,
    pub cache_budget_mb: u32,
    pub preload_before: usize,
    pub preload_after: usize,
}

impl Default for PerformanceConfig {
    fn default() -> Self {
        Self {
            enable_icc: true,
            color_management: ColorManagementMode::AutoMonitorIcc,
            prefer_raw_preview: true,
            enable_hdr: false,
            high_quality_scaling: true,
            auto_rotate_exif: true,
            release_gpu_on_minimize: true,
            cache_budget_mb: DEFAULT_CACHE_BUDGET_MB,
            preload_before: 2,
            preload_after: 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhotoFolderAction {
    #[default]
    Copy,
    Move,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PhotoFolderSlot {
    pub name: String,
    pub path: String,
    pub action: PhotoFolderAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileConfig {
    pub enable_archives: bool,
    pub loop_navigation: bool,
    pub copy_to_folders: Vec<String>,
    pub photo_folder_slots: [PhotoFolderSlot; PHOTO_FOLDER_SLOT_COUNT],
    pub recent_files: Vec<String>,
    pub slideshow_interval_ms: u32,
}

impl Default for FileConfig {
    fn default() -> Self {
        Self {
            enable_archives: true,
            loop_navigation: false,
            copy_to_folders: Vec::new(),
            photo_folder_slots: std::array::from_fn(|i| PhotoFolderSlot {
                name: format!("相片資料夾 {}", i + 1),
                path: String::new(),
                action: PhotoFolderAction::Copy,
            }),
            recent_files: Vec::new(),
            slideshow_interval_ms: 3000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfig {
    pub general: GeneralConfig,
    pub mouse: MouseConfig,
    pub view: ViewConfig,
    pub performance: PerformanceConfig,
    pub files: FileConfig,
}

impl AppConfig {
    /// Clamps numeric fields to safe invariants after deserialization or UI edits.
    pub fn sanitize(&mut self) {
        self.mouse.wheel_scroll_step_px = self.mouse.wheel_scroll_step_px.clamp(20, 600);
        self.view.strip_gap_px = self.view.strip_gap_px.clamp(0, 64);
        self.performance.cache_budget_mb = self
            .performance
            .cache_budget_mb
            .clamp(MIN_CACHE_BUDGET_MB, MAX_CACHE_BUDGET_MB);
        self.performance.preload_before = self.performance.preload_before.clamp(0, 6);
        self.performance.preload_after = self.performance.preload_after.clamp(0, 8);
        self.performance.enable_icc =
            self.performance.color_management != ColorManagementMode::Disabled;
        self.files.slideshow_interval_ms = self.files.slideshow_interval_ms.clamp(500, 30_000);
        self.files.copy_to_folders.truncate(MAX_COPY_FOLDERS);
        self.files.recent_files.truncate(MAX_RECENT_FILES);
        self.migrate_legacy_photo_folders();
    }

    fn migrate_legacy_photo_folders(&mut self) {
        for (i, slot) in self.files.photo_folder_slots.iter_mut().enumerate() {
            if slot.name.trim().is_empty() {
                slot.name = format!("相片資料夾 {}", i + 1);
            }
        }
        let all_empty = self
            .files
            .photo_folder_slots
            .iter()
            .all(|s| s.path.trim().is_empty());
        if all_empty && !self.files.copy_to_folders.is_empty() {
            for (slot, legacy_path) in self
                .files
                .photo_folder_slots
                .iter_mut()
                .zip(self.files.copy_to_folders.iter())
            {
                slot.path = legacy_path.clone();
            }
        }
    }

    #[must_use]
    pub fn has_any_photo_folder(&self) -> bool {
        self.files
            .photo_folder_slots
            .iter()
            .any(|s| !s.path.trim().is_empty())
    }

    #[must_use]
    pub fn cache_budget_bytes(&self) -> usize {
        let mb = usize::try_from(self.performance.cache_budget_mb).unwrap_or(512);
        mb.saturating_mul(1024 * 1024)
    }

    pub fn push_recent(&mut self, path: &str) {
        self.files.recent_files.retain(|p| p != path);
        self.files.recent_files.insert(0, path.to_owned());
        self.files.recent_files.truncate(MAX_RECENT_FILES);
    }

    pub fn toggle_bookmark(&mut self, key: &str) -> bool {
        if let Some(pos) = self.view.bookmarks.iter().position(|b| b == key) {
            self.view.bookmarks.remove(pos);
            return false;
        }
        self.view.bookmarks.push(key.to_owned());
        true
    }

    #[must_use]
    pub fn is_bookmarked(&self, key: &str) -> bool {
        self.view.bookmarks.iter().any(|b| b == key)
    }

    /// Resolves `%LOCALAPPDATA%\SwiftView`.
    pub fn app_data_dir() -> Result<PathBuf, ConfigError> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or(ConfigError::DirUnavailable)?;
        Ok(base.join("SwiftView"))
    }

    /// Resolves `%LOCALAPPDATA%\SwiftView\config.toml`.
    pub fn default_config_path() -> Result<PathBuf, ConfigError> {
        Ok(Self::app_data_dir()?.join("config.toml"))
    }

    /// Loads config from `path`, returning `Default` when missing.
    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let mut cfg: Self = toml::from_str(&raw)?;
        cfg.sanitize();
        Ok(cfg)
    }

    /// Loads config from default location, falling back cleanly on missing or corrupted files.
    #[must_use]
    pub fn load_or_default() -> Self {
        let Ok(path) = Self::default_config_path() else {
            return Self::default();
        };
        Self::load_from(&path).unwrap_or_default()
    }

    /// Serializes a sanitized snapshot into deterministic pretty TOML for in-memory dirty-checking.
    pub fn serialize_pretty(&self) -> Result<String, ConfigError> {
        let mut clean = self.clone();
        clean.sanitize();
        Ok(toml::to_string_pretty(&clean)?)
    }

    /// Atomically persists pre-serialized TOML via a sibling temporary file + replace,
    /// skipping disk writes if on-disk content is already identical.
    pub fn save_serialized_to(serialized: &str, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        // Dirty-check: avoid redundant SSD writes when content is unchanged.
        if let Ok(existing) = fs::read_to_string(path)
            && existing == serialized
        {
            return Ok(());
        }

        let pid = std::process::id();
        let tmp_name = format!("config.toml.tmp.{pid}");
        let tmp_path = path.with_file_name(tmp_name);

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

    /// Atomically persists configuration via a sibling temporary file + replace.
    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        let serialized = self.serialize_pretty()?;
        Self::save_serialized_to(&serialized, path)
    }

    pub fn save_default(&self) -> Result<(), ConfigError> {
        let path = Self::default_config_path()?;
        self.save_to(&path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_atomic_save_and_dirty_check() {
        let dir = std::env::temp_dir().join(format!("swiftview_cfg_test_{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        let cfg_path = dir.join("config.toml");

        let mut cfg = AppConfig::default();
        cfg.general.always_on_top = true;
        cfg.general.confirm_delete = true;
        cfg.mouse.wheel_scroll_step_px = 180;
        cfg.performance.cache_budget_mb = 256;
        cfg.performance.enable_hdr = true;
        cfg.view.pin_bottom_bar = false;
        cfg.view.pill_scale = PillScale::Large;
        cfg.push_recent("C:\\圖片\\測試 01.png");

        cfg.save_to(&cfg_path).unwrap();
        cfg.save_to(&cfg_path).unwrap();

        let loaded = AppConfig::load_from(&cfg_path).unwrap();
        assert_eq!(loaded, cfg);

        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn sanitize_clamps_extreme_values() {
        let mut cfg = AppConfig::default();
        cfg.mouse.wheel_scroll_step_px = 5;
        cfg.performance.cache_budget_mb = 999_999;
        cfg.performance.preload_after = 100;
        cfg.files.slideshow_interval_ms = 10;
        cfg.sanitize();

        assert_eq!(cfg.mouse.wheel_scroll_step_px, 20);
        assert_eq!(cfg.performance.cache_budget_mb, MAX_CACHE_BUDGET_MB);
        assert_eq!(cfg.performance.preload_after, 8);
        assert_eq!(cfg.files.slideshow_interval_ms, 500);
    }

    #[test]
    fn legacy_toml_without_new_view_fields_uses_defaults() {
        let legacy = r#"
[view]
pin_top_bar = false
"#;
        let cfg: AppConfig = toml::from_str(legacy).unwrap();
        assert!(!cfg.view.pin_top_bar);
        assert!(!cfg.view.stretch_small_images);
        assert!(cfg.view.show_alpha_checkerboard);
    }
}
