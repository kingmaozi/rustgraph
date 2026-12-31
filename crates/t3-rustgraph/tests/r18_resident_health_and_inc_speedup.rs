//! Generation-local health, linked edits, Rust re-exports and bounded caller traversal.
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::{
    BloatThresholds, CodeGraph,
    resident::{MemoryBudget, ResidentGraphPool},
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "r18-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        fs::create_dir(dir.join("base"))?;
        Ok(Self(dir))
    }
    fn put(&self, path: &str, body: &str) -> Result {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().ok_or("parent")?)?;
        fs::write(file, body)?;
        Ok(())
    }
    fn sync(&self, tree: &str, hub: &str) -> Result<CodeGraph> {
        Ok(CodeGraph::open_or_sync(&self.0.join(hub), &Identity::bind(self.0.join(tree))?)?.0)
    }
    fn link(&self, n: usize) -> Result {
        let git = |args: &[&str]| -> Result {
            let out = Command::new("git")
                .current_dir(self.0.join("base"))
                .args(args)
                .output()?;
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(())
        };
        git(&["init", "-q"])?;
        git(&["add", "."])?;
        git(&[
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "user.name=fixture",
            "commit",
            "-qm",
            "base",
        ])?;
        for i in 1..=n {
            git(&["worktree", "add", "--detach", "-q", &format!("../wt{i}")])?;
        }
        Ok(())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const LOW: BloatThresholds = BloatThresholds {
    file_lines: 1,
    func_lines: 1,
    param_count: 1,
};
fn stamp(path: &Path) -> Result<(Vec<u8>, std::time::SystemTime, Vec<std::ffi::OsString>)> {
    let mut names = fs::read_dir(path.parent().ok_or("parent")?)?
        .map(|r| r.map(|e| e.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    names.sort();
    Ok((fs::read(path)?, fs::metadata(path)?.modified()?, names))
}

#[test]
fn concurrent_health_ties_eviction_and_refresh() -> Result {
    let f = Fixture::new()?;
    for n in (0..32).rev() {
        f.put(
            &format!("base/f{n:02}.rs"),
            "pub fn z(x:i32)->i32 { x + 1 }\npub fn a(y:i32)->i32 { y + 2 }\n",
        )?;
    }
    for (name, value) in [("first", 1), ("second", 2)] {
        let body = format!(
            "pub fn {name}(mut x:i32)->i32 {{\n{}x\n}}",
            format!("x += {value}; // identical body\n").repeat(8)
        );
        for n in 0..2 {
            f.put(&format!("base/dup_{name}_{n}.rs"), &body)?;
        }
    }
    let g = f.sync("base", "hub")?;
    let id = Identity::bind(f.0.join("base"))?;
    let before = stamp(g.db_path())?;
    let ro = CodeGraph::open_readonly_offline(&f.0.join("hub"), &id)?.ok_or("offline")?;
    let pool = ResidentGraphPool::new(16 << 20);
    let snap = pool.load_or_refresh(&g)?.ok_or("snapshot")?;
    let bytes = snap.managed_bytes();
    let default = g.bloat_signals()?;
    let low = g.bloat_signals_with_thresholds(LOW)?;
    assert_eq!(BloatThresholds::default(), BloatThresholds::DEFAULT);
    assert_eq!(low.oversized_files.len(), 25);
    assert_eq!(low.oversized_files[24].rel_path, "f20.rs");
    assert_eq!(low.duplicate_wheels.len(), 2);
    assert!(low.duplicate_wheels[0].body_hash < low.duplicate_wheels[1].body_hash);
    for group in &low.duplicate_wheels {
        assert_eq!(group.locations.len(), 2);
        assert!(group.locations.is_sorted());
    }
    assert_eq!(low.oversized_functions.len(), 25);
    assert_eq!(low.high_param_functions.len(), 25);
    assert_ne!(default, low);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..12 {
                    assert_eq!(snap.bloat_signals_with_thresholds(LOW), low);
                    assert_eq!(snap.bloat_signals(), default);
                    assert_eq!(snap.detect_cycles(), default.module_cycles);
                }
            });
        }
    });
    for n in 0..35 {
        let t = BloatThresholds {
            func_lines: n,
            param_count: n % 3,
            file_lines: n % 4,
        };
        assert_eq!(
            snap.bloat_signals_with_thresholds(t),
            ro.bloat_signals_with_thresholds(t)?
        );
    }
    assert_eq!(snap.managed_bytes(), bytes);
    assert_eq!(ro.bloat_signals_with_thresholds(LOW)?, low);
    assert_eq!(ro.bloat_signals()?, default);
    assert_eq!(before, stamp(g.db_path())?);
    f.put(
        "base/f00.rs",
        &format!("pub fn large() {{\n{}\n}}", "// padding\n".repeat(650)),
    )?;
    let fresh = f.sync("base", "hub")?;
    let next = pool.load_or_refresh(&fresh)?.ok_or("refresh")?;
    assert!(!Arc::ptr_eq(&snap, &next));
    assert_eq!(snap.bloat_signals(), default);
    assert_eq!(next.bloat_signals().oversized_files.len(), 1);
    assert_eq!(ro.bloat_signals()?, next.bloat_signals());
    assert_eq!(g.bloat_signals()?, next.bloat_signals());
    let db = Connection::open(g.db_path())?;
    db.execute_batch(
        "BEGIN; INSERT INTO cg_module_deps VALUES ('','one','two',1),('','two','one',1); COMMIT;",
    )?;
    assert_eq!(g.detect_cycles()?.len(), 1);
    assert_eq!(ro.status()?.cycle_count, 1);
    assert_eq!(ro.bloat_signals()?.module_cycles, g.detect_cycles()?);
    db.execute_batch("CREATE INDEX cycle_probe ON cg_module_deps(dst_module); DELETE FROM cg_module_deps WHERE src_module='one';")?;
    assert!(ro.detect_cycles()?.is_empty());
    assert!(g.bloat_signals()?.module_cycles.is_empty());
    Ok(())
}

