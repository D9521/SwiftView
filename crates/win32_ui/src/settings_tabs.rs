//! Layout model and BandiView-style 10-tab F5 Settings content builders.
//!
//! # Horizontal Width Budget at Minimum Settings Window Width (`MIN_WIN_W_DIP = 820.0`)
//! - Window minimum dimensions: `820.0 × 580.0 dip` (default `920.0 × 640.0 dip`).
//! - Left sidebar: `SIDEBAR_W_DIP = 188.0` (`12` left + `164` button [`24` icon + `8` gap + `124` elided label + `8` right] + `12` right).
//! - Right pane total width: `820 - 188 = 632.0 dip`.
//! - Right pane padding + scrollbar gutter: `24` left + `18` right + `12` scrollbar = `54.0 dip`.
//! - Usable card width at minimum width: `632 - 54 = 578.0 dip`.
//!   - Toggle row (`h = 46`): `16` left pad + `488` elided label + `16` gap + `42` toggle (`y + 12`, symmetric `12/12` padding) + `16` right pad = `578.0 dip`.
//!   - Segment card (`h = 78`, `<= 5` segments): `16` left + `546` inner (`(546 - 4*6)/5 = 104.4` per button, elided) + `16` right = `578.0 dip`.
//!   - Two-column table (`關聯副檔名` / `鍵盤`): left table `410` + `14` gap + right action column `154` = `578.0 dip`.
//! - Fixed footer (`FOOTER_H_DIP = 58.0`):
//!   - Button height `34.0`, top/bottom padding `(58 - 34)/2 = 12.0 dip` (explicit vertical center, `>= 10dip`).
//!   - Left `重設` (`18..108`, `w=90`) + middle status hint (`124..w-140`, elided) + right `確定` (`w-122..w-18`, `w=104`).
//!   - Total horizontal occupancy = `18 + 90 + 16 + 104 + 18 = 246.0 dip << 820.0 dip`.

use swiftview_core::config::{
    AppConfig, DefaultViewPreset, DefaultZoomPreset, DoubleClickAction, EdgeTurnDebounce,
    MiddleClickAction, PillScale, SortOrder, WheelBehavior,
};

use crate::icons::IconKind;
use crate::widgets::RectF;

pub const MIN_SETTINGS_W_DIP: f32 = 820.0;
pub const MIN_SETTINGS_H_DIP: f32 = 580.0;
pub const DEFAULT_SETTINGS_W_DIP: f32 = 920.0;
pub const DEFAULT_SETTINGS_H_DIP: f32 = 640.0;

pub const SIDEBAR_W_DIP: f32 = 188.0;
pub const FOOTER_H_DIP: f32 = 58.0;
pub const CONTENT_PAD_LEFT_DIP: f32 = 24.0;
pub const CONTENT_PAD_RIGHT_DIP: f32 = 30.0;
pub const SCROLLBAR_W_DIP: f32 = 6.0;

const CARD_PAD_X: f32 = 16.0;
const TOGGLE_ROW_H: f32 = 46.0;
const TOGGLE_W: f32 = 42.0;
const TOGGLE_H: f32 = 22.0;
const CARD_GAP: f32 = 14.0;
const FOOTER_BTN_H: f32 = 34.0;
const FOOTER_PAD_X: f32 = 18.0;

