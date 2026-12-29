//! BandiView-style Direct2D overlay: custom title bar, pinnable auto-hide top toolbar,
//! floating bottom pill bar with interactive scrub bar, expandable thumbnail strip, and EXIF HUD.

use swiftview_core::config::AppConfig;
use swiftview_core::viewport::ViewMode;

use crate::widgets::{
    COLOR_ACCENT, COLOR_DIVIDER, COLOR_HUD_BG, COLOR_PILL_BG, COLOR_PILL_BORDER, COLOR_TEXT,
    COLOR_TEXT_HOVER, COLOR_TEXT_MUTED, COLOR_TITLEBAR, COLOR_TOOLBAR, RectF, UiPainter,
    UiTextFormats, rgba_u8,
};

pub const TITLEBAR_H_DIP: f32 = 32.0;
pub const TOOLBAR_H_DIP: f32 = 28.0;
pub const PILL_H_DIP: f32 = 38.0;
pub const PILL_MARGIN_BOTTOM_DIP: f32 = 16.0;
pub const THUMB_STRIP_H_DIP: f32 = 88.0;
pub const TOP_REVEAL_ZONE_DIP: f32 = 72.0;
pub const BOTTOM_REVEAL_ZONE_DIP: f32 = 96.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    None,
    TitleDrag,
    WinFullscreen,
    WinMinimize,
    WinMaximize,
    WinClose,
    TopFile,
    TopBookmark,
    TopGroup,
    TopZoom,
    TopHdr,
    TopImage,
    TopSlideshow,
    TopCopyTo,
    TopPin,
    PillOpen,
    PillThumbs,
    PillZoomOut,
    PillZoomToggle,
    PillZoomIn,
    PillRotateCw,
    PillPrev,
    PillNext,
    PillScrubBar,
    PillPin,
    ThumbItem(usize),
}

#[derive(Debug, Clone)]
pub struct OverlayButton {
    pub target: HitTarget,
    pub rect: RectF,
    pub label: &'static str,
    pub active: bool,
    pub danger_hover: bool,
}

#[derive(Debug, Clone)]
pub struct OverlayModel {
    pub title_text: String,
    pub is_maximized: bool,
    pub is_fullscreen: bool,
    pub has_image: bool,
    pub page_index: usize,
    pub total_pages: usize,
    pub view_mode: ViewMode,
    pub hdr_active: bool,
    pub bookmarked: bool,
    pub slideshow_active: bool,
    pub show_thumbs: bool,
    pub show_exif: bool,
    pub exif_lines: Vec<String>,
    pub toast_text: Option<String>,
    pub top_visible: bool,
    pub bottom_visible: bool,
    pub hovered: HitTarget,
    pub scrub_hover_page: Option<(usize, f32)>,
    pub thumb_names: Vec<(usize, String)>,
}

/// Computed layout rectangles in DIPs for hit-testing and painting.
pub struct OverlayLayout {
    pub titlebar_rect: RectF,
    pub toolbar_rect: RectF,
    pub pill_rect: RectF,
    pub scrub_rect: RectF,
    pub thumb_strip_rect: Option<RectF>,
    pub buttons: Vec<OverlayButton>,
    pub thumb_items: Vec<(usize, RectF)>,
}

impl OverlayLayout {
    #[must_use]
    pub fn compute(width_dip: f32, height_dip: f32, model: &OverlayModel, cfg: &AppConfig) -> Self {
        let titlebar_rect = if model.is_fullscreen {
            RectF::default()
        } else {
            RectF::new(0.0, 0.0, width_dip, TITLEBAR_H_DIP)
        };
        let toolbar_y = if model.is_fullscreen {
            0.0
        } else {
            TITLEBAR_H_DIP
        };
        let toolbar_rect = if model.top_visible {
            RectF::new(0.0, toolbar_y, width_dip, TOOLBAR_H_DIP)
        } else {
            RectF::default()
        };

        let mut buttons = Vec::with_capacity(28);
        if !model.is_fullscreen {
            push_titlebar_buttons(&mut buttons, width_dip, model);
        }
        if model.top_visible {
            push_toolbar_buttons(&mut buttons, width_dip, toolbar_y, model, cfg);
        }

        let (pill_rect, scrub_rect) = if model.bottom_visible {
            build_pill_bar(&mut buttons, width_dip, height_dip, model, cfg)
        } else {
            (RectF::default(), RectF::default())
        };

        let (thumb_strip_rect, thumb_items) = if model.show_thumbs && model.total_pages > 0 {
            build_thumb_strip(width_dip, height_dip, model)
        } else {
            (None, Vec::new())
        };

        Self {
            titlebar_rect,
            toolbar_rect,
            pill_rect,
            scrub_rect,
            thumb_strip_rect,
            buttons,
            thumb_items,
        }
    }

