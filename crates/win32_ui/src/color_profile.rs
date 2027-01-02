//! Per-monitor ICC / ICM profile auto-detection via Win32 `GetICMProfileW`,
//! plus safe external URL launcher for GPS Google Maps links.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateDCW, DeleteDC, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW,
    MonitorFromWindow,
};
use windows::Win32::UI::ColorSystem::GetICMProfileW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, PWSTR, w};

const MAX_ICC_PROFILE_BYTES: u64 = 16 * 1024 * 1024;

/// Tracks the active monitor's ICC profile path and cached bytes so moving within the same
/// monitor incurs zero disk reads, while dragging across monitors updates immediately.
#[derive(Debug, Default)]
pub struct MonitorIccTracker {
    monitor_device: String,
    profile_path: String,
    profile_bytes: Option<Arc<[u8]>>,
}

impl MonitorIccTracker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn for_hwnd(hwnd: HWND) -> Self {
        let mut tracker = Self::default();
        let _ = tracker.refresh_for_hwnd(hwnd);
        tracker
    }

    #[must_use]
    pub fn active_profile(&self) -> Option<Arc<[u8]>> {
        self.profile_bytes.as_ref().map(Arc::clone)
    }

    #[must_use]
    pub fn active_profile_name(&self) -> Option<&str> {
        if self.profile_path.is_empty() {
            return None;
        }
        Path::new(&self.profile_path)
            .file_name()
            .and_then(|n| n.to_str())
    }

    /// Queries the monitor currently hosting `hwnd`. Returns `true` if the active ICC profile
    /// changed (signaling the caller to invalidate decoded caches and redraw).
    pub fn refresh_for_hwnd(&mut self, hwnd: HWND) -> bool {
        let Some((device_name, icc_path)) = query_monitor_icc_path(hwnd) else {
            let changed = self.profile_bytes.is_some();
            self.monitor_device.clear();
            self.profile_path.clear();
            self.profile_bytes = None;
            return changed;
        };

        if device_name == self.monitor_device && icc_path == self.profile_path {
            return false;
        }

        self.monitor_device = device_name;
        self.profile_path = icc_path.clone();
        self.profile_bytes = load_icc_bytes_bounded(Path::new(&icc_path));
        true
    }
}

fn query_monitor_icc_path(hwnd: HWND) -> Option<(String, String)> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: Querying monitor device name (`MONITORINFOEXW`) for valid main HWND.
    let ok = unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(mon, (&raw mut info.monitorInfo)).as_bool()
    };
    if !ok {
        return None;
    }

    let dev_len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    let dev_name = String::from_utf16_lossy(&info.szDevice[..dev_len]);

    // SAFETY: Creating a display DC for the monitor device, reading its ICM profile path,
    // and immediately releasing the DC via `DeleteDC` with zero handle leaks.
    unsafe {
        let hdc = CreateDCW(
            PCWSTR(info.szDevice.as_ptr()),
            PCWSTR(info.szDevice.as_ptr()),
            PCWSTR::null(),
            None,
        );
        if hdc.is_invalid() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut buf_len = buf.len() as u32;
        let icm_ok = GetICMProfileW(hdc, &mut buf_len, Some(PWSTR(buf.as_mut_ptr()))).as_bool();
        let _del = DeleteDC(hdc);
        if !icm_ok {
            return None;
        }
        let path_len = buf.iter().position(|&c| c == 0).unwrap_or(0);
        if path_len == 0 {
            return None;
        }
        Some((dev_name, String::from_utf16_lossy(&buf[..path_len])))
    }
}

fn load_icc_bytes_bounded(path: &Path) -> Option<Arc<[u8]>> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > MAX_ICC_PROFILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(Arc::from(bytes))
}

/// Opens a validated Google Maps GPS URL in the system default browser (`ShellExecuteW`).
/// SwiftView itself makes zero network connections.
pub fn open_google_maps_url(hwnd: HWND, url: &str) -> bool {
    if !url.starts_with("https://www.google.com/maps?q=") {
        return false;
    }
    let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Invoking OS shell handler for validated HTTPS URL on valid main HWND.
    let res = unsafe {
        ShellExecuteW(
            Some(hwnd),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}
