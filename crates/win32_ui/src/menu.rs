//! Native Win32 menus, COM `IFileOpenDialog`, COM `IFileOperation` (Recycle Bin),
//! real `CF_DIB` clipboard copy/paste, wallpaper setter, and external app launcher.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use swiftview_core::config::AppConfig;
use swiftview_core::decoder::{DecodedFrame, PixelFormat};
use swiftview_core::viewport::ViewMode;
use windows::Win32::Foundation::{HANDLE, HWND, POINT};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    DragQueryFileW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
    FOFX_RECYCLEONDELETE, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileOperation,
    HDROP, IFileOpenDialog, IFileOperation, IShellItem, SHCreateItemFromParsingName,
    SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IDYES, MB_ICONQUESTION, MB_YESNO,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MessageBoxW, SPI_SETDESKWALLPAPER,
    SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SW_SHOWNORMAL, SystemParametersInfoW, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenu,
};
use windows::core::{PCWSTR, w};

const CF_DIB_ID: u32 = 8;
const CF_UNICODETEXT_ID: u32 = 13;
const CF_HDROP_ID: u32 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    OpenFile = 1001,
    OpenFolder = 1002,
    OpenSettings = 1003,
    ExitApp = 1004,
    ViewSingle = 1101,
    ViewDoubleRtl = 1102,
    ViewDoubleLtr = 1103,
    ViewStrip = 1104,
    ViewToggleCoverAlone = 1105,
    ViewSwapDoubleSides = 1106,
    ViewOffsetNextPage = 1107,
    ViewOffsetPrevPage = 1108,
    ZoomFitWindow = 1201,
    ZoomFitWidth = 1202,
    ZoomFitHeight = 1205,
    ZoomOriginal100 = 1203,
    ZoomToggleLock = 1204,
    ZoomToggleStretchSmall = 1206,
    RotateCw = 1301,
    RotateCcw = 1302,
    Rotate180 = 1306,
    FlipH = 1303,
    FlipV = 1304,
    ResetTransform = 1307,
    ToggleExif = 1305,
    ToggleThumbs = 1308,
    ToggleHdr = 1309,
    ToggleBookmark = 1310,
    ToggleAlwaysOnTop = 1311,
    ToggleCheckerboard = 1312,
    CopyExifInfo = 1313,
    OpenGpsInMaps = 1314,
    CycleColorMode = 1315,
    ToggleRawPreview = 1316,
    RevealInExplorer = 1401,
    CopyPath = 1402,
    CopyImage = 1404,
    CopyDisplayedView = 1416,
    SaveDisplayAs = 1417,
    PasteImage = 1405,
    OpenExternal = 1406,
    SetAsWallpaper = 1407,
    SetWallpaperCurrent = 1418,
    SetWallpaperAll = 1419,
    QuickCopyFirst = 1408,
    PhotoSlot1 = 1420,
    PhotoSlot2 = 1421,
    PhotoSlot3 = 1422,
    PhotoSlot4 = 1423,
    PrevSiblingSource = 1409,
    NextSiblingSource = 1410,
    JumpPrev10 = 1411,
    JumpNext10 = 1412,
    JumpPrev100 = 1413,
    JumpNext100 = 1414,
    JumpRandom = 1415,
    MoveToRecycleBin = 1403,
    ToggleSlideshow = 1501,
    AddCopyFolder = 1600,
    SortNatural = 1701,
    SortNameDesc = 1702,
    SortModifiedDesc = 1703,
    SortSizeDesc = 1704,
    RecentBase = 2000,
    CopyToBase = 3000,
    BookmarkBase = 4000,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuSelection {
    Command(MenuCommand),
    OpenRecent(usize),
    CopyToFolder(usize),
    OpenBookmark(usize),
}