pub const TAB_SPECS: [(IconKind, &str); 10] = [
    (IconKind::SettingsGear, "一般"),
    (IconKind::Palette, "介面"),
    (IconKind::OpenImage, "影像處理"),
    (IconKind::FileAssoc, "關聯副檔名"),
    (IconKind::Keyboard, "鍵盤"),
    (IconKind::Mouse, "滑鼠"),
    (IconKind::Bookmark, "書籤"),
    (IconKind::ImageFolder, "圖片資料夾"),
    (IconKind::Sliders, "雜項"),
    (IconKind::Info, "關於"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlId {
    Tab(usize),
    ResetDefaults,
    ConfirmClose,
    // Tab 0: General
    ToggleEscExit,
    ToggleConfirmDelete,
    ToggleAlwaysOnTop,
    ToggleReopenLast,
    ToggleLoopNav,
    ToggleArchives,
    SortBy(SortOrder),
    // Tab 1: Interface
    TogglePinTop,
    TogglePinBottom,
    ToggleTitleDetails,
    ToggleCheckerboard,
    ToggleShowToast,
    PillSize(PillScale),
    CanvasBg([u8; 3]),
    // Tab 2: Image Processing & View
    ToggleAutoRotate,
    ToggleIcc,
    ToggleHdr,
    ToggleHqScale,
    CacheBudget(u32),
    PreloadCount(usize, usize),
    DefaultZoom(DefaultZoomPreset),
    DefaultView(DefaultViewPreset),
    ToggleCoverAlone,
    ToggleDetectWide,
    StripGap(u32),
    // Tab 3: File Associations
    OpenWindowsDefaultApps,
    // Tab 4: Keyboard
    ToggleArrowPanOnly,
    // Tab 5: Mouse
    DoubleClick(DoubleClickAction),
    ToggleClickEdgesTurn,
    MiddleClick(MiddleClickAction),
    WheelMode(WheelBehavior),
    EdgeDebounce(EdgeTurnDebounce),
    ScrollStep(u32),
    ToggleInvertWheel,
    // Tab 6: Bookmarks & History
    OpenConfigDir,
    ClearRecents,
    ClearBookmarks,
    // Tab 7: Image Folders
    AddCopyFolder,
    ClearCopyFolders,
    // Tab 8: Misc
    SlideshowMs(u32),
    ToggleReleaseGpuMinimize,
    ToggleSkipSaveRecent,
    ExportConfigBackup,
}

#[derive(Debug, Clone)]
pub enum ControlKind {
    SidebarTab { icon: IconKind, label: &'static str },
    Toggle,
    Segment { label: &'static str },
    Swatch([u8; 3]),
    PrimaryButton(&'static str),
    SecondaryButton(&'static str),
    GhostButton(&'static str),
}

#[derive(Debug, Clone)]
pub struct ControlBox {
    pub id: ControlId,
    pub rect: RectF,
    pub kind: ControlKind,
    pub active: bool,
    pub in_content_scroll: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelStyle {
    Normal,
    SectionTitle,
    MutedWrap,
    AccentPreview,
    TableHeader,
    TableCell,
    TableMuted,
}

#[derive(Debug, Clone)]
pub struct TextBox {
    pub rect: RectF,
    pub text: String,
    pub style: LabelStyle,
}

pub struct SettingsPageLayout {
    pub content_viewport: RectF,
    pub content_total_h: f32,
    pub max_scroll_y: f32,
    pub card_rects: Vec<RectF>,
    pub row_dividers: Vec<(f32, f32, f32)>,
    pub texts: Vec<TextBox>,
    pub controls: Vec<ControlBox>,
    pub footer_status_rect: RectF,
}

#[must_use]
pub fn build_settings_layout(
    active_tab: usize,
    w_dip: f32,
    h_dip: f32,
    scroll_y: f32,
    cfg: &AppConfig,
) -> SettingsPageLayout {
    let footer_y = (h_dip - FOOTER_H_DIP).max(200.0);
    let content_x = SIDEBAR_W_DIP + CONTENT_PAD_LEFT_DIP;
    let content_w =
        (w_dip - SIDEBAR_W_DIP - CONTENT_PAD_LEFT_DIP - CONTENT_PAD_RIGHT_DIP).max(320.0);
    let content_viewport = RectF::new(
        SIDEBAR_W_DIP,
        0.0,
        (w_dip - SIDEBAR_W_DIP).max(340.0),
        footer_y,
    );

    let mut l = SettingsPageLayout {
        content_viewport,
        content_total_h: 0.0,
        max_scroll_y: 0.0,
        card_rects: Vec::with_capacity(10),
        row_dividers: Vec::with_capacity(28),
        texts: Vec::with_capacity(48),
        controls: Vec::with_capacity(40),
        footer_status_rect: RectF::new(
            FOOTER_PAD_X + 106.0,
            footer_y,
            (w_dip - FOOTER_PAD_X * 2.0 - 226.0).max(0.0),
            FOOTER_H_DIP,
        ),
    };

    push_sidebar_and_footer(&mut l, active_tab, w_dip, footer_y);

    // Measure un-scrolled content first to clamp scroll_y cleanly, then offset content items.
    let start_y = 60.0;
    let end_y = match active_tab {
        0 => build_tab_general(&mut l, content_x, start_y, content_w, cfg),
        1 => build_tab_interface(&mut l, content_x, start_y, content_w, cfg),
        2 => build_tab_image(&mut l, content_x, start_y, content_w, cfg),
        3 => build_tab_associations(&mut l, content_x, start_y, content_w),
        4 => build_tab_keyboard(&mut l, content_x, start_y, content_w, cfg),
        5 => build_tab_mouse(&mut l, content_x, start_y, content_w, cfg),
        6 => build_tab_bookmarks(&mut l, content_x, start_y, content_w, cfg),
        7 => build_tab_folders(&mut l, content_x, start_y, content_w, cfg),
        8 => build_tab_misc(&mut l, content_x, start_y, content_w, cfg),
        _ => build_tab_about(&mut l, content_x, start_y, content_w, cfg),
    };

    l.content_total_h = end_y + 18.0;
    l.max_scroll_y = (l.content_total_h - footer_y).max(0.0);
    let clamped_scroll = scroll_y.clamp(0.0, l.max_scroll_y);
    if clamped_scroll > 0.0 {
        apply_content_scroll(&mut l, clamped_scroll);
    }
    l
}

fn push_sidebar_and_footer(
    l: &mut SettingsPageLayout,
    active_tab: usize,
    w_dip: f32,
    footer_y: f32,
) {
    let tab_h = 36.0;
    let tab_step = 40.0;
    for (i, &(icon, label)) in TAB_SPECS.iter().enumerate() {
        l.controls.push(ControlBox {
            id: ControlId::Tab(i),
            rect: RectF::new(
                12.0,
                14.0 + i as f32 * tab_step,
                SIDEBAR_W_DIP - 24.0,
                tab_h,
            ),
            kind: ControlKind::SidebarTab { icon, label },
            active: i == active_tab,
            in_content_scroll: false,
        });
    }

    // Explicitly vertically centered footer buttons: symmetric 12dip top/bottom inside 58dip bar.
    let btn_y = footer_y + (FOOTER_H_DIP - FOOTER_BTN_H) * 0.5;
    l.controls.push(ControlBox {
        id: ControlId::ResetDefaults,
        rect: RectF::new(FOOTER_PAD_X, btn_y, 90.0, FOOTER_BTN_H),
        kind: ControlKind::GhostButton("重設"),
        active: false,
        in_content_scroll: false,
    });
    l.controls.push(ControlBox {
        id: ControlId::ConfirmClose,
        rect: RectF::new(
            (w_dip - FOOTER_PAD_X - 104.0).max(160.0),
            btn_y,
            104.0,
            FOOTER_BTN_H,
        ),
        kind: ControlKind::PrimaryButton("確定"),
        active: true,
        in_content_scroll: false,
    });
}

fn apply_content_scroll(l: &mut SettingsPageLayout, dy: f32) {
    for rc in &mut l.card_rects {
        rc.y -= dy;
    }
    for (_, _, y) in &mut l.row_dividers {
        *y -= dy;
    }
    for t in &mut l.texts {
        t.rect.y -= dy;
    }
    for c in &mut l.controls {
        if c.in_content_scroll {
            c.rect.y -= dy;
        }
    }
}

fn push_section_heading(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, title: &str) -> f32 {
    l.texts.push(TextBox {
        rect: RectF::new(x + 2.0, y, w - 4.0, 24.0),
        text: title.to_owned(),
        style: LabelStyle::SectionTitle,
    });
    y + 28.0
}

fn push_toggle_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    rows: &[(&str, ControlId, bool)],
) -> f32 {
    let card_h = rows.len() as f32 * TOGGLE_ROW_H;
    l.card_rects.push(RectF::new(x, y, w, card_h));
    let toggle_pad_y = (TOGGLE_ROW_H - TOGGLE_H) * 0.5;
    let label_w = (w - CARD_PAD_X * 2.0 - TOGGLE_W - 16.0).max(80.0);

    for (i, &(text, id, val)) in rows.iter().enumerate() {
        let ry = y + i as f32 * TOGGLE_ROW_H;
        if i > 0 {
            l.row_dividers
                .push((x + CARD_PAD_X, x + w - CARD_PAD_X, ry));
        }
        l.texts.push(TextBox {
            rect: RectF::new(x + CARD_PAD_X, ry, label_w, TOGGLE_ROW_H),
            text: text.to_owned(),
            style: LabelStyle::Normal,
        });
        l.controls.push(ControlBox {
            id,
            rect: RectF::new(
                x + w - CARD_PAD_X - TOGGLE_W,
                ry + toggle_pad_y,
                TOGGLE_W,
                TOGGLE_H,
            ),
            kind: ControlKind::Toggle,
            active: val,
            in_content_scroll: true,
        });
    }
    y + card_h + CARD_GAP
}

fn push_segment_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    title: &str,
    items: &[(ControlId, &'static str, bool)],
) -> f32 {
    let card_h = 78.0;
    l.card_rects.push(RectF::new(x, y, w, card_h));
    l.texts.push(TextBox {
        rect: RectF::new(x + CARD_PAD_X, y + 6.0, w - CARD_PAD_X * 2.0, 26.0),
        text: title.to_owned(),
        style: LabelStyle::Normal,
    });
    let inner_x = x + CARD_PAD_X;
    let inner_w = (w - CARD_PAD_X * 2.0).max(120.0);
    let gap = 6.0;
    let bw = (inner_w - gap * (items.len().saturating_sub(1) as f32)) / items.len().max(1) as f32;
    for (i, &(id, label, active)) in items.iter().enumerate() {
        l.controls.push(ControlBox {
            id,
            rect: RectF::new(inner_x + i as f32 * (bw + gap), y + 38.0, bw, 28.0),
            kind: ControlKind::Segment { label },
            active,
            in_content_scroll: true,
        });
    }
    y + card_h + CARD_GAP
}

fn push_swatch_card(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, current: [u8; 3]) -> f32 {
    let card_h = 62.0;
    l.card_rects.push(RectF::new(x, y, w, card_h));
    let swatch_w = 38.0;
    let swatch_h = 28.0;
    let gap = 10.0;
    let swatches = [
        [0x1E, 0x1E, 0x1E],
        [0x12, 0x12, 0x12],
        [0x2B, 0x2B, 0x2B],
        [0x00, 0x00, 0x00],
        [0x38, 0x38, 0x38],
    ];
    let group_w = swatches.len() as f32 * swatch_w + (swatches.len() - 1) as f32 * gap;
    let group_x = (x + w - CARD_PAD_X - group_w).max(x + 150.0);
    l.texts.push(TextBox {
        rect: RectF::new(
            x + CARD_PAD_X,
            y,
            (group_x - x - CARD_PAD_X - 12.0).max(80.0),
            card_h,
        ),
        text: "畫布背景色".to_owned(),
        style: LabelStyle::Normal,
    });
    let sy = y + (card_h - swatch_h) * 0.5;
    for (i, rgb) in swatches.into_iter().enumerate() {
        l.controls.push(ControlBox {
            id: ControlId::CanvasBg(rgb),
            rect: RectF::new(
                group_x + i as f32 * (swatch_w + gap),
                sy,
                swatch_w,
                swatch_h,
            ),
            kind: ControlKind::Swatch(rgb),
            active: current == rgb,
            in_content_scroll: true,
        });
    }
    y + card_h + CARD_GAP
}

fn push_wrapped_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    text: String,
) -> f32 {
    l.card_rects.push(RectF::new(x, y, w, h));
    l.texts.push(TextBox {
        rect: RectF::new(x + CARD_PAD_X, y + 12.0, w - CARD_PAD_X * 2.0, h - 24.0),
        text,
        style: LabelStyle::MutedWrap,
    });
    y + h + CARD_GAP
}

fn build_tab_general(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let g = &cfg.general;
    let f = &cfg.files;
    let y = push_toggle_card(
        l,
        x,
        y,
        w,
        &[
            (
                "按下 ESC 鍵結束程式（全螢幕時先退出全螢幕）",
                ControlId::ToggleEscExit,
                g.esc_to_exit,
            ),
            (
                "移至資源回收筒前顯示確認對話框",
                ControlId::ToggleConfirmDelete,
                g.confirm_delete,
            ),
            (
                "視窗最上層顯示 (Ctrl+A)",
                ControlId::ToggleAlwaysOnTop,
                g.always_on_top,
            ),
            (
                "啟動時自動開啟上次瀏覽的檔案／資料夾",
                ControlId::ToggleReopenLast,
                g.reopen_last_on_start,
            ),
            (
                "循環瀏覽（最後一張自動接回第一張）",
                ControlId::ToggleLoopNav,
                f.loop_navigation,
            ),
            (
                "啟用壓縮檔零解壓直讀 (ZIP / CBZ / 7z / RAR)",
                ControlId::ToggleArchives,
                f.enable_archives,
            ),
        ],
    );
    push_sort_order_card(l, x, y, w, g.sort_order)
}

fn push_sort_order_card(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, s: SortOrder) -> f32 {
    push_segment_card(
        l,
        x,
        y,
        w,
        "預設資料夾排序方式",
        &[
            (
                ControlId::SortBy(SortOrder::NaturalName),
                "自然名稱",
                s == SortOrder::NaturalName,
            ),
            (
                ControlId::SortBy(SortOrder::NameDesc),
                "名稱降序",
                s == SortOrder::NameDesc,
            ),
            (
                ControlId::SortBy(SortOrder::ModifiedDesc),
                "修改日期",
                s == SortOrder::ModifiedDesc,
            ),
            (
                ControlId::SortBy(SortOrder::SizeDesc),
                "檔案大小",
                s == SortOrder::SizeDesc,
            ),
        ],
    )
}

fn build_tab_interface(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let v = &cfg.view;
    let y = push_toggle_card(
        l,
        x,
        y,
        w,
        &[
            (
                "固定顯示頂部功能工具列（取消則靠近頂部自動浮現）",
                ControlId::TogglePinTop,
                v.pin_top_bar,
            ),
            (
                "固定顯示底部懸浮膠囊控制列",
                ControlId::TogglePinBottom,
                v.pin_bottom_bar,
            ),
            (
                "標題列顯示詳細資訊（序號／解析度／縮放比例）",
                ControlId::ToggleTitleDetails,
                v.show_title_details,
            ),
            (
                "透明圖片背後繪製深色棋盤格底紋",
                ControlId::ToggleCheckerboard,
                v.show_alpha_checkerboard,
            ),
            (
                "顯示操作提示通知氣泡（Toast）",
                ControlId::ToggleShowToast,
                v.show_toast,
            ),
        ],
    );
    let y = push_title_preview_card(l, x, y, w, v.show_title_details);
    let y = push_pill_scale_card(l, x, y, w, v.pill_scale);
    push_swatch_card(l, x, y, w, v.canvas_bg_rgb)
}

fn push_title_preview_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    show_details: bool,
) -> f32 {
    let preview = if show_details {
        "預覽  Sample.jpg [2/10] (2896×4096) - 100%"
    } else {
        "預覽  Sample.jpg"
    };
    let preview_h = 44.0;
    l.card_rects.push(RectF::new(x, y, w, preview_h));
    l.texts.push(TextBox {
        rect: RectF::new(x + CARD_PAD_X, y, w - CARD_PAD_X * 2.0, preview_h),
        text: preview.to_owned(),
        style: LabelStyle::AccentPreview,
    });
    y + preview_h + CARD_GAP
}

fn push_pill_scale_card(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, ps: PillScale) -> f32 {
    push_segment_card(
        l,
        x,
        y,
        w,
        "底部工具列與圖示按鈕尺寸",
        &[
            (
                ControlId::PillSize(PillScale::Compact),
                "精巧",
                ps == PillScale::Compact,
            ),
            (
                ControlId::PillSize(PillScale::Standard),
                "標準大按鈕",
                ps == PillScale::Standard,
            ),
            (
                ControlId::PillSize(PillScale::Large),
                "超大易點",
                ps == PillScale::Large,
            ),
        ],
    )
}

fn build_tab_image(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let p = &cfg.performance;
    let v = &cfg.view;
    let y = push_toggle_card(
        l,
        x,
        y,
        w,
        &[
            (
                "根據 EXIF Orientation 自動旋轉直向影像",
                ControlId::ToggleAutoRotate,
                p.auto_rotate_exif,
            ),
            (
                "啟用內嵌 ICC 色彩管理 (moxcms SIMD → sRGB)",
                ControlId::ToggleIcc,
                p.enable_icc,
            ),
            (
                "啟用 HDR 寬色域輸出（僅系統支援顯示器有效）",
                ControlId::ToggleHdr,
                p.enable_hdr,
            ),
            (
                "高品質三次插值縮放 (Direct2D High Quality Cubic)",
                ControlId::ToggleHqScale,
                p.high_quality_scaling,
            ),
            (
                "為雙頁模式使用單獨的封面（首頁獨立成頁）",
                ControlId::ToggleCoverAlone,
                v.double_page_cover_alone,
            ),
            (
                "雙頁模式自動偵測橫向寬圖跨頁",
                ControlId::ToggleDetectWide,
                v.double_page_detect_wide,
            ),
        ],
    );
    let y = build_tab_image_cache_cards(l, x, y, w, cfg);
    build_tab_image_view_cards(l, x, y, w, cfg)
}

fn build_tab_image_cache_cards(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let mb = cfg.performance.cache_budget_mb;
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "LRU 快取記憶體硬上限（超限自動驅逐）",
        &[
            (ControlId::CacheBudget(128), "128 MB", mb == 128),
            (ControlId::CacheBudget(256), "256 MB", mb == 256),
            (ControlId::CacheBudget(512), "512 MB", mb == 512),
            (ControlId::CacheBudget(1024), "1024 MB", mb == 1024),
        ],
    );
    let (pb, pa) = (
        cfg.performance.preload_before,
        cfg.performance.preload_after,
    );
    push_segment_card(
        l,
        x,
        y,
        w,
        "背景預載頁數（快切自動取消過期任務）",
        &[
            (
                ControlId::PreloadCount(1, 2),
                "前 1 / 後 2",
                pb == 1 && pa == 2,
            ),
            (
                ControlId::PreloadCount(2, 3),
                "前 2 / 後 3",
                pb == 2 && pa == 3,
            ),
            (
                ControlId::PreloadCount(3, 5),
                "前 3 / 後 5",
                pb == 3 && pa == 5,
            ),
        ],
    )
}

fn build_tab_image_view_cards(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let y = push_default_zoom_card(l, x, y, w, cfg.view.default_zoom);
    let y = push_default_view_card(l, x, y, w, cfg.view.default_view_mode);
    let gap = cfg.view.strip_gap_px;
    push_segment_card(
        l,
        x,
        y,
        w,
        "在條漫模式下插入頁面間距",
        &[
            (ControlId::StripGap(0), "無間距 (0px)", gap == 0),
            (ControlId::StripGap(8), "標準 (8px)", gap == 8),
            (ControlId::StripGap(16), "寬鬆 (16px)", gap == 16),
            (ControlId::StripGap(24), "加寬 (24px)", gap == 24),
        ],
    )
}

fn push_default_zoom_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    z: DefaultZoomPreset,
) -> f32 {
    push_segment_card(
        l,
        x,
        y,
        w,
        "預設縮放模式",
        &[
            (
                ControlId::DefaultZoom(DefaultZoomPreset::FitWindow),
                "符合視窗",
                z == DefaultZoomPreset::FitWindow,
            ),
            (
                ControlId::DefaultZoom(DefaultZoomPreset::FitWidth),
                "符合寬度",
                z == DefaultZoomPreset::FitWidth,
            ),
            (
                ControlId::DefaultZoom(DefaultZoomPreset::FitHeight),
                "符合高度",
                z == DefaultZoomPreset::FitHeight,
            ),
            (
                ControlId::DefaultZoom(DefaultZoomPreset::Original100),
                "100%",
                z == DefaultZoomPreset::Original100,
            ),
            (
                ControlId::DefaultZoom(DefaultZoomPreset::RememberLast),
                "記憶上次",
                z == DefaultZoomPreset::RememberLast,
            ),
        ],
    )
}

fn push_default_view_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    m: DefaultViewPreset,
) -> f32 {
    push_segment_card(
        l,
        x,
        y,
        w,
        "預設檢視模式",
        &[
            (
                ControlId::DefaultView(DefaultViewPreset::Single),
                "單頁 (1)",
                m == DefaultViewPreset::Single,
            ),
            (
                ControlId::DefaultView(DefaultViewPreset::DoubleRtl),
                "日漫 RTL (2)",
                m == DefaultViewPreset::DoubleRtl,
            ),
            (
                ControlId::DefaultView(DefaultViewPreset::DoubleLtr),
                "雙頁 LTR (3)",
                m == DefaultViewPreset::DoubleLtr,
            ),
            (
                ControlId::DefaultView(DefaultViewPreset::Strip),
                "條漫 (5)",
                m == DefaultViewPreset::Strip,
            ),
        ],
    )
}

const ASSOC_ROWS: [(&str, &str, bool); 14] = [
    ("通用影像格式", "解碼引擎", true),
    ("jpg / jpeg / jfif", "zune-jpeg SIMD + WIC 備援", false),
    ("png", "純 Rust png + fdeflate", false),
    ("bmp / gif / tif / ico", "Windows 原生 WIC", false),
    ("現代高壓縮格式", "解碼引擎", true),
    ("webp (含動畫)", "原生 C libwebp FFI", false),
    ("jxl (JPEG XL)", "jxl-oxide 純 Rust", false),
    ("avif / heic / heif", "Windows 原生 WIC 延伸模組", false),
    ("相機 RAW 格式", "解碼引擎", true),
    (
        "dng / cr2 / cr3 / nef / arw",
        "Windows RAW WIC 編解碼器",
        false,
    ),
    ("漫畫壓縮檔（零解壓直讀）", "讀取方式", true),
    ("zip / cbz", "純 Rust 記憶體串流", false),
    ("7z / cb7", "sevenz-rust2 記憶體串流", false),
    ("rar / cbr", "動態載入 UnRAR64.dll", false),
];

fn build_tab_associations(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32) -> f32 {
    let btn_col_w = 154.0;
    let gap = 14.0;
    let table_w = (w - btn_col_w - gap).max(260.0);
    let row_h = 30.0;
    let table_h = ASSOC_ROWS.len() as f32 * row_h + 10.0;
    l.card_rects.push(RectF::new(x, y, table_w, table_h));
    let c1_w = (table_w * 0.44).clamp(110.0, 210.0);
    let c2_x = x + CARD_PAD_X + c1_w + 8.0;
    let c2_w = (table_w - CARD_PAD_X * 2.0 - c1_w - 8.0).max(80.0);

    for (i, &(col1, col2, is_hdr)) in ASSOC_ROWS.iter().enumerate() {
        let ry = y + 5.0 + i as f32 * row_h;
        if i > 0 {
            l.row_dividers.push((x + 10.0, x + table_w - 10.0, ry));
        }
        let s1 = if is_hdr {
            LabelStyle::TableHeader
        } else {
            LabelStyle::TableCell
        };
        let s2 = if is_hdr {
            LabelStyle::TableHeader
        } else {
            LabelStyle::TableMuted
        };
        l.texts.push(TextBox {
            rect: RectF::new(x + CARD_PAD_X, ry, c1_w, row_h),
            text: col1.to_owned(),
            style: s1,
        });
        l.texts.push(TextBox {
            rect: RectF::new(c2_x, ry, c2_w, row_h),
            text: col2.to_owned(),
            style: s2,
        });
    }

    let rx = x + table_w + gap;
    l.controls.push(ControlBox {
        id: ControlId::OpenWindowsDefaultApps,
        rect: RectF::new(rx, y, btn_col_w, 36.0),
        kind: ControlKind::PrimaryButton("系統預設程式設定"),
        active: true,
        in_content_scroll: true,
    });
    l.texts.push(TextBox {
        rect: RectF::new(rx, y + 48.0, btn_col_w, 120.0),
        text: "點擊上方按鈕開啟 Windows「預設應用程式」，將 SwiftView 設為預設看圖軟體。"
            .to_owned(),
        style: LabelStyle::MutedWrap,
    });
    y + table_h + CARD_GAP
}

const KEYBOARD_ROWS: [(&str, &str, &str); 11] = [
    ("快速鍵", "分類", "功能說明"),
    (
        "← / → / Space / Backspace",
        "翻頁",
        "上一張 / 下一張（PgUp / PgDn 同效）",
    ),
    (
        "1 / 2 / 3 / 5",
        "檢視",
        "單頁 / 日漫雙頁 RTL / 雙頁 LTR / 條漫捲動",
    ),
    (
        "+ / - / 0 / * / L",
        "縮放",
        "放大 / 縮小 / 100% 原圖 / 符合視窗 / 鎖定縮放",
    ),
    (
        "Ctrl+滾輪 / 右鍵+滾輪",
        "縮放",
        "以游標所在像素為錨點無偏移縮放",
    ),
    (
        "R / Shift+R / H / V",
        "影像",
        "順時針 90° / 逆時針 90° / 水平翻轉 / 垂直翻轉",
    ),
    (
        "Ctrl+C / Ctrl+V",
        "剪貼簿",
        "複製目前影像 / 從剪貼簿直接貼上檔案或圖片",
    ),
    (
        "Ctrl+Enter / Ctrl+E",
        "檔案",
        "在檔案總管中顯示 / 使用外部關聯程式開啟",
    ),
    (
        "Ins / Delete",
        "檔案",
        "快速複製至第一個目標資料夾 / 安全移至資源回收筒",
    ),
    (
        "Ctrl+A / Tab / Enter",
        "視窗",
        "最上層顯示 / 切換 EXIF 資訊浮層 / 全螢幕",
    ),
    (
        "F5 / Esc",
        "系統",
        "開啟偏好設定視窗 / 退出全螢幕或結束程式",
    ),
];

fn build_tab_keyboard(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let y = push_toggle_card(
        l,
        x,
        y,
        w,
        &[(
            "僅使用方向鍵捲動大圖（避免在檢視長圖時誤按方向鍵換頁）",
            ControlId::ToggleArrowPanOnly,
            cfg.general.arrow_keys_pan_only,
        )],
    );
    let row_h = 34.0;
    let card_h = KEYBOARD_ROWS.len() as f32 * row_h + 8.0;
    l.card_rects.push(RectF::new(x, y, w, card_h));
    let k_w = (w * 0.34).clamp(150.0, 220.0);
    let c_w = 56.0;
    let d_x = x + CARD_PAD_X + k_w + c_w + 16.0;
    let d_w = (w - CARD_PAD_X * 2.0 - k_w - c_w - 16.0).max(120.0);

    for (i, &(key, cat, desc)) in KEYBOARD_ROWS.iter().enumerate() {
        let ry = y + 4.0 + i as f32 * row_h;
        if i > 0 {
            l.row_dividers.push((x + 12.0, x + w - 12.0, ry));
        }
        let st = if i == 0 {
            LabelStyle::TableHeader
        } else {
            LabelStyle::TableCell
        };
        let sc = if i == 0 {
            LabelStyle::TableHeader
        } else {
            LabelStyle::TableMuted
        };
        l.texts.push(TextBox {
            rect: RectF::new(x + CARD_PAD_X, ry, k_w, row_h),
            text: key.to_owned(),
            style: st,
        });
        l.texts.push(TextBox {
            rect: RectF::new(x + CARD_PAD_X + k_w + 8.0, ry, c_w, row_h),
            text: cat.to_owned(),
            style: sc,
        });
        l.texts.push(TextBox {
            rect: RectF::new(d_x, ry, d_w, row_h),
            text: desc.to_owned(),
            style: st,
        });
    }
    y + card_h + CARD_GAP
}

fn build_tab_mouse(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let m = &cfg.mouse;
    let y = push_toggle_card(
        l,
        x,
        y,
        w,
        &[
            (
                "點擊畫面左側或右側邊緣時快速翻頁",
                ControlId::ToggleClickEdgesTurn,
                m.click_edges_to_turn,
            ),
            (
                "反轉滑鼠滾輪翻頁方向",
                ControlId::ToggleInvertWheel,
                m.invert_wheel_turn,
            ),
        ],
    );
    let y = push_mouse_clicks_cards(l, x, y, w, cfg);
    let y = push_mouse_wheel_mode_card(l, x, y, w, m.wheel_behavior);
    push_mouse_debounce_and_step_cards(l, x, y, w, cfg)
}

fn push_mouse_clicks_cards(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let dc = cfg.mouse.double_click_action;
    let mc = cfg.mouse.middle_click_action;
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "按兩下左鍵動作",
        &[
            (
                ControlId::DoubleClick(DoubleClickAction::ToggleFit100),
                "符合視窗 ↔ 100%",
                dc == DoubleClickAction::ToggleFit100,
            ),
            (
                ControlId::DoubleClick(DoubleClickAction::ToggleFullscreen),
                "切換全螢幕",
                dc == DoubleClickAction::ToggleFullscreen,
            ),
            (
                ControlId::DoubleClick(DoubleClickAction::CloseWindow),
                "關閉程式",
                dc == DoubleClickAction::CloseWindow,
            ),
        ],
    );
    push_segment_card(
        l,
        x,
        y,
        w,
        "滑鼠中鍵點擊動作",
        &[
            (
                ControlId::MiddleClick(MiddleClickAction::ToggleFullscreen),
                "切換全螢幕",
                mc == MiddleClickAction::ToggleFullscreen,
            ),
            (
                ControlId::MiddleClick(MiddleClickAction::FitWindow),
                "符合視窗",
                mc == MiddleClickAction::FitWindow,
            ),
            (
                ControlId::MiddleClick(MiddleClickAction::Original100),
                "100% 原圖",
                mc == MiddleClickAction::Original100,
            ),
        ],
    )
}

fn push_mouse_wheel_mode_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    wb: WheelBehavior,
) -> f32 {
    push_segment_card(
        l,
        x,
        y,
        w,
        "滾輪預設行為（搭配 Ctrl 或按住右鍵可游標錨點縮放）",
        &[
            (
                ControlId::WheelMode(WheelBehavior::SmartScrollAndTurn),
                "智慧捲動＋觸底換頁",
                wb == WheelBehavior::SmartScrollAndTurn,
            ),
            (
                ControlId::WheelMode(WheelBehavior::AlwaysTurnPage),
                "總是換頁",
                wb == WheelBehavior::AlwaysTurnPage,
            ),
            (
                ControlId::WheelMode(WheelBehavior::AlwaysZoom),
                "總是縮放",
                wb == WheelBehavior::AlwaysZoom,
            ),
        ],
    )
}

fn push_mouse_debounce_and_step_cards(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let db = cfg.mouse.edge_turn_debounce;
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "長圖觸底換頁防手抖冷卻",
        &[
            (
                ControlId::EdgeDebounce(EdgeTurnDebounce::Instant0ms),
                "0ms 即時",
                db == EdgeTurnDebounce::Instant0ms,
            ),
            (
                ControlId::EdgeDebounce(EdgeTurnDebounce::Fast60ms),
                "60ms 預設",
                db == EdgeTurnDebounce::Fast60ms,
            ),
            (
                ControlId::EdgeDebounce(EdgeTurnDebounce::Gentle150ms),
                "150ms",
                db == EdgeTurnDebounce::Gentle150ms,
            ),
            (
                ControlId::EdgeDebounce(EdgeTurnDebounce::Disabled),
                "關閉",
                db == EdgeTurnDebounce::Disabled,
            ),
        ],
    );
    let px = cfg.mouse.wheel_scroll_step_px;
    push_segment_card(
        l,
        x,
        y,
        w,
        "滾輪單步捲動速度",
        &[
            (ControlId::ScrollStep(80), "80 px", px == 80),
            (ControlId::ScrollStep(120), "120 px", px == 120),
            (ControlId::ScrollStep(180), "180 px", px == 180),
            (ControlId::ScrollStep(260), "260 px", px == 260),
        ],
    )
}

