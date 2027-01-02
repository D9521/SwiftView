#![forbid(unsafe_code)]

pub mod layout;
pub mod strip_anim;

pub use layout::{
    SpreadSlots, StripLayout, StripScrollAnchor, ViewMode, align_anchor_for_cover_toggle,
    compute_spread, is_wide_spread, pick_random_page, step_page, step_pages_by, step_single_page,
};
pub use strip_anim::StripAnimationScheduler;

use crate::config::{DoubleClickAction, EdgeTurnDebounce, MouseConfig, WheelBehavior};

pub const MIN_ZOOM: f32 = 0.05;
pub const MAX_ZOOM: f32 = 32.0;
pub const WHEEL_DELTA: i32 = 120;
const EDGE_EPS_PX: f32 = 1.0;
const FREE_PAN_MARGIN_PX: f32 = 32.0;
const ZOOM_STEP_FACTOR: f32 = 1.15;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZoomMode {
    FitWindow,
    FitWidth,
    FitHeight,
    Original100,
    Custom(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignOnOpen {
    Top,
    Bottom,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Rotation {
    #[must_use]
    pub const fn rotate_cw(self) -> Self {
        match self {
            Self::Deg0 => Self::Deg90,
            Self::Deg90 => Self::Deg180,
            Self::Deg180 => Self::Deg270,
            Self::Deg270 => Self::Deg0,
        }
    }

    #[must_use]
    pub const fn rotate_ccw(self) -> Self {
        match self {
            Self::Deg0 => Self::Deg270,
            Self::Deg90 => Self::Deg0,
            Self::Deg180 => Self::Deg90,
            Self::Deg270 => Self::Deg180,
        }
    }

    #[must_use]
    pub const fn degrees(self) -> f32 {
        match self {
            Self::Deg0 => 0.0,
            Self::Deg90 => 90.0,
            Self::Deg180 => 180.0,
            Self::Deg270 => 270.0,
        }
    }

    #[must_use]
    pub const fn swaps_axes(self) -> bool {
        matches!(self, Self::Deg90 | Self::Deg270)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FlipState {
    pub horizontal: bool,
    pub vertical: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeLatch {
    None,
    AtTop { reached_at_ms: u64 },
    AtBottom { reached_at_ms: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerState {
    Idle,
    Panning {
        last_cursor_px: (f32, f32),
        allow_free_pan: bool,
    },
    Scrubbing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportAction {
    None,
    Redraw,
    NavigatePage { delta: i32, align: AlignOnOpen },
    JumpToPage { index: usize, align: AlignOnOpen },
    ToggleFullscreen,
    CloseWindow,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContentRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Deterministic zero-UI state machine owning zoom, pan, edge-turn, drag, and transform state.
///
/// Unified screen-space coordinate invariant:
/// - `screen_x = offset_x + image_x * zoom`
/// - `screen_y = offset_y + image_y * zoom`
/// - `image_x  = (screen_x - offset_x) / zoom`
/// - `image_y  = (screen_y - offset_y) / zoom`
#[derive(Debug, Clone)]
pub struct ViewportController {
    viewport_w: f32,
    viewport_h: f32,
    content_w: f32,
    content_h: f32,
    zoom_mode: ZoomMode,
    stretch_small_images: bool,
    zoom_locked: bool,
    zoom: f32,
    offset_x: f32,
    offset_y: f32,
    rotation: Rotation,
    flip: FlipState,
    pointer: PointerState,
    edge_latch: EdgeLatch,
    wheel_accum: i32,
}

impl ViewportController {
    #[must_use]
    pub fn new(viewport_w: f32, viewport_h: f32) -> Self {
        Self {
            viewport_w: viewport_w.max(1.0),
            viewport_h: viewport_h.max(1.0),
            content_w: 0.0,
            content_h: 0.0,
            zoom_mode: ZoomMode::FitWindow,
            stretch_small_images: false,
            zoom_locked: false,
            zoom: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            rotation: Rotation::Deg0,
            flip: FlipState::default(),
            pointer: PointerState::Idle,
            edge_latch: EdgeLatch::None,
            wheel_accum: 0,
        }
    }

    #[must_use]
    pub const fn viewport_size(&self) -> (f32, f32) {
        (self.viewport_w, self.viewport_h)
    }

    #[must_use]
    pub const fn effective_content_size(&self) -> (f32, f32) {
        if self.rotation.swaps_axes() {
            (self.content_h, self.content_w)
        } else {
            (self.content_w, self.content_h)
        }
    }

    #[must_use]
    pub const fn zoom(&self) -> f32 {
        self.zoom
    }

    #[must_use]
    pub const fn zoom_mode(&self) -> ZoomMode {
        self.zoom_mode
    }

    #[must_use]
    pub const fn is_zoom_locked(&self) -> bool {
        self.zoom_locked
    }

    pub fn set_zoom_locked(&mut self, locked: bool) {
        self.zoom_locked = locked;
    }

    #[must_use]
    pub const fn stretch_small_images(&self) -> bool {
        self.stretch_small_images
    }

    pub fn set_stretch_small_images(&mut self, stretch: bool, now_ms: u64) {
        if self.stretch_small_images == stretch {
            return;
        }
        self.stretch_small_images = stretch;
        self.recompute_zoom_for_mode();
        self.align_content(AlignOnOpen::Center, now_ms);
    }

    #[must_use]
    pub const fn rotation(&self) -> Rotation {
        self.rotation
    }

    #[must_use]
    pub const fn flip(&self) -> FlipState {
        self.flip
    }

    #[must_use]
    pub const fn edge_latch(&self) -> EdgeLatch {
        self.edge_latch
    }

    #[must_use]
    pub const fn pointer_state(&self) -> PointerState {
        self.pointer
    }

    #[must_use]
    pub fn content_rect(&self) -> ContentRect {
        let (cw, ch) = self.effective_content_size();
        ContentRect {
            x: self.offset_x,
            y: self.offset_y,
            width: cw * self.zoom,
            height: ch * self.zoom,
        }
    }

    /// Maps a screen-space pixel to image-space coordinates under the unified transform.
    #[must_use]
    pub fn screen_to_image(&self, screen_x: f32, screen_y: f32) -> (f32, f32) {
        (
            (screen_x - self.offset_x) / self.zoom,
            (screen_y - self.offset_y) / self.zoom,
        )
    }

    /// Maps an image-space coordinate to screen-space pixels under the unified transform.
    #[must_use]
    pub fn image_to_screen(&self, image_x: f32, image_y: f32) -> (f32, f32) {
        (
            self.offset_x + image_x * self.zoom,
            self.offset_y + image_y * self.zoom,
        )
    }

    pub fn set_viewport_size(&mut self, width: f32, height: f32) {
        self.viewport_w = width.max(1.0);
        self.viewport_h = height.max(1.0);
        self.recompute_zoom_for_mode();
        self.clamp_offsets(false);
    }

    /// Loads new content dimensions, resetting transient drag/rotation/latch state as appropriate.
    pub fn set_content(&mut self, width: f32, height: f32, align: AlignOnOpen, now_ms: u64) {
        self.content_w = width.max(0.0);
        self.content_h = height.max(0.0);
        self.rotation = Rotation::Deg0;
        self.flip = FlipState::default();
        self.pointer = PointerState::Idle;
        self.wheel_accum = 0;

        if !self.zoom_locked && matches!(self.zoom_mode, ZoomMode::Custom(_)) {
            self.zoom_mode = ZoomMode::FitWindow;
        }
        self.recompute_zoom_for_mode();
        self.align_content(align, now_ms);
    }

    pub fn set_zoom_mode(&mut self, mode: ZoomMode, now_ms: u64) {
        self.zoom_mode = match mode {
            ZoomMode::Custom(z) => ZoomMode::Custom(z.clamp(MIN_ZOOM, MAX_ZOOM)),
            other => other,
        };
        self.recompute_zoom_for_mode();
        self.align_content(AlignOnOpen::Center, now_ms);
    }

    pub fn rotate_cw(&mut self, now_ms: u64) {
        self.rotation = self.rotation.rotate_cw();
        self.recompute_zoom_for_mode();
        self.align_content(AlignOnOpen::Center, now_ms);
    }

    pub fn rotate_ccw(&mut self, now_ms: u64) {
        self.rotation = self.rotation.rotate_ccw();
        self.recompute_zoom_for_mode();
        self.align_content(AlignOnOpen::Center, now_ms);
    }

    pub fn reset_transform(&mut self, now_ms: u64) {
        self.rotation = Rotation::Deg0;
        self.flip = FlipState::default();
        self.recompute_zoom_for_mode();
        self.align_content(AlignOnOpen::Center, now_ms);
    }

    pub fn rotate_180(&mut self, now_ms: u64) {
        self.rotation = self.rotation.rotate_cw().rotate_cw();
        self.recompute_zoom_for_mode();
        self.align_content(AlignOnOpen::Center, now_ms);
    }

    pub fn toggle_flip_horizontal(&mut self) {
        self.flip.horizontal = !self.flip.horizontal;
    }

    pub fn toggle_flip_vertical(&mut self) {
        self.flip.vertical = !self.flip.vertical;
    }

    /// Zooms by `factor` keeping the image pixel underneath `(cursor_x, cursor_y)` stationary.
    pub fn zoom_at_cursor(&mut self, cursor_x: f32, cursor_y: f32, factor: f32) -> ViewportAction {
        let (cw, ch) = self.effective_content_size();
        if cw <= 0.0 || ch <= 0.0 || !factor.is_finite() || factor <= 0.0 {
            return ViewportAction::None;
        }

        let old_zoom = self.zoom;
        let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (new_zoom - old_zoom).abs() < 1e-6 {
            return ViewportAction::None;
        }

        let (img_x, img_y) = self.screen_to_image(cursor_x, cursor_y);
        self.zoom = new_zoom;
        self.zoom_mode = ZoomMode::Custom(new_zoom);
        self.offset_x = cursor_x - img_x * new_zoom;
        self.offset_y = cursor_y - img_y * new_zoom;
        self.edge_latch = EdgeLatch::None;
        self.wheel_accum = 0;
        self.clamp_offsets(false);
        ViewportAction::Redraw
    }

    pub fn zoom_step_center(&mut self, zoom_in: bool) -> ViewportAction {
        let factor = if zoom_in {
            ZOOM_STEP_FACTOR
        } else {
            1.0 / ZOOM_STEP_FACTOR
        };
        self.zoom_at_cursor(self.viewport_w * 0.5, self.viewport_h * 0.5, factor)
    }

    pub fn on_mouse_down(&mut self, cursor_x: f32, cursor_y: f32, alt_pressed: bool) -> bool {
        let rect = self.content_rect();
        let overflows = rect.width > self.viewport_w + EDGE_EPS_PX
            || rect.height > self.viewport_h + EDGE_EPS_PX;
        if !overflows && !alt_pressed {
            return false;
        }
        self.pointer = PointerState::Panning {
            last_cursor_px: (cursor_x, cursor_y),
            allow_free_pan: alt_pressed,
        };
        true
    }

    pub fn on_mouse_move(&mut self, cursor_x: f32, cursor_y: f32, now_ms: u64) -> ViewportAction {
        let PointerState::Panning {
            last_cursor_px: (lx, ly),
            allow_free_pan,
        } = self.pointer
        else {
            return ViewportAction::None;
        };

        let dx = cursor_x - lx;
        let dy = cursor_y - ly;
        self.pointer = PointerState::Panning {
            last_cursor_px: (cursor_x, cursor_y),
            allow_free_pan,
        };

        if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
            return ViewportAction::None;
        }

        self.offset_x += dx;
        self.offset_y += dy;
        self.clamp_offsets(allow_free_pan);
        self.sync_edge_latch_after_move(now_ms);
        ViewportAction::Redraw
    }

    pub fn on_mouse_up(&mut self) {
        self.pointer = PointerState::Idle;
    }

    pub fn on_double_click(
        &mut self,
        cursor_x: f32,
        cursor_y: f32,
        action: DoubleClickAction,
        now_ms: u64,
    ) -> ViewportAction {
        match action {
            DoubleClickAction::ToggleFullscreen => ViewportAction::ToggleFullscreen,
            DoubleClickAction::CloseWindow => ViewportAction::CloseWindow,
            DoubleClickAction::ToggleFit100 => {
                if matches!(self.zoom_mode, ZoomMode::Original100) || (self.zoom - 1.0).abs() < 0.01
                {
                    self.set_zoom_mode(ZoomMode::FitWindow, now_ms);
                    ViewportAction::Redraw
                } else {
                    let factor = 1.0 / self.zoom.max(MIN_ZOOM);
                    let res = self.zoom_at_cursor(cursor_x, cursor_y, factor);
                    self.zoom_mode = ZoomMode::Original100;
                    res
                }
            }
        }
    }

    /// Processes a mouse wheel event (`delta < 0` scrolls down / advances page).
    pub fn on_wheel(
        &mut self,
        delta: i32,
        cursor_x: f32,
        cursor_y: f32,
        zoom_modifier: bool,
        mouse_cfg: &MouseConfig,
        now_ms: u64,
    ) -> ViewportAction {
        if delta == 0 {
            return ViewportAction::None;
        }

        if zoom_modifier || mouse_cfg.wheel_behavior == WheelBehavior::AlwaysZoom {
            let steps = (delta as f32) / (WHEEL_DELTA as f32);
            let factor = ZOOM_STEP_FACTOR.powf(steps);
            return self.zoom_at_cursor(cursor_x, cursor_y, factor);
        }

        let nav_delta = if mouse_cfg.invert_wheel_turn {
            delta.saturating_neg()
        } else {
            delta
        };

        if mouse_cfg.wheel_behavior == WheelBehavior::AlwaysTurnPage {
            return self.accumulate_turn_page(nav_delta);
        }

        let rect = self.content_rect();
        if rect.height <= self.viewport_h + EDGE_EPS_PX {
            return self.accumulate_turn_page(nav_delta);
        }

        self.smart_scroll_tall_image(
            delta,
            mouse_cfg.wheel_scroll_step_px,
            mouse_cfg.edge_turn_debounce,
            now_ms,
        )
    }

    fn accumulate_turn_page(&mut self, delta: i32) -> ViewportAction {
        // Flip sign cleanly if user reversed wheel direction mid-accumulation.
        if (self.wheel_accum > 0 && delta < 0) || (self.wheel_accum < 0 && delta > 0) {
            self.wheel_accum = 0;
        }
        self.wheel_accum = self.wheel_accum.saturating_add(delta);

        if self.wheel_accum <= -WHEEL_DELTA {
            self.wheel_accum = 0;
            self.edge_latch = EdgeLatch::None;
            return ViewportAction::NavigatePage {
                delta: 1,
                align: AlignOnOpen::Top,
            };
        }
        if self.wheel_accum >= WHEEL_DELTA {
            self.wheel_accum = 0;
            self.edge_latch = EdgeLatch::None;
            return ViewportAction::NavigatePage {
                delta: -1,
                align: AlignOnOpen::Bottom,
            };
        }
        ViewportAction::None
    }

    fn smart_scroll_tall_image(
        &mut self,
        delta: i32,
        step_px: u32,
        debounce: EdgeTurnDebounce,
        now_ms: u64,
    ) -> ViewportAction {
        let min_y = self.min_offset_y();
        let scrolling_down = delta < 0;

        if scrolling_down {
            if self.offset_y > min_y + EDGE_EPS_PX {
                return self.scroll_toward_bottom(delta, step_px, min_y, now_ms);
            }
            return self.try_edge_turn_bottom(delta, debounce, now_ms);
        }

        if self.offset_y < -EDGE_EPS_PX {
            return self.scroll_toward_top(delta, step_px, now_ms);
        }
        self.try_edge_turn_top(delta, debounce, now_ms)
    }

    fn scroll_toward_bottom(
        &mut self,
        delta: i32,
        step_px: u32,
        min_y: f32,
        now_ms: u64,
    ) -> ViewportAction {
        let shift = (delta as f32 / WHEEL_DELTA as f32) * (step_px as f32);
        self.offset_y = (self.offset_y + shift).max(min_y);

        if self.offset_y <= min_y + EDGE_EPS_PX {
            self.offset_y = min_y;
            if !matches!(self.edge_latch, EdgeLatch::AtBottom { .. }) {
                self.edge_latch = EdgeLatch::AtBottom {
                    reached_at_ms: now_ms,
                };
            }
            // Clear residual wheel delta on initial boundary contact.
            self.wheel_accum = 0;
        } else {
            self.edge_latch = EdgeLatch::None;
        }
        ViewportAction::Redraw
    }

    fn scroll_toward_top(&mut self, delta: i32, step_px: u32, now_ms: u64) -> ViewportAction {
        let shift = (delta as f32 / WHEEL_DELTA as f32) * (step_px as f32);
        self.offset_y = (self.offset_y + shift).min(0.0);

        if self.offset_y >= -EDGE_EPS_PX {
            self.offset_y = 0.0;
            if !matches!(self.edge_latch, EdgeLatch::AtTop { .. }) {
                self.edge_latch = EdgeLatch::AtTop {
                    reached_at_ms: now_ms,
                };
            }
            self.wheel_accum = 0;
        } else {
            self.edge_latch = EdgeLatch::None;
        }
        ViewportAction::Redraw
    }

    fn try_edge_turn_bottom(
        &mut self,
        delta: i32,
        debounce: EdgeTurnDebounce,
        now_ms: u64,
    ) -> ViewportAction {
        let Some(debounce_ms) = debounce.as_ms() else {
            return ViewportAction::None;
        };

        let reached_at = match self.edge_latch {
            EdgeLatch::AtBottom { reached_at_ms } => reached_at_ms,
            _ => {
                self.edge_latch = EdgeLatch::AtBottom {
                    reached_at_ms: now_ms,
                };
                self.wheel_accum = 0;
                if debounce_ms > 0 {
                    return ViewportAction::None;
                }
                now_ms
            }
        };

        // Never refresh `reached_at_ms` during cooldown so rapid scrolling cannot deadlock.
        if now_ms.saturating_sub(reached_at) < debounce_ms {
            return ViewportAction::None;
        }
        self.accumulate_turn_page(delta)
    }

    fn try_edge_turn_top(
        &mut self,
        delta: i32,
        debounce: EdgeTurnDebounce,
        now_ms: u64,
    ) -> ViewportAction {
        let Some(debounce_ms) = debounce.as_ms() else {
            return ViewportAction::None;
        };

        let reached_at = match self.edge_latch {
            EdgeLatch::AtTop { reached_at_ms } => reached_at_ms,
            _ => {
                self.edge_latch = EdgeLatch::AtTop {
                    reached_at_ms: now_ms,
                };
                self.wheel_accum = 0;
                if debounce_ms > 0 {
                    return ViewportAction::None;
                }
                now_ms
            }
        };

        if now_ms.saturating_sub(reached_at) < debounce_ms {
            return ViewportAction::None;
        }
        self.accumulate_turn_page(delta)
    }

    fn recompute_zoom_for_mode(&mut self) {
        let (cw, ch) = self.effective_content_size();
        if cw <= 0.0 || ch <= 0.0 {
            self.zoom = 1.0;
            return;
        }

        let max_fit = if self.stretch_small_images {
            MAX_ZOOM
        } else {
            1.0
        };
        self.zoom = match self.zoom_mode {
            ZoomMode::FitWindow => (self.viewport_w / cw)
                .min(self.viewport_h / ch)
                .clamp(MIN_ZOOM, max_fit),
            ZoomMode::FitWidth => (self.viewport_w / cw).clamp(MIN_ZOOM, max_fit),
            ZoomMode::FitHeight => (self.viewport_h / ch).clamp(MIN_ZOOM, max_fit),
            ZoomMode::Original100 => 1.0,
            ZoomMode::Custom(z) => z.clamp(MIN_ZOOM, MAX_ZOOM),
        };
    }

    fn align_content(&mut self, align: AlignOnOpen, now_ms: u64) {
        let rect = self.content_rect();
        self.offset_x = (self.viewport_w - rect.width) * 0.5;

        if rect.height <= self.viewport_h + EDGE_EPS_PX {
            self.offset_y = (self.viewport_h - rect.height) * 0.5;
            self.edge_latch = EdgeLatch::None;
            return;
        }

        let min_y = self.viewport_h - rect.height;
        match align {
            AlignOnOpen::Top => {
                self.offset_y = 0.0;
                self.edge_latch = EdgeLatch::AtTop {
                    reached_at_ms: now_ms,
                };
            }
            AlignOnOpen::Bottom => {
                self.offset_y = min_y;
                self.edge_latch = EdgeLatch::AtBottom {
                    reached_at_ms: now_ms,
                };
            }
            AlignOnOpen::Center => {
                self.offset_y = (self.viewport_h - rect.height) * 0.5;
                self.edge_latch = EdgeLatch::None;
            }
        }
    }

    fn min_offset_y(&self) -> f32 {
        let (_, ch) = self.effective_content_size();
        self.viewport_h - ch * self.zoom
    }

    fn clamp_offsets(&mut self, allow_free_pan: bool) {
        let rect = self.content_rect();
        if allow_free_pan {
            let min_x = -rect.width + FREE_PAN_MARGIN_PX.min(rect.width * 0.5);
            let max_x = self.viewport_w - FREE_PAN_MARGIN_PX.min(rect.width * 0.5);
            let min_y = -rect.height + FREE_PAN_MARGIN_PX.min(rect.height * 0.5);
            let max_y = self.viewport_h - FREE_PAN_MARGIN_PX.min(rect.height * 0.5);
            self.offset_x = self.offset_x.clamp(min_x, max_x);
            self.offset_y = self.offset_y.clamp(min_y, max_y);
            return;
        }

        if rect.width <= self.viewport_w + EDGE_EPS_PX {
            self.offset_x = (self.viewport_w - rect.width) * 0.5;
        } else {
            self.offset_x = self.offset_x.clamp(self.viewport_w - rect.width, 0.0);
        }

        if rect.height <= self.viewport_h + EDGE_EPS_PX {
            self.offset_y = (self.viewport_h - rect.height) * 0.5;
        } else {
            self.offset_y = self.offset_y.clamp(self.viewport_h - rect.height, 0.0);
        }
    }

    fn sync_edge_latch_after_move(&mut self, now_ms: u64) {
        let rect = self.content_rect();
        if rect.height <= self.viewport_h + EDGE_EPS_PX {
            self.edge_latch = EdgeLatch::None;
            return;
        }
        let min_y = self.viewport_h - rect.height;
        if self.offset_y <= min_y + EDGE_EPS_PX {
            if !matches!(self.edge_latch, EdgeLatch::AtBottom { .. }) {
                self.edge_latch = EdgeLatch::AtBottom {
                    reached_at_ms: now_ms,
                };
            }
        } else if self.offset_y >= -EDGE_EPS_PX {
            if !matches!(self.edge_latch, EdgeLatch::AtTop { .. }) {
                self.edge_latch = EdgeLatch::AtTop {
                    reached_at_ms: now_ms,
                };
            }
        } else {
            self.edge_latch = EdgeLatch::None;
        }
    }
}
