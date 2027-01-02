//! Reading memory persistence, strip scroll-anchor & multi-animation coordination,
//! efficiency navigation (±10 / ±100 / random / slideshow `Ctrl+1..9`), and `Shift + Drop` list merging.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use swiftview_core::config::history::{
    HistoryViewMode, ReadingHistory, ReadingState, normalize_source_key,
};
use swiftview_core::source::natural_sort::is_supported_archive_path;
use swiftview_core::source::{FileListSource, ImageSource, SourceKind};
use swiftview_core::viewport::{
    AlignOnOpen, StripAnimationScheduler, StripLayout, StripScrollAnchor, ViewMode,
    pick_random_page, step_pages_by,
};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::{AppController, TIMER_ANIMATION, TIMER_HISTORY_SAVE, TIMER_SLIDESHOW};

const HISTORY_DEBOUNCE_MS: u32 = 1000;

/// Cohesive runtime state for per-source reading memory, Strip scroll anchoring,
/// Strip independent multi-animation scheduling, and random jump PRNG seeding.
pub struct ReadingRuntimeState {
    pub history: ReadingHistory,
    pub dirty: bool,
    pub last_saved_toml: String,
    pub saved_strip_anchor: Option<StripScrollAnchor>,
    pub pending_strip_anchor: Option<StripScrollAnchor>,
    pub strip_anims: StripAnimationScheduler,
    pub double_page_offset_active: bool,
    pub rng_counter: u64,
}

impl ReadingRuntimeState {
    #[must_use]
    pub fn load() -> Self {
        let history = ReadingHistory::load_or_default();
        let last_saved_toml = history.serialize_pretty().unwrap_or_default();
        Self {
            history,
            dirty: false,
            last_saved_toml,
            saved_strip_anchor: None,
            pending_strip_anchor: None,
            strip_anims: StripAnimationScheduler::new(),
            double_page_offset_active: false,
            rng_counter: 0,
        }
    }

    pub fn reset_for_new_source(&mut self) {
        self.strip_anims.clear();
        self.saved_strip_anchor = None;
        self.pending_strip_anchor = None;
        self.double_page_offset_active = false;
    }
}

impl AppController {
    /// Records the current folder/archive reading position into in-memory history and schedules
    /// a 1000ms debounced SSD-friendly save. Skips virtual `Memory` / `FileList` sources.
    pub(crate) fn record_current_reading_state(&mut self) {
        if !self.config.general.remember_reading_progress {
            return;
        }
        let Some(src) = &self.source else {
            return;
        };
        if matches!(src.kind(), SourceKind::Memory | SourceKind::FileList) || src.is_empty() {
            return;
        }
        let path_key = normalize_source_key(src.container_path());
        let last_entry_name = src
            .entries()
            .get(self.current_index)
            .map(|e| e.display_name.clone());
        let strip_anchor = if self.view_mode == ViewMode::Strip {
            self.strip_layout.capture_anchor(self.strip_scroll_y)
        } else {
            self.reading
                .saved_strip_anchor
                .unwrap_or(StripScrollAnchor {
                    page_index: self.current_index,
                    page_offset_frac: 0.0,
                })
        };
        let state = ReadingState {
            path_key,
            last_page_index: self.current_index,
            last_entry_name,
            view_mode: HistoryViewMode::from_view_mode(self.view_mode),
            double_page_cover_alone: self
                .view_mode
                .cover_alone()
                .unwrap_or(self.config.view.double_page_cover_alone),
            double_page_offset: self.reading.double_page_offset_active,
            strip_scroll_y: self.strip_scroll_y.max(0.0),
            strip_page_offset_frac: strip_anchor.page_offset_frac,
            updated_at_secs: 0,
        };
        self.reading.history.upsert(state);
        self.mark_history_dirty();
    }

    pub(super) fn mark_history_dirty(&mut self) {
        self.reading.dirty = true;
        // SAFETY: Coalescing rapid page turns into a single debounced write on the UI thread.
        unsafe {
            let _t = SetTimer(
                Some(self.hwnd),
                TIMER_HISTORY_SAVE,
                HISTORY_DEBOUNCE_MS,
                None,
            );
        }
    }

