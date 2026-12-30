use super::*;
type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn bundle() -> String {
    format!(
        "function noisyHub(){{}} function entry(){{noisyHub();}}\n{}",
        format!("//{}\n", "x".repeat(11920)).repeat(25)
    )
}

#[test]
fn density_and_markers() -> Result {
    let dense = format!("//{}\n", "x".repeat(130)).repeat(150);
    let normal = format!("//{}\n", "a".repeat(47)).repeat(4000);
    let svg = format!(
        "const svg = '{}';\n{}",
        "x".repeat(9500),
        format!("//{}\n", "a".repeat(50)).repeat(569)
    );
    let (_w, g) = fixture(&[
        ("packed.js", &bundle()),
        ("normal.js", &normal),
        ("normal.ts", &normal),
        ("logo.ts", &svg),
        ("marked.ts", &format!("// @generated\n{dense}")),
        ("tail.tsx", &format!("{dense}// do Not EDIT")),
        ("map.js", &format!("{dense}//# sourceMappingURL=x")),
        ("builder.js", &format!("/* webpack */\n{normal}")),
        ("small.js", "// esbuild\nfunction small() {}"),
        ("low.ts", &format!("// @generated\n{normal}")),
        ("large.rs", &format!("//{}", "x".repeat(20000))),
        ("large.py", &format!("#{}", "x".repeat(20000))),
        (
            "mixed.js",
            &format!("{}//{}", "// x\n".repeat(1500), "x".repeat(10000)),
        ),
    ])?;
    let paths = g
        .conn
        .prepare("SELECT rel_path FROM cg_files ORDER BY rel_path")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(
        paths,
        [
            "large.py",
            "large.rs",
            "logo.ts",
            "low.ts",
            "normal.js",
            "normal.ts",
            "small.js"
        ]
    );
    assert!(
        !g.project_skeleton(10, 10)?
            .hub_symbols
            .iter()
            .any(|s| s.contains("noisyHub"))
    );
    Ok(())
}

#[test]
fn paths() {
    for suffix in [
        "min.cjs",
        "bundle.js",
        "bundle.mjs",
        "bundle.cjs",
        "chunk.js",
        "chunk.mjs",
        "generated.js",
        "generated.mjs",
        "generated.cjs",
        "generated.rs",
        "generated.py",
        "generated.go",
    ] {
        assert!(
            crate::census::is_ignored_rel_path(&format!("a.{suffix}")),
            "{suffix}"
        );
    }
    for path in ["generated/a.ts", "nested/__generated__/b.js"] {
        assert!(crate::census::is_ignored_rel_path(path));
    }
    for path in ["generator.rs", "generate.ts", "generated_helper.ts"] {
        assert!(!crate::census::is_ignored_rel_path(path));
    }
}

#[test]
fn ignore_walk_and_git() -> Result {
    let w = TempWorkspace::new("ignore")?;
    for p in [
        "foo/x.js",
        "plugins/x/ui.js",
        "plugins/x/y/ui.js",
        "dir/test.mock.ts",
        "exact.rs",
        "stay.rs",
    ] {
        w.write(p, "// source")?;
    }
    w.write(".rustgraphignore","  # comment\r\n\n ./foo/ \r\nplugins\\*\\ui.js\n*.bundle.js\n*.mock.ts\n/exact.rs\n../stay.rs\n*\0\n")?;
    let guard = SafePathGuard::open_existing_dir_no_follow(&w.root)?;
    assert!(crate::census::inspect_candidate(&guard, "exact.rs").is_none());
    let files = crate::census::discover_source_files(&w.root)?;
    assert_eq!(
        files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["plugins/x/y/ui.js", "stay.rs"]
    );
    w.init_git()?;
    w.write(".gitignore", ".rustgraphignore\n")?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "fixture"])?;
    let id = VerifiedProjectIdentity::bind(&w.root)?;
    let check = |n| -> Result {
        let (g, _) = RustGraph::open_or_sync(&w.hub, &id)?;
        assert_eq!(count_rows(&g, "SELECT count(*) FROM cg_files")?, n);
        Ok(())
    };
    check(2)?;
    w.write(".rustgraphignore", "stay.rs\n")?;
    check(5)?;
    w.write("stay.rs", "fn ignored(){}")?;
    check(5)?;
    w.write(
        ".rustgraphignore",
        &format!("stay.rs\n{}", " ".repeat(65536)),
    )?;
    check(6)?;
    fs::remove_file(w.root.join(".rustgraphignore"))?;
    check(6)?;
    #[cfg(unix)]
    {
        w.write("external", "*")?;
        std::os::unix::fs::symlink("external", w.root.join(".rustgraphignore"))?;
        check(6)?;
    }
    Ok(())
}

