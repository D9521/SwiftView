//! Multi-monitor desktop wallpaper setter via COM `IDesktopWallpaper` with ICC-converted
//! single-file PNG output (zero temp file accumulation).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use swiftview_core::config::AppConfig;
use swiftview_core::decoder::DecodedFrame;
use swiftview_core::export::encode_frame_as_png;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
};
use windows::core::PCWSTR;

use crate::export::write_bytes_atomically;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorTarget {
    CurrentMonitor,
    AllMonitors,
}

/// Renders `frame` (already ICC-converted & optionally rotated/flipped) into a single
/// fixed wallpaper PNG under `%LOCALAPPDATA%\SwiftView\wallpaper\current_wallpaper.png`
/// and applies it to the requested monitor(s) via `IDesktopWallpaper`.
pub fn apply_frame_as_wallpaper(
    hwnd: HWND,
    frame: &DecodedFrame,
    target: MonitorTarget,
) -> Result<String, String> {
    let out_path = wallpaper_cache_path()?;
    let png_bytes = encode_frame_as_png(frame)?;
    write_bytes_atomically(&out_path, &png_bytes)?;
    apply_path_via_desktop_wallpaper(hwnd, &out_path, target)
}

fn wallpaper_cache_path() -> Result<PathBuf, String> {
    let dir = AppConfig::app_data_dir()
        .map_err(|e| format!("無法取得設定資料夾：{e}"))?
        .join("wallpaper");
    Ok(dir.join("current_wallpaper.png"))
}

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn apply_path_via_desktop_wallpaper(
    hwnd: HWND,
    path: &Path,
    target: MonitorTarget,
) -> Result<String, String> {
    let path_w = to_wide_null(path.as_os_str());
    if let Ok(msg) = try_desktop_wallpaper_com(hwnd, &path_w, target) {
        return Ok(msg);
    }

    // Fallback to classic `SystemParametersInfoW` if `IDesktopWallpaper` is unavailable.
    // SAFETY: Passing null-terminated UTF-16 path to `SPI_SETDESKWALLPAPER`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(path_w.as_ptr().cast_mut().cast()),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .is_ok()
    };
    if ok {
        Ok("已設定為 Windows 桌面背景（含 ICC 色彩管理）".to_owned())
    } else {
        Err("套用桌面背景失敗".to_owned())
    }
}

fn try_desktop_wallpaper_com(
    hwnd: HWND,
    path_w: &[u16],
    target: MonitorTarget,
) -> windows::core::Result<String> {
    // SAFETY: Invoking out-of-process Explorer COM `IDesktopWallpaper` on STA UI thread.
    unsafe {
        let wp: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        match target {
            MonitorTarget::AllMonitors => {
                wp.SetWallpaper(PCWSTR::null(), PCWSTR(path_w.as_ptr()))?;
                Ok("已將目前畫面套用至所有螢幕桌布（含 ICC 色彩管理）".to_owned())
            }
            MonitorTarget::CurrentMonitor => {
                let target_rect = current_window_monitor_rect(hwnd);
                if let Some((mon_id, mon_idx, total)) = find_matching_monitor_id(&wp, target_rect) {
                    wp.SetWallpaper(PCWSTR(mon_id.as_ptr()), PCWSTR(path_w.as_ptr()))?;
                    Ok(format!(
                        "已套用至目前螢幕桌布（顯示器 {mon_idx}/{total}，含 ICC）"
                    ))
                } else {
                    wp.SetWallpaper(PCWSTR::null(), PCWSTR(path_w.as_ptr()))?;
                    Ok("已套用至桌面背景（含 ICC 色彩管理）".to_owned())
                }
            }
        }
    }
}

fn current_window_monitor_rect(hwnd: HWND) -> Option<RECT> {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: Querying monitor bounds for valid main HWND.
    let ok = unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(mon, &mut mi).as_bool()
    };
    ok.then_some(mi.rcMonitor)
}

unsafe fn find_matching_monitor_id(
    wp: &IDesktopWallpaper,
    target_rect: Option<RECT>,
) -> Option<(Vec<u16>, u32, u32)> {
    let target_rc = target_rect?;
    // SAFETY: Caller guarantees valid `IDesktopWallpaper` COM interface on STA thread.
    let count = unsafe { wp.GetMonitorDevicePathCount().ok()? };
    for idx in 0..count {
        // SAFETY: Querying monitor device path and freeing COM-allocated PWSTR promptly.
        let Ok(pwstr) = (unsafe { wp.GetMonitorDevicePathAt(idx) }) else {
            continue;
        };
        let id_str = unsafe { pwstr.to_string().ok() };
        unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
        let Some(id_str) = id_str else {
            continue;
        };
        let wide: Vec<u16> = id_str.encode_utf16().chain(std::iter::once(0)).collect();
        let Ok(rc) = (unsafe { wp.GetMonitorRECT(PCWSTR(wide.as_ptr())) }) else {
            continue;
        };
        if rects_match(rc, target_rc) {
            return Some((wide, idx + 1, count));
        }
    }
    None
}

fn rects_match(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}
