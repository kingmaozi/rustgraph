//! R28: resident pool default is 64 MiB, configured by
//! `RUSTGRAPH_RESIDENT_BUDGET_MB`, clamped to 16..=512 MiB, with a safe
//! fallback to the default for missing/invalid values. These tests never
//! mutate the process environment; the parser is exercised as a pure
//! function and the default wiring is checked by reading (not writing) it.

use t3_rustgraph::resident::{
    DEFAULT_MEMORY_BUDGET_BYTES, MAX_MEMORY_BUDGET_BYTES, MIN_MEMORY_BUDGET_BYTES, MemoryBudget,
    RESIDENT_BUDGET_ENV_VAR, ResidentGraphPool,
};

const MIB: usize = 1024 * 1024;

#[test]
fn r28_default_budget_is_64_mib() {
    assert_eq!(DEFAULT_MEMORY_BUDGET_BYTES, 64 * MIB);
    assert_eq!(MIN_MEMORY_BUDGET_BYTES, 16 * MIB);
    assert_eq!(MAX_MEMORY_BUDGET_BYTES, 512 * MIB);
    assert_eq!(RESIDENT_BUDGET_ENV_VAR, "RUSTGRAPH_RESIDENT_BUDGET_MB");
}

#[test]
fn r28_missing_or_invalid_env_falls_back_to_default() {
    for raw in [
        None,
        Some(""),
        Some("   "),
        Some("abc"),
        Some("12.5"),
        Some("64MB"),
        Some("0x40"),
        Some("999999999999999999999999999999"),
        Some("6 4"),
    ] {
        assert_eq!(
            MemoryBudget::bytes_from_env_mb(raw),
            DEFAULT_MEMORY_BUDGET_BYTES,
            "raw={raw:?}"
        );
    }
}

#[test]
fn r28_env_mb_is_clamped_to_16_through_512_mib() {
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("0")), 16 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("8")), 16 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("15")), 16 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("-1")), 16 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("16")), 16 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("64")), 64 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some(" 128 ")), 128 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("+32")), 32 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("512")), 512 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("513")), 512 * MIB);
    assert_eq!(MemoryBudget::bytes_from_env_mb(Some("1024")), 512 * MIB);
}

#[test]
fn r28_default_and_pool_construction_use_the_env_parser() {
    let expected =
        MemoryBudget::bytes_from_env_mb(std::env::var(RESIDENT_BUDGET_ENV_VAR).ok().as_deref());
    assert_eq!(MemoryBudget::default().max_bytes(), expected);
    assert_eq!(MemoryBudget::from_env().max_bytes(), expected);
    assert_eq!(ResidentGraphPool::default().stats().max_bytes, expected);
    let clamped = ResidentGraphPool::new(MemoryBudget::bytes_from_env_mb(Some("8")));
    assert_eq!(clamped.stats().max_bytes, 16 * MIB);
}

#[test]
fn r28_explicit_new_budget_stays_exact() {
    assert_eq!(MemoryBudget::new(10).max_bytes(), 10);
    assert_eq!(MemoryBudget::new(0).max_bytes(), 0);
    assert_eq!(ResidentGraphPool::new(10).stats().max_bytes, 10);
}
