//! BandiView-style Direct2D dark floating context menu with top quick-action icon bar,
//! right-aligned keyboard shortcut hints, active checkmarks, and hover flyout submenus.

use swiftview_core::config::{AppConfig, SortOrder};
use swiftview_core::viewport::ViewMode;

use crate::icons::{IconKind, draw_icon};
use crate::menu::MenuCommand;
use crate::widgets::{
    COLOR_ACCENT, COLOR_DIVIDER, COLOR_HOVER_BG, COLOR_MENU_BG, COLOR_PILL_BORDER, COLOR_TEXT,
    COLOR_TEXT_DISABLED, COLOR_TEXT_HOVER, COLOR_TEXT_MUTED, RectF, UiPainter, UiTextFormats,
};

const MENU_W_DIP: f32 = 286.0;
const SUB_W_DIP: f32 = 228.0;
const ICON_BAR_H_DIP: f32 = 44.0;
const ROW_H_DIP: f32 = 28.0;
const SEP_H_DIP: f32 = 9.0;
const ROW_INSET_X_DIP: f32 = 5.0;
const SUBMENU_OVERLAP_DIP: f32 = 2.0;
const AIM_APEX_BACKSET_DIP: f32 = 6.0;
const AIM_MARGIN_Y_DIP: f32 = 8.0;
const AIM_RETREAT_TOLERANCE_DIP: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmenuKind {
    Sort,
    ViewMode,
    Jump,
    Rotate,
    Zoom,
    ExifColor,
    PhotoFolders,
    Wallpaper,
}

#[derive(Debug, Clone)]
enum MenuRow {
    Separator,
    Action {
        label: &'static str,
        shortcut: &'static str,
        cmd: MenuCommand,
        enabled: bool,
        checked: bool,
    },
    Submenu {
        label: &'static str,
        shortcut: &'static str,
        kind: SubmenuKind,
    },
}

#[derive(Debug, Clone, Copy)]
struct IconBarItem {
    icon: IconKind,
    cmd: MenuCommand,
    enabled: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ContextMenuContext {
    pub has_image: bool,
    pub has_fs_file: bool,
    pub has_copy_folder: bool,
    pub has_gps: bool,
    pub prefer_raw_preview: bool,
    pub view_mode: ViewMode,
    pub cover_alone: bool,
    pub stretch_small_images: bool,
    pub zoom_locked: bool,
    pub hdr_active: bool,
    pub slideshow_active: bool,
    pub bookmarked: bool,
    pub show_exif: bool,
    pub show_checkerboard: bool,
    pub always_on_top: bool,
    pub sort_order: SortOrder,
}

struct OpenSubmenu {
    kind: SubmenuKind,
    rect: RectF,
    rows: Vec<(MenuRow, RectF)>,
    hovered: Option<usize>,
    parent_row_rect: RectF,
    on_right: bool,
    aim_origin: Option<(f32, f32)>,
}

impl OpenSubmenu {
    fn in_bridge(&self, main_rect: RectF, x_dip: f32, y_dip: f32) -> bool {
        let (min_x, max_x) = if self.on_right {
            (main_rect.right() - ROW_INSET_X_DIP, self.rect.x)
        } else {
            (self.rect.right(), main_rect.x + ROW_INSET_X_DIP)
        };
        if min_x > max_x {
            return false;
        }
        let min_y = self.rect.y.min(self.parent_row_rect.y);
        let max_y = self.rect.bottom().max(self.parent_row_rect.bottom());
        x_dip >= min_x && x_dip <= max_x && y_dip >= min_y && y_dip <= max_y
    }

    fn in_aim_triangle(&self, x_dip: f32, y_dip: f32) -> bool {
        let Some((origin_x, origin_y)) = self.aim_origin else {
            return false;
        };
        let (near_x, apex_x, within_x) = if self.on_right {
            let near = self.rect.x;
            let apex = origin_x - AIM_APEX_BACKSET_DIP;
            let ok = x_dip >= origin_x - AIM_RETREAT_TOLERANCE_DIP && x_dip <= near;
            (near, apex, ok)
        } else {
            let near = self.rect.right();
            let apex = origin_x + AIM_APEX_BACKSET_DIP;
            let ok = x_dip <= origin_x + AIM_RETREAT_TOLERANCE_DIP && x_dip >= near;
            (near, apex, ok)
        };
        if !within_x {
            return false;
        }
        let span_x = near_x - apex_x;
        if span_x.abs() <= f32::EPSILON {
            return false;
        }
        let t = (x_dip - apex_x) / span_x;
        if !(0.0..=1.0).contains(&t) {
            return false;
        }
        let top_y = self.rect.y - AIM_MARGIN_Y_DIP;
        let bot_y = self.rect.bottom() + AIM_MARGIN_Y_DIP;
        let min_y = origin_y + (top_y - origin_y) * t;
        let max_y = origin_y + (bot_y - origin_y) * t;
        y_dip >= min_y && y_dip <= max_y
    }
}

/// Active floating Direct2D dark context menu state.
pub struct DarkContextMenu {
    pub anchor_dip: (f32, f32),
    pub rect: RectF,
    icons: Vec<(IconBarItem, RectF)>,
    rows: Vec<(MenuRow, RectF)>,
    hovered_icon: Option<usize>,
    hovered_row: Option<usize>,
    submenu: Option<OpenSubmenu>,
    ctx: ContextMenuContext,
}

type HoverSnapshot = (
    Option<usize>,
    Option<usize>,
    Option<(SubmenuKind, Option<usize>)>,
);

impl DarkContextMenu {
    #[must_use]
    pub fn open(
        anchor_dip: (f32, f32),
        win_w_dip: f32,
        win_h_dip: f32,
        ctx: ContextMenuContext,
        _cfg: &AppConfig,
    ) -> Self {
        let icon_specs = build_icon_bar_specs(ctx);
        let row_specs = build_main_rows(ctx);
        let body_h: f32 = row_specs.iter().map(row_height).sum();
        let total_h = ICON_BAR_H_DIP + 1.0 + body_h + 10.0;

        let x = anchor_dip
            .0
            .min((win_w_dip - MENU_W_DIP - 8.0).max(6.0))
            .max(6.0);
        let y = anchor_dip
            .1
            .min((win_h_dip - total_h - 8.0).max(6.0))
            .max(6.0);
        let rect = RectF::new(x, y, MENU_W_DIP, total_h);

        let btn_w = (MENU_W_DIP - 16.0) / icon_specs.len() as f32;
        let icons = icon_specs
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                (
                    item,
                    RectF::new(
                        x + 8.0 + i as f32 * btn_w,
                        y + 4.0,
                        btn_w,
                        ICON_BAR_H_DIP - 8.0,
                    ),
                )
            })
            .collect();

