//! Expandable thumbnail strip layout, independent bounded GPU texture cache,
//! aspect-fit Direct2D rendering, and horizontal wheel scrolling.

use std::collections::HashMap;
use std::ops::Range;

use swiftview_core::cache::{ThumbnailCache, ThumbnailFrame, ThumbnailState};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_LINEAR,
    ID2D1Bitmap1, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Result as WinResult;

use crate::overlay::{HitTarget, OverlayModel};
use crate::widgets::{
    COLOR_ACCENT, COLOR_HUD_BG, COLOR_PILL_BORDER, COLOR_TEXT, COLOR_TEXT_HOVER, COLOR_TEXT_MUTED,
    RectF, UiPainter, UiTextFormats, rgba_u8,
};

pub const THUMB_STRIP_H_DIP: f32 = 122.0;
pub const THUMB_CARD_W_DIP: f32 = 90.0;
pub const THUMB_OVERSCAN_PAGES: usize = 4;

pub const DEFAULT_THUMB_GPU_MAX_ENTRIES: usize = 96;
pub const DEFAULT_THUMB_GPU_MAX_BYTES: usize = 16 * 1024 * 1024;

const THUMB_CARD_W_NARROW_DIP: f32 = 86.0;
const THUMB_CARD_GAP_DIP: f32 = 8.0;
const THUMB_STRIP_PAD_X_DIP: f32 = 10.0;
const THUMB_STRIP_PAD_TOP_DIP: f32 = 8.0;
const THUMB_CARD_NAME_H_DIP: f32 = 18.0;
const THUMB_CARD_IMG_PAD_DIP: f32 = 4.0;
const WHEEL_DELTA_NOTCH: f32 = 120.0;

/// One uploaded small thumbnail bitmap on the GPU.
pub struct ThumbGpuBitmap {
    pub width: u32,
    pub height: u32,
    pub has_alpha: bool,
    pub gpu_bytes: usize,
    pub bitmap: ID2D1Bitmap1,
}

/// Independent bounded GPU texture cache for thumbnails so thumbnail uploads never evict
/// main canvas bitmaps in `GpuTextureCache`.
pub struct ThumbGpuCache {
    max_entries: usize,
    max_bytes: usize,
    current_bytes: usize,
    tick: u64,
    items: HashMap<(u64, usize), (ThumbGpuBitmap, u64)>,
}

impl ThumbGpuCache {
    #[must_use]
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: max_entries.max(8),
            max_bytes: max_bytes.max(1024 * 1024),
            current_bytes: 0,
            tick: 0,
            items: HashMap::new(),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[must_use]
    pub const fn current_bytes(&self) -> usize {
        self.current_bytes
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.current_bytes = 0;
    }

    pub fn remove_source(&mut self, source_id: u64) {
        self.items.retain(|&(sid, _), _| sid != source_id);
        self.current_bytes = self.items.values().map(|(bmp, _)| bmp.gpu_bytes).sum();
    }

    pub fn get_or_upload(
        &mut self,
        key: (u64, usize),
        dc: &ID2D1DeviceContext,
        thumb: &ThumbnailFrame,
    ) -> WinResult<&ThumbGpuBitmap> {
        self.tick = self.tick.saturating_add(1);
        let now_tick = self.tick;

        if !self.items.contains_key(&key) {
            let uploaded = upload_thumb_bitmap(dc, thumb)?;
            self.current_bytes = self.current_bytes.saturating_add(uploaded.gpu_bytes);
            self.items.insert(key, (uploaded, now_tick));
            self.evict_to_limits(Some(key));
        } else if let Some((_, ts)) = self.items.get_mut(&key) {
            *ts = now_tick;
        }

        match self.items.get(&key) {
            Some((bmp, _)) => Ok(bmp),
            None => Err(windows::core::Error::from_thread()),
        }
    }

    fn evict_to_limits(&mut self, keep_key: Option<(u64, usize)>) {
        while self.items.len() > self.max_entries || self.current_bytes > self.max_bytes {
            let victim = self
                .items
                .iter()
                .filter(|&(&k, _)| Some(k) != keep_key)
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(&k, _)| k);
            let Some(k) = victim else {
                break;
            };
            if let Some((bmp, _)) = self.items.remove(&k) {
                self.current_bytes = self.current_bytes.saturating_sub(bmp.gpu_bytes);
            }
        }
    }
}

