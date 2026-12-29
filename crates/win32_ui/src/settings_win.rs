//! On-demand Owned Dark Direct2D 4-tab Preferences Window (`F5`).
//!
//! Created lazily only when the user presses `F5`, shares `GraphicsContext` and `&mut AppConfig`
//! directly on the main UI thread (zero IPC), and destroys its `WindowSwapTarget` (`SetTarget(None)`
//! + Drop) immediately on close without calling global WorkingSet Trim (Requirement #6).

use std::sync::Once;

use swiftview_core::config::{
    AppConfig, DefaultZoomPreset, DoubleClickAction, EdgeTurnDebounce, WheelBehavior,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, GetWindowRect, IDC_ARROW, LoadCursorW, RegisterClassW, SW_SHOW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_PAINT, WM_SIZE, WNDCLASSW, WS_CAPTION,
    WS_CLIPSIBLINGS, WS_EX_DLGMODALFRAME, WS_POPUP, WS_SYSMENU,
};
use windows::core::{PCWSTR, Result as WinResult, w};

use crate::graphics::{GraphicsContext, WindowSwapTarget};
use crate::menu::{open_dir_in_explorer, pick_folder};
use crate::widgets::{
    COLOR_ACCENT, COLOR_CARD_BG, COLOR_CONTROL_BG, COLOR_DIVIDER, COLOR_PANEL_BG, COLOR_TEXT,
    COLOR_TEXT_HOVER, COLOR_TEXT_MUTED, RectF, UiPainter, UiTextFormats, rgba_u8,
};

const SETTINGS_CLASS: PCWSTR = w!("SwiftViewSettingsWindowClass");
const WIN_W_DIP: f32 = 620.0;
const WIN_H_DIP: f32 = 440.0;
const SIDEBAR_W_DIP: f32 = 148.0;

static REGISTER_SETTINGS_CLASS: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    None,
    ConfigChanged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlId {
    Tab(usize),
    DoubleClick(DoubleClickAction),
    WheelMode(WheelBehavior),
    EdgeDebounce(EdgeTurnDebounce),
    ScrollStep(u32),
    DefaultZoom(DefaultZoomPreset),
    ToggleRtl,
    ToggleCoverAlone,
    TogglePinTop,
    TogglePinBottom,
    CanvasBg([u8; 3]),
    ToggleIcc,
    ToggleHdr,
    ToggleHqScale,
    CacheBudget(u32),
    PreloadCount(usize, usize),
    ToggleArchives,
    ToggleLoopNav,
    AddCopyFolder,
    ClearCopyFolders,
    OpenConfigDir,
}

struct ControlBox {
    id: ControlId,
    rect: RectF,
    label: String,
    active: bool,
    is_toggle: bool,
    swatch: Option<[u8; 3]>,
}

/// Owned dark Direct2D settings window. Dropping it detaches `SetTarget(None)` and releases
/// its SwapChain + DeviceContext with zero residual memory.
pub struct SettingsWindow {
    pub hwnd: HWND,
    target: WindowSwapTarget,
    active_tab: usize,
    hovered_idx: Option<usize>,
    controls: Vec<ControlBox>,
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
        let w_px = (WIN_W_DIP * scale).round() as i32;
        let h_px = (WIN_H_DIP * scale).round() as i32;

        let mut owner_rc = RECT::default();
        // SAFETY: Standard window rect query on valid owner HWND.
        let _ok = unsafe { GetWindowRect(owner, &mut owner_rc) };
        let x = owner_rc.left + ((owner_rc.right - owner_rc.left) - w_px) / 2;
        let y = owner_rc.top + ((owner_rc.bottom - owner_rc.top) - h_px) / 2;

