//! On-demand Owned Dark Direct2D 10-tab Preferences Window (`F5`) styled after BandiView.

mod actions;
pub mod layout;
mod tabs;
mod tabs_extra;

use std::sync::Once;

use swiftview_core::config::AppConfig;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, GetWindowRect, IDC_ARROW, LoadCursorW, MINMAXINFO, RegisterClassW, SW_SHOW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE,
    WNDCLASSW, WS_CAPTION, WS_CLIPSIBLINGS, WS_EX_DLGMODALFRAME, WS_POPUP, WS_SYSMENU,
    WS_THICKFRAME,
};
use windows::core::{PCWSTR, Result as WinResult, w};

use self::actions::apply_control_click;
use self::layout::{
    CONTENT_PAD_LEFT_DIP, ControlBox, ControlKind, DEFAULT_SETTINGS_H_DIP, DEFAULT_SETTINGS_W_DIP,
    FOOTER_H_DIP, LabelStyle, MIN_SETTINGS_H_DIP, MIN_SETTINGS_W_DIP, SCROLLBAR_W_DIP,
    SIDEBAR_W_DIP, SettingsPageLayout, TAB_SPECS, TextBox, build_settings_layout,
};
use crate::graphics::{GraphicsContext, WindowSwapTarget};
use crate::icons::draw_icon;
use crate::widgets::{
    COLOR_ACCENT, COLOR_CARD_BG, COLOR_CONTROL_BG, COLOR_DIVIDER, COLOR_PANEL_BG, COLOR_SIDEBAR_BG,
    COLOR_TEXT, COLOR_TEXT_HOVER, COLOR_TEXT_MUTED, RectF, UiPainter, UiTextFormats, rgba_u8,
};

const SETTINGS_CLASS: PCWSTR = w!("SwiftViewSettingsWindowClass");

static REGISTER_SETTINGS_CLASS: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    None,
    ConfigChanged,
    ClearReadingHistory,
    OpenBookmark(usize),
    CloseRequested,
}

/// Owned dark Direct2D settings window. Dropping it detaches `SetTarget(None)` and releases
/// its SwapChain + DeviceContext with zero residual memory.
pub struct SettingsWindow {
    pub hwnd: HWND,
    target: WindowSwapTarget,
    active_tab: usize,
    scroll_y: f32,
    max_scroll_y: f32,
    hovered_idx: Option<usize>,
    status_hint: String,
    controls: Vec<ControlBox>,
    content_viewport: RectF,
}

