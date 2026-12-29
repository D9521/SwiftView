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
const SUB_W_DIP: f32 = 196.0;
const ICON_BAR_H_DIP: f32 = 44.0;
const ROW_H_DIP: f32 = 28.0;
const SEP_H_DIP: f32 = 9.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmenuKind {
    Sort,
    ViewMode,
    Rotate,
    Zoom,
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
    pub view_mode: ViewMode,
    pub zoom_locked: bool,
    pub hdr_active: bool,
    pub slideshow_active: bool,
    pub bookmarked: bool,
    pub show_exif: bool,
    pub always_on_top: bool,
    pub sort_order: SortOrder,
}

/// Active floating Direct2D dark context menu state.
pub struct DarkContextMenu {
    pub anchor_dip: (f32, f32),
    pub rect: RectF,
    icons: Vec<(IconBarItem, RectF)>,
    rows: Vec<(MenuRow, RectF)>,
    hovered_icon: Option<usize>,
    hovered_row: Option<usize>,
    open_submenu: Option<SubmenuKind>,
    sub_rect: Option<RectF>,
    sub_rows: Vec<(MenuRow, RectF)>,
    hovered_sub: Option<usize>,
    ctx: ContextMenuContext,
}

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
        let body_h: f32 = row_specs
            .iter()
            .map(|r| {
                if matches!(r, MenuRow::Separator) {
                    SEP_H_DIP
                } else {
                    ROW_H_DIP
                }
            })
            .sum();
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
            x + 5.0,
            y + ICON_BAR_H_DIP + 5.0,
            MENU_W_DIP - 10.0,
        );
        Self {
            anchor_dip,
            rect,
            icons,
            rows,
            hovered_icon: None,
            hovered_row: None,
            open_submenu: None,
            sub_rect: None,
            sub_rows: Vec::new(),
            hovered_sub: None,
            ctx,
        }
    }

    #[must_use]
    pub fn contains(&self, x_dip: f32, y_dip: f32) -> bool {
        self.rect.contains(x_dip, y_dip) || self.sub_rect.is_some_and(|r| r.contains(x_dip, y_dip))
    }

    /// Updates hover state and flyout submenu. Returns `true` when repaint is needed.
    pub fn on_mouse_move(&mut self, x_dip: f32, y_dip: f32, win_w: f32, win_h: f32) -> bool {
        let prev = (
            self.hovered_icon,
            self.hovered_row,
            self.hovered_sub,
            self.open_submenu,
        );

        if let Some(sr) = self.sub_rect
            && sr.contains(x_dip, y_dip)
        {
            self.hovered_sub = self
                .sub_rows
                .iter()
                .position(|(r, rc)| !matches!(r, MenuRow::Separator) && rc.contains(x_dip, y_dip));
            return prev
                != (
                    self.hovered_icon,
                    self.hovered_row,
                    self.hovered_sub,
                    self.open_submenu,
                );
        }

        self.hovered_sub = None;
        self.hovered_icon = self
            .icons
            .iter()
            .position(|(_, rc)| rc.contains(x_dip, y_dip));
        self.hovered_row = self
            .rows
            .iter()
            .position(|(r, rc)| !matches!(r, MenuRow::Separator) && rc.contains(x_dip, y_dip));

        if let Some(idx) = self.hovered_row
            && let Some((MenuRow::Submenu { kind, .. }, row_rc)) = self.rows.get(idx)
        {
            let kind = *kind;
            let row_y = row_rc.y;
            if self.open_submenu != Some(kind) {
                self.open_flyout(kind, row_y, win_w, win_h);
            }
        } else if self.rect.contains(x_dip, y_dip) {
            self.open_submenu = None;
            self.sub_rect = None;
            self.sub_rows.clear();
        }

        prev != (
            self.hovered_icon,
            self.hovered_row,
            self.hovered_sub,
            self.open_submenu,
        )
    }

    /// Resolves a click. Returns `Some(cmd)` if an enabled item was clicked.
    #[must_use]
    pub fn on_click(&self, x_dip: f32, y_dip: f32) -> Option<MenuCommand> {
        if let Some(sr) = self.sub_rect
            && sr.contains(x_dip, y_dip)
        {
            for (row, rc) in &self.sub_rows {
                if let MenuRow::Action {
                    cmd, enabled: true, ..
                } = row
                    && rc.contains(x_dip, y_dip)
                {
                    return Some(*cmd);
                }
            }
            return None;
        }

        for (item, rc) in &self.icons {
            if item.enabled && rc.contains(x_dip, y_dip) {
                return Some(item.cmd);
            }
        }
        for (row, rc) in &self.rows {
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

        draw_rows(p, fmts, &self.rows, self.hovered_row, self.open_submenu);

        if let Some(sr) = self.sub_rect {
            draw_panel(p, sr);
            draw_rows(p, fmts, &self.sub_rows, self.hovered_sub, None);
        }
    }

    fn open_flyout(&mut self, kind: SubmenuKind, row_y: f32, win_w: f32, win_h: f32) {
        let specs = build_submenu_rows(kind, self.ctx);
        let h: f32 = specs
            .iter()
            .map(|r| {
                if matches!(r, MenuRow::Separator) {
                    SEP_H_DIP
                } else {
                    ROW_H_DIP
                }
            })
            .sum::<f32>()
            + 10.0;
        let x = if self.rect.right() + SUB_W_DIP + 6.0 <= win_w {
            self.rect.right() - 2.0
        } else {
            (self.rect.x - SUB_W_DIP + 2.0).max(6.0)
        };
        let y = (row_y - 4.0).min((win_h - h - 8.0).max(6.0)).max(6.0);
        let mut cy = y + 5.0;
        let mut built = Vec::with_capacity(specs.len());
        for r in specs {
            let rh = if matches!(r, MenuRow::Separator) {
                SEP_H_DIP
            } else {
                ROW_H_DIP
            };
            built.push((r, RectF::new(x + 5.0, cy, SUB_W_DIP - 10.0, rh)));
            cy += rh;
        }
        self.open_submenu = Some(kind);
        self.sub_rect = Some(RectF::new(x, y, SUB_W_DIP, h));
        self.sub_rows = built;
        self.hovered_sub = None;
    }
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
        let h = if matches!(row, MenuRow::Separator) {
            SEP_H_DIP
        } else {
            ROW_H_DIP
        };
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
    ]
}

fn build_main_file_rows(ctx: ContextMenuContext) -> Vec<MenuRow> {
    vec![
        action_row(
            "複製影像至剪貼簿",
            "Ctrl+C",
            MenuCommand::CopyImage,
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
        action_row(
            "複製到圖片資料夾",
            "Ins",
            MenuCommand::QuickCopyFirst,
            ctx.has_image && ctx.has_copy_folder,
            false,
        ),
        action_row(
            "設定為桌面背景",
            "",
            MenuCommand::SetAsWallpaper,
            ctx.has_fs_file,
            false,
        ),
    ]
}

fn build_submenu_rows(kind: SubmenuKind, ctx: ContextMenuContext) -> Vec<MenuRow> {
    match kind {
        SubmenuKind::Sort => build_sort_submenu(ctx),
        SubmenuKind::ViewMode => build_view_submenu(ctx),
        SubmenuKind::Rotate => build_rotate_submenu(ctx),
        SubmenuKind::Zoom => build_zoom_submenu(ctx),
    }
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
    vec![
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
            "鎖定目前縮放",
            "L",
            MenuCommand::ZoomToggleLock,
            true,
            ctx.zoom_locked,
        ),
    ]
}
