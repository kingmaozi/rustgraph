//! Optional, process-shared read snapshots. Hooks never build or publish snapshots.
mod budget;
mod csr;
mod snapshot;

pub use budget::{
    CacheOutcome, DEFAULT_MEMORY_BUDGET_BYTES, MAX_MEMORY_BUDGET_BYTES, MIN_MEMORY_BUDGET_BYTES,
    MemoryBudget, MemoryPermit, PoolStats, RESIDENT_BUDGET_ENV_VAR, ResidentGraphPool,
    ResidentProjectKey,
};
pub use snapshot::GraphSnapshot;
pub(crate) use snapshot::{build, publish};

mod publication;
pub(crate) use publication::Publication;
