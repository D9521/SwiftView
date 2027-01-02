//! Direct2D frame rendering pass (single/double/strip modes), device-loss recovery,
//! overlay model construction, and EXIF HUD lines.

use swiftview_core::config::ColorManagementMode;
use swiftview_core::decoder::{DecodeOptions, DecodedImage};
use swiftview_core::viewport::{ContentRect, FlipState, Rotation, ViewMode, compute_spread};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{IsZoomed, KillTimer, SetTimer};

use super::{AppController, TIMER_ANIMATION};
use crate::graphics::{WindowSwapTarget, client_size_px_raw, is_device_lost};
use crate::overlay::{
    BOTTOM_REVEAL_ZONE_DIP, HitTarget, OverlayLayout, OverlayModel, TOP_REVEAL_ZONE_DIP,
};
use crate::renderer::DrawImageParams;
use crate::thumb_strip::ThumbRenderCtx;
use crate::widgets::{RectF, UiPainter, rgba_u8};

#[derive(Debug, Clone, Copy)]
struct DrawPageParams {
    vp_px: (f32, f32),
    dpi: f32,
    rot: Rotation,
    flip: FlipState,
    hq: bool,
}

impl AppController {
    pub fn paint(&mut self) {
        // Self-healing surface & viewport sync: guarantees SwapChain and image zoom ALWAYS match
        // actual window dimensions even after minimize/restore, Aero Snap, or DPI changes.
        let (cw, ch) = client_size_px_raw(self.hwnd);
        if cw == 0 || ch == 0 {
            return;
        }
        // SAFETY: Querying active monitor DPI for main HWND.
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32;
        self.sync_surface_size(cw, ch, dpi);

        let (w_dip, h_dip) = self.target.size_dip();
        if self.show_thumbs {
            self.schedule_visible_thumbnails();
        }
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
            let mut thumb_ctx = ThumbRenderCtx {
                source_id: self.source_id,
                cache: &mut self.thumb_cache,
                gpu_cache: &mut self.thumb_gpu_cache,
                show_checkerboard: self.config.view.show_alpha_checkerboard,
                viewport_dip: (w_dip, h_dip),
            };
            layout.draw(&painter, &self.fmts, &model, Some(&mut thumb_ctx));
            if let Some(menu) = &self.context_menu {
                menu.draw(&painter, &self.fmts);
            }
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
                let split_w = rect.width * (lw / (lw + rw).max(1.0));
                let left_rect = ContentRect {
                    width: split_w,
                    ..rect
                };
                let right_rect = ContentRect {
                    x: rect.x + split_w,
                    width: rect.width - split_w,
                    ..rect
                };
                self.draw_single_page(spread.left, &l_img, left_rect, params);
                if let Some(r_idx) = spread.right {
                    self.draw_single_page(r_idx, &r_img, right_rect, params);
                }
            }
            (Some(l_img), None) => self.draw_single_page(spread.left, &l_img, rect, params),
            (None, Some(r_img)) => {
                if let Some(r_idx) = spread.right {
                    self.draw_single_page(r_idx, &r_img, rect, params);
                }
            }
            (None, None) => {}
        }
    }

    fn maybe_draw_checkerboard(&self, rect: ContentRect, has_alpha: bool) {
        if !has_alpha || !self.config.view.show_alpha_checkerboard {
            return;
        }
        if let Ok(p) = UiPainter::new(&self.target.dc) {
            let inv = 1.0 / (self.target.dpi / 96.0).max(0.5);
            let vp_dip = self.target.size_dip();
            p.draw_checkerboard(
                RectF::new(
                    rect.x * inv,
                    rect.y * inv,
                    rect.width * inv,
                    rect.height * inv,
                ),
                vp_dip,
                12.0,
            );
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
            rot: Rotation::Deg0,
            flip: FlipState::default(),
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

    fn active_frame_index(&self, page_idx: usize, img: &DecodedImage) -> usize {
        if img.frames.is_empty() {
            return 0;
        }
        if self.view_mode == ViewMode::Strip && img.is_animated() {
            return self.reading.strip_anims.frame_for(page_idx).unwrap_or(0) % img.frames.len();
        }
        if page_idx != self.current_index {
            return 0;
        }
        if img.is_animated() {
            return self.anim_frame_idx % img.frames.len();
        }
        if img.is_multipage() {
            return self.multipage_idx.min(img.frames.len().saturating_sub(1));
        }
        0
    }

    fn draw_single_page(
        &mut self,
        page_idx: usize,
        img: &DecodedImage,
        dest: ContentRect,
        params: DrawPageParams,
    ) {
        let frame_idx = self.active_frame_index(page_idx, img);
        let Some(frame) = img.frames.get(frame_idx) else {
            return;
        };
        let frame_has_alpha = frame.has_alpha;
        self.maybe_draw_checkerboard(dest, frame_has_alpha);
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
        self.thumb_gpu_cache.clear();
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

    pub(super) fn sync_viewport_for_current(&mut self) {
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
            None => self.active_page_dims(spread.left),
        };
        if let Some((w, h)) = dims {
            let now = self.now_ms();
            self.viewport.set_content(w, h, self.pending_align, now);
        }
    }

    fn active_page_dims(&mut self, page_idx: usize) -> Option<(f32, f32)> {
        if page_idx == self.current_index
            && let Some(img) = self.page_cache.get(self.source_id, page_idx)
            && img.is_multipage()
        {
            let sub = self.multipage_idx.min(img.frames.len().saturating_sub(1));
            if let Some(f) = img.frames.get(sub) {
                return Some((f.width as f32, f.height as f32));
            }
        }
        self.page_dims
            .get(&page_idx)
            .map(|&(w, h)| (w as f32, h as f32))
    }

    fn current_multipage_info(&mut self) -> Option<(usize, usize)> {
        let img = self.page_cache.get(self.source_id, self.current_index)?;
        if !img.is_multipage() {
            return None;
        }
        let total = img.frames.len();
        Some((self.multipage_idx.min(total.saturating_sub(1)), total))
    }

    pub(super) fn update_animation_timer(&mut self) {
        if self.is_minimized {
            unsafe {
                let _k = KillTimer(Some(self.hwnd), TIMER_ANIMATION);
            }
            return;
        }
        if self.view_mode == ViewMode::Strip {
            self.sync_strip_animations();
            return;
        }
        unsafe {
            let _k = KillTimer(Some(self.hwnd), TIMER_ANIMATION);
        }
        if let Some(img) = self.page_cache.get(self.source_id, self.current_index)
            && img.is_animated()
        {
            let delay = img
                .frames
                .get(self.anim_frame_idx)
                .map_or(60, |f| f.delay_ms.max(16));
            let _t = unsafe { SetTimer(Some(self.hwnd), TIMER_ANIMATION, delay, None) };
        }
    }

    pub(super) fn is_index_visible(&self, idx: usize) -> bool {
        if idx == self.current_index || self.view_mode == ViewMode::Strip {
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

    pub(super) fn pinned_keys(&self) -> Vec<(u64, usize)> {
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

    pub(super) fn decode_options(&self) -> DecodeOptions {
        let mode = self.config.performance.color_management;
        let enable_icc = mode != ColorManagementMode::Disabled;
        let monitor_icc = if mode == ColorManagementMode::AutoMonitorIcc {
            self.monitor_icc.active_profile()
        } else {
            None
        };
        DecodeOptions {
            enable_icc,
            request_hdr: self.hdr_active,
            auto_rotate_exif: self.config.performance.auto_rotate_exif,
            monitor_icc,
            prefer_raw_preview: self.config.performance.prefer_raw_preview,
        }
    }

    pub(super) fn current_bookmark_key(&self) -> Option<String> {
        let src = self.source.as_ref()?;
        if let Some(p) = src.fs_path_for_entry(self.current_index) {
            return Some(p.to_string_lossy().into_owned());
        }
        Some(src.container_path().to_string_lossy().into_owned())
    }

    fn build_overlay_model(&mut self, h_dip: f32) -> OverlayModel {
        let is_maximized = unsafe { IsZoomed(self.hwnd).as_bool() };
        let total = self.source.as_ref().map_or(0, |s| s.len());
        let multipage_info = self.current_multipage_info();
        let title_text = self.build_title_text(total, multipage_info);
        let (exif_lines, secondary_exif_lines) = self.build_exif_hud_lines(self.show_exif);

        let top_visible = self.config.view.pin_top_bar
            || self.source.is_none()
            || self.cursor_dip.1 <= TOP_REVEAL_ZONE_DIP;
        let bottom_visible = self.config.view.pin_bottom_bar
            || self.source.is_none()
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

        let thumb_names = self.build_thumb_names();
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
            multipage_info,
            view_mode: self.view_mode,
            hdr_active: self.hdr_active,
            bookmarked,
            slideshow_active: self.slideshow_active,
            show_thumbs: self.show_thumbs,
            show_exif: self.show_exif,
            exif_lines,
            secondary_exif_lines,
            toast_text: self.toast_text.clone(),
            top_visible,
            bottom_visible,
            hovered: self.hovered,
            scrub_hover_page,
            thumb_scroll_start: self.thumb_scroll_start,
            thumb_names,
        }
    }

    fn build_thumb_names(&self) -> Vec<(usize, String)> {
        let Some(src) = &self.source else {
            return Vec::new();
        };
        if !self.show_thumbs {
            return Vec::new();
        }
        let anchor = self.thumb_scroll_start.unwrap_or(self.current_index);
        let start = anchor.saturating_sub(20);
        let end = anchor.saturating_add(24).min(src.len());
        (start..end)
            .filter_map(|i| src.entries().get(i).map(|e| (i, e.display_name.clone())))
            .collect()
    }

    fn build_title_text(&mut self, total: usize, multipage_info: Option<(usize, usize)>) -> String {
        let Some(entry_name) = self
            .source
            .as_ref()
            .and_then(|s| s.entries().get(self.current_index))
            .map(|e| e.display_name.clone())
        else {
            return "SwiftView".to_owned();
        };
        let sub_tag = multipage_info
            .map(|(sub, sub_total)| format!(" [頁 {}/{}]", sub + 1, sub_total))
            .unwrap_or_default();
        if !self.config.view.show_title_details {
            return format!("{entry_name}{sub_tag}");
        }
        let dims = self.active_page_dims(self.current_index).map_or_else(
            || "...".to_owned(),
            |(w, h)| format!("{}×{}", w as u32, h as u32),
        );
        let pct = (self.viewport.zoom() * 100.0).round() as u32;
        format!(
            "{entry_name}{sub_tag} [{}/{}] ({dims}) - {pct}%",
            self.current_index + 1,
            total,
        )
    }

    pub(super) fn build_exif_hud_lines(&mut self, force_build: bool) -> (Vec<String>, Vec<String>) {
        if !force_build {
            return (Vec::new(), Vec::new());
        }
        let Some(total) = self.source.as_ref().map(|s| s.len()) else {
            return (Vec::new(), Vec::new());
        };
        if self.view_mode.is_double()
            && let Some(spread) = compute_spread(self.view_mode, self.current_index, total, |i| {
                self.page_dims.get(&i).copied()
            })
            && let Some(right_idx) = spread.right
        {
            let mut left = self.build_single_page_exif_lines(spread.left);
            let mut right = self.build_single_page_exif_lines(right_idx);
            if !left.is_empty() {
                left.insert(0, format!("【左頁 #{}】", spread.left + 1));
            }
            if !right.is_empty() {
                right.insert(0, format!("【右頁 #{}】", right_idx + 1));
            }
            return (left, right);
        }
        (
            self.build_single_page_exif_lines(self.current_index),
            Vec::new(),
        )
    }

    fn build_single_page_exif_lines(&mut self, page_idx: usize) -> Vec<String> {
        let Some((name, byte_size)) = self
            .source
            .as_ref()
            .and_then(|s| s.entries().get(page_idx))
            .map(|e| (e.display_name.clone(), e.byte_size))
        else {
            return Vec::new();
        };
        let mut lines = vec![
            format!("檔案：{name}"),
            format!("大小：{:.1} KB", byte_size as f64 / 1024.0),
        ];
        if let Some(img) = self.page_cache.get(self.source_id, page_idx) {
            let active_idx = self.active_frame_index(page_idx, &img);
            let (fw, fh) = img
                .frames
                .get(active_idx)
                .map_or((img.width(), img.height()), |f| (f.width, f.height));
            lines.push(format!(
                "解析度：{fw} × {fh} px  ({}%)",
                (self.viewport.zoom() * 100.0).round() as u32
            ));
            if img.is_multipage() {
                lines.push(format!(
                    "多頁頁次：第 {} / {} 頁",
                    active_idx + 1,
                    img.frames.len()
                ));
            } else if img.is_animated() {
                lines.push(format!("動畫影格：{} 幀", img.frames.len()));
            }
            let icc_label = match self.config.performance.color_management {
                ColorManagementMode::Disabled => "停用",
                ColorManagementMode::SrgbOnly if img.has_icc => "sRGB 已套用",
                ColorManagementMode::AutoMonitorIcc if img.has_icc => "多螢幕 ICC",
                _ => "無內嵌",
            };
            lines.push(format!(
                "解碼：{}  |  ICC：{icc_label}  |  {}",
                img.decoder_name,
                if self.hdr_active { "HDR" } else { "SDR" }
            ));
            lines.extend(img.exif.display_lines());
        }
        lines
    }
}
