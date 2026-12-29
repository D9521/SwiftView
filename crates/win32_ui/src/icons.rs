//! Crisp Direct2D vector icon renderer (HiDPI-sharp at any DPI scale, zero tiny emoji glyphs).

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::widgets::{RectF, UiPainter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Fullscreen,
    Minimize,
    Maximize,
    Restore,
    Close,
    OpenImage,
    OpenFolder,
    ThumbList,
    ZoomOut,
    ZoomSearch,
    ZoomIn,
    RotateCw,
    Prev,
    Next,
    Pin,
    Trash,
    Rename,
    Explorer,
    SettingsGear,
    Palette,
    FileAssoc,
    ImageFolder,
    Sliders,
    Keyboard,
    Mouse,
    Bookmark,
    Info,
}

#[derive(Clone, Copy)]
struct IconPen {
    cx: f32,
    cy: f32,
    r: f32,
    sw: f32,
    c: D2D1_COLOR_F,
}

impl IconPen {
    fn line(&self, p: &UiPainter<'_>, x1: f32, y1: f32, x2: f32, y2: f32) {
        p.draw_line(
            self.cx + x1 * self.r,
            self.cy + y1 * self.r,
            self.cx + x2 * self.r,
            self.cy + y2 * self.r,
            self.sw,
            self.c,
        );
    }

    fn rrect(&self, p: &UiPainter<'_>, x: f32, y: f32, w: f32, h: f32, rad: f32) {
        p.stroke_rounded(
            RectF::new(
                self.cx + x * self.r,
                self.cy + y * self.r,
                w * self.r,
                h * self.r,
            ),
            rad,
            self.sw,
            self.c,
        );
    }
}

/// Draws a crisp HiDPI vector icon centered inside `rect` with logical stroke size `size`.
pub fn draw_icon(p: &UiPainter<'_>, rect: RectF, kind: IconKind, size: f32, color: D2D1_COLOR_F) {
    let pen = IconPen {
        cx: rect.x + rect.w * 0.5,
        cy: rect.y + rect.h * 0.5,
        r: size * 0.5,
        sw: (size / 12.0).clamp(1.3, 2.0),
        c: color,
    };

    match kind {
        IconKind::Fullscreen
        | IconKind::Minimize
        | IconKind::Maximize
        | IconKind::Restore
        | IconKind::Close => draw_caption(p, pen, kind),
        IconKind::OpenImage
        | IconKind::OpenFolder
        | IconKind::ThumbList
        | IconKind::ZoomOut
        | IconKind::ZoomSearch
        | IconKind::ZoomIn => draw_media_zoom(p, pen, kind),
        IconKind::RotateCw | IconKind::Prev | IconKind::Next | IconKind::Pin => {
            draw_nav_pin(p, pen, kind);
        }
        IconKind::Trash
        | IconKind::Rename
        | IconKind::Explorer
        | IconKind::SettingsGear
        | IconKind::Palette
        | IconKind::FileAssoc
        | IconKind::ImageFolder => draw_tools_group(p, pen, kind),
        IconKind::Sliders
        | IconKind::Keyboard
        | IconKind::Mouse
        | IconKind::Bookmark
        | IconKind::Info => draw_prefs_group(p, pen, kind),
    }
}

fn draw_caption(p: &UiPainter<'_>, g: IconPen, kind: IconKind) {
    match kind {
        IconKind::Minimize => g.line(p, -1.0, 0.0, 1.0, 0.0),
        IconKind::Maximize => {
            p.stroke_rect(
                RectF::new(g.cx - g.r, g.cy - g.r, g.r * 2.0, g.r * 2.0),
                g.sw,
                g.c,
            );
        }
        IconKind::Restore => {
            let s = g.r * 1.6;
            p.stroke_rect(RectF::new(g.cx - g.r, g.cy - g.r + 2.5, s, s), g.sw, g.c);
            p.draw_line(
                g.cx - g.r + 2.5,
                g.cy - g.r,
                g.cx + g.r,
                g.cy - g.r,
                g.sw,
                g.c,
            );
            p.draw_line(
                g.cx + g.r,
                g.cy - g.r,
                g.cx + g.r,
                g.cy + g.r - 2.5,
                g.sw,
                g.c,
            );
        }
        IconKind::Close => {
            g.line(p, -1.0, -1.0, 1.0, 1.0);
            g.line(p, 1.0, -1.0, -1.0, 1.0);
        }
        IconKind::Fullscreen => {
            g.line(p, -1.0, 1.0, 1.0, -1.0);
            g.line(p, 0.2, -1.0, 1.0, -1.0);
            g.line(p, 1.0, -1.0, 1.0, -0.2);
            g.line(p, -1.0, 0.2, -1.0, 1.0);
            g.line(p, -1.0, 1.0, -0.2, 1.0);
        }
        _ => {}
    }
}