fn build_tab_bookmarks(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let y = push_section_heading(l, x, y, w, "書籤與最近查看歷史紀錄");
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        &format!(
            "目前已儲存 {} 個書籤，{} 筆最近開啟紀錄",
            cfg.view.bookmarks.len(),
            cfg.files.recent_files.len()
        ),
        &[
            (ControlId::OpenConfigDir, "開啟設定與書籤資料夾", false),
            (ControlId::ClearRecents, "清除最近紀錄", false),
            (ControlId::ClearBookmarks, "清空所有書籤", false),
        ],
    );
    let list_text = if cfg.view.bookmarks.is_empty() {
        "目前尚未加入任何書籤。看圖時可點擊頂部「書籤」或右鍵選單「加入書籤 (Alt+B)」。".to_owned()
    } else {
        cfg.view
            .bookmarks
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    };
    push_wrapped_card(l, x, y, w, 190.0, list_text)
}

fn build_tab_folders(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let y = push_section_heading(l, x, y, w, "「複製到」圖片資料夾管理");
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "按 Ins 鍵或右鍵「複製到圖片資料夾」可一鍵複製至第一個目標資料夾",
        &[
            (ControlId::AddCopyFolder, "新增資料夾...", false),
            (ControlId::ClearCopyFolders, "清空目標清單", false),
        ],
    );
    let folder_text = if cfg.files.copy_to_folders.is_empty() {
        "尚未設定快捷目標資料夾。點擊「新增資料夾...」以加入常用分類目錄。".to_owned()
    } else {
        cfg.files.copy_to_folders.join("\n")
    };
    push_wrapped_card(l, x, y, w, 210.0, folder_text)
}

