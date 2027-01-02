#![forbid(unsafe_code)]

pub mod thumb_downsample;
pub mod thumbnails;

pub use thumb_downsample::{
    ThumbnailFrame, compute_thumb_dimensions, downsample_frame_to_thumbnail,
};
pub use thumbnails::{
    DEFAULT_THUMB_CACHE_MAX_BYTES, DEFAULT_THUMB_CACHE_MAX_ENTRIES, DEFAULT_THUMB_MAX_EDGE,
    ThumbnailCache, ThumbnailPool, ThumbnailResult, ThumbnailScheduleRequest, ThumbnailState,
};

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, JoinHandle};

use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};

use crate::decoder::{
    DecodeError, DecodeOptions, DecodedImage, HybridDecoder, ImageDecoder, WicContext,
};
use crate::source::ImageSource;

const WORK_QUEUE_CAPACITY: usize = 32;
const RESULT_QUEUE_CAPACITY: usize = 32;

struct CacheEntry {
    image: Arc<DecodedImage>,
    cpu_bytes: usize,
    gpu_bytes: usize,
    last_touch: u64,
}

impl CacheEntry {
    fn total_bytes(&self) -> usize {
        self.cpu_bytes.saturating_add(self.gpu_bytes)
    }
}

/// Strict byte-budgeted LRU page cache keyed by `(source_id, page_index)`.
pub struct PageCache {
    budget_bytes: usize,
    current_bytes: usize,
    tick: u64,
    entries: HashMap<(u64, usize), CacheEntry>,
}

