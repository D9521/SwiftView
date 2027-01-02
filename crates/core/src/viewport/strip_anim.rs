#![forbid(unsafe_code)]

//! Independent animation frame scheduler for multiple visible animated images in Strip mode.
//! Guarantees zero off-screen work and zero idle wakeups when no animated page is visible.

use std::collections::{HashMap, HashSet};

const MIN_FRAME_DELAY_MS: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StripAnimEntry {
    frame_idx: usize,
    next_due_ms: u64,
}

#[derive(Debug, Default)]
pub struct StripAnimationScheduler {
    active: HashMap<usize, StripAnimEntry>,
}

impl StripAnimationScheduler {
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.active.clear();
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    #[must_use]
    pub fn frame_for(&self, page_idx: usize) -> Option<usize> {
        self.active.get(&page_idx).map(|e| e.frame_idx)
    }

    /// Synchronizes active animated entries with currently visible animated pages:
    /// - Pages leaving the viewport are immediately paused/dropped.
    /// - Newly entering animated pages start at frame 0 scheduled after `initial_delay_ms`.
    ///
    /// Returns the shortest wait duration in ms until the next frame due, or `None` if idle.
    pub fn sync_visible(&mut self, visible_animated: &[(usize, u32)], now_ms: u64) -> Option<u32> {
        if visible_animated.is_empty() {
            self.active.clear();
            return None;
        }

        let keep: HashSet<usize> = visible_animated.iter().map(|&(idx, _)| idx).collect();
        self.active.retain(|idx, _| keep.contains(idx));

        for &(page_idx, delay_ms) in visible_animated {
            let safe_delay = u64::from(delay_ms.max(MIN_FRAME_DELAY_MS));
            self.active.entry(page_idx).or_insert(StripAnimEntry {
                frame_idx: 0,
                next_due_ms: now_ms.saturating_add(safe_delay),
            });
        }
        self.next_timer_delay_ms(now_ms)
    }

    /// Advances every active page whose deadline has elapsed.
    /// `meta_lookup(page_idx, next_frame_idx)` returns `Some((frame_count, next_frame_delay_ms))`.
    /// Returns `(any_frame_changed, next_timer_delay_ms)`.
    pub fn tick<F>(&mut self, now_ms: u64, mut meta_lookup: F) -> (bool, Option<u32>)
    where
        F: FnMut(usize, usize) -> Option<(usize, u32)>,
    {
        if self.active.is_empty() {
            return (false, None);
        }

        let mut changed = false;
        let mut stale = Vec::new();

        for (&page_idx, entry) in &mut self.active {
            if now_ms < entry.next_due_ms {
                continue;
            }
            let Some((count, _)) = meta_lookup(page_idx, entry.frame_idx) else {
                stale.push(page_idx);
                continue;
            };
            if count <= 1 {
                stale.push(page_idx);
                continue;
            }
            let next_idx = (entry.frame_idx + 1) % count;
            let delay = meta_lookup(page_idx, next_idx)
                .map_or(100, |(_, d)| d)
                .max(MIN_FRAME_DELAY_MS);
            entry.frame_idx = next_idx;
            entry.next_due_ms = now_ms.saturating_add(u64::from(delay));
            changed = true;
        }

        for idx in stale {
            self.active.remove(&idx);
        }
        (changed, self.next_timer_delay_ms(now_ms))
    }

    /// Re-anchors all active due timestamps after returning from minimized/paused state.
    pub fn resume_at(&mut self, now_ms: u64) -> Option<u32> {
        for entry in self.active.values_mut() {
            if entry.next_due_ms <= now_ms {
                entry.next_due_ms = now_ms.saturating_add(u64::from(MIN_FRAME_DELAY_MS));
            }
        }
        self.next_timer_delay_ms(now_ms)
    }

    #[must_use]
    pub fn next_timer_delay_ms(&self, now_ms: u64) -> Option<u32> {
        let earliest = self.active.values().map(|e| e.next_due_ms).min()?;
        let wait = earliest
            .saturating_sub(now_ms)
            .max(u64::from(MIN_FRAME_DELAY_MS));
        Some(u32::try_from(wait).unwrap_or(u32::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_cadences_advance_without_interfering() {
        let mut sched = StripAnimationScheduler::new();
        let next = sched.sync_visible(&[(1, 50), (3, 120)], 1000);
        assert_eq!(next, Some(50));
        assert_eq!(sched.frame_for(1), Some(0));
        assert_eq!(sched.frame_for(3), Some(0));

        // At t=1050 only page 1 advances; page 3 stays on frame 0.
        let (changed, wait) = sched.tick(1050, |page, _| match page {
            1 => Some((4, 50)),
            3 => Some((2, 120)),
            _ => None,
        });
        assert!(changed);
        assert_eq!(sched.frame_for(1), Some(1));
        assert_eq!(sched.frame_for(3), Some(0));
        assert_eq!(wait, Some(50));

        // At t=1120 both page 1 (due 1100) and page 3 (due 1120) advance.
        let (changed2, _) = sched.tick(1120, |page, _| match page {
            1 => Some((4, 50)),
            3 => Some((2, 120)),
            _ => None,
        });
        assert!(changed2);
        assert_eq!(sched.frame_for(1), Some(2));
        assert_eq!(sched.frame_for(3), Some(1));
    }

    #[test]
    fn leaving_viewport_stops_tracking_and_returns_none_when_empty() {
        let mut sched = StripAnimationScheduler::new();
        assert!(sched.sync_visible(&[(2, 40)], 100).is_some());
        assert_eq!(sched.sync_visible(&[], 200), None);
        assert!(sched.is_empty());
        assert_eq!(sched.frame_for(2), None);
    }
}
