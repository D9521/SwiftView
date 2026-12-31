//! Shared Direct2D lightweight UI primitives reused by overlay, dark context menu, and F5 settings.

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1DeviceContext,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, IDWriteFactory, IDWriteFontCollection,
    IDWriteTextFormat,
};
use windows::core::{BOOL, PCWSTR, Result as WinResult};
use windows_numerics::Vector2;

use crate::icons::{IconKind, draw_icon};

// Exact BandiView Dark Design Tokens
pub const COLOR_CANVAS_BG: D2D1_COLOR_F = rgba_u8(0x1E, 0x1E, 0x1E, 255);
pub const COLOR_TITLEBAR: D2D1_COLOR_F = rgba_u8(0x2B, 0x2B, 0x2B, 255);
pub const COLOR_TOOLBAR: D2D1_COLOR_F = rgba_u8(0x25, 0x25, 0x25, 255);
pub const COLOR_DIVIDER: D2D1_COLOR_F = rgba_u8(0x36, 0x36, 0x36, 255);
pub const COLOR_PILL_BG: D2D1_COLOR_F = rgba_u8(0x28, 0x28, 0x28, 236);
pub const COLOR_PILL_BORDER: D2D1_COLOR_F = rgba_u8(0x4E, 0x4E, 0x4E, 255);
pub const COLOR_TEXT: D2D1_COLOR_F = rgba_u8(0xDC, 0xDC, 0xDC, 255);
pub const COLOR_TEXT_MUTED: D2D1_COLOR_F = rgba_u8(0x90, 0x90, 0x90, 255);
pub const COLOR_TEXT_DISABLED: D2D1_COLOR_F = rgba_u8(0x62, 0x62, 0x62, 255);
pub const COLOR_TEXT_HOVER: D2D1_COLOR_F = rgba_u8(0xFF, 0xFF, 0xFF, 255);
pub const COLOR_HOVER_BG: D2D1_COLOR_F = rgba_u8(0xFF, 0xFF, 0xFF, 28);
pub const COLOR_CLOSE_HOVER: D2D1_COLOR_F = rgba_u8(0xE8, 0x11, 0x23, 255);
pub const COLOR_ACCENT: D2D1_COLOR_F = rgba_u8(0x3B, 0x99, 0xFC, 255);
pub const COLOR_PANEL_BG: D2D1_COLOR_F = rgba_u8(0x1C, 0x1C, 0x1C, 255);
pub const COLOR_SIDEBAR_BG: D2D1_COLOR_F = rgba_u8(0x18, 0x18, 0x18, 255);
pub const COLOR_CARD_BG: D2D1_COLOR_F = rgba_u8(0x25, 0x25, 0x25, 255);
pub const COLOR_CONTROL_BG: D2D1_COLOR_F = rgba_u8(0x34, 0x34, 0x34, 255);
pub const COLOR_HUD_BG: D2D1_COLOR_F = rgba_u8(0x18, 0x18, 0x18, 230);
pub const COLOR_MENU_BG: D2D1_COLOR_F = rgba_u8(0x26, 0x26, 0x26, 248);

#[must_use]
pub const fn rgba_u8(r: u8, g: u8, b: u8, a: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a: (a as f32) / 255.0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    #[must_use]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    #[must_use]
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    #[must_use]
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    #[must_use]
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }

    #[must_use]
    pub fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.right(),
            bottom: self.bottom(),
        }
    }
}

/// Preferred UI font families in priority order: Sarasa UI (更紗黑體 UI) first to match
/// SwiftView's Traditional Chinese (`zh-TW`) interface, followed by other Sarasa UI / Gothic
/// variants and built-in Windows UI fallbacks when Sarasa is not installed.
pub const UI_FONT_FAMILY_CANDIDATES: &[&str] = &[
    "Sarasa UI TC",
    "Sarasa UI HC",
    "Sarasa UI CL",
    "Sarasa UI SC",
    "Sarasa UI J",
    "Sarasa UI K",
    "Sarasa Gothic TC",
    "Sarasa Gothic SC",
    "Microsoft JhengHei UI",
    "Segoe UI",
];

const FALLBACK_UI_FONT_FAMILY: &str = "Microsoft JhengHei UI";

/// Resolves the highest-priority UI font family installed in the system DirectWrite collection.
#[must_use]
pub fn resolve_ui_font_family(dwrite: &IDWriteFactory) -> &'static str {
    let mut collection: Option<IDWriteFontCollection> = None;
    // SAFETY: Standard DirectWrite system font collection query with `check_for_updates = false`.
    if unsafe { dwrite.GetSystemFontCollection(&mut collection, false) }.is_err() {
        return FALLBACK_UI_FONT_FAMILY;
    }
    let Some(collection) = collection else {
        return FALLBACK_UI_FONT_FAMILY;
    };
    select_first_available_font(UI_FONT_FAMILY_CANDIDATES, |name| {
        font_family_exists(&collection, name)
    })
}