impl SettingsWindow {
    pub fn open(
        owner: HWND,
        gfx: &GraphicsContext,
        cfg: &AppConfig,
        fmts: &UiTextFormats,
    ) -> WinResult<Box<Self>> {
        register_class_once();

        // SAFETY: Querying owner DPI and rect to center owned settings dialog.
        let dpi = unsafe { GetDpiForWindow(owner) }.max(96) as f32;
        let scale = dpi / 96.0;
        let w_px = (DEFAULT_SETTINGS_W_DIP * scale).round() as i32;
        let h_px = (DEFAULT_SETTINGS_H_DIP * scale).round() as i32;

        let mut owner_rc = RECT::default();
        // SAFETY: Standard window rect query on valid owner HWND.
        let _ok = unsafe { GetWindowRect(owner, &mut owner_rc) };
        let x = owner_rc.left + ((owner_rc.right - owner_rc.left) - w_px) / 2;
        let y = owner_rc.top + ((owner_rc.bottom - owner_rc.top) - h_px) / 2;

        // SAFETY: Creating resizable Owned Win32 window on UI thread.
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_DLGMODALFRAME,
                SETTINGS_CLASS,
                w!("SwiftView 設定 (F5)"),
                WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPSIBLINGS,
                x.max(20),
                y.max(20),
                w_px,
                h_px,
                Some(owner),
                None,
                Some(hinstance.into()),
                None,
            )?
        };

        let dark: i32 = 1;
        // SAFETY: Enabling Windows dark title bar on owned settings window.
        let _dwm = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                std::mem::size_of::<i32>() as u32,
            )
        };

        let target = WindowSwapTarget::create(gfx, hwnd, dpi, false)?;
        let mut win = Box::new(Self {
            hwnd,
            target,
            active_tab: 0,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            hovered_idx: None,
            status_hint: "變更即時套用（自動防抖寫入設定檔）".to_owned(),
            controls: Vec::new(),
            content_viewport: RectF::default(),
        });

        // SAFETY: Showing and bringing owned settings window to foreground.
        unsafe {
            let _s = ShowWindow(hwnd, SW_SHOW);
            let _f = SetForegroundWindow(hwnd);
        }
        win.paint(cfg, fmts);
        Ok(win)
    }

    pub fn request_repaint(&self) {
        // SAFETY: Invalidating client area to trigger WM_PAINT cleanly.
        unsafe {
            let _ok = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn on_resize(&mut self, gfx: &GraphicsContext, w_px: u32, h_px: u32, dpi: f32) {
        let _res = self.target.resize(gfx, w_px, h_px, dpi);
    }

    pub fn on_wheel(&mut self, wheel_delta: i16) -> bool {
        if self.max_scroll_y <= 0.0 {
            return false;
        }
        let step = -(f32::from(wheel_delta) / 120.0) * 48.0;
        let next = (self.scroll_y + step).clamp(0.0, self.max_scroll_y);
        if (next - self.scroll_y).abs() > 0.5 {
            self.scroll_y = next;
            return true;
        }
        false
    }

    pub fn rebuild_target(&mut self, gfx: &GraphicsContext) -> WinResult<()> {
        let dpi = self.target.dpi;
        self.target = WindowSwapTarget::create(gfx, self.hwnd, dpi, false)?;
        Ok(())
    }

    pub fn paint(&mut self, cfg: &AppConfig, fmts: &UiTextFormats) {
        let (w_dip, h_dip) = self.target.size_dip();
        let layout = build_settings_layout(self.active_tab, w_dip, h_dip, self.scroll_y, cfg);
        self.max_scroll_y = layout.max_scroll_y;
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);
        self.content_viewport = layout.content_viewport;

        let Ok(painter) = UiPainter::new(&self.target.dc) else {
            return;
        };
        // SAFETY: Direct2D BeginDraw/EndDraw pair on settings window DeviceContext.
        unsafe {
            self.target.dc.BeginDraw();
            self.target.dc.Clear(Some(&COLOR_PANEL_BG));
        }

        draw_window_frame(
            &painter,
            fmts,
            DrawFrameCtx {
                active_tab: self.active_tab,
                w_dip,
                h_dip,
                scroll_y: self.scroll_y,
                hovered_idx: self.hovered_idx,
                status_hint: &self.status_hint,
            },
            &layout,
        );
        self.controls = layout.controls;

        // SAFETY: Ending Direct2D frame and presenting SwapChain.
        let _end = unsafe { self.target.dc.EndDraw(None, None) };
        let _pres = self.target.present();
    }

    pub fn on_mouse_move(&mut self, x_px: f32, y_px: f32) -> bool {
        let scale = self.target.dpi / 96.0;
        let (x, y) = (x_px / scale, y_px / scale);
        let next = self.hit_test_control(x, y);
        if next != self.hovered_idx {
            self.hovered_idx = next;
            return true;
        }
        false
    }

    pub fn on_click(&mut self, x_px: f32, y_px: f32, cfg: &mut AppConfig) -> SettingsAction {
        let scale = self.target.dpi / 96.0;
        let (x, y) = (x_px / scale, y_px / scale);
        let Some(idx) = self.hit_test_control(x, y) else {
            return SettingsAction::None;
        };
        let Some(ctrl) = self.controls.get(idx) else {
            return SettingsAction::None;
        };
        let prev_tab = self.active_tab;
        let action = apply_control_click(
            ctrl.id,
            self.hwnd,
            &mut self.active_tab,
            &mut self.status_hint,
            cfg,
        );
        if self.active_tab != prev_tab {
            self.scroll_y = 0.0;
            self.hovered_idx = None;
        }
        action
    }

    fn hit_test_control(&self, x: f32, y: f32) -> Option<usize> {
        self.controls.iter().position(|c| {
            if c.in_content_scroll && !self.content_viewport.contains(x, y) {
                return false;
            }
            c.rect.contains(x, y)
        })
    }

    /// Detaches and drops `WindowSwapTarget` (`SetTarget(None)` + flush) and returns the `HWND`.
    pub fn release_target_for_close(self, gfx: &GraphicsContext) -> HWND {
        let hwnd = self.hwnd;
        drop(self);
        gfx.flush_deferred_releases();
        hwnd
    }

    pub fn close_and_destroy(self, gfx: &GraphicsContext) {
        let hwnd = self.release_target_for_close(gfx);
        // SAFETY: Destroying owned window handle cleanly on UI thread.
        let _ok = unsafe { DestroyWindow(hwnd) };
    }
}

