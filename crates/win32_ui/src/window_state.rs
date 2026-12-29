//! Main window state controller bridging `swiftview-core` with Direct2D rendering and UI overlay.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftview_core::cache::{PageCache, PreloadPool, PreloadWindow};
use swiftview_core::config::{AppConfig, DefaultZoomPreset};
use swiftview_core::decoder::{DecodeOptions, DecodedImage};
use swiftview_core::source::{ImageSource, open_source};
use swiftview_core::viewport::{
    AlignOnOpen, ContentRect, StripLayout, ViewMode, ViewportAction, ViewportController, ZoomMode,
    compute_spread, step_page,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongW, GetWindowPlacement, HWND_TOP, IsZoomed, KillTimer, PostMessageW,
    PostQuitMessage, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SWP_FRAMECHANGED, SWP_NOOWNERZORDER,
    SWP_NOZORDER, SetTimer, SetWindowLongW, SetWindowPos, ShowWindow, WINDOWPLACEMENT, WM_APP,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::Result as WinResult;

use crate::graphics::{GraphicsContext, WindowSwapTarget, is_device_lost};
use crate::menu::{
    MenuCommand, MenuSelection, copy_text_to_clipboard, move_to_recycle_bin, pick_folder,
    pick_open_file, reveal_in_explorer, show_bookmark_menu, show_context_menu, show_copy_to_menu,
    show_file_menu, show_group_menu, show_image_menu, show_zoom_menu,
};
use crate::overlay::{
    BOTTOM_REVEAL_ZONE_DIP, HitTarget, OverlayLayout, OverlayModel, TOP_REVEAL_ZONE_DIP,
};
use crate::renderer::{DrawImageParams, GpuTextureCache};
use crate::settings_win::{SettingsAction, SettingsWindow};
use crate::widgets::{UiPainter, UiTextFormats, rgba_u8};

pub const WM_APP_DECODE_READY: u32 = WM_APP + 1;
pub const TIMER_ANIMATION: usize = 1;
pub const TIMER_SLIDESHOW: usize = 2;
pub const TIMER_TOAST: usize = 3;

pub struct AppController {
    pub hwnd: HWND,
    pub gfx: GraphicsContext,
    pub target: WindowSwapTarget,
    pub fmts: UiTextFormats,
    pub gpu_cache: GpuTextureCache,
    pub config: AppConfig,
    pub page_cache: PageCache,
    pub preload_pool: Option<PreloadPool>,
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
    pub show_thumbs: bool,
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
    pub toast_text: Option<String>,
    pub toast_until: Option<Instant>,
    pub start_instant: Instant,
    pub last_layout: Option<OverlayLayout>,
    pub settings_win: Option<Box<SettingsWindow>>,
}

impl AppController {
    pub fn new(hwnd: HWND, dpi: f32) -> WinResult<Self> {
        let mut gfx = GraphicsContext::new()?;
        let config = AppConfig::load_or_default();
        let hdr_active = config.performance.enable_hdr && gfx.is_hdr_supported_for_hwnd(hwnd);
        let target = WindowSwapTarget::create(&gfx, hwnd, dpi, hdr_active)?;
        gfx.sync_max_tile_size(&target.dc);
        let fmts = UiTextFormats::new(&gfx.dwrite_factory)?;
        let page_cache = PageCache::new(config.cache_budget_bytes());
        let mut viewport = ViewportController::new(target.width_px as f32, target.height_px as f32);
        apply_default_zoom_preset(&mut viewport, &config, 0);

        Ok(Self {
            hwnd,
            gfx,
            target,
            fmts,
            gpu_cache: GpuTextureCache::new(16),
            config,
            page_cache,
            preload_pool: None,
            viewport,
            source: None,
            source_id: 0,
            current_index: 0,
            view_mode: ViewMode::Single,
            strip_layout: StripLayout::new(0, 900.0, 8.0),
            strip_scroll_y: 0.0,
            page_dims: HashMap::new(),
            pending_align: AlignOnOpen::Top,
            anim_frame_idx: 0,
            show_thumbs: false,
            show_exif: false,
            slideshow_active: false,
            is_fullscreen: false,
            saved_placement: WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..WINDOWPLACEMENT::default()
            },
            saved_style: WS_OVERLAPPEDWINDOW.0,
            hdr_active,
            cursor_dip: (-100.0, -100.0),
            hovered: HitTarget::None,
            scrubbing: false,
            rmb_down: false,
            rmb_used_for_zoom: false,
            toast_text: None,
            toast_until: None,
            start_instant: Instant::now(),
            last_layout: None,
            settings_win: None,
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

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast_text = Some(msg.into());
        self.toast_until = Some(Instant::now() + Duration::from_millis(2400));
        // SAFETY: Setting one-shot toast expiration timer on UI thread.
        unsafe {
            let _t = SetTimer(Some(self.hwnd), TIMER_TOAST, 2500, None);
        }
        self.invalidate();
    }

    pub fn open_path(&mut self, path: &Path) {
        match open_source(path, self.config.files.enable_archives) {
            Ok((boxed_src, focus_idx)) => {
                if boxed_src.is_empty() {
                    self.show_toast("資料夾或壓縮檔內沒有支援的圖片");
                    return;
                }
                let prev_id = self.source_id;
                self.source_id = self.source_id.saturating_add(1);
                self.page_cache.remove_source(prev_id);
                self.gpu_cache.remove_source(prev_id);
                self.page_dims.clear();

                let total = boxed_src.len();
                let arc_src: Arc<dyn ImageSource> = Arc::from(boxed_src);
                self.source = Some(arc_src);
                self.current_index = focus_idx.min(total.saturating_sub(1));
                self.strip_layout =
                    StripLayout::new(total, (self.target.width_px as f32).min(1100.0), 8.0);
                self.strip_scroll_y = 0.0;
                self.pending_align = AlignOnOpen::Top;
                self.anim_frame_idx = 0;

                self.config.push_recent(&path.to_string_lossy());
                let _saved = self.config.save_default();

                self.request_current_window();
                self.invalidate();
            }
            Err(err) => {
                self.show_toast(format!("無法開啟：{err}"));
            }
        }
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
                    let w = img.width();
                    let h = img.height();
                    self.page_dims.insert(res.index, (w, h));
                    let delta =
                        self.strip_layout
                            .update_page_dims(res.index, w, h, self.strip_scroll_y);
                    self.strip_scroll_y = (self.strip_scroll_y + delta).max(0.0);

                    self.page_cache
                        .insert(res.source_id, res.index, img, &pinned);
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
        self.pending_align = align;
        self.anim_frame_idx = 0;

        if self.view_mode == ViewMode::Strip
            && let Some((top, _)) = self.strip_layout.page_rect_y(clamped)
        {
            self.strip_scroll_y = top;
        }

        self.sync_viewport_for_current();
        self.update_animation_timer();
        self.request_current_window();
        self.invalidate();
    }

    pub fn navigate_delta(&mut self, delta: i32, align: AlignOnOpen) {
        let Some(src) = &self.source else {
            return;
        };
        let next = step_page(
            self.view_mode,
            self.current_index,
            delta,
            src.len(),
            self.config.files.loop_navigation,
            |i| self.page_dims.get(&i).copied(),
        );
        if next != self.current_index {
            self.navigate_to(next, align);
        }
    }

    pub fn apply_viewport_action(&mut self, action: ViewportAction) {
        match action {
            ViewportAction::None => {}
            ViewportAction::Redraw => self.invalidate(),
            ViewportAction::NavigatePage { delta, align } => self.navigate_delta(delta, align),
            ViewportAction::JumpToPage { index, align } => self.navigate_to(index, align),
            ViewportAction::ToggleFullscreen => self.toggle_fullscreen(),
        }
    }

    pub fn toggle_fullscreen(&mut self) {
        self.is_fullscreen = !self.is_fullscreen;
        // SAFETY: Toggling borderless fullscreen style and monitor bounds on main HWND.
        unsafe {
            if self.is_fullscreen {
                self.saved_style = GetWindowLongW(self.hwnd, GWL_STYLE) as u32;
                let _p = GetWindowPlacement(self.hwnd, &mut self.saved_placement);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..MONITORINFO::default()
                };
                let mon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
                let _m = GetMonitorInfoW(mon, &mut mi);
                let rc = mi.rcMonitor;
                let _s = SetWindowLongW(
                    self.hwnd,
                    GWL_STYLE,
                    (self.saved_style & !WS_OVERLAPPEDWINDOW.0) as i32,
                );
                let _pos = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOP),
                    rc.left,
                    rc.top,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            } else {
                let _s = SetWindowLongW(self.hwnd, GWL_STYLE, self.saved_style as i32);
                let rc = self.saved_placement.rcNormalPosition;
                let _pos = SetWindowPos(
                    self.hwnd,
                    None,
                    rc.left,
                    rc.top,
                    (rc.right - rc.left).max(640),
                    (rc.bottom - rc.top).max(480),
                    SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            }
        }
        self.invalidate();
    }

    pub fn toggle_hdr(&mut self) {
        let want_hdr = !self.config.performance.enable_hdr;
        self.config.performance.enable_hdr = want_hdr;
        self.apply_hdr_preference();
        let _saved = self.config.save_default();
        self.invalidate();
    }

    pub fn apply_hdr_preference(&mut self) {
        let want_hdr = self.config.performance.enable_hdr;
        let supported = self.gfx.is_hdr_supported_for_hwnd(self.hwnd);
        let next_hdr = want_hdr && supported;
        if want_hdr && !supported {
            self.show_toast("目前顯示器未啟用 HDR，維持精準 SDR 輸出");
        }
        if next_hdr != self.hdr_active {
            self.hdr_active = next_hdr;
            let dpi = self.target.dpi;
            self.gpu_cache.clear();
            self.page_cache.clear();
            if let Ok(new_target) =
                WindowSwapTarget::create(&self.gfx, self.hwnd, dpi, self.hdr_active)
            {
                self.target = new_target;
                self.request_current_window();
            }
        }
    }

    pub fn toggle_settings_window(&mut self) -> Option<HWND> {
        if let Some(win) = self.settings_win.take() {
            return Some(win.release_target_for_close(&self.gfx));
        }
        if let Ok(win) = SettingsWindow::open(self.hwnd, &self.gfx, &self.config, &self.fmts) {
            self.settings_win = Some(win);
        }
        None
    }

    pub fn on_settings_config_changed(&mut self) {
        let pinned = self.pinned_keys();
        self.page_cache
            .set_budget_bytes(self.config.cache_budget_bytes(), &pinned);
        self.apply_hdr_preference();
        if let ViewMode::DoubleRtl { .. } | ViewMode::DoubleLtr { .. } = self.view_mode {
            let cover = self.config.view.double_page_cover_alone;
            self.view_mode = if self.config.view.double_page_rtl {
                ViewMode::DoubleRtl { cover_alone: cover }
            } else {
                ViewMode::DoubleLtr { cover_alone: cover }
            };
        }
        let _saved = self.config.save_default();
        self.invalidate();
    }

    pub fn handle_settings_click(&mut self, x_px: f32, y_px: f32) {
        let mut changed = false;
        if let Some(win) = &mut self.settings_win {
            let action = win.on_click(x_px, y_px, &mut self.config);
            changed = action == SettingsAction::ConfigChanged;
            win.paint(&self.config, &self.fmts);
        }
        if changed {
            self.on_settings_config_changed();
        }
    }

    pub fn on_timer(&mut self, timer_id: usize) {
        match timer_id {
            TIMER_TOAST => {
                if self.toast_until.is_some_and(|t| Instant::now() >= t) {
                    self.toast_text = None;
                    self.toast_until = None;
                    // SAFETY: Killing completed one-shot toast timer.
                    let _k = unsafe { KillTimer(Some(self.hwnd), TIMER_TOAST) };
                    self.invalidate();
                }
            }
            TIMER_SLIDESHOW if self.slideshow_active => {
                self.navigate_delta(1, AlignOnOpen::Top);
            }
            TIMER_ANIMATION => {
                if let Some(img) = self.page_cache.get(self.source_id, self.current_index)
                    && img.is_animated()
                {
                    self.anim_frame_idx = (self.anim_frame_idx + 1) % img.frames.len();
                    let delay = img
                        .frames
                        .get(self.anim_frame_idx)
                        .map_or(100, |f| f.delay_ms.max(16));
                    // SAFETY: Rescheduling animation timer for next frame delay.
                    let _t = unsafe { SetTimer(Some(self.hwnd), TIMER_ANIMATION, delay, None) };
                    self.invalidate();
                } else {
                    // SAFETY: Stopping animation timer when image is no longer animated.
                    let _k = unsafe { KillTimer(Some(self.hwnd), TIMER_ANIMATION) };
                }
            }
            _ => {}
        }
    }

    pub fn handle_hit_click(&mut self, hit: HitTarget, x_dip: f32) {
        match hit {
            HitTarget::WinFullscreen
            | HitTarget::WinMinimize
            | HitTarget::WinMaximize
            | HitTarget::WinClose => self.handle_chrome_click(hit),
            HitTarget::TopFile
            | HitTarget::TopBookmark
            | HitTarget::TopGroup
            | HitTarget::TopZoom
            | HitTarget::TopHdr
            | HitTarget::TopImage
            | HitTarget::TopSlideshow
            | HitTarget::TopCopyTo
            | HitTarget::TopPin => self.handle_topbar_click(hit),
            HitTarget::PillOpen
            | HitTarget::PillThumbs
            | HitTarget::PillZoomOut
            | HitTarget::PillZoomToggle
            | HitTarget::PillZoomIn
            | HitTarget::PillRotateCw
            | HitTarget::PillPrev
            | HitTarget::PillNext
            | HitTarget::PillScrubBar
            | HitTarget::PillPin
            | HitTarget::ThumbItem(_) => self.handle_pill_click(hit, x_dip),
            HitTarget::None | HitTarget::TitleDrag => {}
        }
    }

    fn handle_chrome_click(&mut self, hit: HitTarget) {
        match hit {
            HitTarget::WinFullscreen => self.toggle_fullscreen(),
            HitTarget::WinMinimize => {
                // SAFETY: Minimizing main window.
                let _s = unsafe { ShowWindow(self.hwnd, SW_MINIMIZE) };
            }
            HitTarget::WinMaximize => {
                // SAFETY: Toggling maximize/restore on main window.
                unsafe {
                    let zoomed = IsZoomed(self.hwnd).as_bool();
                    let _s = ShowWindow(self.hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
                }
            }
            HitTarget::WinClose => {
                // SAFETY: Exiting cleanly on close button click.
                unsafe { PostQuitMessage(0) };
            }
            _ => {}
        }
    }

    fn handle_topbar_click(&mut self, hit: HitTarget) {
        match hit {
            HitTarget::TopFile => {
                if let Some(sel) = show_file_menu(self.hwnd, &self.config) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopBookmark => {
                let key = self.current_bookmark_key();
                let is_bm = key.as_deref().is_some_and(|k| self.config.is_bookmarked(k));
                if let Some(sel) = show_bookmark_menu(self.hwnd, &self.config, is_bm) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopGroup => {
                if let Some(sel) = show_group_menu(self.hwnd, self.view_mode) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopZoom => {
                if let Some(sel) = show_zoom_menu(self.hwnd, self.viewport.is_zoom_locked()) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopHdr => self.toggle_hdr(),
            HitTarget::TopImage => {
                if let Some(sel) = show_image_menu(self.hwnd, self.show_exif) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopSlideshow => self.toggle_slideshow(),
            HitTarget::TopCopyTo => {
                if let Some(sel) = show_copy_to_menu(self.hwnd, &self.config) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopPin => {
                self.config.view.pin_top_bar = !self.config.view.pin_top_bar;
                let _s = self.config.save_default();
                self.invalidate();
            }
            _ => {}
        }
    }

    fn handle_pill_click(&mut self, hit: HitTarget, x_dip: f32) {
        let now = self.now_ms();
        match hit {
            HitTarget::PillOpen => {
                if let Some(path) = pick_open_file(self.hwnd) {
                    self.open_path(&path);
                }
            }
            HitTarget::PillThumbs => {
                self.show_thumbs = !self.show_thumbs;
                self.invalidate();
            }
            HitTarget::PillZoomOut => {
                let a = self.viewport.zoom_step_center(false);
                self.apply_viewport_action(a);
            }
            HitTarget::PillZoomToggle => {
                let next = if matches!(self.viewport.zoom_mode(), ZoomMode::Original100) {
                    ZoomMode::FitWindow
                } else {
                    ZoomMode::Original100
                };
                self.viewport.set_zoom_mode(next, now);
                self.invalidate();
            }
            HitTarget::PillZoomIn => {
                let a = self.viewport.zoom_step_center(true);
                self.apply_viewport_action(a);
            }
            HitTarget::PillRotateCw => {
                self.viewport.rotate_cw(now);
                self.invalidate();
            }
            HitTarget::PillPrev => self.navigate_delta(-1, AlignOnOpen::Top),
            HitTarget::PillNext => self.navigate_delta(1, AlignOnOpen::Top),
            HitTarget::PillScrubBar => {
                self.scrubbing = true;
                self.scrub_to_x(x_dip);
            }
            HitTarget::PillPin => {
                self.config.view.pin_bottom_bar = !self.config.view.pin_bottom_bar;
                let _s = self.config.save_default();
                self.invalidate();
            }
            HitTarget::ThumbItem(idx) => self.navigate_to(idx, AlignOnOpen::Top),
            _ => {}
        }
    }

    pub fn scrub_to_x(&mut self, x_dip: f32) {
        let Some(src) = &self.source else {
            return;
        };
        let Some(layout) = &self.last_layout else {
            return;
        };
        let target_idx = layout.scrub_page_at(x_dip, src.len());
        if target_idx != self.current_index {
            self.navigate_to(target_idx, AlignOnOpen::Top);
        }
    }

    pub fn show_right_click_menu(&mut self) {
        let has_fs = self
            .source
            .as_ref()
            .and_then(|s| s.fs_path_for_entry(self.current_index))
            .is_some();
        if let Some(sel) = show_context_menu(
            self.hwnd,
            self.view_mode,
            self.viewport.is_zoom_locked(),
            has_fs,
        ) {
            self.handle_menu_selection(sel);
        }
    }

    pub fn handle_menu_selection(&mut self, sel: MenuSelection) {
        match sel {
            MenuSelection::OpenRecent(idx) => {
                if let Some(p) = self.config.files.recent_files.get(idx).cloned() {
                    self.open_path(Path::new(&p));
                }
            }
            MenuSelection::CopyToFolder(idx) => self.copy_current_to_folder(idx),
            MenuSelection::OpenBookmark(idx) => {
                if idx == 999 {
                    if let Some(key) = self.current_bookmark_key() {
                        let added = self.config.toggle_bookmark(&key);
                        let _s = self.config.save_default();
                        self.show_toast(if added {
                            "已加入書籤"
                        } else {
                            "已移除書籤"
                        });
                    }
                } else if let Some(p) = self.config.view.bookmarks.get(idx).cloned() {
                    self.open_path(Path::new(&p));
                }
            }
            MenuSelection::Command(cmd) => self.handle_menu_command(cmd),
        }
    }

    fn handle_menu_command(&mut self, cmd: MenuCommand) {
        match cmd {
            MenuCommand::ViewSingle
            | MenuCommand::ViewDoubleRtl
            | MenuCommand::ViewDoubleLtr
            | MenuCommand::ViewStrip
            | MenuCommand::ZoomFitWindow
            | MenuCommand::ZoomFitWidth
            | MenuCommand::ZoomOriginal100
            | MenuCommand::ZoomToggleLock => self.handle_view_zoom_cmd(cmd),
            _ => self.handle_file_image_cmd(cmd),
        }
    }

    fn handle_view_zoom_cmd(&mut self, cmd: MenuCommand) {
        let now = self.now_ms();
        match cmd {
            MenuCommand::ViewSingle => self.set_view_mode(ViewMode::Single),
            MenuCommand::ViewDoubleRtl => self.set_view_mode(ViewMode::DoubleRtl {
                cover_alone: self.config.view.double_page_cover_alone,
            }),
            MenuCommand::ViewDoubleLtr => self.set_view_mode(ViewMode::DoubleLtr {
                cover_alone: self.config.view.double_page_cover_alone,
            }),
            MenuCommand::ViewStrip => self.set_view_mode(ViewMode::Strip),
            MenuCommand::ZoomFitWindow => {
                self.viewport.set_zoom_mode(ZoomMode::FitWindow, now);
                self.invalidate();
            }
            MenuCommand::ZoomFitWidth => {
                self.viewport.set_zoom_mode(ZoomMode::FitWidth, now);
                self.invalidate();
            }
            MenuCommand::ZoomOriginal100 => {
                self.viewport.set_zoom_mode(ZoomMode::Original100, now);
                self.invalidate();
            }
            MenuCommand::ZoomToggleLock => {
                let locked = !self.viewport.is_zoom_locked();
                self.viewport.set_zoom_locked(locked);
                self.show_toast(if locked {
                    "已鎖定縮放"
                } else {
                    "已解除縮放鎖定"
                });
            }
            _ => {}
        }
    }

    fn handle_file_image_cmd(&mut self, cmd: MenuCommand) {
        let now = self.now_ms();
        match cmd {
            MenuCommand::OpenFile => {
                if let Some(p) = pick_open_file(self.hwnd) {
                    self.open_path(&p);
                }
            }
            MenuCommand::OpenFolder => {
                if let Some(dir) = pick_folder(self.hwnd) {
                    self.open_path(&dir);
                }
            }
            MenuCommand::OpenSettings => {
                if let Some(h) = self.toggle_settings_window() {
                    // SAFETY: Destroying settings window cleanly; WM_DESTROY checks try_borrow_mut.
                    let _d = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(h) };
                }
            }
            MenuCommand::ExitApp => unsafe { PostQuitMessage(0) },
            MenuCommand::RotateCw => {
                self.viewport.rotate_cw(now);
                self.invalidate();
            }
            MenuCommand::RotateCcw => {
                self.viewport.rotate_ccw(now);
                self.invalidate();
            }
            MenuCommand::FlipH => {
                self.viewport.toggle_flip_horizontal();
                self.invalidate();
            }
            MenuCommand::FlipV => {
                self.viewport.toggle_flip_vertical();
                self.invalidate();
            }
            MenuCommand::ToggleExif => {
                self.show_exif = !self.show_exif;
                self.invalidate();
            }
            MenuCommand::RevealInExplorer => self.reveal_current_in_explorer(),
            MenuCommand::CopyPath => {
                if let Some(p) = self.current_bookmark_key() {
                    let _ok = copy_text_to_clipboard(self.hwnd, &p);
                    self.show_toast("已複製檔案路徑");
                }
            }
            MenuCommand::MoveToRecycleBin => self.delete_current_to_recycle_bin(),
            MenuCommand::ToggleSlideshow => self.toggle_slideshow(),
            MenuCommand::AddCopyFolder => {
                if let Some(folder) = pick_folder(self.hwnd) {
                    let s = folder.to_string_lossy().into_owned();
                    if !self.config.files.copy_to_folders.contains(&s) {
                        self.config.files.copy_to_folders.push(s);
                        let _saved = self.config.save_default();
                        self.show_toast("已新增快捷複製資料夾");
                    }
                }
            }
            _ => {}
        }
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.view_mode = mode;
        if mode == ViewMode::Strip
            && let Some((top, _)) = self.strip_layout.page_rect_y(self.current_index)
        {
            self.strip_scroll_y = top;
        }
        self.sync_viewport_for_current();
        self.request_current_window();
        self.invalidate();
    }

    pub fn toggle_slideshow(&mut self) {
        self.slideshow_active = !self.slideshow_active;
        // SAFETY: Starting or stopping slideshow timer cleanly.
        unsafe {
            if self.slideshow_active {
                let _t = SetTimer(
                    Some(self.hwnd),
                    TIMER_SLIDESHOW,
                    self.config.files.slideshow_interval_ms,
                    None,
                );
                self.show_toast("已開始幻燈放映");
            } else {
                let _k = KillTimer(Some(self.hwnd), TIMER_SLIDESHOW);
                self.show_toast("已停止幻燈放映");
            }
        }
    }

    pub fn delete_current_to_recycle_bin(&mut self) {
        let Some(src) = &self.source else {
            return;
        };
        let Some(path) = src.fs_path_for_entry(self.current_index) else {
            self.show_toast("壓縮檔內圖片不可直接刪除");
            return;
        };
        let parent = path.parent().map(Path::to_path_buf);
        let prev_idx = self.current_index;
        match move_to_recycle_bin(&path) {
            Ok(()) => {
                self.show_toast("已安全移至資源回收筒");
                if let Some(dir) = parent {
                    self.open_path(&dir);
                    if let Some(s) = &self.source
                        && !s.is_empty()
                    {
                        self.navigate_to(prev_idx.min(s.len().saturating_sub(1)), AlignOnOpen::Top);
                    }
                }
            }
            Err(e) => self.show_toast(format!("移至資源回收筒失敗：{e}")),
        }
    }

    fn copy_current_to_folder(&mut self, folder_idx: usize) {
        let Some(dest_dir) = self.config.files.copy_to_folders.get(folder_idx).cloned() else {
            return;
        };
        let Some(src) = &self.source else {
            return;
        };
        let Some(entry) = src.entries().get(self.current_index) else {
            return;
        };
        let dest = PathBuf::from(&dest_dir).join(&entry.display_name);
        let res = if let Some(fs_path) = src.fs_path_for_entry(self.current_index) {
            std::fs::copy(fs_path, &dest).map(|_| ())
        } else {
            src.read_bytes(self.current_index)
                .map_err(|e| std::io::Error::other(e.to_string()))
                .and_then(|bytes| std::fs::write(&dest, bytes))
        };
        match res {
            Ok(()) => self.show_toast(format!("已複製至 {dest_dir}")),
            Err(e) => self.show_toast(format!("複製失敗：{e}")),
        }
    }

    fn reveal_current_in_explorer(&self) {
        let Some(src) = &self.source else {
            return;
        };
        let path = src
            .fs_path_for_entry(self.current_index)
            .unwrap_or_else(|| src.container_path().to_path_buf());
        reveal_in_explorer(&path);
    }

    pub fn paint(&mut self) {
        let (w_dip, h_dip) = self.target.size_dip();
        let model = self.build_overlay_model(h_dip);
        let layout = OverlayLayout::compute(w_dip, h_dip, &model, &self.config);

        let [r, g, b] = self.config.view.canvas_bg_rgb;
        let bg = rgba_u8(r, g, b, 255);

        // SAFETY: Direct2D frame bracket on main window DeviceContext.
        unsafe {
            self.target.dc.BeginDraw();
            self.target.dc.Clear(Some(&bg));
        }

        if self.source.is_some() {
            self.draw_active_content();
        } else if let Ok(p) = UiPainter::new(&self.target.dc) {
            p.draw_empty_canvas_emblem(w_dip * 0.5, h_dip * 0.5, &self.fmts.normal_center);
        }

        if let Ok(painter) = UiPainter::new(&self.target.dc) {
            layout.draw(&painter, &self.fmts, &model);
        }
        self.last_layout = Some(layout);

        // SAFETY: Ending Direct2D frame and checking for device loss (`D2DERR_RECREATE_TARGET`).
        let end_res = unsafe { self.target.dc.EndDraw(None, None) };
        let pres_res = self.target.present();

        if let Err(err) = end_res.and(pres_res)
            && is_device_lost(&err)
        {
            self.handle_device_lost();
        }
    }

    fn draw_active_content(&mut self) {
        if self.view_mode == ViewMode::Strip {
            self.draw_strip_content();
            return;
        }
        let Some(src) = &self.source else {
            return;
        };
        let Some(spread) = compute_spread(self.view_mode, self.current_index, src.len(), |i| {
            self.page_dims.get(&i).copied()
        }) else {
            return;
        };

        let left_img = self.page_cache.get(self.source_id, spread.left);
        let right_img = spread
            .right
            .and_then(|r_idx| self.page_cache.get(self.source_id, r_idx));

        let rect = self.viewport.content_rect();
        let params = DrawPageParams {
            vp_px: (self.target.width_px as f32, self.target.height_px as f32),
            dpi: self.target.dpi,
            rot: self.viewport.rotation(),
            flip: self.viewport.flip(),
            hq: self.config.performance.high_quality_scaling,
        };

        match (left_img, right_img) {
            (Some(l_img), Some(r_img)) => {
                let lw = l_img.width() as f32;
                let rw = r_img.width() as f32;
                let total_w = (lw + rw).max(1.0);
                let split_w = rect.width * (lw / total_w);
                let left_rect = ContentRect {
                    x: rect.x,
                    y: rect.y,
                    width: split_w,
                    height: rect.height,
                };
                let right_rect = ContentRect {
                    x: rect.x + split_w,
                    y: rect.y,
                    width: rect.width - split_w,
                    height: rect.height,
                };
                self.draw_single_page(spread.left, &l_img, left_rect, params);
                if let Some(r_idx) = spread.right {
                    self.draw_single_page(r_idx, &r_img, right_rect, params);
                }
            }
            (Some(l_img), None) => {
                self.draw_single_page(spread.left, &l_img, rect, params);
            }
            (None, Some(r_img)) => {
                if let Some(r_idx) = spread.right {
                    self.draw_single_page(r_idx, &r_img, rect, params);
                }
            }
            (None, None) => {}
        }
    }

    fn draw_strip_content(&mut self) {
        let vp_w = self.target.width_px as f32;
        let vp_h = self.target.height_px as f32;
        let Some(range) = self
            .strip_layout
            .visible_range(self.strip_scroll_y, vp_h, 1)
        else {
            return;
        };
        let strip_w = vp_w.min(1100.0);
        let x = (vp_w - strip_w) * 0.5;
        let params = DrawPageParams {
            vp_px: (vp_w, vp_h),
            dpi: self.target.dpi,
            rot: swiftview_core::viewport::Rotation::Deg0,
            flip: swiftview_core::viewport::FlipState::default(),
            hq: self.config.performance.high_quality_scaling,
        };

        for idx in range {
            let Some((top, h)) = self.strip_layout.page_rect_y(idx) else {
                continue;
            };
            let screen_y = top - self.strip_scroll_y;
            if screen_y + h < 0.0 || screen_y > vp_h {
                continue;
            }
            if let Some(img) = self.page_cache.get(self.source_id, idx) {
                let rect = ContentRect {
                    x,
                    y: screen_y,
                    width: strip_w,
                    height: h,
                };
                self.draw_single_page(idx, &img, rect, params);
            }
        }
    }

    fn draw_single_page(
        &mut self,
        page_idx: usize,
        img: &DecodedImage,
        dest: ContentRect,
        params: DrawPageParams,
    ) {
        let frame_idx = if page_idx == self.current_index && img.is_animated() {
            self.anim_frame_idx % img.frames.len()
        } else {
            0
        };
        let Some(frame) = img.frames.get(frame_idx) else {
            return;
        };
        if let Ok(gpu_img) = self.gpu_cache.get_or_upload(
            (self.source_id, page_idx, frame_idx),
            &self.target.dc,
            frame,
            self.gfx.max_tile_size,
        ) {
            let gpu_bytes = gpu_img.gpu_bytes;
            gpu_img.draw(
                &self.target.dc,
                DrawImageParams {
                    dest_px: dest,
                    viewport_px: params.vp_px,
                    dpi: params.dpi,
                    rotation: params.rot,
                    flip: params.flip,
                    high_quality: params.hq,
                },
            );
            let pinned = self.pinned_keys();
            self.page_cache
                .set_gpu_bytes(self.source_id, page_idx, gpu_bytes, &pinned);
        }
    }

    pub fn handle_device_lost(&mut self) {
        self.gpu_cache.clear();
        if self.gfx.recreate_device().is_err() {
            return;
        }
        let dpi = self.target.dpi;
        if let Ok(t) = WindowSwapTarget::create(&self.gfx, self.hwnd, dpi, self.hdr_active) {
            self.target = t;
        }
        if let Some(win) = &mut self.settings_win {
            let _ok = win.rebuild_target(&self.gfx);
        }
        self.invalidate();
    }

    fn sync_viewport_for_current(&mut self) {
        let Some(src) = &self.source else {
            return;
        };
        let Some(spread) = compute_spread(self.view_mode, self.current_index, src.len(), |i| {
            self.page_dims.get(&i).copied()
        }) else {
            return;
        };
        let dims = match spread.right {
            Some(r) => match (self.page_dims.get(&spread.left), self.page_dims.get(&r)) {
                (Some(&(lw, lh)), Some(&(rw, rh))) => Some(((lw + rw) as f32, lh.max(rh) as f32)),
                (Some(&(lw, lh)), None) => Some((lw as f32, lh as f32)),
                _ => None,
            },
            None => self
                .page_dims
                .get(&spread.left)
                .map(|&(w, h)| (w as f32, h as f32)),
        };
        if let Some((w, h)) = dims {
            let now = self.now_ms();
            self.viewport.set_content(w, h, self.pending_align, now);
        }
    }

    fn update_animation_timer(&self) {
        // SAFETY: Enabling animation timer ONLY when current page has multiple frames.
        unsafe {
            let _k = KillTimer(Some(self.hwnd), TIMER_ANIMATION);
        }
        if let Some(src) = &self.source
            && self.current_index < src.len()
            && self.page_cache.contains(self.source_id, self.current_index)
        {
            // Delay is scheduled upon next paint/tick when animated.
            // SAFETY: Lightweight initial tick check for animated images.
            let _t = unsafe { SetTimer(Some(self.hwnd), TIMER_ANIMATION, 60, None) };
        }
    }

    fn is_index_visible(&self, idx: usize) -> bool {
        if idx == self.current_index {
            return true;
        }
        if self.view_mode == ViewMode::Strip {
            return true;
        }
        let Some(src) = &self.source else {
            return false;
        };
        compute_spread(self.view_mode, self.current_index, src.len(), |i| {
            self.page_dims.get(&i).copied()
        })
        .is_some_and(|s| s.left == idx || s.right == Some(idx))
    }

    fn pinned_keys(&self) -> Vec<(u64, usize)> {
        let mut keys = vec![(self.source_id, self.current_index)];
        if let Some(src) = &self.source
            && let Some(s) = compute_spread(self.view_mode, self.current_index, src.len(), |i| {
                self.page_dims.get(&i).copied()
            })
        {
            if let Some(r) = s.right {
                keys.push((self.source_id, r));
            }
            if !keys.contains(&(self.source_id, s.left)) {
                keys.push((self.source_id, s.left));
            }
        }
        keys
    }

    fn decode_options(&self) -> DecodeOptions {
        DecodeOptions {
            enable_icc: self.config.performance.enable_icc,
            request_hdr: self.hdr_active,
        }
    }

    fn current_bookmark_key(&self) -> Option<String> {
        let src = self.source.as_ref()?;
        if let Some(p) = src.fs_path_for_entry(self.current_index) {
            return Some(p.to_string_lossy().into_owned());
        }
        Some(src.container_path().to_string_lossy().into_owned())
    }

    fn build_overlay_model(&mut self, h_dip: f32) -> OverlayModel {
        // SAFETY: Standard Win32 maximized state query.
        let is_maximized = unsafe { IsZoomed(self.hwnd).as_bool() };
        let total = self.source.as_ref().map_or(0, |s| s.len());
        let title_text = self.build_title_text(total);
        let exif_lines = self.build_exif_lines();

        let top_visible = self.config.view.pin_top_bar || self.cursor_dip.1 <= TOP_REVEAL_ZONE_DIP;
        let bottom_visible = self.config.view.pin_bottom_bar
            || self.show_thumbs
            || self.scrubbing
            || self.cursor_dip.1 >= (h_dip - BOTTOM_REVEAL_ZONE_DIP);

        let scrub_hover_page = if (self.hovered == HitTarget::PillScrubBar || self.scrubbing)
            && total > 0
            && let Some(layout) = &self.last_layout
        {
            Some((
                layout.scrub_page_at(self.cursor_dip.0, total),
                self.cursor_dip.0,
            ))
        } else {
            None
        };

        let thumb_names = if self.show_thumbs
            && let Some(src) = &self.source
        {
            let start = self.current_index.saturating_sub(12);
            let end = (self.current_index + 16).min(src.len());
            (start..end)
                .filter_map(|i| src.entries().get(i).map(|e| (i, e.display_name.clone())))
                .collect()
        } else {
            Vec::new()
        };

        let bookmarked = self
            .current_bookmark_key()
            .as_deref()
            .is_some_and(|k| self.config.is_bookmarked(k));

        OverlayModel {
            title_text,
            is_maximized,
            is_fullscreen: self.is_fullscreen,
            has_image: self.source.is_some(),
            page_index: self.current_index,
            total_pages: total,
            view_mode: self.view_mode,
            hdr_active: self.hdr_active,
            bookmarked,
            slideshow_active: self.slideshow_active,
            show_thumbs: self.show_thumbs,
            show_exif: self.show_exif,
            exif_lines,
            toast_text: self.toast_text.clone(),
            top_visible,
            bottom_visible,
            hovered: self.hovered,
            scrub_hover_page,
            thumb_names,
        }
    }

    fn build_title_text(&self, total: usize) -> String {
        let Some(src) = &self.source else {
            return "SwiftView".to_owned();
        };
        let Some(entry) = src.entries().get(self.current_index) else {
            return "SwiftView".to_owned();
        };
        let dims = self
            .page_dims
            .get(&self.current_index)
            .map_or_else(|| "...".to_owned(), |(w, h)| format!("{w}×{h}"));
        let pct = (self.viewport.zoom() * 100.0).round() as u32;
        format!(
            "{} [{}/{}] ({}) - {}%",
            entry.display_name,
            self.current_index + 1,
            total,
            dims,
            pct
        )
    }

    fn build_exif_lines(&mut self) -> Vec<String> {
        if !self.show_exif {
            return Vec::new();
        }
        let Some(src) = &self.source else {
            return Vec::new();
        };
        let Some(entry) = src.entries().get(self.current_index) else {
            return Vec::new();
        };
        let mut lines = vec![
            format!("檔案：{}", entry.display_name),
            format!("大小：{:.1} KB", entry.byte_size as f64 / 1024.0),
        ];
        if let Some(img) = self.page_cache.get(self.source_id, self.current_index) {
            lines.push(format!(
                "解析度：{} × {} px  ({}%)",
                img.width(),
                img.height(),
                (self.viewport.zoom() * 100.0).round() as u32
            ));
            lines.push(format!(
                "解碼器：{}  |  ICC：{}  |  輸出：{}",
                img.decoder_name,
                if img.has_icc {
                    "已套用"
                } else {
                    "無/停用"
                },
                if self.hdr_active {
                    "HDR (RGBA16F)"
                } else {
                    "SDR (BGRA8)"
                }
            ));
            lines.extend(img.exif.display_lines());
        }
        lines
    }
}

#[derive(Debug, Clone, Copy)]
struct DrawPageParams {
    vp_px: (f32, f32),
    dpi: f32,
    rot: swiftview_core::viewport::Rotation,
    flip: swiftview_core::viewport::FlipState,
    hq: bool,
}

fn make_decode_wake_cb(hwnd: HWND) -> Arc<dyn Fn() + Send + Sync> {
    let hwnd_raw = hwnd.0 as usize;
    Arc::new(move || {
        let h = HWND(hwnd_raw as *mut core::ffi::c_void);
        // SAFETY: `PostMessageW` is thread-safe and wakes `GetMessageW` on the UI thread.
        let _ok = unsafe {
            PostMessageW(
                Some(h),
                WM_APP_DECODE_READY,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            )
        };
    })
}

fn apply_default_zoom_preset(vp: &mut ViewportController, cfg: &AppConfig, now_ms: u64) {
    let preset = match cfg.view.default_zoom {
        DefaultZoomPreset::RememberLast => cfg.view.last_zoom_preset,
        other => other,
    };
    let mode = match preset {
        DefaultZoomPreset::FitWidth => ZoomMode::FitWidth,
        DefaultZoomPreset::Original100 => ZoomMode::Original100,
        DefaultZoomPreset::FitWindow | DefaultZoomPreset::RememberLast => ZoomMode::FitWindow,
    };
    vp.set_zoom_mode(mode, now_ms);
}
