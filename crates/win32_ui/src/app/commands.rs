//! Menu, toolbar, pill bar, dark context menu, clipboard, file, and slideshow commands.

use std::path::Path;
use std::sync::Arc;

use swiftview_core::config::{MiddleClickAction, SortOrder};
use swiftview_core::source::{MemorySource, SourceKind, find_adjacent_source};
use swiftview_core::viewport::{
    AlignOnOpen, ViewMode, ZoomMode, align_anchor_for_cover_toggle, step_single_page,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsZoomed, KillTimer, PostQuitMessage, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SetTimer,
};

use super::{
    AppController, TIMER_SLIDESHOW, WM_APP_SYNC_TOPMOST, WM_APP_TOGGLE_FULLSCREEN, post_app_msg,
    post_sys_cmd,
};
use crate::context_menu::{ContextMenuContext, DarkContextMenu};
use crate::menu::{
    ClipboardContent, MenuCommand, MenuSelection, confirm_recycle_dialog, copy_image_to_clipboard,
    copy_text_to_clipboard, move_to_recycle_bin, open_with_external, paste_from_clipboard,
    pick_folder, pick_open_file, reveal_in_explorer, show_bookmark_menu, show_copy_to_menu,
    show_file_menu, show_group_menu, show_image_menu, show_zoom_menu,
};
use crate::overlay::HitTarget;
use crate::wallpaper::MonitorTarget;

impl AppController {
    pub fn open_dark_context_menu(&mut self, x_dip: f32, y_dip: f32) {
        let (w_dip, h_dip) = self.target.size_dip();
        let has_fs = self
            .source
            .as_ref()
            .and_then(|s| s.fs_path_for_entry(self.current_index))
            .is_some();
        let bookmarked = self
            .current_bookmark_key()
            .as_deref()
            .is_some_and(|k| self.config.is_bookmarked(k));
        let has_gps = self.current_has_gps();
        let ctx = ContextMenuContext {
            has_image: self.source.is_some(),
            has_fs_file: has_fs,
            has_copy_folder: self.config.has_any_photo_folder(),
            has_gps,
            prefer_raw_preview: self.config.performance.prefer_raw_preview,
            view_mode: self.view_mode,
            cover_alone: self.config.view.double_page_cover_alone,
            stretch_small_images: self.config.view.stretch_small_images,
            zoom_locked: self.viewport.is_zoom_locked(),
            hdr_active: self.hdr_active,
            slideshow_active: self.slideshow_active,
            bookmarked,
            show_exif: self.show_exif,
            show_checkerboard: self.config.view.show_alpha_checkerboard,
            always_on_top: self.config.general.always_on_top,
            sort_order: self.config.general.sort_order,
        };
        self.context_menu = Some(DarkContextMenu::open(
            (x_dip, y_dip),
            w_dip,
            h_dip,
            ctx,
            &self.config,
        ));
        self.invalidate();
    }

    pub fn handle_middle_click(&mut self) {
        let now = self.now_ms();
        match self.config.mouse.middle_click_action {
            MiddleClickAction::ToggleFullscreen => {
                post_app_msg(self.hwnd, WM_APP_TOGGLE_FULLSCREEN)
            }
            MiddleClickAction::FitWindow => {
                self.viewport.set_zoom_mode(ZoomMode::FitWindow, now);
                self.invalidate();
            }
            MiddleClickAction::Original100 => {
                self.viewport.set_zoom_mode(ZoomMode::Original100, now);
                self.invalidate();
            }
        }
    }