fn draw_media_zoom(p: &UiPainter<'_>, g: IconPen, kind: IconKind) {
    match kind {
        IconKind::OpenImage => {
            g.rrect(p, -1.0, -0.8, 2.0, 1.6, 2.0);
            p.fill_circle(
                g.cx - 0.42 * g.r,
                g.cy - 0.28 * g.r,
                (0.17 * g.r).max(1.3),
                g.c,
            );
            g.line(p, -0.72, 0.55, -0.15, -0.05);
            g.line(p, -0.15, -0.05, 0.25, 0.35);
            g.line(p, 0.12, 0.22, 0.48, -0.18);
            g.line(p, 0.48, -0.18, 0.80, 0.55);
        }
        IconKind::OpenFolder => {
            g.rrect(p, -1.0, -0.45, 2.0, 1.25, 2.0);
            g.line(p, -1.0, -0.45, -0.75, -0.78);
            g.line(p, -0.75, -0.78, -0.1, -0.78);
            g.line(p, -0.1, -0.78, 0.12, -0.45);
        }
        IconKind::ThumbList => {
            for dy in [-0.58, 0.0, 0.58] {
                p.fill_circle(
                    g.cx - 0.72 * g.r,
                    g.cy + dy * g.r,
                    (g.sw * 0.8).max(1.3),
                    g.c,
                );
                g.line(p, -0.32, dy, 0.82, dy);
            }
        }
        IconKind::ZoomOut => g.line(p, -0.75, 0.0, 0.75, 0.0),
        IconKind::ZoomIn => {
            g.line(p, -0.75, 0.0, 0.75, 0.0);
            g.line(p, 0.0, -0.75, 0.0, 0.75);
        }
        IconKind::ZoomSearch => {
            let gr = 0.58 * g.r;
            let (gcx, gcy) = (g.cx - 0.16 * g.r, g.cy - 0.16 * g.r);
            p.stroke_circle(gcx, gcy, gr, g.sw, g.c);
            p.draw_line(
                gcx + gr * 0.72,
                gcy + gr * 0.72,
                g.cx + 0.82 * g.r,
                g.cy + 0.82 * g.r,
                g.sw * 1.15,
                g.c,
            );
        }
        _ => {}
    }
}

fn draw_nav_pin(p: &UiPainter<'_>, g: IconPen, kind: IconKind) {
    match kind {
        IconKind::RotateCw => {
            g.rrect(p, -0.75, -0.15, 1.15, 0.95, 1.5);
            g.line(p, -0.1, -0.72, 0.65, -0.72);
            g.line(p, 0.65, -0.72, 0.65, -0.15);
            g.line(p, 0.32, -0.42, 0.65, -0.15);
            g.line(p, 0.95, -0.42, 0.65, -0.15);
        }
        IconKind::Prev => {
            g.line(p, 0.35, -0.72, -0.4, 0.0);
            g.line(p, -0.4, 0.0, 0.35, 0.72);
        }
        IconKind::Next => {
            g.line(p, -0.35, -0.72, 0.4, 0.0);
            g.line(p, 0.4, 0.0, -0.35, 0.72);
        }
        IconKind::Pin => {
            g.line(p, 0.15, -0.75, 0.75, -0.15);
            g.line(p, 0.35, -0.55, -0.1, -0.1);
            g.line(p, 0.55, -0.35, 0.1, 0.1);
            g.line(p, -0.35, -0.25, 0.25, 0.35);
            g.line(p, -0.08, 0.08, -0.72, 0.72);
        }
        _ => {}
    }
}