    #[must_use]
    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> HitTarget {
        for btn in &self.buttons {
            if btn.rect.contains(x_dip, y_dip) {
                return btn.target;
            }
        }
        if self.scrub_rect.w > 0.0 && self.scrub_rect.contains(x_dip, y_dip) {
            return HitTarget::PillScrubBar;
        }
        for &(idx, rect) in &self.thumb_items {
            if rect.contains(x_dip, y_dip) {
                return HitTarget::ThumbItem(idx);
            }
        }
        if self.titlebar_rect.h > 0.0 && self.titlebar_rect.contains(x_dip, y_dip) {
            return HitTarget::TitleDrag;
        }
        HitTarget::None
    }

    #[must_use]
    pub fn scrub_page_at(&self, x_dip: f32, total_pages: usize) -> usize {
        if total_pages <= 1 || self.scrub_rect.w <= 1.0 {
            return 0;
        }
        let frac = ((x_dip - self.scrub_rect.x) / self.scrub_rect.w).clamp(0.0, 1.0);
        ((frac * (total_pages - 1) as f32).round() as usize).min(total_pages - 1)
    }

    pub fn draw(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        self.draw_titlebar(p, fmts, model);
        self.draw_toolbar(p, fmts, model);
        self.draw_thumb_strip(p, fmts, model);
        self.draw_pill_bar(p, fmts, model);
        self.draw_exif_hud(p, fmts, model);
        self.draw_toast(p, fmts, model);
    }

    fn draw_titlebar(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        if self.titlebar_rect.h <= 0.0 {
            return;
        }
        p.fill_rect(self.titlebar_rect, COLOR_TITLEBAR);
        p.draw_app_logo_4tiles(10.0, 8.0, 16.0);

        let title_w = (self.titlebar_rect.w - 208.0).max(60.0);
        let title_r = RectF::new(34.0, 0.0, title_w, TITLEBAR_H_DIP);
        p.draw_text(&model.title_text, title_r, &fmts.normal_left, COLOR_TEXT);

        for btn in &self.buttons {
            if matches!(
                btn.target,
                HitTarget::WinFullscreen
                    | HitTarget::WinMinimize
                    | HitTarget::WinMaximize
                    | HitTarget::WinClose
            ) {
                p.draw_button(
                    btn.rect,
                    btn.label,
                    &fmts.normal_center,
                    model.hovered == btn.target,
                    btn.active,
                    btn.danger_hover,
                );
            }
        }
    }

    fn draw_toolbar(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        if self.toolbar_rect.h <= 0.0 {
            return;
        }
        p.fill_rect(self.toolbar_rect, COLOR_TOOLBAR);
        p.draw_line(
            0.0,
            self.toolbar_rect.bottom() - 0.5,
            self.toolbar_rect.w,
            self.toolbar_rect.bottom() - 0.5,
            1.0,
            COLOR_DIVIDER,
        );
        for btn in &self.buttons {
            if is_top_button(btn.target) {
                p.draw_button(
                    btn.rect,
                    btn.label,
                    &fmts.small_center,
                    model.hovered == btn.target,
                    btn.active,
                    false,
                );
            }
        }
    }