#[test]
fn old_bundle() -> Result {
    let (w, g) = fixture(&[
        (
            "a.js",
            "function noisyHub(){} function entry(){noisyHub();}",
        ),
        ("good.rs", "fn retained(){}"),
    ])?;
    assert!(
        g.project_skeleton(10, 10)?
            .hub_symbols
            .iter()
            .any(|s| s.contains("noisyHub"))
    );
    let src = bundle();
    w.write("a.js", &src)?;
    let file = &crate::census::discover_source_files(&w.root)?["a.js"];
    g.conn.execute(
        "UPDATE cg_files SET content_sha=?1,size_bytes=?2,mtime_ns=?3 WHERE rel_path='a.js'",
        rusqlite::params![
            t3_core::sha256_hex(src.as_bytes()),
            i64::try_from(file.size_bytes)?,
            file.mtime_ns
        ],
    )?;
    g.conn
        .execute("DELETE FROM cg_meta WHERE key='filter_version'", [])?;
    drop(g);
    let (g, s) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    assert_eq!((s.deleted_files, s.indexed_files), (1, 0));
    assert!(
        !g.project_skeleton(10, 10)?
            .hub_symbols
            .iter()
            .any(|s| s.contains("noisyHub"))
    );
    Ok(())
}

#[test]
fn overlay_bundle() -> Result {
    let w = TempWorkspace::new("overlay")?;
    w.init_git()?;
    w.write("a.js", "function originalBase(){}")?;
    w.git(&["add", "."])?;
    w.git(&["commit", "-qm", "fixture"])?;
    let wt = w.root.with_file_name("linked");
    w.git(&["worktree", "add", "-q", "--detach", &wt.to_string_lossy()])?;
    fs::write(wt.join("a.js"), bundle())?;
    let id = VerifiedProjectIdentity::bind(&wt)?;
    for n in [1, 0] {
        let (g, s) = RustGraph::open_or_sync(&w.hub, &id)?;
        assert_eq!(s.deleted_files, n);
        assert_eq!(
            count_rows(&g, "SELECT count(*) FROM cg_files WHERE deleted=1")?,
            1
        );
        assert!(g.search("originalBase", None, None, 4)?.is_empty());
    }
    let (g, _) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    assert_eq!(g.search("originalBase", None, None, 4)?.len(), 1);
    Ok(())
}

const OLD: &str = "DROP INDEX idx_cg_edges_dst_id; DROP INDEX idx_cg_edges_kind; DROP INDEX idx_cg_edges_wt_target;
CREATE INDEX idx_cg_edges_dst_id ON cg_edges(dst_symbol_id);
CREATE INDEX idx_cg_edges_kind ON cg_edges(edge_kind);
CREATE INDEX idx_cg_edges_wt_target ON cg_edges(worktree_id,dst_rel_path);";

#[test]
fn plans() -> Result {
    let (w, g) = fixture(&[("a.rs", "fn a(){}")])?;
    g.conn.execute_batch(OLD)?;
    let before = fs::metadata(g.db_path())?;
    assert!(
        RustGraph::open_readonly_offline(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?
            .is_some()
    );
    assert_eq!(before.modified()?, fs::metadata(g.db_path())?.modified()?);
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM sqlite_master WHERE name='idx_cg_edges_kind' AND sql LIKE '%WHERE%'"
        )?,
        0
    );
    let c = crate::schema::open_rw(g.db_path())?;
    for (predicate, index) in [
        ("dst_symbol_id='s'", "dst_id"),
        (
            "worktree_id='' AND dst_rel_path IN (SELECT value FROM json_each('[]'))",
            "wt_target",
        ),
        (
            "edge_kind='imports' AND edge_kind <> 'calls' AND +cg_edges.worktree_id=''",
            "kind",
        ),
        (
            "edge_kind IN ('extends','implements') AND edge_kind <> 'calls' AND +cg_edges.worktree_id=''",
            "kind",
        ),
    ] {
        let plan = c
            .prepare(&format!(
                "EXPLAIN QUERY PLAN SELECT id,src_rel_path FROM cg_edges WHERE {predicate}"
            ))?
            .query_map([], |r| r.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        println!("{predicate}: {plan:?}");
        assert!(plan[0].contains(&format!("idx_cg_edges_{index}")));
    }
    assert_eq!(
        count_rows(
            &g,
            "SELECT count(*) FROM sqlite_master WHERE name IN ('idx_cg_edges_kind','idx_cg_edges_wt_target','idx_cg_edges_dst_id') AND sql LIKE '%WHERE%'"
        )?,
        3
    );
    Ok(())
}