    /// Flushes `reading_history.toml` ONLY when serialized content differs from last saved snapshot.
    pub fn flush_history_if_dirty(&mut self) {
        // SAFETY: Stopping pending debounce timer before flushing.
        unsafe {
            let _k = KillTimer(Some(self.hwnd), TIMER_HISTORY_SAVE);
        }
        if !self.reading.dirty {
            return;
        }
        self.reading.dirty = false;
        let Ok(serialized) = self.reading.history.serialize_pretty() else {
            return;
        };
        if serialized == self.reading.last_saved_toml {
            return;
        }
        if let Ok(path) = ReadingHistory::default_history_path()
            && ReadingHistory::save_serialized_to(&serialized, &path).is_ok()
        {
            self.reading.last_saved_toml = serialized;
        }
    }

    pub fn clear_reading_history(&mut self) {
        self.reading.history.clear();
        self.reading.dirty = true;
        self.flush_history_if_dirty();
        self.show_toast("已清除所有閱讀記憶");
    }

    /// Restores remembered page index, view mode, cover-alone, and strip scroll position for
    /// a newly installed source when reading memory is enabled.
    /// When the user opened an explicit image file inside a folder, keeps their clicked page
    /// while still restoring the folder's remembered viewing layout.
    pub(super) fn restore_reading_state_for_source(
        &mut self,
        opened_path: Option<&Path>,
        src: &dyn ImageSource,
    ) {
        if !self.config.general.remember_reading_progress {
            return;
        }
        if matches!(src.kind(), SourceKind::Memory | SourceKind::FileList) {
            return;
        }
        let Some(saved) = self.reading.history.get(src.container_path()).cloned() else {
            return;
        };

        let opened_container_directly =
            opened_path.is_some_and(|p| p.is_dir() || is_supported_archive_path(p));

        let restored_mode = saved.view_mode.to_view_mode(saved.double_page_cover_alone);
        self.view_mode = restored_mode;
        self.reading.double_page_offset_active = saved.double_page_offset;

        if opened_container_directly {
            let resolved_idx = saved.resolve_page_index(src.entries());
            self.current_index = resolved_idx;
            let anchor = StripScrollAnchor {
                page_index: resolved_idx,
                page_offset_frac: saved.strip_page_offset_frac,
            };
            self.reading.saved_strip_anchor = Some(anchor);
            if restored_mode == ViewMode::Strip {
                self.reading.pending_strip_anchor = Some(anchor);
                let vp_h = self.target.height_px as f32;
                self.strip_scroll_y = self.strip_layout.resolve_anchor_y(anchor, vp_h);
            }
        }
    }

    /// Captures the exact intra-page anchor before leaving Strip mode or resizing the window.
    pub(crate) fn capture_strip_anchor_if_in_strip(&mut self) -> Option<StripScrollAnchor> {
        if self.view_mode != ViewMode::Strip {
            return None;
        }
        let anchor = self.strip_layout.capture_anchor(self.strip_scroll_y);
        self.reading.saved_strip_anchor = Some(anchor);
        Some(anchor)
    }

    /// Applies updated `strip_gap_px` immediately while keeping the current Strip reading position pinned.
    pub(super) fn apply_strip_gap_and_preserve_scroll(&mut self) {
        let Some(total_len) = self.source.as_ref().map(|s| s.len()) else {
            return;
        };
        let anchor = self.capture_strip_anchor_if_in_strip();
        let gap = self.config.view.strip_gap_px as f32;
        if self.strip_layout.page_count() != total_len {
            self.strip_layout =
                StripLayout::new(total_len, (self.target.width_px as f32).min(1100.0), gap);
            for (&idx, &(w, h)) in &self.page_dims {
                let _d = self.strip_layout.update_page_dims(idx, w, h, 0.0);
            }
        } else {
            self.strip_layout.set_page_gap(gap);
        }
        if let Some(a) = anchor {
            let vp_h = self.target.height_px as f32;
            self.strip_scroll_y = self.strip_layout.resolve_anchor_y(a, vp_h);
        }
    }