#[test]
fn rust_module_and_value_namespaces() -> Result {
    let f = Fixture::new()?;
    f.put(
        "base/Cargo.toml",
        "[workspace]\nmembers=[\"dep\",\"client\"]",
    )?;
    for name in ["dep", "client"] {
        f.put(
            &format!("base/{name}/Cargo.toml"),
            &format!("[package]\nname=\"{name}\"\nversion=\"0.1.0\""),
        )?;
    }
    f.put(
        "base/dep/src/lib.rs",
        "mod context; pub use context::{dispatch}; pub use context::dispatch as rb;",
    )?;
    f.put(
        "base/dep/src/context.rs",
        "mod dispatch; pub use dispatch::*;",
    )?;
    f.put("base/client/src/lib.rs","use dep::{self as g}; use dep as d; use ::dep::{self as absolute}; use dep::rb as direct; use crate as me;\npub fn here(){}\nfn one(){g::dispatch();}\nfn two(){d::rb();}\nfn three(){absolute::dispatch();}\nfn four(){direct();}\nfn local(){me::here();}\nfn wrong(){missing::dispatch();}")?;
    let initial = f.sync("base", "hub")?;
    assert!(
        initial
            .callees("one", 1, 15)?
            .iter()
            .all(|e| e.dst_symbol_id.is_none())
    );
    for (i, src) in ["pub fn dispatch(){}", "\n\npub fn dispatch(){here();}"]
        .iter()
        .enumerate()
    {
        f.put("base/dep/src/context/dispatch.rs", src)?;
        let g = f.sync("base", "hub")?;
        let cold = f.sync("base", &format!("cold{i}"))?;
        let s = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("snapshot")?;
        let hits = g.callers("dispatch", 1, 15)?;
        assert_eq!(s.callers("dispatch", 1, 15), hits);
        assert_eq!(cold.callers("dispatch", 1, 15)?, hits);
        let mut names = hits
            .iter()
            .filter(|e| e.edge_kind == "calls")
            .map(|e| e.src_name.as_str())
            .collect::<Vec<_>>();
        names.sort_unstable();
        assert_eq!(names, ["four", "one", "three", "two"], "{hits:?}");
        assert!(
            g.callees("local", 1, 15)?
                .iter()
                .any(|e| e.dst_name == "here" && e.dst_symbol_id.is_some())
        );
        assert!(
            g.callees("wrong", 1, 15)?
                .iter()
                .all(|e| e.dst_symbol_id.is_none())
        );
    }
    Ok(())
}

