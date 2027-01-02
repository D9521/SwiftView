//! BandiView-style responsive Direct2D overlay: custom title bar, pinnable top toolbar,
//! large comfortable floating bottom pill bar with crisp vector icons & recessed scrub bar,
//! expandable thumbnail strip, and EXIF HUD.

use swiftview_core::config::AppConfig;
use swiftview_core::viewport::ViewMode;

use crate::icons::IconKind;
use crate::thumb_strip::{
    ThumbRenderCtx, ThumbStripLayout, compute_thumb_strip_layout, draw_thumb_strip,
};
use crate::widgets::{
    COLOR_ACCENT, COLOR_DIVIDER, COLOR_HUD_BG, COLOR_PILL_BG, COLOR_PILL_BORDER, COLOR_TEXT,
    COLOR_TEXT_HOVER, COLOR_TITLEBAR, COLOR_TOOLBAR, RectF, UiPainter, UiTextFormats,
};

pub use crate::thumb_strip::THUMB_STRIP_H_DIP;

pub const TITLEBAR_H_DIP: f32 = 34.0;
pub const TOOLBAR_H_DIP: f32 = 32.0;
pub const BASE_PILL_H_DIP: f32 = 48.0;
pub const PILL_MARGIN_BOTTOM_DIP: f32 = 18.0;
pub const TOP_REVEAL_ZONE_DIP: f32 = 76.0;
pub const BOTTOM_REVEAL_ZONE_DIP: f32 = 108.0;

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
    ToolbarBg,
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
    PillBg,
    ThumbStripBg,
    ThumbItem(usize),
}

#[derive(Debug, Clone)]
pub struct OverlayButton {
    pub target: HitTarget,
    pub rect: RectF,
    pub label: &'static str,
    pub icon: Option<IconKind>,
    pub icon_size: f32,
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
    pub multipage_info: Option<(usize, usize)>,
    pub view_mode: ViewMode,
    pub hdr_active: bool,
    pub bookmarked: bool,
    pub slideshow_active: bool,
    pub show_thumbs: bool,
    pub show_exif: bool,
    pub exif_lines: Vec<String>,
    pub secondary_exif_lines: Vec<String>,
    pub toast_text: Option<String>,
    pub top_visible: bool,
    pub bottom_visible: bool,
    pub hovered: HitTarget,
    pub scrub_hover_page: Option<(usize, f32)>,
    pub thumb_scroll_start: Option<usize>,
    pub thumb_names: Vec<(usize, String)>,
}

/// Computed layout rectangles in DIPs for hit-testing and painting.
pub struct OverlayLayout {
    pub width_dip: f32,
    pub titlebar_rect: RectF,
    pub toolbar_rect: RectF,
    pub pill_rect: RectF,
    pub pill_sep_xs: [f32; 2],
    pub scrub_rect: RectF,
    pub thumb_strip: Option<ThumbStripLayout>,
    pub buttons: Vec<OverlayButton>,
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

        let (pill_rect, scrub_rect, pill_sep_xs) = if model.bottom_visible {
            build_pill_bar(&mut buttons, width_dip, height_dip, model, cfg)
        } else {
            (RectF::default(), RectF::default(), [0.0, 0.0])
        };

        let top_clearance = if model.top_visible {
            toolbar_rect.bottom()
        } else {
            titlebar_rect.bottom()
        };
        let thumb_strip = if model.show_thumbs && model.total_pages > 0 {
            compute_thumb_strip_layout(
                width_dip,
                top_clearance,
                pill_rect.y,
                model.page_index,
                model.total_pages,
                model.thumb_scroll_start,
            )
        } else {
            None
        };