    fn draw_pill_bar(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        if self.pill_rect.w <= 0.0 {
            return;
        }
        p.fill_rounded(self.pill_rect, 18.0, COLOR_PILL_BG);
        p.stroke_rounded(self.pill_rect, 18.0, 1.0, COLOR_PILL_BORDER);

        // Vertical separators between icon groups.
        let sep_y1 = self.pill_rect.y + 10.0;
        let sep_y2 = self.pill_rect.bottom() - 10.0;
        p.draw_line(
            self.pill_rect.x + 74.0,
            sep_y1,
            self.pill_rect.x + 74.0,
            sep_y2,
            1.0,
            COLOR_DIVIDER,
        );
        p.draw_line(
            self.pill_rect.x + 206.0,
            sep_y1,
            self.pill_rect.x + 206.0,
            sep_y2,
            1.0,
            COLOR_DIVIDER,
        );

        for btn in &self.buttons {
            if is_pill_button(btn.target) {
                p.draw_button(
                    btn.rect,
                    btn.label,
                    &fmts.small_center,
                    model.hovered == btn.target,
                    btn.active,
                    false,
                );
            }
        }

        let frac = if model.total_pages > 1 {
            model.page_index as f32 / (model.total_pages - 1) as f32
        } else {
            0.0
        };
        p.draw_slider(
            self.scrub_rect,
            frac,
            model.hovered == HitTarget::PillScrubBar,
        );

        if let Some((hover_idx, hover_x)) = model.scrub_hover_page {
            let tip = format!("{} / {}", hover_idx + 1, model.total_pages.max(1));
            let tip_rect = RectF::new(
                (hover_x - 36.0).max(8.0),
                self.pill_rect.y - 28.0,
                72.0,
                22.0,
            );
            p.fill_rounded(tip_rect, 6.0, COLOR_HUD_BG);
            p.stroke_rounded(tip_rect, 6.0, 1.0, COLOR_PILL_BORDER);
            p.draw_text(&tip, tip_rect, &fmts.small_center, COLOR_TEXT_HOVER);
        }
    }

    fn draw_thumb_strip(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        let Some(strip_r) = self.thumb_strip_rect else {
            return;
        };
        p.fill_rounded(strip_r, 10.0, COLOR_HUD_BG);
        p.stroke_rounded(strip_r, 10.0, 1.0, COLOR_PILL_BORDER);

        for &(idx, rect) in &self.thumb_items {
            let selected = idx == model.page_index;
            let hovered = model.hovered == HitTarget::ThumbItem(idx);
            let bg = if selected {
                rgba_u8(0x4D, 0xA3, 0xFF, 55)
            } else if hovered {
                rgba_u8(0xFF, 0xFF, 0xFF, 24)
            } else {
                rgba_u8(0x2D, 0x2D, 0x2D, 255)
            };
            p.fill_rounded(rect, 5.0, bg);
            if selected {
                p.stroke_rounded(rect, 5.0, 1.5, COLOR_ACCENT);
            }
            let num_label = format!("{}", idx + 1);
            p.draw_text(
                &num_label,
                RectF::new(rect.x, rect.y + 8.0, rect.w, 26.0),
                &fmts.normal_center,
                if selected {
                    COLOR_TEXT_HOVER
                } else {
                    COLOR_TEXT
                },
            );
            if let Some((_, name)) = model.thumb_names.iter().find(|(i, _)| *i == idx) {
                p.draw_text(
                    name,
                    RectF::new(rect.x + 4.0, rect.bottom() - 22.0, rect.w - 8.0, 18.0),
                    &fmts.small_center,
                    COLOR_TEXT_MUTED,
                );
            }
        }
    }

    fn draw_exif_hud(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        if !model.show_exif || model.exif_lines.is_empty() {
            return;
        }
        let top = if model.top_visible {
            self.toolbar_rect.bottom() + 10.0
        } else if model.is_fullscreen {
            12.0
        } else {
            TITLEBAR_H_DIP + 10.0
        };
        let line_h = 19.0;
        let box_h = 18.0 + (model.exif_lines.len() as f32) * line_h;
        let hud = RectF::new(14.0, top, 340.0, box_h);
        p.fill_rounded(hud, 8.0, COLOR_HUD_BG);
        p.stroke_rounded(hud, 8.0, 1.0, COLOR_PILL_BORDER);

        for (i, line) in model.exif_lines.iter().enumerate() {
            let r = RectF::new(
                hud.x + 12.0,
                hud.y + 9.0 + i as f32 * line_h,
                hud.w - 24.0,
                line_h,
            );
            p.draw_text(line, r, &fmts.hud_left, COLOR_TEXT);
        }
    }

