//! On-demand thumbnail strip orchestration, main `PageCache` reuse, wheel scrolling,
//! and strict GPU/CPU lifecycle cleanup for `AppController`.

use std::ops::Range;
use std::sync::Arc;

use swiftview_core::cache::{DEFAULT_THUMB_MAX_EDGE, ThumbnailPool, ThumbnailScheduleRequest};
use swiftview_core::decoder::DecodedImage;
use swiftview_core::viewport::AlignOnOpen;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::{AppController, WM_APP_THUMB_READY};
use crate::overlay::{BASE_PILL_H_DIP, PILL_MARGIN_BOTTOM_DIP, TITLEBAR_H_DIP, TOOLBAR_H_DIP};
use crate::thumb_strip::{THUMB_OVERSCAN_PAGES, compute_thumb_strip_layout};

impl AppController {
    /// Toggles the bottom thumbnail strip with zero background work or GPU retention when closed.
    pub fn set_show_thumbs(&mut self, show: bool) {
        if self.show_thumbs == show {
            return;
        }
        self.show_thumbs = show;
        self.thumb_scroll_start = None;
        if show {
            self.schedule_visible_thumbnails();
        } else {
            if let Some(pool) = &mut self.thumb_pool {
                let _gen = pool.cancel_all();
            }
            self.thumb_gpu_cache.clear();
            self.gfx.flush_deferred_releases();
        }
        self.invalidate();
    }

    /// Jumps to a clicked thumbnail while keeping the strip scroll position steady if already visible.
    pub fn navigate_from_thumb_click(&mut self, index: usize) {
        let keep_scroll = self.thumb_scroll_start.filter(|_| {
            self.last_layout
                .as_ref()
                .and_then(|l| l.thumb_strip.as_ref())
                .is_some_and(|s| s.visible_range().contains(&index))
        });
        self.navigate_to(index, AlignOnOpen::Top);
        if keep_scroll.is_some() {
            self.thumb_scroll_start = keep_scroll;
            if self.show_thumbs {
                self.schedule_visible_thumbnails();
            }
        }
    }

    /// Scrolls the thumbnail strip horizontally using mouse-wheel notches over the strip area.
    pub fn scroll_thumb_strip_by_wheel(&mut self, wheel_delta: i32) -> bool {
        if !self.show_thumbs {
            return false;
        }
        let Some(strip) = self
            .last_layout
            .as_ref()
            .and_then(|l| l.thumb_strip.as_ref())
        else {
            return false;
        };
        let next_start = strip.scroll_start_after_wheel(wheel_delta);
        self.thumb_scroll_start = Some(next_start);
        self.schedule_visible_thumbnails();
        self.invalidate();
        true
    }

    /// Lazily spawns the bounded thumbnail pool and schedules only visible + overscan missing pages.
    pub fn schedule_visible_thumbnails(&mut self) {
        if !self.show_thumbs || self.is_minimized {
            return;
        }
        let Some(src) = &self.source else {
            return;
        };
        let Some(visible_range) = self.current_thumb_visible_range(src.len()) else {
            return;
        };
        let opts = self.decode_options();
        let hwnd = self.hwnd;
        let pool = self
            .thumb_pool
            .get_or_insert_with(|| ThumbnailPool::new(2, Some(make_thumb_wake_cb(hwnd))));
        let req = ThumbnailScheduleRequest {
            source_id: self.source_id,
            source: src,
            visible_range,
            focus_index: self.current_index,
            overscan: THUMB_OVERSCAN_PAGES,
            max_edge: DEFAULT_THUMB_MAX_EDGE,
            options: opts,
        };
        pool.schedule_window(&req, &self.page_cache, &self.thumb_cache);
    }