        Self {
            width_dip,
            titlebar_rect,
            toolbar_rect,
            pill_rect,
            pill_sep_xs,
            scrub_rect,
            thumb_strip,
            buttons,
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
        if self.pill_rect.w > 0.0 && self.pill_rect.contains(x_dip, y_dip) {
            return HitTarget::PillBg;
        }
        if let Some(strip) = &self.thumb_strip
            && let Some(hit) = strip.hit_test(x_dip, y_dip)
        {
            return hit;
        }
        if self.toolbar_rect.h > 0.0 && self.toolbar_rect.contains(x_dip, y_dip) {
            return HitTarget::ToolbarBg;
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

    pub fn draw(
        &self,
        p: &UiPainter<'_>,
        fmts: &UiTextFormats,
        model: &OverlayModel,
        thumb_ctx: Option<&mut ThumbRenderCtx<'_>>,
    ) {
        self.draw_titlebar(p, fmts, model);
        self.draw_toolbar(p, fmts, model);
        if let Some(strip) = &self.thumb_strip {
            draw_thumb_strip(strip, self.width_dip, p, fmts, model, thumb_ctx);
        }
        self.draw_pill_bar(p, fmts, model);
        self.draw_exif_hud(p, fmts, model);
        self.draw_toast(p, fmts, model);
    }

    fn draw_titlebar(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        if self.titlebar_rect.h <= 0.0 {
            return;
        }
        p.fill_rect(self.titlebar_rect, COLOR_TITLEBAR);
        p.draw_app_logo_4tiles(11.0, 9.0, 16.0);

        let caption_total_w = 46.0 * 4.0;
        let title_w = (self.titlebar_rect.w - caption_total_w - 42.0).max(40.0);
        let title_r = RectF::new(36.0, 0.0, title_w, TITLEBAR_H_DIP);
        p.draw_text(&model.title_text, title_r, &fmts.normal_left, COLOR_TEXT);

        for btn in &self.buttons {
            if is_caption_button(btn.target)
                && let Some(icon) = btn.icon
            {
                p.draw_icon_button(
                    btn.rect,
                    icon,
                    btn.icon_size,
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
            if !is_top_button(btn.target) {
                continue;
            }
            if let Some(icon) = btn.icon {
                p.draw_icon_button(
                    btn.rect,
                    icon,
                    btn.icon_size,
                    model.hovered == btn.target,
                    btn.active,
                    false,
                );
            } else {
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
        let radius = self.pill_rect.h * 0.5;
        p.fill_rounded(self.pill_rect, radius, COLOR_PILL_BG);
        p.stroke_rounded(self.pill_rect, radius, 1.0, COLOR_PILL_BORDER);

        let sep_y1 = self.pill_rect.y + 11.0;
        let sep_y2 = self.pill_rect.bottom() - 11.0;
        for sx in self.pill_sep_xs {
            if sx > self.pill_rect.x {
                p.draw_line(sx, sep_y1, sx, sep_y2, 1.0, COLOR_DIVIDER);
            }
        }

        for btn in &self.buttons {
            if is_pill_button(btn.target)
                && let Some(icon) = btn.icon
            {
                p.draw_icon_button(
                    btn.rect,
                    icon,
                    btn.icon_size,
                    model.hovered == btn.target,
                    btn.active,
                    false,
                );
            }
        }

        if self.scrub_rect.w > 18.0 {
            let frac = if model.total_pages > 1 {
                model.page_index as f32 / (model.total_pages - 1) as f32
            } else {
                0.0
            };
            p.draw_scrub_bar(
                self.scrub_rect,
                frac,
                model.total_pages > 0,
                model.hovered == HitTarget::PillScrubBar,
            );
        }

        self.draw_pill_badge(p, fmts, model);
    }

    fn draw_pill_badge(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        if let Some((hover_idx, hover_x)) = model.scrub_hover_page {
            let tip = format!("{} / {}", hover_idx + 1, model.total_pages.max(1));
            let tip_rect = RectF::new(
                (hover_x - 38.0).max(8.0),
                self.pill_rect.y - 30.0,
                76.0,
                24.0,
            );
            p.fill_rounded(tip_rect, 6.0, COLOR_HUD_BG);
            p.stroke_rounded(tip_rect, 6.0, 1.0, COLOR_PILL_BORDER);
            p.draw_text(&tip, tip_rect, &fmts.small_center, COLOR_TEXT_HOVER);
            return;
        }
        if let Some((sub_idx, sub_total)) = model.multipage_info {
            let label = format!("頁 {} / {}", sub_idx + 1, sub_total);
            let badge_w = 82.0;
            let badge_x = (self.pill_rect.x + (self.pill_rect.w - badge_w) * 0.5)
                .clamp(8.0, (self.width_dip - badge_w - 8.0).max(8.0));
            let badge_rect = RectF::new(badge_x, self.pill_rect.y - 30.0, badge_w, 24.0);
            p.fill_rounded(badge_rect, 12.0, COLOR_HUD_BG);
            p.stroke_rounded(badge_rect, 12.0, 1.0, COLOR_ACCENT);
            p.draw_text(&label, badge_rect, &fmts.small_center, COLOR_TEXT_HOVER);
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
        let has_dual = !model.secondary_exif_lines.is_empty();
        let hud_w = if has_dual {
            ((self.width_dip - 42.0) * 0.5).clamp(210.0, 340.0)
        } else {
            (self.width_dip - 28.0).clamp(240.0, 360.0)
        };
        draw_exif_card(p, fmts, 14.0, top, hud_w, &model.exif_lines);
        if has_dual {
            let right_x = (self.width_dip - 14.0 - hud_w).max(14.0 + hud_w + 10.0);
            if right_x + hud_w <= self.width_dip + 1.0 {
                draw_exif_card(p, fmts, right_x, top, hud_w, &model.secondary_exif_lines);
            }
        }
    }

    fn draw_toast(&self, p: &UiPainter<'_>, fmts: &UiTextFormats, model: &OverlayModel) {
        let Some(msg) = &model.toast_text else {
            return;
        };
        let w = (self.width_dip - 32.0).clamp(220.0, 360.0);
        let x = ((self.width_dip - w) * 0.5).max(16.0);
        let y = if model.top_visible { 78.0 } else { 48.0 };
        let r = RectF::new(x, y, w, 32.0);
        p.fill_rounded(r, 15.0, COLOR_HUD_BG);
        p.stroke_rounded(r, 15.0, 1.0, COLOR_ACCENT);
        p.draw_text(msg, r, &fmts.small_center, COLOR_TEXT_HOVER);
    }
}

fn draw_exif_card(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    x: f32,
    y: f32,
    w: f32,
    lines: &[String],
) {
    let line_h = 20.0;
    let box_h = 18.0 + (lines.len() as f32) * line_h;
    let hud = RectF::new(x, y, w, box_h);
    p.fill_rounded(hud, 8.0, COLOR_HUD_BG);
    p.stroke_rounded(hud, 8.0, 1.0, COLOR_PILL_BORDER);

    for (i, line) in lines.iter().enumerate() {
        let r = RectF::new(
            hud.x + 12.0,
            hud.y + 9.0 + i as f32 * line_h,
            hud.w - 24.0,
            line_h,
        );
        p.draw_text(line, r, &fmts.hud_left, COLOR_TEXT);
    }
}

fn push_titlebar_buttons(buttons: &mut Vec<OverlayButton>, width_dip: f32, model: &OverlayModel) {
    let bw = 46.0;
    let bh = TITLEBAR_H_DIP;
    let items = [
        (HitTarget::WinFullscreen, IconKind::Fullscreen, 12.0, false),
        (HitTarget::WinMinimize, IconKind::Minimize, 11.0, false),
        (
            HitTarget::WinMaximize,
            if model.is_maximized {
                IconKind::Restore
            } else {
                IconKind::Maximize
            },
            11.0,
            false,
        ),
        (HitTarget::WinClose, IconKind::Close, 11.5, true),
    ];
    // Anchor strictly to right edge so caption buttons NEVER clip off-screen on narrow windows.
    let start_x = (width_dip - bw * items.len() as f32).max(0.0);
    for (i, (target, icon, icon_size, danger)) in items.into_iter().enumerate() {
        buttons.push(OverlayButton {
            target,
            rect: RectF::new(start_x + i as f32 * bw, 0.0, bw, bh),
            label: "",
            icon: Some(icon),
            icon_size,
            active: false,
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
    let bh = TOOLBAR_H_DIP - 4.0;
    let by = y + 2.0;
    let file_w = 50.0;
    buttons.push(OverlayButton {
        target: HitTarget::TopFile,
        rect: RectF::new(6.0, by, file_w, bh),
        label: "檔案",
        icon: None,
        icon_size: 0.0,
        active: false,
        danger_hover: false,
    });

    // Pin button always anchors at far right; remaining items lay out right-to-left while space permits.
    let pin_w = 32.0;
    let pin_x = (width_dip - pin_w - 6.0).max(file_w + 12.0);
    buttons.push(OverlayButton {
        target: HitTarget::TopPin,
        rect: RectF::new(pin_x, by, pin_w, bh),
        label: "",
        icon: Some(IconKind::Pin),
        icon_size: 13.5,
        active: cfg.view.pin_top_bar,
        danger_hover: false,
    });

    let right_specs: [(HitTarget, &str, f32, bool); 7] = [
        (HitTarget::TopCopyTo, "複製到", 56.0, false),
        (
            HitTarget::TopSlideshow,
            "幻燈放映",
            68.0,
            model.slideshow_active,
        ),
        (HitTarget::TopImage, "影像", 46.0, model.show_exif),
        (HitTarget::TopHdr, "HDR", 46.0, model.hdr_active),
        (HitTarget::TopZoom, "縮放", 46.0, false),
        (
            HitTarget::TopGroup,
            "群組",
            46.0,
            model.view_mode != ViewMode::Single,
        ),
        (HitTarget::TopBookmark, "書籤", 46.0, model.bookmarked),
    ];

    let min_x = file_w + 14.0;
    let mut cursor_right = pin_x - 4.0;
    for (target, label, w, active) in right_specs {
        let bx = cursor_right - w;
        if bx < min_x {
            break;
        }
        buttons.push(OverlayButton {
            target,
            rect: RectF::new(bx, by, w, bh),
            label,
            icon: None,
            icon_size: 0.0,
            active,
            danger_hover: false,
        });
        cursor_right = bx - 4.0;
    }
}

fn build_pill_bar(
    buttons: &mut Vec<OverlayButton>,
    width_dip: f32,
    height_dip: f32,
    model: &OverlayModel,
    cfg: &AppConfig,
) -> (RectF, RectF, [f32; 2]) {
    let user_scale = cfg.view.pill_scale.scale_factor();
    let eff_scale = user_scale * ((width_dip - 24.0) / 520.0).clamp(0.72, 1.0);
    let pill_h = (BASE_PILL_H_DIP * eff_scale).clamp(38.0, 58.0);
    let btn_s = (pill_h - 8.0).clamp(30.0, 48.0);
    let icon_s = (btn_s * 0.50).clamp(15.0, 23.0);
    let gap = (3.0 * eff_scale).max(2.0);
    let pad_x = (12.0 * eff_scale).max(8.0);
    let sep_gap = (12.0 * eff_scale).max(8.0);

    let fixed_w = pad_x * 2.0 + btn_s * 9.0 + gap * 7.0 + sep_gap * 2.0 + 16.0;
    let pill_w = (740.0 * user_scale)
        .max(fixed_w + 180.0)
        .min((width_dip - 24.0).max(fixed_w));
    let pill_x = ((width_dip - pill_w) * 0.5).max(8.0);
    let pill_y = (height_dip - pill_h - PILL_MARGIN_BOTTOM_DIP).max(TITLEBAR_H_DIP + 36.0);
    let pill_rect = RectF::new(pill_x, pill_y, pill_w, pill_h);
    let by = pill_y + (pill_h - btn_s) * 0.5;

    let m = PillMetrics {
        start_x: pill_x + pad_x,
        by,
        btn_s,
        icon_s,
        gap,
        sep_gap,
    };
    let (end_x, seps) = push_pill_left_groups(buttons, m, model.show_thumbs);
    let pin_x = pill_rect.right() - pad_x - btn_s;
    buttons.push(pill_icon_btn(
        HitTarget::PillPin,
        RectF::new(pin_x, by, btn_s, btn_s),
        IconKind::Pin,
        icon_s * 0.92,
        cfg.view.pin_bottom_bar,
    ));
    let scrub_x = end_x + 6.0;
    let scrub_rect = RectF::new(scrub_x, by, (pin_x - scrub_x - 10.0).max(0.0), btn_s);
    (pill_rect, scrub_rect, seps)
}

#[derive(Clone, Copy)]
struct PillMetrics {
    start_x: f32,
    by: f32,
    btn_s: f32,
    icon_s: f32,
    gap: f32,
    sep_gap: f32,
}

fn pill_icon_btn(
    target: HitTarget,
    rect: RectF,
    icon: IconKind,
    icon_size: f32,
    active: bool,
) -> OverlayButton {
    OverlayButton {
        target,
        rect,
        label: "",
        icon: Some(icon),
        icon_size,
        active,
        danger_hover: false,
    }
}

fn push_pill_left_groups(
    buttons: &mut Vec<OverlayButton>,
    m: PillMetrics,
    show_thumbs: bool,
) -> (f32, [f32; 2]) {
    let mut x = m.start_x;
    let step = m.btn_s + m.gap;
    let groups: [&[(HitTarget, IconKind, bool)]; 3] = [
        &[
            (HitTarget::PillOpen, IconKind::OpenImage, false),
            (HitTarget::PillThumbs, IconKind::ThumbList, show_thumbs),
        ],
        &[
            (HitTarget::PillZoomOut, IconKind::ZoomOut, false),
            (HitTarget::PillZoomToggle, IconKind::ZoomSearch, false),
            (HitTarget::PillZoomIn, IconKind::ZoomIn, false),
            (HitTarget::PillRotateCw, IconKind::RotateCw, false),
        ],
        &[
            (HitTarget::PillPrev, IconKind::Prev, false),
            (HitTarget::PillNext, IconKind::Next, false),
        ],
    ];
    let mut seps = [0.0f32; 2];
    for (gi, grp) in groups.iter().enumerate() {
        for &(target, icon, active) in *grp {
            buttons.push(pill_icon_btn(
                target,
                RectF::new(x, m.by, m.btn_s, m.btn_s),
                icon,
                m.icon_s,
                active,
            ));
            x += step;
        }
        if gi < 2 {
            seps[gi] = x + (m.sep_gap - m.gap) * 0.5;
            x += m.sep_gap;
        }
    }
    (x, seps)
}

const fn is_caption_button(t: HitTarget) -> bool {
    matches!(
        t,
        HitTarget::WinFullscreen
            | HitTarget::WinMinimize
            | HitTarget::WinMaximize
            | HitTarget::WinClose
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_model() -> OverlayModel {
        OverlayModel {
            title_text: "test.jpg [1/10] (2896x4096) - 26%".to_owned(),
            is_maximized: false,
            is_fullscreen: false,
            has_image: true,
            page_index: 0,
            total_pages: 10,
            multipage_info: None,
            view_mode: ViewMode::Single,
            hdr_active: false,
            bookmarked: false,
            slideshow_active: false,
            show_thumbs: false,
            show_exif: false,
            exif_lines: Vec::new(),
            secondary_exif_lines: Vec::new(),
            toast_text: None,
            top_visible: true,
            bottom_visible: true,
            hovered: HitTarget::None,
            scrub_hover_page: None,
            thumb_scroll_start: None,
            thumb_names: Vec::new(),
        }
    }

    #[test]
    fn narrow_window_keeps_caption_toolbar_and_pill_inside_bounds() {
        let cfg = AppConfig::default();
        let model = sample_model();
        let layout = OverlayLayout::compute(520.0, 360.0, &model, &cfg);

        // All 4 caption buttons exist and stay strictly inside [0..520].
        for target in [
            HitTarget::WinFullscreen,
            HitTarget::WinMinimize,
            HitTarget::WinMaximize,
            HitTarget::WinClose,
        ] {
            let btn = layout.buttons.iter().find(|b| b.target == target).unwrap();
            assert!(btn.rect.x >= 0.0 && btn.rect.right() <= 520.5);
        }

        // Bottom pill bar stays visible and fully inside [0..520, 0..360].
        assert!(layout.pill_rect.w > 200.0);
        assert!(layout.pill_rect.x >= 0.0 && layout.pill_rect.right() <= 520.5);
        assert!(layout.pill_rect.y >= 0.0 && layout.pill_rect.bottom() <= 360.5);
    }

    #[test]
    fn standard_window_pill_buttons_are_large_and_comfortable() {
        let cfg = AppConfig::default();
        let model = sample_model();
        let layout = OverlayLayout::compute(1280.0, 820.0, &model, &cfg);

        assert!(layout.pill_rect.h >= 46.0);
        let open_btn = layout
            .buttons
            .iter()
            .find(|b| b.target == HitTarget::PillOpen)
            .unwrap();
        assert!(open_btn.rect.w >= 38.0 && open_btn.rect.h >= 38.0);
    }

    #[test]
    fn expanded_thumb_strip_fits_cleanly_in_narrow_and_standard_windows() {
        let cfg = AppConfig::default();
        let mut model = sample_model();
        model.show_thumbs = true;
        model.total_pages = 80;
        model.page_index = 35;

        for (w, h) in [(520.0, 360.0), (1280.0, 820.0)] {
            let layout = OverlayLayout::compute(w, h, &model, &cfg);
            let strip = layout.thumb_strip.as_ref().unwrap();
            assert!(strip.strip_rect.x >= 0.0 && strip.strip_rect.right() <= w + 0.5);
            assert!(strip.strip_rect.y >= layout.toolbar_rect.bottom());
            assert!(strip.strip_rect.bottom() <= layout.pill_rect.y);
            assert!(!strip.items.is_empty());
        }
    }

    #[test]
    fn pill_gaps_and_toolbar_background_do_not_leak_to_canvas() {
        let cfg = AppConfig::default();
        let model = sample_model();
        let layout = OverlayLayout::compute(1280.0, 820.0, &model, &cfg);

        let prev_btn = layout
            .buttons
            .iter()
            .find(|b| b.target == HitTarget::PillPrev)
            .unwrap();
        let next_btn = layout
            .buttons
            .iter()
            .find(|b| b.target == HitTarget::PillNext)
            .unwrap();

        // Midpoint of gap between `<` and `>` belongs to pill background, not canvas.
        let gap_x = (prev_btn.rect.right() + next_btn.rect.x) * 0.5;
        let mid_y = prev_btn.rect.y + prev_btn.rect.h * 0.5;
        assert_eq!(layout.hit_test(gap_x, mid_y), HitTarget::PillBg);

        // Left padding inside rounded pill bar is absorbed by PillBg.
        assert_eq!(
            layout.hit_test(layout.pill_rect.x + 2.0, mid_y),
            HitTarget::PillBg
        );

        // Empty center of the top toolbar is absorbed by ToolbarBg.
        let tb_y = layout.toolbar_rect.y + layout.toolbar_rect.h * 0.5;
        assert_eq!(layout.hit_test(240.0, tb_y), HitTarget::ToolbarBg);

        // Open canvas center still resolves to HitTarget::None.
        assert_eq!(layout.hit_test(640.0, 410.0), HitTarget::None);
    }
}