    fn draw_toast(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        let Some(msg) = &model.toast_text else {
            return;
        };
        let w = 320.0;
        let x = ((self.titlebar_rect.w.max(640.0) - w) * 0.5).max(16.0);
        let y = if model.top_visible { 72.0 } else { 44.0 };
        let r = RectF::new(x, y, w, 30.0);
        p.fill_rounded(r, 14.0, COLOR_HUD_BG);
        p.stroke_rounded(r, 14.0, 1.0, COLOR_ACCENT);
        p.draw_text(msg, r, &fmts.small_center, COLOR_TEXT_HOVER);
    }
}

fn push_titlebar_buttons(buttons: &mut Vec<OverlayButton>, width_dip: f32, model: &OverlayModel) {
    let bw = 42.0;
    let bh = TITLEBAR_H_DIP;
    let items = [
        (HitTarget::WinFullscreen, "↗", false, false),
        (HitTarget::WinMinimize, "─", false, false),
        (
            HitTarget::WinMaximize,
            if model.is_maximized { "❐" } else { "□" },
            false,
            false,
        ),
        (HitTarget::WinClose, "×", false, true),
    ];
    let start_x = (width_dip - bw * items.len() as f32).max(160.0);
    for (i, (target, label, active, danger)) in items.into_iter().enumerate() {
        buttons.push(OverlayButton {
            target,
            rect: RectF::new(start_x + i as f32 * bw, 0.0, bw, bh),
            label,
            active,
            danger_hover: danger,
        });
    }
}

fn push_toolbar_buttons(
    buttons: &mut Vec<OverlayButton>,
    width_dip: f32,
    y: f32,
    model: &OverlayModel,
    cfg: &AppConfig,
) {
    buttons.push(OverlayButton {
        target: HitTarget::TopFile,
        rect: RectF::new(6.0, y + 2.0, 48.0, TOOLBAR_H_DIP - 4.0),
        label: "檔案",
        active: false,
        danger_hover: false,
    });

    let right_specs: [(HitTarget, &str, f32, bool); 8] = [
        (HitTarget::TopBookmark, "書籤", 44.0, model.bookmarked),
        (
            HitTarget::TopGroup,
            "群組",
            44.0,
            model.view_mode != ViewMode::Single,
        ),
        (HitTarget::TopZoom, "縮放", 44.0, false),
        (HitTarget::TopHdr, "HDR", 42.0, model.hdr_active),
        (HitTarget::TopImage, "影像", 44.0, model.show_exif),
        (
            HitTarget::TopSlideshow,
            "幻燈放映",
            64.0,
            model.slideshow_active,
        ),
        (HitTarget::TopCopyTo, "複製到", 52.0, false),
        (HitTarget::TopPin, "📌", 28.0, cfg.view.pin_top_bar),
    ];
    let total_w: f32 = right_specs.iter().map(|s| s.2 + 4.0).sum();
    let mut x = (width_dip - total_w - 6.0).max(60.0);
    for (target, label, w, active) in right_specs {
        buttons.push(OverlayButton {
            target,
            rect: RectF::new(x, y + 2.0, w, TOOLBAR_H_DIP - 4.0),
            label,
            active,
            danger_hover: false,
        });
        x += w + 4.0;
    }
}

