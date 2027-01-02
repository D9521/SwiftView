//! Native Win32 Per-Monitor V2 HiDPI frameless window, `GetMessageW` event loop,
//! maximized `WM_NCCALCSIZE` inset, minimum track bounds, drag-and-drop, and settings routing.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, PAINTSTRUCT, ScreenToClient,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_ESCAPE, VK_SHIFT};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, GetMessageW, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW,
    IsZoomed, LoadCursorW, MINMAXINFO, MSG, NCCALCSIZE_PARAMS, PostQuitMessage, RegisterClassW,
    SIZE_MINIMIZED, SW_SHOW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SetWindowPos, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SIZE, WM_SYSKEYDOWN, WM_TIMER, WM_WINDOWPOSCHANGED,
    WNDCLASSW, WS_EX_ACCEPTFILES, WS_OVERLAPPEDWINDOW,
};
use windows::core::{PCWSTR, Result as WinResult, w};

use crate::app::{
    AppController, IS_FULLSCREEN_FLAG, WM_APP_DECODE_READY, WM_APP_SYNC_TOPMOST,
    WM_APP_THUMB_READY, WM_APP_TOGGLE_FULLSCREEN,
};
use crate::input::{handle_key_down, handle_pointer_msg, unpack_xy};
use crate::overlay::HitTarget;
use crate::settings::set_settings_forwarder;

const MAIN_CLASS: PCWSTR = w!("SwiftViewMainWindowClass");
const RESIZE_BORDER_PX: i32 = 6;
const MIN_WIN_W_DIP: f32 = 520.0;
const MIN_WIN_H_DIP: f32 = 360.0;

thread_local! {
    static APP_STATE: RefCell<Option<AppController>> = const { RefCell::new(None) };
}

pub(crate) struct ComStaGuard;
impl Drop for ComStaGuard {
    fn drop(&mut self) {
        // SAFETY: Balances `CoInitializeEx(STA)` on the UI thread.
        unsafe { CoUninitialize() };
    }
}

/// Launches the SwiftView native Win32 + Direct2D window and runs the event-driven `GetMessageW` loop.
pub fn run_app(initial_path: Option<PathBuf>) -> WinResult<()> {
    let _com = init_ui_thread_platform();
    let hwnd = create_main_window(true)?;
    init_controller_for_hwnd(hwnd)?;

    if let Some(path) = initial_path {
        with_app(|app| app.open_path(&path));
    } else {
        with_app(|app| {
            if app.config.general.reopen_last_on_start
                && let Some(last) = app.config.files.recent_files.first().cloned()
            {
                let p = PathBuf::from(last);
                if p.exists() {
                    app.open_path(&p);
                }
            }
        });
    }

    let mut msg = MSG::default();
    loop {
        // SAFETY: Event-driven blocking Win32 message retrieval (0% idle CPU).
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        // SAFETY: Standard Win32 message dispatch.
        unsafe {
            let _t = TranslateMessage(&msg);
            let _d = DispatchMessageW(&msg);
        }
    }

    cleanup_app_state();
    Ok(())
}

pub(crate) fn init_ui_thread_platform() -> ComStaGuard {
    // SAFETY: Enabling Per-Monitor V2 HiDPI awareness and lightweight STA COM on the UI thread.
    unsafe {
        let _dpi = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
    set_settings_forwarder(forward_settings_msg);
    ComStaGuard
}

pub(crate) fn create_main_window(visible: bool) -> WinResult<HWND> {
    // SAFETY: Standard Win32 class registration and window creation.
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: cursor,
            lpszClassName: MAIN_CLASS,
            ..WNDCLASSW::default()
        };
        let _atom = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_ACCEPTFILES,
            MAIN_CLASS,
            w!("SwiftView"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1280,
            820,
            None,
            None,
            Some(hinstance.into()),
            None,
        )?;

        let dark: i32 = 1;
        let _dwm1 = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        let _dwm2 = DwmExtendFrameIntoClientArea(hwnd, &margins);
        // Trigger `WM_NCCALCSIZE` (`wparam = TRUE`) before first show so Windows drops the native
        // title bar on startup instead of waiting for the first manual window resize.
        let _frame = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        DragAcceptFiles(hwnd, true);

        if visible {
            let _s = ShowWindow(hwnd, SW_SHOW);
        }
        Ok(hwnd)
    }
}

pub(crate) fn init_controller_for_hwnd(hwnd: HWND) -> WinResult<()> {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    let ctrl = AppController::new(hwnd, dpi)?;
    APP_STATE.with(|slot| {
        *slot.borrow_mut() = Some(ctrl);
    });
    Ok(())
}

pub(crate) fn cleanup_app_state() {
    APP_STATE.with(|slot| {
        if let Some(mut ctrl) = slot.borrow_mut().take() {
            ctrl.record_current_reading_state();
            ctrl.flush_config_if_dirty();
            ctrl.flush_history_if_dirty();
            if let Some(win) = ctrl.settings_win.take() {
                win.close_and_destroy(&ctrl.gfx);
            }
        }
    });
}

