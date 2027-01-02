#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, JoinHandle};

use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};

use crate::cache::PageCache;
use crate::cache::thumb_downsample::{ThumbnailFrame, downsample_frame_to_thumbnail};
use crate::decoder::{
    DecodeError, DecodeOptions, DecodedImage, HybridDecoder, ImageDecoder, WicContext,
};
use crate::source::ImageSource;

/// Default maximum edge length (in pixels) for generated thumbnails.
pub const DEFAULT_THUMB_MAX_EDGE: u32 = 224;
/// Default maximum cached thumbnail entries in CPU RAM.
pub const DEFAULT_THUMB_CACHE_MAX_ENTRIES: usize = 128;
/// Default hard CPU RAM ceiling for cached thumbnails (16 MiB).
pub const DEFAULT_THUMB_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;

const THUMB_WORK_QUEUE_CAPACITY: usize = 64;
const THUMB_RESULT_QUEUE_CAPACITY: usize = 64;
const STALE_IN_FLIGHT_CANCEL_THRESHOLD: usize = 4;

/// Cached status for a page thumbnail; `Failed` prevents retry loops on corrupt images.
#[derive(Debug, Clone)]
pub enum ThumbnailState {
    Ready(Arc<ThumbnailFrame>),
    Failed,
}

/// Result produced by a background thumbnail worker.
#[derive(Debug)]
pub struct ThumbnailResult {
    pub generation: u64,
    pub source_id: u64,
    pub index: usize,
    pub outcome: Result<Arc<ThumbnailFrame>, String>,
}

struct ThumbCacheEntry {
    state: ThumbnailState,
    bytes: usize,
    last_touch: u64,
}

/// Strictly bounded CPU thumbnail LRU cache isolated from `PageCache`.
pub struct ThumbnailCache {
    max_entries: usize,
    max_bytes: usize,
    current_bytes: usize,
    tick: u64,
    entries: HashMap<(u64, usize), ThumbCacheEntry>,
}

impl ThumbnailCache {
    #[must_use]
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            current_bytes: 0,
            tick: 0,
            entries: HashMap::new(),
        }
    }

    #[must_use]
    pub const fn max_entries(&self) -> usize {
        self.max_entries
    }

    #[must_use]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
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

    #[must_use]
    pub fn contains(&self, source_id: u64, index: usize) -> bool {
        self.entries.contains_key(&(source_id, index))
    }

    pub fn get(&mut self, source_id: u64, index: usize) -> Option<&ThumbnailState> {
        let entry = self.entries.get_mut(&(source_id, index))?;
        self.tick = self.tick.saturating_add(1);
        entry.last_touch = self.tick;
        Some(&entry.state)
    }

    pub fn insert_ready(
        &mut self,
        source_id: u64,
        index: usize,
        frame: Arc<ThumbnailFrame>,
        pinned: &[(u64, usize)],
    ) {
        let bytes = frame.byte_size();
        self.insert_entry(
            source_id,
            index,
            ThumbnailState::Ready(frame),
            bytes,
            pinned,
        );
    }

    pub fn insert_failed(&mut self, source_id: u64, index: usize, pinned: &[(u64, usize)]) {
        self.insert_entry(source_id, index, ThumbnailState::Failed, 0, pinned);
    }

    fn insert_entry(
        &mut self,
        source_id: u64,
        index: usize,
        state: ThumbnailState,
        bytes: usize,
        pinned: &[(u64, usize)],
    ) {
        let key = (source_id, index);
        if let Some(prev) = self.entries.remove(&key) {
            self.current_bytes = self.current_bytes.saturating_sub(prev.bytes);
        }
        let is_pinned = pinned.contains(&key);
        if !is_pinned && bytes > self.max_bytes {
            return;
        }
        self.tick = self.tick.saturating_add(1);
        self.current_bytes = self.current_bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            ThumbCacheEntry {
                state,
                bytes,
                last_touch: self.tick,
            },
        );
        self.evict_to_limits(pinned);
    }

    pub fn remove_source(&mut self, source_id: u64) {
        self.entries.retain(|&(sid, _), _| sid != source_id);
        self.current_bytes = self.entries.values().map(|e| e.bytes).sum();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.current_bytes = 0;
    }

    fn evict_to_limits(&mut self, pinned: &[(u64, usize)]) {
        while self.entries.len() > self.max_entries || self.current_bytes > self.max_bytes {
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
                self.current_bytes = self.current_bytes.saturating_sub(removed.bytes);
            }
        }
    }
}

enum ThumbnailJobInput {
    FromImage(Arc<DecodedImage>),
    FromSource(Arc<dyn ImageSource>),
}

