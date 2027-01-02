//! Pointer, scroll-wheel, and keyboard input dispatch for the main SwiftView window.

use swiftview_core::viewport::{AlignOnOpen, ViewMode, ZoomMode};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE,
    VK_F5, VK_INSERT, VK_LEFT, VK_MENU, VK_MULTIPLY, VK_NEXT, VK_OEM_4, VK_OEM_6, VK_OEM_MINUS,
    VK_OEM_PLUS, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, PostQuitMessage, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

use crate::app::AppController;
use crate::menu::{MenuCommand, pick_open_file};
use crate::overlay::HitTarget;
use crate::window::with_app;

pub fn unpack_xy(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    (x, y)
}

fn is_key_down(vk: u16) -> bool {
    unsafe { (GetKeyState(i32::from(vk)) & (1i16 << 15)) != 0 }
}

pub fn handle_pointer_msg(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => handle_mouse_move(unpack_xy(lparam)),
        WM_LBUTTONDOWN => handle_left_button(hwnd, unpack_xy(lparam), LeftClickKind::Single),
        WM_LBUTTONUP => handle_lbutton_up(),
        WM_LBUTTONDBLCLK => handle_left_button(hwnd, unpack_xy(lparam), LeftClickKind::Double),
        WM_MBUTTONDOWN => {
            with_app(AppController::handle_middle_click);
        }
        WM_RBUTTONDOWN => {
            with_app(|app| {
                app.rmb_down = true;
                app.rmb_used_for_zoom = false;
            });
        }
        WM_RBUTTONUP => {
            let (x_px, y_px) = unpack_xy(lparam);
            with_app(|app| {
                let show_menu = app.rmb_down && !app.rmb_used_for_zoom;
                app.rmb_down = false;
                app.rmb_used_for_zoom = false;
                if show_menu {
                    let scale = app.target.dpi / 96.0;
                    app.open_dark_context_menu(x_px / scale, y_px / scale);
                }
            });
        }
        WM_MOUSEWHEEL => handle_mouse_wheel(hwnd, wparam, lparam),
        _ => {}
    }
    LRESULT(0)
}