fn draw_tools_group(p: &UiPainter<'_>, g: IconPen, kind: IconKind) {
    match kind {
        IconKind::Trash => {
            g.line(p, -0.75, -0.55, 0.75, -0.55);
            g.line(p, -0.3, -0.8, 0.3, -0.8);
            g.rrect(p, -0.55, -0.52, 1.1, 1.32, 1.5);
            g.line(p, -0.18, -0.2, -0.18, 0.45);
            g.line(p, 0.18, -0.2, 0.18, 0.45);
        }
        IconKind::Rename => {
            g.rrect(p, -0.8, -0.45, 1.6, 0.9, 2.0);
            g.line(p, 0.25, -0.75, 0.25, 0.75);
        }
        IconKind::Explorer => {
            g.rrect(p, -0.8, -0.6, 1.6, 1.2, 2.0);
            g.line(p, -0.8, -0.2, 0.8, -0.2);
        }
        IconKind::SettingsGear => draw_gear_icon(p, g),
        IconKind::Palette => {
            p.stroke_circle(g.cx, g.cy, 0.76 * g.r, g.sw, g.c);
            p.fill_circle(g.cx - 0.28 * g.r, g.cy - 0.22 * g.r, 1.5, g.c);
            p.fill_circle(g.cx + 0.24 * g.r, g.cy - 0.24 * g.r, 1.5, g.c);
            p.fill_circle(g.cx - 0.22 * g.r, g.cy + 0.26 * g.r, 1.5, g.c);
        }
        IconKind::FileAssoc => {
            g.rrect(p, -0.66, -0.84, 1.32, 1.68, 1.8);
            g.line(p, 0.14, -0.84, 0.66, -0.32);
            g.line(p, 0.14, -0.84, 0.14, -0.32);
            g.line(p, 0.14, -0.32, 0.66, -0.32);
            g.line(p, -0.34, 0.12, 0.34, 0.12);
            g.line(p, -0.34, 0.44, 0.22, 0.44);
        }
        IconKind::ImageFolder => {
            g.rrect(p, -0.88, -0.66, 1.76, 1.32, 2.0);
            p.fill_circle(
                g.cx - 0.38 * g.r,
                g.cy - 0.22 * g.r,
                (0.16 * g.r).max(1.3),
                g.c,
            );
            g.line(p, -0.64, 0.44, -0.14, -0.06);
            g.line(p, -0.14, -0.06, 0.22, 0.28);
            g.line(p, 0.10, 0.16, 0.44, -0.16);
            g.line(p, 0.44, -0.16, 0.68, 0.44);
        }
        _ => {}
    }
}

/// Draws a classic 8-tooth mechanical settings gear (ring + center axle + 8 evenly-spaced teeth).
fn draw_gear_icon(p: &UiPainter<'_>, g: IconPen) {
    let outer_r = 0.60 * g.r;
    let inner_r = 0.26 * g.r;
    let tooth_start = 0.64 * g.r;
    let tooth_end = 0.94 * g.r;
    let tooth_w = (g.sw * 1.65).clamp(2.2, 3.4);

    p.stroke_circle(g.cx, g.cy, outer_r, g.sw * 1.1, g.c);
    p.stroke_circle(g.cx, g.cy, inner_r, g.sw, g.c);

    for step in 0..8u32 {
        let angle = (step as f32) * std::f32::consts::FRAC_PI_4;
        let (sin_a, cos_a) = angle.sin_cos();
        p.draw_line(
            g.cx + cos_a * tooth_start,
            g.cy + sin_a * tooth_start,
            g.cx + cos_a * tooth_end,
            g.cy + sin_a * tooth_end,
            tooth_w,
            g.c,
        );
    }
}

fn draw_prefs_group(p: &UiPainter<'_>, g: IconPen, kind: IconKind) {
    match kind {
        IconKind::Sliders => {
            for (dy, kx) in [(-0.5, -0.25), (0.0, 0.3), (0.5, -0.1)] {
                g.line(p, -0.8, dy, 0.8, dy);
                p.fill_circle(g.cx + kx * g.r, g.cy + dy * g.r, 2.2, g.c);
            }
        }
        IconKind::Keyboard => {
            g.rrect(p, -0.85, -0.52, 1.7, 1.04, 2.0);
            g.line(p, -0.45, 0.2, 0.45, 0.2);
            g.line(p, -0.5, -0.15, -0.2, -0.15);
            g.line(p, 0.2, -0.15, 0.5, -0.15);
        }
        IconKind::Mouse => {
            g.rrect(p, -0.52, -0.8, 1.04, 1.6, g.r * 0.5);
            g.line(p, 0.0, -0.52, 0.0, -0.12);
        }
        IconKind::Bookmark => {
            g.line(p, -0.48, -0.78, 0.48, -0.78);
            g.line(p, -0.48, -0.78, -0.48, 0.78);
            g.line(p, 0.48, -0.78, 0.48, 0.78);
            g.line(p, -0.48, 0.78, 0.0, 0.35);
            g.line(p, 0.48, 0.78, 0.0, 0.35);
        }
        IconKind::Info => {
            p.stroke_circle(g.cx, g.cy, 0.75 * g.r, g.sw, g.c);
            p.fill_circle(g.cx, g.cy - 0.32 * g.r, 1.3, g.c);
            g.line(p, 0.0, -0.05, 0.0, 0.42);
        }
        _ => {}
    }
}