fn upload_thumb_bitmap(
    dc: &ID2D1DeviceContext,
    thumb: &ThumbnailFrame,
) -> WinResult<ThumbGpuBitmap> {
    if thumb.width == 0 || thumb.height == 0 {
        return Err(windows::core::Error::from_thread());
    }
    let stride = (thumb.width as usize).saturating_mul(4);
    let expected = stride.saturating_mul(thumb.height as usize);
    if thumb.pixels.len() < expected {
        return Err(windows::core::Error::from_thread());
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..D2D1_BITMAP_PROPERTIES1::default()
    };
    let size = D2D_SIZE_U {
        width: thumb.width,
        height: thumb.height,
    };
    // SAFETY: `thumb.pixels` has verified length >= `height * stride` of BGRA8 premul bytes.
    let bitmap = unsafe {
        dc.CreateBitmap(
            size,
            Some(thumb.pixels.as_ptr().cast()),
            stride as u32,
            &props,
        )?
    };
    Ok(ThumbGpuBitmap {
        width: thumb.width,
        height: thumb.height,
        has_alpha: thumb.has_alpha,
        gpu_bytes: expected,
        bitmap,
    })
}

/// Borrowed thumbnail caches passed into overlay painting for zero-clone rendering.
pub struct ThumbRenderCtx<'a> {
    pub source_id: u64,
    pub cache: &'a mut ThumbnailCache,
    pub gpu_cache: &'a mut ThumbGpuCache,
    pub show_checkerboard: bool,
    pub viewport_dip: (f32, f32),
}

/// Computed DIP geometry and visible page range for the expandable thumbnail strip.
#[derive(Debug, Clone)]
pub struct ThumbStripLayout {
    pub strip_rect: RectF,
    pub items: Vec<(usize, RectF)>,
    pub visible_start: usize,
    pub visible_end: usize,
    pub max_slots: usize,
    pub total_pages: usize,
}

impl ThumbStripLayout {
    #[must_use]
    pub fn visible_range(&self) -> Range<usize> {
        self.visible_start..self.visible_end
    }

    #[must_use]
    pub fn max_scroll_start(&self) -> usize {
        self.total_pages.saturating_sub(self.max_slots)
    }

    /// Computes the next `thumb_scroll_start` after a vertical mouse-wheel delta over the strip.
    #[must_use]
    pub fn scroll_start_after_wheel(&self, wheel_delta: i32) -> usize {
        let max_start = self.max_scroll_start();
        if max_start == 0 || wheel_delta == 0 {
            return 0;
        }
        let cards_per_notch = if self.max_slots <= 5 { 1.0 } else { 2.0 };
        let raw_step = (-(wheel_delta as f32 / WHEEL_DELTA_NOTCH) * cards_per_notch).round();
        let step = if raw_step == 0.0 {
            if wheel_delta < 0 { 1isize } else { -1isize }
        } else {
            raw_step as isize
        };
        if step >= 0 {
            self.visible_start
                .saturating_add(step as usize)
                .min(max_start)
        } else {
            self.visible_start.saturating_sub(step.unsigned_abs())
        }
    }

    #[must_use]
    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> Option<HitTarget> {
        for &(idx, rect) in &self.items {
            if rect.contains(x_dip, y_dip) {
                return Some(HitTarget::ThumbItem(idx));
            }
        }
        if self.strip_rect.contains(x_dip, y_dip) {
            return Some(HitTarget::ThumbStripBg);
        }
        None
    }
}

