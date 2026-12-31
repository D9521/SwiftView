#![forbid(unsafe_code)]

/// Viewing layout mode matching BandiView / Honeyview conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    #[default]
    Single,
    DoubleRtl {
        cover_alone: bool,
    },
    DoubleLtr {
        cover_alone: bool,
    },
    Strip,
}

impl ViewMode {
    #[must_use]
    pub const fn is_double(self) -> bool {
        matches!(self, Self::DoubleRtl { .. } | Self::DoubleLtr { .. })
    }

    #[must_use]
    pub const fn cover_alone(self) -> Option<bool> {
        match self {
            Self::DoubleRtl { cover_alone } | Self::DoubleLtr { cover_alone } => Some(cover_alone),
            Self::Single | Self::Strip => None,
        }
    }

    #[must_use]
    pub const fn toggle_cover_alone(self) -> Self {
        match self {
            Self::DoubleRtl { cover_alone } => Self::DoubleRtl {
                cover_alone: !cover_alone,
            },
            Self::DoubleLtr { cover_alone } => Self::DoubleLtr {
                cover_alone: !cover_alone,
            },
            other => other,
        }
    }

    #[must_use]
    pub const fn swap_double_sides(self) -> Self {
        match self {
            Self::DoubleRtl { cover_alone } => Self::DoubleLtr { cover_alone },
            Self::DoubleLtr { cover_alone } => Self::DoubleRtl { cover_alone },
            other => other,
        }
    }
}

/// Ordered visual slots for a single page or double-page spread (left-to-right on screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpreadSlots {
    /// Page index displayed on the left side of the canvas (or sole page in single view).
    pub left: usize,
    /// Optional second page displayed on the right side of the canvas.
    pub right: Option<usize>,
    /// Primary logical page index representing this spread.
    pub anchor: usize,
    /// Number of logical pages consumed by this spread (1 or 2).
    pub page_span: usize,
}

impl SpreadSlots {
    #[must_use]
    pub fn page_indices(&self) -> Vec<usize> {
        match self.right {
            Some(r) => vec![self.left, r],
            None => vec![self.left],
        }
    }
}

/// Returns `true` when an image is landscape (wide spread) and should stand alone in double view.
#[must_use]
pub fn is_wide_spread(dims: Option<(u32, u32)>) -> bool {
    let Some((w, h)) = dims else {
        return false;
    };
    w > 0 && h > 0 && w > h
}

/// Computes which 1 or 2 pages occupy the screen for `anchor` under `mode`.
#[must_use]
pub fn compute_spread<F>(
    mode: ViewMode,
    anchor: usize,
    total_pages: usize,
    dim_lookup: F,
) -> Option<SpreadSlots>
where
    F: Fn(usize) -> Option<(u32, u32)>,
{
    if total_pages == 0 || anchor >= total_pages {
        return None;
    }

    let (is_rtl, cover_alone) = match mode {
        ViewMode::Single | ViewMode::Strip => {
            return Some(SpreadSlots {
                left: anchor,
                right: None,
                anchor,
                page_span: 1,
            });
        }
        ViewMode::DoubleRtl { cover_alone } => (true, cover_alone),
        ViewMode::DoubleLtr { cover_alone } => (false, cover_alone),
    };

    let solo = (cover_alone && anchor == 0)
        || anchor + 1 >= total_pages
        || is_wide_spread(dim_lookup(anchor))
        || is_wide_spread(dim_lookup(anchor + 1));

    if solo {
        return Some(SpreadSlots {
            left: anchor,
            right: None,
            anchor,
            page_span: 1,
        });
    }

    let second = anchor + 1;
    let (left, right) = if is_rtl {
        (second, Some(anchor))
    } else {
        (anchor, Some(second))
    };

    Some(SpreadSlots {
        left,
        right,
        anchor,
        page_span: 2,
    })
}

