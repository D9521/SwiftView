//! Native Win32 Per-Monitor V2 HiDPI frameless window, `GetMessageW` event loop,
//! maximized NCCALCSIZE inset, minimum track bounds, dark context menu routing, and `--self-verify`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use swiftview_core::viewport::{AlignOnOpen, ViewMode, ZoomMode};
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
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE,
    VK_F5, VK_INSERT, VK_LEFT, VK_MENU, VK_MULTIPLY, VK_NEXT, VK_OEM_MINUS, VK_OEM_PLUS, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, GetMessageW, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW,
    IsZoomed, LoadCursorW, MINMAXINFO, MSG, NCCALCSIZE_PARAMS, PM_REMOVE, PeekMessageW,
    PostQuitMessage, RegisterClassW, SIZE_MINIMIZED, SW_SHOW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow, TranslateMessage, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SIZE, WM_SYSKEYDOWN,
    WM_TIMER, WNDCLASSW, WS_EX_ACCEPTFILES, WS_OVERLAPPEDWINDOW,
};
use windows::core::{PCWSTR, Result as WinResult, w};

use crate::menu::{MenuCommand, pick_open_file};
use crate::overlay::HitTarget;
use crate::settings_win::{SettingsWindow, set_settings_forwarder};
use crate::window_state::{
    AppController, IS_FULLSCREEN_FLAG, WM_APP_DECODE_READY, WM_APP_SYNC_TOPMOST,
    WM_APP_TOGGLE_FULLSCREEN,
};

const MAIN_CLASS: PCWSTR = w!("SwiftViewMainWindowClass");
const RESIZE_BORDER_PX: i32 = 6;
const MIN_WIN_W_DIP: f32 = 520.0;
const MIN_WIN_H_DIP: f32 = 360.0;

thread_local! {
    static APP_STATE: RefCell<Option<AppController>> = const { RefCell::new(None) };
}

struct ComStaGuard;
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

struct FlipBenchStats {
    flip_ms: f64,
    peak_private_bytes: usize,
    peak_ws_bytes: usize,
    cache_peak_bytes: usize,
    cache_budget_bytes: usize,
    tile_count_seen: usize,
    archive_entries: usize,
}

/// Automated Phase 4 hardware + Direct2D self-verification benchmark (writes report to `out_file`).
pub fn run_self_verify(bench_dir: &Path, archive_path: &Path, out_file: &Path) -> WinResult<()> {
    let t_start = Instant::now();
    let _com = init_ui_thread_platform();
    let hwnd = create_main_window(false)?;
    init_controller_for_hwnd(hwnd)?;
    with_app(AppController::paint);
    let cold_start_ms = t_start.elapsed().as_secs_f64() * 1000.0;

    let idle_mem = query_process_metrics();
    let flip = run_flip_and_archive_bench(bench_dir, archive_path, &idle_mem);
    let (before_f5, after_1_f5, after_11_f5) = run_f5_cycle_bench();

    cleanup_app_state();
    // SAFETY: Destroying hidden benchmark window cleanly.
    let _d = unsafe { DestroyWindow(hwnd) };

    let report = format_verify_report(
        cold_start_ms,
        &idle_mem,
        &flip,
        &before_f5,
        &after_1_f5,
        &after_11_f5,
    );
    let _w = std::fs::write(out_file, report);
    Ok(())
}

fn run_flip_and_archive_bench(
    bench_dir: &Path,
    archive_path: &Path,
    idle: &ProcessMetrics,
) -> FlipBenchStats {
    let mut peak_private = idle.private_bytes;
    let mut peak_ws = idle.working_set_bytes;
    let mut cache_peak = 0usize;
    let mut cache_budget = 0usize;

    with_app(|app| {
        cache_budget = app.page_cache.budget_bytes();
        app.open_path(bench_dir);
    });

    let t0 = Instant::now();
    for step in 0..200usize {
        with_app(|app| {
            let total = app.source.as_ref().map_or(1, |s| s.len()).max(1);
            app.navigate_to(step % total, AlignOnOpen::Top);
        });
        drain_messages_briefly(Duration::from_millis(8));
        with_app(|app| {
            app.on_decode_ready();
            app.paint();
            cache_peak = cache_peak.max(app.page_cache.current_bytes());
        });
        let m = query_process_metrics();
        peak_private = peak_private.max(m.private_bytes);
        peak_ws = peak_ws.max(m.working_set_bytes);
    }

    let tile_count_seen = verify_tall_image_tiling();
    let archive_entries = verify_archive_open(archive_path);
    FlipBenchStats {
        flip_ms: t0.elapsed().as_secs_f64() * 1000.0,
        peak_private_bytes: peak_private,
        peak_ws_bytes: peak_ws,
        cache_peak_bytes: cache_peak,
        cache_budget_bytes: cache_budget,
        tile_count_seen,
        archive_entries,
    }
}