    /// Restores Strip scroll position when re-entering Strip mode (preserving exact intra-page
    /// offset if still on the same page, otherwise aligning to top of `self.current_index`).
    pub(super) fn restore_strip_scroll_for_current(&mut self) {
        let vp_h = self.target.height_px as f32;
        if let Some(anchor) = self.reading.saved_strip_anchor
            && anchor.page_index == self.current_index
        {
            self.strip_scroll_y = self.strip_layout.resolve_anchor_y(anchor, vp_h);
            return;
        }
        let anchor = StripScrollAnchor {
            page_index: self.current_index,
            page_offset_frac: 0.0,
        };
        self.strip_scroll_y = self.strip_layout.resolve_anchor_y(anchor, vp_h);
        self.reading.saved_strip_anchor = Some(anchor);
    }

    /// Syncs currently visible animated pages in Strip mode with `StripAnimationScheduler`
    /// and programs `TIMER_ANIMATION` for the earliest next frame (or kills it when idle).
    pub(crate) fn sync_strip_animations(&mut self) {
        if self.is_minimized || self.view_mode != ViewMode::Strip {
            return;
        }
        let vp_h = self.target.height_px as f32;
        let visible_animated = self.collect_visible_strip_animations(vp_h);
        let now = self.now_ms();
        let next_wait = self
            .reading
            .strip_anims
            .sync_visible(&visible_animated, now);
        self.program_animation_timer(next_wait);
    }

    /// Advances all due visible animated pages in Strip mode independently.
    pub(super) fn tick_strip_animations(&mut self) {
        if self.is_minimized || self.view_mode != ViewMode::Strip {
            self.program_animation_timer(None);
            return;
        }
        let vp_h = self.target.height_px as f32;
        let visible_animated = self.collect_visible_strip_animations(vp_h);
        let now = self.now_ms();
        let _ = self
            .reading
            .strip_anims
            .sync_visible(&visible_animated, now);

        let src_id = self.source_id;
        let cache = &mut self.page_cache;
        let (changed, next_wait) = self.reading.strip_anims.tick(now, |page_idx, frame_idx| {
            let img = cache.get(src_id, page_idx)?;
            if !img.is_animated() {
                return None;
            }
            let delay = img.frames.get(frame_idx).map_or(100, |f| f.delay_ms);
            Some((img.frames.len(), delay))
        });
        self.program_animation_timer(next_wait);
        if changed {
            self.invalidate();
        }
    }

    fn collect_visible_strip_animations(&mut self, vp_h: f32) -> Vec<(usize, u32)> {
        let Some(range) = self
            .strip_layout
            .visible_range(self.strip_scroll_y, vp_h, 0)
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for idx in range {
            let Some((top, h)) = self.strip_layout.page_rect_y(idx) else {
                continue;
            };
            let screen_y = top - self.strip_scroll_y;
            if screen_y + h < 0.0 || screen_y > vp_h {
                continue;
            }
            if let Some(img) = self.page_cache.get(self.source_id, idx)
                && img.is_animated()
            {
                let delay = img.frames.first().map_or(100, |f| f.delay_ms);
                out.push((idx, delay));
            }
        }
        out
    }

    fn program_animation_timer(&self, delay_ms: Option<u32>) {
        // SAFETY: Setting or killing animation timer on UI thread for valid main HWND.
        unsafe {
            match delay_ms {
                Some(ms) => {
                    let _t = SetTimer(Some(self.hwnd), TIMER_ANIMATION, ms.max(16), None);
                }
                None => {
                    let _k = KillTimer(Some(self.hwnd), TIMER_ANIMATION);
                }
            }
        }
    }