/// Computes symmetric, zero-overflow thumbnail strip layout for any window width >= 520 dip.
#[must_use]
pub fn compute_thumb_strip_layout(
    width_dip: f32,
    top_clearance_dip: f32,
    pill_top_y: f32,
    page_index: usize,
    total_pages: usize,
    scroll_start: Option<usize>,
) -> Option<ThumbStripLayout> {
    if total_pages == 0 || width_dip < 120.0 {
        return None;
    }

    let card_w = if width_dip < 580.0 {
        THUMB_CARD_W_NARROW_DIP
    } else {
        THUMB_CARD_W_DIP
    };
    let max_strip_w = (width_dip - 24.0).clamp(card_w + 16.0, 980.0);
    let inner_w = (max_strip_w - THUMB_STRIP_PAD_X_DIP * 2.0).max(card_w);
    let max_slots =
        (((inner_w + THUMB_CARD_GAP_DIP) / (card_w + THUMB_CARD_GAP_DIP)).floor() as usize).max(1);

    let visible_count = total_pages.min(max_slots);
    let cards_w =
        visible_count as f32 * card_w + visible_count.saturating_sub(1) as f32 * THUMB_CARD_GAP_DIP;
    let strip_w = (cards_w + THUMB_STRIP_PAD_X_DIP * 2.0)
        .min((width_dip - 16.0).max(card_w + 8.0))
        .max(card_w + 8.0);
    let strip_x = ((width_dip - strip_w) * 0.5).max(8.0);

    let bottom_gap = 10.0;
    let avail_h = (pill_top_y - top_clearance_dip - bottom_gap - 4.0).max(74.0);
    let strip_h = THUMB_STRIP_H_DIP.min(avail_h);
    let strip_y = (pill_top_y - strip_h - bottom_gap).max(top_clearance_dip + 4.0);
    let strip_rect = RectF::new(strip_x, strip_y, strip_w, strip_h);

    let max_start = total_pages.saturating_sub(max_slots);
    let visible_start = match scroll_start {
        Some(s) => s.min(max_start),
        None => page_index.saturating_sub(max_slots / 2).min(max_start),
    };
    let visible_end = (visible_start + visible_count).min(total_pages);

    let has_scroll = total_pages > visible_count;
    let pad_bottom = if has_scroll { 12.0 } else { 8.0 };
    let card_h = (strip_h - THUMB_STRIP_PAD_TOP_DIP - pad_bottom).max(52.0);
    let row_x = strip_x + (strip_w - cards_w) * 0.5;

    let mut items = Vec::with_capacity(visible_end.saturating_sub(visible_start));
    for (slot, page_idx) in (visible_start..visible_end).enumerate() {
        let rx = row_x + slot as f32 * (card_w + THUMB_CARD_GAP_DIP);
        items.push((
            page_idx,
            RectF::new(rx, strip_y + THUMB_STRIP_PAD_TOP_DIP, card_w, card_h),
        ));
    }

    Some(ThumbStripLayout {
        strip_rect,
        items,
        visible_start,
        visible_end,
        max_slots,
        total_pages,
    })
}

/// Computes centered aspect-fit rectangle inside `bounds` without stretching or overflow.
#[must_use]
pub fn aspect_fit_rect(bounds: RectF, img_w: u32, img_h: u32) -> RectF {
    if img_w == 0 || img_h == 0 || bounds.w <= 0.0 || bounds.h <= 0.0 {
        return bounds;
    }
    let bw = img_w as f32;
    let bh = img_h as f32;
    let scale = (bounds.w / bw).min(bounds.h / bh);
    let dw = (bw * scale).clamp(1.0, bounds.w);
    let dh = (bh * scale).clamp(1.0, bounds.h);
    RectF::new(
        bounds.x + (bounds.w - dw) * 0.5,
        bounds.y + (bounds.h - dh) * 0.5,
        dw,
        dh,
    )
}

/// Paints the thumbnail strip container, real thumbnail cards, scroll indicator, and hover tooltip.
pub fn draw_thumb_strip(
    layout: &ThumbStripLayout,
    width_dip: f32,
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    model: &OverlayModel,
    mut ctx: Option<&mut ThumbRenderCtx<'_>>,
) {
    p.fill_rounded(layout.strip_rect, 10.0, COLOR_HUD_BG);
    p.stroke_rounded(layout.strip_rect, 10.0, 1.0, COLOR_PILL_BORDER);

    let mut hovered_card: Option<(usize, RectF)> = None;
    for &(idx, rect) in &layout.items {
        let card = ThumbCardSpec {
            index: idx,
            rect,
            selected: idx == model.page_index,
            hovered: model.hovered == HitTarget::ThumbItem(idx),
        };
        if card.hovered {
            hovered_card = Some((idx, rect));
        }
        draw_thumb_card(p, fmts, model, card, ctx.as_deref_mut());
    }

    draw_strip_scroll_track(layout, p);
    if let Some((idx, card_rect)) = hovered_card {
        draw_hover_tooltip(layout.strip_rect, width_dip, card_rect, idx, model, p, fmts);
    }
}