    pub fn handle_hit_click(&mut self, hit: HitTarget, x_dip: f32) {
        match hit {
            HitTarget::WinFullscreen
            | HitTarget::WinMinimize
            | HitTarget::WinMaximize
            | HitTarget::WinClose => self.handle_chrome_click(hit),
            HitTarget::TopFile
            | HitTarget::TopBookmark
            | HitTarget::TopGroup
            | HitTarget::TopZoom
            | HitTarget::TopHdr
            | HitTarget::TopImage
            | HitTarget::TopSlideshow
            | HitTarget::TopCopyTo
            | HitTarget::TopPin => self.handle_topbar_click(hit),
            HitTarget::PillOpen
            | HitTarget::PillThumbs
            | HitTarget::PillZoomOut
            | HitTarget::PillZoomToggle
            | HitTarget::PillZoomIn
            | HitTarget::PillRotateCw
            | HitTarget::PillPrev
            | HitTarget::PillNext
            | HitTarget::PillScrubBar
            | HitTarget::PillPin
            | HitTarget::ThumbItem(_) => self.handle_pill_click(hit, x_dip),
            HitTarget::None
            | HitTarget::TitleDrag
            | HitTarget::ToolbarBg
            | HitTarget::PillBg
            | HitTarget::ThumbStripBg => {}
        }
    }

    fn handle_chrome_click(&mut self, hit: HitTarget) {
        // Post asynchronously so `WM_SIZE` NEVER re-enters while `APP_STATE` is mutably borrowed.
        match hit {
            HitTarget::WinFullscreen => post_app_msg(self.hwnd, WM_APP_TOGGLE_FULLSCREEN),
            HitTarget::WinMinimize => post_sys_cmd(self.hwnd, SC_MINIMIZE),
            HitTarget::WinMaximize => {
                // SAFETY: Checking current maximized state to post appropriate system command.
                let zoomed = unsafe { IsZoomed(self.hwnd).as_bool() };
                post_sys_cmd(self.hwnd, if zoomed { SC_RESTORE } else { SC_MAXIMIZE });
            }
            HitTarget::WinClose => unsafe { PostQuitMessage(0) },
            _ => {}
        }
    }