    /// Jumps forward or backward by `delta` logical pages (`±10` or `±100`) with feedback toast.
    pub fn jump_pages_by(&mut self, delta: i32) {
        let Some(src) = &self.source else {
            return;
        };
        let total = src.len();
        if total <= 1 {
            return;
        }
        let next = step_pages_by(
            self.current_index,
            delta,
            total,
            self.config.files.loop_navigation,
        );
        if next != self.current_index {
            self.navigate_to(next, AlignOnOpen::Top);
            let sign = if delta > 0 { "+" } else { "" };
            self.show_toast(format!(
                "快速跳頁 ({sign}{delta})：第 {} / {total} 頁",
                next + 1
            ));
        }
    }

    /// Jumps to a pseudo-random page distinct from the current page.
    pub fn jump_random_page(&mut self) {
        let Some(src) = &self.source else {
            return;
        };
        let total = src.len();
        if total <= 1 {
            return;
        }
        self.reading.rng_counter = self.reading.rng_counter.wrapping_add(1);
        let time_nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0u64, |d| d.as_nanos() as u64);
        let seed =
            time_nanos ^ self.reading.rng_counter.rotate_left(17) ^ (self.current_index as u64);
        let next = pick_random_page(self.current_index, total, seed);
        self.navigate_to(next, AlignOnOpen::Top);
        self.show_toast(format!("隨機跳頁：第 {} / {total} 頁", next + 1));
    }

    /// Updates slideshow interval (`Ctrl+1`..=`Ctrl+9` -> 1..=9 seconds) and hot-reloads active timer.
    pub fn set_slideshow_interval_secs(&mut self, secs: u32) {
        let clamped = secs.clamp(1, 9);
        let ms = clamped * 1000;
        self.config.files.slideshow_interval_ms = ms;
        self.mark_config_dirty();
        if self.slideshow_active && !self.is_minimized {
            // SAFETY: Refreshing active slideshow timer immediately with the new interval.
            unsafe {
                let _t = SetTimer(Some(self.hwnd), TIMER_SLIDESHOW, ms, None);
            }
        }
        self.show_toast(format!("幻燈片間隔：{clamped} 秒"));
    }

    /// Opens dropped paths normally (single path uses standard folder/archive opener;
    /// multiple dropped paths form a virtual `FileListSource`).
    pub fn open_dropped_paths(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        if paths.len() == 1
            && let Some(first) = paths.first()
        {
            self.open_path(first);
            return;
        }
        let list_src = FileListSource::from_paths(paths);
        if list_src.is_empty() {
            self.show_toast("拖放項目中沒有支援的圖片");
            return;
        }
        let count = list_src.len();
        self.install_source(Arc::new(list_src), 0, None);
        self.show_toast(format!("已開啟 {count} 張圖片的瀏覽清單"));
    }

    /// Appends dropped files/folders to the current browsing list (`Shift + Drag-and-Drop`),
    /// deduplicating existing paths while preserving the current viewing index.
    pub fn append_dropped_paths(&mut self, dropped: &[PathBuf]) {
        if dropped.is_empty() {
            return;
        }
        let existing_paths = match &self.source {
            None => Vec::new(),
            Some(src) => match src.kind() {
                SourceKind::Folder | SourceKind::FileList => (0..src.len())
                    .filter_map(|i| src.fs_path_for_entry(i))
                    .collect(),
                SourceKind::Zip | SourceKind::SevenZ | SourceKind::Rar | SourceKind::Memory => {
                    self.show_toast("壓縮檔或剪貼簿模式無法直接附加外部圖片");
                    return;
                }
            },
        };

        let keep_idx = if existing_paths.is_empty() {
            0
        } else {
            self.current_index
        };
        let (merged, added) = FileListSource::merged_with_existing(existing_paths, dropped);
        if merged.is_empty() {
            self.show_toast("拖放項目中沒有支援的圖片");
            return;
        }
        if added == 0 {
            self.show_toast("拖放的圖片皆已在目前清單中");
            return;
        }
        let total = merged.len();
        self.install_source(Arc::new(merged), keep_idx, None);
        self.show_toast(format!("已加入 {added} 張圖片至目前清單（共 {total} 張）"));
    }
}
