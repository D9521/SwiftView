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
        WM_LBUTTONDOWN => handle_lbutton_down(hwnd, unpack_xy(lparam)),
        WM_LBUTTONUP => handle_lbutton_up(),
        WM_LBUTTONDBLCLK => handle_lbutton_dblclk(hwnd, unpack_xy(lparam)),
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

fn handle_lbutton_down(hwnd: HWND, (x_px, y_px): (f32, f32)) {
    let alt = is_key_down(VK_MENU.0);
    with_app(|app| {
        let scale = app.target.dpi / 96.0;
        let (x_dip, y_dip) = (x_px / scale, y_px / scale);

        if let Some(menu) = app.context_menu.take() {
            if menu.contains(x_dip, y_dip) {
                if let Some(cmd) = menu.on_click(x_dip, y_dip) {
                    app.handle_menu_command(cmd);
                } else {
                    app.context_menu = Some(menu);
                }
            }
            app.invalidate();
            return;
        }

        let hit = app
            .last_layout
            .as_ref()
            .map_or(HitTarget::None, |l| l.hit_test(x_dip, y_dip));
        if hit != HitTarget::None && hit != HitTarget::TitleDrag {
            if hit == HitTarget::PillScrubBar {
                unsafe { SetCapture(hwnd) };
            }
            app.handle_hit_click(hit, x_dip);
            return;
        }
        if app.viewport.on_mouse_down(x_px, y_px, alt) {
            unsafe { SetCapture(hwnd) };
            return;
        }
        if app.config.mouse.click_edges_to_turn && app.source.is_some() {
            let w_px = app.target.width_px as f32;
            if x_px < w_px * 0.16 {
                app.navigate_delta(-1, AlignOnOpen::Top);
            } else if x_px > w_px * 0.84 {
                app.navigate_delta(1, AlignOnOpen::Top);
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

fn handle_lbutton_dblclk(hwnd: HWND, (x_px, y_px): (f32, f32)) {
    with_app(|app| {
        if app.context_menu.take().is_some() {
            app.invalidate();
            return;
        }
        if app.source.is_none() {
            if let Some(path) = pick_open_file(hwnd) {
                app.open_path(&path);
            }
            return;
        }
        let scale = app.target.dpi / 96.0;
        let hit = app
            .last_layout
            .as_ref()
            .map_or(HitTarget::None, |l| l.hit_test(x_px / scale, y_px / scale));
        if hit != HitTarget::None {
            return;
        }
        let now = app.now_ms();
        let action =
            app.viewport
                .on_double_click(x_px, y_px, app.config.mouse.double_click_action, now);
        app.apply_viewport_action(action);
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
            let new_page = app.strip_layout.page_at_y(app.strip_scroll_y + 16.0);
            if new_page != app.current_index {
                app.current_index = new_page;
                app.request_current_window();
            }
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
            k if k == b'E' as u16 => app.handle_menu_command(MenuCommand::OpenExternal),
            k if k == VK_RETURN.0 => app.handle_menu_command(MenuCommand::RevealInExplorer),
            _ => return false,
        }
        return true;
    }
    if alt {
        match vk {
            k if k == b'H' as u16 => app.handle_menu_command(MenuCommand::ToggleHdr),
            k if k == b'W' as u16 => app.handle_menu_command(MenuCommand::ToggleSlideshow),
            k if k == b'B' as u16 => app.handle_menu_command(MenuCommand::ToggleBookmark),
            _ => return false,
        }
        return true;
    }
    false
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
        k if k == VK_INSERT.0 => app.handle_menu_command(MenuCommand::QuickCopyFirst),
        k if k == VK_DELETE.0 => app.delete_current_to_recycle_bin(),
        _ => {}
    }
}
