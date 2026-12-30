//! Optional, process-shared read snapshots. No background work or Hook integration.
mod budget;
mod csr;
mod snapshot;

pub use budget::{
    CacheOutcome, DEFAULT_MEMORY_BUDGET_BYTES, MemoryBudget, MemoryPermit, PoolStats,
    ResidentGraphPool, ResidentProjectKey,
};
pub use snapshot::GraphSnapshot;
pub(crate) use snapshot::build;
