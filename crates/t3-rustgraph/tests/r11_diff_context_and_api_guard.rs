use std::{fs, path::PathBuf};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::{context::*, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Temp {
    fn new() -> Result<Self> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "r11-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&p)?;
        Ok(Self(p))
    }
    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }
    fn write(&self, file: &str, source: &str) -> Result {
        let path = self.repo().join(file);
        fs::create_dir_all(path.parent().ok_or("parent")?)?;
        fs::write(path, source)?;
        Ok(())
    }
    fn sync(&self) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(&self.0.join("hub"), &Identity::bind(self.repo())?)?.0)
    }
}
fn range(path: &str, old: (u32, u32), new: (u32, u32)) -> ChangedRange {
    ChangedRange {
        rel_path: path.into(),
        old_line_start: old.0,
        old_line_end: old.1,
        new_line_start: new.0,
        new_line_end: new.1,
        kind: DiffChangeKind::Modified,
    }
}
fn check(f: &Temp, req: ReviewBriefRequest) -> Result<ReviewBrief> {
    let db = f.sync()?.db_path().to_owned();
    let state = || -> Result<_> {
        for ext in ["sqlite-wal", "sqlite-shm", "sqlite-journal"] {
            assert!(!db.with_extension(ext).exists());
        }
        Ok((fs::metadata(&db)?.modified()?, fs::read(&db)?))
    };
    let prior = state()?;
    let ro = RustGraph::open_readonly_offline(&f.0.join("hub"), &Identity::bind(f.repo())?)?
        .ok_or("readonly")?;
    let snapshot = ro
        .build_resident_snapshot(&Default::default())?
        .ok_or("snapshot")?;
    let store = review_brief(ContextView::Store(&ro), None, &req)?;
    let resident = review_brief(ContextView::Resident(&snapshot), None, &req)?;
    assert_eq!(store, resident);
    assert_eq!(serde_json::to_vec(&store)?, serde_json::to_vec(&resident)?);
    assert!(prior == state()?);
    assert!(!store.baseline_degraded);
    Ok(store)
}
#[test]
fn guard_matches_indexed_base() -> Result {
    let old = "pub fn gone(){}\npub fn change(){}\npub fn body(){}\n// before\npub fn documented(){}\npub fn kept(){}\n";
    let base = Temp::new()?;
    base.write("api.rs", old)?;
    let prior = base.sync()?;
    let f = Temp::new()?;
    f.write("api.rs","pub fn change(x:u8){}\npub fn body(){let _=1;}\n// after\npub fn documented(){}\npub fn kept(){}\n")?;
    let mut req = ReviewBriefRequest {
        changes: vec![range("./api.rs", (1, 4), (1, 3))],
        base_files: [("./api.rs".into(), old.into())].into(),
        ..Default::default()
    };
    let brief = check(&f, req.clone())?;
    let head = f.sync()?;
    let indexed = review_brief(
        ContextView::Store(&head),
        Some(ContextView::Store(&prior)),
        &ReviewBriefRequest {
            base_files: Default::default(),
            ..req.clone()
        },
    )?;
    assert_eq!(indexed.incremental_arch_alerts.len(), 2);
    assert_eq!(
        brief.incremental_arch_alerts,
        indexed.incremental_arch_alerts
    );
    assert_eq!(brief.risk_level, "high");
    assert!(brief.unmodified_callers.is_empty());
    let alerts = &brief.incremental_arch_alerts;
    for (i, (name, message)) in [
        ("gone", "export deleted"),
        ("change", "export signature changed"),
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(alerts[i].rule, "public_api_guard");
        assert_eq!(alerts[i].symbol.as_deref(), Some(*name));
        assert_eq!(alerts[i].message, *message);
    }
    req.arch_rules = Some(ArchRuleSet {
        exclude_path_prefixes: vec!["api.rs".into()],
        ..Default::default()
    });
    assert!(check(&f, req.clone())?.incremental_arch_alerts.is_empty());
    req.arch_rules = Some(ArchRuleSet {
        public_api_baseline: Some(PublicApiBaseline {
            exported_symbols: vec![ExportedApiEntry {
                rel_path: "./api.rs".into(),
                qualified_name: "explicit".into(),
                kind: "function".into(),
                sig_fp: None,
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    let explicit = check(&f, req.clone())?;
    assert_eq!(explicit.incremental_arch_alerts.len(), 1);
    assert_eq!(
        explicit.incremental_arch_alerts[0].symbol.as_deref(),
        Some("explicit")
    );
    assert_eq!(
        review_brief(
            ContextView::Store(&head),
            Some(ContextView::Store(&prior)),
            &req
        )?
        .incremental_arch_alerts,
        explicit.incremental_arch_alerts
    );
    Ok(())
}

#[test]
fn bundled_base_is_skipped() -> Result {
    let f = Temp::new()?;
    f.write("a.ts", "export function active(){}")?;
    let brief = check(
        &f,
        ReviewBriefRequest {
            changes: vec![range("a.ts", (1, 1), (1, 1))],
            base_files: [(
                "a.ts".into(),
                format!("export function bundled(){{}}//{}", "x".repeat(20000)),
            )]
            .into(),
            ..Default::default()
        },
    )?;
    assert!(brief.incremental_arch_alerts.is_empty());
    assert!(
        brief
            .changed_symbols
            .iter()
            .all(|s| s.qualified_name != "bundled")
    );
    Ok(())
}

#[test]
fn moved_module_includes_late_symbols_and_old_imports() -> Result {
    for (line, edit) in [(0, false), (1, false), (1, true)] {
        let f = Temp::new()?;
        let old = format!(
            "{}pub fn late(){{}}\npub fn other(){{}}\n",
            "// header\n".repeat(10)
        );
        let mut new = if line == 0 {
            old.clone()
        } else {
            old.replacen("header", "changed", 1)
        };
        if edit {
            new = new
                .replace("late()", "late(x:u8)")
                .replace("other(){}", "other(){let _=1;}");
        }
        f.write("new.rs", &new)?;
        f.write(
            "caller.rs",
            "use crate::old::{late,other}; fn invoke(){late();other();}",
        )?;
        let mut c = range("new.rs", (line, line), (line, line));
        c.kind = DiffChangeKind::Renamed {
            from: "./old.rs".into(),
        };
        let req = ReviewBriefRequest {
            changes: vec![c],
            base_files: [("old.rs".into(), old)].into(),
            ..Default::default()
        };
        let brief = check(&f, req.clone())?;
        assert_eq!(brief.changed_symbols.len(), 2, "{brief:?}");
        assert!(brief.changed_symbols.iter().all(|s| s.line > 10
            && s.change_type
                == if !edit {
                    SymbolChangeKind::Renamed
                } else if s.qualified_name == "late" {
                    SymbolChangeKind::SignatureChanged
                } else {
                    SymbolChangeKind::BodyChanged
                }));
        for name in ["late", "other"] {
            assert!(
                brief
                    .unmodified_callers
                    .iter()
                    .any(|s| s.target_symbol == name),
                "{brief:?}"
            );
        }
        let head = f.sync()?;
        let pack = context_pack_v3(
            ContextView::Store(&head),
            &ContextRequestV3 {
                changes: req.changes,
                base_files: req.base_files,
                ..Default::default()
            },
        )?;
        assert_eq!(pack.anchors.len(), 2);
    }
    Ok(())
}

#[test]
fn removed_provider_in_moved_file() -> Result {
    let f = Temp::new()?;
    f.write("client.ts", "function client(){fetch('/orders');}")?;
    f.write("next.ts", "// updated\n")?;
    let mut c = range("next.ts", (1, 1), (1, 1));
    c.kind = DiffChangeKind::Renamed {
        from: "routes.ts".into(),
    };
    let brief = check(
        &f,
        ReviewBriefRequest {
            changes: vec![c],
            base_files: [(
                "routes.ts".into(),
                "// header\napp.get('/orders', orders);".into(),
            )]
            .into(),
            ..Default::default()
        },
    )?;
    assert!(
        brief
            .unresolved_obligations
            .iter()
            .any(|o| o.kind == ObligationKind::ContractConsumerUpdate)
    );
    Ok(())
}

#[test]
fn deletion_has_partial_coverage_with_evidence() -> Result {
    let f = Temp::new()?;
    f.write("caller.rs", "use crate::api::gone; fn invoke(){gone();}")?;
    let head = f.sync()?;
    let mut c = range("api.rs", (1, 1), (1, 0));
    c.kind = DiffChangeKind::Deleted;
    let req = ContextRequestV3 {
        changes: vec![c],
        base_files: [("api.rs".into(), "pub fn gone(){}".into())].into(),
        ..Default::default()
    };
    let pack = context_pack_v3(ContextView::Store(&head), &req)?;
    assert!(pack.anchors.is_empty());
    assert_eq!(pack.unresolved_obligations.len(), 1);
    assert!(pack.evidence_refs.iter().any(|e| {
        e.rel_path == "caller.rs"
            && e.obligation_ids
                .contains(&pack.unresolved_obligations[0].id)
    }));
    assert_eq!(pack.coverage, "partial");
    let snapshot = head
        .build_resident_snapshot(&Default::default())?
        .ok_or("snapshot")?;
    assert_eq!(
        serde_json::to_vec(&pack)?,
        serde_json::to_vec(&context_pack_v3(ContextView::Resident(&snapshot), &req)?)?
    );
    Ok(())
}
