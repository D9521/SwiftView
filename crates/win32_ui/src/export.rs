//! Single-image Save-As (`Ctrl+Alt+S` via COM `IFileSaveDialog` + pure-Rust PNG / WIC JPEG),
//! and bookmark file picker (`IFileOpenDialog`).

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use swiftview_core::decoder::DecodedFrame;
use swiftview_core::export::{encode_frame_as_png, frame_to_straight_bgra8};
use windows::Win32::Foundation::{GENERIC_WRITE, HWND};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FileOpenDialog, FileSaveDialog, IFileOpenDialog,
    IFileSaveDialog, SIGDN_FILESYSPATH,
};
use windows::core::{PCWSTR, w};

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Opens native Win32 COM `IFileSaveDialog` for single-image export (`.png` / `.jpg`).
pub fn pick_save_image_path(owner: HWND, suggested_stem: &str) -> Option<PathBuf> {
    // SAFETY: STA COM modal save dialog created on UI thread.
    let dialog: IFileSaveDialog =
        unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()? };
    let specs = [
        COMDLG_FILTERSPEC {
            pszName: w!("PNG 影像 (*.png)"),
            pszSpec: w!("*.png"),
        },
        COMDLG_FILTERSPEC {
            pszName: w!("JPEG 影像 (*.jpg)"),
            pszSpec: w!("*.jpg"),
        },
    ];
    let stem_w = to_wide_null(OsStr::new(suggested_stem));
    // SAFETY: Configuring filters, default filename, and showing modal save dialog.
    unsafe {
        let _f = dialog.SetFileTypes(&specs);
        let _idx = dialog.SetFileTypeIndex(1);
        let _ext = dialog.SetDefaultExtension(w!("png"));
        let _name = dialog.SetFileName(PCWSTR(stem_w.as_ptr()));
        let _opt = dialog.SetOptions(FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT);
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let raw = pwstr.to_string().ok()?;
        CoTaskMemFree(Some(pwstr.0.cast()));

        let mut path = PathBuf::from(raw);
        if path.extension().is_none() {
            let ext = match dialog.GetFileTypeIndex().unwrap_or(1) {
                2 => "jpg",
                _ => "png",
            };
            path.set_extension(ext);
        }
        Some(path)
    }
}

/// Opens native Win32 COM `IFileOpenDialog` for legacy Honeyview bookmark files.
pub fn pick_bookmark_import_file(owner: HWND) -> Option<PathBuf> {
    // SAFETY: STA COM modal open dialog created on UI thread.
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
    let specs = [
        COMDLG_FILTERSPEC {
            pszName: w!("書籤檔案 (*.txt; *.ini)"),
            pszSpec: w!("*.txt;*.ini"),
        },
        COMDLG_FILTERSPEC {
            pszName: w!("所有檔案 (*.*)"),
            pszSpec: w!("*.*"),
        },
    ];
    // SAFETY: Configuring options and running modal picker owned by `owner`.
    unsafe {
        let _f = dialog.SetFileTypes(&specs);
        let _opt = dialog.SetOptions(FOS_FORCEFILESYSTEM);
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let raw = pwstr.to_string().ok()?;
        CoTaskMemFree(Some(pwstr.0.cast()));
        Some(PathBuf::from(raw))
    }
}

/// Saves `frame` to `path` as PNG (pure Rust) or JPEG (native Windows WIC encoder).
pub fn save_frame_to_path(frame: &DecodedFrame, path: &Path) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "png".to_owned());

    if ext == "jpg" || ext == "jpeg" {
        return save_frame_jpeg_wic(frame, path);
    }

    let png_bytes = encode_frame_as_png(frame)?;
    write_bytes_atomically(path, &png_bytes)
}

/// Atomically writes `bytes` to `path` via a sibling temporary file + rename.
pub fn write_bytes_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("建立目錄失敗：{e}"))?;
    }
    let tmp_name = format!(
        "{}.tmp.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("export"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    let mut file = fs::File::create(&tmp_path).map_err(|e| format!("建立暫存檔失敗：{e}"))?;
    file.write_all(bytes)
        .map_err(|e| format!("寫入檔案失敗：{e}"))?;
    file.sync_all().map_err(|e| format!("同步磁碟失敗：{e}"))?;
    drop(file);

    if let Err(err) = fs::rename(&tmp_path, path) {
        // Windows `rename` can fail if destination exists on some filesystems; copy/replace safely.
        let _rm = fs::remove_file(path);
        if let Err(err2) = fs::rename(&tmp_path, path) {
            let _cleanup = fs::remove_file(&tmp_path);
            return Err(format!("儲存檔案失敗：{err} / {err2}"));
        }
    }
    Ok(())
}

fn save_frame_jpeg_wic(frame: &DecodedFrame, path: &Path) -> Result<(), String> {
    if frame.width == 0 || frame.height == 0 {
        return Err("無法匯出空影像".to_owned());
    }
    let straight_bgra = frame_to_straight_bgra8(frame);
    let stride = (frame.width as usize).saturating_mul(3);
    let mut bgr = Vec::with_capacity(stride.saturating_mul(frame.height as usize));
    for p in straight_bgra.as_chunks::<4>().0 {
        // Composite over white if image had transparency (standard JPEG flattening).
        let a = u16::from(p[3]);
        let inv = 255u16.saturating_sub(a);
        let b = ((u16::from(p[0]) * a + 255 * inv) / 255) as u8;
        let g = ((u16::from(p[1]) * a + 255 * inv) / 255) as u8;
        let r = ((u16::from(p[2]) * a + 255 * inv) / 255) as u8;
        bgr.extend_from_slice(&[b, g, r]);
    }

    let wide = to_wide_null(path.as_os_str());
    // SAFETY: Encoding 24bpp BGR buffer to JPEG via native STA WIC encoder.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WIC 初始化失敗：{e}"))?;
        let stream = factory
            .CreateStream()
            .map_err(|e| format!("建立 WIC 串流失敗：{e}"))?;
        stream
            .InitializeFromFilename(PCWSTR(wide.as_ptr()), GENERIC_WRITE.0)
            .map_err(|e| format!("無法開啟輸出檔案：{e}"))?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())
            .map_err(|e| format!("建立 JPEG 編碼器失敗：{e}"))?;
        encoder
            .Initialize(&stream, WICBitmapEncoderNoCache)
            .map_err(|e| format!("初始化編碼器失敗：{e}"))?;
        let mut frame_enc = None;
        encoder
            .CreateNewFrame(&mut frame_enc, std::ptr::null_mut())
            .map_err(|e| format!("建立 JPEG 影格失敗：{e}"))?;
        let frame_enc = frame_enc.ok_or_else(|| "JPEG 影格初始化為空".to_owned())?;
        frame_enc
            .Initialize(None)
            .map_err(|e| format!("初始化影格失敗：{e}"))?;
        frame_enc
            .SetSize(frame.width, frame.height)
            .map_err(|e| format!("設定尺寸失敗：{e}"))?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        frame_enc
            .SetPixelFormat(&mut fmt)
            .map_err(|e| format!("設定像素格式失敗：{e}"))?;
        frame_enc
            .WritePixels(frame.height, stride as u32, &bgr)
            .map_err(|e| format!("寫入像素失敗：{e}"))?;
        frame_enc
            .Commit()
            .map_err(|e| format!("提交 JPEG 影格失敗：{e}"))?;
        encoder
            .Commit()
            .map_err(|e| format!("提交 JPEG 檔案失敗：{e}"))?;
    }
    Ok(())
}