struct DrawFrameCtx<'a> {
    active_tab: usize,
    w_dip: f32,
    h_dip: f32,
    scroll_y: f32,
    hovered_idx: Option<usize>,
    status_hint: &'a str,
}

fn draw_window_frame(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    ctx: DrawFrameCtx<'_>,
    layout: &SettingsPageLayout,
) {
    let footer_y = (ctx.h_dip - FOOTER_H_DIP).max(200.0);
    let clip_d2d = layout.content_viewport.to_d2d();
    // SAFETY: Balanced PushAxisAlignedClip / PopAxisAlignedClip on active D2D DeviceContext.
    unsafe {
        p.dc.PushAxisAlignedClip(&clip_d2d, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    draw_scrollable_content(p, fmts, &ctx, layout);
    // SAFETY: Restoring unclipped drawing for sidebar and fixed footer.
    unsafe { p.dc.PopAxisAlignedClip() };

    draw_scrollbar(p, layout, ctx.scroll_y);

    p.fill_rect(
        RectF::new(0.0, 0.0, SIDEBAR_W_DIP, footer_y),
        COLOR_SIDEBAR_BG,
    );
    p.draw_line(
        SIDEBAR_W_DIP,
        0.0,
        SIDEBAR_W_DIP,
        footer_y,
        1.0,
        COLOR_DIVIDER,
    );
    p.fill_rect(
        RectF::new(0.0, footer_y, ctx.w_dip, FOOTER_H_DIP),
        COLOR_SIDEBAR_BG,
    );
    p.draw_line(0.0, footer_y, ctx.w_dip, footer_y, 1.0, COLOR_DIVIDER);

    if layout.footer_status_rect.w > 80.0 {
        p.draw_text(
            ctx.status_hint,
            layout.footer_status_rect,
            &fmts.small_left,
            COLOR_TEXT_MUTED,
        );
    }

    for (idx, ctrl) in layout.controls.iter().enumerate() {
        if !ctrl.in_content_scroll {
            draw_control(p, fmts, ctrl, ctx.hovered_idx == Some(idx));
        }
    }
}

fn draw_scrollable_content(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    ctx: &DrawFrameCtx<'_>,
    layout: &SettingsPageLayout,
) {
    let title = TAB_SPECS.get(ctx.active_tab).map_or("設定", |t| t.1);
    let title_w = (ctx.w_dip - SIDEBAR_W_DIP - CONTENT_PAD_LEFT_DIP * 2.0).max(160.0);
    p.draw_text(
        title,
        RectF::new(
            SIDEBAR_W_DIP + CONTENT_PAD_LEFT_DIP,
            16.0 - ctx.scroll_y,
            title_w,
            32.0,
        ),
        &fmts.bold_left,
        COLOR_TEXT_HOVER,
    );

    for &card in &layout.card_rects {
        p.fill_rounded(card, 8.0, COLOR_CARD_BG);
        p.stroke_rounded(card, 8.0, 1.0, COLOR_DIVIDER);
    }
    for &(x1, x2, y) in &layout.row_dividers {
        p.draw_line(x1, y, x2, y, 1.0, COLOR_DIVIDER);
    }
    for tb in &layout.texts {
        draw_text_box(p, fmts, tb);
    }
    for (idx, ctrl) in layout.controls.iter().enumerate() {
        if ctrl.in_content_scroll {
            draw_control(p, fmts, ctrl, ctx.hovered_idx == Some(idx));
        }
    }
}

fn draw_scrollbar(p: &UiPainter<'_>, layout: &SettingsPageLayout, scroll_y: f32) {
    if layout.max_scroll_y <= 0.5 {
        return;
    }
    let track_h = (layout.content_viewport.h - 24.0).max(40.0);
    let visible_ratio =
        (layout.content_viewport.h / layout.content_total_h.max(1.0)).clamp(0.12, 1.0);
    let thumb_h = (track_h * visible_ratio).max(28.0);
    let frac = (scroll_y / layout.max_scroll_y).clamp(0.0, 1.0);
    let thumb_y = 12.0 + (track_h - thumb_h) * frac;
    let thumb_x = layout.content_viewport.right() - SCROLLBAR_W_DIP - 6.0;
    p.fill_rounded(
        RectF::new(thumb_x, thumb_y, SCROLLBAR_W_DIP, thumb_h),
        SCROLLBAR_W_DIP * 0.5,
        rgba_u8(0x6C, 0x6C, 0x6C, 180),
    );
}

fn draw_text_box(p: &UiPainter<'_>, fmts: &UiTextFormats, tb: &TextBox) {
    let (fmt, color) = match tb.style {
        LabelStyle::Normal => (&fmts.normal_left, COLOR_TEXT),
        LabelStyle::SectionTitle => (&fmts.normal_left, COLOR_TEXT_HOVER),
        LabelStyle::MutedWrap => (&fmts.wrap_muted, COLOR_TEXT_MUTED),
        LabelStyle::AccentPreview => (&fmts.small_left, COLOR_ACCENT),
        LabelStyle::TableHeader => (&fmts.small_left, COLOR_TEXT_HOVER),
        LabelStyle::TableCell => (&fmts.small_left, COLOR_TEXT),
        LabelStyle::TableMuted => (&fmts.small_left, COLOR_TEXT_MUTED),
    };
    p.draw_text(&tb.text, tb.rect, fmt, color);
}

fn draw_control(p: &UiPainter<'_>, fmts: &UiTextFormats, ctrl: &ControlBox, hovered: bool) {
    match ctrl.kind {
        ControlKind::SidebarTab { icon, label } => {
            draw_sidebar_tab(p, fmts, ctrl.rect, icon, label, ctrl.active, hovered);
        }
        ControlKind::Toggle => p.draw_toggle(ctrl.rect, ctrl.active, hovered),
        ControlKind::Segment { label } => {
            draw_segment(p, fmts, ctrl.rect, label, ctrl.active, hovered)
        }
        ControlKind::Swatch([r, g, b]) => {
            p.fill_rounded(ctrl.rect, 6.0, rgba_u8(r, g, b, 255));
            let border = if ctrl.active {
                COLOR_ACCENT
            } else {
                COLOR_DIVIDER
            };
            p.stroke_rounded(ctrl.rect, 6.0, if ctrl.active { 2.0 } else { 1.0 }, border);
        }
        ControlKind::PrimaryButton(label) => {
            let bg = if hovered {
                rgba_u8(0x56, 0xA8, 0xFF, 255)
            } else {
                COLOR_ACCENT
            };
            p.fill_rounded(ctrl.rect, 6.0, bg);
            p.draw_text(label, ctrl.rect, &fmts.small_center, COLOR_TEXT_HOVER);
        }
        ControlKind::SecondaryButton(label) => {
            let bg = if hovered {
                rgba_u8(0x46, 0x46, 0x46, 255)
            } else {
                COLOR_CONTROL_BG
            };
            p.fill_rounded(ctrl.rect, 6.0, bg);
            p.stroke_rounded(ctrl.rect, 6.0, 1.0, COLOR_DIVIDER);
            p.draw_text(label, ctrl.rect, &fmts.small_center, COLOR_TEXT_HOVER);
        }
        ControlKind::GhostButton(label) => {
            if hovered {
                p.fill_rounded(ctrl.rect, 6.0, rgba_u8(0xFF, 0xFF, 0xFF, 20));
            }
            let fg = if hovered {
                COLOR_TEXT_HOVER
            } else {
                COLOR_TEXT_MUTED
            };
            p.draw_text(label, ctrl.rect, &fmts.small_center, fg);
        }
    }
}

fn draw_sidebar_tab(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    rect: RectF,
    icon: crate::icons::IconKind,
    label: &str,
    active: bool,
    hovered: bool,
) {
    if active {
        p.fill_rounded(rect, 6.0, rgba_u8(0xFF, 0xFF, 0xFF, 24));
        p.fill_rounded(
            RectF::new(rect.x, rect.y + 8.0, 3.0, rect.h - 16.0),
            1.5,
            COLOR_ACCENT,
        );
    } else if hovered {
        p.fill_rounded(rect, 6.0, rgba_u8(0xFF, 0xFF, 0xFF, 16));
    }
    let fg = if active || hovered {
        COLOR_TEXT_HOVER
    } else {
        COLOR_TEXT
    };
    let ic = if active { COLOR_ACCENT } else { fg };
    draw_icon(
        p,
        RectF::new(rect.x + 8.0, rect.y, 26.0, rect.h),
        icon,
        15.5,
        ic,
    );
    p.draw_text(
        label,
        RectF::new(rect.x + 40.0, rect.y, rect.w - 46.0, rect.h),
        &fmts.normal_left,
        fg,
    );
}

fn draw_segment(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    rect: RectF,
    label: &str,
    active: bool,
    hovered: bool,
) {
    let bg = if active {
        rgba_u8(0x3B, 0x99, 0xFC, 62)
    } else if hovered {
        rgba_u8(0x46, 0x46, 0x46, 255)
    } else {
        COLOR_CONTROL_BG
    };
    p.fill_rounded(rect, 6.0, bg);
    if active {
        p.stroke_rounded(rect, 6.0, 1.0, COLOR_ACCENT);
    }
    let fg = if active || hovered {
        COLOR_TEXT_HOVER
    } else {
        COLOR_TEXT
    };
    p.draw_text(label, rect, &fmts.small_center, fg);
}

fn register_class_once() {
    REGISTER_SETTINGS_CLASS.call_once(|| {
        // SAFETY: Registering the settings window class once for the lifetime of the process.
        unsafe {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(settings_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: cursor,
                lpszClassName: SETTINGS_CLASS,
                ..WNDCLASSW::default()
            };
            let _atom = RegisterClassW(&wc);
        }
    });
}

/// Callback interface invoked synchronously on the UI thread for owned settings window events.
pub type SettingsMsgForwarder = unsafe fn(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>;

thread_local! {
    static FORWARDER: std::cell::Cell<Option<SettingsMsgForwarder>> = const { std::cell::Cell::new(None) };
}

pub fn set_settings_forwarder(f: SettingsMsgForwarder) {
    FORWARDER.with(|cell| cell.set(Some(f)));
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_GETMINMAXINFO {
        let ptr = lparam.0 as *mut MINMAXINFO;
        if !ptr.is_null() {
            // SAFETY: Enforcing `820×580dip` minimum track size so layout budget is never violated.
            unsafe {
                let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                (*ptr).ptMinTrackSize.x = (MIN_SETTINGS_W_DIP * scale).round() as i32;
                (*ptr).ptMinTrackSize.y = (MIN_SETTINGS_H_DIP * scale).round() as i32;
            }
        }
        return LRESULT(0);
    }

    let fwd = FORWARDER.with(std::cell::Cell::get);
    if let Some(handler) = fwd {
        // SAFETY: Calling UI-thread message router for settings window messages.
        if let Some(res) = unsafe { handler(hwnd, msg, wparam, lparam) } {
            return res;
        }
    }

    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: Validating paint region if forwarder did not intercept.
            unsafe {
                let _hdc = BeginPaint(hwnd, &mut ps);
                let _e = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
            let _ok = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ok = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            LRESULT(0)
        }
        WM_SIZE | WM_DPICHANGED | WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_MOUSEWHEEL => {
            let _ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