pub(crate) fn with_app<R>(f: impl FnOnce(&mut AppController) -> R) -> Option<R> {
    APP_STATE.with(|slot| {
        let Ok(mut borrow) = slot.try_borrow_mut() else {
            return None;
        };
        borrow.as_mut().map(f)
    })
}

unsafe fn forward_settings_msg(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_PAINT => paint_settings_window(hwnd),
        WM_MOUSEMOVE => {
            let (x, y) = unpack_xy(lparam);
            with_app(|app| {
                if let Some(win) = &mut app.settings_win
                    && win.on_mouse_move(x, y)
                {
                    win.request_repaint();
                }
            });
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = unpack_xy(lparam);
            let close_h = with_app(|app| app.handle_settings_click(x, y)).flatten();
            if let Some(h) = close_h {
                let _ok = unsafe { DestroyWindow(h) };
            }
            Some(LRESULT(0))
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            with_app(|app| {
                if let Some(win) = &mut app.settings_win
                    && win.on_wheel(delta)
                {
                    win.request_repaint();
                }
            });
            Some(LRESULT(0))
        }
        WM_SIZE => resize_settings_window(hwnd, lparam),
        WM_CLOSE | WM_KEYDOWN if msg == WM_CLOSE || wparam.0 == VK_ESCAPE.0 as usize => {
            close_settings_window_now()
        }
        WM_DESTROY => {
            with_app(|app| app.settings_win = None);
            Some(LRESULT(0))
        }
        _ => None,
    }
}

fn resize_settings_window(hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    let w = (lparam.0 & 0xFFFF) as u32;
    let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    with_app(|app| {
        if let Some(win) = &mut app.settings_win {
            win.on_resize(&app.gfx, w, h, dpi);
            win.paint(&app.config, &app.fmts);
        }
    });
    Some(LRESULT(0))
}

fn close_settings_window_now() -> Option<LRESULT> {
    let close_h = with_app(|app| {
        app.flush_config_if_dirty();
        app.settings_win
            .take()
            .map(|win| win.release_target_for_close(&app.gfx))
    })
    .flatten();
    if let Some(h) = close_h {
        let _ok = unsafe { DestroyWindow(h) };
    }
    Some(LRESULT(0))
}

fn paint_settings_window(hwnd: HWND) -> Option<LRESULT> {
    let mut ps = PAINTSTRUCT::default();
    unsafe {
        let _hdc = BeginPaint(hwnd, &mut ps);
        let _e = EndPaint(hwnd, &ps);
    }
    with_app(|app| {
        if let Some(win) = &mut app.settings_win {
            win.paint(&app.config, &app.fmts);
        }
    });
    Some(LRESULT(0))
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                handle_nccalcsize(hwnd, lparam)
            } else {
                LRESULT(0)
            }
        }
        WM_GETMINMAXINFO => handle_get_minmaxinfo(hwnd, lparam),
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => handle_nc_hittest(hwnd, lparam),
        WM_PAINT => handle_paint_msg(hwnd),
        WM_SIZE => handle_size_msg(hwnd, wparam, lparam),
        WM_DPICHANGED => handle_dpi_changed_msg(hwnd, wparam, lparam),
        WM_WINDOWPOSCHANGED => {
            with_app(AppController::refresh_monitor_icc_if_changed);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_APP_DECODE_READY => {
            with_app(AppController::on_decode_ready);
            LRESULT(0)
        }
        WM_APP_THUMB_READY => {
            with_app(AppController::on_thumb_ready);
            LRESULT(0)
        }
        WM_APP_TOGGLE_FULLSCREEN => {
            with_app(AppController::apply_fullscreen_toggle_now);
            LRESULT(0)
        }
        WM_APP_SYNC_TOPMOST => {
            with_app(|app| app.apply_always_on_top_now());
            LRESULT(0)
        }
        WM_TIMER => {
            with_app(|app| app.on_timer(wparam.0));
            LRESULT(0)
        }
        WM_DROPFILES => {
            handle_drop_files(HDROP(wparam.0 as *mut core::ffi::c_void));
            LRESULT(0)
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN
        | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL => {
            handle_pointer_msg(hwnd, msg, wparam, lparam)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            handle_key_down(hwnd, wparam.0 as u16);
            LRESULT(0)
        }
        WM_CLOSE => handle_close_msg(hwnd),
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Insets a maximized frameless window cleanly to the monitor work area so edges & top-right
/// caption buttons are never clipped by Windows' 8px invisible sizing frame overhang.
fn handle_close_msg(hwnd: HWND) -> LRESULT {
    with_app(|app| {
        app.record_current_reading_state();
        app.flush_config_if_dirty();
        app.flush_history_if_dirty();
    });
    let _d = unsafe { DestroyWindow(hwnd) };
    LRESULT(0)
}

fn handle_nccalcsize(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let is_fullscreen = IS_FULLSCREEN_FLAG.load(Ordering::Relaxed);
    // SAFETY: Checking maximized state and adjusting `NCCALCSIZE_PARAMS.rgrc[0]` when zoomed.
    unsafe {
        if !is_fullscreen && IsZoomed(hwnd).as_bool() {
            let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
            if !params.is_null() {
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..MONITORINFO::default()
                };
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    (*params).rgrc[0] = mi.rcWork;
                }
            }
        }
    }
    LRESULT(0)
}