struct ThumbnailJob {
    generation: u64,
    source_id: u64,
    index: usize,
    max_edge: u32,
    options: DecodeOptions,
    input: ThumbnailJobInput,
}

/// Parameters for scheduling thumbnails around the visible strip window.
#[derive(Clone)]
pub struct ThumbnailScheduleRequest<'a> {
    pub source_id: u64,
    pub source: &'a Arc<dyn ImageSource>,
    pub visible_range: Range<usize>,
    pub focus_index: usize,
    pub overscan: usize,
    pub max_edge: u32,
    pub options: DecodeOptions,
}

/// On-demand bounded background thumbnail generator with generation cancellation and
/// main `PageCache` reuse (zero idle polling, zero work when strip is closed).
pub struct ThumbnailPool {
    generation: Arc<AtomicU64>,
    completed_count: Arc<AtomicU64>,
    cancelled_count: Arc<AtomicU64>,
    job_tx: Option<Sender<ThumbnailJob>>,
    job_rx: Receiver<ThumbnailJob>,
    result_rx: Receiver<ThumbnailResult>,
    workers: Vec<JoinHandle<()>>,
    in_flight: HashSet<(u64, usize)>,
    active_source_id: u64,
}

impl ThumbnailPool {
    #[must_use]
    pub fn new(worker_count: usize, wake_cb: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        let count = worker_count.clamp(1, 2);
        let (job_tx, job_rx) = bounded::<ThumbnailJob>(THUMB_WORK_QUEUE_CAPACITY);
        let (result_tx, result_rx) = bounded::<ThumbnailResult>(THUMB_RESULT_QUEUE_CAPACITY);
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

            let builder = thread::Builder::new().name(format!("swiftview-thumb-{worker_idx}"));
            if let Ok(handle) = builder.spawn(move || {
                thumb_worker_loop(rx, tx, gen_counter, done, cancelled, wake);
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
            active_source_id: 0,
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

    /// Cancels all queued and in-progress thumbnail jobs immediately via generation bump,
    /// draining stale queued jobs so rapid navigation never starves the bounded queue.
    pub fn cancel_all(&mut self) -> u64 {
        self.in_flight.clear();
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

    /// Enqueues a thumbnail generated directly from an already-decoded `PageCache` image
    /// without re-reading disk or archive data.
    pub fn enqueue_from_image(
        &mut self,
        source_id: u64,
        index: usize,
        image: Arc<DecodedImage>,
        max_edge: u32,
    ) -> bool {
        self.enqueue_job(
            source_id,
            index,
            max_edge,
            DecodeOptions::default(),
            ThumbnailJobInput::FromImage(image),
        )
    }

    /// Enqueues a thumbnail decoded on demand from `source`.
    pub fn enqueue_from_source(
        &mut self,
        source_id: u64,
        index: usize,
        source: Arc<dyn ImageSource>,
        max_edge: u32,
        options: DecodeOptions,
    ) -> bool {
        let thumb_opts = DecodeOptions {
            request_hdr: false,
            ..options
        };
        self.enqueue_job(
            source_id,
            index,
            max_edge,
            thumb_opts,
            ThumbnailJobInput::FromSource(source),
        )
    }

    /// Schedules missing thumbnails for `visible_range` plus `overscan` pages on each side,
    /// reusing `page_cache` whenever available and cancelling stale jobs on fast jumps.
    pub fn schedule_window(
        &mut self,
        req: &ThumbnailScheduleRequest<'_>,
        page_cache: &PageCache,
        thumb_cache: &ThumbnailCache,
    ) {
        let total = req.source.len();
        if total == 0 || req.visible_range.is_empty() {
            return;
        }
        let vis_start = req.visible_range.start.min(total);
        let vis_end = req.visible_range.end.min(total);
        if vis_start >= vis_end {
            return;
        }
        let ov_start = vis_start.saturating_sub(req.overscan);
        let ov_end = vis_end.saturating_add(req.overscan).min(total);

        if self.should_cancel_stale(req.source_id, ov_start, ov_end) {
            let _gen = self.cancel_all();
        }
        self.active_source_id = req.source_id;

        let order = build_thumb_order(vis_start..vis_end, req.focus_index, ov_start..ov_end);
        for idx in order {
            if thumb_cache.contains(req.source_id, idx) {
                continue;
            }
            if let Some(img) = page_cache.peek(req.source_id, idx) {
                let _queued = self.enqueue_from_image(req.source_id, idx, img, req.max_edge);
            } else {
                let _queued = self.enqueue_from_source(
                    req.source_id,
                    idx,
                    Arc::clone(req.source),
                    req.max_edge,
                    req.options.clone(),
                );
            }
        }
    }

    /// Drains ready thumbnail results without blocking, dropping stale generations.
    pub fn poll_results(&mut self) -> Vec<ThumbnailResult> {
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

    fn should_cancel_stale(&self, source_id: u64, ov_start: usize, ov_end: usize) -> bool {
        if self.in_flight.is_empty() {
            return false;
        }
        if self.active_source_id != source_id {
            return true;
        }
        let stale_count = self
            .in_flight
            .iter()
            .filter(|&&(sid, idx)| sid != source_id || idx < ov_start || idx >= ov_end)
            .count();
        stale_count > STALE_IN_FLIGHT_CANCEL_THRESHOLD
    }

    fn enqueue_job(
        &mut self,
        source_id: u64,
        index: usize,
        max_edge: u32,
        options: DecodeOptions,
        input: ThumbnailJobInput,
    ) -> bool {
        let Some(tx) = &self.job_tx else {
            return false;
        };
        let key = (source_id, index);
        if self.in_flight.contains(&key) {
            return false;
        }
        let job = ThumbnailJob {
            generation: self.current_generation(),
            source_id,
            index,
            max_edge: max_edge.max(16),
            options,
            input,
        };
        match tx.try_send(job) {
            Ok(()) => {
                self.in_flight.insert(key);
                true
            }
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        }
    }
}

impl Drop for ThumbnailPool {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.job_tx.take();
        for handle in self.workers.drain(..) {
            let _joined = handle.join();
        }
    }
}

fn build_thumb_order(
    visible: Range<usize>,
    focus_index: usize,
    overscan: Range<usize>,
) -> Vec<usize> {
    let center = if visible.contains(&focus_index) {
        focus_index
    } else {
        visible.start + (visible.end - visible.start) / 2
    };
    let mut vis_indices: Vec<usize> = visible.clone().collect();
    vis_indices.sort_by_key(|&idx| (idx.abs_diff(center), idx));

    let mut ov_indices: Vec<usize> = (overscan.start..visible.start)
        .chain(visible.end..overscan.end)
        .collect();
    ov_indices.sort_by_key(|&idx| (idx.abs_diff(center), idx));

    vis_indices.extend(ov_indices);
    vis_indices
}

fn thumb_worker_loop(
    job_rx: Receiver<ThumbnailJob>,
    result_tx: Sender<ThumbnailResult>,
    generation: Arc<AtomicU64>,
    completed_count: Arc<AtomicU64>,
    cancelled_count: Arc<AtomicU64>,
    wake_cb: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    let wic = WicContext::new_mta().ok();
    let decoder = HybridDecoder;

    while let Ok(job) = job_rx.recv() {
        if generation.load(Ordering::Acquire) != job.generation {
            cancelled_count.fetch_add(1, Ordering::Relaxed);
            continue;
        }

        let outcome = run_thumbnail_job(&job, &decoder, wic.as_ref());

        if generation.load(Ordering::Acquire) != job.generation {
            cancelled_count.fetch_add(1, Ordering::Relaxed);
            continue;
        }

        completed_count.fetch_add(1, Ordering::Relaxed);
        let msg = ThumbnailResult {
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
}

fn run_thumbnail_job(
    job: &ThumbnailJob,
    decoder: &HybridDecoder,
    wic: Option<&WicContext>,
) -> Result<Arc<ThumbnailFrame>, String> {
    match &job.input {
        ThumbnailJobInput::FromImage(img) => {
            let frame = img
                .primary_frame()
                .ok_or_else(|| "decoded image has no primary frame".to_owned())?;
            let thumb = downsample_frame_to_thumbnail(frame, job.max_edge)
                .ok_or_else(|| "failed to downsample cached frame".to_owned())?;
            Ok(Arc::new(thumb))
        }
        ThumbnailJobInput::FromSource(source) => {
            let ext = source
                .entries()
                .get(job.index)
                .map(|e| e.extension.as_str());
            let raw = source.read_bytes(job.index).map_err(|e| e.to_string())?;
            let decoded = decoder
                .decode(&raw, ext, job.options.clone(), wic)
                .map_err(|e: DecodeError| e.to_string())?;
            let frame = decoded
                .primary_frame()
                .ok_or_else(|| "decoded image has no primary frame".to_owned())?;
            let thumb = downsample_frame_to_thumbnail(frame, job.max_edge)
                .ok_or_else(|| "failed to downsample thumbnail".to_owned())?;
            Ok(Arc::new(thumb))
        }
    }
}
