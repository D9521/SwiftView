//! Automated hardware + Direct2D `--self-verify` benchmark harness (cold start,
//! idle Working Set, 200-image rapid flip + tall-image tiling + archive, and 10x F5 leak audit).

use std::path::Path;
use std::time::{Duration, Instant};

use swiftview_core::viewport::AlignOnOpen;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};
use windows::core::Result as WinResult;

use crate::app::AppController;
use crate::settings::SettingsWindow;
use crate::window::{
    cleanup_app_state, create_main_window, init_controller_for_hwnd, init_ui_thread_platform,
    with_app,
};

struct FlipBenchStats {
    flip_ms: f64,
    peak_private_bytes: usize,
    peak_ws_bytes: usize,
    cache_peak_bytes: usize,
    cache_budget_bytes: usize,
    tile_count_seen: usize,
    archive_entries: usize,
}

struct ProcessMetrics {
    private_bytes: usize,
    working_set_bytes: usize,
    gdi_handles: u32,
    user_handles: u32,
}

/// Runs automated Release performance and leak verification, writing key=value metrics to `out_file`.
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
        ProcessMetrics {
            private_bytes: pmc.PrivateUsage,
            working_set_bytes: pmc.WorkingSetSize,
            gdi_handles: GetGuiResources(proc_h, GR_GDIOBJECTS),
            user_handles: GetGuiResources(proc_h, GR_USEROBJECTS),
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