        let rows = layout_menu_rows(
            row_specs,
            x + ROW_INSET_X_DIP,
            y + ICON_BAR_H_DIP + 5.0,
            MENU_W_DIP - ROW_INSET_X_DIP * 2.0,
        );
        Self {
            anchor_dip,
            rect,
            icons,
            rows,
            hovered_icon: None,
            hovered_row: None,
            submenu: None,
            ctx,
        }
    }

    #[must_use]
    pub fn contains(&self, x_dip: f32, y_dip: f32) -> bool {
        self.rect.contains(x_dip, y_dip)
            || self
                .submenu
                .as_ref()
                .is_some_and(|sub| sub.rect.contains(x_dip, y_dip))
    }

    /// Updates hover state and flyout submenu. Returns `true` when repaint is needed.
    pub fn on_mouse_move(&mut self, x_dip: f32, y_dip: f32, win_w: f32, win_h: f32) -> bool {
        let prev = self.hover_snapshot();
        self.update_hover(x_dip, y_dip, win_w, win_h);
        prev != self.hover_snapshot()
    }

    fn hover_snapshot(&self) -> HoverSnapshot {
        (
            self.hovered_icon,
            self.hovered_row,
            self.submenu.as_ref().map(|sub| (sub.kind, sub.hovered)),
        )
    }

    fn update_hover(&mut self, x_dip: f32, y_dip: f32, win_w: f32, win_h: f32) {
        if let Some(sub) = &mut self.submenu
            && sub.rect.contains(x_dip, y_dip)
        {
            // Arriving inside the flyout ends the diagonal corridor so moving back out
            // onto an unrelated main row dismisses the submenu promptly.
            sub.aim_origin = None;
            sub.hovered = hit_test_rows(&sub.rows, x_dip, y_dip);
            self.hovered_icon = None;
            self.hovered_row = None;
            return;
        }

        if let Some(sub) = &mut self.submenu {
            sub.hovered = None;
        }

        let icon_hit = self
            .icons
            .iter()
            .position(|(_, rc)| rc.contains(x_dip, y_dip));
        if icon_hit.is_some() {
            self.hovered_icon = icon_hit;
            self.hovered_row = None;
            self.submenu = None;
            return;
        }
        self.hovered_icon = None;

        let row_hit = hit_test_rows(&self.rows, x_dip, y_dip);
        if self.refresh_active_parent_hover(row_hit, x_dip, y_dip) {
            return;
        }
        if self.is_protected_by_submenu_corridor(x_dip, y_dip) {
            self.hovered_row = None;
            return;
        }

        self.hovered_row = row_hit;
        if let Some(idx) = row_hit {
            if let Some((MenuRow::Submenu { kind, .. }, row_rc)) = self.rows.get(idx) {
                let (kind, row_rc) = (*kind, *row_rc);
                self.open_flyout(kind, row_rc, (x_dip, y_dip), win_w, win_h);
            } else {
                self.submenu = None;
            }
            return;
        }

        if !self.rect.contains(x_dip, y_dip) {
            self.submenu = None;
        }
    }

    fn refresh_active_parent_hover(
        &mut self,
        row_hit: Option<usize>,
        x_dip: f32,
        y_dip: f32,
    ) -> bool {
        let Some(idx) = row_hit else {
            return false;
        };
        let Some((MenuRow::Submenu { kind, .. }, _)) = self.rows.get(idx) else {
            return false;
        };
        let Some(sub) = &mut self.submenu else {
            return false;
        };
        if sub.kind != *kind {
            return false;
        }
        self.hovered_row = Some(idx);
        sub.aim_origin = Some((x_dip, y_dip));
        true
    }

    fn is_protected_by_submenu_corridor(&self, x_dip: f32, y_dip: f32) -> bool {
        self.submenu.as_ref().is_some_and(|sub| {
            sub.in_bridge(self.rect, x_dip, y_dip) || sub.in_aim_triangle(x_dip, y_dip)
        })
    }

    /// Resolves a click. Returns `Some(cmd)` if an enabled item was clicked.
    #[must_use]
    pub fn on_click(&self, x_dip: f32, y_dip: f32) -> Option<MenuCommand> {
        if let Some(sub) = &self.submenu
            && sub.rect.contains(x_dip, y_dip)
        {
            return click_rows(&sub.rows, x_dip, y_dip);
        }

        for (item, rc) in &self.icons {
            if item.enabled && rc.contains(x_dip, y_dip) {
                return Some(item.cmd);
            }
        }
        click_rows(&self.rows, x_dip, y_dip)
    }

    pub fn draw(&self, p: &UiPainter<'_>, fmts: &UiTextFormats) {
        draw_panel(p, self.rect);
        // Top icon action bar
        for (i, (item, rc)) in self.icons.iter().enumerate() {
            let hovered = self.hovered_icon == Some(i) && item.enabled;
            if hovered {
                p.fill_rounded(*rc, 6.0, COLOR_HOVER_BG);
            }
            let color = if !item.enabled {
                COLOR_TEXT_DISABLED
            } else if hovered {
                COLOR_TEXT_HOVER
            } else {
                COLOR_TEXT
            };
            draw_icon(p, *rc, item.icon, 17.0, color);
        }
        let div_y = self.rect.y + ICON_BAR_H_DIP;
        p.draw_line(
            self.rect.x + 8.0,
            div_y,
            self.rect.right() - 8.0,
            div_y,
            1.0,
            COLOR_DIVIDER,
        );

        let open_kind = self.submenu.as_ref().map(|sub| sub.kind);
        draw_rows(p, fmts, &self.rows, self.hovered_row, open_kind);

        if let Some(sub) = &self.submenu {
            draw_panel(p, sub.rect);
            draw_rows(p, fmts, &sub.rows, sub.hovered, None);
        }
    }

    fn open_flyout(
        &mut self,
        kind: SubmenuKind,
        parent_row_rect: RectF,
        cursor_dip: (f32, f32),
        win_w: f32,
        win_h: f32,
    ) {
        let specs = build_submenu_rows(kind, self.ctx);
        let h: f32 = specs.iter().map(row_height).sum::<f32>() + 10.0;
        let on_right = self.rect.right() + SUB_W_DIP + 6.0 <= win_w;
        let x = if on_right {
            self.rect.right() - SUBMENU_OVERLAP_DIP
        } else {
            (self.rect.x - SUB_W_DIP + SUBMENU_OVERLAP_DIP).max(6.0)
        };
        let y = (parent_row_rect.y - 4.0)
            .min((win_h - h - 8.0).max(6.0))
            .max(6.0);
        let rows = layout_menu_rows(
            specs,
            x + ROW_INSET_X_DIP,
            y + 5.0,
            SUB_W_DIP - ROW_INSET_X_DIP * 2.0,
        );
        self.submenu = Some(OpenSubmenu {
            kind,
            rect: RectF::new(x, y, SUB_W_DIP, h),
            rows,
            hovered: None,
            parent_row_rect,
            on_right,
            aim_origin: Some(cursor_dip),
        });
    }
}

