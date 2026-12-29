//! Native Win32 menus, COM `IFileOpenDialog`, COM `IFileOperation` (Recycle Bin),
//! Explorer reveal (`CommandExt::raw_arg`), and clipboard helpers. Zero `rfd`.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use swiftview_core::config::AppConfig;
use swiftview_core::viewport::ViewMode;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOFX_RECYCLEONDELETE,
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileOperation, IFileOpenDialog,
    IFileOperation, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenu,
};
use windows::core::{PCWSTR, w};

const CF_UNICODETEXT_ID: u32 = 13;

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
    ZoomFitWindow = 1201,
    ZoomFitWidth = 1202,
    ZoomOriginal100 = 1203,
    ZoomToggleLock = 1204,
    RotateCw = 1301,
    RotateCcw = 1302,
    FlipH = 1303,
    FlipV = 1304,
    ToggleExif = 1305,
    RevealInExplorer = 1401,
    CopyPath = 1402,
    MoveToRecycleBin = 1403,
    ToggleSlideshow = 1501,
    AddCopyFolder = 1600,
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
        "*.png;*.jpg;*.jpeg;*.webp;*.jxl;*.gif;*.avif;*.heic;*.heif;*.bmp;*.tif;*.tiff;*.ico;*.dng;*.cr2;*.cr3;*.nef;*.arw;*.zip;*.cbz;*.7z;*.cb7;*.rar;*.cbr"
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

/// Safely moves a file to the Windows Recycle Bin using COM `IFileOperation` (never permanent delete).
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

/// Opens Windows Explorer selecting `path` cleanly even when `path` contains spaces or CJK.
pub fn reveal_in_explorer(path: &Path) {
    let arg = format!("/select,\"{}\"", path.display());
    let _child = Command::new("explorer.exe").raw_arg(arg).spawn();
}

/// Opens a folder in Windows Explorer (e.g., config directory).
pub fn open_dir_in_explorer(dir: &Path) {
    let _child = Command::new("explorer.exe").arg(dir).spawn();
}

/// Copies UTF-16 text (e.g., current file path) to the Windows clipboard.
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
        let ok = SetClipboardData(
            CF_UNICODETEXT_ID,
            Some(windows::Win32::Foundation::HANDLE(hmem.0)),
        )
        .is_ok();
        let _c = CloseClipboard();
        ok
    }
}

fn menu_item(cmd: MenuCommand, label: &str, checked: bool) -> (u32, String, bool, bool) {
    (cmd as u32, label.to_owned(), checked, false)
}

fn sep_item() -> (u32, String, bool, bool) {
    (0, String::new(), false, true)
}

pub fn show_context_menu(
    hwnd: HWND,
    view_mode: ViewMode,
    zoom_locked: bool,
    has_fs_file: bool,
) -> Option<MenuSelection> {
    let del_label = if has_fs_file {
        "移至資源回收筒 (Del)"
    } else {
        "移至資源回收筒（壓縮檔內停用）"
    };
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
        menu_item(MenuCommand::ZoomFitWindow, "符合視窗 (*)", false),
        menu_item(MenuCommand::ZoomFitWidth, "符合寬度", false),
        menu_item(MenuCommand::ZoomOriginal100, "100% 原圖 (0)", false),
        menu_item(MenuCommand::ZoomToggleLock, "鎖定目前縮放", zoom_locked),
        sep_item(),
        menu_item(MenuCommand::RevealInExplorer, "開啟檔案所在位置", false),
        menu_item(MenuCommand::CopyPath, "複製檔案路徑", false),
        menu_item(MenuCommand::MoveToRecycleBin, del_label, false),
        sep_item(),
        menu_item(MenuCommand::OpenSettings, "偏好設定 (F5)", false),
    ];
    run_popup_menu(hwnd, &items)
}

pub fn show_file_menu(hwnd: HWND, cfg: &AppConfig) -> Option<MenuSelection> {
    let mut items: Vec<(u32, String, bool, bool)> = vec![
        (
            MenuCommand::OpenFile as u32,
            "開啟檔案... (Ctrl+O)".into(),
            false,
            false,
        ),
        (
            MenuCommand::OpenFolder as u32,
            "開啟資料夾...".into(),
            false,
            false,
        ),
        (0, String::new(), false, true),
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
        items.push((0, String::new(), false, true));
    }
    items.push((
        MenuCommand::OpenSettings as u32,
        "偏好設定 (F5)".into(),
        false,
        false,
    ));
    items.push((
        MenuCommand::ExitApp as u32,
        "結束 (Esc)".into(),
        false,
        false,
    ));
    run_popup_menu(hwnd, &items)
}

