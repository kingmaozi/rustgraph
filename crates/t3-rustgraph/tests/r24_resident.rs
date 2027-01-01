use std::{fs, path::PathBuf};
use t3_rustgraph::{context::*, resident::MemoryBudget, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const BEFORE: &str = "#[derive(serde::Deserialize)]\nstruct Config {\n old: bool,\n}\nimpl Config {\n fn save(&self) {}\n fn store(&self) {}\n}\n";
const AFTER: &str = "#[derive(serde::Deserialize)]\nstruct Config {\n old: bool,\n required: u32,\n optional: Option<u32>,\n #[serde(default)]\n safe: bool,\n}\nimpl Config {\n fn save(&self) { self.validate(); }\n fn store(&self) { /* self.validate() */ }\n #[test]\n fn persist(&self) {}\n}\nfn launch(x:Config){x.save();}\n";
fn request() -> ReviewBriefRequest {
    ReviewBriefRequest {
        changes: vec![ChangedRange {
            rel_path: "lib.rs".into(),
            kind: DiffChangeKind::Modified,
            new_line_start: 1,
            new_line_end: 14,
            old_line_start: 1,
            old_line_end: 8,
        }],
        base_files: [("lib.rs".into(), BEFORE.into())].into(),
        inline_snippets: true,
        budget_bytes: 12000,
        ..Default::default()
    }
}
fn fixture(label: &str) -> Result<(Repo, RustGraph)> {
    let r = Repo(std::env::temp_dir().join(format!("rg24-{label}-{}", std::process::id())));
    let root = r.0.join("repo");
    fs::create_dir_all(&root)?;
    fs::write(root.join("lib.rs"), AFTER)?;
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let hub = r.0.join("hub");
    RustGraph::open_or_sync(&hub, &id)?;
    Ok((r, RustGraph::open_readonly_offline(&hub, &id)?.ok_or("db")?))
}
#[test]
fn signals() -> Result {
    let (_r, g) = fixture("signals")?;
    let brief = review_brief(ContextView::Store(&g), None, &request())?;
    let md = brief.render_markdown(12000);
    for (label, needle) in [
        ("Schema compatibility", "lib.rs:4"),
        ("Write-path validation coverage", "lib.rs:11"),
    ] {
        let row = md
            .lines()
            .find(|s| s.contains(label))
            .ok_or_else(|| md.clone())?;
        assert!(
            row.contains(needle)
                && !row.contains("optional")
                && !row.contains("persist")
                && !row.contains("safe"),
            "{row}"
        );
    }
    assert_eq!(
        serde_json::from_slice::<ReviewBrief>(&serde_json::to_vec(&brief)?)?,
        brief
    );
    Ok(())
}
#[test]
fn cache_equivalence_and_readonly_fallback() -> Result {
    let (_r, g) = fixture("cache")?;
    let bin = g.db_path().with_file_name("graph.csr.bin");
    assert!(bin.is_file());
    let data = fs::read(&bin)?;
    let output = || -> Result<serde_json::Value> {
        let s = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("budget")?;
        let v = ContextView::Resident(&s);
        Ok(serde_json::json!([
            s.search("save", None, None, 8),
            s.callers("save", 3, 8),
            s.callees("launch", 3, 8),
            s.impact("save", 3),
            s.bloat_signals(),
            s.project_skeleton(8, 8),
            context_pack_v3(
                v,
                &ContextRequestV3 {
                    symbols: vec!["save".into()],
                    inline_snippets: true,
                    ..Default::default()
                }
            )?,
            review_brief(v, None, &request())?
        ]))
    };
    let cached = output()?;
    fs::remove_file(&bin)?;
    let dir = bin.parent().ok_or("dir")?;
    let m = fs::metadata(dir)?.modified()?;
    assert_eq!(cached, output()?);
    assert!(!bin.exists());
    assert_eq!(m, fs::metadata(dir)?.modified()?);
    let mut bad = data.clone();
    bad[data.len() / 2] ^= 1;
    for bytes in [&bad[..], &data[..8]] {
        fs::write(&bin, bytes)?;
        assert_eq!(cached, output()?);
        assert_eq!(fs::read(&bin)?, bytes);
    }
    #[cfg(unix)]
    {
        fs::remove_file(&bin)?;
        std::os::unix::fs::symlink(g.db_path(), &bin)?;
        assert_eq!(cached, output()?);
        assert!(bin.is_symlink());
    }
    Ok(())
}

fn local_graph(label: &str, code: &str) -> Result<(Repo, t3_core::VerifiedProjectIdentity)> {
    let r = Repo(std::env::temp_dir().join(format!("rg24-{label}-{}", std::process::id())));
    let root = r.0.join("repo");
    fs::create_dir_all(&root)?;
    fs::write(root.join("lib.rs"), code)?;
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    Ok((r, id))
}

#[test]
fn consecutive_sparse_writers_and_pruning() -> Result {
    let (r, id) = local_graph("locks", "pub fn before() {}")?;
    let root = r.0.join("repo");
    let hub = r.0.join("hub");
    for i in 0..4 {
        let src = (0..120)
            .map(|j| format!("fn task_{i}_{j}(){{before();}}\n"))
            .collect::<String>();
        fs::write(root.join(format!("m{i}.rs")), src)?;
    }
    RustGraph::open_or_sync(&hub, &id)?;
    fs::write(root.join("lib.rs"), "pub fn updated() {}")?;
    let (first, _) = RustGraph::open_or_sync(&hub, &id)?;
    fs::write(root.join("lib.rs"), "pub fn latest() {}")?;
    let (mut second, report) = RustGraph::open_or_sync(&hub, &id)?;
    assert!(!report.skipped_lock_busy);
    assert_eq!(report.indexed_files, 1);
    second.prune_worktrees(&Default::default())?;
    assert_eq!(first.search("latest", None, None, 1)?.len(), 1);
    Ok(())
}

#[test]
fn hybrid_preserves_stronger_scores() -> Result {
    let (r, id) = local_graph(
        "ranking",
        "pub fn apply_rate_limit() {}\npub fn rate_apply_helper() {}\npub fn calculate(x: Überweisen) {}\n",
    )?;
    let (g, _) = RustGraph::open_or_sync(&r.0.join("hub"), &id)?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    for hits in [
        g.search("apply_rate", None, None, 5)?,
        s.search("apply_rate", None, None, 5),
    ] {
        assert_eq!(hits[0].name, "apply_rate_limit");
        assert!(hits[0].score > hits[1].score);
    }
    for hits in [
        g.search("überweisen calculate", None, None, 5)?,
        s.search("überweisen calculate", None, None, 5),
    ] {
        assert!(hits[0].score.is_some_and(|score| score >= 58.0));
    }
    Ok(())
}

#[test]
fn upgrade_shared_documentation() -> Result {
    let (r, _) = local_graph("shared", "pub fn base() {}")?;
    let root = r.0.join("repo");
    let hub = r.0.join("hub");
    let git = |args: &[&str]| -> Result {
        let out = std::process::Command::new("git")
            .current_dir(&root)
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
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "base",
    ])?;
    let mut ids = vec![];
    for name in ["one", "two"] {
        let wt = r.0.join(name);
        git(&[
            "worktree",
            "add",
            "--detach",
            "-q",
            wt.to_str().ok_or("path")?,
            "HEAD",
        ])?;
        fs::write(wt.join("lib.rs"), "/// 付款核销\npub fn process() {}")?;
        let id = t3_core::VerifiedProjectIdentity::bind(&wt)?;
        RustGraph::open_or_sync(&hub, &id)?;
        ids.push(id);
    }
    let graph = RustGraph::open_readonly_offline(&hub, &ids[1])?.ok_or("db")?;
    let db = rusqlite::Connection::open(graph.db_path())?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM cg_wt_shares", [], |r| r
            .get::<_, i64>(0))?,
        2
    );
    db.execute_batch("UPDATE cg_meta SET value='0' WHERE key GLOB 'doc_version:*'; UPDATE cg_symbol_docs SET comment=''")?;
    for id in ids.iter().rev() {
        let (g, _) = RustGraph::open_or_sync(&hub, id)?;
        assert_eq!(g.search("付款核销", None, None, 1)?.len(), 1);
    }
    assert_eq!(db.query_row("SELECT count(*) FROM cg_wt_shares s JOIN cg_meta m ON m.key='doc_version:'||s.source_wt WHERE m.value='1'",[],|r|r.get::<_,i64>(0))?,2);
    Ok(())
}