        // SAFETY: Creating Owned Win32 window on UI thread.
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_DLGMODALFRAME,
                SETTINGS_CLASS,
                w!("SwiftView 偏好設定 (F5)"),
                WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPSIBLINGS,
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
            hovered_idx: None,
            controls: Vec::new(),
        });

        // SAFETY: Showing and bringing owned settings window to foreground.
        unsafe {
            let _s = ShowWindow(hwnd, SW_SHOW);
            let _f = SetForegroundWindow(hwnd);
        }
        win.paint(cfg, fmts);
        Ok(win)
    }

    pub fn focus(&self) {
        // SAFETY: Focusing existing settings window.
        unsafe {
            let _f = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn request_repaint(&self) {
        // SAFETY: Invalidating client area to trigger WM_PAINT cleanly.
        unsafe {
            let _ok = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn on_resize(&mut self, w_px: u32, h_px: u32, dpi: f32) {
        let _res = self.target.resize(w_px, h_px, dpi);
    }

    pub fn rebuild_target(&mut self, gfx: &GraphicsContext) -> WinResult<()> {
        let dpi = self.target.dpi;
        self.target = WindowSwapTarget::create(gfx, self.hwnd, dpi, false)?;
        Ok(())
    }

    pub fn paint(&mut self, cfg: &AppConfig, fmts: &UiTextFormats) {
        let (w_dip, h_dip) = self.target.size_dip();
        self.controls = build_controls(self.active_tab, w_dip, cfg);

        let Ok(painter) = UiPainter::new(&self.target.dc) else {
            return;
        };
        // SAFETY: Direct2D BeginDraw/EndDraw pair on settings window DeviceContext.
        unsafe {
            self.target.dc.BeginDraw();
            self.target.dc.Clear(Some(&COLOR_PANEL_BG));
        }

        draw_sidebar(&painter, fmts, h_dip, &self.controls, self.hovered_idx);
        draw_tab_content(
            &painter,
            fmts,
            self.active_tab,
            w_dip,
            cfg,
            &self.controls,
            self.hovered_idx,
        );

        // SAFETY: Ending Direct2D frame and presenting SwapChain.
        let _end = unsafe { self.target.dc.EndDraw(None, None) };
        let _pres = self.target.present();
    }

    pub fn on_mouse_move(&mut self, x_px: f32, y_px: f32) -> bool {
        let scale = self.target.dpi / 96.0;
        let x = x_px / scale;
        let y = y_px / scale;
        let next = self.controls.iter().position(|c| c.rect.contains(x, y));
        if next != self.hovered_idx {
            self.hovered_idx = next;
            return true;
        }
        false
    }

    pub fn on_click(&mut self, x_px: f32, y_px: f32, cfg: &mut AppConfig) -> SettingsAction {
        let scale = self.target.dpi / 96.0;
        let x = x_px / scale;
        let y = y_px / scale;
        let Some(ctrl) = self.controls.iter().find(|c| c.rect.contains(x, y)) else {
            return SettingsAction::None;
        };
        apply_control_click(ctrl.id, self.hwnd, &mut self.active_tab, cfg)
    }

    /// Detaches and drops `WindowSwapTarget` (`SetTarget(None)` + flush) and returns the `HWND`
    /// so the caller can invoke `DestroyWindow` outside any `RefCell` borrow.
    pub fn release_target_for_close(self, gfx: &GraphicsContext) -> HWND {
        let hwnd = self.hwnd;
        drop(self);
        gfx.flush_deferred_releases();
        hwnd
    }

    /// Destroys the HWND and drops the `WindowSwapTarget` (`SetTarget(None)` + flush).
    pub fn close_and_destroy(self, gfx: &GraphicsContext) {
        let hwnd = self.release_target_for_close(gfx);
        // SAFETY: Destroying owned window handle cleanly on UI thread.
        let _ok = unsafe { DestroyWindow(hwnd) };
    }
}

fn apply_control_click(
    id: ControlId,
    hwnd: HWND,
    active_tab: &mut usize,
    cfg: &mut AppConfig,
) -> SettingsAction {
    match id {
        ControlId::Tab(idx) => {
            *active_tab = idx;
            return SettingsAction::None;
        }
        ControlId::DoubleClick(v) => cfg.mouse.double_click_action = v,
        ControlId::WheelMode(v) => cfg.mouse.wheel_behavior = v,
        ControlId::EdgeDebounce(v) => cfg.mouse.edge_turn_debounce = v,
        ControlId::ScrollStep(px) => cfg.mouse.wheel_scroll_step_px = px,
        ControlId::DefaultZoom(v) => cfg.view.default_zoom = v,
        ControlId::ToggleRtl => cfg.view.double_page_rtl = !cfg.view.double_page_rtl,
        ControlId::ToggleCoverAlone => {
            cfg.view.double_page_cover_alone = !cfg.view.double_page_cover_alone;
        }
        ControlId::TogglePinTop => cfg.view.pin_top_bar = !cfg.view.pin_top_bar,
        ControlId::TogglePinBottom => cfg.view.pin_bottom_bar = !cfg.view.pin_bottom_bar,
        ControlId::CanvasBg(rgb) => cfg.view.canvas_bg_rgb = rgb,
        ControlId::ToggleIcc => cfg.performance.enable_icc = !cfg.performance.enable_icc,
        ControlId::ToggleHdr => cfg.performance.enable_hdr = !cfg.performance.enable_hdr,
        ControlId::ToggleHqScale => {
            cfg.performance.high_quality_scaling = !cfg.performance.high_quality_scaling;
        }
        ControlId::CacheBudget(mb) => cfg.performance.cache_budget_mb = mb,
        ControlId::PreloadCount(b, a) => {
            cfg.performance.preload_before = b;
            cfg.performance.preload_after = a;
        }
        ControlId::ToggleArchives => cfg.files.enable_archives = !cfg.files.enable_archives,
        ControlId::ToggleLoopNav => cfg.files.loop_navigation = !cfg.files.loop_navigation,
        ControlId::AddCopyFolder => {
            if let Some(folder) = pick_folder(hwnd) {
                let s = folder.to_string_lossy().into_owned();
                if !cfg.files.copy_to_folders.contains(&s) {
                    cfg.files.copy_to_folders.push(s);
                }
            }
        }
        ControlId::ClearCopyFolders => cfg.files.copy_to_folders.clear(),
        ControlId::OpenConfigDir => {
            if let Ok(dir) = AppConfig::app_data_dir() {
                let _mk = std::fs::create_dir_all(&dir);
                open_dir_in_explorer(&dir);
            }
            return SettingsAction::None;
        }
    }
    cfg.sanitize();
    SettingsAction::ConfigChanged
}

fn build_controls(active_tab: usize, w_dip: f32, cfg: &AppConfig) -> Vec<ControlBox> {
    let mut out = Vec::with_capacity(28);
    let tabs = ["滑鼠與操作", "檢視與介面", "畫質與效能", "檔案與目錄"];
    for (i, label) in tabs.into_iter().enumerate() {
        out.push(ControlBox {
            id: ControlId::Tab(i),
            rect: RectF::new(10.0, 16.0 + i as f32 * 40.0, SIDEBAR_W_DIP - 20.0, 34.0),
            label: label.to_owned(),
            active: i == active_tab,
            is_toggle: false,
            swatch: None,
        });
    }

    let x = SIDEBAR_W_DIP + 20.0;
    let content_w = (w_dip - SIDEBAR_W_DIP - 36.0).max(260.0);
    match active_tab {
        0 => build_tab_mouse(&mut out, x, content_w, cfg),
        1 => build_tab_view(&mut out, x, content_w, cfg),
        2 => build_tab_perf(&mut out, x, content_w, cfg),
        _ => build_tab_files(&mut out, x, content_w, cfg),
    }
    out
}

fn push_segment_row(
    out: &mut Vec<ControlBox>,
    x: f32,
    y: f32,
    w: f32,
    items: &[(ControlId, &str, bool)],
) {
    let gap = 6.0;
    let bw = (w - gap * (items.len().saturating_sub(1) as f32)) / items.len().max(1) as f32;
    for (i, &(id, label, active)) in items.iter().enumerate() {
        out.push(ControlBox {
            id,
            rect: RectF::new(x + i as f32 * (bw + gap), y, bw, 28.0),
            label: label.to_owned(),
            active,
            is_toggle: false,
            swatch: None,
        });
    }
}

fn push_toggle_row(out: &mut Vec<ControlBox>, x: f32, y: f32, w: f32, id: ControlId, active: bool) {
    out.push(ControlBox {
        id,
        rect: RectF::new(x + w - 44.0, y, 42.0, 22.0),
        label: String::new(),
        active,
        is_toggle: true,
        swatch: None,
    });
}

fn build_tab_mouse(out: &mut Vec<ControlBox>, x: f32, w: f32, cfg: &AppConfig) {
    let m = &cfg.mouse;
    push_segment_row(
        out,
        x,
        70.0,
        w,
        &[
            (
                ControlId::DoubleClick(DoubleClickAction::ToggleFit100),
                "符合視窗 ↔ 100%",
                m.double_click_action == DoubleClickAction::ToggleFit100,
            ),
            (
                ControlId::DoubleClick(DoubleClickAction::ToggleFullscreen),
                "切換全螢幕",
                m.double_click_action == DoubleClickAction::ToggleFullscreen,
            ),
        ],
    );
    push_segment_row(
        out,
        x,
        142.0,
        w,
        &[
            (
                ControlId::WheelMode(WheelBehavior::SmartScrollAndTurn),
                "智慧捲動＋觸底換頁",
                m.wheel_behavior == WheelBehavior::SmartScrollAndTurn,
            ),
            (
                ControlId::WheelMode(WheelBehavior::AlwaysTurnPage),
                "總是換頁",
                m.wheel_behavior == WheelBehavior::AlwaysTurnPage,
            ),
            (
                ControlId::WheelMode(WheelBehavior::AlwaysZoom),
                "總是縮放",
                m.wheel_behavior == WheelBehavior::AlwaysZoom,
            ),
        ],
    );
    build_tab_mouse_edge_and_step(out, x, w, cfg);
}

fn build_tab_mouse_edge_and_step(out: &mut Vec<ControlBox>, x: f32, w: f32, cfg: &AppConfig) {
    let m = &cfg.mouse;
    push_segment_row(
        out,
        x,
        214.0,
        w,
        &[
            (
                ControlId::EdgeDebounce(EdgeTurnDebounce::Instant0ms),
                "0ms 即時",
                m.edge_turn_debounce == EdgeTurnDebounce::Instant0ms,
            ),
            (
                ControlId::EdgeDebounce(EdgeTurnDebounce::Fast60ms),
                "60ms 預設",
                m.edge_turn_debounce == EdgeTurnDebounce::Fast60ms,
            ),
            (
                ControlId::EdgeDebounce(EdgeTurnDebounce::Gentle150ms),
                "150ms",
                m.edge_turn_debounce == EdgeTurnDebounce::Gentle150ms,
            ),
            (
                ControlId::EdgeDebounce(EdgeTurnDebounce::Disabled),
                "關閉",
                m.edge_turn_debounce == EdgeTurnDebounce::Disabled,
            ),
        ],
    );
    push_segment_row(
        out,
        x,
        286.0,
        w,
        &[
            (
                ControlId::ScrollStep(80),
                "80 px",
                m.wheel_scroll_step_px == 80,
            ),
            (
                ControlId::ScrollStep(120),
                "120 px",
                m.wheel_scroll_step_px == 120,
            ),
            (
                ControlId::ScrollStep(180),
                "180 px",
                m.wheel_scroll_step_px == 180,
            ),
            (
                ControlId::ScrollStep(260),
                "260 px",
                m.wheel_scroll_step_px == 260,
            ),
        ],
    );
}

fn build_tab_view(out: &mut Vec<ControlBox>, x: f32, w: f32, cfg: &AppConfig) {
    let v = &cfg.view;
    push_segment_row(
        out,
        x,
        70.0,
        w,
        &[
            (
                ControlId::DefaultZoom(DefaultZoomPreset::FitWindow),
                "符合視窗",
                v.default_zoom == DefaultZoomPreset::FitWindow,
            ),
            (
                ControlId::DefaultZoom(DefaultZoomPreset::FitWidth),
                "符合寬度",
                v.default_zoom == DefaultZoomPreset::FitWidth,
            ),
            (
                ControlId::DefaultZoom(DefaultZoomPreset::Original100),
                "100%",
                v.default_zoom == DefaultZoomPreset::Original100,
            ),
            (
                ControlId::DefaultZoom(DefaultZoomPreset::RememberLast),
                "記憶上次",
                v.default_zoom == DefaultZoomPreset::RememberLast,
            ),
        ],
    );
    push_toggle_row(out, x, 126.0, w, ControlId::ToggleRtl, v.double_page_rtl);
    push_toggle_row(
        out,
        x,
        166.0,
        w,
        ControlId::ToggleCoverAlone,
        v.double_page_cover_alone,
    );
    push_toggle_row(out, x, 206.0, w, ControlId::TogglePinTop, v.pin_top_bar);
    push_toggle_row(
        out,
        x,
        246.0,
        w,
        ControlId::TogglePinBottom,
        v.pin_bottom_bar,
    );
    build_tab_view_swatches(out, x, v.canvas_bg_rgb);
}

fn build_tab_view_swatches(out: &mut Vec<ControlBox>, x: f32, current: [u8; 3]) {
    let swatches = [
        [0x1E, 0x1E, 0x1E],
        [0x10, 0x10, 0x10],
        [0x2B, 0x2B, 0x2B],
        [0x00, 0x00, 0x00],
    ];
    for (i, rgb) in swatches.into_iter().enumerate() {
        out.push(ControlBox {
            id: ControlId::CanvasBg(rgb),
            rect: RectF::new(x + i as f32 * 46.0, 314.0, 36.0, 26.0),
            label: String::new(),
            active: current == rgb,
            is_toggle: false,
            swatch: Some(rgb),
        });
    }
}

fn build_tab_perf(out: &mut Vec<ControlBox>, x: f32, w: f32, cfg: &AppConfig) {
    let p = &cfg.performance;
    push_toggle_row(out, x, 64.0, w, ControlId::ToggleIcc, p.enable_icc);
    push_toggle_row(out, x, 104.0, w, ControlId::ToggleHdr, p.enable_hdr);
    push_toggle_row(
        out,
        x,
        144.0,
        w,
        ControlId::ToggleHqScale,
        p.high_quality_scaling,
    );
    build_tab_perf_budgets(
        out,
        x,
        w,
        p.cache_budget_mb,
        p.preload_before,
        p.preload_after,
    );
}

fn build_tab_perf_budgets(
    out: &mut Vec<ControlBox>,
    x: f32,
    w: f32,
    budget_mb: u32,
    pre_b: usize,
    pre_a: usize,
) {
    push_segment_row(
        out,
        x,
        214.0,
        w,
        &[
            (ControlId::CacheBudget(128), "128 MB", budget_mb == 128),
            (ControlId::CacheBudget(256), "256 MB", budget_mb == 256),
            (ControlId::CacheBudget(512), "512 MB", budget_mb == 512),
            (ControlId::CacheBudget(1024), "1024 MB", budget_mb == 1024),
        ],
    );
    push_segment_row(
        out,
        x,
        286.0,
        w,
        &[
            (
                ControlId::PreloadCount(1, 2),
                "前1 / 後2",
                pre_b == 1 && pre_a == 2,
            ),
            (
                ControlId::PreloadCount(2, 3),
                "前2 / 後3 (預設)",
                pre_b == 2 && pre_a == 3,
            ),
            (
                ControlId::PreloadCount(3, 5),
                "前3 / 後5",
                pre_b == 3 && pre_a == 5,
            ),
        ],
    );
}

fn build_tab_files(out: &mut Vec<ControlBox>, x: f32, w: f32, cfg: &AppConfig) {
    push_toggle_row(
        out,
        x,
        64.0,
        w,
        ControlId::ToggleArchives,
        cfg.files.enable_archives,
    );
    push_toggle_row(
        out,
        x,
        104.0,
        w,
        ControlId::ToggleLoopNav,
        cfg.files.loop_navigation,
    );
    push_segment_row(
        out,
        x,
        180.0,
        w,
        &[
            (ControlId::AddCopyFolder, "新增「複製到」資料夾...", false),
            (ControlId::ClearCopyFolders, "清空目標清單", false),
        ],
    );
    push_segment_row(
        out,
        x,
        326.0,
        w,
        &[(
            ControlId::OpenConfigDir,
            "開啟設定檔所在資料夾 (%LOCALAPPDATA%\\SwiftView)",
            false,
        )],
    );
}

fn draw_sidebar(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    h_dip: f32,
    controls: &[ControlBox],
    hovered_idx: Option<usize>,
) {
    p.fill_rect(RectF::new(0.0, 0.0, SIDEBAR_W_DIP, h_dip), COLOR_CARD_BG);
    p.draw_line(SIDEBAR_W_DIP, 0.0, SIDEBAR_W_DIP, h_dip, 1.0, COLOR_DIVIDER);

    for (idx, ctrl) in controls.iter().enumerate() {
        if !matches!(ctrl.id, ControlId::Tab(_)) {
            continue;
        }
        let hovered = hovered_idx == Some(idx);
        if ctrl.active {
            p.fill_rounded(ctrl.rect, 6.0, rgba_u8(0x4D, 0xA3, 0xFF, 44));
            p.fill_rounded(
                RectF::new(ctrl.rect.x, ctrl.rect.y + 6.0, 3.0, ctrl.rect.h - 12.0),
                1.5,
                COLOR_ACCENT,
            );
        } else if hovered {
            p.fill_rounded(ctrl.rect, 6.0, rgba_u8(0xFF, 0xFF, 0xFF, 20));
        }
        let fg = if ctrl.active {
            COLOR_TEXT_HOVER
        } else {
            COLOR_TEXT
        };
        p.draw_text(
            &ctrl.label,
            RectF::new(
                ctrl.rect.x + 12.0,
                ctrl.rect.y,
                ctrl.rect.w - 16.0,
                ctrl.rect.h,
            ),
            &fmts.normal_left,
            fg,
        );
    }
}

fn draw_tab_content(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    active_tab: usize,
    w_dip: f32,
    cfg: &AppConfig,
    controls: &[ControlBox],
    hovered_idx: Option<usize>,
) {
    let x = SIDEBAR_W_DIP + 20.0;
    let w = (w_dip - SIDEBAR_W_DIP - 36.0).max(260.0);
    let titles = ["滑鼠與操作", "檢視與介面", "畫質與效能", "檔案與目錄"];
    p.draw_text(
        titles[active_tab.min(3)],
        RectF::new(x, 16.0, w, 26.0),
        &fmts.bold_left,
        COLOR_TEXT_HOVER,
    );

    draw_tab_labels(p, fmts, active_tab, x, w, cfg);

    for (idx, ctrl) in controls.iter().enumerate() {
        if matches!(ctrl.id, ControlId::Tab(_)) {
            continue;
        }
        let hovered = hovered_idx == Some(idx);
        if ctrl.is_toggle {
            p.draw_toggle(ctrl.rect, ctrl.active, hovered);
        } else if let Some([r, g, b]) = ctrl.swatch {
            p.fill_rounded(ctrl.rect, 5.0, rgba_u8(r, g, b, 255));
            let border = if ctrl.active {
                COLOR_ACCENT
            } else {
                COLOR_DIVIDER
            };
            p.stroke_rounded(ctrl.rect, 5.0, if ctrl.active { 2.0 } else { 1.0 }, border);
        } else {
            let bg = if ctrl.active {
                rgba_u8(0x4D, 0xA3, 0xFF, 58)
            } else if hovered {
                rgba_u8(0x46, 0x46, 0x46, 255)
            } else {
                COLOR_CONTROL_BG
            };
            p.fill_rounded(ctrl.rect, 5.0, bg);
            if ctrl.active {
                p.stroke_rounded(ctrl.rect, 5.0, 1.0, COLOR_ACCENT);
            }
            let fg = if ctrl.active || hovered {
                COLOR_TEXT_HOVER
            } else {
                COLOR_TEXT
            };
            p.draw_text(&ctrl.label, ctrl.rect, &fmts.small_center, fg);
        }
    }
}

fn draw_tab_labels(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    tab: usize,
    x: f32,
    w: f32,
    cfg: &AppConfig,
) {
    let rows: &[(f32, &str)] = match tab {
        0 => &[
            (46.0, "左鍵雙擊行為"),
            (118.0, "滑鼠滾輪預設行為"),
            (190.0, "長圖觸底換頁防抖延遲（首次觸底不刷新）"),
            (262.0, "滾輪單步捲動距離"),
        ],
        1 => &[
            (46.0, "預設縮放模式"),
            (126.0, "日漫雙頁由右至左翻頁 (RTL)"),
            (166.0, "雙頁模式首頁獨立顯示"),
            (206.0, "預設釘選頂部工具列"),
            (246.0, "預設釘選底部懸浮膠囊列"),
            (290.0, "畫布背景色"),
        ],
        2 => &[
            (64.0, "啟用內嵌 ICC 色彩管理 (moxcms)"),
            (104.0, "啟用 HDR 寬色域輸出（僅支援螢幕有效）"),
            (144.0, "高品質三次插值縮放 (High Quality Cubic)"),
            (190.0, "記憶體快取預算硬上限"),
            (262.0, "背景預載視窗頁數"),
        ],
        _ => &[
            (64.0, "啟用壓縮檔零解壓直讀 (ZIP / CBZ / 7z / RAR)"),
            (104.0, "循環瀏覽（最後一張接回第一張）"),
            (154.0, "「複製到」快捷目標資料夾"),
        ],
    };

    for &(y, text) in rows {
        p.draw_text(
            text,
            RectF::new(x, y, w - 54.0, 22.0),
            &fmts.normal_left,
            COLOR_TEXT,
        );
    }

    if tab == 3 {
        let summary = if cfg.files.copy_to_folders.is_empty() {
            "目前尚未設定快捷目標資料夾".to_owned()
        } else {
            cfg.files.copy_to_folders.join("\n")
        };
        p.fill_rounded(RectF::new(x, 220.0, w, 92.0), 6.0, COLOR_CARD_BG);
        p.draw_text(
            &summary,
            RectF::new(x + 10.0, 228.0, w - 20.0, 76.0),
            &fmts.hud_left,
            COLOR_TEXT_MUTED,
        );
    }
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

/// Installs the main window's message forwarder for owned settings window events.
pub fn set_settings_forwarder(f: SettingsMsgForwarder) {
    FORWARDER.with(|cell| cell.set(Some(f)));
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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
            // SAFETY: Closing settings window on Escape.
            let _ok = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: Destroying owned window cleanly.
            let _ok = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: Clearing userdata on destruction.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            LRESULT(0)
        }
        WM_SIZE | WM_DPICHANGED | WM_LBUTTONDOWN | WM_MOUSEMOVE => {
            let _ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            // SAFETY: Default window processing fallback.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => {
            // SAFETY: Default window processing.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