fn select_first_available_font(
    candidates: &[&'static str],
    mut exists: impl FnMut(&str) -> bool,
) -> &'static str {
    candidates
        .iter()
        .copied()
        .find(|name| exists(name))
        .unwrap_or(FALLBACK_UI_FONT_FAMILY)
}

fn font_family_exists(collection: &IDWriteFontCollection, family_name: &str) -> bool {
    let utf16: Vec<u16> = family_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut index = 0_u32;
    let mut exists = BOOL(0);
    // SAFETY: NUL-terminated UTF-16 font family name passed to DirectWrite `FindFamilyName`.
    let res = unsafe { collection.FindFamilyName(PCWSTR(utf16.as_ptr()), &mut index, &mut exists) };
    res.is_ok() && exists.as_bool()
}

/// Device-independent DirectWrite text formats shared by overlay, menus, and F5 settings.
/// Single-line formats enforce `DWRITE_TRIMMING_GRANULARITY_CHARACTER` ellipsis (`overflow: elide`),
/// and multi-line formats enforce clean word wrapping so text never overflows or collides.
pub struct UiTextFormats {
    pub font_family: &'static str,
    pub small_left: IDWriteTextFormat,
    pub small_center: IDWriteTextFormat,
    pub normal_left: IDWriteTextFormat,
    pub normal_center: IDWriteTextFormat,
    pub right_small: IDWriteTextFormat,
    pub bold_left: IDWriteTextFormat,
    pub hud_left: IDWriteTextFormat,
    pub wrap_muted: IDWriteTextFormat,
}

impl UiTextFormats {
    pub fn new(dwrite: &IDWriteFactory) -> WinResult<Self> {
        let font_family = resolve_ui_font_family(dwrite);
        Ok(Self {
            font_family,
            small_left: make_format(dwrite, font_family, 12.0, false, AlignH::Left, true, true)?,
            small_center: make_format(
                dwrite,
                font_family,
                12.5,
                false,
                AlignH::Center,
                true,
                true,
            )?,
            normal_left: make_format(dwrite, font_family, 13.0, false, AlignH::Left, true, true)?,
            normal_center: make_format(
                dwrite,
                font_family,
                13.5,
                false,
                AlignH::Center,
                true,
                true,
            )?,
            right_small: make_format(dwrite, font_family, 12.0, false, AlignH::Right, true, true)?,
            bold_left: make_format(dwrite, font_family, 16.0, true, AlignH::Left, true, true)?,
            hud_left: make_format(dwrite, font_family, 12.5, false, AlignH::Left, false, true)?,
            wrap_muted: make_format(dwrite, font_family, 12.0, false, AlignH::Left, false, false)?,
        })
    }
}

#[derive(Clone, Copy)]
enum AlignH {
    Left,
    Center,
    Right,
}

fn make_format(
    dwrite: &IDWriteFactory,
    font_family: &str,
    size: f32,
    bold: bool,
    align_h: AlignH,
    center_v: bool,
    elide_single_line: bool,
) -> WinResult<IDWriteTextFormat> {
    let font: Vec<u16> = font_family
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let locale: Vec<u16> = "zh-TW\0".encode_utf16().collect();
    let weight = if bold {
        DWRITE_FONT_WEIGHT_SEMI_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    // SAFETY: NUL-terminated UTF-16 font and locale strings passed to DirectWrite.
    let fmt = unsafe {
        dwrite.CreateTextFormat(
            PCWSTR(font.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(locale.as_ptr()),
        )?
    };
    let text_align = match align_h {
        AlignH::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
        AlignH::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
        AlignH::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
    };
    // SAFETY: Configuring alignment, wrapping, and ellipsis trimming on newly created text format.
    unsafe {
        fmt.SetTextAlignment(text_align)?;
        fmt.SetParagraphAlignment(if center_v {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        })?;
        if elide_single_line {
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _t = fmt.SetTrimming(&trim, Some(&sign));
            }
        } else {
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
        }
    }
    Ok(fmt)
}

/// Per-DeviceContext reusable solid brush (avoids per-frame COM allocations).
pub struct UiPainter<'a> {
    pub dc: &'a ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
}

