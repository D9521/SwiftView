//! Phase B `AppController` extensions: 4-slot photo folder Copy/Move, Save Current Display As,
//! copy scaled displayed view to clipboard, multi-monitor ICC wallpaper, and bookmark jumps.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use swiftview_core::config::{ColorManagementMode, PhotoFolderAction};
use swiftview_core::decoder::DecodedFrame;
use swiftview_core::export::{scale_frame_bgra8, transform_frame_bgra8};
use swiftview_core::file_ops::transfer_to_photo_folder;
use swiftview_core::source::{FileListSource, ImageSource, SourceKind};
use swiftview_core::viewport::{AlignOnOpen, compute_spread};

use super::AppController;
use crate::color_profile::open_google_maps_url;
use crate::export::{pick_save_image_path, save_frame_to_path};
use crate::menu::{copy_image_to_clipboard, copy_text_to_clipboard};
use crate::wallpaper::{MonitorTarget, apply_frame_as_wallpaper};

struct TransferPayload {
    src_path: Option<PathBuf>,
    fallback_bytes: Option<Vec<u8>>,
    file_name: String,
    kind: SourceKind,
}

impl AppController {
    /// Copies or moves the current image to one of the 4 configured photo folder slots (`0..4`).
    pub fn transfer_current_to_photo_slot(&mut self, slot_idx: usize) {
        let Some(slot) = self.config.files.photo_folder_slots.get(slot_idx).cloned() else {
            return;
        };
        if slot.path.trim().is_empty() {
            self.show_toast(format!(
                "槽位 {} 尚未設定資料夾（請按 F5 → 圖片資料夾 設定）",
                slot_idx + 1
            ));
            return;
        }

        let Some(payload) = self.current_transfer_payload() else {
            return;
        };
        let dest_dir = PathBuf::from(&slot.path);
        match transfer_to_photo_folder(
            payload.src_path.as_deref(),
            payload.fallback_bytes.as_deref(),
            &payload.file_name,
            &dest_dir,
            slot.action,
        ) {
            Ok(dest_path) => {
                let saved_name = dest_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&payload.file_name);
                let verb = match slot.action {
                    PhotoFolderAction::Copy => "已複製",
                    PhotoFolderAction::Move => "已移動",
                };
                self.show_toast(format!("{verb}至 [{}]：{saved_name}", slot.name));
                if slot.action == PhotoFolderAction::Move {
                    self.remove_current_entry_after_move(payload.kind, payload.src_path.as_deref());
                }
            }
            Err(err) => self.show_toast(format!("整理檔案失敗：{err}")),
        }
    }

    fn current_transfer_payload(&self) -> Option<TransferPayload> {
        let src = self.source.as_ref()?;
        let entry = src.entries().get(self.current_index)?;
        let fs_path = src.fs_path_for_entry(self.current_index);
        let fallback_bytes = if fs_path.is_none() {
            src.read_bytes(self.current_index).ok()
        } else {
            None
        };
        Some(TransferPayload {
            src_path: fs_path,
            fallback_bytes,
            file_name: entry.display_name.clone(),
            kind: src.kind(),
        })
    }

    fn remove_current_entry_after_move(&mut self, kind: SourceKind, moved_path: Option<&Path>) {
        let prev_idx = self.current_index;
        match kind {
            SourceKind::FileList => {
                let remaining: Vec<PathBuf> = self
                    .source
                    .as_ref()
                    .map(|src| {
                        (0..src.len())
                            .filter(|&i| i != prev_idx)
                            .filter_map(|i| src.fs_path_for_entry(i))
                            .collect()
                    })
                    .unwrap_or_default();
                if remaining.is_empty() {
                    self.source = None;
                    self.invalidate();
                    return;
                }
                let next_src = FileListSource::from_paths(&remaining);
                let next_idx = prev_idx.min(next_src.len().saturating_sub(1));
                self.install_source(Arc::new(next_src), next_idx, None);
            }
            SourceKind::Folder => {
                if let Some(dir) = moved_path.and_then(Path::parent) {
                    self.open_path(dir);
                    if let Some(s) = &self.source
                        && !s.is_empty()
                    {
                        self.navigate_to(prev_idx.min(s.len().saturating_sub(1)), AlignOnOpen::Top);
                    } else {
                        self.source = None;
                        self.invalidate();
                    }
                }
            }
            _ => {}
        }
    }

    /// Saves the currently displayed image (including rotation/flip, archive entry, clipboard
    /// image, or active multipage TIFF page) via Win32 `IFileSaveDialog` (`Ctrl+Alt+S`).
    pub fn save_current_display_as(&mut self) {
        let Some(transformed) = self.current_transformed_frame() else {
            self.show_toast("目前沒有可另存的影像");
            return;
        };
        let suggested_stem = self
            .source
            .as_ref()
            .and_then(|s| s.entries().get(self.current_index))
            .and_then(|e| Path::new(&e.display_name).file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("SwiftView_Export")
            .to_owned();

        let Some(save_path) = pick_save_image_path(self.hwnd, &suggested_stem) else {
            return;
        };
        match save_frame_to_path(&transformed, &save_path) {
            Ok(()) => {
                let label = save_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("影像");
                self.show_toast(format!("已原樣另存：{label}"));
            }
            Err(err) => self.show_toast(format!("另存失敗：{err}")),
        }
    }

    /// Copies the currently displayed view (with rotation, flip, AND active zoom scale) to clipboard.
    pub fn copy_displayed_view_to_clipboard(&mut self) {
        let Some(transformed) = self.current_transformed_frame() else {
            return;
        };
        let zoom = self.viewport.zoom();
        let dst_w = ((transformed.width as f32) * zoom).round().max(1.0) as u32;
        let dst_h = ((transformed.height as f32) * zoom).round().max(1.0) as u32;
        let scaled = scale_frame_bgra8(&transformed, dst_w, dst_h);
        if copy_image_to_clipboard(self.hwnd, &scaled) {
            self.show_toast(format!(
                "已複製目前顯示畫面（{}×{}）至剪貼簿",
                scaled.width, scaled.height
            ));
        } else {
            self.show_toast("複製目前顯示畫面失敗");
        }
    }

    /// Sets the current ICC-converted (and rotated/flipped) image as desktop wallpaper
    /// on either the current monitor or all monitors.
    pub fn set_wallpaper_for_target(&mut self, target: MonitorTarget) {
        let Some(transformed) = self.current_transformed_frame() else {
            self.show_toast("目前沒有可設為桌布的影像");
            return;
        };
        match apply_frame_as_wallpaper(self.hwnd, &transformed, target) {
            Ok(msg) => self.show_toast(msg),
            Err(err) => self.show_toast(err),
        }
    }

    /// Opens a bookmarked path by index (used by the F5 Settings Bookmark Manager).
    pub fn open_bookmark_by_index(&mut self, idx: usize) {
        let Some(path_str) = self.config.view.bookmarks.get(idx).cloned() else {
            return;
        };
        let path = PathBuf::from(&path_str);
        if !path.exists() {
            self.show_toast(format!("書籤路徑已不存在：{path_str}"));
            return;
        }
        self.open_path(&path);
    }

    fn current_transformed_frame(&mut self) -> Option<DecodedFrame> {
        let img = self.page_cache.get(self.source_id, self.current_index)?;
        let frame_idx = if img.is_multipage() {
            self.multipage_idx.min(img.frames.len().saturating_sub(1))
        } else if img.is_animated() {
            self.anim_frame_idx % img.frames.len().max(1)
        } else {
            0
        };
        let frame = img.frames.get(frame_idx)?;
        Some(transform_frame_bgra8(
            frame,
            self.viewport.rotation(),
            self.viewport.flip(),
        ))
    }

    /// Re-detects the active monitor's ICC profile after moving across monitors or DPI change.
    pub fn refresh_monitor_icc_if_changed(&mut self) {
        if !self.monitor_icc.refresh_for_hwnd(self.hwnd) {
            return;
        }
        if self.config.performance.color_management != ColorManagementMode::AutoMonitorIcc {
            return;
        }
        self.invalidate_decoded_caches_and_reload();
    }

    /// Cycles color management mode (`AutoMonitorIcc` -> `SrgbOnly` -> `Disabled`).
    pub fn cycle_color_management_mode(&mut self) {
        let next = self.config.performance.color_management.cycle();
        self.config.performance.color_management = next;
        self.config.performance.enable_icc = next != ColorManagementMode::Disabled;
        self.mark_config_dirty();
        self.invalidate_decoded_caches_and_reload();

        let suffix = if next == ColorManagementMode::AutoMonitorIcc {
            self.monitor_icc
                .active_profile_name()
                .map(|n| format!(" ({n})"))
                .unwrap_or_else(|| " (回退 sRGB)".to_owned())
        } else {
            String::new()
        };
        self.show_toast(format!("色彩管理：{}{suffix}", next.display_label()));
    }

    /// Toggles camera RAW decoding between instant embedded JPEG preview and full WIC RAW decode.
    pub fn toggle_raw_preview_mode(&mut self) {
        let next = !self.config.performance.prefer_raw_preview;
        self.config.performance.prefer_raw_preview = next;
        self.mark_config_dirty();
        self.invalidate_decoded_caches_and_reload();
        self.show_toast(if next {
            "RAW 解碼：極速內嵌預覽（秒開）"
        } else {
            "RAW 解碼：完整 WIC 解碼"
        });
    }

    pub(super) fn invalidate_decoded_caches_and_reload(&mut self) {
        self.page_cache.clear();
        self.gpu_cache.clear();
        self.thumb_gpu_cache.clear();
        self.request_current_window();
        self.invalidate();
    }

    /// Copies the currently displayed EXIF / file metadata lines (single or dual-page) to clipboard.
    pub fn copy_exif_to_clipboard(&mut self) {
        let (primary, secondary) = self.build_exif_hud_lines(true);
        if primary.is_empty() {
            self.show_toast("目前沒有可複製的 EXIF 資訊");
            return;
        }
        let mut text = primary.join("\r\n");
        if !secondary.is_empty() {
            text.push_str("\r\n\r\n---\r\n");
            text.push_str(&secondary.join("\r\n"));
        }
        if copy_text_to_clipboard(self.hwnd, &text) {
            self.show_toast("已複製 EXIF / 檔案資訊至剪貼簿");
        }
    }

    /// Returns `true` if any currently displayed page has EXIF GPS coordinates.
    pub fn current_has_gps(&mut self) -> bool {
        self.current_gps_url().is_some()
    }

    /// Opens the current image's GPS location in Google Maps via the system default browser.
    pub fn open_current_gps_in_maps(&mut self) {
        let Some(url) = self.current_gps_url() else {
            self.show_toast("目前圖片不含 GPS 拍攝座標");
            return;
        };
        if open_google_maps_url(self.hwnd, &url) {
            self.show_toast("已在預設瀏覽器開啟 Google Maps GPS 地點");
        } else {
            self.show_toast("無法開啟系統預設瀏覽器");
        }
    }

    fn current_gps_url(&mut self) -> Option<String> {
        let src = self.source.as_ref()?;
        let spread = compute_spread(self.view_mode, self.current_index, src.len(), |i| {
            self.page_dims.get(&i).copied()
        })?;
        for idx in spread.page_indices() {
            if let Some(img) = self.page_cache.get(self.source_id, idx)
                && let Some(url) = img.exif.google_maps_url()
            {
                return Some(url);
            }
        }
        None
    }
}
