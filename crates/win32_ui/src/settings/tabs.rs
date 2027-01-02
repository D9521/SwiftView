//! Declarative builders for tabs 0..=4 (General, Interface, Image, Associations, Keyboard)
//! and top-level tab dispatch into `tabs_extra` (tabs 5..=9).

use swiftview_core::config::{
    AppConfig, ColorManagementMode, DefaultViewPreset, DefaultZoomPreset, PillScale, SortOrder,
};

use super::layout::{
    CARD_GAP, CARD_PAD_X, ControlBox, ControlId, ControlKind, LabelStyle, SettingsPageLayout,
    TextBox, push_segment_card, push_swatch_card, push_toggle_card,
};
use super::tabs_extra;
use crate::widgets::RectF;

const ASSOC_ROWS: [(&str, &str, bool); 17] = [
    ("通用影像格式", "解碼引擎", true),
    ("jpg / jpeg / jfif", "zune-jpeg SIMD + WIC 備援", false),
    (
        "png / apng (含動畫)",
        "純 Rust png + fdeflate + APNG 合成",
        false,
    ),
    (
        "bmp / gif / tif (含多頁) / ico",
        "純 Rust GIF + Windows 原生 WIC",
        false,
    ),
    ("現代與專業格式", "解碼引擎", true),
    ("webp (含動畫)", "原生 C libwebp FFI", false),
    ("jxl (JPEG XL)", "jxl-oxide 純 Rust（含 EXIF/XMP）", false),
    (
        "avif (含動畫) / heic / heif",
        "Windows WIC 延伸模組 + avis 影格定時",
        false,
    ),
    ("qoi / tga", "純 Rust 零依賴解碼器", false),
    ("dds (BC1–BC7 / RGBA)", "純 Rust bcndecode + WIC", false),
    (
        "psd / psb (8/16/32-bit)",
        "純 Rust 合成層解碼（含 EXIF/XMP）",
        false,
    ),
    ("svg / svgz", "輕量純 Rust resvg 向量渲染", false),
    ("相機 RAW 格式", "解碼引擎", true),
    (
        "dng / cr2 / cr3 / nef / arw / raf / orf / rw2",
        "內嵌 JPEG 極速秒開 + 完整 WIC 切換 (Alt+D)",
        false,
    ),
    ("漫畫壓縮檔（零解壓直讀）", "讀取方式", true),
    ("zip / cbz / 7z / cb7", "純 Rust 記憶體串流", false),
    ("rar / cbr", "動態載入 UnRAR64.dll", false),
];

const KEYBOARD_ROWS: [(&str, &str, &str); 17] = [
    ("快速鍵", "分類", "功能說明"),
    (
        "← / → / Space / Backspace",
        "翻頁",
        "上一張 / 下一張（PgUp / PgDn 同效）",
    ),
    ("Shift+←/→/PgUp/PgDn", "跳頁", "快速跳轉 -10 / +10 頁"),
    (
        "Ctrl+PgUp / Ctrl+PgDn",
        "跳頁",
        "快速跳轉 -100 / +100 頁（Ctrl+R 隨機跳頁）",
    ),
    ("[ / ]", "來源", "切換至上一個 / 下一個同層資料夾或壓縮檔"),
    (
        "1 / 2 / 3 / 5",
        "檢視",
        "單頁 / 日漫雙頁 RTL / 雙頁 LTR / 條漫捲動",
    ),
    (
        "S / C / Shift+Space",
        "雙頁",
        "左右頁對調 / 首頁封面獨立 / 錯頁微調 ±1 頁",
    ),
    (
        "Alt+W / Ctrl+1~9",
        "幻燈片",
        "開關幻燈片放映 / 即時設定 1~9 秒放映間隔",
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
        "Alt+I / Alt+D / Ctrl+Shift+E",
        "色彩",
        "切換多螢幕 ICC 模式 / 切換 RAW 預覽 / 複製 EXIF",
    ),
    (
        "Ctrl+C / Ctrl+Alt+S",
        "匯出",
        "複製原圖 / 原樣另存目前畫面（Ctrl+Shift+Alt+C 複製縮放後畫面）",
    ),
    (
        "Ctrl+V / Ctrl+E / Ctrl+Enter",
        "檔案",
        "剪貼簿貼上 / 外部程式開啟 / 在檔案總管中顯示",
    ),
    (
        "Ins / Ctrl+Shift+1~4 / Del",
        "整理",
        "複製或移動至 4 組相片資料夾 / 移至資源回收筒（Shift+拖放加入清單）",
    ),
    (
        "Ctrl+A / Tab / Enter",
        "視窗",
        "最上層顯示 / 切換單雙頁 EXIF 資訊浮層 / 全螢幕",
    ),
    (
        "F5 / Esc",
        "系統",
        "開啟偏好設定視窗 / 退出全螢幕或結束程式",
    ),
];