fn row_height(row: &MenuRow) -> f32 {
    if matches!(row, MenuRow::Separator) {
        SEP_H_DIP
    } else {
        ROW_H_DIP
    }
}

fn hit_test_rows(rows: &[(MenuRow, RectF)], x_dip: f32, y_dip: f32) -> Option<usize> {
    rows.iter()
        .position(|(r, rc)| !matches!(r, MenuRow::Separator) && rc.contains(x_dip, y_dip))
}

fn click_rows(rows: &[(MenuRow, RectF)], x_dip: f32, y_dip: f32) -> Option<MenuCommand> {
    for (row, rc) in rows {
        if let MenuRow::Action {
            cmd, enabled: true, ..
        } = row
            && rc.contains(x_dip, y_dip)
        {
            return Some(*cmd);
        }
    }
    None
}

fn draw_panel(p: &UiPainter<'_>, r: RectF) {
    p.fill_rounded(r, 8.0, COLOR_MENU_BG);
    p.stroke_rounded(r, 8.0, 1.0, COLOR_PILL_BORDER);
}

fn build_icon_bar_specs(ctx: ContextMenuContext) -> [IconBarItem; 7] {
    [
        IconBarItem {
            icon: IconKind::OpenImage,
            cmd: MenuCommand::OpenFile,
            enabled: true,
        },
        IconBarItem {
            icon: IconKind::OpenFolder,
            cmd: MenuCommand::OpenFolder,
            enabled: true,
        },
        IconBarItem {
            icon: IconKind::Trash,
            cmd: MenuCommand::MoveToRecycleBin,
            enabled: ctx.has_fs_file,
        },
        IconBarItem {
            icon: IconKind::Info,
            cmd: MenuCommand::ToggleExif,
            enabled: ctx.has_image,
        },
        IconBarItem {
            icon: IconKind::ThumbList,
            cmd: MenuCommand::ToggleThumbs,
            enabled: ctx.has_image,
        },
        IconBarItem {
            icon: IconKind::Explorer,
            cmd: MenuCommand::RevealInExplorer,
            enabled: ctx.has_image,
        },
        IconBarItem {
            icon: IconKind::SettingsGear,
            cmd: MenuCommand::OpenSettings,
            enabled: true,
        },
    ]
}

fn layout_menu_rows(specs: Vec<MenuRow>, x: f32, start_y: f32, w: f32) -> Vec<(MenuRow, RectF)> {
    let mut rows = Vec::with_capacity(specs.len());
    let mut cy = start_y;
    for row in specs {
        let h = row_height(&row);
        rows.push((row, RectF::new(x, cy, w, h)));
        cy += h;
    }
    rows
}

