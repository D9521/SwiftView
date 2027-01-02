//! Main window `AppController` core state, navigation, preload orchestration,
//! debounced SSD-friendly config persistence, and low-power minimize lifecycle.

mod actions_ext;
mod commands;
mod reading_state;
mod render_pass;
mod thumbs;
mod window_ops;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use swiftview_core::cache::{
    DEFAULT_THUMB_CACHE_MAX_BYTES, DEFAULT_THUMB_CACHE_MAX_ENTRIES, PageCache, PreloadPool,
    PreloadWindow, ThumbnailCache, ThumbnailPool,
};
use swiftview_core::config::{AppConfig, DefaultViewPreset, DefaultZoomPreset};
use swiftview_core::source::{ImageSource, open_source_sorted};
use swiftview_core::viewport::{
    AlignOnOpen, StripLayout, StripScrollAnchor, ViewMode, ViewportAction, ViewportController,
    ZoomMode, step_page,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, PostMessageW, PostQuitMessage, SetTimer, WINDOWPLACEMENT, WM_APP, WM_SYSCOMMAND,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::Result as WinResult;

use self::reading_state::ReadingRuntimeState;
use crate::color_profile::MonitorIccTracker;
use crate::context_menu::DarkContextMenu;
use crate::graphics::{GraphicsContext, WindowSwapTarget};
use crate::overlay::{HitTarget, OverlayLayout};
use crate::renderer::GpuTextureCache;
use crate::settings::SettingsWindow;
use crate::thumb_strip::{
    DEFAULT_THUMB_GPU_MAX_BYTES, DEFAULT_THUMB_GPU_MAX_ENTRIES, ThumbGpuCache,
};
use crate::widgets::UiTextFormats;

pub const WM_APP_DECODE_READY: u32 = WM_APP + 1;
pub const WM_APP_TOGGLE_FULLSCREEN: u32 = WM_APP + 2;
pub const WM_APP_SYNC_TOPMOST: u32 = WM_APP + 3;
pub const WM_APP_THUMB_READY: u32 = WM_APP + 4;
pub static IS_FULLSCREEN_FLAG: AtomicBool = AtomicBool::new(false);
pub const TIMER_ANIMATION: usize = 1;
pub const TIMER_SLIDESHOW: usize = 2;
pub const TIMER_TOAST: usize = 3;
pub const TIMER_CONFIG_SAVE: usize = 4;
pub const TIMER_HISTORY_SAVE: usize = 5;
const CONFIG_DEBOUNCE_MS: u32 = 800;

pub struct AppController {
    pub hwnd: HWND,
    pub gfx: GraphicsContext,
    pub target: WindowSwapTarget,
    pub fmts: UiTextFormats,
    pub gpu_cache: GpuTextureCache,
    pub thumb_gpu_cache: ThumbGpuCache,
    pub config: AppConfig,
    pub page_cache: PageCache,
    pub thumb_cache: ThumbnailCache,
    pub preload_pool: Option<PreloadPool>,
    pub thumb_pool: Option<ThumbnailPool>,
    pub viewport: ViewportController,

    pub source: Option<Arc<dyn ImageSource>>,
    pub source_id: u64,
    pub current_index: usize,
    pub view_mode: ViewMode,
    pub strip_layout: StripLayout,
    pub strip_scroll_y: f32,
    pub page_dims: HashMap<usize, (u32, u32)>,
    pub pending_align: AlignOnOpen,

    pub anim_frame_idx: usize,
    pub multipage_idx: usize,
    pub enter_multipage_at_end: bool,
    pub show_thumbs: bool,
    pub thumb_scroll_start: Option<usize>,
    pub show_exif: bool,
    pub slideshow_active: bool,
    pub is_fullscreen: bool,
    pub saved_placement: WINDOWPLACEMENT,
    pub saved_style: u32,
    pub hdr_active: bool,

    pub cursor_dip: (f32, f32),
    pub hovered: HitTarget,
    pub scrubbing: bool,
    pub rmb_down: bool,
    pub rmb_used_for_zoom: bool,
    pub context_menu: Option<DarkContextMenu>,
    pub toast_text: Option<String>,
    pub toast_until: Option<Instant>,
    pub start_instant: Instant,
    pub last_layout: Option<OverlayLayout>,
    pub settings_win: Option<Box<SettingsWindow>>,
    pub is_minimized: bool,
    pub reading: ReadingRuntimeState,
    pub monitor_icc: MonitorIccTracker,
    config_dirty: bool,
    last_saved_toml: String,
}

impl AppController {
    pub fn new(hwnd: HWND, dpi: f32) -> WinResult<Self> {
        let config = AppConfig::load_or_default();
        let (gfx, target, fmts, hdr_active) = init_graphics_surface(hwnd, dpi, &config)?;
        let (page_cache, gpu_cache, thumb_cache, thumb_gpu_cache) = build_initial_caches(&config);
        let last_saved_toml = config.serialize_pretty().unwrap_or_default();
        let viewport = build_initial_viewport(&target, &config);
        let view_mode = default_view_mode_from_cfg(&config);
        let strip_layout = StripLayout::new(0, 900.0, config.view.strip_gap_px as f32);

        if config.general.always_on_top {
            post_app_msg(hwnd, WM_APP_SYNC_TOPMOST);
        }

        Ok(Self {
            hwnd,
            gfx,
            target,
            fmts,
            gpu_cache,
            thumb_gpu_cache,
            config,
            page_cache,
            thumb_cache,
            preload_pool: None,
            thumb_pool: None,
            viewport,
            source: None,
            source_id: 0,
            current_index: 0,
            view_mode,
            strip_layout,
            strip_scroll_y: 0.0,
            page_dims: HashMap::new(),
            pending_align: AlignOnOpen::Top,
            anim_frame_idx: 0,
            multipage_idx: 0,
            enter_multipage_at_end: false,
            show_thumbs: false,
            thumb_scroll_start: None,
            show_exif: false,
            slideshow_active: false,
            is_fullscreen: false,
            saved_placement: default_window_placement(),
            saved_style: WS_OVERLAPPEDWINDOW.0,
            hdr_active,
            cursor_dip: (-100.0, -100.0),
            hovered: HitTarget::None,
            scrubbing: false,
            rmb_down: false,
            rmb_used_for_zoom: false,
            context_menu: None,
            toast_text: None,
            toast_until: None,
            start_instant: Instant::now(),
            last_layout: None,
            settings_win: None,
            is_minimized: false,
            reading: ReadingRuntimeState::load(),
            monitor_icc: MonitorIccTracker::for_hwnd(hwnd),
            config_dirty: false,
            last_saved_toml,
        })
    }

    #[must_use]
    pub fn now_ms(&self) -> u64 {
        self.start_instant.elapsed().as_millis() as u64
    }

    pub fn invalidate(&self) {
        // SAFETY: Invalidating client rect triggers a single batched WM_PAINT.
        unsafe {
            let _ok = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// Synchronizes DXGI swapchain, DPI, and viewport dimensions cleanly on resize or DPI change.
    pub fn sync_surface_size(&mut self, width_px: u32, height_px: u32, dpi: f32) {
        if width_px == 0 || height_px == 0 {
            return;
        }
        let safe_dpi = dpi.max(96.0);
        let unchanged = width_px == self.target.width_px
            && height_px == self.target.height_px
            && (safe_dpi - self.target.dpi).abs() < 0.1;
        if unchanged {
            return;
        }

        if self
            .target
            .resize(&self.gfx, width_px, height_px, safe_dpi)
            .is_err()
            && let Ok(rebuilt) =
                WindowSwapTarget::create(&self.gfx, self.hwnd, safe_dpi, self.hdr_active)
        {
            self.target = rebuilt;
        }
        self.viewport
            .set_viewport_size(width_px as f32, height_px as f32);
        let strip_anchor = self.capture_strip_anchor_if_in_strip();
        self.strip_layout
            .set_strip_width((width_px as f32).min(1100.0));
        if let Some(a) = strip_anchor {
            self.strip_scroll_y = self.strip_layout.resolve_anchor_y(a, height_px as f32);
        }
        self.context_menu = None;
    }

    /// Marks config dirty and schedules a debounced (800ms) SSD-friendly disk save.
    pub fn mark_config_dirty(&mut self) {
        self.config_dirty = true;
        // SAFETY: Resetting one-shot debounce timer on UI thread to coalesce rapid setting clicks.
        unsafe {
            let _t = SetTimer(Some(self.hwnd), TIMER_CONFIG_SAVE, CONFIG_DEBOUNCE_MS, None);
        }
    }

    /// Flushes pending config changes to disk ONLY if serialized TOML actually differs
    /// from the last persisted snapshot (zero disk reads or writes when unchanged).
    pub fn flush_config_if_dirty(&mut self) {
        // SAFETY: Stopping pending debounce timer before flushing.
        unsafe {
            let _k = KillTimer(Some(self.hwnd), TIMER_CONFIG_SAVE);
        }
        if !self.config_dirty {
            return;
        }
        self.config_dirty = false;
        let Ok(serialized) = self.config.serialize_pretty() else {
            return;
        };
        if serialized == self.last_saved_toml {
            return;
        }
        if let Ok(path) = AppConfig::default_config_path()
            && AppConfig::save_serialized_to(&serialized, &path).is_ok()
        {
            self.last_saved_toml = serialized;
        }
    }

    /// Enters low-power idle state when minimized: pauses timers, flushes pending config,
    /// and releases rebuildable GPU textures + non-pinned preloaded pages.
    pub fn on_minimized(&mut self) {
        if self.is_minimized {
            return;
        }
        self.is_minimized = true;
        self.record_current_reading_state();
        self.flush_config_if_dirty();
        self.flush_history_if_dirty();
        // SAFETY: Killing periodic animation and slideshow timers so minimized app wakes 0 times/s.
        unsafe {
            let _k1 = KillTimer(Some(self.hwnd), TIMER_ANIMATION);
            let _k2 = KillTimer(Some(self.hwnd), TIMER_SLIDESHOW);
        }
        self.release_thumb_gpu_on_minimize();
        if self.config.performance.release_gpu_on_minimize {
            let pinned = self.pinned_keys();
            self.gpu_cache.clear();
            self.page_cache.trim_keep_pinned(&pinned);
        }
        self.gfx.flush_deferred_releases();
    }

    /// Restores active timers and preload window cleanly when returning from minimized state.
    pub fn on_restored_if_minimized(&mut self) {
        if !self.is_minimized {
            return;
        }
        self.is_minimized = false;
        if self.view_mode == ViewMode::Strip {
            let now = self.now_ms();
            let _ = self.reading.strip_anims.resume_at(now);
            self.sync_strip_animations();
        } else {
            self.update_animation_timer();
        }
        if self.slideshow_active {
            // SAFETY: Resuming active slideshow timer after restore.
            unsafe {
                let _t = SetTimer(
                    Some(self.hwnd),
                    TIMER_SLIDESHOW,
                    self.config.files.slideshow_interval_ms,
                    None,
                );
            }
        }
        self.request_current_window();
        if self.show_thumbs {
            self.schedule_visible_thumbnails();
        }
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        if !self.config.view.show_toast {
            return;
        }
        self.toast_text = Some(msg.into());
        self.toast_until = Some(Instant::now() + Duration::from_millis(2400));
        // SAFETY: Setting one-shot toast expiration timer on UI thread.
        unsafe {
            let _t = SetTimer(Some(self.hwnd), TIMER_TOAST, 2500, None);
        }
        self.invalidate();
    }

    pub fn open_path(&mut self, path: &Path) {
        let sort_order = self.config.general.sort_order;
        match open_source_sorted(path, self.config.files.enable_archives, sort_order) {
            Ok((boxed_src, focus_idx)) => {
                if boxed_src.is_empty() {
                    self.show_toast("資料夾或壓縮檔內沒有支援的圖片");
                    return;
                }
                self.install_source(Arc::from(boxed_src), focus_idx, Some(path));
            }
            Err(err) => self.show_toast(format!("無法開啟：{err}")),
        }
    }

    pub(super) fn install_source(
        &mut self,
        arc_src: Arc<dyn ImageSource>,
        focus_idx: usize,
        recent: Option<&Path>,
    ) {
        self.record_current_reading_state();
        let prev_id = self.source_id;
        self.source_id = self.source_id.saturating_add(1);
        self.page_cache.remove_source(prev_id);
        self.gpu_cache.remove_source(prev_id);
        self.clear_thumb_resources_for_source(prev_id);
        self.page_dims.clear();
        self.reading.reset_for_new_source();

        let total = arc_src.len();
        self.current_index = focus_idx.min(total.saturating_sub(1));
        let gap = self.config.view.strip_gap_px as f32;
        self.strip_layout = StripLayout::new(total, (self.target.width_px as f32).min(1100.0), gap);
        self.strip_scroll_y = 0.0;
        self.pending_align = AlignOnOpen::Top;
        self.anim_frame_idx = 0;
        self.multipage_idx = 0;
        self.enter_multipage_at_end = false;

        self.restore_reading_state_for_source(recent, arc_src.as_ref());
        self.source = Some(arc_src);

        if !self.config.general.skip_save_recent
            && let Some(p) = recent
        {
            self.config.push_recent(&p.to_string_lossy());
            self.mark_config_dirty();
        }
        self.request_current_window();
        if self.show_thumbs {
            self.schedule_visible_thumbnails();
        }
        self.invalidate();
    }

    pub fn request_current_window(&mut self) {
        let Some(src) = &self.source else {
            return;
        };
        let opts = self.decode_options();
        let window = PreloadWindow {
            center: self.current_index,
            before: self.config.performance.preload_before,
            after: self.config.performance.preload_after,
        };
        let hwnd = self.hwnd;
        let pool = self
            .preload_pool
            .get_or_insert_with(|| PreloadPool::new(3, Some(make_decode_wake_cb(hwnd))));
        let _gen = pool.advance_generation();
        pool.schedule_window(self.source_id, src, window, opts, &self.page_cache);
    }

    pub fn on_decode_ready(&mut self) {
        let Some(pool) = &mut self.preload_pool else {
            return;
        };
        let results = pool.poll_results();
        if results.is_empty() {
            return;
        }
        let pinned = self.pinned_keys();
        let mut need_redraw = false;

        for res in results {
            if res.source_id != self.source_id {
                continue;
            }
            match res.outcome {
                Ok(img) => {
                    let (w, h) = (img.width(), img.height());
                    self.page_dims.insert(res.index, (w, h));
                    let delta =
                        self.strip_layout
                            .update_page_dims(res.index, w, h, self.strip_scroll_y);
                    if let Some(anchor) = self.reading.pending_strip_anchor
                        && res.index == anchor.page_index
                    {
                        let vp_h = self.target.height_px as f32;
                        self.strip_scroll_y = self.strip_layout.resolve_anchor_y(anchor, vp_h);
                        self.reading.pending_strip_anchor = None;
                    } else {
                        self.strip_scroll_y = (self.strip_scroll_y + delta).max(0.0);
                    }
                    self.page_cache
                        .insert(res.source_id, res.index, Arc::clone(&img), &pinned);
                    self.maybe_enqueue_decoded_thumb(res.source_id, res.index, img);
                    if res.index == self.current_index && self.enter_multipage_at_end {
                        self.align_entered_multipage_end();
                    }
                    if self.is_index_visible(res.index) {
                        self.sync_viewport_for_current();
                        self.update_animation_timer();
                        need_redraw = true;
                    }
                }
                Err(msg) => {
                    if res.index == self.current_index {
                        self.show_toast(format!("解碼失敗：{msg}"));
                    }
                }
            }
        }
        if need_redraw {
            self.invalidate();
        }
    }

    pub fn navigate_to(&mut self, index: usize, align: AlignOnOpen) {
        let Some(src) = &self.source else {
            return;
        };
        if src.is_empty() {
            return;
        }
        let clamped = index.min(src.len().saturating_sub(1));
        self.current_index = clamped;
        self.thumb_scroll_start = None;
        self.pending_align = align;
        self.anim_frame_idx = 0;
        self.multipage_idx = 0;
        self.enter_multipage_at_end = false;

        if self.view_mode == ViewMode::Strip
            && let Some((top, _)) = self.strip_layout.page_rect_y(clamped)
        {
            self.strip_scroll_y = top;
            self.reading.saved_strip_anchor = Some(StripScrollAnchor {
                page_index: clamped,
                page_offset_frac: 0.0,
            });
            self.reading.pending_strip_anchor = None;
        }
        self.record_current_reading_state();
        self.sync_viewport_for_current();
        self.update_animation_timer();
        self.request_current_window();
        if self.show_thumbs {
            self.schedule_visible_thumbnails();
        }
        self.invalidate();
    }

    pub fn navigate_delta(&mut self, delta: i32, align: AlignOnOpen) {
        if self.source.is_none() || delta == 0 {
            return;
        }
        if self.try_step_multipage(delta, align) {
            return;
        }
        let Some(src) = &self.source else {
            return;
        };
        let total = src.len();
        let next = step_page(
            self.view_mode,
            self.current_index,
            delta,
            total,
            self.config.files.loop_navigation,
            |i| self.page_dims.get(&i).copied(),
        );
        if next != self.current_index {
            self.navigate_to(next, align);
            if delta < 0 {
                self.enter_multipage_at_end = true;
                self.align_entered_multipage_end();
            }
            return;
        }
        if total == 1 && self.config.files.loop_navigation {
            self.wrap_single_multipage(delta, align);
        }
    }

    fn try_step_multipage(&mut self, delta: i32, align: AlignOnOpen) -> bool {
        let Some(img) = self.page_cache.get(self.source_id, self.current_index) else {
            return false;
        };
        if !img.is_multipage() {
            return false;
        }
        let count = img.frames.len();
        let next_sub = if delta > 0 && self.multipage_idx + 1 < count {
            Some(self.multipage_idx + 1)
        } else if delta < 0 && self.multipage_idx > 0 {
            Some(self.multipage_idx - 1)
        } else {
            None
        };
        let Some(sub) = next_sub else {
            return false;
        };
        self.multipage_idx = sub;
        self.pending_align = align;
        self.sync_viewport_for_current();
        self.invalidate();
        true
    }

    fn wrap_single_multipage(&mut self, delta: i32, align: AlignOnOpen) {
        let Some(img) = self.page_cache.get(self.source_id, self.current_index) else {
            return;
        };
        if !img.is_multipage() {
            return;
        }
        self.multipage_idx = if delta > 0 {
            0
        } else {
            img.frames.len().saturating_sub(1)
        };
        self.pending_align = align;
        self.sync_viewport_for_current();
        self.invalidate();
    }

    fn align_entered_multipage_end(&mut self) {
        let Some(img) = self.page_cache.get(self.source_id, self.current_index) else {
            return;
        };
        self.enter_multipage_at_end = false;
        if img.is_multipage() {
            self.multipage_idx = img.frames.len().saturating_sub(1);
            self.sync_viewport_for_current();
            self.invalidate();
        }
    }

    pub fn apply_viewport_action(&mut self, action: ViewportAction) {
        match action {
            ViewportAction::None => {}
            ViewportAction::Redraw => self.invalidate(),
            ViewportAction::NavigatePage { delta, align } => self.navigate_delta(delta, align),
            ViewportAction::JumpToPage { index, align } => self.navigate_to(index, align),
            ViewportAction::ToggleFullscreen => post_app_msg(self.hwnd, WM_APP_TOGGLE_FULLSCREEN),
            ViewportAction::CloseWindow => unsafe { PostQuitMessage(0) },
        }
    }
}

pub(super) fn post_app_msg(hwnd: HWND, msg: u32) {
    // SAFETY: Posting asynchronous custom app message avoids synchronous re-entrancy.
    let _ok = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0)) };
}

