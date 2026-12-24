//! Immutable text handles shared by domain clones and the single database writer.
mod rebind;
pub(crate) use rebind::Rebind;
mod budget;
mod cache;
pub(crate) use budget::{FailureRamBudget, total_memory};
use cache::Cache;
mod disk_waits;
pub(crate) use disk_waits::{DiskWait, SHOWN_AFTER};
mod headroom;
pub(crate) use headroom::AdmissionObservation;
mod import;
mod readers;
mod resident;
mod shown;
pub(crate) use import::{ImportContext, Utf8Chunks};
pub(crate) use readers::ReadEpoch;
use std::{
    collections::{HashMap, VecDeque},
    io,
    path::Path,
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

/// Minimum healthy bulk threshold; memory headroom can raise it. Typing never waits.
pub(crate) const BULK_PENDING_BYTES: usize = 32 * 1024 * 1024;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);
fn failed(cause: impl std::fmt::Display) -> io::Error {
    io::Error::other(cause.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// Verified immutable body metadata, stored separately from overflow body pages.
pub(crate) struct Metadata {
    pub(crate) digest: [u8; 32],
    pub(crate) byte_len: usize,
    pub(crate) char_len: u64,
    pub(crate) newline_count: u64,
    pub(crate) is_ascii: bool,
    pub(crate) ends_with_lf: bool,
}
impl Metadata {
    pub(crate) fn measure(text: &str) -> Self {
        Self {
            digest: *blake3::hash(text.as_bytes()).as_bytes(),
            byte_len: text.len(),
            char_len: text.chars().count() as u64,
            newline_count: memchr::memchr_iter(b'\n', text.as_bytes()).count() as u64,
            is_ascii: text.is_ascii(),
            ends_with_lf: text.ends_with('\n'),
        }
    }
}
#[derive(Clone, Debug)]
/// A committed row plus its database epoch; row IDs alone are never portable.
pub(crate) struct ChunkReference {
    pub(crate) id: i64,
    pub(crate) metadata: Metadata,
    pub(crate) epoch: Arc<ReadEpoch>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
/// Retryable write failure is distinct from a store requiring explicit reset.
pub(crate) enum Health {
    Healthy,
    Failing(String),
    Unavailable(String),
}

#[derive(Clone)]
/// Explicit per-session binding. Clones share pending bodies, cache, and readers.
pub struct ChunkStoreHandle(Arc<Core>);
impl std::fmt::Debug for ChunkStoreHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChunkStoreHandle")
            .field("epoch", &self.0.epoch.id)
            .finish_non_exhaustive()
    }
}
type Waker = Arc<dyn Fn() + Send + Sync>;
struct Core {
    prefetch: std::sync::mpsc::SyncSender<Weak<Chunk>>,
    epoch: Arc<ReadEpoch>,
    frame_reads: shown::FrameReads,
    pending: Mutex<VecDeque<Arc<Chunk>>>,
    admission: Mutex<()>,
    headroom: Mutex<headroom::Headroom>,
    batch_count: AtomicU64,
    batch_max_ns: AtomicU64,
    batch_overruns: AtomicU64,
    pending_bytes: AtomicUsize,
    other_ram_bytes: AtomicUsize,
    bulk_stopped: std::sync::atomic::AtomicBool,
    failure_limit: AtomicUsize,
    hashed_bytes: AtomicU64,
    faults: AtomicU64,
    owner_faults: Mutex<HashMap<u64, String>>,
    peak_pending_bytes: AtomicUsize,
    changed: Condvar,
    health: Mutex<Health>,
    wake: Mutex<Option<Waker>>,
    cache: Mutex<Cache>,
    scan_cache: Mutex<Cache>,
    automatic_scan_cache: std::sync::atomic::AtomicBool,
    retained_reads: AtomicU64,
    handles: Mutex<Vec<Weak<Chunk>>>,
    restored: Mutex<HashMap<(i64, u64), Weak<Chunk>>>,
}
#[derive(Debug)]
/// Shared immutable text. Accepted pending bodies remain readable after a write failure.
pub(crate) struct Chunk {
    id: u64,
    owner: u64,
    len: usize,
    core: Weak<Core>,
    state: Arc<Mutex<State>>,
    changed: Arc<Condvar>,
}
#[derive(Debug)]
enum State {
    Pending(Arc<String>),
    Committed {
        reference: ChunkReference,
        resident: Weak<String>,
        loading: bool,
        /// A frame went on without this text; it is drawn when that is there.
        late: bool,
    },
}
impl ChunkStoreHandle {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let (prefetch, incoming) = std::sync::mpsc::sync_channel::<Weak<Chunk>>(2);
        // The bounded coordinator holds only weak handles. Closing the store's
        // sender stops it; epoch closure joins the actual engine reader threads.
        drop(
            std::thread::Builder::new()
                .name("text-prefetch".into())
                .spawn(move || {
                    while let Ok(chunk) = incoming.recv() {
                        if let Some(chunk) = chunk.upgrade() {
                            chunk.read_ahead();
                        }
                    }
                })?,
        );
        let epoch = ReadEpoch::open(path, NEXT_EPOCH.fetch_add(1, Ordering::Relaxed))?;
        Ok(Self::with_epoch(epoch, prefetch, Health::Healthy))
    }
    pub(crate) fn unavailable(cause: String) -> Self {
        let (prefetch, _incoming) = std::sync::mpsc::sync_channel(2);
        Self::with_epoch(
            ReadEpoch::empty(NEXT_EPOCH.fetch_add(1, Ordering::Relaxed)),
            prefetch,
            Health::Unavailable(cause),
        )
    }
    fn with_epoch(
        epoch: Arc<ReadEpoch>,
        prefetch: std::sync::mpsc::SyncSender<Weak<Chunk>>,
        health: Health,
    ) -> Self {
        Self(Arc::new(Core {
            prefetch,
            epoch,
            frame_reads: shown::FrameReads::default(),
            pending: Mutex::new(VecDeque::new()),
            admission: Mutex::new(()),
            headroom: Mutex::new(headroom::Headroom::new()),
            batch_count: AtomicU64::new(0),
            batch_max_ns: AtomicU64::new(0),
            batch_overruns: AtomicU64::new(0),
            pending_bytes: AtomicUsize::new(0),
            other_ram_bytes: AtomicUsize::new(0),
            bulk_stopped: std::sync::atomic::AtomicBool::new(false),
            failure_limit: AtomicUsize::new(FailureRamBudget::default().bytes as usize),
            hashed_bytes: AtomicU64::new(0),
            faults: AtomicU64::new(0),
            owner_faults: Mutex::default(),
            peak_pending_bytes: AtomicUsize::new(0),
            changed: Condvar::new(),
            health: Mutex::new(health),
            wake: Mutex::new(None),
            handles: Mutex::default(),
            restored: Mutex::default(),
            cache: Mutex::new(Cache::new(16 * 1024 * 1024, 4 * 1024 * 1024)),
            scan_cache: Mutex::new(Cache::new(0, 0)),
            automatic_scan_cache: std::sync::atomic::AtomicBool::new(false),
            retained_reads: AtomicU64::new(0),
        }))
    }
    #[must_use]
    /// The epoch used to interpret committed row references from this store.
    pub(crate) fn epoch(&self) -> Arc<ReadEpoch> {
        self.0.epoch.clone()
    }
    /// Reads of this store wake the window of `ctx` when it has to show them.
    pub(crate) fn bind_repaint(&self, ctx: &eframe::egui::Context) {
        self.0.epoch.waits().bind_repaint(ctx);
    }
    /// Lets a test keep the disk from answering.
    #[cfg(test)]
    pub(crate) fn disk_answers_for_test(&self) -> Arc<std::sync::RwLock<()>> {
        self.0.epoch.waits().answers.clone()
    }
    /// Has frames go on without text at once when the disk does not answer.
    #[cfg(test)]
    pub(crate) fn hurry_frames_for_test(&self) {
        let mut patience = self.0.frame_reads.patience();
        patience.set_limit_for_test(Duration::from_millis(1));
    }
    /// The read the disk has kept somebody waiting for, now or just before.
    pub(crate) fn disk_wait(&self) -> Option<DiskWait> {
        self.0.epoch.waits().now()
    }
    pub(crate) fn set_waker(&self, wake: Waker) {
        *self
            .0
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(wake);
    }
    /// Read health directly, without entering the database worker's queue.
    pub(crate) fn health(&self) -> Health {
        self.0
            .health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    pub(crate) fn set_health(&self, health: Health) {
        let changed = {
            let mut state = self
                .0
                .health
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let changed = std::mem::discriminant(&*state) != std::mem::discriminant(&health);
            *state = health.clone();
            changed
        };
        if changed {
            log::warn!("text store epoch {} health: {:?}", self.0.epoch.id, health);
        }
        self.0.changed.notify_all();
    }
    pub(crate) fn owner_fault(&self, owner: u64) -> Option<String> {
        self.0
            .owner_faults
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&owner)
            .cloned()
    }
    pub(crate) fn fault_epoch(&self) -> u64 {
        self.0.faults.load(Ordering::Acquire)
    }
    pub(crate) fn set_other_ram_bytes(&self, bytes: usize) {
        self.0.other_ram_bytes.store(bytes, Ordering::Release);
    }
    pub(crate) fn set_failure_limit(&self, bytes: usize) {
        self.0.failure_limit.store(bytes, Ordering::Release);
        self.0.changed.notify_all();
    }
    pub(crate) fn failure_limit(&self) -> usize {
        self.0.failure_limit.load(Ordering::Acquire)
    }
    pub(crate) fn ram_only_bytes(&self) -> usize {
        self.pending_bytes()
            .saturating_add(self.0.other_ram_bytes.load(Ordering::Acquire))
    }
    pub(crate) fn set_bulk_stopped(&self, stopped: bool) {
        self.0.bulk_stopped.store(stopped, Ordering::Release);
        self.0.changed.notify_all();
    }
    pub(crate) fn bulk_stopped(&self) -> bool {
        self.0.bulk_stopped.load(Ordering::Acquire)
    }
    pub(crate) fn check_bulk_capacity(&self, incoming: usize) -> io::Result<()> {
        if self.bulk_stopped() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Bulk text intake is paused for session reset or shutdown",
            ));
        }
        if !matches!(self.health(), Health::Healthy)
            && self.ram_only_bytes().saturating_add(incoming) > self.failure_limit()
        {
            return Err(io::Error::new(
                io::ErrorKind::OutOfMemory,
                "Session not saving. Memory limit reached; this large paste or file open was refused. Save to files, free disk space, or raise the memory limit in Settings.",
            ));
        }
        Ok(())
    }
    /// Abandoned unpublished imports have no owner outside this queue.
    pub(crate) fn reap_abandoned(&self) {
        let mut queue = self
            .0
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        queue.retain(|chunk| {
            if Arc::strong_count(chunk) == 1 && Arc::strong_count(&chunk.state) == 1 {
                self.0.pending_bytes.fetch_sub(chunk.len, Ordering::AcqRel);
                false
            } else {
                true
            }
        });
        self.0.changed.notify_all();
    }
    #[must_use]
    /// RAM held by accepted sealed bodies that have not committed yet.
    pub(crate) fn pending_bytes(&self) -> usize {
        self.0.pending_bytes.load(Ordering::Acquire)
    }

    /// Resident cached bytes, excluding pinned-only and pending bodies.
    #[must_use]
    pub fn cached_bytes(&self) -> usize {
        self.0
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .bytes
    }

    pub(crate) fn owner_loaded(&self, owner: u64) -> usize {
        self.0
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .owner_loaded(owner)
    }
    pub(crate) fn owner_cached_bytes(&self, owner: u64) -> usize {
        self.0
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .owner_bytes(owner)
    }
    pub(crate) fn owner_cache_limit(&self) -> usize {
        self.0
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .per_owner
    }
    /// Observe configured limits without changing cache admission or residency.
    pub(crate) fn cache_limits(&self) -> (usize, usize) {
        let cache = self
            .0
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (cache.limit, cache.per_owner)
    }
    /// High-water mark for pending sealed bodies in this store epoch.
    #[must_use]
    pub fn peak_pending_bytes(&self) -> usize {
        self.0.peak_pending_bytes.load(Ordering::Acquire)
    }
    /// Last sampled producer budget. Reading this never samples the operating system.
    #[must_use]
    pub(crate) fn admission_observation(&self) -> AdmissionObservation {
        self.0
            .headroom
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .observation(self.failure_limit())
    }
    pub(crate) fn refresh_headroom(&self) {
        let mut headroom = self
            .0
            .headroom
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let updated = headroom.refresh();
        let limits = headroom.scan_limits();
        drop(headroom);
        if updated {
            let mut cache = self
                .0
                .scan_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.0.automatic_scan_cache.load(Ordering::Acquire) {
                cache.limit = limits.0;
                cache.per_owner = limits.1;
                cache.evict();
            }
        }
    }
    /// Enable the same pressure-aware scan policy used by the application.
    pub fn enable_scan_cache(&self) {
        self.0.automatic_scan_cache.store(true, Ordering::Release);
        let limits = self
            .0
            .headroom
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .scan_limits();
        self.apply_scan_limits(limits.0, limits.1);
    }
    /// Explicit diagnostic/eviction override, separate from viewport budgets.
    pub(crate) fn set_scan_limits(&self, aggregate: usize, per_owner: usize) {
        self.0.automatic_scan_cache.store(false, Ordering::Release);
        self.apply_scan_limits(aggregate, per_owner);
    }
    fn apply_scan_limits(&self, aggregate: usize, per_owner: usize) {
        let mut cache = self
            .0
            .scan_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.limit != aggregate || cache.per_owner != per_owner {
            cache.limit = aggregate;
            cache.per_owner = per_owner;
            cache.evict();
        }
    }
    /// Drops what scans of `chunks` kept in memory. For text that was restored
    /// to be scanned once: restoring it again makes other handles, which do not
    /// find it.
    pub(crate) fn forget_scanned<'a>(&self, chunks: impl Iterator<Item = &'a Chunk>) {
        let mut cache = self
            .0
            .scan_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for chunk in chunks {
            cache.remove(chunk.id);
        }
    }
    /// (resident bytes, aggregate limit, per-document limit, retained read hits).
    #[must_use]
    pub(crate) fn scan_observation(&self) -> (usize, usize, usize, u64) {
        let cache = self
            .0
            .scan_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            cache.bytes,
            cache.limit,
            cache.per_owner,
            self.0.retained_reads.load(Ordering::Acquire),
        )
    }
    pub(crate) fn seal_bulk(&self, body: Arc<String>, owner: u64) -> io::Result<Arc<Chunk>> {
        let _gate = self
            .0
            .admission
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.wait_for_capacity_while(|| !self.bulk_stopped())
            .or_else(|cause| {
                if cause.kind() == io::ErrorKind::Interrupted {
                    Err(cause)
                } else {
                    Ok(())
                }
            })?;
        self.check_bulk_capacity(body.len())?;
        Ok(self.seal(body, owner))
    }
    /// Accept an immutable body without hashing or waiting for the writer.
    pub(crate) fn seal(&self, body: Arc<String>, owner: u64) -> Arc<Chunk> {
        let chunk = Arc::new(Chunk {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            owner,
            len: body.len(),
            core: Arc::downgrade(&self.0),
            state: Arc::new(Mutex::new(State::Pending(body))),
            changed: Arc::new(Condvar::new()),
        });
        self.0
            .handles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Arc::downgrade(&chunk));
        let pending = self.0.pending_bytes.fetch_add(chunk.len, Ordering::AcqRel) + chunk.len;
        self.0
            .peak_pending_bytes
            .fetch_max(pending, Ordering::AcqRel);
        self.0
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_back(chunk.clone());
        let wake = self
            .0
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(wake) = wake {
            wake();
        }
        chunk
    }
    /// Bulk callers only; typing/paint must never wait for the writer.
    pub(crate) fn wait_for_capacity(&self) -> io::Result<()> {
        self.wait_for_capacity_while(|| true)
    }
    pub(crate) fn wait_for_capacity_while(&self, active: impl Fn() -> bool) -> io::Result<()> {
        self.refresh_headroom();
        let mut pending = self
            .0
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while self.pending_bytes() >= self.admission_observation().pending_flow_threshold_bytes {
            if !active() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Text import was cancelled",
                ));
            }
            if !matches!(self.health(), Health::Healthy) {
                return Err(failed(
                    "chunk store is not saving; bulk intake must use the failure RAM budget",
                ));
            }
            pending = self
                .0
                .changed
                .wait_timeout(pending, Duration::from_millis(50))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
            // Sampling must not hold the queue lock needed by foreground typing.
            drop(pending);
            self.refresh_headroom();
            pending = self
                .0
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        Ok(())
    }
    pub(crate) fn pop_pending(&self) -> Option<Arc<Chunk>> {
        self.0
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
    }
    pub(crate) fn retry(&self, chunks: Vec<Arc<Chunk>>) {
        let mut queue = self
            .0
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for chunk in chunks.into_iter().rev() {
            queue.push_front(chunk);
        }
        self.0.changed.notify_all();
    }
    pub(crate) fn committed(&self, chunk: &Chunk, reference: ChunkReference) {
        let body = {
            let mut state = chunk
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let State::Pending(body) = &*state else {
                return;
            };
            let body = body.clone();
            *state = State::Committed {
                reference,
                resident: Arc::downgrade(&body),
                loading: false,
                late: false,
            };
            chunk.changed.notify_all();
            body
        };
        self.0
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(chunk.id, chunk.owner, body.clone());
        // A just-committed immutable body is already verified and in RAM. Keep
        // it within the scan budget instead of evicting and immediately rereading.
        if self.0.automatic_scan_cache.load(Ordering::Acquire) {
            self.0
                .scan_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(chunk.id, chunk.owner, body);
        }
        self.0.pending_bytes.fetch_sub(chunk.len, Ordering::AcqRel);
        self.0.changed.notify_all();
    }
    /// Reconstruct a lazy handle from metadata without reading its body.
    pub(crate) fn restored(&self, reference: ChunkReference, owner: u64) -> Arc<Chunk> {
        let mut restored = self
            .0
            .restored
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(chunk) = restored.get(&(reference.id, owner)).and_then(Weak::upgrade)
            && chunk.reference().is_some_and(|old| {
                old.epoch.id == reference.epoch.id && old.metadata == reference.metadata
            })
        {
            return chunk;
        }
        let row = reference.id;
        let chunk = Arc::new(Chunk {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            owner,
            len: reference.metadata.byte_len,
            core: Arc::downgrade(&self.0),
            state: Arc::new(Mutex::new(State::Committed {
                reference,
                resident: Weak::new(),
                loading: false,
                late: false,
            })),
            changed: Arc::new(Condvar::new()),
        });
        restored.insert((row, owner), Arc::downgrade(&chunk));
        self.0
            .handles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Arc::downgrade(&chunk));
        chunk
    }
    /// Forgets the restored handles that nobody uses any more; each of their
    /// entries also holds the memory the handle was in. `restored` takes the
    /// lock of `handles` while it has the one taken here, so this must never
    /// be called with that lock held.
    pub(crate) fn forget_unused_restored(&self) {
        let mut restored = self
            .0
            .restored
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        restored.retain(|_, chunk| chunk.strong_count() > 0);
        // Leaves a map alone that is at least a quarter full.
        let room = restored.len() * 4;
        restored.shrink_to(room);
    }
    /// Entries of the map that finds a restored handle again: all of them,
    /// those whose handle is still in use, and how many fit without growing.
    #[must_use]
    pub(crate) fn restored_observation(&self) -> (usize, usize, usize) {
        let restored = self
            .0
            .restored
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let live = restored
            .values()
            .filter(|chunk| chunk.strong_count() > 0)
            .count();
        (restored.len(), live, restored.capacity())
    }
    pub(crate) fn record_batch(&self, duration: Duration) {
        let ns = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        self.0.batch_count.fetch_add(1, Ordering::Relaxed);
        self.0.batch_max_ns.fetch_max(ns, Ordering::Relaxed);
        if duration > Duration::from_millis(50) {
            self.0.batch_overruns.fetch_add(1, Ordering::Relaxed);
        }
    }
    /// Bounded body-batch counts, longest duration, and 50 ms I/O overruns.
    #[must_use]
    pub(crate) fn write_timing(&self) -> (u64, u64, u64) {
        (
            self.0.batch_count.load(Ordering::Relaxed),
            self.0.batch_max_ns.load(Ordering::Relaxed),
            self.0.batch_overruns.load(Ordering::Relaxed),
        )
    }
    pub(crate) fn reset_write_timing(&self) {
        self.0.batch_count.store(0, Ordering::Relaxed);
        self.0.batch_max_ns.store(0, Ordering::Relaxed);
        self.0.batch_overruns.store(0, Ordering::Relaxed);
    }
    /// Bytes hashed by this epoch's writer, including deduplication attempts.
    #[must_use]
    pub fn hashed_bytes(&self) -> u64 {
        self.0.hashed_bytes.load(Ordering::Relaxed)
    }
    pub(crate) fn record_hashed(&self, bytes: usize) {
        self.0
            .hashed_bytes
            .fetch_add(bytes as u64, Ordering::Relaxed);
    }
    pub(crate) fn live_row_ids(&self) -> std::collections::HashSet<i64> {
        let mut handles = self
            .0
            .handles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let live: Vec<_> = handles.iter().filter_map(Weak::upgrade).collect();
        handles.retain(|handle| handle.strong_count() > 0);
        drop(handles);
        live.into_iter()
            .filter_map(|chunk| chunk.reference().map(|r| r.id))
            .collect()
    }
    /// Apply aggregate and per-document cache budgets immediately.
    pub fn set_limits(&self, limit: usize, per_owner: usize) {
        let mut cache = self
            .0
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.limit = limit;
        cache.per_owner = per_owner;
        cache.evict();
    }
    pub(crate) fn close_readers(&self) {
        self.0.epoch.close();
    }
}
impl Chunk {
    /// The document whose read faults and share of the cache this text counts
    /// towards.
    pub(crate) fn owner(&self) -> u64 {
        self.owner
    }
    pub(crate) fn for_owner(self: &Arc<Self>, owner: u64) -> Arc<Self> {
        if self.owner == owner {
            return self.clone();
        }
        let chunk = Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            owner,
            len: self.len,
            core: self.core.clone(),
            state: self.state.clone(),
            changed: self.changed.clone(),
        });
        if let Some(core) = self.core.upgrade() {
            core.handles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(Arc::downgrade(&chunk));
        }
        chunk
    }
    /// Queue nearby text without waiting; saturated/stale prefetches are expendable.
    pub(crate) fn prefetch(self: &Arc<Self>) {
        if let Some(core) = self.core.upgrade()
            && !core.bulk_stopped.load(Ordering::Acquire)
        {
            let _ = core.prefetch.try_send(Arc::downgrade(self));
        }
    }
    /// Whether this handle represents an empty body.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// UTF-8 byte length; reading this never faults text into memory.
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.len
    }
    pub(crate) fn pending_body(&self) -> Option<Arc<String>> {
        match &*self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            State::Pending(body) => Some(body.clone()),
            State::Committed { .. } => None,
        }
    }
    pub(crate) fn reference(&self) -> Option<ChunkReference> {
        match &*self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            State::Pending(_) => None,
            State::Committed { reference, .. } => Some(reference.clone()),
        }
    }
    // Closing readers deliberately is retryable; a reader panic outside that
    // window still faults its owner and makes storage unavailable.
    fn read_committed(
        &self,
        reference: &ChunkReference,
        background: bool,
    ) -> io::Result<Arc<String>> {
        reference
            .epoch
            .load(reference, background)
            .map_err(|cause| paused_or(&self.core, cause))
    }
    /// Load verified text through the selected reader. Scans should not retain
    /// bodies in the foreground cache. A separate bounded scan cache can retain
    /// verified committed bodies; returned Arcs remain valid through eviction.
    pub(crate) fn load(&self, background: bool, retain: bool) -> io::Result<Arc<String>> {
        self.load_or_note(background, retain, Self::record_read_fault)
    }
    /// Loads text nobody has asked for yet. A failure leaves the document as
    /// it is: whoever needs the text reads it again, and records what is
    /// wrong with it then.
    fn read_ahead(&self) {
        let _ = self.load_or_note(true, true, Self::note_broken_reader);
    }
    /// Loads the text and gives the cause of a failed read to `note` before
    /// other loaders of this chunk go on.
    fn load_or_note(
        &self,
        background: bool,
        retain: bool,
        note: impl FnOnce(&Self, &io::Error),
    ) -> io::Result<Arc<String>> {
        let reference = match self.claim_load(retain) {
            LoadClaim::Ready(body) => return Ok(body),
            LoadClaim::Read(reference) => reference,
        };
        let result = self.read_committed(&reference, background);
        if let Err(cause) = &result {
            note(self, cause);
        }
        self.finish_load(&result);
        if let (Ok(body), Some(core)) = (&result, self.core.upgrade()) {
            self.cache_body(&core, retain, body.clone());
        }
        result
    }
    /// Returns a pending or still-resident body, or claims the one read of this
    /// chunk. Concurrent loaders wait for the claimed read.
    fn claim_load(&self, retain: bool) -> LoadClaim {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some(claim) = self.try_claim(&mut state, retain) {
                return claim;
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
    /// The body if it is pending or still resident, else the read claim if
    /// no other loader holds it; `None` while another loader reads.
    #[inline]
    fn try_claim(&self, state: &mut State, retain: bool) -> Option<LoadClaim> {
        let (reference, resident, loading) = match state {
            State::Pending(body) => return Some(LoadClaim::Ready(body.clone())),
            State::Committed {
                reference,
                resident,
                loading,
                ..
            } => (reference, resident, loading),
        };
        if let Some(body) = resident.upgrade() {
            if let Some(core) = self.core.upgrade() {
                core.retained_reads.fetch_add(1, Ordering::Relaxed);
                self.cache_body(&core, retain, body.clone());
            }
            return Some(LoadClaim::Ready(body));
        }
        if *loading {
            return None;
        }
        *loading = true;
        Some(LoadClaim::Read(reference.clone()))
    }
    /// Faults the owner on a real read failure; a broken reader also makes the
    /// store unavailable. Deliberate reader pauses stay retryable.
    fn record_read_fault(&self, cause: &io::Error) {
        if cause.kind() == io::ErrorKind::Interrupted {
            return;
        }
        let Some(core) = self.core.upgrade() else {
            return;
        };
        core.owner_faults
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(self.owner)
            .or_insert_with(|| cause.to_string());
        core.faults.fetch_add(1, Ordering::AcqRel);
        self.note_broken_reader(cause);
    }
    /// Makes the store unavailable when its reader is gone.
    fn note_broken_reader(&self, cause: &io::Error) {
        if cause.kind() == io::ErrorKind::BrokenPipe
            && let Some(core) = self.core.upgrade()
        {
            ChunkStoreHandle(core).set_health(Health::Unavailable(cause.to_string()));
        }
    }
    /// Releases the read claim, keeps a weak resident handle to a successful
    /// read, and wakes loaders waiting on the claim.
    fn finish_load(&self, result: &io::Result<Arc<String>>) {
        let mut was_late = false;
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let State::Committed {
            resident,
            loading,
            late,
            ..
        } = &mut *state
        {
            *loading = false;
            was_late = std::mem::take(late);
            if let Ok(body) = result {
                *resident = Arc::downgrade(body);
            }
        }
        drop(state);
        self.changed.notify_all();
        if was_late && let Some(core) = self.core.upgrade() {
            core.frame_reads.late_read_ended();
            core.epoch.waits().announce();
        }
    }
    /// Retained reads use the foreground cache; scans use the scan cache.
    fn cache_body(&self, core: &Core, retain: bool, body: Arc<String>) {
        let cache = if retain {
            &core.cache
        } else {
            &core.scan_cache
        };
        cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(self.id, self.owner, body);
    }
}

/// Readers that were closed on purpose are no failure of the text.
fn paused_or(core: &Weak<Core>, cause: io::Error) -> io::Error {
    let paused = cause.kind() == io::ErrorKind::BrokenPipe
        && core
            .upgrade()
            .is_some_and(|core| core.bulk_stopped.load(Ordering::Acquire));
    if paused {
        io::Error::new(
            io::ErrorKind::Interrupted,
            "Text readers are paused for session reset or shutdown",
        )
    } else {
        cause
    }
}

enum LoadClaim {
    Ready(Arc<String>),
    Read(ChunkReference),
}
