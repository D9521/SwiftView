//! Layout engine, 820px horizontal width budget invariants, and shared card primitives
//! for the BandiView-style 10-tab `F5` Settings window.
//!
//! # Horizontal Width Budget at Minimum Settings Window Width (`MIN_SETTINGS_W_DIP = 820.0`)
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
    AppConfig, ColorManagementMode, DefaultViewPreset, DefaultZoomPreset, DoubleClickAction,
    EdgeTurnDebounce, MiddleClickAction, PillScale, SortOrder, WheelBehavior,
};

use super::tabs;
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

pub(super) const CARD_PAD_X: f32 = 16.0;
pub(super) const CARD_GAP: f32 = 14.0;
const TOGGLE_ROW_H: f32 = 46.0;
const TOGGLE_W: f32 = 42.0;
const TOGGLE_H: f32 = 22.0;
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
    ToggleRememberReading,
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
    ColorMode(ColorManagementMode),
    ToggleRawPreview,
    ToggleHdr,
    ToggleHqScale,
    ToggleStretchSmall,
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
    ClearReadingHistory,
    ClearBookmarks,
    ImportHoneyviewBookmarks,
    OpenBookmark(usize),
    RemoveBookmark(usize),
    // Tab 7: Image Folders (4 configurable slots)
    PickPhotoSlot(usize),
    TogglePhotoSlotAction(usize),
    ClearPhotoSlot(usize),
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

    let start_y = 60.0;
    let end_y = tabs::build_active_tab(&mut l, active_tab, content_x, start_y, content_w, cfg);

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

pub(super) fn push_section_heading(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    title: &str,
) -> f32 {
    l.texts.push(TextBox {
        rect: RectF::new(x + 2.0, y, w - 4.0, 24.0),
        text: title.to_owned(),
        style: LabelStyle::SectionTitle,
    });
    y + 28.0
}

pub(super) fn push_toggle_card(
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

pub(super) fn push_segment_card(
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

pub(super) fn push_swatch_card(
    l: &mut SettingsPageLayout,
    x: f32,
    y: f32,
    w: f32,
    current: [u8; 3],
) -> f32 {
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

pub(super) fn push_wrapped_card(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_tabs_fit_min_window_width_with_centered_footer_and_no_overflow() {
        let cfg = AppConfig::default();
        for tab in 0..TAB_SPECS.len() {
            let layout =
                build_settings_layout(tab, MIN_SETTINGS_W_DIP, MIN_SETTINGS_H_DIP, 0.0, &cfg);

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