fn verify_tall_image_tiling() -> usize {
    with_app(|app| {
        if let Some(src) = &app.source {
            let last = src.len().saturating_sub(1);
            app.navigate_to(last, AlignOnOpen::Top);
        }
    });
    wait_for_current_decode(Duration::from_secs(3));
    let mut tiles = 0usize;
    with_app(|app| {
        app.paint();
        if let Some(img) = app.page_cache.get(app.source_id, app.current_index)
            && let Some(frame) = img.primary_frame()
        {
            tiles = crate::renderer::compute_tile_grid(
                frame.width,
                frame.height,
                app.gfx.max_tile_size,
            )
            .len();
        }
    });
    tiles
}

fn verify_archive_open(archive_path: &Path) -> usize {
    with_app(|app| app.open_path(archive_path));
    wait_for_current_decode(Duration::from_secs(3));
    let mut entries = 0usize;
    with_app(|app| {
        app.paint();
        entries = app.source.as_ref().map_or(0, |s| s.len());
    });
    entries
}

fn run_one_f5_cycle() {
    with_app(|app| {
        if let Ok(win) = SettingsWindow::open(app.hwnd, &app.gfx, &app.config, &app.fmts) {
            app.settings_win = Some(win);
        }
    });
    drain_messages_briefly(Duration::from_millis(15));
    let close_hwnd = with_app(|app| {
        app.settings_win
            .take()
            .map(|win| win.release_target_for_close(&app.gfx))
    })
    .flatten();
    if let Some(h) = close_hwnd {
        // SAFETY: Destroying settings HWND outside `APP_STATE` borrow avoids re-entrancy.
        let _ok = unsafe { DestroyWindow(h) };
    }
    drain_messages_briefly(Duration::from_millis(15));
}

fn run_f5_cycle_bench() -> (ProcessMetrics, ProcessMetrics, ProcessMetrics) {
    let before = query_process_metrics();
    run_one_f5_cycle();
    let after_1 = query_process_metrics();
    for _ in 0..10 {
        run_one_f5_cycle();
    }
    (before, after_1, query_process_metrics())
}

fn format_verify_report(
    cold_start_ms: f64,
    idle: &ProcessMetrics,
    flip: &FlipBenchStats,
    before_f5: &ProcessMetrics,
    after_1_f5: &ProcessMetrics,
    after_11_f5: &ProcessMetrics,
) -> String {
    format!(
        "cold_start_ms={cold_start_ms:.2}\n\
         idle_private_mb={:.2}\n\
         idle_ws_mb={:.2}\n\
         flip_200_ms={:.2}\n\
         peak_private_mb={:.2}\n\
         peak_ws_mb={:.2}\n\
         cache_peak_mb={:.2}\n\
         cache_budget_mb={:.2}\n\
         tall_image_tiles={}\n\
         archive_entries={}\n\
         f5_before_private_mb={:.2}\n\
         f5_after1_private_mb={:.2}\n\
         f5_after11_private_mb={:.2}\n\
         f5_before_gdi={}\n\
         f5_after1_gdi={}\n\
         f5_after11_gdi={}\n\
         f5_before_user={}\n\
         f5_after1_user={}\n\
         f5_after11_user={}\n",
        bytes_to_mb(idle.private_bytes),
        bytes_to_mb(idle.working_set_bytes),
        flip.flip_ms,
        bytes_to_mb(flip.peak_private_bytes),
        bytes_to_mb(flip.peak_ws_bytes),
        bytes_to_mb(flip.cache_peak_bytes),
        bytes_to_mb(flip.cache_budget_bytes),
        flip.tile_count_seen,
        flip.archive_entries,
        bytes_to_mb(before_f5.private_bytes),
        bytes_to_mb(after_1_f5.private_bytes),
        bytes_to_mb(after_11_f5.private_bytes),
        before_f5.gdi_handles,
        after_1_f5.gdi_handles,
        after_11_f5.gdi_handles,
        before_f5.user_handles,
        after_1_f5.user_handles,
        after_11_f5.user_handles,
    )
}

struct ProcessMetrics {
    private_bytes: usize,
    working_set_bytes: usize,
    gdi_handles: u32,
    user_handles: u32,
}