/// Computes the next or previous logical anchor page index respecting spread spans and loop mode.
#[must_use]
pub fn step_page<F>(
    mode: ViewMode,
    current: usize,
    delta: i32,
    total_pages: usize,
    loop_nav: bool,
    dim_lookup: F,
) -> usize
where
    F: Fn(usize) -> Option<(u32, u32)>,
{
    if total_pages <= 1 || delta == 0 {
        return current.min(total_pages.saturating_sub(1));
    }

    if delta > 0 {
        let span =
            compute_spread(mode, current, total_pages, &dim_lookup).map_or(1, |s| s.page_span);
        let next = current.saturating_add(span);
        if next < total_pages {
            return next;
        }
        return if loop_nav { 0 } else { current };
    }

    if current == 0 {
        return if loop_nav {
            last_spread_anchor(mode, total_pages, &dim_lookup)
        } else {
            0
        };
    }

    match mode {
        ViewMode::Single | ViewMode::Strip => current.saturating_sub(1),
        ViewMode::DoubleRtl { cover_alone } | ViewMode::DoubleLtr { cover_alone } => {
            let prev1 = current.saturating_sub(1);
            if prev1 == 0 {
                return 0;
            }
            let prev2 = prev1.saturating_sub(1);
            let can_pair = !(cover_alone && prev2 == 0)
                && !is_wide_spread(dim_lookup(prev2))
                && !is_wide_spread(dim_lookup(prev1));
            if can_pair { prev2 } else { prev1 }
        }
    }
}

/// Shifts the logical page anchor by exactly one page (`+1` or `-1`) for manual dual-page offset
/// adjustment (fixing shifted comic spreads without altering the active `ViewMode`).
#[must_use]
pub fn step_single_page(current: usize, delta: i32, total_pages: usize, loop_nav: bool) -> usize {
    if total_pages <= 1 || delta == 0 {
        return current.min(total_pages.saturating_sub(1));
    }
    let last = total_pages.saturating_sub(1);
    if delta > 0 {
        if current < last {
            return current + 1;
        }
        return if loop_nav { 0 } else { last };
    }
    if current > 0 {
        return current - 1;
    }
    if loop_nav { last } else { 0 }
}

/// Re-aligns `current` anchor onto the new spread parity immediately after toggling `cover_alone`
/// so the user sees `(1,2)(3,4)` switch cleanly to `(0)(1,2)` (or vice versa) without losing place.
#[must_use]
pub fn align_anchor_for_cover_toggle(mode: ViewMode, current: usize, total_pages: usize) -> usize {
    if total_pages == 0 {
        return 0;
    }
    let clamped = current.min(total_pages.saturating_sub(1));
    let Some(cover_alone) = mode.cover_alone() else {
        return clamped;
    };
    if clamped == 0 {
        return 0;
    }
    let target_is_odd = cover_alone;
    let current_is_odd = clamped % 2 == 1;
    if current_is_odd == target_is_odd {
        clamped
    } else {
        clamped.saturating_sub(1)
    }
}

fn last_spread_anchor<F>(mode: ViewMode, total_pages: usize, dim_lookup: &F) -> usize
where
    F: Fn(usize) -> Option<(u32, u32)>,
{
    let last = total_pages.saturating_sub(1);
    let Some(cover_alone) = mode.cover_alone() else {
        return last;
    };
    if last == 0 {
        return 0;
    }
    let prev = last - 1;
    let matches_grid_pair = if cover_alone {
        prev > 0 && !prev.is_multiple_of(2)
    } else {
        prev.is_multiple_of(2)
    };
    let can_pair =
        matches_grid_pair && !is_wide_spread(dim_lookup(prev)) && !is_wide_spread(dim_lookup(last));
    if can_pair { prev } else { last }
}

/// Vertical webtoon/strip layout with prefix-sum offsets and strict viewport culling.
#[derive(Debug, Clone)]
pub struct StripLayout {
    strip_width: f32,
    page_gap: f32,
    default_aspect: f32,
    heights: Vec<f32>,
    prefix_tops: Vec<f32>,
    total_height: f32,
}

impl StripLayout {
    #[must_use]
    pub fn new(page_count: usize, strip_width: f32, page_gap: f32) -> Self {
        let safe_w = strip_width.max(64.0);
        let default_aspect = 1.4;
        let est_h = safe_w * default_aspect;
        let heights = vec![est_h; page_count];
        let mut layout = Self {
            strip_width: safe_w,
            page_gap: page_gap.max(0.0),
            default_aspect,
            heights,
            prefix_tops: Vec::new(),
            total_height: 0.0,
        };
        layout.rebuild_prefix();
        layout
    }

