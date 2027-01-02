use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

use t3_core::{VerifiedProjectIdentity, sha256_hex};
use t3_rustgraph::{
    ContextProfile, ContextRequestV3, RustGraph, context::ContextView, context_pack_v3,
    format_context_pack_v3, format_context_pack_v3_with_profile,
    format_context_pack_v3_with_profile_snippets, resident::MemoryBudget, rustgraph_dir_for,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

const ALL_PROFILES: [ContextProfile; 5] = [
    ContextProfile::Worker,
    ContextProfile::Build,
    ContextProfile::Coding,
    ContextProfile::Review,
    ContextProfile::Explorer,
];

struct Fixture {
    dir: PathBuf,
    root: PathBuf,
    data: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn git(dir: &Path, args: &[&str]) -> Result {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .current_dir(dir)
        .args([
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(())
}

impl Fixture {
    fn new(label: &str) -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "v012-profiles-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("repo");
        let data = dir.join("data");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&data)?;
        let f = Self { dir, root, data };
        f.write(
            "src/common/util.rs",
            "// 公共校验工具：防止负数金额和空订单号\n\
             pub fn validate_amount(amount: i64) -> bool {\n\
                 amount > 0\n\
             }\n\
             pub fn record_audit(tag: &str, amount: i64) -> i64 {\n\
                 let _ = tag;\n\
                 amount\n\
             }\n",
        )?;
        f.write(
            "src/billing/core.rs",
            "use crate::common::util::{record_audit, validate_amount};\n\
             pub trait BillingOp {\n\
                 fn settle(&self, amount: i64, fee: i64, enabled: bool) -> i64;\n\
             }\n\
             pub struct InvoiceOp;\n\
             impl BillingOp for InvoiceOp {\n\
                 fn settle(&self, amount: i64, fee: i64, enabled: bool) -> i64 {\n\
                     settle_invoice(amount, fee, enabled)\n\
                 }\n\
             }\n\
             // 结算核心逻辑：必须先校验金额再记录审计日志\n\
             pub fn settle_invoice(amount: i64, fee: i64, enabled: bool) -> i64 {\n\
                 if !enabled {\n\
                     return 0;\n\
                 }\n\
                 if !validate_amount(amount) {\n\
                     return -1;\n\
                 }\n\
                 let total = amount + fee;\n\
                 record_audit(\"invoice\", total)\n\
             }\n",
        )?;
        f.write(
            "src/billing/sibling.rs",
            "use crate::billing::core::BillingOp;\n\
             use crate::common::util::{record_audit, validate_amount};\n\
             pub struct RefundOp;\n\
             impl BillingOp for RefundOp {\n\
                 fn settle(&self, amount: i64, fee: i64, enabled: bool) -> i64 {\n\
                     settle_refund(amount, fee, enabled)\n\
                 }\n\
             }\n\
             // 退款兄弟流程：保持与结算一致的守卫与审计契约\n\
             pub fn settle_refund(amount: i64, fee: i64, enabled: bool) -> i64 {\n\
                 if !enabled {\n\
                     return 0;\n\
                 }\n\
                 if !validate_amount(amount) {\n\
                     return -1;\n\
                 }\n\
                 let total = amount + fee;\n\
                 record_audit(\"refund\", total)\n\
             }\n",
        )?;
        f.write(
            "src/billing/guards.rs",
            "use crate::billing::core::settle_invoice;\n\
             // 上游守卫调用方：检查开关与上限\n\
             pub fn apply_settlement(amount: i64, fee: i64, enabled: bool) -> i64 {\n\
                 if amount > 10_000 {\n\
                     return -2;\n\
                 }\n\
                 settle_invoice(amount, fee, enabled)\n\
             }\n",
        )?;
        f.write(
            "tests/billing_test.rs",
            "use crate::billing::core::settle_invoice;\n\
             use crate::billing::sibling::settle_refund;\n\
             #[test]\n\
             fn settle_invoice_and_refund_work() {\n\
                 assert_eq!(settle_invoice(100, 5, true), 105);\n\
                 assert_eq!(settle_refund(100, 5, true), 105);\n\
             }\n",
        )?;
        // Seed git history so cochange_related picks up sibling.rs alongside core.rs.
        git(&f.root, &["init", "-q"])?;
        git(&f.root, &["add", "-A"])?;
        git(&f.root, &["commit", "-qm", "init"])?;
        for round in 0..3 {
            for rel in ["src/billing/core.rs", "src/billing/sibling.rs"] {
                let path = f.root.join(rel);
                let mut text = fs::read_to_string(&path)?;
                text.push_str(&format!("// 协同变更记录 {round}\n"));
                fs::write(path, text)?;
            }
            git(&f.root, &["add", "-A"])?;
            git(&f.root, &["commit", "-qm", &format!("cochange-{round}")])?;
        }
        Ok(f)
    }

    fn write(&self, rel: &str, body: &str) -> Result {
        let p = self.root.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, body)?;
        Ok(())
    }

    fn index(&self) -> Result<VerifiedProjectIdentity> {
        let id = VerifiedProjectIdentity::bind(&self.root)?;
        let _ = RustGraph::open_or_sync(&self.data, &id)?;
        Ok(id)
    }

    fn snapshot_hashes(&self, id: &VerifiedProjectIdentity) -> Result<BTreeMap<String, String>> {
        let mut hashes = BTreeMap::new();
        for rel in [
            "src/common/util.rs",
            "src/billing/core.rs",
            "src/billing/sibling.rs",
            "src/billing/guards.rs",
            "tests/billing_test.rs",
        ] {
            let bytes = fs::read(self.root.join(rel))?;
            hashes.insert(format!("repo:{rel}"), sha256_hex(&bytes));
        }
        let db_dir = rustgraph_dir_for(&self.data, id);
        let db_path = db_dir.join("graph.sqlite");
        hashes.insert("db:graph.sqlite".into(), sha256_hex(&fs::read(db_path)?));
        for ext in ["wal", "shm", "journal"] {
            assert!(
                !db_dir.join(format!("graph.sqlite-{ext}")).exists(),
                "unexpected sqlite sidecar graph.sqlite-{ext}"
            );
        }
        Ok(hashes)
    }
}

#[test]
fn profile_parse_and_serde_roundtrip() -> Result {
    for (raw, expected) in [
        ("worker", ContextProfile::Worker),
        (" WORKER ", ContextProfile::Worker),
        ("build", ContextProfile::Build),
        ("Build\n", ContextProfile::Build),
        ("\tcoding", ContextProfile::Coding),
        ("CoDiNg", ContextProfile::Coding),
        ("review", ContextProfile::Review),
        ("REVIEW", ContextProfile::Review),
        ("explorer", ContextProfile::Explorer),
        ("  ExPlOrEr  ", ContextProfile::Explorer),
    ] {
        let parsed = ContextProfile::parse(raw).ok_or("expected valid profile")?;
        assert_eq!(parsed, expected);
        assert_eq!(parsed.as_str(), raw.trim().to_ascii_lowercase());
        let json = serde_json::to_string(&parsed)?;
        assert_eq!(json, format!("\"{}\"", expected.as_str()));
        let back: ContextProfile = serde_json::from_str(&json)?;
        assert_eq!(back, expected);
    }
    for bad in ["", "   ", "admin", "worker_2", "build-mode", "unknown"] {
        assert_eq!(ContextProfile::parse(bad), None, "should reject {bad:?}");
    }
    Ok(())
}

#[test]
fn none_profile_is_byte_identical_and_zero_budget_is_empty() -> Result {
    let f = Fixture::new("none-eq")?;
    let id = f.index()?;
    let ro = RustGraph::open_readonly_offline(&f.data, &id)?.ok_or("missing graph")?;
    let req = ContextRequestV3 {
        query: Some("settle_invoice".into()),
        budget_bytes: 8000,
        ..Default::default()
    };
    let pack = context_pack_v3(ContextView::Store(&ro), &req)?;
    for budget in [0usize, 600, 2000, 4000, 6000, 8000, 10240] {
        let base = format_context_pack_v3(&pack, budget);
        let with_none =
            format_context_pack_v3_with_profile(ContextView::Store(&ro), &pack, budget, None)?;
        assert_eq!(with_none, base, "budget={budget}");
    }
    for profile in ALL_PROFILES {
        let empty =
            format_context_pack_v3_with_profile(ContextView::Store(&ro), &pack, 0, Some(profile))?;
        assert_eq!(empty, "", "profile={profile:?} budget=0");
    }
    Ok(())
}

#[test]
fn all_five_profiles_emit_expected_sections_from_pure_query() -> Result {
    let f = Fixture::new("sections")?;
    let id = f.index()?;
    let ro = RustGraph::open_readonly_offline(&f.data, &id)?.ok_or("missing graph")?;
    let req = ContextRequestV3 {
        query: Some("settle_invoice".into()),
        budget_bytes: 10240,
        ..Default::default()
    };
    let pack = context_pack_v3(ContextView::Store(&ro), &req)?;
    assert!(!pack.anchors.is_empty(), "anchors should be populated");
    assert!(!pack.evidence_refs.is_empty(), "evidence_refs expected");

    let build = format_context_pack_v3_with_profile(
        ContextView::Store(&ro),
        &pack,
        10240,
        Some(ContextProfile::Build),
    )?;
    assert!(
        build.contains("## Build Wiring & Reference Files"),
        "{build}"
    );
    assert!(build.contains("### Target Files"), "{build}");
    assert!(build.contains("src/billing/core.rs"), "{build}");
    assert!(build.contains("### Sibling Templates"), "{build}");
    assert!(build.contains("src/billing/sibling.rs"), "{build}");
    assert!(build.contains("### Related Tests & Fixtures"), "{build}");
    assert!(build.contains("tests/billing_test.rs"), "{build}");
    assert!(build.contains("_Build profile:"), "{build}");

    let coding = format_context_pack_v3_with_profile(
        ContextView::Store(&ro),
        &pack,
        10240,
        Some(ContextProfile::Coding),
    )?;
    assert!(
        coding.contains("## Redline Invariants & Blast Map"),
        "{coding}"
    );
    assert!(coding.contains("### Caller Guard Context"), "{coding}");
    assert!(coding.contains("src/billing/guards.rs:L"), "{coding}");
    assert!(
        !coding.contains("|>"),
        "inline_snippets=false must omit guard window: {coding}"
    );
    assert!(coding.contains("### Regression Tests"), "{coding}");
    assert!(coding.contains("tests/billing_test.rs"), "{coding}");
    assert!(coding.contains("_Coding profile:"), "{coding}");

    // Trait-implementor query exercises blast sibling recall in both Build and Coding.
    let trait_pack = context_pack_v3(
        ContextView::Store(&ro),
        &ContextRequestV3 {
            symbols: vec!["InvoiceOp::settle".into()],
            budget_bytes: 10240,
            ..Default::default()
        },
    )?;
    let trait_coding = format_context_pack_v3_with_profile(
        ContextView::Store(&ro),
        &trait_pack,
        10240,
        Some(ContextProfile::Coding),
    )?;
    assert!(
        trait_coding.contains("### Blast Siblings / Contract Peers"),
        "{trait_coding}"
    );
    assert!(
        trait_coding.contains("src/billing/sibling.rs"),
        "{trait_coding}"
    );

    let explorer = format_context_pack_v3_with_profile(
        ContextView::Store(&ro),
        &pack,
        10240,
        Some(ContextProfile::Explorer),
    )?;
    assert!(
        explorer.contains("## Architecture Slice & Call Chain"),
        "{explorer}"
    );
    assert!(explorer.contains("### Module Slice"), "{explorer}");
    assert!(
        explorer.contains("### 1-Hop Callers & Callees"),
        "{explorer}"
    );
    assert!(
        explorer.contains("caller src/billing/guards.rs:L"),
        "{explorer}"
    );
    assert!(
        !explorer.contains("|>"),
        "inline_snippets=false must omit guard window: {explorer}"
    );
    assert!(
        explorer.contains("callee src/billing/core.rs:L")
            && explorer.contains("-> src/common/util.rs"),
        "{explorer}"
    );
    assert!(explorer.contains("_Explorer profile:"), "{explorer}");

    let worker = format_context_pack_v3_with_profile(
        ContextView::Store(&ro),
        &pack,
        10240,
        Some(ContextProfile::Worker),
    )?;
    assert!(worker.contains("## Anchors"), "{worker}");
    assert!(worker.contains("_Worker profile:"), "{worker}");

    let review = format_context_pack_v3_with_profile(
        ContextView::Store(&ro),
        &pack,
        10240,
        Some(ContextProfile::Review),
    )?;
    assert!(review.contains("## Anchors"), "{review}");
    assert!(review.contains("_Review profile:"), "{review}");

    // Explicit include_source_windows=true and inline_snippets=true packs both emit `|>` windows.
    for profile in [ContextProfile::Coding, ContextProfile::Explorer] {
        let with_win = format_context_pack_v3_with_profile_snippets(
            ContextView::Store(&ro),
            &pack,
            10240,
            Some(profile),
            true,
        )?;
        assert!(
            with_win.contains("|>"),
            "explicit include_source_windows=true must emit guard window for {profile:?}: {with_win}"
        );
    }
    let inline_pack = context_pack_v3(
        ContextView::Store(&ro),
        &ContextRequestV3 {
            query: Some("settle_invoice".into()),
            budget_bytes: 10240,
            inline_snippets: true,
            ..Default::default()
        },
    )?;
    assert!(!inline_pack.inline_snippets.is_empty());
    for profile in [ContextProfile::Coding, ContextProfile::Explorer] {
        let with_inline = format_context_pack_v3_with_profile(
            ContextView::Store(&ro),
            &inline_pack,
            10240,
            Some(profile),
        )?;
        assert!(
            with_inline.contains("|>"),
            "inline_snippets=true pack must emit guard window for {profile:?}: {with_inline}"
        );
    }
    Ok(())
}

#[test]
fn budgets_utf8_and_read_slices_floor_and_store_resident_parity() -> Result {
    let f = Fixture::new("parity")?;
    let id = f.index()?;
    let ro = RustGraph::open_readonly_offline(&f.data, &id)?.ok_or("missing graph")?;
    let snap = ro
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("missing snapshot")?;
    let before = f.snapshot_hashes(&id)?;

    let req = ContextRequestV3 {
        query: Some("settle_invoice".into()),
        budget_bytes: 10240,
        ..Default::default()
    };
    let pack_store = context_pack_v3(ContextView::Store(&ro), &req)?;
    let pack_res = context_pack_v3(ContextView::Resident(&snap), &req)?;
    assert_eq!(pack_store, pack_res);
    assert!(!pack_store.evidence_refs.is_empty());

    for budget in [1usize, 16, 64, 256, 600, 2000, 4000, 6000, 8000, 10240] {
        let base_full = format_context_pack_v3(&pack_store, budget);
        let base_has_slices = base_full.contains("## Read Slices\n");
        let none_store = format_context_pack_v3_with_profile(
            ContextView::Store(&ro),
            &pack_store,
            budget,
            None,
        )?;
        let none_res = format_context_pack_v3_with_profile(
            ContextView::Resident(&snap),
            &pack_res,
            budget,
            None,
        )?;
        assert_eq!(none_store, none_res);
        assert_eq!(none_store, base_full);

        for profile in ALL_PROFILES {
            let s_out = format_context_pack_v3_with_profile(
                ContextView::Store(&ro),
                &pack_store,
                budget,
                Some(profile),
            )?;
            let r_out = format_context_pack_v3_with_profile(
                ContextView::Resident(&snap),
                &pack_res,
                budget,
                Some(profile),
            )?;
            assert_eq!(
                s_out, r_out,
                "Store vs Resident mismatch for {profile:?} budget={budget}"
            );
            assert!(
                s_out.len() <= budget,
                "overflow for {profile:?} budget={budget}: len={}",
                s_out.len()
            );
            assert!(std::str::from_utf8(s_out.as_bytes()).is_ok());
            if base_has_slices {
                assert!(
                    s_out.contains("## Read Slices\n"),
                    "lost ## Read Slices for {profile:?} budget={budget}:\n{s_out}"
                );
            }
        }
    }

    let after = f.snapshot_hashes(&id)?;
    assert_eq!(before, after, "readonly profile rendering mutated disk");
    Ok(())
}