pub(super) fn post_sys_cmd(hwnd: HWND, cmd: u32) {
    // SAFETY: Posting `WM_SYSCOMMAND` lets Windows run native minimize/maximize/restore cleanly.
    let _ok = unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0)) };
}

fn make_decode_wake_cb(hwnd: HWND) -> Arc<dyn Fn() + Send + Sync> {
    let hwnd_raw = hwnd.0 as usize;
    Arc::new(move || {
        let h = HWND(hwnd_raw as *mut core::ffi::c_void);
        let _ok = unsafe { PostMessageW(Some(h), WM_APP_DECODE_READY, WPARAM(0), LPARAM(0)) };
    })
}

fn init_graphics_surface(
    hwnd: HWND,
    dpi: f32,
    cfg: &AppConfig,
) -> WinResult<(GraphicsContext, WindowSwapTarget, UiTextFormats, bool)> {
    let mut gfx = GraphicsContext::new()?;
    let hdr_active = cfg.performance.enable_hdr && gfx.is_hdr_supported_for_hwnd(hwnd);
    let target = WindowSwapTarget::create(&gfx, hwnd, dpi, hdr_active)?;
    gfx.sync_max_tile_size(&target.dc);
    let fmts = UiTextFormats::new(&gfx.dwrite_factory)?;
    Ok((gfx, target, fmts, hdr_active))
}