impl PageCache {
    #[must_use]
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            current_bytes: 0,
            tick: 0,
            entries: HashMap::new(),
        }
    }

    #[must_use]
    pub const fn budget_bytes(&self) -> usize {
        self.budget_bytes
    }

    #[must_use]
    pub const fn current_bytes(&self) -> usize {
        self.current_bytes
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn set_budget_bytes(&mut self, budget_bytes: usize, pinned: &[(u64, usize)]) {
        self.budget_bytes = budget_bytes;
        self.evict_to_budget(pinned);
    }

    pub fn get(&mut self, source_id: u64, index: usize) -> Option<Arc<DecodedImage>> {
        let entry = self.entries.get_mut(&(source_id, index))?;
        self.tick = self.tick.saturating_add(1);
        entry.last_touch = self.tick;
        Some(Arc::clone(&entry.image))
    }

    #[must_use]
    pub fn contains(&self, source_id: u64, index: usize) -> bool {
        self.entries.contains_key(&(source_id, index))
    }

    /// Returns a cached image without mutating LRU recency (used for thumbnail reuse).
    #[must_use]
    pub fn peek(&self, source_id: u64, index: usize) -> Option<Arc<DecodedImage>> {
        self.entries
            .get(&(source_id, index))
            .map(|entry| Arc::clone(&entry.image))
    }

    pub fn insert(
        &mut self,
        source_id: u64,
        index: usize,
        image: Arc<DecodedImage>,
        pinned: &[(u64, usize)],
    ) {
        let cpu_bytes = image.byte_size();
        if let Some(prev) = self.entries.remove(&(source_id, index)) {
            self.current_bytes = self.current_bytes.saturating_sub(prev.total_bytes());
        }

        // Reject inserting an unpinned page that alone exceeds the budget.
        let is_pinned = pinned.contains(&(source_id, index));
        if !is_pinned && cpu_bytes > self.budget_bytes {
            return;
        }

        self.tick = self.tick.saturating_add(1);
        let entry = CacheEntry {
            image,
            cpu_bytes,
            gpu_bytes: 0,
            last_touch: self.tick,
        };
        self.current_bytes = self.current_bytes.saturating_add(entry.total_bytes());
        self.entries.insert((source_id, index), entry);
        self.evict_to_budget(pinned);
    }

    /// Updates accounted GPU texture bytes for an existing cached page.
    pub fn set_gpu_bytes(
        &mut self,
        source_id: u64,
        index: usize,
        gpu_bytes: usize,
        pinned: &[(u64, usize)],
    ) {
        let Some(entry) = self.entries.get_mut(&(source_id, index)) else {
            return;
        };
        self.current_bytes = self.current_bytes.saturating_sub(entry.gpu_bytes);
        entry.gpu_bytes = gpu_bytes;
        self.current_bytes = self.current_bytes.saturating_add(gpu_bytes);
        self.evict_to_budget(pinned);
    }

    pub fn remove_source(&mut self, source_id: u64) {
        let keys: Vec<(u64, usize)> = self
            .entries
            .keys()
            .copied()
            .filter(|&(sid, _)| sid == source_id)
            .collect();
        for key in keys {
            if let Some(removed) = self.entries.remove(&key) {
                self.current_bytes = self.current_bytes.saturating_sub(removed.total_bytes());
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.current_bytes = 0;
    }

    /// Releases all non-pinned preloaded pages (e.g. when the window is minimized)
    /// while keeping active pinned page(s) ready for instant restore.
    pub fn trim_keep_pinned(&mut self, pinned: &[(u64, usize)]) {
        let victims: Vec<(u64, usize)> = self
            .entries
            .keys()
            .copied()
            .filter(|k| !pinned.contains(k))
            .collect();
        for key in victims {
            if let Some(removed) = self.entries.remove(&key) {
                self.current_bytes = self.current_bytes.saturating_sub(removed.total_bytes());
            }
        }
    }

    fn evict_to_budget(&mut self, pinned: &[(u64, usize)]) {
        while self.current_bytes > self.budget_bytes {
            let victim = self
                .entries
                .iter()
                .filter(|(key, _)| !pinned.contains(key))
                .min_by_key(|(_, entry)| entry.last_touch)
                .map(|(&key, _)| key);

            let Some(victim_key) = victim else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim_key) {
                self.current_bytes = self.current_bytes.saturating_sub(removed.total_bytes());
            }
        }
    }
}

#[derive(Debug)]
pub struct DecodeResult {
    pub generation: u64,
    pub source_id: u64,
    pub index: usize,
    pub outcome: Result<Arc<DecodedImage>, String>,
}

struct DecodeJob {
    generation: u64,
    source_id: u64,
    index: usize,
    source: Arc<dyn ImageSource>,
    options: DecodeOptions,
}

/// Bounded worker-pool preloader with `AtomicU64` generation cancellation and MTA WIC isolation.
pub struct PreloadPool {
    generation: Arc<AtomicU64>,
    completed_count: Arc<AtomicU64>,
    cancelled_count: Arc<AtomicU64>,
    job_tx: Option<Sender<DecodeJob>>,
    job_rx: Receiver<DecodeJob>,
    result_rx: Receiver<DecodeResult>,
    workers: Vec<JoinHandle<()>>,
    in_flight: HashSet<(u64, usize)>,
    pending_order: VecDeque<(u64, usize)>,
}

#[derive(Debug, Clone, Copy)]
pub struct PreloadWindow {
    pub center: usize,
    pub before: usize,
    pub after: usize,
}

impl PreloadPool {
    #[must_use]
    pub fn new(worker_count: usize, wake_cb: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        let count = worker_count.clamp(2, 4);
        let (job_tx, job_rx) = bounded::<DecodeJob>(WORK_QUEUE_CAPACITY);
        let (result_tx, result_rx) = bounded::<DecodeResult>(RESULT_QUEUE_CAPACITY);
        let generation = Arc::new(AtomicU64::new(1));
        let completed_count = Arc::new(AtomicU64::new(0));
        let cancelled_count = Arc::new(AtomicU64::new(0));

        let mut workers = Vec::with_capacity(count);
        for worker_idx in 0..count {
            let rx = job_rx.clone();
            let tx = result_tx.clone();
            let gen_counter = Arc::clone(&generation);
            let done = Arc::clone(&completed_count);
            let cancelled = Arc::clone(&cancelled_count);
            let wake = wake_cb.clone();

            let builder = thread::Builder::new().name(format!("swiftview-dec-{worker_idx}"));
            if let Ok(handle) = builder.spawn(move || {
                worker_loop(rx, tx, gen_counter, done, cancelled, wake);
            }) {
                workers.push(handle);
            }
        }

        Self {
            generation,
            completed_count,
            cancelled_count,
            job_tx: Some(job_tx),
            job_rx,
            result_rx,
            workers,
            in_flight: HashSet::new(),
            pending_order: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn completed_count(&self) -> u64 {
        self.completed_count.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn cancelled_count(&self) -> u64 {
        self.cancelled_count.load(Ordering::Relaxed)
    }

    /// Bumps generation and drains stale queued jobs so rapid page turns never hit a full queue.
    pub fn advance_generation(&mut self) -> u64 {
        self.in_flight.clear();
        self.pending_order.clear();
        let next = self
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .saturating_add(1);
        let mut drained = 0u64;
        while self.job_rx.try_recv().is_ok() {
            drained = drained.saturating_add(1);
        }
        if drained > 0 {
            self.cancelled_count.fetch_add(drained, Ordering::Relaxed);
        }
        next
    }

    /// Enqueues a single page if not already in-flight under the current generation.
    pub fn enqueue(
        &mut self,
        source_id: u64,
        source: Arc<dyn ImageSource>,
        index: usize,
        options: DecodeOptions,
    ) -> bool {
        let Some(tx) = &self.job_tx else {
            return false;
        };
        let key = (source_id, index);
        if self.in_flight.contains(&key) {
            return false;
        }
        let job = DecodeJob {
            generation: self.current_generation(),
            source_id,
            index,
            source,
            options,
        };
        match tx.try_send(job) {
            Ok(()) => {
                self.in_flight.insert(key);
                self.pending_order.push_back(key);
                true
            }
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        }
    }

    /// Computes priority preload order `[center, center+1, center-1, center+2, ...]`
    /// covering `[center - before ..= center + after]` and schedules missing pages.
    pub fn schedule_window(
        &mut self,
        source_id: u64,
        source: &Arc<dyn ImageSource>,
        window: PreloadWindow,
        options: DecodeOptions,
        cache: &PageCache,
    ) {
        let total = source.len();
        if total == 0 || window.center >= total {
            return;
        }

        let order = build_preload_order(window.center, window.before, window.after, total);
        for idx in order {
            if cache.contains(source_id, idx) {
                continue;
            }
            let _queued = self.enqueue(source_id, Arc::clone(source), idx, options.clone());
        }
    }

    /// Drains ready decode results without blocking.
    pub fn poll_results(&mut self) -> Vec<DecodeResult> {
        let mut results = Vec::new();
        let active_gen = self.current_generation();
        while let Ok(res) = self.result_rx.try_recv() {
            self.in_flight.remove(&(res.source_id, res.index));
            if res.generation == active_gen {
                results.push(res);
            }
        }
        results
    }
}

impl Drop for PreloadPool {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.job_tx.take();
        for handle in self.workers.drain(..) {
            let _joined = handle.join();
        }
    }
}

fn build_preload_order(center: usize, before: usize, after: usize, total: usize) -> Vec<usize> {
    let mut order = Vec::with_capacity(1 + before + after);
    order.push(center);
    let max_dist = before.max(after);
    for dist in 1..=max_dist {
        if dist <= after {
            let next = center.saturating_add(dist);
            if next < total {
                order.push(next);
            }
        }
        if dist <= before
            && let Some(prev) = center.checked_sub(dist)
        {
            order.push(prev);
        }
    }
    order
}

fn worker_loop(
    job_rx: Receiver<DecodeJob>,
    result_tx: Sender<DecodeResult>,
    generation: Arc<AtomicU64>,
    completed_count: Arc<AtomicU64>,
    cancelled_count: Arc<AtomicU64>,
    wake_cb: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    // Each decoder worker initializes its own MTA COM apartment and thread-private WIC factory.
    let wic = WicContext::new_mta().ok();
    let decoder = HybridDecoder;

    while let Ok(job) = job_rx.recv() {
        if generation.load(Ordering::Acquire) != job.generation {
            cancelled_count.fetch_add(1, Ordering::Relaxed);
            continue;
        }

        let outcome = decode_job(&job, &decoder, wic.as_ref());

        if generation.load(Ordering::Acquire) != job.generation {
            cancelled_count.fetch_add(1, Ordering::Relaxed);
            continue;
        }

        completed_count.fetch_add(1, Ordering::Relaxed);
        let msg = DecodeResult {
            generation: job.generation,
            source_id: job.source_id,
            index: job.index,
            outcome,
        };
        if result_tx.send(msg).is_err() {
            break;
        }
        if let Some(cb) = &wake_cb {
            cb();
        }
    }
    // `wic` drops here, calling `CoUninitialize()` cleanly before worker thread exits.
}

fn decode_job(
    job: &DecodeJob,
    decoder: &HybridDecoder,
    wic: Option<&WicContext>,
) -> Result<Arc<DecodedImage>, String> {
    let ext = job
        .source
        .entries()
        .get(job.index)
        .map(|e| e.extension.as_str());
    let raw = job
        .source
        .read_bytes(job.index)
        .map_err(|e| e.to_string())?;
    let decoded = decoder
        .decode(&raw, ext, job.options.clone(), wic)
        .map_err(|e: DecodeError| e.to_string())?;
    Ok(Arc::new(decoded))
}