#[test]
fn caller_priority_before_both_limits() -> Result {
    let f = Fixture::new()?;
    let mut tests = String::new();
    for n in 0..145 {
        tests.push_str(&format!("fn test_{n}(){{target();left();}}\n"));
    }
    f.put("base/a/tests/suite.rs", &tests)?;
    f.put(
        "base/src/lib.rs",
        "pub fn target(){}\npub fn root(){}\npub fn left(){root();}\npub fn right(){root();}",
    )?;
    f.link(1)?;
    for tree in ["base", "wt1"] {
        let _ = f.sync(tree, "hub")?;
        f.put(
            &format!("{tree}/z.rs"),
            "pub fn real(){target();}\npub fn deep(){right();}",
        )?;
        let g = f.sync(tree, "hub")?;
        let s = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("snapshot")?;
        for (q, d, l) in [
            ("target", 1, 1),
            ("target", 1, 100),
            ("root", 2, 3),
            ("root", 2, 100),
        ] {
            let hits = g.callers(q, d, l)?;
            assert_eq!(hits, s.callers(q, d as usize, l));
            assert_eq!(hits.len(), l);
            let first = hits.iter().find(|h| h.depth == d).ok_or("missing level")?;
            assert_eq!(first.src_name, if d == 1 { "real" } else { "deep" });
            assert_eq!(
                hits.iter()
                    .filter(|e| e.src_rel_path.contains("/tests/"))
                    .count(),
                l.saturating_sub(if d == 1 { 1 } else { 3 })
            );
        }
    }
    Ok(())
}

fn storage(g: &CodeGraph) -> Result {
    let db = Connection::open(g.db_path())?;
    let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0));
    assert_eq!(count("PRAGMA freelist_count")?, 0);
    assert_eq!(
        count(
            "SELECT count(*) FROM sqlite_schema WHERE type='index' AND name GLOB 'idx_cg_edges*'"
        )?,
        8
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM cg_wt_shares s LEFT JOIN cg_files f ON f.rel_path=s.rel_path AND f.worktree_id=s.source_wt WHERE f.rel_path IS NULL"
        )?,
        0
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM cg_files f WHERE worktree_id GLOB 's[1-9]*' AND NOT EXISTS(SELECT 1 FROM cg_wt_shares s WHERE s.source_wt=f.worktree_id AND s.rel_path=f.rel_path)"
        )?,
        0
    );
    Ok(())
}

