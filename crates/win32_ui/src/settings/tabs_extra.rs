//! Declarative builders for tabs 5..=9 (Mouse, Bookmarks, Folders, Misc, About).

use swiftview_core::config::{
    AppConfig, DoubleClickAction, EdgeTurnDebounce, MiddleClickAction, PhotoFolderAction,
    WheelBehavior,
};

use super::layout::{
    CARD_GAP, CARD_PAD_X, ControlBox, ControlId, ControlKind, LabelStyle, SettingsPageLayout,
    TextBox, push_section_heading, push_segment_card, push_toggle_card, push_wrapped_card,
};
use crate::widgets::RectF;

pub(super) fn build_tab_mouse(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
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
    let (dc, mc) = (cfg.mouse.double_click_action, cfg.mouse.middle_click_action);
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

pub(super) fn build_tab_bookmarks(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let y = push_section_heading(l, x, y, w, "書籤管理器與閱讀記憶");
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
            (
                ControlId::ImportHoneyviewBookmarks,
                "匯入 Honeyview...",
                false,
            ),
            (ControlId::ClearReadingHistory, "清除閱讀記憶", false),
            (ControlId::ClearRecents, "清除最近紀錄", false),
            (ControlId::ClearBookmarks, "清空書籤", false),
        ],
    );
    if cfg.view.bookmarks.is_empty() {
        return push_wrapped_card(
            l,
            x,
            y,
            w,
            110.0,
            "目前尚未加入任何書籤。看圖時按 Alt+B 加入書籤，或點擊上方「匯入 Honeyview...」匯入舊版書籤檔案。".to_owned(),
        );
    }
    push_bookmark_list_card(l, x, y, w, &cfg.view.bookmarks)
}

fn push_bookmark_list_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    bookmarks: &[String],
) -> f32 {
    let row_h = 40.0;
    let card_h = bookmarks.len() as f32 * row_h + 8.0;
    l.card_rects.push(RectF::new(x, y, w, card_h));

    let btn_w = 54.0;
    let btn_h = 26.0;
    let btn_gap = 6.0;
    let del_x = x + w - CARD_PAD_X - btn_w;
    let open_x = del_x - btn_gap - btn_w;
    let text_w = (open_x - (x + CARD_PAD_X) - 10.0).max(120.0);

    for (idx, path) in bookmarks.iter().enumerate() {
        let ry = y + 4.0 + idx as f32 * row_h;
        if idx > 0 {
            l.row_dividers.push((x + 12.0, x + w - 12.0, ry));
        }
        let btn_y = ry + (row_h - btn_h) * 0.5;
        l.texts.push(TextBox {
            rect: RectF::new(x + CARD_PAD_X, ry, text_w, row_h),
            text: path.clone(),
            style: LabelStyle::TableCell,
        });
        l.controls.push(ControlBox {
            id: ControlId::OpenBookmark(idx),
            rect: RectF::new(open_x, btn_y, btn_w, btn_h),
            kind: ControlKind::SecondaryButton("開啟"),
            active: false,
            in_content_scroll: true,
        });
        l.controls.push(ControlBox {
            id: ControlId::RemoveBookmark(idx),
            rect: RectF::new(del_x, btn_y, btn_w, btn_h),
            kind: ControlKind::GhostButton("刪除"),
            active: false,
            in_content_scroll: true,
        });
    }
    y + card_h + CARD_GAP
}

pub(super) fn build_tab_folders(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let mut y = push_section_heading(
        l,
        x,
        y,
        w,
        "4 組相片資料夾槽位（Ins＝槽位 1，Ctrl+Shift+1~4 對應各槽位）",
    );
    for (idx, slot) in cfg.files.photo_folder_slots.iter().enumerate() {
        let path_label = if slot.path.trim().is_empty() {
            "（尚未設定目標資料夾）"
        } else {
            slot.path.as_str()
        };
        let is_move = slot.action == PhotoFolderAction::Move;
        let action_label = if is_move {
            "模式：移動（原檔移出）"
        } else {
            "模式：複製（保留原檔）"
        };
        let shortcut = if idx == 0 {
            "Ins / Ctrl+Shift+1"
        } else if idx == 1 {
            "Shift+Ins / Ctrl+Shift+2"
        } else if idx == 2 {
            "Ctrl+Shift+3"
        } else {
            "Ctrl+Shift+4"
        };
        let title = format!("槽位 {} ({shortcut})：{path_label}", idx + 1);
        y = push_segment_card(
            l,
            x,
            y,
            w,
            &title,
            &[
                (ControlId::PickPhotoSlot(idx), "選擇資料夾...", false),
                (ControlId::TogglePhotoSlotAction(idx), action_label, is_move),
                (ControlId::ClearPhotoSlot(idx), "清除槽位", false),
            ],
        );
    }
    y
}

pub(super) fn build_tab_misc(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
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

pub(super) fn build_tab_about(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
    let ver = env!("CARGO_PKG_VERSION");
    let cfg_path = AppConfig::default_config_path().map_or_else(
        |_| "%LOCALAPPDATA%\\SwiftView\\config.toml".to_owned(),
        |p| p.display().to_string(),
    );
    let text = format!(
        "SwiftView v{ver} — 100% 原生 Win32 + Direct2D 1.1 + DirectWrite + DXGI Flip-Model\n\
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