#[derive(Clone, Copy)]
struct ThumbCardSpec {
    index: usize,
    rect: RectF,
    selected: bool,
    hovered: bool,
}

fn draw_thumb_card(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    model: &OverlayModel,
    card: ThumbCardSpec,
    ctx: Option<&mut ThumbRenderCtx<'_>>,
) {
    let rect = card.rect;
    let card_bg = if card.selected {
        rgba_u8(0x3B, 0x99, 0xFC, 46)
    } else if card.hovered {
        rgba_u8(0x38, 0x38, 0x38, 255)
    } else {
        rgba_u8(0x28, 0x28, 0x28, 255)
    };
    p.fill_rounded(rect, 6.0, card_bg);

    let img_h = (rect.h - THUMB_CARD_IMG_PAD_DIP * 2.0 - THUMB_CARD_NAME_H_DIP).max(28.0);
    let img_box = RectF::new(
        rect.x + THUMB_CARD_IMG_PAD_DIP,
        rect.y + THUMB_CARD_IMG_PAD_DIP,
        (rect.w - THUMB_CARD_IMG_PAD_DIP * 2.0).max(16.0),
        img_h,
    );
    p.fill_rounded(img_box, 4.0, rgba_u8(0x1B, 0x1B, 0x1B, 255));

    let drew_bitmap = draw_card_bitmap(p, img_box, card.index, ctx);
    if drew_bitmap {
        draw_page_badge(p, fmts, img_box, card.index, card.selected);
    } else {
        draw_loading_skeleton(p, fmts, img_box, card.index, card.selected);
    }

    if let Some((_, name)) = model.thumb_names.iter().find(|(i, _)| *i == card.index) {
        let name_rect = RectF::new(
            rect.x + 4.0,
            rect.bottom() - THUMB_CARD_NAME_H_DIP - 1.0,
            (rect.w - 8.0).max(8.0),
            THUMB_CARD_NAME_H_DIP,
        );
        let name_color = if card.selected || card.hovered {
            COLOR_TEXT_HOVER
        } else {
            COLOR_TEXT_MUTED
        };
        p.draw_text(name, name_rect, &fmts.small_center, name_color);
    }

    if card.selected {
        p.stroke_rounded(rect, 6.0, 2.0, COLOR_ACCENT);
    } else if card.hovered {
        p.stroke_rounded(rect, 6.0, 1.0, rgba_u8(0xFF, 0xFF, 0xFF, 96));
    } else {
        p.stroke_rounded(rect, 6.0, 1.0, rgba_u8(0x3D, 0x3D, 0x3D, 255));
    }
}

fn draw_card_bitmap(
    p: &UiPainter<'_>,
    img_box: RectF,
    idx: usize,
    ctx: Option<&mut ThumbRenderCtx<'_>>,
) -> bool {
    let Some(ctx) = ctx else {
        return false;
    };
    let Some(ThumbnailState::Ready(frame)) = ctx.cache.get(ctx.source_id, idx) else {
        return false;
    };
    let Ok(gpu_bmp) = ctx
        .gpu_cache
        .get_or_upload((ctx.source_id, idx), p.dc, frame)
    else {
        return false;
    };

    let dst = aspect_fit_rect(img_box, gpu_bmp.width, gpu_bmp.height);
    if gpu_bmp.has_alpha && ctx.show_checkerboard {
        p.draw_checkerboard(dst, ctx.viewport_dip, 6.0);
    }
    let dst_d2d = dst.to_d2d();
    // SAFETY: Drawing a valid Direct2D GPU thumbnail bitmap into aspect-fit DIP bounds.
    unsafe {
        p.dc.DrawBitmap(
            &gpu_bmp.bitmap,
            Some(&dst_d2d),
            1.0,
            D2D1_INTERPOLATION_MODE_LINEAR,
            None,
            None,
        );
    }
    true
}

