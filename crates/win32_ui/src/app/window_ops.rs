//! Fullscreen, always-on-top, HDR switch, `F5` settings coordination, and Win32 timer handlers.

use std::sync::atomic::Ordering;
use std::time::Instant;

use swiftview_core::viewport::{AlignOnOpen, ViewMode};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongW, GetWindowPlacement, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST,
    KillTimer, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetTimer,
    SetWindowLongW, SetWindowPlacement, SetWindowPos, WINDOWPLACEMENT, WS_OVERLAPPEDWINDOW,
};

use super::{
    AppController, IS_FULLSCREEN_FLAG, TIMER_ANIMATION, TIMER_CONFIG_SAVE, TIMER_HISTORY_SAVE,
    TIMER_SLIDESHOW, TIMER_TOAST, WM_APP_SYNC_TOPMOST, post_app_msg,
};
use crate::graphics::{WindowSwapTarget, client_size_px_raw};
use crate::settings::{SettingsAction, SettingsWindow};

impl AppController {
    /// Executes borderless fullscreen transition safely outside `WM_LBUTTONDOWN` re-entrancy.
    pub fn apply_fullscreen_toggle_now(&mut self) {
        self.is_fullscreen = !self.is_fullscreen;
        IS_FULLSCREEN_FLAG.store(self.is_fullscreen, Ordering::Relaxed);
        let hwnd = self.hwnd;
        // SAFETY: Updating window style and monitor bounds on main HWND.
        unsafe {
            if self.is_fullscreen {
                self.saved_style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                self.saved_placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
                let _p = GetWindowPlacement(hwnd, &mut self.saved_placement);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..MONITORINFO::default()
                };
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let _m = GetMonitorInfoW(mon, &mut mi);
                let rc = mi.rcMonitor;
                let _s = SetWindowLongW(
                    hwnd,
                    GWL_STYLE,
                    (self.saved_style & !WS_OVERLAPPEDWINDOW.0) as i32,
                );
                let _pos = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    rc.left,
                    rc.top,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            } else {
                let _s = SetWindowLongW(hwnd, GWL_STYLE, self.saved_style as i32);
                let _p = SetWindowPlacement(hwnd, &self.saved_placement);
                let _pos = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            }
        }
        let (cw, ch) = client_size_px_raw(hwnd);
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
        self.sync_surface_size(cw, ch, dpi);
        self.invalidate();
    }

    pub fn apply_always_on_top_now(&self) {
        let insert_after = if self.config.general.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        // SAFETY: Standard Win32 topmost Z-order update without moving or resizing.
        let _ok = unsafe {
            SetWindowPos(
                self.hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
            )
        };
    }

    pub fn toggle_hdr(&mut self) {
        self.config.performance.enable_hdr = !self.config.performance.enable_hdr;
        self.apply_hdr_preference();
        self.mark_config_dirty();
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
            self.thumb_gpu_cache.clear();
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
        let budget = self.config.cache_budget_bytes();
        self.page_cache.set_budget_bytes(budget, &pinned);
        self.gpu_cache.set_max_bytes(budget.min(512 * 1024 * 1024));
        self.apply_hdr_preference();
        let now = self.now_ms();
        self.viewport
            .set_stretch_small_images(self.config.view.stretch_small_images, now);
        post_app_msg(self.hwnd, WM_APP_SYNC_TOPMOST);
        if let ViewMode::DoubleRtl { .. } | ViewMode::DoubleLtr { .. } = self.view_mode {
            let cover = self.config.view.double_page_cover_alone;
            self.view_mode = if self.config.view.double_page_rtl {
                ViewMode::DoubleRtl { cover_alone: cover }
            } else {
                ViewMode::DoubleLtr { cover_alone: cover }
            };
        }
        self.apply_strip_gap_and_preserve_scroll();
        self.invalidate_decoded_caches_and_reload();
        self.mark_config_dirty();
    }

    pub fn handle_settings_click(&mut self, x_px: f32, y_px: f32) -> Option<HWND> {
        let mut action = SettingsAction::None;
        if let Some(win) = &mut self.settings_win {
            action = win.on_click(x_px, y_px, &mut self.config);
            if action != SettingsAction::CloseRequested {
                win.paint(&self.config, &self.fmts);
            }
        }
        match action {
            SettingsAction::ConfigChanged => {
                self.on_settings_config_changed();
                None
            }
            SettingsAction::ClearReadingHistory => {
                self.clear_reading_history();
                None
            }
            SettingsAction::OpenBookmark(idx) => {
                self.open_bookmark_by_index(idx);
                None
            }
            SettingsAction::CloseRequested => {
                self.flush_config_if_dirty();
                self.flush_history_if_dirty();
                self.settings_win
                    .take()
                    .map(|win| win.release_target_for_close(&self.gfx))
            }
            SettingsAction::None => None,
        }
    }

    pub fn on_timer(&mut self, timer_id: usize) {
        match timer_id {
            TIMER_CONFIG_SAVE => self.flush_config_if_dirty(),
            TIMER_HISTORY_SAVE => self.flush_history_if_dirty(),
            TIMER_TOAST => {
                if self.toast_until.is_some_and(|t| Instant::now() >= t) {
                    self.toast_text = None;
                    self.toast_until = None;
                    let _k = unsafe { KillTimer(Some(self.hwnd), TIMER_TOAST) };
                    self.invalidate();
                }
            }
            TIMER_SLIDESHOW if self.slideshow_active && !self.is_minimized => {
                self.navigate_delta(1, AlignOnOpen::Top);
            }
            TIMER_ANIMATION if !self.is_minimized => {
                if self.view_mode == ViewMode::Strip {
                    self.tick_strip_animations();
                    return;
                }
                if let Some(img) = self.page_cache.get(self.source_id, self.current_index)
                    && img.is_animated()
                {
                    self.anim_frame_idx = (self.anim_frame_idx + 1) % img.frames.len();
                    let delay = img
                        .frames
                        .get(self.anim_frame_idx)
                        .map_or(100, |f| f.delay_ms.max(16));
                    let _t = unsafe { SetTimer(Some(self.hwnd), TIMER_ANIMATION, delay, None) };
                    self.invalidate();
                } else {
                    let _k = unsafe { KillTimer(Some(self.hwnd), TIMER_ANIMATION) };
                }
            }
            _ => {}
        }
    }
}