pub enum ClipboardContent {
    FilePath(PathBuf),
    BmpBytes(Vec<u8>),
}

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Opens native Win32 COM `IFileOpenDialog` for images and archives (zero `rfd`).
pub fn pick_open_file(owner: HWND) -> Option<PathBuf> {
    // SAFETY: STA COM dialog created on the UI thread.
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
    let filter_name = w!("支援的圖片與壓縮檔");
    let filter_spec = w!(
        "*.png;*.jpg;*.jpeg;*.webp;*.jxl;*.gif;*.avif;*.heic;*.heif;*.bmp;*.tif;*.tiff;*.ico;*.qoi;*.tga;*.dds;*.psd;*.psb;*.svg;*.svgz;*.dng;*.cr2;*.cr3;*.nef;*.arw;*.orf;*.raf;*.rw2;*.pef;*.srw;*.zip;*.cbz;*.7z;*.cb7;*.rar;*.cbr"
    );
    let all_name = w!("所有檔案 (*.*)");
    let all_spec = w!("*.*");
    let specs = [
        COMDLG_FILTERSPEC {
            pszName: filter_name,
            pszSpec: filter_spec,
        },
        COMDLG_FILTERSPEC {
            pszName: all_name,
            pszSpec: all_spec,
        },
    ];
    // SAFETY: Configuring options and running modal file picker owned by `owner`.
    unsafe {
        let _f = dialog.SetFileTypes(&specs);
        let _o = dialog.SetOptions(FOS_FORCEFILESYSTEM);
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok()?;
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0.cast()));
        Some(PathBuf::from(path_str))
    }
}

/// Opens native Win32 COM `IFileOpenDialog` in folder-picker mode.
pub fn pick_folder(owner: HWND) -> Option<PathBuf> {
    // SAFETY: STA COM folder picker on UI thread.
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
    // SAFETY: Setting `FOS_PICKFOLDERS` and running modal picker.
    unsafe {
        let _o = dialog.SetOptions(FOS_FORCEFILESYSTEM | FOS_PICKFOLDERS);
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok()?;
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0.cast()));
        Some(PathBuf::from(path_str))
    }
}

/// Prompts the user before moving a file to Recycle Bin when `confirm_delete` is enabled.
#[must_use]
pub fn confirm_recycle_dialog(owner: HWND, display_name: &str) -> bool {
    let text = format!("確定要將「{display_name}」移至 Windows 資源回收筒嗎？");
    let wide_text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Standard Win32 confirmation MessageBoxW owned by `owner`.
    let res = unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(wide_text.as_ptr()),
            w!("確認移至資源回收筒"),
            MB_YESNO | MB_ICONQUESTION,
        )
    };
    res == IDYES
}

/// Safely moves a file to the Windows Recycle Bin using COM `IFileOperation`.
pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    let wide = to_wide_null(path.as_os_str());
    // SAFETY: COM `IFileOperation` with `FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE` on STA UI thread.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)
            .map_err(|e| format!("SHCreateItemFromParsingName: {e}"))?;
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("Create FileOperation: {e}"))?;
        let flags = FOF_ALLOWUNDO | FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI;
        op.SetOperationFlags(flags | FOFX_RECYCLEONDELETE)
            .map_err(|e| format!("SetOperationFlags: {e}"))?;
        op.DeleteItem(&item, None)
            .map_err(|e| format!("DeleteItem: {e}"))?;
        op.PerformOperations()
            .map_err(|e| format!("PerformOperations: {e}"))?;
    }
    Ok(())
}