fn draw_page_badge(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    img_box: RectF,
    idx: usize,
    selected: bool,
) {
    let label = format!("{}", idx + 1);
    let badge_w = ((label.len() as f32) * 7.5 + 10.0).clamp(22.0, (img_box.w - 4.0).max(22.0));
    let badge_rect = RectF::new(img_box.x + 3.0, img_box.y + 3.0, badge_w, 17.0);
    let bg = if selected {
        rgba_u8(0x14, 0x4E, 0x8C, 224)
    } else {
        rgba_u8(0x10, 0x10, 0x10, 204)
    };
    p.fill_rounded(badge_rect, 4.0, bg);
    if selected {
        p.stroke_rounded(badge_rect, 4.0, 1.0, COLOR_ACCENT);
    }
    p.draw_text(&label, badge_rect, &fmts.small_center, COLOR_TEXT_HOVER);
}

fn draw_loading_skeleton(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    img_box: RectF,
    idx: usize,
    selected: bool,
) {
    let inset = RectF::new(
        img_box.x + 6.0,
        img_box.y + 6.0,
        (img_box.w - 12.0).max(8.0),
        (img_box.h - 12.0).max(8.0),
    );
    p.fill_rounded(inset, 3.0, rgba_u8(0x25, 0x25, 0x25, 255));
    let num_label = format!("{}", idx + 1);
    p.draw_text(
        &num_label,
        img_box,
        &fmts.normal_center,
        if selected {
            COLOR_TEXT_HOVER
        } else {
            COLOR_TEXT
        },
    );
}

fn draw_strip_scroll_track(layout: &ThumbStripLayout, p: &UiPainter<'_>) {
    let visible = layout.items.len();
    if layout.total_pages <= visible || visible == 0 {
        return;
    }
    let track_w = (layout.strip_rect.w - 28.0).max(24.0);
    let track_x = layout.strip_rect.x + (layout.strip_rect.w - track_w) * 0.5;
    let track_y = layout.strip_rect.bottom() - 6.0;
    let track = RectF::new(track_x, track_y, track_w, 3.0);
    p.fill_rounded(track, 1.5, rgba_u8(0x30, 0x30, 0x30, 220));

    let thumb_frac = (visible as f32 / layout.total_pages as f32).clamp(0.08, 1.0);
    let thumb_w = (track_w * thumb_frac).clamp(18.0, track_w);
    let max_start = layout.max_scroll_start().max(1) as f32;
    let pos_frac = (layout.visible_start as f32 / max_start).clamp(0.0, 1.0);
    let thumb_x = track_x + (track_w - thumb_w) * pos_frac;
    p.fill_rounded(
        RectF::new(thumb_x, track_y, thumb_w, 3.0),
        1.5,
        rgba_u8(0x7A, 0xB8, 0xFC, 210),
    );
}