// Revision IDs depend on which sibling first promoted a file. Compare every
// visible edge by declaration coordinates, retaining duplicates and unresolved paths.
fn visible(g: &CodeGraph) -> Result<Vec<String>> {
    let db = Connection::open(g.db_path())?;
    let mut q=db.prepare("WITH wt AS (SELECT slot FROM cg_worktrees WHERE worktree_id=?1),
    mask AS (SELECT rel_path FROM cg_files WHERE worktree_id=(SELECT slot FROM wt)
        UNION SELECT src_rel_path FROM cg_edges WHERE worktree_id=(SELECT slot FROM wt))
    SELECT json_array(e.src_rel_path,s.qualified_name,s.line_start,e.edge_kind,e.line,e.dst_name,
        e.dst_qualifier,e.dst_scope_rel,e.dst_rel_path,d.qualified_name,d.line_start,e.confidence)
    FROM cg_edges e LEFT JOIN cg_symbols s ON s.id=e.src_symbol_id LEFT JOIN cg_symbols d ON d.id=e.dst_symbol_id
    WHERE e.worktree_id=(SELECT slot FROM wt) OR (e.src_rel_path NOT IN mask
        AND e.worktree_id=coalesce((SELECT source_wt FROM cg_wt_shares WHERE worktree_id=(SELECT slot FROM wt) AND rel_path=e.src_rel_path),''))
    ORDER BY 1")?;
    Ok(q.query_map([g.status()?.worktree_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

#[test]
fn linked_edits_match_clean_sync() -> Result {
    let f = Fixture::new()?;
    let shared = "pub fn borrowed(){pivot();}";
    let hub = "pub fn pivot(){}\npub fn other(){}";
    let provider = r#"pub fn serve(){register("orders:list");}"#;
    f.put("base/hub.rs", hub)?;
    f.put("base/share.rs", "pub fn base_only(){}")?;
    f.put("base/service.rs", provider)?;
    f.put("base/schema.sql", "CREATE TABLE orders(id INT);")?;
    f.put("base/client.rs",r#"pub fn client(v:Result<i32,i32>){send_rpc("orders:list");db("SELECT id FROM orders");pivot();future();}"#)?;
    f.link(4)?;
    for i in 1..=4 {
        f.put(&format!("wt{i}/share.rs"), shared)?;
        f.put(
            &format!("wt{i}/private.rs"),
            &format!("pub fn unique_{i}(){{pivot();}}"),
        )?;
        f.sync(&format!("wt{i}"), "hub")?;
    }
    let edits = [
        ("private.rs", "pub fn unique_3(){pivot();} // body"),
        ("private.rs", "pub fn unique_3(){other();}"),
        (
            "private.rs",
            "pub fn unique_3(){other();}\npub fn future(){}",
        ),
        ("hub.rs", "pub fn renamed(){}\npub fn other(){}"),
        (
            "private.rs",
            "pub fn unique_3(){other();}\npub fn future(x:i32){}",
        ),
        ("share.rs", "pub fn borrowed(){other();}"),
        ("share.rs", shared),
        ("share.rs", "pub fn base_only(){}"),
        ("share.rs", shared),
        ("hub.rs", hub),
        ("shadow.rs", "pub type Result<T,E>=(T,E);"),
        ("service.rs", r#"pub fn serve(){register("orders:save");}"#),
        ("schema.sql", "CREATE TABLE invoices(id INT);"),
        ("shadow.rs", ""),
        ("service.rs", provider),
        ("schema.sql", "CREATE TABLE orders(id INT);"),
        ("hub.rs", ""),
        ("hub.rs", hub),
        ("private.rs", ""),
    ];
    for (i, (path, body)) in edits.into_iter().enumerate() {
        let file = format!("wt3/{path}");
        if body.is_empty() {
            fs::remove_file(f.0.join(file))?;
        } else {
            f.put(&file, body)?;
        }
        let g = f.sync("wt3", "hub")?;
        let cold = f.sync("wt3", &format!("cold{i}"))?;
        let s = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("snapshot")?;
        storage(&g)?;
        let actual = visible(&g)?;
        assert!(!actual.is_empty());
        assert_eq!(actual, visible(&cold)?, "edit {i}: {path}");
        assert_eq!(s.status(), g.status()?);
        assert_eq!(
            s.bloat_signals_with_thresholds(LOW),
            g.bloat_signals_with_thresholds(LOW)?
        );
        assert_eq!(s.project_skeleton(24, 24), g.project_skeleton(24, 24)?);
        assert_eq!(g.detect_cycles()?, cold.detect_cycles()?);
        for name in [
            "unique_3", "borrowed", "client", "other", "future", "pivot", "serve", "Result",
        ] {
            assert_eq!(
                s.callers(name, 2, 30),
                g.callers(name, 2, 30)?,
                "{i}: {name}"
            );
            assert_eq!(
                s.callees(name, 2, 30),
                g.callees(name, 2, 30)?,
                "{i}: {name}"
            );
        }
    }
    Ok(())
}

#[test]
fn workspace_production_caller() -> Result {
    let f = Fixture::new()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let g = CodeGraph::open_or_sync(&f.0.join("hub"), &Identity::bind(&root)?)?.0;
    let hits = g.callers("review_brief", 1, 15)?;
    let file = "crates/rustgraph-mcp/src/tools.rs";
    let src = fs::read_to_string(root.join(file))?;
    let production = hits
        .iter()
        .filter(|e| e.src_rel_path == file)
        .collect::<Vec<_>>();
    assert_eq!(production.len(), 1, "{hits:?}");
    let hit = production[0];
    assert!(
        src.lines()
            .nth(hit.line as usize - 1)
            .is_some_and(|l| l.contains("graph::review_brief("))
    );
    assert_eq!(
        hit.dst_rel_path.as_deref(),
        Some("crates/t3-rustgraph/src/context/review_brief.rs")
    );
    assert!(hit.dst_symbol_id.is_some());
    Ok(())
}

#[test]
fn stable_overrides_are_updated_in_place() -> Result {
    let f = Fixture::new()?;
    f.put("base/caller.rs", "pub fn entry(){late();}")?;
    f.link(1)?;
    f.put("wt1/target.rs", "pub fn late(){}")?;
    let first = f.sync("wt1", "hub")?;
    let db = Connection::open(first.db_path())?;
    let target = || {
        db.query_row("SELECT dst_symbol_id FROM cg_edges WHERE worktree_id<>'' AND src_rel_path='caller.rs' AND edge_kind='calls'",[],|r|r.get::<_,String>(0))
    };
    let original = target()?;
    db.execute_batch(
        "CREATE TRIGGER retain_caller BEFORE DELETE ON cg_edges
        WHEN OLD.worktree_id<>'' AND OLD.src_rel_path='caller.rs'
        BEGIN SELECT RAISE(ABORT,'retained override deleted'); END;",
    )?;
    for body in [
        "pub fn late(){} // body",
        "pub fn late(){entry();}",
        "pub fn late(x:i32){}",
    ] {
        f.put("wt1/target.rs", body)?;
        let g = f.sync("wt1", "hub")?;
        assert_ne!(target()?, original);
        assert_eq!(g.callees("entry", 1, 10)?[0].dst_symbol_id, Some(target()?));
        assert_eq!(
            visible(&g)?,
            visible(&f.sync("wt1", &format!("fresh-{}", body.len()))?)?
        );
    }
    db.execute_batch("DROP TRIGGER retain_caller")?;
    fs::remove_file(f.0.join("wt1/target.rs"))?;
    let g = f.sync("wt1", "hub")?;
    assert_eq!(visible(&g)?, visible(&f.sync("wt1", "reverted")?)?);
    assert!(matches!(
        target(),
        Err(rusqlite::Error::QueryReturnedNoRows)
    ));
    Ok(())
}

fn check_restored(g: &CodeGraph, cold: &CodeGraph, name: &str) -> Result {
    let hits = g.callers(name, 1, 50)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    assert_eq!(hits, snap.callers(name, 1, 50));
    assert!(
        hits.iter().any(|e| e.edge_kind == "type_ref"
            && e.src_rel_path == "caller.rs"
            && e.dst_rel_path.as_deref() == Some("shadow.rs")
            && e.dst_symbol_id.is_some()),
        "missing restored {name}: {hits:?}"
    );
    assert_eq!(visible(g)?, visible(cold)?);
    Ok(())
}

fn restore_overlay(shared: bool, recursive: bool) -> Result {
    let f = Fixture::new()?;
    let (name, shadow, caller) = if recursive {
        (
            "Node",
            "pub struct Node;",
            "use crate::shadow::Node as Child;\npub struct Node { pub child: Box<Child> }\npub fn entry(){pivot();}",
        )
    } else {
        (
            "Result",
            "pub type Result<T,E>=(T,E);",
            "pub fn entry(v:Result<i32,i32>){pivot();}",
        )
    };
    f.put("base/hub.rs", "pub fn pivot(){}")?;
    f.put("base/shadow.rs", shadow)?;
    f.put("base/caller.rs", caller)?;
    f.link(2)?;
    if shared {
        for tree in ["wt2", "wt1"] {
            f.put(
                &format!("{tree}/caller.rs"),
                &format!("{caller}\n// shared"),
            )?;
            f.sync(tree, "hub")?;
        }
    }
    f.put("wt1/hub.rs", "pub fn replacement(){}")?;
    if recursive {
        f.put("wt1/shadow.rs", "pub use crate::caller::Node;")?;
    } else {
        fs::remove_file(f.0.join("wt1/shadow.rs"))?;
    }
    let first = f.sync("wt1", "hub")?;
    let db = Connection::open(first.db_path())?;
    let physical = if shared { "s1" } else { "" };
    let spelling = if recursive { "Child" } else { name };
    let physical_count: i64 = db.query_row(
        "SELECT count(*) FROM cg_edges WHERE worktree_id=?1 AND src_rel_path='caller.rs'
         AND edge_kind='type_ref' AND dst_name=?2 AND dst_rel_path='shadow.rs'",
        [physical, spelling],
        |r| r.get(0),
    )?;
    assert_eq!(physical_count, 1);
    let private_count: i64 = db.query_row(
        "SELECT count(*) FROM cg_edges WHERE worktree_id GLOB 'w*' AND src_rel_path='caller.rs'
         AND edge_kind='type_ref' AND dst_name=?1",
        [spelling],
        |r| r.get(0),
    )?;
    assert_eq!(private_count, 0);
    // An unrelated global edit must not reinsert and immediately prune the same row.
    db.execute_batch(
        "CREATE TRIGGER still_suppressed BEFORE INSERT ON cg_edges
        WHEN NEW.worktree_id GLOB 'w*' AND NEW.src_rel_path='caller.rs' AND NEW.edge_kind='type_ref'
        BEGIN SELECT RAISE(ABORT,'suppressed type reference reinserted'); END;",
    )?;
    f.put("wt1/unrelated.rs", "pub struct Unrelated;")?;
    f.sync("wt1", "hub")?;
    db.execute_batch("DROP TRIGGER still_suppressed")?;
    f.put("wt1/shadow.rs", shadow)?;
    let warm = f.sync("wt1", "hub")?;
    let cold = f.sync("wt1", "cold")?;
    check_restored(&warm, &cold, name)
}

#[test]
fn restored_builtin_base() -> Result {
    restore_overlay(false, false)
}
#[test]
fn restored_builtin_shared() -> Result {
    restore_overlay(true, false)
}
#[test]
fn restored_recursive_reference() -> Result {
    restore_overlay(false, true)
}
#[test]
fn restored_builtin_comment_edit() -> Result {
    let f = Fixture::new()?;
    let caller = "pub fn entry(v:Result<i32,i32>){pivot();}";
    f.put("base/caller.rs", caller)?;
    f.put("base/hub.rs", "pub fn pivot(){}")?;
    f.link(1)?;
    f.put("wt1/caller.rs", &format!("{caller} // previous"))?;
    f.sync("wt1", "hub")?;
    f.put("wt1/caller.rs", &format!("{caller} // updated"))?;
    f.put("wt1/shadow.rs", "pub type Result<T,E>=(T,E);")?;
    check_restored(&f.sync("wt1", "hub")?, &f.sync("wt1", "cold")?, "Result")
}