    fn handle_topbar_click(&mut self, hit: HitTarget) {
        match hit {
            HitTarget::TopFile => {
                if let Some(sel) = show_file_menu(self.hwnd, &self.config) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopBookmark => {
                let key = self.current_bookmark_key();
                let is_bm = key.as_deref().is_some_and(|k| self.config.is_bookmarked(k));
                if let Some(sel) = show_bookmark_menu(self.hwnd, &self.config, is_bm) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopGroup => {
                if let Some(sel) = show_group_menu(
                    self.hwnd,
                    self.view_mode,
                    self.config.view.double_page_cover_alone,
                ) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopZoom => {
                if let Some(sel) = show_zoom_menu(
                    self.hwnd,
                    self.viewport.is_zoom_locked(),
                    self.config.view.stretch_small_images,
                ) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopHdr => self.toggle_hdr(),
            HitTarget::TopImage => {
                if let Some(sel) = show_image_menu(
                    self.hwnd,
                    self.show_exif,
                    self.config.view.show_alpha_checkerboard,
                ) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopSlideshow => self.toggle_slideshow(),
            HitTarget::TopCopyTo => {
                if let Some(sel) = show_copy_to_menu(self.hwnd, &self.config) {
                    self.handle_menu_selection(sel);
                }
            }
            HitTarget::TopPin => {
                self.config.view.pin_top_bar = !self.config.view.pin_top_bar;
                self.mark_config_dirty();
                self.invalidate();
            }
            _ => {}
        }
    }

    fn handle_pill_click(&mut self, hit: HitTarget, x_dip: f32) {
        let now = self.now_ms();
        match hit {
            HitTarget::PillOpen => {
                if let Some(path) = pick_open_file(self.hwnd) {
                    self.open_path(&path);
                }
            }
            HitTarget::PillThumbs => self.set_show_thumbs(!self.show_thumbs),
            HitTarget::PillZoomOut => {
                let a = self.viewport.zoom_step_center(false);
                self.apply_viewport_action(a);
            }
            HitTarget::PillZoomToggle => {
                let next = if matches!(self.viewport.zoom_mode(), ZoomMode::Original100) {
                    ZoomMode::FitWindow
                } else {
                    ZoomMode::Original100
                };
                self.viewport.set_zoom_mode(next, now);
                self.invalidate();
            }
            HitTarget::PillZoomIn => {
                let a = self.viewport.zoom_step_center(true);
                self.apply_viewport_action(a);
            }
            HitTarget::PillRotateCw => {
                self.viewport.rotate_cw(now);
                self.invalidate();
            }
            HitTarget::PillPrev => self.navigate_delta(-1, AlignOnOpen::Top),
            HitTarget::PillNext => self.navigate_delta(1, AlignOnOpen::Top),
            HitTarget::PillScrubBar => {
                self.scrubbing = true;
                self.scrub_to_x(x_dip);
            }
            HitTarget::PillPin => {
                self.config.view.pin_bottom_bar = !self.config.view.pin_bottom_bar;
                self.mark_config_dirty();
                self.invalidate();
            }
            HitTarget::ThumbItem(idx) => self.navigate_from_thumb_click(idx),
            _ => {}
        }
    }

    pub fn scrub_to_x(&mut self, x_dip: f32) {
        let Some(src) = &self.source else {
            return;
        };
        let Some(layout) = &self.last_layout else {
            return;
        };
        let target_idx = layout.scrub_page_at(x_dip, src.len());
        if target_idx != self.current_index {
            self.navigate_to(target_idx, AlignOnOpen::Top);
        }
    }

    pub fn handle_menu_selection(&mut self, sel: MenuSelection) {
        match sel {
            MenuSelection::OpenRecent(idx) => {
                if let Some(p) = self.config.files.recent_files.get(idx).cloned() {
                    self.open_path(Path::new(&p));
                }
            }
            MenuSelection::CopyToFolder(idx) => self.transfer_current_to_photo_slot(idx),
            MenuSelection::OpenBookmark(idx) => {
                if idx == 999 {
                    self.toggle_current_bookmark();
                } else if let Some(p) = self.config.view.bookmarks.get(idx).cloned() {
                    self.open_path(Path::new(&p));
                }
            }
            MenuSelection::Command(cmd) => self.handle_menu_command(cmd),
        }
    }

    pub fn handle_menu_command(&mut self, cmd: MenuCommand) {
        match cmd {
            MenuCommand::ViewSingle
            | MenuCommand::ViewDoubleRtl
            | MenuCommand::ViewDoubleLtr
            | MenuCommand::ViewStrip
            | MenuCommand::ViewToggleCoverAlone
            | MenuCommand::ViewSwapDoubleSides
            | MenuCommand::ViewOffsetNextPage
            | MenuCommand::ViewOffsetPrevPage
            | MenuCommand::ZoomFitWindow
            | MenuCommand::ZoomFitWidth
            | MenuCommand::ZoomFitHeight
            | MenuCommand::ZoomOriginal100
            | MenuCommand::ZoomToggleLock
            | MenuCommand::ZoomToggleStretchSmall
            | MenuCommand::SortNatural
            | MenuCommand::SortNameDesc
            | MenuCommand::SortModifiedDesc
            | MenuCommand::SortSizeDesc => self.handle_view_zoom_sort_cmd(cmd),
            MenuCommand::RotateCw
            | MenuCommand::RotateCcw
            | MenuCommand::Rotate180
            | MenuCommand::FlipH
            | MenuCommand::FlipV
            | MenuCommand::ResetTransform
            | MenuCommand::ToggleExif
            | MenuCommand::ToggleThumbs
            | MenuCommand::ToggleHdr
            | MenuCommand::ToggleBookmark
            | MenuCommand::ToggleAlwaysOnTop
            | MenuCommand::ToggleCheckerboard
            | MenuCommand::CopyExifInfo
            | MenuCommand::OpenGpsInMaps
            | MenuCommand::CycleColorMode
            | MenuCommand::ToggleRawPreview
            | MenuCommand::ToggleSlideshow => self.handle_transform_toggle_cmd(cmd),
            _ => self.handle_file_clipboard_cmd(cmd),
        }
    }

    fn handle_view_zoom_sort_cmd(&mut self, cmd: MenuCommand) {
        let now = self.now_ms();
        match cmd {
            MenuCommand::ViewSingle => self.set_view_mode(ViewMode::Single),
            MenuCommand::ViewDoubleRtl => {
                self.config.view.double_page_rtl = true;
                self.mark_config_dirty();
                self.set_view_mode(ViewMode::DoubleRtl {
                    cover_alone: self.config.view.double_page_cover_alone,
                });
            }
            MenuCommand::ViewDoubleLtr => {
                self.config.view.double_page_rtl = false;
                self.mark_config_dirty();
                self.set_view_mode(ViewMode::DoubleLtr {
                    cover_alone: self.config.view.double_page_cover_alone,
                });
            }
            MenuCommand::ViewStrip => self.set_view_mode(ViewMode::Strip),
            MenuCommand::ViewToggleCoverAlone => self.toggle_cover_alone(),
            MenuCommand::ViewSwapDoubleSides => self.swap_double_sides(),
            MenuCommand::ViewOffsetNextPage => self.nudge_single_page(1),
            MenuCommand::ViewOffsetPrevPage => self.nudge_single_page(-1),
            MenuCommand::ZoomFitWindow => {
                self.viewport.set_zoom_mode(ZoomMode::FitWindow, now);
                self.invalidate();
            }
            MenuCommand::ZoomFitWidth => {
                self.viewport.set_zoom_mode(ZoomMode::FitWidth, now);
                self.invalidate();
            }
            MenuCommand::ZoomFitHeight => {
                self.viewport.set_zoom_mode(ZoomMode::FitHeight, now);
                self.invalidate();
            }
            MenuCommand::ZoomOriginal100 => {
                self.viewport.set_zoom_mode(ZoomMode::Original100, now);
                self.invalidate();
            }
            MenuCommand::ZoomToggleLock => self.toggle_zoom_lock(),
            MenuCommand::ZoomToggleStretchSmall => self.toggle_stretch_small_images(now),
            MenuCommand::SortNatural => self.apply_sort_order(SortOrder::NaturalName),
            MenuCommand::SortNameDesc => self.apply_sort_order(SortOrder::NameDesc),
            MenuCommand::SortModifiedDesc => self.apply_sort_order(SortOrder::ModifiedDesc),
            MenuCommand::SortSizeDesc => self.apply_sort_order(SortOrder::SizeDesc),
            _ => {}
        }
    }

    fn toggle_zoom_lock(&mut self) {
        let locked = !self.viewport.is_zoom_locked();
        self.viewport.set_zoom_locked(locked);
        self.show_toast(if locked {
            "已鎖定縮放"
        } else {
            "已解除縮放鎖定"
        });
    }

    fn toggle_stretch_small_images(&mut self, now: u64) {
        let stretch = !self.config.view.stretch_small_images;
        self.config.view.stretch_small_images = stretch;
        self.viewport.set_stretch_small_images(stretch, now);
        self.mark_config_dirty();
        self.show_toast(if stretch {
            "拉伸小圖：已開啟"
        } else {
            "拉伸小圖：已關閉（小圖維持 100%）"
        });
    }

    fn handle_transform_toggle_cmd(&mut self, cmd: MenuCommand) {
        let now = self.now_ms();
        match cmd {
            MenuCommand::RotateCw => {
                self.viewport.rotate_cw(now);
                self.invalidate();
            }
            MenuCommand::RotateCcw => {
                self.viewport.rotate_ccw(now);
                self.invalidate();
            }
            MenuCommand::Rotate180 => {
                self.viewport.rotate_180(now);
                self.invalidate();
            }
            MenuCommand::FlipH => {
                self.viewport.toggle_flip_horizontal();
                self.invalidate();
            }
            MenuCommand::FlipV => {
                self.viewport.toggle_flip_vertical();
                self.invalidate();
            }
            MenuCommand::ResetTransform => {
                self.viewport.reset_transform(now);
                self.invalidate();
            }
            MenuCommand::ToggleExif => {
                self.show_exif = !self.show_exif;
                self.invalidate();
            }
            MenuCommand::ToggleThumbs => self.set_show_thumbs(!self.show_thumbs),
            MenuCommand::ToggleHdr => self.toggle_hdr(),
            MenuCommand::ToggleBookmark => self.toggle_current_bookmark(),
            MenuCommand::ToggleAlwaysOnTop => {
                self.config.general.always_on_top = !self.config.general.always_on_top;
                self.mark_config_dirty();
                post_app_msg(self.hwnd, WM_APP_SYNC_TOPMOST);
                self.show_toast(if self.config.general.always_on_top {
                    "已啟用最上層顯示"
                } else {
                    "已取消最上層顯示"
                });
            }
            MenuCommand::ToggleCheckerboard => {
                let on = !self.config.view.show_alpha_checkerboard;
                self.config.view.show_alpha_checkerboard = on;
                self.mark_config_dirty();
                self.show_toast(if on {
                    "透明棋盤格背景：已開啟"
                } else {
                    "透明棋盤格背景：已關閉"
                });
            }
            MenuCommand::ToggleSlideshow => self.toggle_slideshow(),
            MenuCommand::CopyExifInfo => self.copy_exif_to_clipboard(),
            MenuCommand::OpenGpsInMaps => self.open_current_gps_in_maps(),
            MenuCommand::CycleColorMode => self.cycle_color_management_mode(),
            MenuCommand::ToggleRawPreview => self.toggle_raw_preview_mode(),
            _ => {}
        }
    }

    fn handle_file_clipboard_cmd(&mut self, cmd: MenuCommand) {
        match cmd {
            MenuCommand::OpenFile => {
                if let Some(p) = pick_open_file(self.hwnd) {
                    self.open_path(&p);
                }
            }
            MenuCommand::OpenFolder => {
                if let Some(dir) = pick_folder(self.hwnd) {
                    self.open_path(&dir);
                }
            }
            MenuCommand::OpenSettings => {
                if let Some(h) = self.toggle_settings_window() {
                    let _d = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(h) };
                }
            }
            MenuCommand::ExitApp => unsafe { PostQuitMessage(0) },
            MenuCommand::RevealInExplorer => self.reveal_current_in_explorer(),
            MenuCommand::CopyPath => {
                if let Some(p) = self.current_bookmark_key() {
                    let _ok = copy_text_to_clipboard(self.hwnd, &p);
                    self.show_toast("已複製檔案路徑");
                }
            }
            MenuCommand::CopyImage => self.copy_current_image_to_clipboard(),
            MenuCommand::CopyDisplayedView => self.copy_displayed_view_to_clipboard(),
            MenuCommand::SaveDisplayAs => self.save_current_display_as(),
            MenuCommand::PasteImage => self.paste_from_windows_clipboard(),
            MenuCommand::OpenExternal => {
                if let Some(p) = self
                    .source
                    .as_ref()
                    .and_then(|s| s.fs_path_for_entry(self.current_index))
                {
                    open_with_external(self.hwnd, &p);
                }
            }
            MenuCommand::MoveToRecycleBin => self.delete_current_to_recycle_bin(),
            other => self.handle_nav_photo_wallpaper_cmd(other),
        }
    }

    fn handle_nav_photo_wallpaper_cmd(&mut self, cmd: MenuCommand) {
        match cmd {
            MenuCommand::SetAsWallpaper | MenuCommand::SetWallpaperCurrent => {
                self.set_wallpaper_for_target(MonitorTarget::CurrentMonitor);
            }
            MenuCommand::SetWallpaperAll => {
                self.set_wallpaper_for_target(MonitorTarget::AllMonitors);
            }
            MenuCommand::QuickCopyFirst | MenuCommand::PhotoSlot1 => {
                self.transfer_current_to_photo_slot(0);
            }
            MenuCommand::PhotoSlot2 => self.transfer_current_to_photo_slot(1),
            MenuCommand::PhotoSlot3 => self.transfer_current_to_photo_slot(2),
            MenuCommand::PhotoSlot4 => self.transfer_current_to_photo_slot(3),
            MenuCommand::PrevSiblingSource => self.switch_adjacent_source(-1),
            MenuCommand::NextSiblingSource => self.switch_adjacent_source(1),
            MenuCommand::JumpPrev10 => self.jump_pages_by(-10),
            MenuCommand::JumpNext10 => self.jump_pages_by(10),
            MenuCommand::JumpPrev100 => self.jump_pages_by(-100),
            MenuCommand::JumpNext100 => self.jump_pages_by(100),
            MenuCommand::JumpRandom => self.jump_random_page(),
            MenuCommand::AddCopyFolder => {
                if let Some(folder) = pick_folder(self.hwnd) {
                    let s = folder.to_string_lossy().into_owned();
                    if !self.config.files.copy_to_folders.contains(&s) {
                        self.config.files.copy_to_folders.push(s);
                        self.mark_config_dirty();
                        self.show_toast("已新增快捷複製資料夾");
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_sort_order(&mut self, order: SortOrder) {
        self.config.general.sort_order = order;
        self.mark_config_dirty();
        let reopen = self.source.as_ref().map(|s| {
            s.fs_path_for_entry(self.current_index)
                .unwrap_or_else(|| s.container_path().to_path_buf())
        });
        if let Some(p) = reopen {
            self.open_path(&p);
        }
        self.show_toast("已更新排序方式");
    }

    fn toggle_current_bookmark(&mut self) {
        if let Some(key) = self.current_bookmark_key() {
            let added = self.config.toggle_bookmark(&key);
            self.mark_config_dirty();
            self.show_toast(if added {
                "已加入書籤"
            } else {
                "已移除書籤"
            });
        }
    }

    fn copy_current_image_to_clipboard(&mut self) {
        let Some(img) = self.page_cache.get(self.source_id, self.current_index) else {
            return;
        };
        let frame_idx = if img.is_multipage() {
            self.multipage_idx.min(img.frames.len().saturating_sub(1))
        } else {
            0
        };
        let Some(frame) = img.frames.get(frame_idx) else {
            return;
        };
        if copy_image_to_clipboard(self.hwnd, frame) {
            self.show_toast("已複製影像至剪貼簿");
        } else {
            self.show_toast("複製影像失敗");
        }
    }

    fn paste_from_windows_clipboard(&mut self) {
        match paste_from_clipboard(self.hwnd) {
            Some(ClipboardContent::FilePath(path)) => self.open_path(&path),
            Some(ClipboardContent::BmpBytes(bmp)) => {
                let mem = MemorySource::new("剪貼簿影像.bmp".to_owned(), "bmp".to_owned(), bmp);
                self.install_source(Arc::new(mem), 0, None);
                self.show_toast("已從剪貼簿貼上影像");
            }
            None => self.show_toast("剪貼簿中沒有可用的影像或檔案"),
        }
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        if self.view_mode == ViewMode::Strip && mode != ViewMode::Strip {
            let _ = self.capture_strip_anchor_if_in_strip();
            self.reading.strip_anims.clear();
        }
        self.view_mode = mode;
        if mode == ViewMode::Strip {
            self.restore_strip_scroll_for_current();
        }
        self.record_current_reading_state();
        self.sync_viewport_for_current();
        self.update_animation_timer();
        self.request_current_window();
        self.invalidate();
    }

    pub fn toggle_cover_alone(&mut self) {
        let next_cover = !self.config.view.double_page_cover_alone;
        self.config.view.double_page_cover_alone = next_cover;
        self.mark_config_dirty();
        if self.view_mode.is_double() {
            self.view_mode = self.view_mode.toggle_cover_alone();
            if let Some(src) = &self.source {
                self.current_index =
                    align_anchor_for_cover_toggle(self.view_mode, self.current_index, src.len());
            }
            self.sync_viewport_for_current();
            self.request_current_window();
        }
        self.record_current_reading_state();
        self.show_toast(if next_cover {
            "首頁封面獨立：已開啟"
        } else {
            "首頁封面獨立：已關閉"
        });
    }

    pub fn swap_double_sides(&mut self) {
        if !self.view_mode.is_double() {
            self.show_toast("目前非雙頁模式（按 2 或 3 切換雙頁）");
            return;
        }
        self.view_mode = self.view_mode.swap_double_sides();
        let is_rtl = matches!(self.view_mode, ViewMode::DoubleRtl { .. });
        self.config.view.double_page_rtl = is_rtl;
        self.mark_config_dirty();
        self.record_current_reading_state();
        self.sync_viewport_for_current();
        self.show_toast(if is_rtl {
            "已對調為日漫雙頁 (RTL 右→左)"
        } else {
            "已對調為雙頁檢視 (LTR 左→右)"
        });
    }

    pub fn nudge_single_page(&mut self, delta: i32) {
        let Some(src) = &self.source else {
            return;
        };
        let next = step_single_page(
            self.current_index,
            delta,
            src.len(),
            self.config.files.loop_navigation,
        );
        if next != self.current_index {
            self.reading.double_page_offset_active = !self.reading.double_page_offset_active;
            self.navigate_to(next, AlignOnOpen::Top);
            self.show_toast(if delta > 0 {
                "雙頁錯頁微調 +1 頁"
            } else {
                "雙頁錯頁微調 -1 頁"
            });
        }
    }

    pub fn toggle_slideshow(&mut self) {
        self.slideshow_active = !self.slideshow_active;
        unsafe {
            if self.slideshow_active {
                let _t = SetTimer(
                    Some(self.hwnd),
                    TIMER_SLIDESHOW,
                    self.config.files.slideshow_interval_ms,
                    None,
                );
                self.show_toast("已開始幻燈放映");
            } else {
                let _k = KillTimer(Some(self.hwnd), TIMER_SLIDESHOW);
                self.show_toast("已停止幻燈放映");
            }
        }
    }

    pub fn delete_current_to_recycle_bin(&mut self) {
        let Some(src) = &self.source else {
            return;
        };
        let Some(path) = src.fs_path_for_entry(self.current_index) else {
            self.show_toast("壓縮檔內圖片不可直接刪除");
            return;
        };
        let name = src
            .entries()
            .get(self.current_index)
            .map_or("此檔案", |e| e.display_name.as_str());
        if self.config.general.confirm_delete && !confirm_recycle_dialog(self.hwnd, name) {
            return;
        }

        let parent = path.parent().map(Path::to_path_buf);
        let prev_idx = self.current_index;
        match move_to_recycle_bin(&path) {
            Ok(()) => {
                self.show_toast("已安全移至資源回收筒");
                if let Some(dir) = parent {
                    self.open_path(&dir);
                    if let Some(s) = &self.source
                        && !s.is_empty()
                    {
                        self.navigate_to(prev_idx.min(s.len().saturating_sub(1)), AlignOnOpen::Top);
                    }
                }
            }
            Err(e) => self.show_toast(format!("移至資源回收筒失敗：{e}")),
        }
    }

    pub fn switch_adjacent_source(&mut self, delta: i32) {
        let Some(src) = &self.source else {
            self.show_toast("尚未開啟任何資料夾或壓縮檔");
            return;
        };
        if src.kind() == SourceKind::Memory {
            self.show_toast("剪貼簿影像沒有相鄰的資料夾或壓縮檔");
            return;
        }
        if src.kind() == SourceKind::FileList {
            self.show_toast("自訂瀏覽清單沒有相鄰的資料夾或壓縮檔");
            return;
        }
        let current = src.container_path().to_path_buf();
        let has_parent = current.parent().is_some_and(|p| !p.as_os_str().is_empty());
        if !has_parent {
            self.show_toast("目前項目沒有上層資料夾");
            return;
        }
        let Some(target) = find_adjacent_source(&current, delta, self.config.files.enable_archives)
        else {
            self.show_toast(if delta > 0 {
                "已經是最後一個資料夾／壓縮檔"
            } else {
                "已經是第一個資料夾／壓縮檔"
            });
            return;
        };
        let label = target
            .file_name()
            .and_then(|n| n.to_str())
            .map_or_else(|| target.display().to_string(), str::to_owned);
        self.open_path(&target);
        let prefix = if delta > 0 {
            "下一個資料夾／壓縮檔"
        } else {
            "上一個資料夾／壓縮檔"
        };
        self.show_toast(format!("{prefix}：{label}"));
    }

    fn reveal_current_in_explorer(&self) {
        let Some(src) = &self.source else {
            return;
        };
        let path = src
            .fs_path_for_entry(self.current_index)
            .unwrap_or_else(|| src.container_path().to_path_buf());
        reveal_in_explorer(&path);
    }
}
