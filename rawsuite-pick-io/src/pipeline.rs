//! Multicore image decoding pipeline with byte-budgeted LRU caches, visible-first
//! thumbnail priority queue, generation-cancelled main decoding, directional lookahead
//! prefetching, heavy-decode concurrency gating, and lazy background EXIF hydration.

use crate::decoder::{decode_main_image_with_scale, decode_thumbnail};
use crate::scanner::extract_exif_summary;
use crossbeam_channel::{Receiver, Sender, unbounded};
use lru::LruCache;
use parking_lot::{Condvar, Mutex, RwLock};
use rawsuite_pick_core::model::{DecodeTier, DecodedFrame, ExifSummary};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};

/// Hard RAM cap for decoded 320px thumbnails (256 MB ≈ ~950 RGBA thumbnails; disk cache reloads evicted ones in <1 ms).
pub const MAX_THUMB_RAM_BYTES: usize = 256 * 1024 * 1024;
/// Hard RAM cap for main Preview / FullRes / FullRaw frames across all tabs (768 MB ≈ ~28 previews or 3 61 MP frames).
pub const MAX_MAIN_RAM_BYTES: usize = 768 * 1024 * 1024;
/// Maximum concurrent 61 MP FullRes / FullRaw decodes to cap transient decode spikes under ~500 MB.
const MAX_CONCURRENT_HEAVY_DECODES: usize = 2;

/// Byte-budgeted LRU cache preventing unbounded RAM growth across 25,000+ 61 MP RAW workflows.
pub struct ByteLruCache<K: Eq + Hash> {
    lru: LruCache<K, DecodedFrame>,
    current_bytes: usize,
    max_bytes: usize,
}

impl<K: Eq + Hash + Clone> ByteLruCache<K> {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            lru: LruCache::new(NonZeroUsize::new(4096).expect("non-zero")),
            current_bytes: 0,
            max_bytes,
        }
    }

    pub fn contains(&self, key: &K) -> bool {
        self.lru.contains(key)
    }

    pub fn get(&mut self, key: &K) -> Option<DecodedFrame> {
        self.lru.get(key).cloned()
    }

    pub fn put(&mut self, key: K, frame: DecodedFrame) {
        let bytes = frame.byte_size();
        if let Some(prev) = self.lru.pop(&key) {
            self.current_bytes = self.current_bytes.saturating_sub(prev.byte_size());
        }
        while !self.lru.is_empty() && self.current_bytes + bytes > self.max_bytes {
            if let Some((_, evicted)) = self.lru.pop_lru() {
                self.current_bytes = self.current_bytes.saturating_sub(evicted.byte_size());
            } else {
                break;
            }
        }
        self.current_bytes += bytes;
        if let Some((_, displaced)) = self.lru.push(key, frame) {
            self.current_bytes = self.current_bytes.saturating_sub(displaced.byte_size());
        }
    }

    pub fn pop(&mut self, key: &K) {
        if let Some(removed) = self.lru.pop(key) {
            self.current_bytes = self.current_bytes.saturating_sub(removed.byte_size());
        }
    }

    pub fn remove_where(&mut self, mut predicate: impl FnMut(&K) -> bool) {
        let keys: Vec<K> = self
            .lru
            .iter()
            .filter(|(k, _)| predicate(k))
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            self.pop(&key);
        }
    }

    pub fn current_bytes(&self) -> usize {
        self.current_bytes
    }
}

/// Message returned from background worker pools to the UI thread.
pub enum PipelineEvent {
    ThumbnailReady(DecodedFrame),
    MainFrameReady {
        generation: u64,
        frame: DecodedFrame,
    },
    MainFrameError {
        generation: u64,
        path: PathBuf,
        tier: DecodeTier,
        error: String,
    },
    ExifReady {
        tab_id: u64,
        updates: Vec<(PathBuf, ExifSummary)>,
    },
}

#[derive(Clone)]
struct ThumbTask {
    index: usize,
    epoch: u64,
    path: PathBuf,
    fingerprint: String,
}

#[derive(Default)]
struct ThumbQueueState {
    pending: VecDeque<ThumbTask>,
    in_flight: HashSet<PathBuf>,
    visible_start: usize,
    visible_end: usize,
    epoch: u64,
    shutdown: bool,
}