fn draw_hover_tooltip(
    strip_rect: RectF,
    width_dip: f32,
    card_rect: RectF,
    idx: usize,
    model: &OverlayModel,
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
) {
    let Some((_, name)) = model.thumb_names.iter().find(|(i, _)| *i == idx) else {
        return;
    };
    let label = format!("{} / {} · {name}", idx + 1, model.total_pages.max(1));
    let est_w =
        (label.chars().count() as f32 * 7.8 + 20.0).clamp(120.0, (width_dip - 24.0).min(360.0));
    let tip_x =
        (card_rect.x + (card_rect.w - est_w) * 0.5).clamp(8.0, (width_dip - est_w - 8.0).max(8.0));
    let tip_y = (strip_rect.y - 28.0).max(8.0);
    let tip_rect = RectF::new(tip_x, tip_y, est_w, 22.0);
    p.fill_rounded(tip_rect, 6.0, COLOR_HUD_BG);
    p.stroke_rounded(tip_rect, 6.0, 1.0, COLOR_PILL_BORDER);
    p.draw_text(&label, tip_rect, &fmts.small_center, COLOR_TEXT_HOVER);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_and_standard_thumb_strip_layouts_never_overflow_or_overlap() {
        // Narrow 520x360 window with top bar at 66 dip and pill bar at 295 dip.
        let narrow = compute_thumb_strip_layout(520.0, 66.0, 295.0, 12, 50, None).unwrap();
        assert!(narrow.strip_rect.x >= 8.0 && narrow.strip_rect.right() <= 512.5);
        assert!(narrow.strip_rect.y >= 66.0 && narrow.strip_rect.bottom() <= 295.0);
        assert!(narrow.items.len() >= 4);
        for &(_, r) in &narrow.items {
            assert!(r.x >= narrow.strip_rect.x && r.right() <= narrow.strip_rect.right() + 0.5);
            assert!(r.y >= narrow.strip_rect.y && r.bottom() <= narrow.strip_rect.bottom() + 0.5);
        }
        // Adjacent cards do not overlap.
        for pair in narrow.items.windows(2) {
            assert!(pair[0].1.right() < pair[1].1.x);
        }

        // Standard 1280x820 window with top bar at 66 dip and pill bar at 754 dip.
        let std_l = compute_thumb_strip_layout(1280.0, 66.0, 754.0, 40, 120, None).unwrap();
        assert!(std_l.strip_rect.x >= 8.0 && std_l.strip_rect.right() <= 1272.5);
        assert!(std_l.strip_rect.y >= 66.0 && std_l.strip_rect.bottom() <= 754.0);
        assert!((std_l.strip_rect.h - THUMB_STRIP_H_DIP).abs() < 0.5);
        assert!(std_l.visible_range().contains(&40));
        // Symmetric horizontal centering inside the window.
        let left_margin = std_l.strip_rect.x;
        let right_margin = 1280.0 - std_l.strip_rect.right();
        assert!((left_margin - right_margin).abs() < 1.0);
    }

    #[test]
    fn thumb_strip_wheel_scroll_and_hit_testing_clamp_cleanly() {
        let layout = compute_thumb_strip_layout(1280.0, 66.0, 754.0, 0, 40, Some(0)).unwrap();
        let max_start = layout.max_scroll_start();
        assert!(max_start > 0);
        // Wheel up at start stays clamped at 0.
        assert_eq!(layout.scroll_start_after_wheel(120), 0);
        // Wheel down advances forward.
        let next = layout.scroll_start_after_wheel(-120);
        assert!(next > 0 && next <= max_start);

        // Near the end clamps cleanly to max_start.
        let end_layout =
            compute_thumb_strip_layout(1280.0, 66.0, 754.0, 0, 40, Some(max_start + 50)).unwrap();
        assert_eq!(end_layout.visible_start, max_start);
        assert_eq!(end_layout.scroll_start_after_wheel(-360), max_start);

        // Hit-test returns ThumbItem on card, ThumbStripBg on gap, None outside.
        let (first_idx, first_rect) = layout.items[0];
        assert_eq!(
            layout.hit_test(first_rect.x + 10.0, first_rect.y + 10.0),
            Some(HitTarget::ThumbItem(first_idx))
        );
        assert_eq!(
            layout.hit_test(layout.strip_rect.x + 2.0, layout.strip_rect.y + 2.0),
            Some(HitTarget::ThumbStripBg)
        );
        assert_eq!(layout.hit_test(0.0, 0.0), None);
    }

    #[test]
    fn aspect_fit_rect_centers_without_distortion_for_extreme_ratios() {
        let bounds = RectF::new(10.0, 20.0, 80.0, 80.0);

        let wide = aspect_fit_rect(bounds, 224, 56);
        assert!((wide.w - 80.0).abs() < 0.01);
        assert!((wide.h - 20.0).abs() < 0.01);
        assert!((wide.y - 50.0).abs() < 0.01);

        let tall = aspect_fit_rect(bounds, 6, 224);
        assert!((tall.h - 80.0).abs() < 0.01);
        assert!(tall.w >= 1.0 && tall.w <= 80.0);
        assert!(tall.x >= bounds.x && tall.right() <= bounds.right() + 0.01);

        assert_eq!(aspect_fit_rect(bounds, 0, 100), bounds);
    }
}
