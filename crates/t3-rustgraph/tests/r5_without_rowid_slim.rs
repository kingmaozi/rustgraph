use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use t3_core::{VerifiedProjectIdentity as Identity, sha256_hex};
use t3_rustgraph::{CodeGraph, context::*, types::*};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const TABLES: &[&str] = &[
    "cg_meta",
    "cg_worktrees",
    "cg_files",
    "cg_cochange",
    "cg_pagerank",
    "cg_module_deps",
    "cg_type_facts",
    "cg_symbol_keys",
    "cg_arch_slice",
    "cg_hook_summary",
    "cg_memory_links",
    "cg_decl_facts",
];
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn layout(c: &Connection) -> Result {
    for t in TABLES {
        assert_eq!(
            c.query_row(
                "SELECT wr FROM pragma_table_list WHERE name=?1 AND strict=1",
                [t],
                |r| r.get::<_, i32>(0)
            )?,
            1,
            "{t}"
        );
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name=?1",
                [format!("sqlite_autoindex_{t}_1")],
                |r| r.get::<_, i32>(0)
            )?,
            0
        );
    }
    for t in ["cg_symbols", "cg_edges", "cg_contract_sites"] {
        c.prepare(&format!("SELECT rowid FROM {t}"))?;
    }
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='idx_cg_symbols_kind'",
            [],
            |r| r.get::<_, i32>(0)
        )?,
        0
    );
    let ddl: String = c.query_row(
        "SELECT sql FROM sqlite_master WHERE name='idx_cg_symbols_body_hash'",
        [],
        |r| r.get(0),
    )?;
    assert!(ddl.contains("WHERE body_hash <> ''"));
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM cg_decl_facts WHERE file_sha<>''",
            [],
            |r| r.get::<_, i32>(0)
        )?,
        0
    );
    let plan: String = c.query_row(
        "EXPLAIN QUERY PLAN SELECT name FROM cg_symbols s WHERE s.worktree_id > ?1",
        [""],
        |r| r.get(3),
    )?;
    assert!(
        plan.contains("idx_cg_symbols_wt_file (worktree_id>?)"),
        "{plan}"
    );
    c.prepare("SELECT rel_path FROM cg_files INDEXED BY idx_cg_files_rel")?;
    let src = include_str!("../src/query.rs");
    let (sql, tail) = src
        .split_once("SELECT body_hash, line_span")
        .ok_or("duplicate query")?
        .1
        .split_once('"')
        .ok_or("end")?;
    assert!(
        tail.split_ascii_whitespace()
            .collect::<String>()
            .starts_with(r#",VisibleScope::new(wt).symbol_visible("+cg_symbols",1)"#)
    );
    for (wt, visible) in [
        ("", "+cg_symbols.worktree_id=?1"),
        (
            "w1",
            "(+cg_symbols.worktree_id=?1 OR (+cg_symbols.worktree_id='' AND +cg_symbols.rel_path NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?1)))",
        ),
    ] {
        let sql = sql.replace("\\", "").replace("{}", visible);
        let plan = c
            .prepare(&format!(
                "EXPLAIN QUERY PLAN SELECT body_hash, line_span{sql}"
            ))?
            .query_map([wt], |r| r.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert!(
            plan.iter()
                .any(|p| p.contains("SCAN cg_symbols USING INDEX idx_cg_symbols_body_hash")),
            "{plan:?}"
        );
    }
    Ok(())
}
fn stamp(p: &Path) -> Result<(u64, std::time::SystemTime, String)> {
    for suffix in ["-journal", "-wal", "-shm"] {
        assert!(!PathBuf::from(format!("{}{suffix}", p.display())).exists());
    }
    let m = p.metadata()?;
    Ok((m.len(), m.modified()?, sha256_hex(&fs::read(p)?)))
}
fn read(h: &Path, ids: &[Identity], p: &Path) -> Result<Vec<serde_json::Value>> {
    let before = stamp(p)?;
    let mut out = vec![];
    for id in ids {
        let g = CodeGraph::open_readonly_offline(h, id)?.ok_or("missing")?;
        let a = verify_anchors(
            ContextView::Store(&g),
            &[AnchorProbe {
                rel_path: "a.rs".into(),
                symbol: Some("needle".into()),
                prev_file_sha: None,
                prev_sig_fp: None,
                prev_body_fp: None,
            }],
        )?;
        assert!(
            a[0].current_file_sha
                .as_ref()
                .is_some_and(|s| !s.is_empty())
        );
        let req = ReviewBriefRequest {
            changes: vec![ChangedRange {
                rel_path: "a.rs".into(),
                old_line_start: 1,
                old_line_end: 1,
                new_line_start: 1,
                new_line_end: 1,
                kind: DiffChangeKind::Modified,
            }],
            ..Default::default()
        };
        let bloat = g.bloat_signals()?;
        assert_eq!(bloat.duplicate_wheels.len(), 1);
        assert_eq!(bloat.duplicate_wheels[0].locations.len(), 2);
        out.push(serde_json::to_value((
            g.search("needle", None, None, 10)?,
            g.callers("needle", 2, 10)?,
            g.impact("needle", 2)?,
            bloat,
            review_brief(ContextView::Store(&g), None, &req)?,
            a,
        ))?);
    }
    assert_eq!(before, stamp(p)?);
    Ok(out)
}
fn counts(c: &Connection) -> Result<Vec<i64>> {
    Ok(TABLES
        .iter()
        .copied()
        .chain(["cg_symbols", "cg_edges", "cg_contract_sites"])
        .map(|t| c.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)))
        .collect::<rusqlite::Result<_>>()?)
}
fn run(mode: &str) -> Result {
    let dir = Temp(std::env::temp_dir().join(format!("r5-{}-{mode}", std::process::id())));
    let root = dir.0.join("repo");
    let hub = dir.0.join("hub");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("a.rs"),
        "pub fn needle() {}\npub fn entry(){needle();}",
    )?;
    let body = "    let _ = 123;\n".repeat(10);
    fs::write(
        root.join("dupes.rs"),
        format!("fn first() {{\n{body}}}\nfn second() {{\n{body}}}\n"),
    )?;
    for i in 0..80 {
        let source = (0..40)
            .map(|j| format!("pub fn handler_{i}_{j}() {{let sql=\"SELECT count FROM users\";}}\n"))
            .collect::<String>();
        fs::write(root.join(format!("m{i}.rs")), source)?;
    }
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "base",
        ],
        vec!["worktree", "add", "--detach", "-q", "../w1"],
        vec!["worktree", "add", "--detach", "-q", "../w2"],
    ] {
        assert!(
            Command::new("git")
                .current_dir(&root)
                .args(args)
                .status()?
                .success()
        );
    }
    let mut ids = vec![Identity::bind(&root)?];
    let p = CodeGraph::open_or_sync(&hub, &ids[0])?
        .0
        .db_path()
        .to_owned();
    if mode == "new" {
        return layout(&Connection::open(p)?);
    }
    for w in ["w1", "w2"] {
        let wt = dir.0.join(w);
        fs::write(
            wt.join("a.rs"),
            format!("pub fn needle() {{}}\npub fn {w}(){{needle();}}"),
        )?;
        let id = Identity::bind(&wt)?;
        CodeGraph::open_or_sync(&hub, &id)?;
        ids.push(id);
    }
    let c = Connection::open(&p)?;
    let initial = counts(&c)?;
    assert_eq!(initial[1], 2);
    c.execute_batch("BEGIN")?;
    for t in TABLES {
        let ddl: String = c.query_row("SELECT sql FROM sqlite_master WHERE name=?1", [t], |r| {
            r.get(0)
        })?;
        let indexes = c
            .prepare("SELECT sql FROM sqlite_master WHERE type='index' AND tbl_name=?1 AND sql IS NOT NULL")?
            .query_map([t], |r| r.get::<_,String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut ddl = ddl.replace(", WITHOUT ROWID", "").replace(t, "legacy");
        if *t == "cg_files" {
            ddl = ddl.replace("mtime_ns INTEGER NOT NULL DEFAULT 0,", "");
            ddl.push_str("; ALTER TABLE legacy ADD COLUMN mtime_ns INTEGER NOT NULL DEFAULT 0");
        }
        let cols: String = c.query_row(
            "SELECT group_concat(name) FROM pragma_table_info(?1)",
            [t],
            |r| r.get(0),
        )?;
        c.execute_batch(&format!("{ddl}; INSERT INTO legacy ({cols}) SELECT {cols} FROM {t}; DROP TABLE {t}; ALTER TABLE legacy RENAME TO {t};"))?;
        for sql in indexes {
            c.execute_batch(&sql)?;
        }
    }
    c.execute_batch(&format!("UPDATE cg_decl_facts AS d SET file_sha=(SELECT content_sha FROM cg_files f WHERE f.worktree_id=d.worktree_id AND f.rel_path=d.rel_path);
CREATE INDEX IF NOT EXISTS idx_cg_symbols_kind ON cg_symbols(kind);
DROP INDEX idx_cg_symbols_body_hash;
CREATE INDEX idx_cg_symbols_body_hash ON cg_symbols(body_hash);
COMMIT; PRAGMA auto_vacuum={mode}; VACUUM;"))?;
    drop(c);
    let before = read(&hub, &ids, &p)?;
    let size = p.metadata()?.len();
    let (_, report) = CodeGraph::open_or_sync(&hub, &ids[0])?;
    assert_eq!(report.indexed_files, 0);
    let c = Connection::open(&p)?;
    layout(&c)?;
    assert_eq!(counts(&c)?, initial);
    assert_eq!(
        c.query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0))?,
        0
    );
    assert_eq!(
        c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
        "ok"
    );
    assert_eq!(
        c.query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i32>(0))?,
        2
    );
    c.execute_batch("INSERT INTO cg_symbols_fts(cg_symbols_fts,rank) VALUES('integrity-check',1);INSERT INTO cg_symbols_fts_tokens(cg_symbols_fts_tokens) VALUES('integrity-check');")?;
    drop(c);
    assert!(p.metadata()?.len() + 65536 < size);
    assert_eq!(read(&hub, &ids, &p)?, before);
    assert_eq!(CodeGraph::open_or_sync(&hub, &ids[0])?.1.indexed_files, 0);
    Ok(())
}
#[test]
fn fresh() -> Result {
    run("new")
}
#[test]
fn upgrade() -> Result {
    run("INCREMENTAL")
}
#[test]
fn legacy_vacuum() -> Result {
    run("NONE")
}
