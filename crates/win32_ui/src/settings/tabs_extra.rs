//! Declarative builders for tabs 5..=9 (Mouse, Bookmarks, Folders, Misc, About).

use swiftview_core::config::{
    AppConfig, DoubleClickAction, EdgeTurnDebounce, MiddleClickAction, WheelBehavior,
};

use super::layout::{
    ControlId, SettingsPageLayout, push_section_heading, push_segment_card, push_toggle_card,
    push_wrapped_card,
};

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
            (ControlId::OpenConfigDir, "開啟設定資料夾", false),
            (ControlId::ClearRecents, "清除最近紀錄", false),
            (ControlId::ClearReadingHistory, "清除閱讀記憶", false),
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

pub(super) fn build_tab_folders(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    cfg: &AppConfig,
) -> f32 {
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