impl<'a> UiPainter<'a> {
    pub fn new(dc: &'a ID2D1DeviceContext) -> WinResult<Self> {
        // SAFETY: Creating one mutable solid-color brush bound to `dc`.
        let brush = unsafe { dc.CreateSolidColorBrush(&COLOR_TEXT, None)? };
        Ok(Self { dc, brush })
    }

    fn brush_with(&self, color: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        // SAFETY: Updating solid brush color before drawing.
        unsafe { self.brush.SetColor(&color) };
        &self.brush
    }

    pub fn fill_rect(&self, rect: RectF, color: D2D1_COLOR_F) {
        let r = rect.to_d2d();
        let b = self.brush_with(color);
        // SAFETY: Valid D2D rect and brush on active context.
        unsafe { self.dc.FillRectangle(&r, b) };
    }

    pub fn stroke_rect(&self, rect: RectF, width: f32, color: D2D1_COLOR_F) {
        let r = rect.to_d2d();
        let b = self.brush_with(color);
        // SAFETY: Valid D2D rect and brush on active context.
        unsafe { self.dc.DrawRectangle(&r, b, width, None) };
    }

    pub fn fill_rounded(&self, rect: RectF, radius: f32, color: D2D1_COLOR_F) {
        let rr = D2D1_ROUNDED_RECT {
            rect: rect.to_d2d(),
            radiusX: radius,
            radiusY: radius,
        };
        let b = self.brush_with(color);
        // SAFETY: Valid rounded rect and brush on active context.
        unsafe { self.dc.FillRoundedRectangle(&rr, b) };
    }