/// Opens Windows Explorer selecting `path` cleanly via `ShellExecuteW` (zero child process handle).
pub fn reveal_in_explorer(path: &Path) {
    let arg = format!("/select,\"{}\"", path.display());
    let wide_arg: Vec<u16> = arg.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Standard Win32 `ShellExecuteW` launching Explorer with `/select` argument.
    let _h = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("explorer.exe"),
            PCWSTR(wide_arg.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
}

/// Opens a folder in Windows Explorer via `ShellExecuteW` (no child process handle leak).
pub fn open_dir_in_explorer(dir: &Path) {
    let wide = to_wide_null(dir.as_os_str());
    // SAFETY: Standard Win32 `ShellExecuteW` open verb on a directory path.
    let _h = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
}

/// Opens Windows Settings -> Default Apps so the user can bind image extensions safely via OS UI.
pub fn open_windows_default_apps(hwnd: HWND) {
    // SAFETY: Standard Win32 `ShellExecuteW` launching Windows Settings URI.
    let _h = unsafe {
        ShellExecuteW(
            Some(hwnd),
            w!("open"),
            w!("ms-settings:defaultapps"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
}

/// Exports a timestamped backup copy of `AppConfig` under `%LOCALAPPDATA%\SwiftView\backups\`.
pub fn export_config_backup(cfg: &AppConfig) -> Result<PathBuf, String> {
    let dir = AppConfig::app_data_dir()
        .map_err(|e| e.to_string())?
        .join("backups");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let target = dir.join(format!("swiftview_config_{ts}.toml"));
    cfg.save_to(&target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Launches the Windows default application / editor for `path`.
pub fn open_with_external(hwnd: HWND, path: &Path) {
    let wide = to_wide_null(path.as_os_str());
    // SAFETY: Standard Win32 `ShellExecuteW` open verb on a filesystem path.
    let _h = unsafe {
        ShellExecuteW(
            Some(hwnd),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
}

/// Sets a filesystem image as the Windows desktop wallpaper.
pub fn set_desktop_wallpaper(path: &Path) -> Result<(), String> {
    let wide = to_wide_null(path.as_os_str());
    // SAFETY: `SystemParametersInfoW(SPI_SETDESKWALLPAPER)` takes a NUL-terminated UTF-16 path.
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide.as_ptr().cast_mut().cast()),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .map_err(|e| format!("設定桌布失敗：{e}"))
    }
}

/// Copies UTF-16 text to the Windows clipboard.
pub fn copy_text_to_clipboard(owner: HWND, text: &str) -> bool {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len().saturating_mul(2);
    // SAFETY: Standard Win32 clipboard sequence allocating movable global memory owned by OS.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let _empty = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _c = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem);
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(utf16.as_ptr().cast::<u8>(), ptr.cast::<u8>(), byte_len);
            let _u = GlobalUnlock(hmem);
        }
        let ok = SetClipboardData(CF_UNICODETEXT_ID, Some(HANDLE(hmem.0))).is_ok();
        let _c = CloseClipboard();
        ok
    }
}

/// Copies a decoded BGRA8 frame to the Windows clipboard as a standard 32-bit `CF_DIB`.
pub fn copy_image_to_clipboard(owner: HWND, frame: &DecodedFrame) -> bool {
    if frame.format != PixelFormat::Bgra8Premul || frame.width == 0 || frame.height == 0 {
        return false;
    }
    let row_bytes = (frame.width as usize).saturating_mul(4);
    let pixel_bytes = row_bytes.saturating_mul(frame.height as usize);
    let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let total = hdr_size.saturating_add(pixel_bytes);

    let bmi = BITMAPINFOHEADER {
        biSize: hdr_size as u32,
        biWidth: frame.width as i32,
        biHeight: frame.height as i32, // bottom-up DIB for maximum app compatibility
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        ..BITMAPINFOHEADER::default()
    };

    // SAFETY: Allocating `CF_DIB` global memory and copying bottom-up scanlines cleanly.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let _empty = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total) else {
            let _c = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem).cast::<u8>();
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping((&raw const bmi).cast::<u8>(), ptr, hdr_size);
            let dst_pixels = ptr.add(hdr_size);
            for y in 0..frame.height as usize {
                let src_row = (frame.height as usize - 1 - y).saturating_mul(row_bytes);
                let dst_row = y.saturating_mul(row_bytes);
                if let Some(slice) = frame.pixels.get(src_row..src_row + row_bytes) {
                    std::ptr::copy_nonoverlapping(
                        slice.as_ptr(),
                        dst_pixels.add(dst_row),
                        row_bytes,
                    );
                }
            }
            let _u = GlobalUnlock(hmem);
        }
        let ok = SetClipboardData(CF_DIB_ID, Some(HANDLE(hmem.0))).is_ok();
        let _c = CloseClipboard();
        ok
    }
}

/// Reads either a copied file (`CF_HDROP`) or bitmap (`CF_DIB`) from the Windows clipboard.
pub fn paste_from_clipboard(owner: HWND) -> Option<ClipboardContent> {
    // SAFETY: Standard Win32 clipboard read guarded by OpenClipboard/CloseClipboard.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return None;
        }
        let result = read_clipboard_drop().or_else(|| read_clipboard_dib());
        let _c = CloseClipboard();
        result
    }
}

unsafe fn read_clipboard_drop() -> Option<ClipboardContent> {
    // SAFETY: Caller holds clipboard open on UI thread.
    let handle = unsafe { GetClipboardData(CF_HDROP_ID).ok()? };
    let hdrop = HDROP(handle.0);
    let mut buf = vec![0u16; 4096];
    // SAFETY: Querying first file path from clipboard HDROP (do not call DragFinish on clipboard).
    let len = unsafe { DragQueryFileW(hdrop, 0, Some(&mut buf)) };
    if len == 0 {
        return None;
    }
    Some(ClipboardContent::FilePath(PathBuf::from(
        String::from_utf16_lossy(&buf[..len as usize]),
    )))
}