    #[must_use]
    pub fn total_height(&self) -> f32 {
        self.total_height
    }

    #[must_use]
    pub fn page_count(&self) -> usize {
        self.heights.len()
    }

    #[must_use]
    pub fn page_rect_y(&self, index: usize) -> Option<(f32, f32)> {
        let &top = self.prefix_tops.get(index)?;
        let &h = self.heights.get(index)?;
        Some((top, h))
    }

    /// Updates a page's actual measured aspect ratio and returns the vertical delta above `scroll_y`
    /// so the caller can keep the visible viewport anchored without jumping.
    pub fn update_page_dims(
        &mut self,
        index: usize,
        width: u32,
        height: u32,
        current_scroll_y: f32,
    ) -> f32 {
        if width == 0 || height == 0 {
            return 0.0;
        }
        let Some(&old_h) = self.heights.get(index) else {
            return 0.0;
        };
        let Some(&old_top) = self.prefix_tops.get(index) else {
            return 0.0;
        };

        let aspect = (height as f32) / (width as f32);
        let new_h = (self.strip_width * aspect).max(16.0);
        if (new_h - old_h).abs() < 0.5 {
            return 0.0;
        }

        if let Some(slot) = self.heights.get_mut(index) {
            *slot = new_h;
        }
        self.rebuild_prefix();

        if old_top < current_scroll_y {
            new_h - old_h
        } else {
            0.0
        }
    }

    pub fn set_strip_width(&mut self, new_width: f32) {
        let clamped = new_width.max(64.0);
        if (clamped - self.strip_width).abs() < 0.5 {
            return;
        }
        let ratio = clamped / self.strip_width;
        self.strip_width = clamped;
        for h in &mut self.heights {
            *h = (*h * ratio).max(16.0);
        }
        self.rebuild_prefix();
    }

    /// Strictly culls to `[first..=last]` pages intersecting `[scroll_y, scroll_y + viewport_h]`,
    /// expanded by `overscan_pages` on each side.
    #[must_use]
    pub fn visible_range(
        &self,
        scroll_y: f32,
        viewport_h: f32,
        overscan_pages: usize,
    ) -> Option<std::ops::RangeInclusive<usize>> {
        let n = self.heights.len();
        if n == 0 {
            return None;
        }

        let top_y = scroll_y.max(0.0);
        let bot_y = (scroll_y + viewport_h.max(1.0)).max(top_y);

        // First page whose bottom >= top_y.
        let first_vis = self
            .prefix_tops
            .partition_point(|&t| t < top_y)
            .saturating_sub(1);
        let first_vis = first_vis.min(n - 1);

        // Last page whose top <= bot_y.
        let mut last_vis = self
            .prefix_tops
            .partition_point(|&t| t <= bot_y)
            .saturating_sub(1);
        last_vis = last_vis.min(n - 1).max(first_vis);

        let start = first_vis.saturating_sub(overscan_pages);
        let end = last_vis.saturating_add(overscan_pages).min(n - 1);
        Some(start..=end)
    }

    #[must_use]
    pub fn page_at_y(&self, y: f32) -> usize {
        if self.heights.is_empty() {
            return 0;
        }
        let idx = self
            .prefix_tops
            .partition_point(|&t| t <= y.max(0.0))
            .saturating_sub(1);
        idx.min(self.heights.len().saturating_sub(1))
    }

    fn rebuild_prefix(&mut self) {
        self.prefix_tops.clear();
        self.prefix_tops.reserve(self.heights.len());
        let mut cursor = 0.0f32;
        for &h in &self.heights {
            self.prefix_tops.push(cursor);
            cursor += h + self.page_gap;
        }
        self.total_height = if self.heights.is_empty() {
            0.0
        } else {
            (cursor - self.page_gap).max(0.0)
        };
    }

    #[must_use]
    pub fn default_aspect(&self) -> f32 {
        self.default_aspect
    }
}