fn handle_get_minmaxinfo(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let ptr = lparam.0 as *mut MINMAXINFO;
    if !ptr.is_null() {
        // SAFETY: Querying DPI and writing minimum track dimensions to OS-provided `MINMAXINFO`.
        unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            let scale = dpi / 96.0;
            (*ptr).ptMinTrackSize.x = (MIN_WIN_W_DIP * scale).round() as i32;
            (*ptr).ptMinTrackSize.y = (MIN_WIN_H_DIP * scale).round() as i32;
        }
    }
    LRESULT(0)
}

fn handle_paint_msg(hwnd: HWND) -> LRESULT {
    let mut ps = PAINTSTRUCT::default();
    unsafe {
        let _hdc = BeginPaint(hwnd, &mut ps);
        let _e = EndPaint(hwnd, &ps);
    }
    with_app(AppController::paint);
    LRESULT(0)
}

fn handle_size_msg(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let w = (lparam.0 & 0xFFFF) as u32;
    let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
    if wparam.0 == SIZE_MINIMIZED as usize || w == 0 || h == 0 {
        with_app(AppController::on_minimized);
        return LRESULT(0);
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    with_app(|app| {
        app.on_restored_if_minimized();
        app.sync_surface_size(w, h, dpi);
        app.paint();
    });
    LRESULT(0)
}

fn handle_dpi_changed_msg(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let new_dpi = (wparam.0 & 0xFFFF) as u32 as f32;
    let suggested = lparam.0 as *const RECT;
    if !suggested.is_null() {
        let rc = unsafe { *suggested };
        let _pos = unsafe {
            SetWindowPos(
                hwnd,
                None,
                rc.left,
                rc.top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
    with_app(|app| {
        let (w, h) = crate::graphics::client_size_px_raw(hwnd);
        app.sync_surface_size(w, h, new_dpi);
        app.refresh_monitor_icc_if_changed();
        app.invalidate();
    });
    LRESULT(0)
}

fn handle_nc_hittest(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let (sx, sy) = unpack_xy(lparam);
    let mut rc = RECT::default();
    let _ok = unsafe { GetWindowRect(hwnd, &mut rc) };
    let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
    let fullscreen = IS_FULLSCREEN_FLAG.load(Ordering::Relaxed);

    if !zoomed && !fullscreen {
        let (px, py) = (sx as i32, sy as i32);
        let left = px < rc.left + RESIZE_BORDER_PX;
        let right = px >= rc.right - RESIZE_BORDER_PX;
        let top = py < rc.top + RESIZE_BORDER_PX;
        let bottom = py >= rc.bottom - RESIZE_BORDER_PX;
        if top && left {
            return LRESULT(HTTOPLEFT as isize);
        }
        if top && right {
            return LRESULT(HTTOPRIGHT as isize);
        }
        if bottom && left {
            return LRESULT(HTBOTTOMLEFT as isize);
        }
        if bottom && right {
            return LRESULT(HTBOTTOMRIGHT as isize);
        }
        if left {
            return LRESULT(HTLEFT as isize);
        }
        if right {
            return LRESULT(HTRIGHT as isize);
        }
        if top {
            return LRESULT(HTTOP as isize);
        }
        if bottom {
            return LRESULT(HTBOTTOM as isize);
        }
    }

    let mut pt = POINT {
        x: sx as i32,
        y: sy as i32,
    };
    let _ok = unsafe { ScreenToClient(hwnd, &mut pt) };
    let is_title_drag = with_app(|app| {
        if app.context_menu.is_some() {
            return false;
        }
        let scale = app.target.dpi / 96.0;
        app.last_layout.as_ref().is_some_and(|l| {
            l.hit_test(pt.x as f32 / scale, pt.y as f32 / scale) == HitTarget::TitleDrag
        })
    })
    .unwrap_or(false);

    if is_title_drag {
        LRESULT(HTCAPTION as isize)
    } else {
        LRESULT(HTCLIENT as isize)
    }
}

fn handle_drop_files(hdrop: HDROP) {
    // SAFETY: Querying VK_SHIFT state and dropped paths from valid HDROP handle.
    let shift_held = unsafe { (GetKeyState(i32::from(VK_SHIFT.0)) & (1i16 << 15)) != 0 };
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) }.min(10_000);
    let mut paths = Vec::with_capacity(count as usize);
    let mut buf = vec![0u16; 4096];
    for idx in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, idx, Some(&mut buf)) } as usize;
        if len > 0
            && let Some(slice) = buf.get(..len)
        {
            paths.push(PathBuf::from(String::from_utf16_lossy(slice)));
        }
    }
    unsafe { DragFinish(hdrop) };
    if paths.is_empty() {
        return;
    }
    with_app(|app| {
        if shift_held {
            app.append_dropped_paths(&paths);
        } else {
            app.open_dropped_paths(&paths);
        }
    });
}