unsafe fn read_clipboard_dib() -> Option<ClipboardContent> {
    // SAFETY: Caller holds clipboard open; locking global DIB handle to copy bytes into BMP stream.
    let handle = unsafe { GetClipboardData(CF_DIB_ID).ok()? };
    let hmem = windows::Win32::Foundation::HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hmem) };
    if !(40..=128 * 1024 * 1024).contains(&size) {
        return None;
    }
    let ptr = unsafe { GlobalLock(hmem) }.cast::<u8>();
    if ptr.is_null() {
        return None;
    }
    // SAFETY: Valid locked global buffer of `size` bytes.
    let dib = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
    // SAFETY: Unlocking clipboard global handle before leaving.
    let _u = unsafe { GlobalUnlock(hmem) };

    let bi_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]);
    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]);
    let palette_bytes = if clr_used > 0 {
        clr_used.saturating_mul(4)
    } else if bit_count <= 8 {
        (1u32 << bit_count).saturating_mul(4)
    } else {
        0
    };
    let pixel_offset = 14u32.saturating_add(bi_size).saturating_add(palette_bytes);
    let file_size = 14u32.saturating_add(dib.len() as u32);

    let mut bmp = Vec::with_capacity(file_size as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&pixel_offset.to_le_bytes());
    bmp.extend_from_slice(&dib);
    Some(ClipboardContent::BmpBytes(bmp))
}

fn menu_item(cmd: MenuCommand, label: &str, checked: bool) -> (u32, String, bool, bool) {
    (cmd as u32, label.to_owned(), checked, false)
}

fn sep_item() -> (u32, String, bool, bool) {
    (0, String::new(), false, true)
}

pub fn show_file_menu(hwnd: HWND, cfg: &AppConfig) -> Option<MenuSelection> {
    let mut items: Vec<(u32, String, bool, bool)> = vec![
        menu_item(MenuCommand::OpenFile, "開啟檔案... (Ctrl+O)", false),
        menu_item(MenuCommand::OpenFolder, "開啟資料夾...", false),
        menu_item(
            MenuCommand::PrevSiblingSource,
            "上一個資料夾／壓縮檔 ([)",
            false,
        ),
        menu_item(
            MenuCommand::NextSiblingSource,
            "下一個資料夾／壓縮檔 (])",
            false,
        ),
        menu_item(MenuCommand::PasteImage, "從剪貼簿貼上影像 (Ctrl+V)", false),
        sep_item(),
    ];
    for (i, recent) in cfg.files.recent_files.iter().take(6).enumerate() {
        let short = Path::new(recent)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(recent);
        items.push((
            MenuCommand::RecentBase as u32 + i as u32,
            format!("最近：{short}"),
            false,
            false,
        ));
    }
    if !cfg.files.recent_files.is_empty() {
        items.push(sep_item());
    }
    items.push(menu_item(MenuCommand::OpenSettings, "偏好設定 (F5)", false));
    items.push(menu_item(MenuCommand::ExitApp, "結束 (Esc)", false));
    run_popup_menu(hwnd, &items)
}

pub fn show_group_menu(
    hwnd: HWND,
    view_mode: ViewMode,
    cover_alone: bool,
) -> Option<MenuSelection> {
    let items = vec![
        menu_item(
            MenuCommand::ViewSingle,
            "單頁檢視 (1)",
            matches!(view_mode, ViewMode::Single),
        ),
        menu_item(
            MenuCommand::ViewDoubleRtl,
            "日漫雙頁 RTL (2)",
            matches!(view_mode, ViewMode::DoubleRtl { .. }),
        ),
        menu_item(
            MenuCommand::ViewDoubleLtr,
            "雙頁 LTR (3)",
            matches!(view_mode, ViewMode::DoubleLtr { .. }),
        ),
        menu_item(
            MenuCommand::ViewStrip,
            "條漫連續捲動 (5)",
            matches!(view_mode, ViewMode::Strip),
        ),
        sep_item(),
        menu_item(
            MenuCommand::ViewToggleCoverAlone,
            "首頁封面獨立 (C)",
            cover_alone,
        ),
        menu_item(
            MenuCommand::ViewSwapDoubleSides,
            "左右頁對調 RTL ⇄ LTR (S)",
            false,
        ),
        menu_item(
            MenuCommand::ViewOffsetNextPage,
            "錯頁微調 +1 頁 (Shift+Space)",
            false,
        ),
        menu_item(
            MenuCommand::ViewOffsetPrevPage,
            "錯頁微調 -1 頁 (Shift+Bksp)",
            false,
        ),
    ];
    run_popup_menu(hwnd, &items)
}