pub(super) fn build_active_tab(
    l: &mut SettingsPageLayout,
    active_tab: usize,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    match active_tab {
        0 => build_tab_general(l, x, y, w, cfg),
        1 => build_tab_interface(l, x, y, w, cfg),
        2 => build_tab_image(l, x, y, w, cfg),
        3 => build_tab_associations(l, x, y, w),
        4 => build_tab_keyboard(l, x, y, w, cfg),
        5 => tabs_extra::build_tab_mouse(l, x, y, w, cfg),
        6 => tabs_extra::build_tab_bookmarks(l, x, y, w, cfg),
        7 => tabs_extra::build_tab_folders(l, x, y, w, cfg),
        8 => tabs_extra::build_tab_misc(l, x, y, w, cfg),
        _ => tabs_extra::build_tab_about(l, x, y, w, cfg),
    }
}

fn build_tab_general(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, cfg: &AppConfig) -> f32 {
    let (g, f) = (&cfg.general, &cfg.files);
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
                "記憶各資料夾／壓縮檔的最後閱讀頁次與雙頁排版",
                ControlId::ToggleRememberReading,
                g.remember_reading_progress,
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
    let h = 44.0;
    l.card_rects.push(RectF::new(x, y, w, h));
    l.texts.push(TextBox {
        rect: RectF::new(x + CARD_PAD_X, y, w - CARD_PAD_X * 2.0, h),
        text: preview.to_owned(),
        style: LabelStyle::AccentPreview,
    });
    y + h + CARD_GAP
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
    let (p, v) = (&cfg.performance, &cfg.view);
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
                "相機 RAW 優先極速開啟內嵌 JPEG 預覽 (Alt+D 切換完整解碼)",
                ControlId::ToggleRawPreview,
                p.prefer_raw_preview,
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
                "符合視窗／寬度／高度時放大較小的圖片（拉伸小圖）",
                ControlId::ToggleStretchSmall,
                v.stretch_small_images,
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
    let y = push_color_management_card(l, x, y, w, p.color_management);
    let y = push_image_cache_cards(l, x, y, w, cfg);
    let y = push_default_zoom_card(l, x, y, w, v.default_zoom);
    let y = push_default_view_card(l, x, y, w, v.default_view_mode);
    push_strip_gap_card(l, x, y, w, v.strip_gap_px)
}

fn push_color_management_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    mode: ColorManagementMode,
) -> f32 {
    push_segment_card(
        l,
        x,
        y,
        w,
        "多顯示器 ICC / ICM 色彩管理模式 (Alt+I 快速切換)",
        &[
            (
                ControlId::ColorMode(ColorManagementMode::AutoMonitorIcc),
                "自動多螢幕 ICC",
                mode == ColorManagementMode::AutoMonitorIcc,
            ),
            (
                ControlId::ColorMode(ColorManagementMode::SrgbOnly),
                "僅 sRGB",
                mode == ColorManagementMode::SrgbOnly,
            ),
            (
                ControlId::ColorMode(ColorManagementMode::Disabled),
                "關閉 ICC",
                mode == ColorManagementMode::Disabled,
            ),
        ],
    )
}

fn push_image_cache_cards(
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

fn push_strip_gap_card(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32, gap: u32) -> f32 {
    push_segment_card(
        l,
        x,
        y,
        w,
        "在條漫模式下插入頁面間距（即時熱套用）",
        &[
            (ControlId::StripGap(0), "0 px", gap == 0),
            (ControlId::StripGap(8), "8 px", gap == 8),
            (ControlId::StripGap(16), "16 px", gap == 16),
            (ControlId::StripGap(32), "32 px", gap == 32),
            (ControlId::StripGap(64), "64 px", gap == 64),
        ],
    )
}

fn build_tab_associations(l: &mut SettingsPageLayout, x: f32, y: f32, w: f32) -> f32 {
    let (btn_col_w, gap, row_h) = (154.0, 14.0, 30.0);
    let table_w = (w - btn_col_w - gap).max(260.0);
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
