//! Click handlers and `AppConfig` mutations for the `F5` Settings window.

use swiftview_core::bookmarks::import_honeyview_bookmarks_from_file;
use swiftview_core::config::{AppConfig, ColorManagementMode, PhotoFolderAction};
use windows::Win32::Foundation::HWND;

use super::SettingsAction;
use super::layout::ControlId;
use crate::export::pick_bookmark_import_file;
use crate::menu::{
    export_config_backup, open_dir_in_explorer, open_windows_default_apps, pick_folder,
};

pub(super) fn apply_control_click(
    id: ControlId,
    hwnd: HWND,
    active_tab: &mut usize,
    status_hint: &mut String,
    cfg: &mut AppConfig,
) -> SettingsAction {
    match id {
        ControlId::Tab(idx) => {
            *active_tab = idx;
            return SettingsAction::None;
        }
        ControlId::ConfirmClose => return SettingsAction::CloseRequested,
        ControlId::ResetDefaults => {
            let recents = std::mem::take(&mut cfg.files.recent_files);
            let bookmarks = std::mem::take(&mut cfg.view.bookmarks);
            *cfg = AppConfig::default();
            cfg.files.recent_files = recents;
            cfg.view.bookmarks = bookmarks;
            *status_hint = "已恢復預設值（保留書籤與最近紀錄）".to_owned();
            return SettingsAction::ConfigChanged;
        }
        ControlId::OpenWindowsDefaultApps => {
            open_windows_default_apps(hwnd);
            *status_hint = "已開啟 Windows 預設應用程式設定".to_owned();
            return SettingsAction::None;
        }
        ControlId::OpenConfigDir => {
            if let Ok(dir) = AppConfig::app_data_dir() {
                let _mk = std::fs::create_dir_all(&dir);
                open_dir_in_explorer(&dir);
            }
            return SettingsAction::None;
        }
        ControlId::ExportConfigBackup => {
            match export_config_backup(cfg) {
                Ok(p) => *status_hint = format!("已匯出備份至 {}", p.display()),
                Err(e) => *status_hint = format!("備份失敗：{e}"),
            }
            return SettingsAction::None;
        }
        ControlId::ClearReadingHistory => {
            *status_hint = "已清除所有資料夾／壓縮檔閱讀記憶".to_owned();
            return SettingsAction::ClearReadingHistory;
        }
        ControlId::OpenBookmark(idx) => {
            *status_hint = format!("已跳轉至書籤 #{}", idx + 1);
            return SettingsAction::OpenBookmark(idx);
        }
        ControlId::ImportHoneyviewBookmarks => {
            return import_bookmarks_via_dialog(hwnd, status_hint, cfg);
        }
        other => apply_setting_mutation(other, hwnd, cfg),
    }
    cfg.sanitize();
    *status_hint = "設定已即時套用（自動防抖寫入磁碟）".to_owned();
    SettingsAction::ConfigChanged
}

fn apply_setting_mutation(id: ControlId, hwnd: HWND, cfg: &mut AppConfig) {
    match id {
        ControlId::ToggleEscExit => cfg.general.esc_to_exit = !cfg.general.esc_to_exit,
        ControlId::ToggleConfirmDelete => cfg.general.confirm_delete = !cfg.general.confirm_delete,
        ControlId::ToggleAlwaysOnTop => cfg.general.always_on_top = !cfg.general.always_on_top,
        ControlId::ToggleReopenLast => {
            cfg.general.reopen_last_on_start = !cfg.general.reopen_last_on_start
        }
        ControlId::ToggleRememberReading => {
            cfg.general.remember_reading_progress = !cfg.general.remember_reading_progress
        }
        ControlId::ToggleLoopNav => cfg.files.loop_navigation = !cfg.files.loop_navigation,
        ControlId::ToggleArchives => cfg.files.enable_archives = !cfg.files.enable_archives,
        ControlId::SortBy(s) => cfg.general.sort_order = s,
        ControlId::TogglePinTop => cfg.view.pin_top_bar = !cfg.view.pin_top_bar,
        ControlId::TogglePinBottom => cfg.view.pin_bottom_bar = !cfg.view.pin_bottom_bar,
        ControlId::ToggleTitleDetails => cfg.view.show_title_details = !cfg.view.show_title_details,
        ControlId::ToggleCheckerboard => {
            cfg.view.show_alpha_checkerboard = !cfg.view.show_alpha_checkerboard
        }
        ControlId::ToggleShowToast => cfg.view.show_toast = !cfg.view.show_toast,
        ControlId::PillSize(s) => cfg.view.pill_scale = s,
        ControlId::CanvasBg(rgb) => cfg.view.canvas_bg_rgb = rgb,
        ControlId::DefaultZoom(z) => cfg.view.default_zoom = z,
        ControlId::ToggleStretchSmall => {
            cfg.view.stretch_small_images = !cfg.view.stretch_small_images
        }
        ControlId::DefaultView(v) => cfg.view.default_view_mode = v,
        ControlId::ToggleCoverAlone => {
            cfg.view.double_page_cover_alone = !cfg.view.double_page_cover_alone
        }
        ControlId::ToggleDetectWide => {
            cfg.view.double_page_detect_wide = !cfg.view.double_page_detect_wide
        }
        ControlId::StripGap(px) => cfg.view.strip_gap_px = px,
        other => apply_perf_mouse_misc_mutation(other, hwnd, cfg),
    }
}