pub fn show_zoom_menu(
    hwnd: HWND,
    zoom_locked: bool,
    stretch_small_images: bool,
) -> Option<MenuSelection> {
    let items = vec![
        menu_item(MenuCommand::ZoomFitWindow, "符合視窗 (*)", false),
        menu_item(MenuCommand::ZoomFitWidth, "符合寬度", false),
        menu_item(MenuCommand::ZoomFitHeight, "符合高度", false),
        menu_item(MenuCommand::ZoomOriginal100, "100% 原圖 (0)", false),
        sep_item(),
        menu_item(
            MenuCommand::ZoomToggleStretchSmall,
            "拉伸小圖（允許放大超過 100%）",
            stretch_small_images,
        ),
        menu_item(MenuCommand::ZoomToggleLock, "鎖定縮放 (L)", zoom_locked),
    ];
    run_popup_menu(hwnd, &items)
}

pub fn show_image_menu(
    hwnd: HWND,
    show_exif: bool,
    show_checkerboard: bool,
) -> Option<MenuSelection> {
    let items = vec![
        menu_item(MenuCommand::RotateCw, "順時針旋轉 90° (R)", false),
        menu_item(MenuCommand::RotateCcw, "逆時針旋轉 90°", false),
        menu_item(MenuCommand::Rotate180, "旋轉 180°", false),
        menu_item(MenuCommand::FlipH, "水平翻轉 (H)", false),
        menu_item(MenuCommand::FlipV, "垂直翻轉 (V)", false),
        menu_item(MenuCommand::ResetTransform, "重設旋轉與翻轉", false),
        sep_item(),
        menu_item(
            MenuCommand::ToggleCheckerboard,
            "透明圖片深色棋盤格背景",
            show_checkerboard,
        ),
        menu_item(
            MenuCommand::ToggleExif,
            "顯示 EXIF / 資訊浮層 (Tab)",
            show_exif,
        ),
    ];
    run_popup_menu(hwnd, &items)
}

pub fn show_copy_to_menu(hwnd: HWND, cfg: &AppConfig) -> Option<MenuSelection> {
    let mut items = Vec::new();
    for (i, slot) in cfg.files.photo_folder_slots.iter().enumerate() {
        let mode = match slot.action {
            swiftview_core::config::PhotoFolderAction::Copy => "複製",
            swiftview_core::config::PhotoFolderAction::Move => "移動",
        };
        let target = if slot.path.trim().is_empty() {
            "（未設定）"
        } else {
            slot.path.as_str()
        };
        items.push((
            MenuCommand::CopyToBase as u32 + i as u32,
            format!("槽位 {} [{mode}]：{target}", i + 1),
            false,
            false,
        ));
    }
    items.push(sep_item());
    items.push(menu_item(
        MenuCommand::OpenSettings,
        "管理 4 組相片資料夾 (F5)...",
        false,
    ));
    run_popup_menu(hwnd, &items)
}

pub fn show_bookmark_menu(
    hwnd: HWND,
    cfg: &AppConfig,
    current_bookmarked: bool,
) -> Option<MenuSelection> {
    let mut items = vec![(
        MenuCommand::BookmarkBase as u32 + 999,
        if current_bookmarked {
            "移除目前書籤".into()
        } else {
            "加入目前圖片至書籤".into()
        },
        current_bookmarked,
        false,
    )];
    if !cfg.view.bookmarks.is_empty() {
        items.push(sep_item());
        for (i, b) in cfg.view.bookmarks.iter().take(10).enumerate() {
            items.push((
                MenuCommand::BookmarkBase as u32 + i as u32,
                b.clone(),
                false,
                false,
            ));
        }
    }
    run_popup_menu(hwnd, &items)
}

fn run_popup_menu(hwnd: HWND, items: &[(u32, String, bool, bool)]) -> Option<MenuSelection> {
    // SAFETY: Creating, populating, tracking, and immediately destroying a native popup HMENU.
    let cmd_id = unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (id, label, checked, is_sep) in items {
            if *is_sep {
                let _a = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                continue;
            }
            let wide: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
            let flags = MF_STRING | if *checked { MF_CHECKED } else { MF_UNCHECKED };
            let _a = AppendMenuW(menu, flags, *id as usize, PCWSTR(wide.as_ptr()));
        }
        let mut pt = POINT::default();
        let _p = GetCursorPos(&mut pt);
        let chosen = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _d = DestroyMenu(menu);
        chosen.0 as u32
    };
    decode_menu_selection(cmd_id)
}