fn build_initial_caches(
    cfg: &AppConfig,
) -> (PageCache, GpuTextureCache, ThumbnailCache, ThumbGpuCache) {
    let budget = cfg.cache_budget_bytes();
    let gpu_budget = budget.min(512 * 1024 * 1024);
    (
        PageCache::new(budget),
        GpuTextureCache::new(16, gpu_budget),
        ThumbnailCache::new(
            DEFAULT_THUMB_CACHE_MAX_ENTRIES,
            DEFAULT_THUMB_CACHE_MAX_BYTES,
        ),
        ThumbGpuCache::new(DEFAULT_THUMB_GPU_MAX_ENTRIES, DEFAULT_THUMB_GPU_MAX_BYTES),
    )
}

fn build_initial_viewport(target: &WindowSwapTarget, cfg: &AppConfig) -> ViewportController {
    let mut vp = ViewportController::new(target.width_px as f32, target.height_px as f32);
    vp.set_stretch_small_images(cfg.view.stretch_small_images, 0);
    apply_default_zoom_preset(&mut vp, cfg, 0);
    vp
}

fn default_window_placement() -> WINDOWPLACEMENT {
    WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..WINDOWPLACEMENT::default()
    }
}

fn apply_default_zoom_preset(vp: &mut ViewportController, cfg: &AppConfig, now_ms: u64) {
    let preset = match cfg.view.default_zoom {
        DefaultZoomPreset::RememberLast => cfg.view.last_zoom_preset,
        other => other,
    };
    let mode = match preset {
        DefaultZoomPreset::FitWidth => ZoomMode::FitWidth,
        DefaultZoomPreset::FitHeight => ZoomMode::FitHeight,
        DefaultZoomPreset::Original100 => ZoomMode::Original100,
        DefaultZoomPreset::FitWindow | DefaultZoomPreset::RememberLast => ZoomMode::FitWindow,
    };
    vp.set_zoom_mode(mode, now_ms);
}

fn default_view_mode_from_cfg(cfg: &AppConfig) -> ViewMode {
    let cover_alone = cfg.view.double_page_cover_alone;
    match cfg.view.default_view_mode {
        DefaultViewPreset::Single => ViewMode::Single,
        DefaultViewPreset::DoubleRtl => ViewMode::DoubleRtl { cover_alone },
        DefaultViewPreset::DoubleLtr => ViewMode::DoubleLtr { cover_alone },
        DefaultViewPreset::Strip => ViewMode::Strip,
    }
}