    pub fn stroke_rounded(&self, rect: RectF, radius: f32, width: f32, color: D2D1_COLOR_F) {
        let rr = D2D1_ROUNDED_RECT {
            rect: rect.to_d2d(),
            radiusX: radius,
            radiusY: radius,
        };
        let b = self.brush_with(color);
        // SAFETY: Valid rounded rect and brush on active context.
        unsafe { self.dc.DrawRoundedRectangle(&rr, b, width, None) };
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, color: D2D1_COLOR_F) {
        let ellipse = D2D1_ELLIPSE {
            point: Vector2 { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        let b = self.brush_with(color);
        // SAFETY: Valid ellipse and brush on active context.
        unsafe { self.dc.FillEllipse(&ellipse, b) };
    }

    pub fn stroke_circle(&self, cx: f32, cy: f32, radius: f32, width: f32, color: D2D1_COLOR_F) {
        let ellipse = D2D1_ELLIPSE {
            point: Vector2 { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        let b = self.brush_with(color);
        // SAFETY: Valid ellipse and brush on active context.
        unsafe { self.dc.DrawEllipse(&ellipse, b, width, None) };
    }

    pub fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: D2D1_COLOR_F) {
        let b = self.brush_with(color);
        // SAFETY: Valid coordinates and brush on active context.
        unsafe {
            self.dc.DrawLine(
                Vector2 { x: x1, y: y1 },
                Vector2 { x: x2, y: y2 },
                b,
                width,
                None,
            );
        }
    }

    pub fn draw_text(&self, text: &str, rect: RectF, fmt: &IDWriteTextFormat, color: D2D1_COLOR_F) {
        if text.is_empty() {
            return;
        }
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let r = rect.to_d2d();
        let b = self.brush_with(color);
        // SAFETY: Drawing UTF-16 slice with valid DirectWrite text format and solid brush.
        unsafe {
            self.dc.DrawText(
                &utf16,
                fmt,
                &r,
                b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn draw_button(
        &self,
        rect: RectF,
        label: &str,
        fmt: &IDWriteTextFormat,
        hovered: bool,
        active: bool,
        danger_hover: bool,
    ) {
        if hovered {
            let bg = if danger_hover {
                COLOR_CLOSE_HOVER
            } else {
                COLOR_HOVER_BG
            };
            let radius = if danger_hover { 0.0 } else { 5.0 };
            self.fill_rounded(rect, radius, bg);
        } else if active {
            self.fill_rounded(rect, 5.0, rgba_u8(0x3B, 0x99, 0xFC, 42));
        }

        let fg = if active {
            COLOR_ACCENT
        } else if hovered {
            COLOR_TEXT_HOVER
        } else {
            COLOR_TEXT
        };
        self.draw_text(label, rect, fmt, fg);
    }

    pub fn draw_icon_button(
        &self,
        rect: RectF,
        icon: IconKind,
        icon_size: f32,
        hovered: bool,
        active: bool,
        danger_hover: bool,
    ) {
        if hovered {
            let bg = if danger_hover {
                COLOR_CLOSE_HOVER
            } else {
                COLOR_HOVER_BG
            };
            let radius = if danger_hover { 0.0 } else { 8.0 };
            self.fill_rounded(rect, radius, bg);
        } else if active {
            self.fill_rounded(rect, 8.0, rgba_u8(0x3B, 0x99, 0xFC, 42));
        }

        let fg = if active {
            COLOR_ACCENT
        } else if hovered {
            COLOR_TEXT_HOVER
        } else {
            COLOR_TEXT
        };
        draw_icon(self, rect, icon, icon_size, fg);
    }

    pub fn draw_toggle(&self, rect: RectF, checked: bool, hovered: bool) {
        let track_color = if checked {
            COLOR_ACCENT
        } else if hovered {
            rgba_u8(0x5A, 0x5A, 0x5A, 255)
        } else {
            rgba_u8(0x48, 0x48, 0x48, 255)
        };
        let r = rect.h * 0.5;
        self.fill_rounded(rect, r, track_color);
        let knob_r = (rect.h * 0.5) - 3.0;
        let knob_cx = if checked {
            rect.right() - r
        } else {
            rect.x + r
        };
        self.fill_circle(knob_cx, rect.y + r, knob_r.max(3.0), COLOR_TEXT_HOVER);
    }

    /// BandiView-style recessed rounded pill progress/scrub track.
    pub fn draw_scrub_bar(&self, rect: RectF, fraction: f32, has_pages: bool, hovered: bool) {
        let frac = fraction.clamp(0.0, 1.0);
        let track_h = (rect.h * 0.44).clamp(10.0, 16.0);
        let track_y = rect.y + (rect.h - track_h) * 0.5;
        let track_r = track_h * 0.5;
        let track = RectF::new(rect.x, track_y, rect.w, track_h);
        self.fill_rounded(track, track_r, rgba_u8(0x19, 0x19, 0x19, 255));
        self.stroke_rounded(
            track,
            track_r,
            1.0,
            if hovered {
                rgba_u8(0x64, 0x64, 0x64, 255)
            } else {
                rgba_u8(0x3E, 0x3E, 0x3E, 255)
            },
        );

        if !has_pages {
            return;
        }
        let fill_w = (rect.w * frac).max(track_h.min(rect.w));
        self.fill_rounded(
            RectF::new(rect.x, track_y, fill_w, track_h),
            track_r,
            rgba_u8(0x3B, 0x99, 0xFC, 185),
        );
        if hovered {
            let thumb_x = (rect.x + rect.w * frac).clamp(rect.x + track_r, rect.right() - track_r);
            self.fill_circle(
                thumb_x,
                rect.y + rect.h * 0.5,
                track_r + 1.5,
                COLOR_TEXT_HOVER,
            );
        }
    }

    /// Draws subtle dark checkerboard behind transparent images when enabled.
    pub fn draw_checkerboard(&self, rect: RectF, cell: f32) {
        let c1 = rgba_u8(0x2B, 0x2B, 0x2B, 255);
        let c2 = rgba_u8(0x39, 0x39, 0x39, 255);
        self.fill_rect(rect, c1);
        let step = cell.max(8.0);
        let cols = (rect.w / step).ceil() as usize;
        let rows = (rect.h / step).ceil() as usize;
        for row in 0..rows.min(180) {
            let y = rect.y + row as f32 * step;
            let h = (rect.bottom() - y).min(step);
            for col in 0..cols.min(240) {
                if (row + col) % 2 == 1 {
                    let x = rect.x + col as f32 * step;
                    let w = (rect.right() - x).min(step);
                    self.fill_rect(RectF::new(x, y, w, h), c2);
                }
            }
        }
    }

    /// Draws the 4-color geometric SwiftView icon in the custom title bar.
    pub fn draw_app_logo_4tiles(&self, x: f32, y: f32, size: f32) {
        let gap = 1.6;
        let cell = (size - gap) * 0.5;
        self.fill_rounded(
            RectF::new(x, y, cell, cell),
            1.5,
            rgba_u8(0x4D, 0xA3, 0xFF, 255),
        );
        self.fill_rounded(
            RectF::new(x + cell + gap, y, cell, cell),
            1.5,
            rgba_u8(0x58, 0xD6, 0x8D, 255),
        );
        self.fill_rounded(
            RectF::new(x, y + cell + gap, cell, cell),
            1.5,
            rgba_u8(0xF5, 0xB0, 0x41, 255),
        );
        self.fill_rounded(
            RectF::new(x + cell + gap, y + cell + gap, cell, cell),
            1.5,
            rgba_u8(0xEC, 0x70, 0x63, 255),
        );
    }

    /// Draws the BandiView-style 4-tile geometric empty canvas emblem with folded bottom-right corner.
    pub fn draw_empty_canvas_emblem(&self, cx: f32, cy: f32, fmt: &IDWriteTextFormat) {
        let total = 112.0;
        let gap = 7.0;
        let cell = (total - gap) * 0.5;
        let x0 = cx - total * 0.5;
        let y0 = cy - total * 0.5 - 16.0;

        let tile_color = rgba_u8(0x44, 0x44, 0x44, 255);
        let fold_color = rgba_u8(0x62, 0x62, 0x62, 255);

        self.fill_rounded(RectF::new(x0 - 4.0, y0 + 5.0, cell, cell), 4.0, tile_color);
        self.fill_rounded(
            RectF::new(x0 + cell + gap - 2.0, y0 - 4.0, cell, cell),
            4.0,
            tile_color,
        );
        self.fill_rounded(
            RectF::new(x0 + 2.0, y0 + cell + gap + 4.0, cell, cell),
            4.0,
            tile_color,
        );

        let br = RectF::new(x0 + cell + gap + 3.0, y0 + cell + gap - 2.0, cell, cell);
        self.fill_rounded(br, 4.0, tile_color);
        self.fill_rounded(
            RectF::new(br.right() - 16.0, br.bottom() - 16.0, 16.0, 16.0),
            2.0,
            fold_color,
        );
        self.fill_rect(
            RectF::new(br.right() - 8.0, br.bottom() - 8.0, 8.0, 8.0),
            COLOR_CANVAS_BG,
        );

        let hint = RectF::new(cx - 240.0, y0 + total + 24.0, 480.0, 26.0);
        self.draw_text(
            "拖放圖片、資料夾或壓縮檔至此，或雙擊開啟檔案",
            hint,
            fmt,
            COLOR_TEXT_MUTED,
        );
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory};

    use super::*;

    fn read_format_family_name(fmt: &IDWriteTextFormat) -> String {
        // SAFETY: Valid DirectWrite text format query for family name length and UTF-16 buffer.
        let len = unsafe { fmt.GetFontFamilyNameLength() } as usize;
        let mut buf = vec![0_u16; len + 1];
        // SAFETY: Buffer has `len + 1` elements including room for the NUL terminator.
        unsafe { fmt.GetFontFamilyName(&mut buf) }.expect("GetFontFamilyName must succeed");
        String::from_utf16_lossy(&buf[..len])
    }

    #[test]
    fn font_selection_prefers_sarasa_ui_tc_and_falls_back_in_order() {
        let picked = select_first_available_font(UI_FONT_FAMILY_CANDIDATES, |name| {
            matches!(name, "Sarasa UI TC" | "Microsoft JhengHei UI")
        });
        assert_eq!(picked, "Sarasa UI TC");

        let picked_sc = select_first_available_font(UI_FONT_FAMILY_CANDIDATES, |name| {
            matches!(name, "Sarasa UI SC" | "Microsoft JhengHei UI")
        });
        assert_eq!(picked_sc, "Sarasa UI SC");

        let picked_fallback = select_first_available_font(UI_FONT_FAMILY_CANDIDATES, |_| false);
        assert_eq!(picked_fallback, FALLBACK_UI_FONT_FAMILY);
    }

    #[test]
    fn directwrite_ui_text_formats_bind_resolved_sarasa_ui_family() {
        // SAFETY: Creating a shared DirectWrite factory for headless typography verification.
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
            .expect("DWriteCreateFactory must succeed on Windows");
        let fmts = UiTextFormats::new(&dwrite).expect("UiTextFormats::new must succeed");

        assert!(
            UI_FONT_FAMILY_CANDIDATES.contains(&fmts.font_family),
            "resolved font '{}' must come from candidate list",
            fmts.font_family
        );
        // Verify all 8 shared UI text formats actually use the resolved font family.
        for fmt in [
            &fmts.small_left,
            &fmts.small_center,
            &fmts.normal_left,
            &fmts.normal_center,
            &fmts.right_small,
            &fmts.bold_left,
            &fmts.hud_left,
            &fmts.wrap_muted,
        ] {
            assert_eq!(read_format_family_name(fmt), fmts.font_family);
        }

        // If any Sarasa UI font is installed in this system, Sarasa UI must be chosen over fallback.
        let mut collection: Option<IDWriteFontCollection> = None;
        // SAFETY: Querying system font collection in test.
        unsafe { dwrite.GetSystemFontCollection(&mut collection, false) }
            .expect("GetSystemFontCollection must succeed");
        if let Some(col) = collection
            && font_family_exists(&col, "Sarasa UI TC")
        {
            assert_eq!(fmts.font_family, "Sarasa UI TC");
        }
    }
}