#[derive(Clone)]
struct MainTask {
    generation: u64,
    priority: u8,
    path: PathBuf,
    tier: DecodeTier,
    max_gpu_dim: u32,
    preview_cap: u32,
    cancel_flag: Arc<AtomicBool>,
}

#[derive(Default)]
struct MainQueueState {
    pending: VecDeque<MainTask>,
    in_flight: HashMap<(PathBuf, DecodeTier), Arc<AtomicBool>>,
    shutdown: bool,
}

#[derive(Clone)]
struct ExifBatchTask {
    tab_id: u64,
    epoch: u64,
    items: Vec<(PathBuf, bool)>,
}

#[derive(Default)]
struct ExifQueueState {
    pending: VecDeque<ExifBatchTask>,
    epoch: u64,
    shutdown: bool,
}

struct HeavyPermit<'a> {
    gate: &'a (Mutex<usize>, Condvar),
}

impl<'a> HeavyPermit<'a> {
    fn acquire(gate: &'a (Mutex<usize>, Condvar)) -> Self {
        let (lock, cvar) = gate;
        let mut active = lock.lock();
        while *active >= MAX_CONCURRENT_HEAVY_DECODES {
            cvar.wait(&mut active);
        }
        *active += 1;
        Self { gate }
    }
}

impl Drop for HeavyPermit<'_> {
    fn drop(&mut self) {
        let (lock, cvar) = self.gate;
        let mut active = lock.lock();
        *active = active.saturating_sub(1);
        cvar.notify_one();
    }
}

/// High-throughput, memory-bounded multicore decoding coordinator shared across all folder tabs.
pub struct ImagePipeline {
    thumb_queue: Arc<(Mutex<ThumbQueueState>, Condvar)>,
    main_queue: Arc<(Mutex<MainQueueState>, Condvar)>,
    exif_queue: Arc<(Mutex<ExifQueueState>, Condvar)>,
    _heavy_gate: Arc<(Mutex<usize>, Condvar)>,
    event_rx: Receiver<PipelineEvent>,
    thumb_cache: Arc<RwLock<ByteLruCache<PathBuf>>>,
    main_cache: Arc<RwLock<ByteLruCache<(PathBuf, DecodeTier)>>>,
    thumb_bytes_mirror: Arc<AtomicUsize>,
    main_bytes_mirror: Arc<AtomicUsize>,
    active_generation: Arc<AtomicU64>,
    raw_scale_pct: Arc<AtomicU8>,
    current_cancel: Mutex<Option<Arc<AtomicBool>>>,
    lookahead_cancel: Mutex<Option<Arc<AtomicBool>>>,
    worker_count_total: usize,
}