fn vacuum(legacy: bool, rebuild: bool) -> Result {
    let (w, mut g) = fixture(&[("a.rs", "fn a(){}")])?;
    let db = g.db_path().to_owned();
    if legacy {
        g.conn.execute_batch("PRAGMA auto_vacuum=NONE; VACUUM;")?;
        assert_eq!(count_rows(&g, "PRAGMA auto_vacuum")?, 0);
    } else {
        assert_eq!(count_rows(&g, "PRAGMA auto_vacuum")?, 2);
    }
    if rebuild {
        g.conn.execute_batch(OLD)?;
        g.conn.execute_batch("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1500)
        INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,edge_kind,line) SELECT hex(zeroblob(2048)),'s','a.rs','n','calls',x FROM n;")?;
    } else {
        g.conn.execute_batch(
            "INSERT INTO cg_meta VALUES ('wt_git_head:obsolete',hex(zeroblob(3145728)))",
        )?;
    }
    let before = fs::metadata(&db)?.len();
    if rebuild {
        drop(crate::schema::open_rw(&db)?);
    } else {
        assert_eq!(g.prune_worktrees(&Default::default())?, 1);
    }
    drop(g);
    let c = rusqlite::Connection::open(&db)?;
    assert_eq!(
        c.query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0))?,
        2
    );
    assert_eq!(
        c.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?,
        "delete"
    );
    drop(c);
    let after = fs::metadata(&db)?;
    println!(
        "legacy={legacy} rebuild={rebuild} {before} -> {}",
        after.len()
    );
    assert!(after.len() + 4 * 1024 * 1024 < before);
    assert!(
        RustGraph::open_readonly_offline(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?
            .is_some()
    );
    assert_eq!(after.modified()?, fs::metadata(&db)?.modified()?);
    for suffix in ["-wal", "-shm", "-journal"] {
        assert!(!PathBuf::from(format!("{}{suffix}", db.display())).exists());
    }
    Ok(())
}
#[test]
fn fresh_prune() -> Result {
    vacuum(false, false)
}
#[test]
fn legacy_prune() -> Result {
    vacuum(true, false)
}
#[test]
fn legacy_rebuild() -> Result {
    vacuum(true, true)
}

#[test]
fn skipped_only_resync_is_idle() -> Result {
    let (w, g) = fixture(&[("packed.js", &bundle())])?;
    let before = fs::read(g.db_path())?;
    let (again, _) = RustGraph::open_or_sync(&w.hub, &VerifiedProjectIdentity::bind(&w.root)?)?;
    assert!(
        before == fs::read(again.db_path())?,
        "bundle-only resync rewrote database"
    );
    Ok(())
}

#[test]
fn busy_reclaim_can_retry() -> Result {
    let (_w, g) = fixture(&[("a.rs", "fn a(){}")])?;
    g.conn.execute_batch("PRAGMA busy_timeout=1; INSERT INTO cg_meta VALUES('padding',hex(zeroblob(65536))); DELETE FROM cg_meta WHERE key='padding';")?;
    let reader = rusqlite::Connection::open(g.db_path())?;
    reader.execute_batch("BEGIN; SELECT * FROM cg_meta;")?;
    assert!(!crate::schema::reclaim_freelist(&g.conn, 1024)?);
    reader.execute_batch("ROLLBACK;")?;
    assert!(crate::schema::reclaim_freelist(&g.conn, 1024)?);
    Ok(())
}
