//! Layout model and control definitions for the BandiView-style 8-tab F5 Settings window.

use swiftview_core::config::{
    AppConfig, DefaultViewPreset, DefaultZoomPreset, DoubleClickAction, EdgeTurnDebounce,
    MiddleClickAction, PillScale, SortOrder, WheelBehavior,
};

use crate::icons::IconKind;
use crate::widgets::RectF;

pub const SIDEBAR_W_DIP: f32 = 176.0;
pub const FOOTER_H_DIP: f32 = 56.0;

pub const TAB_SPECS: [(IconKind, &str); 8] = [
    (IconKind::SettingsGear, "一般"),
    (IconKind::Palette, "介面"),
    (IconKind::OpenImage, "檢視與漫畫"),
    (IconKind::Sliders, "影像處理"),
    (IconKind::Mouse, "滑鼠"),
    (IconKind::Keyboard, "鍵盤快捷鍵"),
    (IconKind::OpenFolder, "檔案與目錄"),
    (IconKind::Bookmark, "書籤與關於"),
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
    // Tab 1: Interface
    TogglePinTop,
    TogglePinBottom,
    PillSize(PillScale),
    ToggleTitleDetails,
    ToggleCheckerboard,
    CanvasBg([u8; 3]),
    // Tab 2: View & Manga
    DefaultZoom(DefaultZoomPreset),
    DefaultView(DefaultViewPreset),
    ToggleCoverAlone,
    ToggleDetectWide,
    SortBy(SortOrder),
    SlideshowMs(u32),
    // Tab 3: Image & Perf
    ToggleIcc,
    ToggleHdr,
    ToggleHqScale,
    ToggleAutoRotate,
    CacheBudget(u32),
    PreloadCount(usize, usize),
    // Tab 4: Mouse
    DoubleClick(DoubleClickAction),
    MiddleClick(MiddleClickAction),
    WheelMode(WheelBehavior),
    EdgeDebounce(EdgeTurnDebounce),
    ScrollStep(u32),
    ToggleInvertWheel,
    // Tab 6: Files
    AddCopyFolder,
    ClearCopyFolders,
    ClearRecents,
    OpenConfigDir,
    // Tab 7: Bookmarks
    ClearBookmarks,
}