impl ImagePipeline {
    pub fn new(
        egui_ctx: eframe::egui::Context,
        thumb_cache_dir: Option<PathBuf>,
        thumb_max_edge: u32,
    ) -> Self {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let thumb_threads = (cpus / 2).clamp(2, 8);
        let main_threads = (cpus / 2).clamp(2, 6);

        let (event_tx, event_rx) = unbounded::<PipelineEvent>();
        let thumb_queue = Arc::new((Mutex::new(ThumbQueueState::default()), Condvar::new()));
        let main_queue = Arc::new((Mutex::new(MainQueueState::default()), Condvar::new()));
        let exif_queue = Arc::new((Mutex::new(ExifQueueState::default()), Condvar::new()));
        let heavy_gate = Arc::new((Mutex::new(0usize), Condvar::new()));

        let thumb_cache = Arc::new(RwLock::new(ByteLruCache::new(MAX_THUMB_RAM_BYTES)));
        let main_cache = Arc::new(RwLock::new(ByteLruCache::new(MAX_MAIN_RAM_BYTES)));
        let thumb_bytes_mirror = Arc::new(AtomicUsize::new(0));
        let main_bytes_mirror = Arc::new(AtomicUsize::new(0));
        let active_generation = Arc::new(AtomicU64::new(1));
        let raw_scale_pct = Arc::new(AtomicU8::new(100));

        for worker_id in 0..thumb_threads {
            let queue = Arc::clone(&thumb_queue);
            let tx = event_tx.clone();
            let cache = Arc::clone(&thumb_cache);
            let mirror = Arc::clone(&thumb_bytes_mirror);
            let ctx = egui_ctx.clone();
            let disk_dir = thumb_cache_dir.clone();

            std::thread::Builder::new()
                .name(format!("sc-thumb-{worker_id}"))
                .spawn(move || {
                    Self::thumb_worker_loop(queue, tx, cache, mirror, ctx, disk_dir, thumb_max_edge)
                })
                .expect("spawn thumb worker");
        }

        for worker_id in 0..main_threads {
            let queue = Arc::clone(&main_queue);
            let gate = Arc::clone(&heavy_gate);
            let tx = event_tx.clone();
            let cache = Arc::clone(&main_cache);
            let mirror = Arc::clone(&main_bytes_mirror);
            let ctx = egui_ctx.clone();
            let gen_ref = Arc::clone(&active_generation);
            let scale_ref = Arc::clone(&raw_scale_pct);

            std::thread::Builder::new()
                .name(format!("sc-main-{worker_id}"))
                .spawn(move || {
                    Self::main_worker_loop(queue, gate, tx, cache, mirror, ctx, gen_ref, scale_ref)
                })
                .expect("spawn main worker");
        }

        // Gentle background EXIF hydration worker (256 KB header reads, never competes with UI/main).
        {
            let queue = Arc::clone(&exif_queue);
            let tx = event_tx;
            let ctx = egui_ctx;
            std::thread::Builder::new()
                .name("sc-exif-bg".to_string())
                .spawn(move || Self::exif_worker_loop(queue, tx, ctx))
                .expect("spawn exif worker");
        }

        Self {
            thumb_queue,
            main_queue,
            exif_queue,
            _heavy_gate: heavy_gate,
            event_rx,
            thumb_cache,
            main_cache,
            thumb_bytes_mirror,
            main_bytes_mirror,
            active_generation,
            raw_scale_pct,
            current_cancel: Mutex::new(None),
            lookahead_cancel: Mutex::new(None),
            worker_count_total: thumb_threads + main_threads + 1,
        }
    }

    pub fn worker_count(&self) -> usize {
        self.worker_count_total
    }

    pub fn thumb_ram_bytes(&self) -> usize {
        self.thumb_bytes_mirror.load(Ordering::Relaxed)
    }

    pub fn main_ram_bytes(&self) -> usize {
        self.main_bytes_mirror.load(Ordering::Relaxed)
    }

    pub fn poll_events(&self) -> Vec<PipelineEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.event_rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub fn get_cached_thumbnail(&self, path: &PathBuf) -> Option<DecodedFrame> {
        self.thumb_cache.write().get(path)
    }

    pub fn get_cached_main(&self, path: &Path, tier: DecodeTier) -> Option<DecodedFrame> {
        self.main_cache.write().get(&(path.to_path_buf(), tier))
    }

    /// Resets active queues when switching tabs or folders while preserving shared bounded RAM caches.
    pub fn reset_active_queues(&self) -> u64 {
        let new_epoch = {
            let (lock, _) = &*self.thumb_queue;
            let mut state = lock.lock();
            state.epoch += 1;
            state.pending.clear();
            state.in_flight.clear();
            state.epoch
        };

        {
            let (e_lock, _) = &*self.exif_queue;
            let mut e_state = e_lock.lock();
            e_state.epoch += 1;
            e_state.pending.clear();
        }

        {
            let (m_lock, _) = &*self.main_queue;
            let mut m_state = m_lock.lock();
            m_state.pending.clear();
            for flag in m_state.in_flight.values() {
                flag.store(true, Ordering::Relaxed);
            }
        }

        if let Some(prev) = self.current_cancel.lock().take() {
            prev.store(true, Ordering::Relaxed);
        }
        if let Some(prev) = self.lookahead_cancel.lock().take() {
            prev.store(true, Ordering::Relaxed);
        }
        self.active_generation.fetch_add(1, Ordering::Relaxed);
        new_epoch
    }