fn action_row(
    label: &'static str,
    shortcut: &'static str,
    cmd: MenuCommand,
    enabled: bool,
    checked: bool,
) -> MenuRow {
    MenuRow::Action {
        label,
        shortcut,
        cmd,
        enabled,
        checked,
    }
}

fn sub_row(label: &'static str, shortcut: &'static str, kind: SubmenuKind) -> MenuRow {
    MenuRow::Submenu {
        label,
        shortcut,
        kind,
    }
}

fn draw_rows(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    rows: &[(MenuRow, RectF)],
    hovered_idx: Option<usize>,
    open_sub: Option<SubmenuKind>,
) {
    for (idx, (row, rc)) in rows.iter().enumerate() {
        draw_single_row(p, fmts, row, *rc, hovered_idx == Some(idx), open_sub);
    }
}

fn draw_single_row(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    row: &MenuRow,
    rc: RectF,
    is_hover: bool,
    open_sub: Option<SubmenuKind>,
) {
    match row {
        MenuRow::Separator => {
            let y = rc.y + rc.h * 0.5;
            p.draw_line(rc.x + 6.0, y, rc.right() - 6.0, y, 1.0, COLOR_DIVIDER);
        }
        MenuRow::Action { .. } => draw_action_row(p, fmts, row, rc, is_hover),
        MenuRow::Submenu {
            label,
            shortcut,
            kind,
        } => draw_submenu_row(
            p,
            fmts,
            rc,
            label,
            shortcut,
            is_hover || open_sub == Some(*kind),
        ),
    }
}

fn draw_action_row(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    row: &MenuRow,
    rc: RectF,
    is_hover: bool,
) {
    let MenuRow::Action {
        label,
        shortcut,
        enabled,
        checked,
        ..
    } = row
    else {
        return;
    };
    let hovered = is_hover && *enabled;
    if hovered {
        p.fill_rounded(rc, 5.0, COLOR_HOVER_BG);
    }
    let fg = if !*enabled {
        COLOR_TEXT_DISABLED
    } else if hovered {
        COLOR_TEXT_HOVER
    } else {
        COLOR_TEXT
    };
    if *checked {
        let check_rc = RectF::new(rc.x + 4.0, rc.y, 18.0, rc.h);
        p.draw_text("✓", check_rc, &fmts.small_center, COLOR_ACCENT);
    }
    let label_rc = RectF::new(rc.x + 24.0, rc.y, rc.w - 92.0, rc.h);
    p.draw_text(label, label_rc, &fmts.normal_left, fg);
    if !shortcut.is_empty() {
        let sc = if *enabled {
            COLOR_TEXT_MUTED
        } else {
            COLOR_TEXT_DISABLED
        };
        let sc_rc = RectF::new(rc.right() - 88.0, rc.y, 80.0, rc.h);
        p.draw_text(shortcut, sc_rc, &fmts.right_small, sc);
    }
}

fn draw_submenu_row(
    p: &UiPainter<'_>,
    fmts: &UiTextFormats,
    rc: RectF,
    label: &str,
    shortcut: &str,
    hovered: bool,
) {
    if hovered {
        p.fill_rounded(rc, 5.0, COLOR_HOVER_BG);
    }
    let fg = if hovered {
        COLOR_TEXT_HOVER
    } else {
        COLOR_TEXT
    };
    let label_rc = RectF::new(rc.x + 24.0, rc.y, rc.w - 96.0, rc.h);
    p.draw_text(label, label_rc, &fmts.normal_left, fg);
    if !shortcut.is_empty() {
        let sc_rc = RectF::new(rc.right() - 96.0, rc.y, 72.0, rc.h);
        p.draw_text(shortcut, sc_rc, &fmts.right_small, COLOR_TEXT_MUTED);
    }
    let chev_rc = RectF::new(rc.right() - 20.0, rc.y, 16.0, rc.h);
    p.draw_text("›", chev_rc, &fmts.normal_center, COLOR_TEXT_MUTED);
}

fn build_main_rows(ctx: ContextMenuContext) -> Vec<MenuRow> {
    let mut rows = build_main_view_rows(ctx);
    rows.push(MenuRow::Separator);
    rows.extend(build_main_file_rows(ctx));
    rows.push(MenuRow::Separator);
    rows.push(action_row(
        "最上層顯示",
        "Ctrl+A",
        MenuCommand::ToggleAlwaysOnTop,
        true,
        ctx.always_on_top,
    ));
    rows.push(action_row(
        "偏好設定...",
        "F5",
        MenuCommand::OpenSettings,
        true,
        false,
    ));
    rows.push(action_row(
        "結束 SwiftView",
        "X",
        MenuCommand::ExitApp,
        true,
        false,
    ));
    rows
}

fn build_main_view_rows(ctx: ContextMenuContext) -> Vec<MenuRow> {
    let bm_label = if ctx.bookmarked {
        "移除目前書籤"
    } else {
        "加入書籤"
    };
    vec![
        sub_row("排序方式", "Alt+S", SubmenuKind::Sort),
        sub_row("檢視模式", "1-5", SubmenuKind::ViewMode),
        sub_row("快速跳頁", "Ctrl+R", SubmenuKind::Jump),
        sub_row("旋轉與翻轉", "", SubmenuKind::Rotate),
        sub_row("縮放...", "Alt+Z", SubmenuKind::Zoom),
        action_row(
            "HDR 輸出",
            "Alt+H",
            MenuCommand::ToggleHdr,
            true,
            ctx.hdr_active,
        ),
        action_row(
            "幻燈片放映",
            "Alt+W",
            MenuCommand::ToggleSlideshow,
            ctx.has_image,
            ctx.slideshow_active,
        ),
        action_row(
            bm_label,
            "Alt+B",
            MenuCommand::ToggleBookmark,
            ctx.has_image,
            ctx.bookmarked,
        ),
        action_row(
            "檔案 / EXIF 資訊",
            "Tab",
            MenuCommand::ToggleExif,
            ctx.has_image,
            ctx.show_exif,
        ),
        sub_row("EXIF / GPS / 色彩管理", "Alt+I", SubmenuKind::ExifColor),
    ]
}