fn build_pill_bar(
    buttons: &mut Vec<OverlayButton>,
    width_dip: f32,
    height_dip: f32,
    model: &OverlayModel,
    cfg: &AppConfig,
) -> (RectF, RectF) {
    let pill_w = (width_dip - 48.0).clamp(420.0, 620.0);
    let pill_x = ((width_dip - pill_w) * 0.5).max(8.0);
    let pill_y = (height_dip - PILL_H_DIP - PILL_MARGIN_BOTTOM_DIP).max(TITLEBAR_H_DIP + 36.0);
    let pill_rect = RectF::new(pill_x, pill_y, pill_w, PILL_H_DIP);

    let by = pill_y + 5.0;
    let bh = 28.0;
    let specs: [(HitTarget, &str, f32, f32, bool); 9] = [
        (HitTarget::PillOpen, "🖼", 10.0, 28.0, false),
        (HitTarget::PillThumbs, "☰", 42.0, 28.0, model.show_thumbs),
        (HitTarget::PillZoomOut, "−", 80.0, 28.0, false),
        (HitTarget::PillZoomToggle, "🔍", 110.0, 28.0, false),
        (HitTarget::PillZoomIn, "+", 140.0, 28.0, false),
        (HitTarget::PillRotateCw, "↻", 170.0, 28.0, false),
        (HitTarget::PillPrev, "<", 212.0, 26.0, false),
        (HitTarget::PillNext, ">", 240.0, 26.0, false),
        (
            HitTarget::PillPin,
            "📌",
            pill_w - 36.0,
            28.0,
            cfg.view.pin_bottom_bar,
        ),
    ];
    for (target, label, dx, w, active) in specs {
        buttons.push(OverlayButton {
            target,
            rect: RectF::new(pill_x + dx, by, w, bh),
            label,
            active,
            danger_hover: false,
        });
    }

    let scrub_x = pill_x + 274.0;
    let scrub_w = (pill_w - 274.0 - 44.0).max(60.0);
    let scrub_rect = RectF::new(scrub_x, pill_y + 7.0, scrub_w, 24.0);
    (pill_rect, scrub_rect)
}

fn build_thumb_strip(
    width_dip: f32,
    height_dip: f32,
    model: &OverlayModel,
) -> (Option<RectF>, Vec<(usize, RectF)>) {
    let strip_w = (width_dip - 48.0).clamp(320.0, 820.0);
    let strip_x = ((width_dip - strip_w) * 0.5).max(8.0);
    let strip_y = (height_dip - PILL_H_DIP - PILL_MARGIN_BOTTOM_DIP - THUMB_STRIP_H_DIP - 8.0)
        .max(TITLEBAR_H_DIP + 36.0);
    let strip_rect = RectF::new(strip_x, strip_y, strip_w, THUMB_STRIP_H_DIP);

    let item_w = 78.0;
    let gap = 8.0;
    let max_slots = ((strip_w - 16.0) / (item_w + gap)).floor().max(1.0) as usize;
    let half = max_slots / 2;
    let start = model
        .page_index
        .saturating_sub(half)
        .min(model.total_pages.saturating_sub(max_slots));
    let end = (start + max_slots).min(model.total_pages);

    let mut items = Vec::with_capacity(end.saturating_sub(start));
    for (slot, page_idx) in (start..end).enumerate() {
        let rx = strip_x + 8.0 + slot as f32 * (item_w + gap);
        items.push((
            page_idx,
            RectF::new(rx, strip_y + 10.0, item_w, THUMB_STRIP_H_DIP - 20.0),
        ));
    }
    (Some(strip_rect), items)
}

const fn is_top_button(t: HitTarget) -> bool {
    matches!(
        t,
        HitTarget::TopFile
            | HitTarget::TopBookmark
            | HitTarget::TopGroup
            | HitTarget::TopZoom
            | HitTarget::TopHdr
            | HitTarget::TopImage
            | HitTarget::TopSlideshow
            | HitTarget::TopCopyTo
            | HitTarget::TopPin
    )
}

const fn is_pill_button(t: HitTarget) -> bool {
    matches!(
        t,
        HitTarget::PillOpen
            | HitTarget::PillThumbs
            | HitTarget::PillZoomOut
            | HitTarget::PillZoomToggle
            | HitTarget::PillZoomIn
            | HitTarget::PillRotateCw
            | HitTarget::PillPrev
            | HitTarget::PillNext
            | HitTarget::PillPin
    )
}