    /// Sets the target percentage scale (`25`, `50`, `75`, `100`) used for
    /// [`DecodeTier::FullRaw`] decodes. If changed, clears cached `FullRaw` frames.
    pub fn set_raw_scale_pct(&self, pct: u8) {
        let normalized = if pct == 0 { 100 } else { pct.clamp(1, 100) };
        let prev = self.raw_scale_pct.swap(normalized, Ordering::Relaxed);
        if prev != normalized {
            let mut mc = self.main_cache.write();
            mc.remove_where(|(_, tier)| *tier == DecodeTier::FullRaw);
            self.main_bytes_mirror
                .store(mc.current_bytes(), Ordering::Relaxed);
            drop(mc);
            let (lock, _) = &*self.main_queue;
            let mut state = lock.lock();
            state.pending.retain(|t| t.tier != DecodeTier::FullRaw);
            for ((_, tier), flag) in &state.in_flight {
                if *tier == DecodeTier::FullRaw {
                    flag.store(true, Ordering::Relaxed);
                }
            }
        }
    }

    /// Cancels pending and in-flight main-image decodes without resetting thumbnails or EXIF.
    pub fn cancel_active_main(&self) {
        if let Some(prev) = self.current_cancel.lock().take() {
            prev.store(true, Ordering::Relaxed);
        }
        if let Some(prev) = self.lookahead_cancel.lock().take() {
            prev.store(true, Ordering::Relaxed);
        }
        self.active_generation.fetch_add(1, Ordering::Relaxed);
        let (lock, _) = &*self.main_queue;
        let mut state = lock.lock();
        state.pending.clear();
        for flag in state.in_flight.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    /// Evicts cached references for a trashed or closed-tab file path.
    pub fn evict_path(&self, path: &PathBuf) {
        {
            let mut tc = self.thumb_cache.write();
            tc.pop(path);
            self.thumb_bytes_mirror
                .store(tc.current_bytes(), Ordering::Relaxed);
        }
        {
            let mut mc = self.main_cache.write();
            mc.pop(&(path.clone(), DecodeTier::Preview));
            mc.pop(&(path.clone(), DecodeTier::FullRes));
            mc.pop(&(path.clone(), DecodeTier::FullRaw));
            self.main_bytes_mirror
                .store(mc.current_bytes(), Ordering::Relaxed);
        }
    }

    pub fn update_visible_thumb_range(&self, start: usize, end: usize) {
        let (lock, _) = &*self.thumb_queue;
        let mut state = lock.lock();
        state.visible_start = start;
        state.visible_end = end;
    }

    pub fn enqueue_thumbnails(&self, epoch: u64, items: &[(usize, PathBuf, String)]) {
        if items.is_empty() {
            return;
        }
        let (lock, cvar) = &*self.thumb_queue;
        let mut state = lock.lock();
        if epoch != state.epoch {
            return;
        }
        let cache = self.thumb_cache.read();
        let mut added = false;
        for (index, path, fingerprint) in items {
            if cache.contains(path) || state.in_flight.contains(path) {
                continue;
            }
            if state.pending.iter().any(|t| &t.path == path) {
                continue;
            }
            state.pending.push_back(ThumbTask {
                index: *index,
                epoch,
                path: path.clone(),
                fingerprint: fingerprint.clone(),
            });
            added = true;
        }
        if added {
            cvar.notify_all();
        }
    }

    pub fn enqueue_exif_batches(&self, tab_id: u64, items: Vec<(PathBuf, bool)>) {
        if items.is_empty() {
            return;
        }
        let (lock, cvar) = &*self.exif_queue;
        let mut state = lock.lock();
        let epoch = state.epoch;
        for chunk in items.chunks(40) {
            state.pending.push_back(ExifBatchTask {
                tab_id,
                epoch,
                items: chunk.to_vec(),
            });
        }
        cvar.notify_one();
    }

    /// Requests immediate decoding of the current selection plus directional lookahead neighbors.
    pub fn request_selection(
        &self,
        current: PathBuf,
        lookahead: Vec<PathBuf>,
        tier: DecodeTier,
        max_gpu_dim: u32,
        preview_cap: u32,
    ) -> u64 {
        let prefetch_tier = if tier == DecodeTier::FullRaw {
            DecodeTier::Preview
        } else {
            tier
        };

        // Keep in-flight decodes alive for the new current selection and its lookahead
        // neighbors so rapid navigation/rejection never cancels work we immediately need.
        let mut wanted: HashSet<(PathBuf, DecodeTier)> = HashSet::with_capacity(lookahead.len() + 1);
        wanted.insert((current.clone(), tier));
        for path in &lookahead {
            wanted.insert((path.clone(), prefetch_tier));
        }

        let generation_id = self.active_generation.fetch_add(1, Ordering::Relaxed) + 1;

        let (lock, cvar) = &*self.main_queue;
        let mut state = lock.lock();
        state.pending.clear();

        // Cancel only in-flight tasks that are no longer wanted.
        for (key, flag) in &state.in_flight {
            if !wanted.contains(key) {
                flag.store(true, Ordering::Relaxed);
            }
        }

        let mc = self.main_cache.read();
        let current_in_flight = state
            .in_flight
            .get(&(current.clone(), tier))
            .is_some_and(|flag| !flag.load(Ordering::Relaxed));
        if !mc.contains(&(current.clone(), tier)) && !current_in_flight {
            let cancel_flag = Arc::new(AtomicBool::new(false));
            *self.current_cancel.lock() = Some(Arc::clone(&cancel_flag));
            state.pending.push_back(MainTask {
                generation: generation_id,
                priority: 0,
                path: current,
                tier,
                max_gpu_dim,
                preview_cap,
                cancel_flag,
            });
        }

        for (idx, path) in lookahead.into_iter().enumerate() {
            let prefetch_in_flight = state
                .in_flight
                .get(&(path.clone(), prefetch_tier))
                .is_some_and(|flag| !flag.load(Ordering::Relaxed));
            if mc.contains(&(path.clone(), prefetch_tier)) || prefetch_in_flight {
                continue;
            }
            state.pending.push_back(MainTask {
                generation: generation_id,
                priority: (idx + 1).min(255) as u8,
                path,
                tier: prefetch_tier,
                max_gpu_dim,
                preview_cap,
                cancel_flag: Arc::new(AtomicBool::new(false)),
            });
        }

        cvar.notify_all();
        generation_id
    }

    fn thumb_worker_loop(
        queue: Arc<(Mutex<ThumbQueueState>, Condvar)>,
        tx: Sender<PipelineEvent>,
        cache: Arc<RwLock<ByteLruCache<PathBuf>>>,
        mirror: Arc<AtomicUsize>,
        ctx: eframe::egui::Context,
        disk_dir: Option<PathBuf>,
        max_edge: u32,
    ) {
        loop {
            let task = {
                let (lock, cvar) = &*queue;
                let mut state = lock.lock();
                loop {
                    if state.shutdown {
                        return;
                    }
                    let cur_epoch = state.epoch;
                    state.pending.retain(|t| t.epoch == cur_epoch);
                    if !state.pending.is_empty() {
                        let vis_mid = (state.visible_start + state.visible_end) / 2;
                        let best_pos = state
                            .pending
                            .iter()
                            .enumerate()
                            .min_by_key(|(_, t)| {
                                let in_view =
                                    t.index >= state.visible_start && t.index <= state.visible_end;
                                let dist = t.index.abs_diff(vis_mid);
                                (if in_view { 0usize } else { 1usize }, dist)
                            })
                            .map(|(i, _)| i)
                            .unwrap_or(0);
                        let task = state.pending.remove(best_pos).expect("valid index");
                        state.in_flight.insert(task.path.clone());
                        break task;
                    }
                    cvar.wait(&mut state);
                }
            };

            let current_epoch = {
                let (lock, _) = &*queue;
                lock.lock().epoch
            };
            if task.epoch == current_epoch
                && let Ok(frame) = decode_thumbnail(
                    &task.path,
                    &task.fingerprint,
                    max_edge,
                    disk_dir.as_deref(),
                    None,
                ) {
                    {
                        let mut guard = cache.write();
                        guard.put(task.path.clone(), frame.clone());
                        mirror.store(guard.current_bytes(), Ordering::Relaxed);
                    }
                    let _ = tx.send(PipelineEvent::ThumbnailReady(frame));
                    ctx.request_repaint();
                }

            let (lock, _) = &*queue;
            lock.lock().in_flight.remove(&task.path);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn main_worker_loop(
        queue: Arc<(Mutex<MainQueueState>, Condvar)>,
        heavy_gate: Arc<(Mutex<usize>, Condvar)>,
        tx: Sender<PipelineEvent>,
        cache: Arc<RwLock<ByteLruCache<(PathBuf, DecodeTier)>>>,
        mirror: Arc<AtomicUsize>,
        ctx: eframe::egui::Context,
        active_generation: Arc<AtomicU64>,
        raw_scale_pct: Arc<AtomicU8>,
    ) {
        loop {
            let task = {
                let (lock, cvar) = &*queue;
                let mut state = lock.lock();
                loop {
                    if state.shutdown {
                        return;
                    }
                    if !state.pending.is_empty() {
                        let best_pos = state
                            .pending
                            .iter()
                            .enumerate()
                            .min_by_key(|(_, t)| t.priority)
                            .map(|(i, _)| i)
                            .unwrap_or(0);
                        let task = state.pending.remove(best_pos).expect("valid index");
                        state
                            .in_flight
                            .insert((task.path.clone(), task.tier), Arc::clone(&task.cancel_flag));
                        break task;
                    }
                    cvar.wait(&mut state);
                }
            };

            let live_gen = active_generation.load(Ordering::Relaxed);
            let stale_current = task.priority == 0 && task.generation + 1 < live_gen;
            if !stale_current && !task.cancel_flag.load(Ordering::Relaxed) {
                let _heavy_permit =
                    if matches!(task.tier, DecodeTier::FullRes | DecodeTier::FullRaw) {
                        Some(HeavyPermit::acquire(&heavy_gate))
                    } else {
                        None
                    };

                let pct = raw_scale_pct.load(Ordering::Relaxed);
                match decode_main_image_with_scale(
                    &task.path,
                    task.tier,
                    task.max_gpu_dim,
                    task.preview_cap,
                    pct,
                    Some(&task.cancel_flag),
                ) {
                    Ok(frame) => {
                        {
                            let mut guard = cache.write();
                            guard.put((task.path.clone(), task.tier), frame.clone());
                            mirror.store(guard.current_bytes(), Ordering::Relaxed);
                        }
                        let _ = tx.send(PipelineEvent::MainFrameReady {
                            generation: task.generation,
                            frame,
                        });
                        ctx.request_repaint();
                    }
                    Err(err) if err != "Cancelled" => {
                        let _ = tx.send(PipelineEvent::MainFrameError {
                            generation: task.generation,
                            path: task.path.clone(),
                            tier: task.tier,
                            error: err,
                        });
                        ctx.request_repaint();
                    }
                    Err(_) => {}
                }
            }

            let (lock, _) = &*queue;
            let mut state = lock.lock();
            if state
                .in_flight
                .get(&(task.path.clone(), task.tier))
                .is_some_and(|flag| Arc::ptr_eq(flag, &task.cancel_flag))
            {
                state.in_flight.remove(&(task.path, task.tier));
            }
        }
    }

    fn exif_worker_loop(
        queue: Arc<(Mutex<ExifQueueState>, Condvar)>,
        tx: Sender<PipelineEvent>,
        ctx: eframe::egui::Context,
    ) {
        loop {
            let task = {
                let (lock, cvar) = &*queue;
                let mut state = lock.lock();
                loop {
                    if state.shutdown {
                        return;
                    }
                    let cur_epoch = state.epoch;
                    state.pending.retain(|t| t.epoch == cur_epoch);
                    if let Some(batch) = state.pending.pop_front() {
                        break batch;
                    }
                    cvar.wait(&mut state);
                }
            };

            let updates: Vec<(PathBuf, ExifSummary)> = task
                .items
                .into_iter()
                .map(|(path, is_raw)| {
                    let exif = extract_exif_summary(&path, is_raw);
                    (path, exif)
                })
                .collect();

            if !updates.is_empty() {
                let _ = tx.send(PipelineEvent::ExifReady {
                    tab_id: task.tab_id,
                    updates,
                });
                ctx.request_repaint();
            }
        }
    }
}

impl Drop for ImagePipeline {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.thumb_queue;
            lock.lock().shutdown = true;
            cvar.notify_all();
        }
        {
            let (lock, cvar) = &*self.main_queue;
            lock.lock().shutdown = true;
            cvar.notify_all();
        }
        {
            let (lock, cvar) = &*self.exif_queue;
            lock.lock().shutdown = true;
            cvar.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(path: &str, bytes: usize) -> DecodedFrame {
        DecodedFrame {
            path: PathBuf::from(path),
            width: 1,
            height: 1,
            source_width: 1,
            source_height: 1,
            tier: DecodeTier::Preview,
            rgba: Arc::new(vec![0u8; bytes]),
            decode_ms: 0.0,
            source_kind: String::new(),
            stats: None,
            exif: None,
        }
    }

    #[test]
    fn byte_lru_cache_tracks_bytes_put_get_contains_and_pop() {
        let mut cache: ByteLruCache<PathBuf> = ByteLruCache::new(1024);
        let a = PathBuf::from("a.jpg");
        let b = PathBuf::from("b.jpg");

        assert!(!cache.contains(&a));
        assert!(cache.get(&a).is_none());
        assert_eq!(cache.current_bytes(), 0);

        cache.put(a.clone(), frame("a.jpg", 100));
        cache.put(b.clone(), frame("b.jpg", 200));
        assert_eq!(cache.current_bytes(), 300);
        assert!(cache.contains(&a) && cache.contains(&b));
        assert_eq!(cache.get(&a).unwrap().byte_size(), 100);
        // get returns a clone; the entry stays cached.
        assert!(cache.contains(&a));

        cache.pop(&a);
        assert!(!cache.contains(&a));
        assert_eq!(cache.current_bytes(), 200);

        // Popping a missing key is a no-op for accounting.
        cache.pop(&a);
        cache.pop(&PathBuf::from("never-inserted.jpg"));
        assert_eq!(cache.current_bytes(), 200);
    }

    #[test]
    fn byte_lru_cache_replacing_a_key_reconciles_byte_accounting() {
        let mut cache: ByteLruCache<PathBuf> = ByteLruCache::new(1024);
        let a = PathBuf::from("a.jpg");

        cache.put(a.clone(), frame("a.jpg", 100));
        assert_eq!(cache.current_bytes(), 100);

        // Same key, larger frame: bytes reflect only the newest frame.
        cache.put(a.clone(), frame("a.jpg", 450));
        assert_eq!(cache.current_bytes(), 450);
        assert_eq!(cache.get(&a).unwrap().byte_size(), 450);

        // Same key, smaller frame shrinks the total.
        cache.put(a.clone(), frame("a.jpg", 10));
        assert_eq!(cache.current_bytes(), 10);
    }

    #[test]
    fn byte_lru_cache_evicts_least_recently_used_first() {
        let mut cache: ByteLruCache<PathBuf> = ByteLruCache::new(300);
        let (a, b, c) = (
            PathBuf::from("a.jpg"),
            PathBuf::from("b.jpg"),
            PathBuf::from("c.jpg"),
        );

        cache.put(a.clone(), frame("a.jpg", 100));
        cache.put(b.clone(), frame("b.jpg", 100));
        cache.put(c.clone(), frame("c.jpg", 100));
        assert_eq!(cache.current_bytes(), 300);

        // Touch `a` so `b` becomes the least-recently-used entry.
        assert!(cache.get(&a).is_some());

        let d = PathBuf::from("d.jpg");
        cache.put(d.clone(), frame("d.jpg", 100));
        assert!(!cache.contains(&b), "LRU entry b must be evicted");
        assert!(cache.contains(&a) && cache.contains(&c) && cache.contains(&d));
        assert_eq!(cache.current_bytes(), 300);
    }

    #[test]
    fn byte_lru_cache_evicts_multiple_entries_to_fit_a_large_frame() {
        let mut cache: ByteLruCache<PathBuf> = ByteLruCache::new(300);
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            cache.put(PathBuf::from(name), frame(name, 100));
        }
        // A 250-byte frame needs room freed from at least two 100-byte entries,
        // but evicting all three leaves it alone over the previous total.
        let big = PathBuf::from("big.jpg");
        cache.put(big.clone(), frame("big.jpg", 250));
        assert!(cache.contains(&big));
        assert_eq!(cache.current_bytes(), 250);
        assert!(!cache.contains(&PathBuf::from("a.jpg")));
        assert!(!cache.contains(&PathBuf::from("b.jpg")));
        assert!(!cache.contains(&PathBuf::from("c.jpg")));
    }

    #[test]
    fn byte_lru_cache_retains_a_single_oversized_frame() {
        // Even a frame larger than the whole budget is kept (evicting
        // everything else first), so a 61 MP preview remains displayable.
        let mut cache: ByteLruCache<PathBuf> = ByteLruCache::new(100);
        let small = PathBuf::from("small.jpg");
        let huge = PathBuf::from("huge.jpg");
        cache.put(small.clone(), frame("small.jpg", 50));
        cache.put(huge.clone(), frame("huge.jpg", 500));

        assert!(cache.contains(&huge));
        assert!(!cache.contains(&small));
        assert_eq!(cache.current_bytes(), 500);

        // The next insert evicts the oversized entry to make room.
        cache.put(small.clone(), frame("small.jpg", 50));
        assert!(!cache.contains(&huge));
        assert!(cache.contains(&small));
        assert_eq!(cache.current_bytes(), 50);
    }

    #[test]
    fn byte_lru_cache_zero_budget_and_zero_byte_frames() {
        let mut cache: ByteLruCache<PathBuf> = ByteLruCache::new(0);
        let a = PathBuf::from("a.jpg");
        cache.put(a.clone(), frame("a.jpg", 0));
        assert!(cache.contains(&a));
        assert_eq!(cache.current_bytes(), 0);
        cache.pop(&a);
        assert!(!cache.contains(&a));
        assert_eq!(cache.current_bytes(), 0);
    }

    #[test]
    fn heavy_permit_counts_active_and_releases_on_drop() {
        let gate = (Mutex::new(0usize), Condvar::new());
        {
            let _first = HeavyPermit::acquire(&gate);
            assert_eq!(*gate.0.lock(), 1);
            let _second = HeavyPermit::acquire(&gate);
            assert_eq!(*gate.0.lock(), 2);
        }
        assert_eq!(*gate.0.lock(), 0, "both permits released on drop");

        // A permit dropped with an already-zero counter saturates instead of
        // underflowing (defensive path for unbalanced teardown).
        let manual = HeavyPermit { gate: &gate };
        drop(manual);
        assert_eq!(*gate.0.lock(), 0);
    }

    #[test]
    fn heavy_permit_acquire_blocks_at_limit_until_release() {
        let gate = Arc::new((Mutex::new(0usize), Condvar::new()));
        let first = HeavyPermit::acquire(&gate);
        let second = HeavyPermit::acquire(&gate);
        assert_eq!(*gate.0.lock(), 2);

        let gate_clone = Arc::clone(&gate);
        let (tx, rx) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let _permit = HeavyPermit::acquire(&gate_clone);
            // If we run, the gate must have dropped below the limit first.
            let active = *gate_clone.0.lock();
            tx.send(active).ok();
            std::thread::sleep(std::time::Duration::from_millis(10));
        });

        // The third acquire must block while both permits are held.
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(150)).is_err(),
            "third heavy decode must wait for a free permit"
        );

        drop(first);
        let active_after_release = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("waiter must acquire after a release");
        assert_eq!(active_after_release, 2);
        drop(second);
        waiter.join().unwrap();
        assert_eq!(*gate.0.lock(), 0);
    }

    #[test]
    fn request_selection_reenqueues_when_in_flight_task_was_cancelled() {
        let pipeline = ImagePipeline::new(eframe::egui::Context::default(), None, 320);
        let path = PathBuf::from("sample.nef");
        let cancelled = Arc::new(AtomicBool::new(true));
        {
            let (lock, _) = &*pipeline.main_queue;
            lock.lock()
                .in_flight
                .insert((path.clone(), DecodeTier::Preview), cancelled);
        }

        pipeline.request_selection(path.clone(), Vec::new(), DecodeTier::Preview, 4096, 3200);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut received = false;
        while std::time::Instant::now() < deadline {
            if pipeline.poll_events().into_iter().any(|ev| match ev {
                PipelineEvent::MainFrameReady { frame, .. } => frame.path == path,
                PipelineEvent::MainFrameError { path: err_path, .. } => err_path == path,
                _ => false,
            }) {
                received = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            received,
            "cancelled in-flight decode must not block re-enqueueing the same selection"
        );
    }
}