fn build_main_file_rows(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row(
            "按目前畫面另存...",
            "Ctrl+Alt+S",
            MenuCommand::SaveDisplayAs,
            ctx.has_image,
            false,
        ),
        action_row(
            "複製原圖至剪貼簿",
            "Ctrl+C",
            MenuCommand::CopyImage,
            ctx.has_image,
            false,
        ),
        action_row(
            "複製目前顯示畫面",
            "Ctrl+Shift+Alt+C",
            MenuCommand::CopyDisplayedView,
            ctx.has_image,
            false,
        ),
        action_row(
            "從剪貼簿貼上",
            "Ctrl+V",
            MenuCommand::PasteImage,
            true,
            false,
        ),
        action_row(
            "複製檔案路徑",
            "Ctrl+Shift+C",
            MenuCommand::CopyPath,
            ctx.has_image,
            false,
        ),
        action_row(
            "在檔案總管中顯示",
            "Ctrl+Enter",
            MenuCommand::RevealInExplorer,
            ctx.has_image,
            false,
        ),
        action_row(
            "使用外部程式開啟",
            "Ctrl+E",
            MenuCommand::OpenExternal,
            ctx.has_fs_file,
            false,
        ),
        sub_row("複製／移動至相片資料夾", "Ins", SubmenuKind::PhotoFolders),
        sub_row("設定為桌面背景", "", SubmenuKind::Wallpaper),
    ]
}

fn build_submenu_rows(kind: SubmenuKind, ctx: ContextMenuContext) -> Vec<MenuRow> {
    match kind {
        SubmenuKind::Sort => build_sort_submenu(ctx),
        SubmenuKind::ViewMode => build_view_submenu(ctx),
        SubmenuKind::Jump => build_jump_submenu(ctx),
        SubmenuKind::Rotate => build_rotate_submenu(ctx),
        SubmenuKind::Zoom => build_zoom_submenu(ctx),
        SubmenuKind::ExifColor => build_exif_color_submenu(ctx),
        SubmenuKind::PhotoFolders => build_photo_folders_submenu(ctx),
        SubmenuKind::Wallpaper => build_wallpaper_submenu(ctx),
    }
}

fn build_exif_color_submenu(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row(
            "複製 EXIF / 檔案資訊",
            "Ctrl+Shift+E",
            MenuCommand::CopyExifInfo,
            ctx.has_image,
            false,
        ),
        action_row(
            "在 Google Maps 開啟 GPS",
            "",
            MenuCommand::OpenGpsInMaps,
            ctx.has_gps,
            false,
        ),
        MenuRow::Separator,
        action_row(
            "切換多螢幕 ICC 色彩模式",
            "Alt+I",
            MenuCommand::CycleColorMode,
            true,
            false,
        ),
        action_row(
            "RAW 內嵌預覽極速開啟",
            "Alt+D",
            MenuCommand::ToggleRawPreview,
            true,
            ctx.prefer_raw_preview,
        ),
    ]
}

fn build_photo_folders_submenu(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row(
            "相片資料夾 1",
            "Ins",
            MenuCommand::PhotoSlot1,
            ctx.has_image,
            false,
        ),
        action_row(
            "相片資料夾 2",
            "Ctrl+Shift+2",
            MenuCommand::PhotoSlot2,
            ctx.has_image,
            false,
        ),
        action_row(
            "相片資料夾 3",
            "Ctrl+Shift+3",
            MenuCommand::PhotoSlot3,
            ctx.has_image,
            false,
        ),
        action_row(
            "相片資料夾 4",
            "Ctrl+Shift+4",
            MenuCommand::PhotoSlot4,
            ctx.has_image,
            false,
        ),
        MenuRow::Separator,
        action_row(
            "管理相片資料夾...",
            "F5",
            MenuCommand::OpenSettings,
            true,
            false,
        ),
    ]
}

fn build_wallpaper_submenu(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row(
            "設為目前螢幕桌布 (含 ICC)",
            "",
            MenuCommand::SetWallpaperCurrent,
            ctx.has_image,
            false,
        ),
        action_row(
            "設為所有螢幕桌布 (含 ICC)",
            "",
            MenuCommand::SetWallpaperAll,
            ctx.has_image,
            false,
        ),
    ]
}

fn build_jump_submenu(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row(
            "前進 10 頁",
            "Shift+PgDn",
            MenuCommand::JumpNext10,
            ctx.has_image,
            false,
        ),
        action_row(
            "後退 10 頁",
            "Shift+PgUp",
            MenuCommand::JumpPrev10,
            ctx.has_image,
            false,
        ),
        action_row(
            "前進 100 頁",
            "Ctrl+PgDn",
            MenuCommand::JumpNext100,
            ctx.has_image,
            false,
        ),
        action_row(
            "後退 100 頁",
            "Ctrl+PgUp",
            MenuCommand::JumpPrev100,
            ctx.has_image,
            false,
        ),
        MenuRow::Separator,
        action_row(
            "隨機跳頁",
            "Ctrl+R",
            MenuCommand::JumpRandom,
            ctx.has_image,
            false,
        ),
    ]
}

