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
            "r8-{}-{}",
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
#[test]
fn protected_calls() -> Result {
    for (lang, path, src, keep, drop) in [
        (
            Language::Rust,
            "lib.rs",
            "use std::fs; fn f(){fs::write();std::io::stdout();HashMap::get();entry();x.entry();}",
            vec!["HashMap::get", "entry"],
            vec!["fs::write", "std::io::stdout"],
        ),
        (
            Language::Rust,
            "lib.rs",
            "use crate::fs; fn f(){fs::write();}",
            vec!["fs::write"],
            vec![],
        ),
        (
            Language::Python,
            "a.py",
            "def f(d):\n    print(len(d))\n    d.keys()\n    d.get()\n    d.update()\n    d.format()\n",
            vec!["get", "update", "format"],
            vec!["keys", "len", "print"],
        ),
        (
            Language::Python,
            "a.py",
            "def len(x): return 1\ndef f(): return len(3)",
            vec!["len"],
            vec![],
        ),
        (
            Language::Go,
            "a.go",
            "package a\nimport f \"fmt\"\nfunc A(){f.Println(len(a))}",
            vec![],
            vec!["f.Println", "len"],
        ),
        (
            Language::Go,
            "a.go",
            "package a\nimport \"myrepo/fmt\"\nfunc A(){fmt.Println()}",
            vec!["fmt.Println"],
            vec![],
        ),
    ] {
        let edges = extract::extract_file("", path, lang, src)?.edges;
        for name in keep {
            assert_eq!(
                edges
                    .iter()
                    .filter(|e| e.edge_kind == EdgeKind::Calls && e.dst_name == name)
                    .count(),
                1,
                "{edges:?}"
            );
        }
        for name in drop {
            assert!(
                !edges
                    .iter()
                    .any(|e| e.edge_kind == EdgeKind::Calls && e.dst_name == name),
                "{edges:?}"
            );
        }
    }
    Ok(())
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
fn review_evidence() -> Result {
    use SymbolChangeKind::*;
    for (old, new, kind, callers) in [
        (
            "pub fn calc(a:i32)->i32{a}",
            "pub fn calc(a:i32,b:i32)->i32{a+b}",
            SignatureChanged,
            1,
        ),
        ("pub fn legacy_api(){}", "", Deleted, 2),
        (
            "pub fn old_work(){ work(); }",
            "pub fn new_work(){ work(); }",
            Renamed,
            1,
        ),
        (
            "pub fn dispatch(x:&str){match x {\"svc:orders\"=>run(),_=>()}}",
            "",
            Deleted,
            0,
        ),
    ] {
        let f = Temp::new()?;
        f.write("api.rs", new)?;
        f.write("caller.rs","fn direct(){legacy_api();}\nfn qualified(){api::legacy_api();}\nfn caller(){calc(1);old_work();}\nfn wrong(){other::legacy_api(); item.legacy_api();}")?;
        f.write(
            "client.ts",
            "function client(){hubRpc(\"svc:orders\",{});legacy_api();}",
        )?;
        let brief = check(
            &f,
            ReviewBriefRequest {
                changes: vec![range("api.rs", (0, 0), (0, 0))],
                base_files: [("./api.rs".into(), old.into())].into(),
                ..Default::default()
            },
        )?;
        assert_eq!(brief.changed_symbols.len(), 1, "{brief:?}");
        assert_eq!(brief.changed_symbols[0].change_type, kind);
        assert_eq!(brief.unmodified_callers.len(), callers, "{brief:?}");
        assert_eq!(
            brief.unresolved_obligations.len(),
            callers.max(1),
            "{brief:?}"
        );
        assert_eq!(brief.risk_level, "high");
        if callers == 0 {
            assert_eq!(
                brief.unresolved_obligations[0].kind,
                ObligationKind::ContractConsumerUpdate
            );
        }
    }
    Ok(())
}

#[test]
fn one_sided_hunks() -> Result {
    let plain = "pub fn run(){\n work();\n}";
    let comment = "pub fn run(){\n // note\n work();\n}";
    let body = "pub fn run(){\n extra();\n work();\n}";
    for (old, new, a, b, changed) in [
        (plain, comment, (1, 0), (2, 2), false),
        (comment, plain, (2, 2), (1, 0), false),
        (
            plain,
            "// outside\n\npub fn run(){\n work();\n}",
            (1, 0),
            (1, 2),
            false,
        ),
        (body, plain, (2, 2), (1, 0), true),
    ] {
        let f = Temp::new()?;
        f.write("api.rs", new)?;
        let req = ReviewBriefRequest {
            changes: vec![range("api.rs", a, b)],
            base_files: [("api.rs".into(), old.into())].into(),
            ..Default::default()
        };
        let brief = check(&f, req.clone())?;
        assert_eq!(brief.changed_symbols.len(), usize::from(changed));
        if changed {
            assert_eq!(
                brief.changed_symbols[0].change_type,
                SymbolChangeKind::BodyChanged
            );
        }
        let prior = Temp::new()?;
        prior.write("api.rs", old)?;
        let live = review_brief(
            ContextView::Store(&f.sync()?),
            Some(ContextView::Store(&prior.sync()?)),
            &req,
        )?;
        assert_eq!(live.changed_symbols, brief.changed_symbols);
    }
    Ok(())
}

#[test]
fn partial_coverage() -> Result {
    let f = Temp::new()?;
    f.write("a.rs", "pub fn first(){}")?;
    f.write("b.rs", "pub fn second(){}")?;
    let g = f.sync()?;
    let view = ContextView::Store(&g);
    let mut req = ImpactBetweenRequest {
        changes: vec![range("a.rs", (0, 0), (0, 0)), range("b.rs", (0, 0), (0, 0))],
        base_files: [("a.rs".into(), String::new())].into(),
        ..Default::default()
    };
    let report = impact_between(None, view, &req)?;
    assert!(report.baseline_degraded);
    assert_eq!(report.degraded_reasons, ["partial_base_files"]);
    assert_eq!(
        report.changed_symbols[0].change_type,
        SymbolChangeKind::Added
    );
    assert_eq!(
        report.changed_symbols[1].change_type,
        SymbolChangeKind::BodyChanged
    );
    req.base_files.clear();
    req.changes = vec![range("note.md", (0, 0), (0, 0))];
    assert!(!impact_between(None, view, &req)?.baseline_degraded);
    req.changes[0].rel_path = "a.rs".into();
    req.changes[0].kind = DiffChangeKind::Added;
    let report = impact_between(None, view, &req)?;
    assert!(!report.baseline_degraded && report.degraded_reasons.is_empty());
    assert_eq!(
        report.changed_symbols[0].change_type,
        SymbolChangeKind::Added
    );
    Ok(())
}

#[test]
fn file_level_route_and_removed_file() -> Result {
    let f = Temp::new()?;
    f.write("client.ts", "function client(){fetch('/orders');}")?;
    let old = "app.get('/orders', orders);";
    let mut req = ReviewBriefRequest {
        changes: vec![range("routes.ts", (1, 1), (1, 0))],
        base_files: [("routes.ts".into(), old.into())].into(),
        ..Default::default()
    };
    req.changes[0].kind = DiffChangeKind::Deleted;
    let brief = check(&f, req.clone())?;
    assert_eq!(brief.unresolved_obligations.len(), 1, "{brief:?}");
    assert_eq!(
        brief.unresolved_obligations[0].kind,
        ObligationKind::ContractConsumerUpdate
    );
    f.write("routes.ts", old)?;
    req.changes[0] = range("routes.ts", (1, 1), (1, 1));
    assert!(check(&f, req)?.unresolved_obligations.is_empty());
    Ok(())
}

#[test]
fn module_and_import_boundaries() -> Result {
    let f = Temp::new()?;
    f.write(
        "caller.rs",
        "fn keep(){api::legacy_api();}\nfn skip(){private_only();}",
    )?;
    f.write("other.rs", "pub fn unrelated(){}")?;
    f.write(
        "shadow.rs",
        "use crate::other as api; fn shadow(){api::legacy_api();}",
    )?;
    f.write(
        "shadow2.rs",
        "use crate::other::legacy_api; fn shadow2(){legacy_api();}",
    )?;
    let mut change = range("api/mod.rs", (0, 0), (0, 0));
    change.kind = DiffChangeKind::Deleted;
    let brief = check(
        &f,
        ReviewBriefRequest {
            changes: vec![change],
            base_files: [(
                "api/mod.rs".into(),
                "pub fn legacy_api(){} fn private_only(){}".into(),
            )]
            .into(),
            ..Default::default()
        },
    )?;
    assert_eq!(brief.unmodified_callers.len(), 1, "{brief:?}");
    assert_eq!(brief.unmodified_callers[0].symbol, "keep");
    Ok(())
}

fn old_file(f: &Temp, path: &str, old: &str, to: Option<&str>) -> Result<ReviewBrief> {
    let mut change = range(to.unwrap_or(path), (0, 0), (0, 0));
    change.kind = if to.is_some() {
        DiffChangeKind::Renamed { from: path.into() }
    } else {
        DiffChangeKind::Deleted
    };
    check(
        f,
        ReviewBriefRequest {
            changes: vec![change],
            base_files: [(path.into(), old.into())].into(),
            ..Default::default()
        },
    )
}
#[test]
fn imported_after_delete_or_move() -> Result {
    for to in [None, Some("api_v2.rs")] {
        let f = Temp::new()?;
        let old = "pub fn legacy_api(){}";
        f.write("lib.rs", "pub mod api;")?;
        if let Some(p) = to {
            f.write(p, old)?;
        }
        f.write(
            "direct.rs",
            "use crate::api::legacy_api; fn direct(){legacy_api();}",
        )?;
        f.write(
            "qualified.rs",
            "use crate::api; fn qualified(){api::legacy_api();}",
        )?;
        let b = old_file(&f, "api.rs", old, to)?;
        assert_eq!(b.unmodified_callers.len(), 2, "{b:?}");
    }
    for (path, src, caller, code) in [
        (
            "api.ts",
            "export function legacy_api(){}",
            "c.ts",
            "import {legacy_api} from './api'; function c(){legacy_api()}",
        ),
        (
            "api.py",
            "def legacy_api(): pass",
            "c.py",
            "from .api import legacy_api\ndef c(): legacy_api()",
        ),
        (
            "api/index.ts",
            "export function legacy(){}",
            "c.ts",
            "import * as api from './api'; function c(){api.legacy()}",
        ),
        (
            "api/__init__.py",
            "def legacy(): pass",
            "c.py",
            "import api\ndef c(): api.legacy()",
        ),
        (
            "pkg/api/b.go",
            "package api\nfunc Legacy(){}",
            "main.go",
            "package main\nimport \"example.com/app/pkg/api\"\nfunc Run(){api.Legacy()}",
        ),
    ] {
        let f = Temp::new()?;
        f.write(caller, code)?;
        if path.ends_with(".go") {
            f.write("go.mod", "module example.com/app\n")?;
            f.write("pkg/api/a.go", "package api\nfunc Other(){}")?;
        }
        let b = old_file(&f, path, src, None)?;
        assert_eq!(b.unmodified_callers.len(), 1, "{path}: {b:?}");
    }
    Ok(())
}
#[test]
fn pub_use_facade() -> Result {
    let f = Temp::new()?;
    f.write("src/api/mod.rs", "pub mod inner; pub use inner::legacy;")?;
    f.write(
        "src/lib.rs",
        "pub mod api; use crate::api::legacy; fn direct(){legacy();}",
    )?;
    f.write("src/c.rs", "use crate::api; fn qualified(){api::legacy();}")?;
    let b = old_file(&f, "src/api/inner.rs", "pub fn legacy(){}", None)?;
    assert_eq!(b.unmodified_callers.len(), 2, "{b:?}");
    Ok(())
}
#[test]
fn restricted_visibility() -> Result {
    for (vis, name) in [("crate", "helper"), ("super", "sub_helper")] {
        for rename in [false, true] {
            let f = Temp::new()?;
            let path = "crates/app/src/api.rs";
            let old = format!("pub({vis}) fn {name}(){{work();}}");
            for p in [
                "crates/app/src/lib.rs",
                "crates/other/src/lib.rs",
                "crates/app/tests/it.rs",
            ] {
                f.write(p, &format!("fn caller(){{{name}();}}"))?;
            }
            if rename {
                f.write(path, &old.replace(name, "changed"))?;
            }
            let b = check(
                &f,
                ReviewBriefRequest {
                    changes: vec![range(path, (0, 0), (0, 0))],
                    base_files: [(path.into(), old)].into(),
                    ..Default::default()
                },
            )?;
            assert_eq!(b.unmodified_callers.len(), 1, "{b:?}");
            assert_eq!(b.unmodified_callers[0].rel_path, "crates/app/src/lib.rs");
            assert_eq!(b.unresolved_obligations[0].priority, "high");
        }
    }
    Ok(())
}
#[test]
fn scoped_command_calls() -> Result {
    for (src, keep, drop) in [
        (
            "fn run(cmd: crate::cli::Command){cmd.execute();}",
            vec!["execute"],
            vec![],
        ),
        (
            "use std::process::Command; fn run(){let cmd=crate::cli::Command::new();cmd.execute();}",
            vec!["new", "execute"],
            vec![],
        ),
        (
            "use super::*; fn run(c:Command){Command::validate();c.execute();env::load();}",
            vec!["validate", "execute", "load"],
            vec![],
        ),
        (
            "fn demo(){command::run();time::parse();}",
            vec!["run", "parse"],
            vec![],
        ),
        (
            "use std::fs; use std::process::Command; use std::collections::{HashMap,BTreeMap}; fn run(){fs::write();Command::new();BTreeMap::new();HashMap::get();}",
            vec!["get"],
            vec!["write", "new"],
        ),
    ] {
        let f = Temp::new()?;
        f.write("a.rs", src)?;
        let brief = check(
            &f,
            ReviewBriefRequest {
                changes: vec![range("a.rs", (0, 0), (0, 0))],
                base_files: [("a.rs".into(), String::new())].into(),
                ..Default::default()
            },
        )?;
        assert!(!brief.changed_symbols.is_empty());
        let calls = extract::extract_file("", "a.rs", Language::Rust, src)?
            .edges
            .into_iter()
            .filter(|e| e.edge_kind == EdgeKind::Calls)
            .map(|e| e.dst_name)
            .collect::<Vec<_>>();
        for k in keep {
            assert!(calls.iter().any(|c| c.ends_with(k)), "{src}: {calls:?}");
        }
        for k in drop {
            assert!(!calls.iter().any(|c| c.ends_with(k)), "{src}: {calls:?}");
        }
    }
    Ok(())
}