fn apply_perf_mouse_misc_mutation(id: ControlId, hwnd: HWND, cfg: &mut AppConfig) {
    match id {
        ControlId::ToggleIcc => {
            let next = !cfg.performance.enable_icc;
            cfg.performance.enable_icc = next;
            cfg.performance.color_management = if next {
                ColorManagementMode::AutoMonitorIcc
            } else {
                ColorManagementMode::Disabled
            };
        }
        ControlId::ColorMode(mode) => {
            cfg.performance.color_management = mode;
            cfg.performance.enable_icc = mode != ColorManagementMode::Disabled;
        }
        ControlId::ToggleRawPreview => {
            cfg.performance.prefer_raw_preview = !cfg.performance.prefer_raw_preview;
        }
        ControlId::ToggleHdr => cfg.performance.enable_hdr = !cfg.performance.enable_hdr,
        ControlId::ToggleHqScale => {
            cfg.performance.high_quality_scaling = !cfg.performance.high_quality_scaling
        }
        ControlId::ToggleAutoRotate => {
            cfg.performance.auto_rotate_exif = !cfg.performance.auto_rotate_exif
        }
        ControlId::ToggleReleaseGpuMinimize => {
            cfg.performance.release_gpu_on_minimize = !cfg.performance.release_gpu_on_minimize
        }
        ControlId::CacheBudget(mb) => cfg.performance.cache_budget_mb = mb,
        ControlId::PreloadCount(b, a) => {
            cfg.performance.preload_before = b;
            cfg.performance.preload_after = a;
        }
        ControlId::ToggleArrowPanOnly => {
            cfg.general.arrow_keys_pan_only = !cfg.general.arrow_keys_pan_only
        }
        ControlId::ToggleSkipSaveRecent => {
            cfg.general.skip_save_recent = !cfg.general.skip_save_recent
        }
        ControlId::DoubleClick(v) => cfg.mouse.double_click_action = v,
        ControlId::ToggleClickEdgesTurn => {
            cfg.mouse.click_edges_to_turn = !cfg.mouse.click_edges_to_turn
        }
        ControlId::MiddleClick(v) => cfg.mouse.middle_click_action = v,
        ControlId::WheelMode(v) => cfg.mouse.wheel_behavior = v,
        ControlId::EdgeDebounce(v) => cfg.mouse.edge_turn_debounce = v,
        ControlId::ScrollStep(px) => cfg.mouse.wheel_scroll_step_px = px,
        ControlId::ToggleInvertWheel => cfg.mouse.invert_wheel_turn = !cfg.mouse.invert_wheel_turn,
        ControlId::SlideshowMs(ms) => cfg.files.slideshow_interval_ms = ms,
        other => apply_folders_bookmarks_mutation(other, hwnd, cfg),
    }
}

fn apply_folders_bookmarks_mutation(id: ControlId, hwnd: HWND, cfg: &mut AppConfig) {
    match id {
        ControlId::PickPhotoSlot(idx) => {
            if let Some(slot) = cfg.files.photo_folder_slots.get_mut(idx)
                && let Some(folder) = pick_folder(hwnd)
            {
                slot.path = folder.to_string_lossy().into_owned();
            }
        }
        ControlId::TogglePhotoSlotAction(idx) => {
            if let Some(slot) = cfg.files.photo_folder_slots.get_mut(idx) {
                slot.action = match slot.action {
                    PhotoFolderAction::Copy => PhotoFolderAction::Move,
                    PhotoFolderAction::Move => PhotoFolderAction::Copy,
                };
            }
        }
        ControlId::ClearPhotoSlot(idx) => {
            if let Some(slot) = cfg.files.photo_folder_slots.get_mut(idx) {
                slot.path.clear();
                slot.action = PhotoFolderAction::Copy;
            }
        }
        ControlId::RemoveBookmark(idx) => {
            if idx < cfg.view.bookmarks.len() {
                cfg.view.bookmarks.remove(idx);
            }
        }
        ControlId::ClearRecents => cfg.files.recent_files.clear(),
        ControlId::ClearBookmarks => cfg.view.bookmarks.clear(),
        _ => {}
    }
}

fn import_bookmarks_via_dialog(
    hwnd: HWND,
    status_hint: &mut String,
    cfg: &mut AppConfig,
) -> SettingsAction {
    let Some(file_path) = pick_bookmark_import_file(hwnd) else {
        return SettingsAction::None;
    };
    match import_honeyview_bookmarks_from_file(&file_path, &cfg.view.bookmarks, true) {
        Ok(res) => {
            let added_count = res.added.len();
            cfg.view.bookmarks.extend(res.added);
            *status_hint = format!(
                "已匯入 {added_count} 筆書籤（略過 {} 重複 / {} 不存在）",
                res.skipped_duplicate, res.skipped_missing
            );
            if added_count > 0 {
                SettingsAction::ConfigChanged
            } else {
                SettingsAction::None
            }
        }
        Err(err) => {
            *status_hint = format!("匯入書籤失敗：{err}");
            SettingsAction::None
        }
    }
}
