use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::CodeGraph;
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Fixture {
    root: PathBuf,
    hub: PathBuf,
    wt: PathBuf,
}
impl Fixture {
    fn new() -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "snapshot-build-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let f = Self {
            root: dir.join("repo"),
            hub: dir.join("hub"),
            wt: dir.join("wt"),
        };
        fs::create_dir(&f.root)?;
        fs::write(f.root.join("a.rs"), "pub fn needle() {}")?;
        fs::write(f.root.join("entry.rs"), "pub fn entry() { needle(); }")?;
        Ok(f)
    }
    fn linked(&self) -> Result<Identity> {
        for args in [
            vec!["init", "-q"],
            vec!["add", "."],
            vec![
                "-c",
                "user.email=m1@example.invalid",
                "-c",
                "user.name=m1",
                "commit",
                "-qm",
                "base",
            ],
            vec![
                "worktree",
                "add",
                "--detach",
                "-q",
                self.wt.to_str().ok_or("path")?,
            ],
        ] {
            assert!(
                Command::new("git")
                    .current_dir(&self.root)
                    .args(args)
                    .status()?
                    .success()
            );
        }
        Ok(Identity::bind(&self.wt)?)
    }
    fn sync(&self) -> Result<CodeGraph> {
        Ok(CodeGraph::open_or_sync(&self.hub, &Identity::bind(&self.root)?)?.0)
    }
    fn ro(&self, id: &Identity) -> Result<CodeGraph> {
        Ok(CodeGraph::open_readonly_offline(&self.hub, id)?.ok_or("missing db")?)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(p) = self.root.parent() {
            let _ = fs::remove_dir_all(p);
        }
    }
}
#[test]
fn declaration_plan_uses_worktree_file() -> Result {
    let f = Fixture::new()?;
    fs::write(f.root.join("types.rs"), "struct Data; const MAX: usize=4;")?;
    let path = f.sync()?.db_path().to_owned();
    let db = Connection::open(path)?;
    // Exercise the production join, including its SQLite index disqualifiers.
    let join = include_str!("../src/context/foundation.rs")
        .split_once("FROM cg_decl_facts d JOIN")
        .ok_or("join")?
        .1
        .split_once("AND d.fp_version")
        .ok_or("version")?
        .0;
    let sql = format!(
        "EXPLAIN QUERY PLAN SELECT d.rel_path,s.name,d.qname,s.id,d.line_start,d.sig_fp,d.body_fp,d.file_sha FROM cg_decl_facts d JOIN {join} AND d.fp_version=1 WHERE (d.worktree_id=?1 OR (d.worktree_id='' AND d.rel_path NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?1)))"
    );
    let plan = db
        .prepare(&sql)?
        .query_map(["overlay"], |r| r.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .join("\n");
    assert!(
        plan.contains("idx_cg_symbols_wt_file") && !plan.contains("idx_cg_symbols_kind"),
        "{plan}"
    );
    Ok(())
}
use t3_rustgraph::{
    context::{ContextRequestV3, ContextView, context_pack_v3, verify_anchors},
    resident::MemoryBudget,
    types::AnchorProbe,
};

#[test]
fn overlay_counts_and_evidence_match_store() -> Result {
    let f = Fixture::new()?;
    for (path, src) in [
        ("gone.rs", "fn gone(){}"),
        ("tests/spec.rs", "pub fn test_only(){}"),
        (
            "methods.rs",
            "pub struct Thing; impl Thing { pub fn paint(&self){} }",
        ),
        (
            "client.ts",
            "import pkg from 'external'; export function invoke(){pkg.work()}",
        ),
        ("work.ts", "export function work(){}"),
        (
            "entry.rs",
            "pub const MAX:usize=1; pub fn entry(){ needle(); }",
        ),
    ] {
        fs::create_dir_all(f.root.join(path).parent().ok_or("parent")?)?;
        fs::write(f.root.join(path), src)?;
    }
    let id = f.linked()?;
    drop(f.sync()?);
    fs::remove_file(f.wt.join("gone.rs"))?;
    fs::write(
        f.wt.join("a.rs"),
        "\npub fn needle(){ added(); } pub fn added(){}",
    )?;
    let g = CodeGraph::open_or_sync(&f.hub, &id)?.0;
    let path = g.db_path().to_owned();
    let wt = g.status()?.worktree_id;
    drop(g);
    let db = Connection::open(&path)?;
    let wt: String = db.query_row(
        "SELECT coalesce((SELECT slot FROM cg_worktrees WHERE worktree_id=?1),?1)",
        [wt],
        |r| r.get(0),
    )?;
    for (src, dst, scope, kind) in [
        ("entry", "paint", "@method", "calls"),
        ("entry", "paint", "@method:generic", "calls"),
        ("entry", "test_only", "", "calls"),
        ("MAX", "needle", "", "imports"),
    ] {
        assert_eq!(db.execute("INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_scope_rel,edge_kind,line)
 SELECT '',id,rel_path,?2,?3,?4,1 FROM cg_symbols WHERE name=?1 AND worktree_id=''",rusqlite::params![src,dst,scope,kind])?,1);
    }
    // An overlay-owned edge to a shadowed ID must not count as an inherited caller.
    assert_eq!(db.execute(
        "INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_symbol_id,edge_kind,line)
         SELECT s.worktree_id,s.id,s.rel_path,d.name,d.id,'imports',1
         FROM cg_symbols s CROSS JOIN cg_symbols d
         WHERE s.worktree_id=?1 AND s.name='added' AND d.worktree_id='' AND d.name='needle'",[&wt])?,1);
    let symbols = db
        .prepare(
            "SELECT id,name,rel_path FROM cg_symbols s WHERE worktree_id=?1 OR
        (worktree_id='' AND rel_path NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?1))",
        )?
        .query_map([wt], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(db);
    for migration in [
        "",
        "ALTER TABLE cg_edges DROP COLUMN dst_scope_rel",
        "ALTER TABLE cg_edges DROP COLUMN dst_qualifier; DROP TABLE cg_decl_facts; UPDATE cg_meta SET value='1' WHERE key='schema_version'",
    ] {
        if !migration.is_empty() {
            Connection::open(&path)?.execute_batch(migration)?;
        }
        let g = f.ro(&id)?;
        let before = (fs::metadata(&path)?.modified()?, fs::read(&path)?);
        let tiny = MemoryBudget::new(1);
        assert!(g.build_resident_snapshot(&tiny)?.is_none());
        assert_eq!(tiny.used_bytes(), 0);
        let s = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("fallback")?;
        assert_eq!(symbols.len(), s.status().symbol_count as usize);
        let tight = MemoryBudget::new(s.managed_bytes() - 1);
        assert!(g.build_resident_snapshot(&tight)?.is_none());
        assert_eq!(tight.used_bytes(), 0);
        for (symbol_id, name, file) in &symbols {
            let hits = g.search(name, None, None, 50)?;
            assert!(hits.iter().any(|h| &h.id == symbol_id), "{name}");
            assert_eq!(s.search(name, None, None, 50), hits, "{name}");
            // Store outgoing SQL references imp.dst_scope_rel whenever dst_qualifier exists.
            // Only this intermediate schema lacks that column. Counts still have to match.
            if migration.ends_with("dst_scope_rel") {
                continue;
            }
            assert_eq!(
                s.callers(symbol_id, 1, 50),
                g.callers(symbol_id, 1, 50)?,
                "{name}"
            );
            assert_eq!(
                s.callees(symbol_id, 1, 50),
                g.callees(symbol_id, 1, 50)?,
                "{name}"
            );
            let probes = [AnchorProbe {
                rel_path: file.clone(),
                symbol: Some(name.clone()),
                ..Default::default()
            }];
            let q = ContextRequestV3 {
                symbols: vec![name.clone()],
                files: vec![file.clone()],
                ..Default::default()
            };
            assert_eq!(
                verify_anchors(ContextView::Resident(&s), &probes)?,
                verify_anchors(ContextView::Store(&g), &probes)?
            );
            assert_eq!(
                context_pack_v3(ContextView::Resident(&s), &q)?,
                context_pack_v3(ContextView::Store(&g), &q)?
            );
        }
        assert_eq!(before, (fs::metadata(&path)?.modified()?, fs::read(&path)?));
        for suffix in ["-journal", "-wal", "-shm"] {
            assert!(!PathBuf::from(format!("{}{suffix}", path.display())).exists());
        }
    }
    Ok(())
}