fn build_tab_misc(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let ms = cfg.files.slideshow_interval_ms;
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "幻燈片放映間隔時間",
        &[
            (ControlId::SlideshowMs(1500), "1.5 秒", ms == 1500),
            (ControlId::SlideshowMs(3000), "3 秒", ms == 3000),
            (ControlId::SlideshowMs(5000), "5 秒", ms == 5000),
            (ControlId::SlideshowMs(10000), "10 秒", ms == 10000),
        ],
    );
    let y = push_toggle_card(
        l,
        x,
        y,
        w,
        &[
            (
                "視窗最小化時暫停動畫並釋放可重建 GPU 紋理與非當前快取（節能護硬體）",
                ControlId::ToggleReleaseGpuMinimize,
                cfg.performance.release_gpu_on_minimize,
            ),
            (
                "不儲存最近使用的檔案／資料夾路徑（隱私保護）",
                ControlId::ToggleSkipSaveRecent,
                cfg.general.skip_save_recent,
            ),
        ],
    );
    push_segment_card(
        l,
        x,
        y,
        w,
        "設定檔防抖寫入與備份（%LOCALAPPDATA%\\SwiftView\\config.toml）",
        &[
            (ControlId::ExportConfigBackup, "匯出設定備份...", false),
            (ControlId::OpenConfigDir, "開啟設定檔資料夾", false),
        ],
    )
}