fn query_process_metrics() -> ProcessMetrics {
    // SAFETY: Querying current process memory and GDI/USER handle counters.
    unsafe {
        let proc_h = GetCurrentProcess();
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..PROCESS_MEMORY_COUNTERS_EX::default()
        };
        let _ok = GetProcessMemoryInfo(
            proc_h,
            (&raw mut pmc).cast(),
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        let gdi = GetGuiResources(proc_h, GR_GDIOBJECTS);
        let user = GetGuiResources(proc_h, GR_USEROBJECTS);
        ProcessMetrics {
            private_bytes: pmc.PrivateUsage,
            working_set_bytes: pmc.WorkingSetSize,
            gdi_handles: gdi,
            user_handles: user,
        }
    }
}

fn bytes_to_mb(b: usize) -> f64 {
    b as f64 / (1024.0 * 1024.0)
}

fn drain_messages_briefly(dur: Duration) {
    let end = Instant::now() + dur;
    let mut msg = MSG::default();
    while Instant::now() < end {
        let has = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() };
        if has {
            unsafe {
                let _t = TranslateMessage(&msg);
                let _d = DispatchMessageW(&msg);
            }
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn wait_for_current_decode(timeout: Duration) {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        drain_messages_briefly(Duration::from_millis(10));
        let mut ready = false;
        with_app(|app| {
            app.on_decode_ready();
            ready = app.page_cache.contains(app.source_id, app.current_index);
        });
        if ready {
            break;
        }
    }
}

fn init_ui_thread_platform() -> ComStaGuard {
    // SAFETY: Enabling Per-Monitor V2 HiDPI awareness and lightweight STA COM on the UI thread.
    unsafe {
        let _dpi = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
    set_settings_forwarder(forward_settings_msg);
    ComStaGuard
}

fn create_main_window(visible: bool) -> WinResult<HWND> {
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

fn init_controller_for_hwnd(hwnd: HWND) -> WinResult<()> {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
    let ctrl = AppController::new(hwnd, dpi)?;
    APP_STATE.with(|slot| {
        *slot.borrow_mut() = Some(ctrl);
    });
    Ok(())
}

fn cleanup_app_state() {
    APP_STATE.with(|slot| {
        if let Some(mut ctrl) = slot.borrow_mut().take() {
            ctrl.flush_config_if_dirty();
            if let Some(win) = ctrl.settings_win.take() {
                win.close_and_destroy(&ctrl.gfx);
            }
        }
    });
}

fn with_app<R>(f: impl FnOnce(&mut AppController) -> R) -> Option<R> {
    APP_STATE.with(|slot| {
        let Ok(mut borrow) = slot.try_borrow_mut() else {
            return None;
        };
        borrow.as_mut().map(f)
    })
}

fn is_key_down(vk: u16) -> bool {
    unsafe { (GetKeyState(i32::from(vk)) & (1i16 << 15)) != 0 }
}

fn unpack_xy(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    (x, y)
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
        WM_LBUTTONDOWN => {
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
        WM_APP_DECODE_READY => {
            with_app(AppController::on_decode_ready);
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
        WM_CLOSE => {
            with_app(AppController::flush_config_if_dirty);
            let _d = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Insets a maximized frameless window cleanly to the monitor work area so edges & top-right
/// caption buttons are never clipped by Windows' 8px invisible sizing frame overhang.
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
        app.invalidate();
    });
    LRESULT(0)
}

fn handle_pointer_msg(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
    let mut buf = vec![0u16; 4096];
    let len = unsafe { DragQueryFileW(hdrop, 0, Some(&mut buf)) };
    unsafe { DragFinish(hdrop) };
    if len == 0 {
        return;
    }
    let path_str = String::from_utf16_lossy(&buf[..len as usize]);
    with_app(|app| app.open_path(Path::new(&path_str)));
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
                    // Clicked on submenu parent or disabled item -> keep menu visible.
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

fn handle_key_down(hwnd: HWND, vk: u16) {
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
        if dispatch_nav_or_view_key(app, vk) {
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

fn dispatch_nav_or_view_key(app: &mut AppController, vk: u16) -> bool {
    if app.config.general.arrow_keys_pan_only && pan_by_arrow_key(app, vk) {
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
    match vk {
        k if k == b'1' as u16 => app.set_view_mode(ViewMode::Single),
        k if k == b'2' as u16 => app.set_view_mode(ViewMode::DoubleRtl {
            cover_alone: app.config.view.double_page_cover_alone,
        }),
        k if k == b'3' as u16 => app.set_view_mode(ViewMode::DoubleLtr {
            cover_alone: app.config.view.double_page_cover_alone,
        }),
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
