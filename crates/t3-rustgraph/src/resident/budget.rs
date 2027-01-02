use super::snapshot::{GraphSnapshot, ResidentStamp, build, publish_and_retain};
use crate::RustGraph;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};
use t3_core::T3Result;

const MIB: usize = 1024 * 1024;
const MIN_MEMORY_BUDGET_MB: i64 = 16;
const MAX_MEMORY_BUDGET_MB: i64 = 512;

/// Default managed resident pool budget (`64 MiB`).
///
/// This caps managed resident snapshot bytes (`managed_bytes`), not whole-process OS RSS.
pub const DEFAULT_MEMORY_BUDGET_BYTES: usize = 64 * MIB;
pub const MIN_MEMORY_BUDGET_BYTES: usize = 16 * MIB;
pub const MAX_MEMORY_BUDGET_BYTES: usize = 512 * MIB;
pub const RESIDENT_BUDGET_ENV_VAR: &str = "RUSTGRAPH_RESIDENT_BUDGET_MB";

#[derive(Clone)]
pub struct MemoryBudget {
    used: Arc<AtomicUsize>,
    max: usize,
}
impl Default for MemoryBudget {
    /// Builds a managed resident pool budget (not whole-process OS RSS) from
    /// [`RESIDENT_BUDGET_ENV_VAR`] as integer MiB, clamped to `16..=512 MiB`,
    /// falling back to `64 MiB` when missing or invalid.
    fn default() -> Self {
        Self::from_env()
    }
}
impl MemoryBudget {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            used: Arc::default(),
            max: max_bytes,
        }
    }
    /// Parses an optional MiB value for the managed resident pool budget
    /// (not process RSS): trims whitespace, parses as `i64`, clamps to
    /// `16..=512 MiB`, and falls back to [`DEFAULT_MEMORY_BUDGET_BYTES`] (`64 MiB`)
    /// when missing or invalid.
    pub fn bytes_from_env_mb(raw: Option<&str>) -> usize {
        let Some(mb) = raw.and_then(|s| s.trim().parse::<i64>().ok()) else {
            return DEFAULT_MEMORY_BUDGET_BYTES;
        };
        let clamped = mb.clamp(MIN_MEMORY_BUDGET_MB, MAX_MEMORY_BUDGET_MB);
        usize::try_from(clamped).map_or(DEFAULT_MEMORY_BUDGET_BYTES, |mib| mib * MIB)
    }
    /// Reads [`RESIDENT_BUDGET_ENV_VAR`] on each call to construct a managed
    /// resident pool budget (clamped to `16..=512 MiB`, fallback `64 MiB`).
    pub fn from_env() -> Self {
        let raw = std::env::var(RESIDENT_BUDGET_ENV_VAR).ok();
        Self::new(Self::bytes_from_env_mb(raw.as_deref()))
    }
    pub fn used_bytes(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }
    pub fn max_bytes(&self) -> usize {
        self.max
    }
    pub fn try_acquire(&self, bytes: usize) -> Option<MemoryPermit> {
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                n.checked_add(bytes).filter(|&total| total <= self.max)
            })
            .ok()?;
        Some(MemoryPermit {
            used: self.used.clone(),
            bytes,
        })
    }
    pub(super) fn owns(&self, permit: &MemoryPermit) -> bool {
        Arc::ptr_eq(&self.used, &permit.used)
    }
}
pub struct MemoryPermit {
    used: Arc<AtomicUsize>,
    pub(super) bytes: usize,
}
impl MemoryPermit {
    // The builder adds to one reservation as the exact index sizes become known.
    pub(super) fn resize(
        &mut self,
        bytes: usize,
        reserve: &impl Fn(usize) -> Option<Self>,
    ) -> bool {
        if bytes > self.bytes {
            let Some(mut extra) = reserve(bytes - self.bytes) else {
                return false;
            };
            extra.bytes = 0;
        } else if bytes < self.bytes {
            self.used.fetch_sub(self.bytes - bytes, Ordering::AcqRel);
        }
        self.bytes = bytes;
        true
    }
}
impl Drop for MemoryPermit {
    fn drop(&mut self) {
        self.used.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct ResidentProjectKey {
    pub canonical_slug: String,
    pub scope_hash: String,
    pub worktree_id: String,
}

#[derive(Debug, Clone, Copy)]
pub struct PoolStats {
    pub project_count: usize,
    pub used_bytes: usize,
    pub max_bytes: usize,
    pub evictions: u64,
    pub hits: u64,
    pub misses: u64,
}
struct PoolEntry {
    snapshot: Arc<GraphSnapshot>,
    touch: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheOutcome {
    Warm,
    Built,
    Store,
    Busy,
    Failed,
}

const MAX_CONCURRENT_BUILDS: usize = 2;
#[derive(Default)]
struct KeySlot(Mutex<()>);

struct BuildPermit<'a>(&'a AtomicUsize);
impl Drop for BuildPermit<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// Immutable snapshots are shared across workers. Only same-key writers queue.
#[derive(Default)]
pub struct ResidentGraphPool {
    budget: MemoryBudget,
    entries: RwLock<HashMap<ResidentProjectKey, PoolEntry>>,
    inflight: Mutex<HashMap<ResidentProjectKey, Arc<KeySlot>>>,
    active: AtomicUsize,
    evict_lock: Mutex<()>,
    clock: AtomicU64,
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
}
impl ResidentGraphPool {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            budget: MemoryBudget::new(max_bytes),
            ..Self::default()
        }
    }
    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed)
    }
    fn lookup(
        &self,
        key: &ResidentProjectKey,
        stamp: Option<&ResidentStamp>,
    ) -> Option<Arc<GraphSnapshot>> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        entries
            .get(key)
            .filter(|entry| stamp.is_none_or(|s| s == &entry.snapshot.stamp))
            .map(|entry| {
                entry.touch.store(self.tick(), Ordering::Relaxed);
                entry.snapshot.clone()
            })
    }
    fn record(&self, hit: bool) {
        if hit { &self.hits } else { &self.misses }.fetch_add(1, Ordering::Relaxed);
    }
    pub fn get_snapshot(&self, key: &ResidentProjectKey) -> Option<Arc<GraphSnapshot>> {
        let found = self.lookup(key, None);
        self.record(found.is_some());
        found
    }
    pub fn try_get(&self, graph: &RustGraph) -> T3Result<Option<Arc<GraphSnapshot>>> {
        let found = self.lookup(&graph.resident_key(), Some(&ResidentStamp::load(graph)?));
        self.record(found.is_some());
        Ok(found)
    }
    fn with_slot<T>(&self, key: &ResidentProjectKey, run: impl FnOnce() -> T) -> T {
        let slot = self
            .inflight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key.clone())
            .or_default()
            .clone();
        let guard = slot.0.lock().unwrap_or_else(|e| e.into_inner());
        let result = run();
        drop(guard);
        let mut slots = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        // Only this caller and the map hold references once the last waiter exits.
        if Arc::strong_count(&slot) == 2 {
            slots.remove(key);
        }
        drop(slot);
        result
    }
    fn reserve(&self, key: &ResidentProjectKey, bytes: usize) -> Option<MemoryPermit> {
        if bytes > self.budget.max_bytes() {
            return None;
        }
        if let Some(p) = self.budget.try_acquire(bytes) {
            return Some(p);
        }
        let _evict = self.evict_lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(p) = self.budget.try_acquire(bytes) {
                return Some(p);
            }
            let removed = {
                let mut entries = self.entries.write().unwrap_or_else(|e| e.into_inner());
                let victim = entries
                    .iter()
                    .filter(|(k, e)| *k != key && Arc::strong_count(&e.snapshot) == 1)
                    .min_by_key(|(_, e)| e.touch.load(Ordering::Relaxed))
                    .map(|(k, _)| k.clone())?;
                entries.remove(&victim)?
            };
            drop(removed);
            self.evictions.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn load_or_refresh(&self, graph: &RustGraph) -> T3Result<Option<Arc<GraphSnapshot>>> {
        self.load_or_refresh_detailed(graph)
            .map(|(snapshot, _)| snapshot)
    }
    pub fn load_or_refresh_detailed(
        &self,
        graph: &RustGraph,
    ) -> T3Result<(Option<Arc<GraphSnapshot>>, CacheOutcome)> {
        let key = graph.resident_key();
        let stamp = ResidentStamp::load(graph)?;
        if let Some(hit) = self.lookup(&key, Some(&stamp)) {
            self.record(true);
            return Ok((Some(hit), CacheOutcome::Warm));
        }
        let result = self.with_slot(&key, || {
            let stamp = ResidentStamp::load(graph)?;
            if let Some(hit) = self.lookup(&key, Some(&stamp)) {
                return Ok((Some(hit), CacheOutcome::Warm));
            }
            if self
                .active
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < MAX_CONCURRENT_BUILDS).then_some(n + 1)
                })
                .is_err()
            {
                return Ok((None, CacheOutcome::Busy));
            }
            let _permit = BuildPermit(&self.active);
            // Pin the preceding generation against concurrent LRU eviction during refresh.
            let previous = self
                .entries
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
                .map(|e| e.snapshot.clone());
            if previous.as_ref().is_some_and(|s| stamp.precedes(&s.stamp)) {
                return Ok((None, CacheOutcome::Busy));
            }
            let Some(next) = build(graph, &self.budget, |bytes| self.reserve(&key, bytes))? else {
                return Ok((None, CacheOutcome::Store));
            };
            if next.stamp != stamp || ResidentStamp::load(graph)? != stamp {
                return Ok((None, CacheOutcome::Busy));
            }
            let mut entries = self.entries.write().unwrap_or_else(|e| e.into_inner());
            if entries.get(&key).map(|e| &e.snapshot.stamp) != previous.as_ref().map(|s| &s.stamp) {
                return Ok((None, CacheOutcome::Busy));
            }
            entries.insert(
                key.clone(),
                PoolEntry {
                    snapshot: next.clone(),
                    touch: AtomicU64::new(self.tick()),
                },
            );
            drop(entries);
            Ok((Some(next), CacheOutcome::Built))
        });
        self.record(matches!(result, Ok((_, CacheOutcome::Warm))));
        result
    }
    pub(crate) fn publish_for(
        &self,
        graph: &RustGraph,
        dir: &t3_core::SafePathGuard,
    ) -> T3Result<Option<Arc<GraphSnapshot>>> {
        let key = graph.resident_key();
        publish_and_retain(graph, dir, &self.budget, |bytes| self.reserve(&key, bytes))
    }
    pub fn insert_verified(
        &self,
        graph: &RustGraph,
        snapshot: Arc<GraphSnapshot>,
    ) -> T3Result<bool> {
        if !self.budget.owns(&snapshot._permit) || graph.project_root != snapshot.project_root {
            return Ok(false);
        }
        let key = graph.resident_key();
        self.with_slot(&key, || {
            let current = ResidentStamp::load(graph)?;
            if current != snapshot.stamp {
                return Ok(false);
            }
            let mut entries = self.entries.write().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = entries.get(&key) {
                if snapshot.stamp.precedes(&existing.snapshot.stamp) {
                    return Ok(false);
                }
                if existing.snapshot.stamp == snapshot.stamp {
                    existing.touch.store(self.tick(), Ordering::Relaxed);
                    return Ok(true);
                }
            }
            let replaced = entries.insert(
                key.clone(),
                PoolEntry {
                    snapshot,
                    touch: AtomicU64::new(self.tick()),
                },
            );
            drop(entries);
            drop(replaced);
            Ok(true)
        })
    }
    pub fn invalidate(&self, key: &ResidentProjectKey) {
        self.with_slot(key, || {
            let old = self
                .entries
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(key);
            drop(old);
        });
    }
    pub fn stats(&self) -> PoolStats {
        PoolStats {
            project_count: self.entries.read().unwrap_or_else(|e| e.into_inner()).len(),
            used_bytes: self.budget.used_bytes(),
            max_bytes: self.budget.max_bytes(),
            evictions: self.evictions.load(Ordering::Relaxed),
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
        }
    }
}