fn decode_menu_selection(id: u32) -> Option<MenuSelection> {
    if id == 0 {
        return None;
    }
    if (2000..3000).contains(&id) {
        return Some(MenuSelection::OpenRecent((id - 2000) as usize));
    }
    if (3000..4000).contains(&id) {
        return Some(MenuSelection::CopyToFolder((id - 3000) as usize));
    }
    if (4000..5000).contains(&id) {
        return Some(MenuSelection::OpenBookmark((id - 4000) as usize));
    }
    decode_view_zoom_cmd(id)
        .or_else(|| decode_image_file_cmd(id))
        .map(MenuSelection::Command)
}

fn decode_view_zoom_cmd(id: u32) -> Option<MenuCommand> {
    Some(match id {
        1001 => MenuCommand::OpenFile,
        1002 => MenuCommand::OpenFolder,
        1003 => MenuCommand::OpenSettings,
        1004 => MenuCommand::ExitApp,
        1101 => MenuCommand::ViewSingle,
        1102 => MenuCommand::ViewDoubleRtl,
        1103 => MenuCommand::ViewDoubleLtr,
        1104 => MenuCommand::ViewStrip,
        1105 => MenuCommand::ViewToggleCoverAlone,
        1106 => MenuCommand::ViewSwapDoubleSides,
        1107 => MenuCommand::ViewOffsetNextPage,
        1108 => MenuCommand::ViewOffsetPrevPage,
        1201 => MenuCommand::ZoomFitWindow,
        1202 => MenuCommand::ZoomFitWidth,
        1205 => MenuCommand::ZoomFitHeight,
        1203 => MenuCommand::ZoomOriginal100,
        1204 => MenuCommand::ZoomToggleLock,
        1206 => MenuCommand::ZoomToggleStretchSmall,
        _ => return None,
    })
}

fn decode_image_file_cmd(id: u32) -> Option<MenuCommand> {
    Some(match id {
        1301 => MenuCommand::RotateCw,
        1302 => MenuCommand::RotateCcw,
        1306 => MenuCommand::Rotate180,
        1303 => MenuCommand::FlipH,
        1304 => MenuCommand::FlipV,
        1307 => MenuCommand::ResetTransform,
        1305 => MenuCommand::ToggleExif,
        1308 => MenuCommand::ToggleThumbs,
        1309 => MenuCommand::ToggleHdr,
        1310 => MenuCommand::ToggleBookmark,
        1311 => MenuCommand::ToggleAlwaysOnTop,
        1312 => MenuCommand::ToggleCheckerboard,
        1313 => MenuCommand::CopyExifInfo,
        1314 => MenuCommand::OpenGpsInMaps,
        1315 => MenuCommand::CycleColorMode,
        1316 => MenuCommand::ToggleRawPreview,
        1401 => MenuCommand::RevealInExplorer,
        1402 => MenuCommand::CopyPath,
        1404 => MenuCommand::CopyImage,
        1416 => MenuCommand::CopyDisplayedView,
        1417 => MenuCommand::SaveDisplayAs,
        1405 => MenuCommand::PasteImage,
        1406 => MenuCommand::OpenExternal,
        1407 => MenuCommand::SetAsWallpaper,
        1418 => MenuCommand::SetWallpaperCurrent,
        1419 => MenuCommand::SetWallpaperAll,
        1408 => MenuCommand::QuickCopyFirst,
        1420 => MenuCommand::PhotoSlot1,
        1421 => MenuCommand::PhotoSlot2,
        1422 => MenuCommand::PhotoSlot3,
        1423 => MenuCommand::PhotoSlot4,
        1409 => MenuCommand::PrevSiblingSource,
        1410 => MenuCommand::NextSiblingSource,
        1411 => MenuCommand::JumpPrev10,
        1412 => MenuCommand::JumpNext10,
        1413 => MenuCommand::JumpPrev100,
        1414 => MenuCommand::JumpNext100,
        1415 => MenuCommand::JumpRandom,
        1403 => MenuCommand::MoveToRecycleBin,
        1501 => MenuCommand::ToggleSlideshow,
        1600 => MenuCommand::AddCopyFolder,
        1701 => MenuCommand::SortNatural,
        1702 => MenuCommand::SortNameDesc,
        1703 => MenuCommand::SortModifiedDesc,
        1704 => MenuCommand::SortSizeDesc,
        _ => return None,
    })
}