    /// Immediately reuses a freshly decoded main `PageCache` image if its thumbnail is needed now.
    pub(super) fn maybe_enqueue_decoded_thumb(
        &mut self,
        source_id: u64,
        index: usize,
        image: Arc<DecodedImage>,
    ) {
        if !self.show_thumbs
            || self.is_minimized
            || source_id != self.source_id
            || self.thumb_cache.contains(source_id, index)
        {
            return;
        }
        let Some(src) = &self.source else {
            return;
        };
        let Some(vis) = self.current_thumb_visible_range(src.len()) else {
            return;
        };
        let ov_start = vis.start.saturating_sub(THUMB_OVERSCAN_PAGES);
        let ov_end = vis.end.saturating_add(THUMB_OVERSCAN_PAGES).min(src.len());
        if index < ov_start || index >= ov_end {
            return;
        }
        let hwnd = self.hwnd;
        let pool = self
            .thumb_pool
            .get_or_insert_with(|| ThumbnailPool::new(2, Some(make_thumb_wake_cb(hwnd))));
        let _queued = pool.enqueue_from_image(source_id, index, image, DEFAULT_THUMB_MAX_EDGE);
    }

    /// Drains ready background thumbnails into `ThumbnailCache` and requests a redraw.
    pub fn on_thumb_ready(&mut self) {
        let Some(pool) = &mut self.thumb_pool else {
            return;
        };
        let results = pool.poll_results();
        if results.is_empty() || !self.show_thumbs {
            return;
        }
        let pinned = self.visible_thumb_pinned_keys();
        let mut updated = false;
        for res in results {
            if res.source_id != self.source_id {
                continue;
            }
            match res.outcome {
                Ok(frame) => {
                    self.thumb_cache
                        .insert_ready(res.source_id, res.index, frame, &pinned);
                }
                Err(_) => {
                    self.thumb_cache
                        .insert_failed(res.source_id, res.index, &pinned);
                }
            }
            updated = true;
        }
        if updated {
            self.invalidate();
        }
    }

    pub(super) fn clear_thumb_resources_for_source(&mut self, prev_source_id: u64) {
        self.thumb_cache.remove_source(prev_source_id);
        self.thumb_gpu_cache.remove_source(prev_source_id);
        self.thumb_scroll_start = None;
        if let Some(pool) = &mut self.thumb_pool {
            let _gen = pool.cancel_all();
        }
    }

    pub(super) fn release_thumb_gpu_on_minimize(&mut self) {
        if let Some(pool) = &mut self.thumb_pool {
            let _gen = pool.cancel_all();
        }
        self.thumb_gpu_cache.clear();
    }

    fn current_thumb_visible_range(&self, total_pages: usize) -> Option<Range<usize>> {
        let (w_dip, h_dip) = self.target.size_dip();
        let top_clearance = if self.is_fullscreen {
            TOOLBAR_H_DIP
        } else {
            TITLEBAR_H_DIP + TOOLBAR_H_DIP
        };
        let pill_top = (h_dip - BASE_PILL_H_DIP - PILL_MARGIN_BOTTOM_DIP).max(top_clearance + 8.0);
        let layout = compute_thumb_strip_layout(
            w_dip,
            top_clearance,
            pill_top,
            self.current_index,
            total_pages,
            self.thumb_scroll_start,
        )?;
        Some(layout.visible_range())
    }

    fn visible_thumb_pinned_keys(&self) -> Vec<(u64, usize)> {
        let Some(src) = &self.source else {
            return Vec::new();
        };
        let Some(range) = self.current_thumb_visible_range(src.len()) else {
            return Vec::new();
        };
        range.map(|idx| (self.source_id, idx)).collect()
    }
}

fn make_thumb_wake_cb(hwnd: HWND) -> Arc<dyn Fn() + Send + Sync> {
    let hwnd_raw = hwnd.0 as usize;
    Arc::new(move || {
        let h = HWND(hwnd_raw as *mut core::ffi::c_void);
        // SAFETY: Posting asynchronous `WM_APP_THUMB_READY` wakes the UI loop without polling.
        let _ok = unsafe { PostMessageW(Some(h), WM_APP_THUMB_READY, WPARAM(0), LPARAM(0)) };
    })
}
