//! Shared Direct2D lightweight UI primitives reused by both main overlay and F5 settings window.

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1DeviceContext,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteFactory, IDWriteTextFormat,
};
use windows::core::{PCWSTR, Result as WinResult};
use windows_numerics::Vector2;

// Exact BandiView Dark Design Tokens (Section 4.1)
pub const COLOR_CANVAS_BG: D2D1_COLOR_F = rgba_u8(0x1E, 0x1E, 0x1E, 255);
pub const COLOR_TITLEBAR: D2D1_COLOR_F = rgba_u8(0x2B, 0x2B, 0x2B, 255);
pub const COLOR_TOOLBAR: D2D1_COLOR_F = rgba_u8(0x25, 0x25, 0x25, 255);
pub const COLOR_DIVIDER: D2D1_COLOR_F = rgba_u8(0x33, 0x33, 0x33, 255);
pub const COLOR_PILL_BG: D2D1_COLOR_F = rgba_u8(0x26, 0x26, 0x26, 230);
pub const COLOR_PILL_BORDER: D2D1_COLOR_F = rgba_u8(0x4A, 0x4A, 0x4A, 255);
pub const COLOR_TEXT: D2D1_COLOR_F = rgba_u8(0xD4, 0xD4, 0xD4, 255);
pub const COLOR_TEXT_MUTED: D2D1_COLOR_F = rgba_u8(0x96, 0x96, 0x96, 255);
pub const COLOR_TEXT_HOVER: D2D1_COLOR_F = rgba_u8(0xFF, 0xFF, 0xFF, 255);
pub const COLOR_HOVER_BG: D2D1_COLOR_F = rgba_u8(0xFF, 0xFF, 0xFF, 26);
pub const COLOR_CLOSE_HOVER: D2D1_COLOR_F = rgba_u8(0xE8, 0x11, 0x23, 255);
pub const COLOR_ACCENT: D2D1_COLOR_F = rgba_u8(0x4D, 0xA3, 0xFF, 255);
pub const COLOR_PANEL_BG: D2D1_COLOR_F = rgba_u8(0x20, 0x20, 0x20, 255);
pub const COLOR_CARD_BG: D2D1_COLOR_F = rgba_u8(0x2A, 0x2A, 0x2A, 255);
pub const COLOR_CONTROL_BG: D2D1_COLOR_F = rgba_u8(0x36, 0x36, 0x36, 255);
pub const COLOR_HUD_BG: D2D1_COLOR_F = rgba_u8(0x16, 0x16, 0x16, 218);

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

/// Device-independent DirectWrite text formats shared by main overlay and F5 settings window.
pub struct UiTextFormats {
    pub small_center: IDWriteTextFormat,
    pub normal_left: IDWriteTextFormat,
    pub normal_center: IDWriteTextFormat,
    pub bold_left: IDWriteTextFormat,
    pub hud_left: IDWriteTextFormat,
}

impl UiTextFormats {
    pub fn new(dwrite: &IDWriteFactory) -> WinResult<Self> {
        Ok(Self {
            small_center: make_format(dwrite, 11.5, false, true, true)?,
            normal_left: make_format(dwrite, 12.5, false, false, true)?,
            normal_center: make_format(dwrite, 12.5, false, true, true)?,
            bold_left: make_format(dwrite, 13.0, true, false, true)?,
            hud_left: make_format(dwrite, 12.0, false, false, false)?,
        })
    }
}

fn make_format(
    dwrite: &IDWriteFactory,
    size: f32,
    bold: bool,
    center_h: bool,
    center_v: bool,
) -> WinResult<IDWriteTextFormat> {
    let font: Vec<u16> = "Microsoft JhengHei UI\0".encode_utf16().collect();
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
    // SAFETY: Configuring alignment and single-line wrapping on newly created text format.
    unsafe {
        fmt.SetTextAlignment(if center_h {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        })?;
        fmt.SetParagraphAlignment(if center_v {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        })?;
        if center_v {
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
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
            let radius = if danger_hover { 0.0 } else { 4.0 };
            self.fill_rounded(rect, radius, bg);
        } else if active {
            self.fill_rounded(rect, 4.0, rgba_u8(0x4D, 0xA3, 0xFF, 40));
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

    pub fn draw_toggle(&self, rect: RectF, checked: bool, hovered: bool) {
        let track_color = if checked {
            COLOR_ACCENT
        } else if hovered {
            rgba_u8(0x55, 0x55, 0x55, 255)
        } else {
            rgba_u8(0x44, 0x44, 0x44, 255)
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

    pub fn draw_slider(&self, rect: RectF, fraction: f32, hovered: bool) {
        let frac = fraction.clamp(0.0, 1.0);
        let track_h = 4.0;
        let track_y = rect.y + (rect.h - track_h) * 0.5;
        let track = RectF::new(rect.x, track_y, rect.w, track_h);
        self.fill_rounded(track, 2.0, rgba_u8(0x50, 0x50, 0x50, 255));

        let fill_w = (rect.w * frac).max(0.0);
        if fill_w > 0.5 {
            self.fill_rounded(
                RectF::new(rect.x, track_y, fill_w, track_h),
                2.0,
                COLOR_ACCENT,
            );
        }
        let thumb_r = if hovered { 6.5 } else { 5.0 };
        self.fill_circle(
            rect.x + fill_w,
            rect.y + rect.h * 0.5,
            thumb_r,
            COLOR_TEXT_HOVER,
        );
    }

    /// Draws the 4-color geometric SwiftView icon in the custom title bar.
    pub fn draw_app_logo_4tiles(&self, x: f32, y: f32, size: f32) {
        let gap = 1.5;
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

    /// Draws the BandiView-inspired minimal gray 4-tile geometric empty canvas emblem
    /// with a subtle bottom-right folded corner cue.
    pub fn draw_empty_canvas_emblem(&self, cx: f32, cy: f32, fmt: &IDWriteTextFormat) {
        let total = 96.0;
        let gap = 6.0;
        let cell = (total - gap) * 0.5;
        let x0 = cx - total * 0.5;
        let y0 = cy - total * 0.5 - 16.0;

        let tile_color = rgba_u8(0x36, 0x36, 0x36, 255);
        let fold_color = rgba_u8(0x4A, 0x4A, 0x4A, 255);

        self.fill_rounded(RectF::new(x0, y0, cell, cell), 5.0, tile_color);
        self.fill_rounded(RectF::new(x0 + cell + gap, y0, cell, cell), 5.0, tile_color);
        self.fill_rounded(RectF::new(x0, y0 + cell + gap, cell, cell), 5.0, tile_color);

        // Bottom-right tile with subtle folded corner highlight.
        let br = RectF::new(x0 + cell + gap, y0 + cell + gap, cell, cell);
        self.fill_rounded(br, 5.0, tile_color);
        self.fill_rounded(
            RectF::new(br.right() - 14.0, br.bottom() - 14.0, 14.0, 14.0),
            3.0,
            fold_color,
        );
        self.fill_rect(
            RectF::new(br.right() - 7.0, br.bottom() - 7.0, 7.0, 7.0),
            COLOR_CANVAS_BG,
        );

        let hint = RectF::new(cx - 220.0, y0 + total + 18.0, 440.0, 24.0);
        self.draw_text(
            "拖放圖片、資料夾或壓縮檔至此，或雙擊開啟檔案",
            hint,
            fmt,
            COLOR_TEXT_MUTED,
        );
    }
}