fn build_sort_submenu(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row(
            "依名稱自然排序",
            "",
            MenuCommand::SortNatural,
            true,
            ctx.sort_order == SortOrder::NaturalName,
        ),
        action_row(
            "依名稱降序 (Z→A)",
            "",
            MenuCommand::SortNameDesc,
            true,
            ctx.sort_order == SortOrder::NameDesc,
        ),
        action_row(
            "依修改日期（新→舊）",
            "",
            MenuCommand::SortModifiedDesc,
            true,
            ctx.sort_order == SortOrder::ModifiedDesc,
        ),
        action_row(
            "依檔案大小（大→小）",
            "",
            MenuCommand::SortSizeDesc,
            true,
            ctx.sort_order == SortOrder::SizeDesc,
        ),
    ]
}

fn build_view_submenu(ctx: ContextMenuContext) -> Vec<MenuRow> {
    let mut rows = vec![
        action_row(
            "單頁檢視",
            "1",
            MenuCommand::ViewSingle,
            true,
            matches!(ctx.view_mode, ViewMode::Single),
        ),
        action_row(
            "日漫雙頁 (RTL)",
            "2",
            MenuCommand::ViewDoubleRtl,
            true,
            matches!(ctx.view_mode, ViewMode::DoubleRtl { .. }),
        ),
        action_row(
            "雙頁檢視 (LTR)",
            "3",
            MenuCommand::ViewDoubleLtr,
            true,
            matches!(ctx.view_mode, ViewMode::DoubleLtr { .. }),
        ),
        action_row(
            "條漫連續捲動",
            "5",
            MenuCommand::ViewStrip,
            true,
            matches!(ctx.view_mode, ViewMode::Strip),
        ),
    ];
    rows.extend(build_view_extra_rows(ctx));
    rows
}

fn build_view_extra_rows(ctx: ContextMenuContext) -> Vec<MenuRow> {
    let is_double = ctx.view_mode.is_double();
    vec![
        MenuRow::Separator,
        action_row(
            "首頁封面獨立",
            "C",
            MenuCommand::ViewToggleCoverAlone,
            true,
            ctx.cover_alone,
        ),
        action_row(
            "左右頁對調",
            "S",
            MenuCommand::ViewSwapDoubleSides,
            is_double,
            false,
        ),
        action_row(
            "錯頁微調 +1 頁",
            "Shift+Space",
            MenuCommand::ViewOffsetNextPage,
            ctx.has_image && is_double,
            false,
        ),
        action_row(
            "錯頁微調 -1 頁",
            "Shift+Bksp",
            MenuCommand::ViewOffsetPrevPage,
            ctx.has_image && is_double,
            false,
        ),
        MenuRow::Separator,
        action_row(
            "透明棋盤格背景",
            "",
            MenuCommand::ToggleCheckerboard,
            true,
            ctx.show_checkerboard,
        ),
    ]
}

fn build_rotate_submenu(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row(
            "順時針旋轉 90°",
            "R",
            MenuCommand::RotateCw,
            ctx.has_image,
            false,
        ),
        action_row(
            "逆時針旋轉 90°",
            "Shift+R",
            MenuCommand::RotateCcw,
            ctx.has_image,
            false,
        ),
        action_row(
            "旋轉 180°",
            "",
            MenuCommand::Rotate180,
            ctx.has_image,
            false,
        ),
        MenuRow::Separator,
        action_row("水平翻轉", "H", MenuCommand::FlipH, ctx.has_image, false),
        action_row("垂直翻轉", "V", MenuCommand::FlipV, ctx.has_image, false),
        action_row(
            "重設旋轉與翻轉",
            "",
            MenuCommand::ResetTransform,
            ctx.has_image,
            false,
        ),
    ]
}

