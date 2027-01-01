use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{RustGraph, context::*, resident::ResidentGraphPool, rustgraph_dir_for};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Repo {
    fn new() -> Result<Self> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let r = Self(std::env::temp_dir().join(format!(
            "r22-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir_all(r.0.join("src"))?;
        fs::write(r.0.join("src/lib.rs"), "pub fn fresh() {}")?;
        Ok(r)
    }
    fn sync(&self) -> Result<(RustGraph, Connection)> {
        let id = VerifiedProjectIdentity::bind(self.0.join("src"))?;
        let data = self.0.join("data");
        let (g, _) = RustGraph::open_or_sync(&data, &id)?;
        Ok((
            g,
            Connection::open(rustgraph_dir_for(&data, &id).join("graph.sqlite"))?,
        ))
    }
}
#[test]
fn deep_chain_and_cycle() -> Result {
    let r = Repo::new()?;
    let (g, c) = r.sync()?;
    c.execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(0) UNION ALL SELECT x+1 FROM n WHERE x<4998)
 INSERT INTO cg_module_deps SELECT '',printf('%04d',x),printf('%04d',x+1),1 FROM n;
 INSERT INTO cg_module_deps VALUES ('','4999','2500',1)",
    )?;
    let cycles = g.detect_cycles()?;
    assert_eq!(cycles.len(), 1);
    assert_eq!(cycles[0].size, 2500);
    assert_eq!(cycles[0].modules[0], "2500");
    let snap = ResidentGraphPool::default()
        .load_or_refresh(&g)?
        .ok_or("snapshot")?;
    assert_eq!(snap.detect_cycles(), cycles);
    Ok(())
}
#[test]
fn table_only_invalidation() -> Result {
    let r = Repo::new()?;
    let (g, c) = r.sync()?;
    let pool = ResidentGraphPool::default();
    for table in ["cg_module_deps", "cg_edge_sites", "cg_wt_shares"] {
        assert!(pool.load_or_refresh(&g)?.is_some());
        c.execute_batch(&format!("DROP TABLE {table}"))?;
        assert!(pool.try_get(&g)?.is_none(), "{table}");
    }
    Ok(())
}
#[test]
fn unreadable_evicts_old_symbols() -> Result {
    let r = Repo::new()?;
    drop(r.sync()?);
    fs::write(r.0.join("src/lib.rs"), [255; 23])?;
    let (g, _) = r.sync()?;
    assert!(g.search("fresh", None, None, 10)?.is_empty());
    Ok(())
}
fn request(path: &str) -> Result<ImpactBetweenRequest> {
    Ok(serde_json::from_value(
        serde_json::json!({"changes":[{"kind":"modified","relPath":path,"newLineStart":1,"newLineEnd":1,"oldLineStart":1,"oldLineEnd":1}],"baseFiles":{"lib.rs":"pub fn fresh() {}"}}),
    )?)
}
#[test]
fn normalize_and_confine() -> Result {
    let r = Repo::new()?;
    let (g, _) = r.sync()?;
    let impact =
        |p: &str| -> Result<_> { Ok(impact_between(None, ContextView::Store(&g), &request(p)?)?) };
    assert_eq!(impact("nested/../lib.rs")?, impact("lib.rs")?);
    assert!(impact("a/../../lib.rs").is_err());
    Ok(())
}
#[test]
fn reverse_and_empty() -> Result {
    let r = Repo::new()?;
    let (g, _) = r.sync()?;
    for (a, b, valid) in [(3, 1, false), (0, 2, false), (0, 0, true), (2, 0, true)] {
        let mut req = request("lib.rs")?;
        req.changes[0].new_line_start = a;
        req.changes[0].new_line_end = b;
        assert_eq!(
            impact_between(None, ContextView::Store(&g), &req).is_ok(),
            valid
        );
    }
    Ok(())
}
#[test]
fn production_qualified_test_target() -> Result {
    let r = Repo::new()?;
    fs::write(r.0.join("src/lib.rs"), "pub fn fresh(){ Fake::probe(); }")?;
    fs::create_dir(r.0.join("src/tests"))?;
    fs::write(
        r.0.join("src/tests/mock.rs"),
        "struct Fake; impl Fake { pub fn probe() {} }",
    )?;
    let (_, c) = r.sync()?;
    let dst: Option<String> = c.query_row(
        "SELECT dst_rel_path FROM cg_edges WHERE src_rel_path='lib.rs' AND dst_name LIKE '%probe%'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(dst, None);
    Ok(())
}
#[test]
fn deep_ast_diagnostic() -> Result {
    let r = Repo::new()?;
    let (g, _) = r.sync()?;
    let mut req = request("lib.rs")?;
    let src = format!(
        "fn fresh(){{{}fn nested(){{}}{}}}",
        "{".repeat(400),
        "}".repeat(400)
    );
    req.base_files.insert("lib.rs".into(), src);
    let report = impact_between(None, ContextView::Store(&g), &req)?;
    assert!(report.unknowns.iter().any(|s| s.contains("ast_depth")));
    Ok(())
}

#[cfg(unix)]
#[test]
fn readonly_rejects_sidecar_links_without_writing() -> Result {
    let r = Repo::new()?;
    let (g, c) = r.sync()?;
    let path = g.db_path().to_owned();
    drop((g, c));
    let before = fs::read(&path)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = path.with_file_name(format!("graph.sqlite{suffix}"));
        std::os::unix::fs::symlink(&path, &sidecar)?;
        assert!(t3_rustgraph::schema::open_readonly_offline(&path).is_err());
        fs::remove_file(sidecar)?;
    }
    assert_eq!(fs::read(path)?, before);
    Ok(())
}

#[test]
fn oversized_source_evicts_and_recovers() -> Result {
    let r = Repo::new()?;
    drop(r.sync()?);
    let path = r.0.join("src/lib.rs");
    fs::File::create(&path)?.set_len(t3_rustgraph::census::MAX_SOURCE_FILE_BYTES + 1)?;
    assert!(r.sync()?.0.search("fresh", None, None, 5)?.is_empty());
    fs::write(path, "pub fn recovered(){}")?;
    assert_eq!(r.sync()?.0.search("recovered", None, None, 5)?.len(), 1);
    Ok(())
}