pub fn show_group_menu(hwnd: HWND, view_mode: ViewMode) -> Option<MenuSelection> {
    let items = vec![
        (
            MenuCommand::ViewSingle as u32,
            "單頁檢視 (1)".into(),
            matches!(view_mode, ViewMode::Single),
            false,
        ),
        (
            MenuCommand::ViewDoubleRtl as u32,
            "日漫雙頁 RTL (2)".into(),
            matches!(view_mode, ViewMode::DoubleRtl { .. }),
            false,
        ),
        (
            MenuCommand::ViewDoubleLtr as u32,
            "雙頁 LTR (3)".into(),
            matches!(view_mode, ViewMode::DoubleLtr { .. }),
            false,
        ),
        (
            MenuCommand::ViewStrip as u32,
            "條漫連續捲動 (5)".into(),
            matches!(view_mode, ViewMode::Strip),
            false,
        ),
    ];
    run_popup_menu(hwnd, &items)
}

pub fn show_zoom_menu(hwnd: HWND, zoom_locked: bool) -> Option<MenuSelection> {
    let items = vec![
        (
            MenuCommand::ZoomFitWindow as u32,
            "符合視窗 (*)".into(),
            false,
            false,
        ),
        (
            MenuCommand::ZoomFitWidth as u32,
            "符合寬度".into(),
            false,
            false,
        ),
        (
            MenuCommand::ZoomOriginal100 as u32,
            "100% 原圖 (0)".into(),
            false,
            false,
        ),
        (0, String::new(), false, true),
        (
            MenuCommand::ZoomToggleLock as u32,
            "鎖定縮放".into(),
            zoom_locked,
            false,
        ),
    ];
    run_popup_menu(hwnd, &items)
}

pub fn show_image_menu(hwnd: HWND, show_exif: bool) -> Option<MenuSelection> {
    let items = vec![
        (
            MenuCommand::RotateCw as u32,
            "順時針旋轉 90°".into(),
            false,
            false,
        ),
        (
            MenuCommand::RotateCcw as u32,
            "逆時針旋轉 90°".into(),
            false,
            false,
        ),
        (MenuCommand::FlipH as u32, "水平翻轉".into(), false, false),
        (MenuCommand::FlipV as u32, "垂直翻轉".into(), false, false),
        (0, String::new(), false, true),
        (
            MenuCommand::ToggleExif as u32,
            "顯示 EXIF / 資訊浮層 (Tab)".into(),
            show_exif,
            false,
        ),
    ];
    run_popup_menu(hwnd, &items)
}

pub fn show_copy_to_menu(hwnd: HWND, cfg: &AppConfig) -> Option<MenuSelection> {
    let mut items = Vec::new();
    for (i, dir) in cfg.files.copy_to_folders.iter().enumerate() {
        items.push((
            MenuCommand::CopyToBase as u32 + i as u32,
            format!("複製至：{dir}"),
            false,
            false,
        ));
    }
    if !items.is_empty() {
        items.push((0, String::new(), false, true));
    }
    items.push((
        MenuCommand::AddCopyFolder as u32,
        "新增快捷目標資料夾...".into(),
        false,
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
        items.push((0, String::new(), false, true));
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
    let cmd = match id {
        1001 => MenuCommand::OpenFile,
        1002 => MenuCommand::OpenFolder,
        1003 => MenuCommand::OpenSettings,
        1004 => MenuCommand::ExitApp,
        1101 => MenuCommand::ViewSingle,
        1102 => MenuCommand::ViewDoubleRtl,
        1103 => MenuCommand::ViewDoubleLtr,
        1104 => MenuCommand::ViewStrip,
        1201 => MenuCommand::ZoomFitWindow,
        1202 => MenuCommand::ZoomFitWidth,
        1203 => MenuCommand::ZoomOriginal100,
        1204 => MenuCommand::ZoomToggleLock,
        1301 => MenuCommand::RotateCw,
        1302 => MenuCommand::RotateCcw,
        1303 => MenuCommand::FlipH,
        1304 => MenuCommand::FlipV,
        1305 => MenuCommand::ToggleExif,
        1401 => MenuCommand::RevealInExplorer,
        1402 => MenuCommand::CopyPath,
        1403 => MenuCommand::MoveToRecycleBin,
        1501 => MenuCommand::ToggleSlideshow,
        1600 => MenuCommand::AddCopyFolder,
        _ => return None,
    };
    Some(MenuSelection::Command(cmd))
}