#[derive(Debug, Clone)]
pub enum ControlKind {
    SidebarTab { icon: IconKind, label: &'static str },
    Toggle,
    Segment { label: &'static str },
    Swatch([u8; 3]),
    PrimaryButton(&'static str),
    GhostButton(&'static str),
}

#[derive(Debug, Clone)]
pub struct ControlBox {
    pub id: ControlId,
    pub rect: RectF,
    pub kind: ControlKind,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct CardRowLabel {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub text: String,
    pub muted: bool,
}

pub struct SettingsPageLayout {
    pub card_rects: Vec<RectF>,
    pub row_dividers: Vec<(f32, f32, f32)>,
    pub labels: Vec<CardRowLabel>,
    pub controls: Vec<ControlBox>,
}

#[must_use]
pub fn build_settings_layout(
    active_tab: usize,
    w_dip: f32,
    h_dip: f32,
    cfg: &AppConfig,
) -> SettingsPageLayout {
    let mut layout = SettingsPageLayout {
        card_rects: Vec::new(),
        row_dividers: Vec::new(),
        labels: Vec::new(),
        controls: Vec::with_capacity(32),
    };

    for (i, &(icon, label)) in TAB_SPECS.iter().enumerate() {
        layout.controls.push(ControlBox {
            id: ControlId::Tab(i),
            rect: RectF::new(10.0, 14.0 + i as f32 * 40.0, SIDEBAR_W_DIP - 20.0, 34.0),
            kind: ControlKind::SidebarTab { icon, label },
            active: i == active_tab,
        });
    }

    // Bottom footer controls (matching BandiView's Reset + Blue OK buttons).
    let footer_y = (h_dip - FOOTER_H_DIP).max(200.0);
    layout.controls.push(ControlBox {
        id: ControlId::ResetDefaults,
        rect: RectF::new(16.0, footer_y + 12.0, 106.0, 32.0),
        kind: ControlKind::GhostButton("重設預設值"),
        active: false,
    });
    layout.controls.push(ControlBox {
        id: ControlId::ConfirmClose,
        rect: RectF::new((w_dip - 116.0).max(160.0), footer_y + 12.0, 96.0, 32.0),
        kind: ControlKind::PrimaryButton("確定"),
        active: true,
    });

    let x = SIDEBAR_W_DIP + 24.0;
    let cw = (w_dip - SIDEBAR_W_DIP - 44.0).max(320.0);
    match active_tab {
        0 => build_tab_general(&mut layout, x, cw, cfg),
        1 => build_tab_interface(&mut layout, x, cw, cfg),
        2 => build_tab_view(&mut layout, x, cw, cfg),
        3 => build_tab_image(&mut layout, x, cw, cfg),
        4 => build_tab_mouse(&mut layout, x, cw, cfg),
        5 => build_tab_keyboard(&mut layout, x, cw),
        6 => build_tab_files(&mut layout, x, cw, cfg),
        _ => build_tab_bookmarks_about(&mut layout, x, cw, cfg),
    }
    layout
}

fn push_card_toggles(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    rows: &[(&str, ControlId, bool)],
) -> f32 {
    let row_h = 44.0;
    let card_h = rows.len() as f32 * row_h;
    l.card_rects.push(RectF::new(x, y, w, card_h));
    for (i, &(text, id, val)) in rows.iter().enumerate() {
        let ry = y + i as f32 * row_h;
        if i > 0 {
            l.row_dividers.push((x + 14.0, x + w - 14.0, ry));
        }
        l.labels.push(CardRowLabel {
            x: x + 16.0,
            y: ry,
            w: w - 84.0,
            text: text.to_owned(),
            muted: false,
        });
        l.controls.push(ControlBox {
            id,
            rect: RectF::new(x + w - 58.0, ry + 11.0, 42.0, 22.0),
            kind: ControlKind::Toggle,
            active: val,
        });
    }
    y + card_h + 14.0
}

fn push_segment_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    title: &str,
    items: &[(ControlId, &'static str, bool)],
) -> f32 {
    let card_h = 74.0;
    l.card_rects.push(RectF::new(x, y, w, card_h));
    l.labels.push(CardRowLabel {
        x: x + 16.0,
        y: y + 6.0,
        w: w - 32.0,
        text: title.to_owned(),
        muted: false,
    });
    let inner_x = x + 14.0;
    let inner_w = w - 28.0;
    let gap = 6.0;
    let bw = (inner_w - gap * (items.len().saturating_sub(1) as f32)) / items.len().max(1) as f32;
    for (i, &(id, label, active)) in items.iter().enumerate() {
        l.controls.push(ControlBox {
            id,
            rect: RectF::new(inner_x + i as f32 * (bw + gap), y + 36.0, bw, 28.0),
            kind: ControlKind::Segment { label },
            active,
        });
    }
    y + card_h + 10.0
}

fn build_tab_general(l: &mut SettingsPageLayout, x: f32, w: f32, cfg: &AppConfig) {
    let g = &cfg.general;
    let f = &cfg.files;
    let _end = push_card_toggles(
        l,
        x,
        56.0,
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
                "循環瀏覽（最後一張接回第一張）",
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
}

fn build_tab_interface(l: &mut SettingsPageLayout, x: f32, w: f32, cfg: &AppConfig) {
    let v = &cfg.view;
    let y = push_card_toggles(
        l,
        x,
        56.0,
        w,
        &[
            (
                "固定顯示頂部功能工具列（取消則滑鼠靠近頂部自動浮現）",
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
        ],
    );
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "底部工具列與按鈕尺寸",
        &[
            (
                ControlId::PillSize(PillScale::Compact),
                "精巧",
                v.pill_scale == PillScale::Compact,
            ),
            (
                ControlId::PillSize(PillScale::Standard),
                "標準大按鈕 (推薦)",
                v.pill_scale == PillScale::Standard,
            ),
            (
                ControlId::PillSize(PillScale::Large),
                "超大易點",
                v.pill_scale == PillScale::Large,
            ),
        ],
    );
    push_canvas_bg_swatches(l, x, y, w, v.canvas_bg_rgb);
}

fn push_canvas_bg_swatches(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, current: [u8; 3]) {
    l.card_rects.push(RectF::new(x, y, w, 66.0));
    l.labels.push(CardRowLabel {
        x: x + 16.0,
        y: y + 18.0,
        w: 140.0,
        text: "畫布背景色".to_owned(),
        muted: false,
    });
    let swatches = [
        [0x1E, 0x1E, 0x1E],
        [0x12, 0x12, 0x12],
        [0x2B, 0x2B, 0x2B],
        [0x00, 0x00, 0x00],
        [0x38, 0x38, 0x38],
    ];
    for (i, rgb) in swatches.into_iter().enumerate() {
        l.controls.push(ControlBox {
            id: ControlId::CanvasBg(rgb),
            rect: RectF::new(x + 150.0 + i as f32 * 48.0, y + 18.0, 38.0, 28.0),
            kind: ControlKind::Swatch(rgb),
            active: current == rgb,
        });
    }
}

fn build_tab_view(l: &mut SettingsPageLayout, x: f32, w: f32, cfg: &AppConfig) {
    let z = cfg.view.default_zoom;
    let y = push_segment_card(
        l,
        x,
        56.0,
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
    );
    let y = build_tab_view_mode_and_manga(l, x, y, w, cfg);
    build_tab_view_sort_and_slide(l, x, y, w, cfg);
}

fn build_tab_view_mode_and_manga(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let v = &cfg.view;
    let m = v.default_view_mode;
    let y = push_segment_card(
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
                "日漫雙頁 RTL (2)",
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
    );
    push_card_toggles(
        l,
        x,
        y,
        w,
        &[
            (
                "雙頁模式首頁獨立顯示（封面單獨成頁）",
                ControlId::ToggleCoverAlone,
                v.double_page_cover_alone,
            ),
            (
                "雙頁模式自動偵測橫向寬圖跨頁",
                ControlId::ToggleDetectWide,
                v.double_page_detect_wide,
            ),
        ],
    )
}

fn build_tab_view_sort_and_slide(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) {
    let s = cfg.general.sort_order;
    let y = push_segment_card(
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
    );
    let ms = cfg.files.slideshow_interval_ms;
    let _end = push_segment_card(
        l,
        x,
        y,
        w,
        "幻燈片播放間隔",
        &[
            (ControlId::SlideshowMs(1500), "1.5 秒", ms == 1500),
            (ControlId::SlideshowMs(3000), "3 秒", ms == 3000),
            (ControlId::SlideshowMs(5000), "5 秒", ms == 5000),
            (ControlId::SlideshowMs(10000), "10 秒", ms == 10000),
        ],
    );
}

fn build_tab_image(l: &mut SettingsPageLayout, x: f32, w: f32, cfg: &AppConfig) {
    let p = &cfg.performance;
    let y = push_card_toggles(
        l,
        x,
        56.0,
        w,
        &[
            (
                "啟用內嵌 ICC 色彩管理 (moxcms SIMD)",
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
                "依 EXIF Orientation 自動旋轉直向照片",
                ControlId::ToggleAutoRotate,
                p.auto_rotate_exif,
            ),
        ],
    );
    build_tab_image_budgets(
        l,
        x,
        y,
        w,
        p.cache_budget_mb,
        p.preload_before,
        p.preload_after,
    );
}

fn build_tab_image_budgets(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    budget_mb: u32,
    pre_b: usize,
    pre_a: usize,
) {
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "LRU 記憶體快取硬上限",
        &[
            (ControlId::CacheBudget(128), "128 MB", budget_mb == 128),
            (ControlId::CacheBudget(256), "256 MB", budget_mb == 256),
            (
                ControlId::CacheBudget(512),
                "512 MB (預設)",
                budget_mb == 512,
            ),
            (ControlId::CacheBudget(1024), "1024 MB", budget_mb == 1024),
        ],
    );
    let _end = push_segment_card(
        l,
        x,
        y,
        w,
        "背景預載視窗頁數（快速切圖自動取消過期任務）",
        &[
            (
                ControlId::PreloadCount(1, 2),
                "前 1 / 後 2",
                pre_b == 1 && pre_a == 2,
            ),
            (
                ControlId::PreloadCount(2, 3),
                "前 2 / 後 3 (預設)",
                pre_b == 2 && pre_a == 3,
            ),
            (
                ControlId::PreloadCount(3, 5),
                "前 3 / 後 5",
                pre_b == 3 && pre_a == 5,
            ),
        ],
    );
}

fn build_tab_mouse(l: &mut SettingsPageLayout, x: f32, w: f32, cfg: &AppConfig) {
    let dc = cfg.mouse.double_click_action;
    let mc = cfg.mouse.middle_click_action;
    let y = push_segment_card(
        l,
        x,
        56.0,
        w,
        "滑鼠左鍵雙擊",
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
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "滑鼠中鍵點擊",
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
    );
    let y = build_tab_mouse_wheel(l, x, y, w, cfg);
    build_tab_mouse_step(l, x, y, w, cfg);
}

fn build_tab_mouse_wheel(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let wb = cfg.mouse.wheel_behavior;
    let db = cfg.mouse.edge_turn_debounce;
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "滾輪預設行為（搭配 Ctrl 或右鍵按住可游標錨點縮放）",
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
    );
    push_segment_card(
        l,
        x,
        y,
        w,
        "長圖觸底換頁防抖延遲",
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
    )
}

fn build_tab_mouse_step(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) {
    let px = cfg.mouse.wheel_scroll_step_px;
    let y = push_segment_card(
        l,
        x,
        y,
        w,
        "滾輪單步捲動距離",
        &[
            (ControlId::ScrollStep(80), "80 px", px == 80),
            (ControlId::ScrollStep(120), "120 px", px == 120),
            (ControlId::ScrollStep(180), "180 px", px == 180),
            (ControlId::ScrollStep(260), "260 px", px == 260),
        ],
    );
    let _end = push_card_toggles(
        l,
        x,
        y,
        w,
        &[(
            "反轉滾輪翻頁方向",
            ControlId::ToggleInvertWheel,
            cfg.mouse.invert_wheel_turn,
        )],
    );
}

fn build_tab_keyboard(l: &mut SettingsPageLayout, x: f32, w: f32) {
    let shortcuts = [
        "← / → / Space / Backspace / PgUp / PgDn   —   上一張 / 下一張翻頁",
        "1 / 2 / 3 / 5   —   單頁 / 日漫雙頁 RTL / 雙頁 LTR / 條漫連續捲動",
        "+ / - / 0 / * / L   —   放大 / 縮小 / 100% 原圖 / 符合視窗 / 鎖定縮放",
        "Ctrl+滾輪 或 右鍵+滾輪   —   游標錨點無偏移縮放",
        "左鍵拖曳 / Alt+左鍵拖曳   —   1:1 平移大圖 / 自由拖動任意尺寸圖片",
        "R / Shift+R / H / V   —   順時針 90° / 逆時針 90° / 水平翻轉 / 垂直翻轉",
        "Ctrl+C / Ctrl+V / Ctrl+Enter   —   複製影像 / 貼上影像 / 檔案總管定位",
        "Ctrl+A / Tab / Enter / Delete / F5   —   最上層 / EXIF / 全螢幕 / 回收筒 / 設定",
    ];
    let row_h = 40.0;
    let card_h = shortcuts.len() as f32 * row_h + 12.0;
    l.card_rects.push(RectF::new(x, 56.0, w, card_h));
    for (i, line) in shortcuts.into_iter().enumerate() {
        let ry = 62.0 + i as f32 * row_h;
        if i > 0 {
            l.row_dividers.push((x + 14.0, x + w - 14.0, ry));
        }
        l.labels.push(CardRowLabel {
            x: x + 16.0,
            y: ry,
            w: w - 32.0,
            text: line.to_owned(),
            muted: false,
        });
    }
}

fn build_tab_files(l: &mut SettingsPageLayout, x: f32, w: f32, cfg: &AppConfig) {
    let y = push_segment_card(
        l,
        x,
        56.0,
        w,
        "「複製到」快捷目標資料夾（按 Ins 鍵快速複製至第一個資料夾）",
        &[
            (ControlId::AddCopyFolder, "新增資料夾...", false),
            (ControlId::ClearCopyFolders, "清空目標清單", false),
        ],
    );
    l.card_rects.push(RectF::new(x, y, w, 130.0));
    let folder_text = if cfg.files.copy_to_folders.is_empty() {
        "尚未設定快捷目標資料夾".to_owned()
    } else {
        cfg.files.copy_to_folders.join("\n")
    };
    l.labels.push(CardRowLabel {
        x: x + 14.0,
        y: y + 10.0,
        w: w - 28.0,
        text: folder_text,
        muted: true,
    });
    let y2 = y + 144.0;
    let _end = push_segment_card(
        l,
        x,
        y2,
        w,
        "紀錄與設定檔管理",
        &[
            (ControlId::ClearRecents, "清除最近開啟紀錄", false),
            (
                ControlId::OpenConfigDir,
                "開啟設定檔資料夾 (%LOCALAPPDATA%\\SwiftView)",
                false,
            ),
        ],
    );
}

fn build_tab_bookmarks_about(l: &mut SettingsPageLayout, x: f32, w: f32, cfg: &AppConfig) {
    let bm_title = format!("已儲存書籤（目前共 {} 筆）", cfg.view.bookmarks.len());
    let y = push_segment_card(
        l,
        x,
        56.0,
        w,
        &bm_title,
        &[(ControlId::ClearBookmarks, "清除全部書籤", false)],
    );

    l.card_rects.push(RectF::new(x, y, w, 210.0));
    let about_lines = [
        "SwiftView v0.1.0 — 100% 原生 Win32 + Direct2D 1.1 + DXGI Flip-Model",
        "解碼管線：png / zune-jpeg (SIMD) / libwebp (C FFI) / jxl-oxide / gif / Windows WIC",
        "色彩與中繼資料：moxcms (ICC SIMD) + kamadak-exif + 8192px 超長圖自動切片",
        "零解壓容器：資料夾 / ZIP / CBZ / 7z / CB7 / 選配動態 UnRAR64.dll",
        "零 Slint、零 WebView2、零 tokio — 極速冷啟動與低記憶體設計",
    ];
    for (i, line) in about_lines.into_iter().enumerate() {
        l.labels.push(CardRowLabel {
            x: x + 16.0,
            y: y + 14.0 + i as f32 * 36.0,
            w: w - 32.0,
            text: line.to_owned(),
            muted: i > 0,
        });
    }
}