fn handle_mouse_move((x_px, y_px): (f32, f32)) {
    with_app(|app| {
        let scale = app.target.dpi / 96.0;
        let (x_dip, y_dip) = (x_px / scale, y_px / scale);
        app.cursor_dip = (x_dip, y_dip);

        let (win_w, win_h) = app.target.size_dip();
        if let Some(menu) = &mut app.context_menu {
            if menu.on_mouse_move(x_dip, y_dip, win_w, win_h) {
                app.invalidate();
            }
            return;
        }

        if app.scrubbing {
            app.scrub_to_x(x_dip);
            app.invalidate();
            return;
        }

        let now = app.now_ms();
        let drag_act = app.viewport.on_mouse_move(x_px, y_px, now);
        if drag_act != swiftview_core::viewport::ViewportAction::None {
            app.apply_viewport_action(drag_act);
            return;
        }

        let new_hover = app
            .last_layout
            .as_ref()
            .map_or(HitTarget::None, |l| l.hit_test(x_dip, y_dip));
        if new_hover != app.hovered || new_hover == HitTarget::PillScrubBar {
            app.hovered = new_hover;
        }
        app.invalidate();
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeftClickKind {
    Single,
    Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeftClickDispatch {
    /// Invoke an overlay button/control click, optionally capturing the mouse for scrubbing.
    OverlayClick { hit: HitTarget, capture: bool },
    /// Absorb the click on non-interactive overlay chrome or guarded double-click targets.
    Absorb,
    /// Single click on the image canvas (pan or edge-turn).
    CanvasSingleClick,
    /// Double click on canvas: open file picker when empty, or invoke `double_click_action`.
    CanvasDoubleClick { open_file_when_empty: bool },
}

/// Pure left-click dispatch policy shared by `WM_LBUTTONDOWN` and `WM_LBUTTONDBLCLK`.
///
/// With `CS_DBLCLKS` enabled on the main window, Windows translates every 2nd rapid click
/// within the double-click window into `WM_LBUTTONDBLCLK`. Interactive overlay buttons treat
/// double-clicks identically to single clicks so rapid clicks never drop, while window chrome
/// buttons and overlay backgrounds absorb double-clicks without leaking to the canvas.
#[must_use]
pub(crate) const fn classify_left_click(
    kind: LeftClickKind,
    hit: HitTarget,
    has_source: bool,
) -> LeftClickDispatch {
    match hit {
        HitTarget::None => match kind {
            LeftClickKind::Single => LeftClickDispatch::CanvasSingleClick,
            LeftClickKind::Double => LeftClickDispatch::CanvasDoubleClick {
                open_file_when_empty: !has_source,
            },
        },
        HitTarget::TitleDrag
        | HitTarget::ToolbarBg
        | HitTarget::PillBg
        | HitTarget::ThumbStripBg => LeftClickDispatch::Absorb,
        HitTarget::WinFullscreen
        | HitTarget::WinMinimize
        | HitTarget::WinMaximize
        | HitTarget::WinClose => match kind {
            LeftClickKind::Single => LeftClickDispatch::OverlayClick {
                hit,
                capture: false,
            },
            LeftClickKind::Double => LeftClickDispatch::Absorb,
        },
        HitTarget::PillScrubBar => LeftClickDispatch::OverlayClick { hit, capture: true },
        HitTarget::TopFile
        | HitTarget::TopBookmark
        | HitTarget::TopGroup
        | HitTarget::TopZoom
        | HitTarget::TopHdr
        | HitTarget::TopImage
        | HitTarget::TopSlideshow
        | HitTarget::TopCopyTo
        | HitTarget::TopPin
        | HitTarget::PillOpen
        | HitTarget::PillThumbs
        | HitTarget::PillZoomOut
        | HitTarget::PillZoomToggle
        | HitTarget::PillZoomIn
        | HitTarget::PillRotateCw
        | HitTarget::PillPrev
        | HitTarget::PillNext
        | HitTarget::PillPin
        | HitTarget::ThumbItem(_) => LeftClickDispatch::OverlayClick {
            hit,
            capture: false,
        },
    }
}

fn consume_context_menu_click(app: &mut AppController, x_dip: f32, y_dip: f32) -> bool {
    let Some(menu) = app.context_menu.take() else {
        return false;
    };
    if menu.contains(x_dip, y_dip) {
        if let Some(cmd) = menu.on_click(x_dip, y_dip) {
            app.handle_menu_command(cmd);
        } else {
            app.context_menu = Some(menu);
        }
    }
    app.invalidate();
    true
}

fn handle_canvas_single_click(
    app: &mut AppController,
    hwnd: HWND,
    x_px: f32,
    y_px: f32,
    alt: bool,
) {
    if app.viewport.on_mouse_down(x_px, y_px, alt) {
        // SAFETY: Capturing pointer for active canvas pan drag on valid main HWND.
        unsafe { SetCapture(hwnd) };
        return;
    }
    if !app.config.mouse.click_edges_to_turn || app.source.is_none() {
        return;
    }
    let w_px = app.target.width_px as f32;
    if x_px < w_px * 0.16 {
        app.navigate_delta(-1, AlignOnOpen::Top);
    } else if x_px > w_px * 0.84 {
        app.navigate_delta(1, AlignOnOpen::Top);
    }
}

fn handle_left_button(hwnd: HWND, (x_px, y_px): (f32, f32), kind: LeftClickKind) {
    let alt = matches!(kind, LeftClickKind::Single) && is_key_down(VK_MENU.0);
    with_app(|app| {
        let scale = app.target.dpi / 96.0;
        let (x_dip, y_dip) = (x_px / scale, y_px / scale);

        if consume_context_menu_click(app, x_dip, y_dip) {
            return;
        }

        let hit = app
            .last_layout
            .as_ref()
            .map_or(HitTarget::None, |l| l.hit_test(x_dip, y_dip));
        match classify_left_click(kind, hit, app.source.is_some()) {
            LeftClickDispatch::OverlayClick { hit, capture } => {
                if capture {
                    // SAFETY: Capturing pointer while scrubbing on valid main HWND.
                    unsafe { SetCapture(hwnd) };
                }
                app.handle_hit_click(hit, x_dip);
            }
            LeftClickDispatch::Absorb => {}
            LeftClickDispatch::CanvasSingleClick => {
                handle_canvas_single_click(app, hwnd, x_px, y_px, alt);
            }
            LeftClickDispatch::CanvasDoubleClick {
                open_file_when_empty: true,
            } => {
                if let Some(path) = pick_open_file(hwnd) {
                    app.open_path(&path);
                }
            }
            LeftClickDispatch::CanvasDoubleClick {
                open_file_when_empty: false,
            } => {
                let now = app.now_ms();
                let action = app.viewport.on_double_click(
                    x_px,
                    y_px,
                    app.config.mouse.double_click_action,
                    now,
                );
                app.apply_viewport_action(action);
            }
        }
    });
}

fn handle_lbutton_up() {
    let _ok = unsafe { ReleaseCapture() };
    with_app(|app| {
        app.scrubbing = false;
        app.viewport.on_mouse_up();
    });
}

fn handle_mouse_wheel(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
    let (sx, sy) = unpack_xy(lparam);
    let mut pt = POINT {
        x: sx as i32,
        y: sy as i32,
    };
    let _ok = unsafe { ScreenToClient(hwnd, &mut pt) };
    let ctrl = is_key_down(VK_CONTROL.0);

    with_app(|app| {
        app.context_menu = None;
        let zoom_mod = ctrl || app.rmb_down;
        if app.rmb_down {
            app.rmb_used_for_zoom = true;
        }
        let scale = app.target.dpi / 96.0;
        let (x_dip, y_dip) = (pt.x as f32 / scale, pt.y as f32 / scale);
        let over_thumb_strip = !zoom_mod
            && app.show_thumbs
            && app
                .last_layout
                .as_ref()
                .and_then(|l| l.thumb_strip.as_ref())
                .is_some_and(|s| s.strip_rect.contains(x_dip, y_dip));
        if over_thumb_strip && app.scroll_thumb_strip_by_wheel(delta) {
            return;
        }
        if app.view_mode == ViewMode::Strip && !zoom_mod {
            let step = app.config.mouse.wheel_scroll_step_px as f32;
            let shift = -(delta as f32 / 120.0) * step;
            let max_y = (app.strip_layout.total_height() - app.target.height_px as f32).max(0.0);
            app.strip_scroll_y = (app.strip_scroll_y + shift).clamp(0.0, max_y);
            app.reading.pending_strip_anchor = None;
            let _ = app.capture_strip_anchor_if_in_strip();
            let new_page = app.strip_layout.page_at_y(app.strip_scroll_y + 16.0);
            if new_page != app.current_index {
                app.current_index = new_page;
                app.request_current_window();
            }
            app.record_current_reading_state();
            app.sync_strip_animations();
            app.invalidate();
            return;
        }

        let now = app.now_ms();
        let act = app.viewport.on_wheel(
            delta,
            pt.x as f32,
            pt.y as f32,
            zoom_mod,
            &app.config.mouse,
            now,
        );
        app.apply_viewport_action(act);
    });
}

pub fn handle_key_down(hwnd: HWND, vk: u16) {
    let ctrl = is_key_down(VK_CONTROL.0);
    let shift = is_key_down(VK_SHIFT.0);
    let alt = is_key_down(VK_MENU.0);

    if vk == VK_F5.0 {
        let close_hwnd = with_app(AppController::toggle_settings_window).flatten();
        if let Some(h) = close_hwnd {
            let _d = unsafe { DestroyWindow(h) };
        }
        return;
    }

    with_app(|app| {
        if vk == VK_ESCAPE.0 && app.context_menu.take().is_some() {
            app.invalidate();
            return;
        }
        if dispatch_modifier_key(app, hwnd, vk, ctrl, shift, alt) {
            return;
        }
        if dispatch_nav_or_view_key(app, vk, shift) {
            return;
        }
        dispatch_zoom_or_tool_key(app, vk, shift);
    });
}

fn dispatch_modifier_key(
    app: &mut AppController,
    hwnd: HWND,
    vk: u16,
    ctrl: bool,
    shift: bool,
    alt: bool,
) -> bool {
    if ctrl {
        return dispatch_ctrl_key(app, hwnd, vk, shift, alt);
    }
    if alt {
        return dispatch_alt_key(app, vk);
    }
    false
}

fn dispatch_ctrl_key(app: &mut AppController, hwnd: HWND, vk: u16, shift: bool, alt: bool) -> bool {
    if dispatch_ctrl_combo_shortcut(app, vk, shift, alt) {
        return true;
    }
    match vk {
        k if k == b'O' as u16 => {
            if let Some(p) = pick_open_file(hwnd) {
                app.open_path(&p);
            }
        }
        k if k == b'C' as u16 => {
            let cmd = if shift {
                MenuCommand::CopyPath
            } else {
                MenuCommand::CopyImage
            };
            app.handle_menu_command(cmd);
        }
        k if k == b'V' as u16 => app.handle_menu_command(MenuCommand::PasteImage),
        k if k == b'A' as u16 => app.handle_menu_command(MenuCommand::ToggleAlwaysOnTop),
        k if k == b'E' as u16 => app.handle_menu_command(if shift {
            MenuCommand::CopyExifInfo
        } else {
            MenuCommand::OpenExternal
        }),
        k if k == b'R' as u16 => app.jump_random_page(),
        k if k == VK_NEXT.0 => app.jump_pages_by(100),
        k if k == VK_PRIOR.0 => app.jump_pages_by(-100),
        k if k == VK_RETURN.0 => app.handle_menu_command(MenuCommand::RevealInExplorer),
        _ => return false,
    }
    true
}

fn dispatch_ctrl_combo_shortcut(app: &mut AppController, vk: u16, shift: bool, alt: bool) -> bool {
    if !shift && !alt && (b'1' as u16..=b'9' as u16).contains(&vk) {
        app.set_slideshow_interval_secs(u32::from(vk - b'0' as u16));
        return true;
    }
    if shift && !alt && (b'1' as u16..=b'4' as u16).contains(&vk) {
        app.transfer_current_to_photo_slot(usize::from(vk - b'1' as u16));
        return true;
    }
    if alt && !shift && vk == b'S' as u16 {
        app.handle_menu_command(MenuCommand::SaveDisplayAs);
        return true;
    }
    if shift && alt && vk == b'C' as u16 {
        app.handle_menu_command(MenuCommand::CopyDisplayedView);
        return true;
    }
    false
}

fn dispatch_alt_key(app: &mut AppController, vk: u16) -> bool {
    match vk {
        k if k == b'H' as u16 => app.handle_menu_command(MenuCommand::ToggleHdr),
        k if k == b'W' as u16 => app.handle_menu_command(MenuCommand::ToggleSlideshow),
        k if k == b'B' as u16 => app.handle_menu_command(MenuCommand::ToggleBookmark),
        k if k == b'I' as u16 => app.handle_menu_command(MenuCommand::CycleColorMode),
        k if k == b'D' as u16 => app.handle_menu_command(MenuCommand::ToggleRawPreview),
        _ => return false,
    }
    true
}

fn pan_by_arrow_key(app: &mut AppController, vk: u16) -> bool {
    let step = app.config.mouse.wheel_scroll_step_px as f32;
    let delta = match vk {
        k if k == VK_LEFT.0 => (step, 0.0),
        k if k == VK_RIGHT.0 => (-step, 0.0),
        k if k == VK_UP.0 => (0.0, step),
        k if k == VK_DOWN.0 => (0.0, -step),
        _ => return false,
    };
    if app.viewport.on_mouse_down(0.0, 0.0, false) {
        let now = app.now_ms();
        let act = app.viewport.on_mouse_move(delta.0, delta.1, now);
        app.viewport.on_mouse_up();
        app.apply_viewport_action(act);
    }
    true
}

fn dispatch_page_step_key(app: &mut AppController, vk: u16, shift: bool) -> bool {
    if app.config.general.arrow_keys_pan_only && pan_by_arrow_key(app, vk) {
        return true;
    }
    if shift && (vk == VK_SPACE.0 || vk == VK_BACK.0) {
        app.nudge_single_page(if vk == VK_SPACE.0 { 1 } else { -1 });
        return true;
    }
    if shift && (vk == VK_NEXT.0 || vk == VK_RIGHT.0) {
        app.jump_pages_by(10);
        return true;
    }
    if shift && (vk == VK_PRIOR.0 || vk == VK_LEFT.0) {
        app.jump_pages_by(-10);
        return true;
    }
    if vk == VK_RIGHT.0 || vk == VK_NEXT.0 || vk == VK_SPACE.0 {
        app.navigate_delta(1, AlignOnOpen::Top);
        return true;
    }
    if vk == VK_LEFT.0 || vk == VK_PRIOR.0 || vk == VK_BACK.0 {
        app.navigate_delta(-1, AlignOnOpen::Bottom);
        return true;
    }
    false
}

fn dispatch_nav_or_view_key(app: &mut AppController, vk: u16, shift: bool) -> bool {
    if dispatch_page_step_key(app, vk, shift) {
        return true;
    }
    match vk {
        k if k == VK_OEM_4.0 => app.switch_adjacent_source(-1),
        k if k == VK_OEM_6.0 => app.switch_adjacent_source(1),
        k if k == b'S' as u16 => app.handle_menu_command(MenuCommand::ViewSwapDoubleSides),
        k if k == b'C' as u16 => app.handle_menu_command(MenuCommand::ViewToggleCoverAlone),
        k if k == b'1' as u16 => app.set_view_mode(ViewMode::Single),
        k if k == b'2' as u16 => app.handle_menu_command(MenuCommand::ViewDoubleRtl),
        k if k == b'3' as u16 => app.handle_menu_command(MenuCommand::ViewDoubleLtr),
        k if k == b'5' as u16 => app.set_view_mode(ViewMode::Strip),
        k if k == VK_RETURN.0 => {
            app.apply_viewport_action(swiftview_core::viewport::ViewportAction::ToggleFullscreen)
        }
        k if k == VK_ESCAPE.0 => {
            if app.is_fullscreen {
                app.apply_viewport_action(
                    swiftview_core::viewport::ViewportAction::ToggleFullscreen,
                );
            } else if app.config.general.esc_to_exit {
                unsafe { PostQuitMessage(0) };
            }
        }
        k if k == b'X' as u16 => unsafe { PostQuitMessage(0) },
        _ => return false,
    }
    true
}

fn dispatch_zoom_or_tool_key(app: &mut AppController, vk: u16, shift: bool) {
    let now = app.now_ms();
    match vk {
        k if k == VK_OEM_PLUS.0 || k == 0x6B => {
            let a = app.viewport.zoom_step_center(true);
            app.apply_viewport_action(a);
        }
        k if k == VK_OEM_MINUS.0 || k == 0x6D => {
            let a = app.viewport.zoom_step_center(false);
            app.apply_viewport_action(a);
        }
        k if k == b'0' as u16 || k == 0x60 => {
            app.viewport.set_zoom_mode(ZoomMode::Original100, now);
            app.invalidate();
        }
        k if k == VK_MULTIPLY.0 => {
            app.viewport.set_zoom_mode(ZoomMode::FitWindow, now);
            app.invalidate();
        }
        k if k == b'L' as u16 => app.handle_menu_command(MenuCommand::ZoomToggleLock),
        k if k == b'R' as u16 => app.handle_menu_command(if shift {
            MenuCommand::RotateCcw
        } else {
            MenuCommand::RotateCw
        }),
        k if k == b'H' as u16 => app.handle_menu_command(MenuCommand::FlipH),
        k if k == b'V' as u16 => app.handle_menu_command(MenuCommand::FlipV),
        k if k == VK_TAB.0 => app.handle_menu_command(MenuCommand::ToggleExif),
        k if k == VK_INSERT.0 => app.handle_menu_command(if shift {
            MenuCommand::PhotoSlot2
        } else {
            MenuCommand::PhotoSlot1
        }),
        k if k == VK_DELETE.0 => app.delete_current_to_recycle_bin(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use swiftview_core::config::AppConfig;
    use swiftview_core::viewport::ViewMode;

    use super::*;
    use crate::overlay::{OverlayLayout, OverlayModel};

    fn sample_layout() -> OverlayLayout {
        let cfg = AppConfig::default();
        let model = OverlayModel {
            title_text: "page01.jpg [1/20]".to_owned(),
            is_maximized: false,
            is_fullscreen: false,
            has_image: true,
            page_index: 0,
            total_pages: 20,
            multipage_info: None,
            view_mode: ViewMode::Single,
            hdr_active: false,
            bookmarked: false,
            slideshow_active: false,
            show_thumbs: true,
            show_exif: false,
            exif_lines: Vec::new(),
            secondary_exif_lines: Vec::new(),
            toast_text: None,
            top_visible: true,
            bottom_visible: true,
            hovered: HitTarget::None,
            scrub_hover_page: None,
            thumb_scroll_start: Some(0),
            thumb_names: Vec::new(),
        };
        OverlayLayout::compute(1280.0, 820.0, &model, &cfg)
    }

    #[test]
    fn rapid_alternating_clicks_fire_every_time_on_interactive_buttons() {
        let repeatable_targets = [
            HitTarget::PillPrev,
            HitTarget::PillNext,
            HitTarget::PillZoomIn,
            HitTarget::PillZoomOut,
            HitTarget::PillZoomToggle,
            HitTarget::PillRotateCw,
            HitTarget::PillThumbs,
            HitTarget::PillPin,
            HitTarget::ThumbItem(3),
            HitTarget::TopHdr,
            HitTarget::TopSlideshow,
            HitTarget::TopPin,
        ];

        // Windows CS_DBLCLKS delivers Single, Double, Single, Double... for rapid clicks.
        let rapid_sequence = [
            LeftClickKind::Single,
            LeftClickKind::Double,
            LeftClickKind::Single,
            LeftClickKind::Double,
            LeftClickKind::Single,
            LeftClickKind::Double,
            LeftClickKind::Single,
            LeftClickKind::Double,
            LeftClickKind::Single,
            LeftClickKind::Double,
        ];

        for target in repeatable_targets {
            let fired = rapid_sequence
                .iter()
                .filter(|&&kind| {
                    classify_left_click(kind, target, true)
                        == LeftClickDispatch::OverlayClick {
                            hit: target,
                            capture: false,
                        }
                })
                .count();
            assert_eq!(fired, rapid_sequence.len(), "dropped clicks on {target:?}");
        }

        // Scrub bar also accepts both Single and Double clicks with mouse capture enabled.
        for kind in [LeftClickKind::Single, LeftClickKind::Double] {
            assert_eq!(
                classify_left_click(kind, HitTarget::PillScrubBar, true),
                LeftClickDispatch::OverlayClick {
                    hit: HitTarget::PillScrubBar,
                    capture: true,
                }
            );
        }
    }

    #[test]
    fn pill_gap_and_overlay_backgrounds_absorb_clicks_without_canvas_leak() {
        let layout = sample_layout();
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

        let gap_x = (prev_btn.rect.right() + next_btn.rect.x) * 0.5;
        let gap_y = prev_btn.rect.y + prev_btn.rect.h * 0.5;
        let gap_hit = layout.hit_test(gap_x, gap_y);
        assert_eq!(gap_hit, HitTarget::PillBg);

        for bg in [
            gap_hit,
            HitTarget::ToolbarBg,
            HitTarget::ThumbStripBg,
            HitTarget::TitleDrag,
        ] {
            for has_source in [false, true] {
                assert_eq!(
                    classify_left_click(LeftClickKind::Single, bg, has_source),
                    LeftClickDispatch::Absorb
                );
                assert_eq!(
                    classify_left_click(LeftClickKind::Double, bg, has_source),
                    LeftClickDispatch::Absorb
                );
            }
        }
    }

    #[test]
    fn canvas_double_click_preserves_image_action_and_empty_open_dialog() {
        let layout = sample_layout();
        let canvas_hit = layout.hit_test(640.0, 410.0);
        assert_eq!(canvas_hit, HitTarget::None);

        assert_eq!(
            classify_left_click(LeftClickKind::Single, canvas_hit, true),
            LeftClickDispatch::CanvasSingleClick
        );
        assert_eq!(
            classify_left_click(LeftClickKind::Double, canvas_hit, true),
            LeftClickDispatch::CanvasDoubleClick {
                open_file_when_empty: false,
            }
        );
        assert_eq!(
            classify_left_click(LeftClickKind::Double, canvas_hit, false),
            LeftClickDispatch::CanvasDoubleClick {
                open_file_when_empty: true,
            }
        );
    }

    #[test]
    fn window_control_buttons_absorb_double_click_to_prevent_duplicate_actions() {
        for btn in [
            HitTarget::WinClose,
            HitTarget::WinMaximize,
            HitTarget::WinMinimize,
            HitTarget::WinFullscreen,
        ] {
            assert_eq!(
                classify_left_click(LeftClickKind::Single, btn, true),
                LeftClickDispatch::OverlayClick {
                    hit: btn,
                    capture: false,
                }
            );
            assert_eq!(
                classify_left_click(LeftClickKind::Double, btn, true),
                LeftClickDispatch::Absorb
            );
            assert_eq!(
                classify_left_click(LeftClickKind::Double, btn, false),
                LeftClickDispatch::Absorb
            );
        }
    }
}