fn build_tab_about(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let cfg_path = AppConfig::default_config_path().map_or_else(
        |_| "%LOCALAPPDATA%\\SwiftView\\config.toml".to_owned(),
        |p| p.display().to_string(),
    );
    let text = format!(
        "SwiftView v0.1.0 — 100% 原生 Win32 + Direct2D 1.1 + DirectWrite + DXGI Flip-Model\n\
         架構原則：零第三方 GUI 框架、零 tokio、零背景忙等空轉。\n\n\
         硬體節能與防護機制：\n\
         • 阻塞式 GetMessageW 訊息迴圈 + 阻塞式有界背景解碼執行緒池（閒置 CPU 0%）\n\
         • 設定儲存採 800ms 防抖＋記憶體內容比對，無變更絕不觸發磁碟寫入（保護 SSD）\n\
         • 視窗最小化自動暫停動畫／幻燈片計時器並釋放可重建 GPU 紋理\n\
         • LRU 記憶體與 VRAM 雙硬上限（目前快取上限 {} MB）\n\n\
         設定檔位置：{cfg_path}",
        cfg.performance.cache_budget_mb
    );
    push_wrapped_card(l, x, y, w, 250.0, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_tabs_fit_min_window_width_with_centered_footer_and_no_overflow() {
        let cfg = AppConfig::default();
        for tab in 0..TAB_SPECS.len() {
            let layout =
                build_settings_layout(tab, MIN_SETTINGS_W_DIP, MIN_SETTINGS_H_DIP, 0.0, &cfg);

            // Footer buttons must be strictly centered vertically (>=10dip top/bottom) and inside bounds.
            let footer_y = MIN_SETTINGS_H_DIP - FOOTER_H_DIP;
            let reset = layout
                .controls
                .iter()
                .find(|c| c.id == ControlId::ResetDefaults)
                .unwrap();
            let ok = layout
                .controls
                .iter()
                .find(|c| c.id == ControlId::ConfirmClose)
                .unwrap();
            let top_pad = reset.rect.y - footer_y;
            let bot_pad = MIN_SETTINGS_H_DIP - reset.rect.bottom();
            assert!((top_pad - bot_pad).abs() < 0.5 && top_pad >= 10.0);
            assert!(reset.rect.x >= 16.0 && ok.rect.right() <= MIN_SETTINGS_W_DIP - 16.0);
            assert!(reset.rect.right() + 12.0 < ok.rect.x);

            // Every sidebar tab stays inside [0..SIDEBAR_W_DIP], every content control stays inside content pane.
            for ctrl in &layout.controls {
                if matches!(ctrl.id, ControlId::Tab(_)) {
                    assert!(ctrl.rect.x >= 8.0 && ctrl.rect.right() <= SIDEBAR_W_DIP - 8.0);
                } else if ctrl.in_content_scroll {
                    assert!(
                        ctrl.rect.x >= SIDEBAR_W_DIP + 16.0
                            && ctrl.rect.right() <= MIN_SETTINGS_W_DIP - 16.0,
                        "tab {tab} control {:?} out of bounds: {:?}",
                        ctrl.id,
                        ctrl.rect
                    );
                }
            }
        }
    }
}