fn build_zoom_submenu(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row("符合視窗", "*", MenuCommand::ZoomFitWindow, true, false),
        action_row("符合寬度", "", MenuCommand::ZoomFitWidth, true, false),
        action_row("符合高度", "", MenuCommand::ZoomFitHeight, true, false),
        action_row("100% 原圖", "0", MenuCommand::ZoomOriginal100, true, false),
        MenuRow::Separator,
        action_row(
            "拉伸小圖",
            "",
            MenuCommand::ZoomToggleStretchSmall,
            true,
            ctx.stretch_small_images,
        ),
        action_row(
            "鎖定目前縮放",
            "L",
            MenuCommand::ZoomToggleLock,
            true,
            ctx.zoom_locked,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx() -> ContextMenuContext {
        ContextMenuContext {
            has_image: true,
            has_fs_file: true,
            has_copy_folder: true,
            has_gps: false,
            prefer_raw_preview: true,
            view_mode: ViewMode::Single,
            cover_alone: true,
            stretch_small_images: false,
            zoom_locked: false,
            hdr_active: false,
            slideshow_active: false,
            bookmarked: false,
            show_exif: false,
            show_checkerboard: true,
            always_on_top: false,
            sort_order: SortOrder::NaturalName,
        }
    }

    fn rect_center(r: RectF) -> (f32, f32) {
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    fn find_submenu_row_rect(menu: &DarkContextMenu, target: SubmenuKind) -> RectF {
        menu.rows
            .iter()
            .find_map(|(row, rc)| match row {
                MenuRow::Submenu { kind, .. } if *kind == target => Some(*rc),
                _ => None,
            })
            .expect("submenu row must exist")
    }

    fn find_main_action_rect(menu: &DarkContextMenu, target: MenuCommand) -> RectF {
        menu.rows
            .iter()
            .find_map(|(row, rc)| match row {
                MenuRow::Action { cmd, .. } if *cmd == target => Some(*rc),
                _ => None,
            })
            .expect("main action row must exist")
    }

    fn find_sub_action_rect(menu: &DarkContextMenu, target: MenuCommand) -> RectF {
        let sub = menu.submenu.as_ref().expect("submenu must be open");
        sub.rows
            .iter()
            .find_map(|(row, rc)| match row {
                MenuRow::Action { cmd, .. } if *cmd == target => Some(*rc),
                _ => None,
            })
            .expect("submenu action row must exist")
    }

    #[test]
    fn horizontal_crossing_right_padding_keeps_submenu_open_and_clicks_fit_window() {
        let (win_w, win_h) = (1280.0, 800.0);
        let cfg = AppConfig::default();
        let mut menu = DarkContextMenu::open((100.0, 60.0), win_w, win_h, test_ctx(), &cfg);
        let zoom_rc = find_submenu_row_rect(&menu, SubmenuKind::Zoom);
        let start_y = zoom_rc.y + zoom_rc.h * 0.5;

        menu.on_mouse_move(zoom_rc.x + 40.0, start_y, win_w, win_h);
        let sub = menu.submenu.as_ref().expect("zoom submenu should open");
        assert_eq!(sub.kind, SubmenuKind::Zoom);
        assert!(sub.on_right, "submenu should open on the right");

        let fit_rc = find_sub_action_rect(&menu, MenuCommand::ZoomFitWindow);
        let (target_x, target_y) = rect_center(fit_rc);
        let start_x = (zoom_rc.right() - 20.0).floor() as i32;
        let end_x = target_x.ceil() as i32;

        for x in start_x..=end_x {
            menu.on_mouse_move(x as f32, start_y, win_w, win_h);
            assert_eq!(
                menu.submenu.as_ref().map(|s| s.kind),
                Some(SubmenuKind::Zoom),
                "submenu closed unexpectedly at x={x} while crossing right padding"
            );
        }

        menu.on_mouse_move(target_x, target_y, win_w, win_h);
        assert_eq!(
            menu.on_click(target_x, target_y),
            Some(MenuCommand::ZoomFitWindow)
        );
    }

    #[test]
    fn horizontal_crossing_left_padding_keeps_submenu_open_and_clicks_fit_window() {
        let (win_w, win_h) = (1280.0, 800.0);
        let cfg = AppConfig::default();
        let mut menu = DarkContextMenu::open((1100.0, 60.0), win_w, win_h, test_ctx(), &cfg);
        let zoom_rc = find_submenu_row_rect(&menu, SubmenuKind::Zoom);
        let start_y = zoom_rc.y + zoom_rc.h * 0.5;

        menu.on_mouse_move(zoom_rc.x + 40.0, start_y, win_w, win_h);
        let sub = menu.submenu.as_ref().expect("zoom submenu should open");
        assert_eq!(sub.kind, SubmenuKind::Zoom);
        assert!(
            !sub.on_right,
            "submenu should open on the left near right edge"
        );

        let fit_rc = find_sub_action_rect(&menu, MenuCommand::ZoomFitWindow);
        let (target_x, target_y) = rect_center(fit_rc);
        let start_x = (zoom_rc.x + 20.0).ceil() as i32;
        let end_x = target_x.floor() as i32;

        for x in (end_x..=start_x).rev() {
            menu.on_mouse_move(x as f32, start_y, win_w, win_h);
            assert_eq!(
                menu.submenu.as_ref().map(|s| s.kind),
                Some(SubmenuKind::Zoom),
                "submenu closed unexpectedly at x={x} while crossing left padding"
            );
        }

        menu.on_mouse_move(target_x, target_y, win_w, win_h);
        assert_eq!(
            menu.on_click(target_x, target_y),
            Some(MenuCommand::ZoomFitWindow)
        );
    }

    #[test]
    fn diagonal_aim_triangle_protects_submenu_across_hdr_row() {
        let (win_w, win_h) = (1280.0, 800.0);
        let cfg = AppConfig::default();
        let mut menu = DarkContextMenu::open((100.0, 60.0), win_w, win_h, test_ctx(), &cfg);
        let zoom_rc = find_submenu_row_rect(&menu, SubmenuKind::Zoom);
        let hdr_rc = find_main_action_rect(&menu, MenuCommand::ToggleHdr);

        let start = (zoom_rc.x + 60.0, zoom_rc.y + zoom_rc.h * 0.5);
        menu.on_mouse_move(start.0, start.1, win_w, win_h);
        let lock_rc = find_sub_action_rect(&menu, MenuCommand::ZoomToggleLock);
        let target = rect_center(lock_rc);

        let steps = 40;
        let mut crossed_hdr = false;
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let x = start.0 + (target.0 - start.0) * t;
            let y = start.1 + (target.1 - start.1) * t;
            if hdr_rc.contains(x, y) {
                crossed_hdr = true;
            }
            menu.on_mouse_move(x, y, win_w, win_h);
            assert_eq!(
                menu.submenu.as_ref().map(|s| s.kind),
                Some(SubmenuKind::Zoom),
                "submenu closed during diagonal move at step {step} ({x:.1}, {y:.1})"
            );
        }

        assert!(
            crossed_hdr,
            "test trajectory must pass over the adjacent HDR row"
        );
        assert_eq!(
            menu.on_click(target.0, target.1),
            Some(MenuCommand::ZoomToggleLock)
        );
    }

    #[test]
    fn diagonal_aim_triangle_works_for_left_flyout() {
        let (win_w, win_h) = (1280.0, 800.0);
        let cfg = AppConfig::default();
        let mut menu = DarkContextMenu::open((1100.0, 60.0), win_w, win_h, test_ctx(), &cfg);
        let zoom_rc = find_submenu_row_rect(&menu, SubmenuKind::Zoom);
        let hdr_rc = find_main_action_rect(&menu, MenuCommand::ToggleHdr);

        let start = (zoom_rc.right() - 60.0, zoom_rc.y + zoom_rc.h * 0.5);
        menu.on_mouse_move(start.0, start.1, win_w, win_h);
        let lock_rc = find_sub_action_rect(&menu, MenuCommand::ZoomToggleLock);
        let target = rect_center(lock_rc);

        let steps = 40;
        let mut crossed_hdr = false;
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let x = start.0 + (target.0 - start.0) * t;
            let y = start.1 + (target.1 - start.1) * t;
            if hdr_rc.contains(x, y) {
                crossed_hdr = true;
            }
            menu.on_mouse_move(x, y, win_w, win_h);
            assert_eq!(
                menu.submenu.as_ref().map(|s| s.kind),
                Some(SubmenuKind::Zoom),
                "left submenu closed during diagonal move at step {step} ({x:.1}, {y:.1})"
            );
        }

        assert!(crossed_hdr);
        assert_eq!(
            menu.on_click(target.0, target.1),
            Some(MenuCommand::ZoomToggleLock)
        );
    }

    #[test]
    fn moving_to_unrelated_row_or_icon_bar_closes_submenu() {
        let (win_w, win_h) = (1280.0, 800.0);
        let cfg = AppConfig::default();
        let mut menu = DarkContextMenu::open((100.0, 60.0), win_w, win_h, test_ctx(), &cfg);
        let zoom_rc = find_submenu_row_rect(&menu, SubmenuKind::Zoom);
        let settings_rc = find_main_action_rect(&menu, MenuCommand::OpenSettings);
        let hdr_rc = find_main_action_rect(&menu, MenuCommand::ToggleHdr);
        let zoom_center = rect_center(zoom_rc);

        // Open Zoom, then move down to unrelated "偏好設定..." row.
        menu.on_mouse_move(zoom_center.0, zoom_center.1, win_w, win_h);
        assert!(menu.submenu.is_some());
        let (sx, sy) = rect_center(settings_rc);
        menu.on_mouse_move(sx, sy, win_w, win_h);
        assert!(
            menu.submenu.is_none(),
            "submenu should close when hovering Preferences"
        );

        // Re-open Zoom, move straight down onto HDR (outside aim triangle).
        menu.on_mouse_move(zoom_center.0, zoom_center.1, win_w, win_h);
        assert!(menu.submenu.is_some());
        menu.on_mouse_move(zoom_center.0, hdr_rc.y + hdr_rc.h * 0.5, win_w, win_h);
        assert!(
            menu.submenu.is_none(),
            "moving straight down onto HDR should close submenu"
        );

        // Re-open Zoom, hover main menu blank padding: must stay open.
        menu.on_mouse_move(zoom_center.0, zoom_center.1, win_w, win_h);
        menu.on_mouse_move(menu.rect.x + 2.0, zoom_center.1, win_w, win_h);
        assert_eq!(
            menu.submenu.as_ref().map(|s| s.kind),
            Some(SubmenuKind::Zoom),
            "hovering menu padding must not close open submenu"
        );

        // Move into top icon bar: must close submenu.
        let icon_rc = menu.icons[0].1;
        let (ix, iy) = rect_center(icon_rc);
        menu.on_mouse_move(ix, iy, win_w, win_h);
        assert!(
            menu.submenu.is_none(),
            "hovering top icon bar should close submenu"
        );

        // Re-open Zoom, move completely outside main and submenu: must close submenu.
        menu.on_mouse_move(zoom_center.0, zoom_center.1, win_w, win_h);
        assert!(menu.submenu.is_some());
        menu.on_mouse_move(10.0, 10.0, win_w, win_h);
        assert!(
            menu.submenu.is_none(),
            "moving outside both menu panels should close submenu"
        );
    }

    #[test]
    fn returning_from_submenu_onto_other_main_row_closes_submenu() {
        let (win_w, win_h) = (1280.0, 800.0);
        let cfg = AppConfig::default();
        let mut menu = DarkContextMenu::open((100.0, 60.0), win_w, win_h, test_ctx(), &cfg);
        let zoom_rc = find_submenu_row_rect(&menu, SubmenuKind::Zoom);
        let exif_rc = find_main_action_rect(&menu, MenuCommand::ToggleExif);
        let zoom_start = (zoom_rc.x + 60.0, zoom_rc.y + zoom_rc.h * 0.5);

        menu.on_mouse_move(zoom_start.0, zoom_start.1, win_w, win_h);
        let lock_rc = find_sub_action_rect(&menu, MenuCommand::ZoomToggleLock);
        let (lx, ly) = rect_center(lock_rc);
        menu.on_mouse_move(lx, ly, win_w, win_h);
        assert!(menu.submenu.is_some());

        // Move back left out of the submenu onto an unrelated main row ("檔案 / EXIF 資訊").
        menu.on_mouse_move(
            exif_rc.right() - 20.0,
            exif_rc.y + exif_rc.h * 0.5,
            win_w,
            win_h,
        );
        assert!(
            menu.submenu.is_none(),
            "leaving submenu back onto another main row should close submenu"
        );
    }
}
