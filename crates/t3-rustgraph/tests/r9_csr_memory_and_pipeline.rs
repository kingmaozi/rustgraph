use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{
    RustGraph,
    context::{ContextRequestV3, ContextView, cochange_peers, context_pack_v3},
    resident::MemoryBudget,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let f = Self(std::env::temp_dir().join(format!(
            "r9-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&f.0)?;
        fs::create_dir(f.root())?;
        f.git(&["init", "-q"])?;
        Ok(f)
    }
    fn root(&self) -> PathBuf {
        self.0.join("repo")
    }
    fn git(&self, args: &[&str]) -> Result {
        assert!(
            Command::new("git")
                .current_dir(self.root())
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "commit.gpgsign=false"
                ])
                .args(args)
                .status()?
                .success()
        );
        Ok(())
    }
    fn sync(&self, root: &Path) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(&self.0.join("hub"), &VerifiedProjectIdentity::bind(root)?)?.0)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[cfg(unix)]
#[test]
fn git_census_rejects_symlink_and_marks_incomplete() -> Result {
    let f = Fixture::new()?;
    let root = f.root();
    fs::write(root.join("a.rs"), "fn alpha(){}")?;
    std::os::unix::fs::symlink("a.rs", root.join("link.rs"))?;
    f.git(&["add", "."])?;
    let g = f.sync(&root)?;
    assert_eq!(g.status()?.file_count, 1);
    let db = rusqlite::Connection::open(g.db_path())?;
    assert!(!db.query_row(
        "SELECT EXISTS(SELECT 1 FROM cg_meta WHERE key='extractor_version' AND value<>'')",
        [],
        |r| r.get::<_, bool>(0)
    )?);
    Ok(())
}
#[test]
fn overlay_scatter_and_integer_postings_match_store() -> Result {
    let f = Fixture::new()?;
    let root = f.root();
    fs::write(
        root.join("a.rs"),
        "pub fn MixedTarget(){}\npub fn second(){}",
    )?;
    fs::write(
        root.join("base.rs"),
        "fn first(){ MixedTarget(); second(); }\nfn last(){ MixedTarget(); }",
    )?;
    let mut bulk = String::new();
    for i in 0..350 {
        bulk.push_str(&format!("pub fn UniqueToken{i}(){{}}\n"));
    }
    fs::write(root.join("bulk.rs"), bulk)?;
    f.git(&["add", "."])?;
    f.git(&["commit", "-qm", "base"])?;
    let wt = f.0.join("linked");
    f.git(&[
        "worktree",
        "add",
        "--detach",
        "-q",
        wt.to_str().ok_or("path")?,
    ])?;
    drop(f.sync(&root)?);
    fs::write(
        wt.join("a.rs"),
        "\n\npub fn MixedTarget(){second();}\npub fn second(){}\nfn local(){MixedTarget();second();}\nfn other(){MixedTarget();}",
    )?;
    let g = f.sync(&wt)?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("missing snapshot")?;
    for q in [
        "MixedTarget",
        "mixedtarget",
        "Mixed",
        "UniqueToken201",
        "unique token",
        "second",
        "first",
        "a.rs",
        "absent",
    ] {
        assert_eq!(
            s.search(q, None, None, 20),
            g.search(q, None, None, 20)?,
            "{q}"
        );
        assert_eq!(s.callers(q, 2, 50), g.callers(q, 2, 50)?, "{q}");
        assert_eq!(s.callees(q, 2, 50), g.callees(q, 2, 50)?, "{q}");
        assert_eq!(s.impact(q, 2), g.impact(q, 2)?, "{q}");
    }
    let incoming = s.callers("MixedTarget", 1, 10);
    assert_eq!(
        incoming
            .iter()
            .map(|e| e.src_name.as_str())
            .collect::<Vec<_>>(),
        ["local", "other", "first", "last"]
    );
    let req = ContextRequestV3 {
        symbols: vec!["MixedTarget".into()],
        files: vec!["a.rs".into()],
        ..Default::default()
    };
    assert_eq!(
        context_pack_v3(ContextView::Store(&g), &req)?,
        context_pack_v3(ContextView::Resident(&s), &req)?
    );
    Ok(())
}
#[test]
fn live_and_non_source_peers_exclude_deleted_and_overlay_tombstones() -> Result {
    let f = Fixture::new()?;
    let root = f.root();
    for n in 0..3 {
        for p in ["a.rs", "b.rs", "gone.rs", "README.md", "old.md"] {
            fs::write(root.join(p), format!("fn item{n}(){{}}\n"))?;
        }
        f.git(&["add", "."])?;
        f.git(&["commit", "-qm", "history"])?;
    }
    fs::remove_file(root.join("old.md"))?;
    f.git(&["commit", "-qam", "delete"])?;
    let wt = f.0.join("linked");
    f.git(&[
        "worktree",
        "add",
        "--detach",
        "-q",
        wt.to_str().ok_or("path")?,
    ])?;
    fs::remove_file(wt.join("gone.rs"))?;
    for (dir, expected) in [
        (&root, vec!["README.md", "b.rs", "gone.rs"]),
        (&wt, vec!["README.md", "b.rs"]),
    ] {
        let g = f.sync(dir)?;
        let s = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("missing snapshot")?;
        let paths = ["a.rs".into()];
        let a = cochange_peers(ContextView::Store(&g), &paths, 10)?;
        assert_eq!(a, cochange_peers(ContextView::Resident(&s), &paths, 10)?);
        assert_eq!(
            a.iter().map(|h| h.peer_path.as_str()).collect::<Vec<_>>(),
            expected
        );
    }
    Ok(())
}

#[test]
fn tracked_missing_leaf_does_not_truncate_census() -> Result {
    let f = Fixture::new()?;
    let root = f.root();
    fs::write(root.join("a.rs"), "fn alpha(){}")?;
    fs::write(root.join("missing.rs"), "fn missing(){}")?;
    f.git(&["add", "."])?;
    fs::remove_file(root.join("missing.rs"))?;
    let g = f.sync(&root)?;
    assert_eq!(g.status()?.file_count, 1);
    let db = rusqlite::Connection::open(g.db_path())?;
    assert!(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM cg_meta WHERE key='extractor_version' AND value<>'')",
        [],
        |r| r.get::<_, bool>(0)
    )?);
    Ok(())
}

fn complete(g: &RustGraph) -> Result<bool> {
    Ok(rusqlite::Connection::open(g.db_path())?.query_row(
        "SELECT EXISTS(SELECT 1 FROM cg_meta WHERE key='extractor_version' AND value<>'')",
        [],
        |r| r.get(0),
    )?)
}
#[test]
fn source_directory_preserves_complete_and_cleans_deletions() -> Result {
    let f = Fixture::new()?;
    let root = f.root();
    for name in ["dir.rs", "gone.rs", "keep.rs"] {
        fs::write(
            root.join(name),
            format!("fn {}(){{}}", &name[..name.len() - 3]),
        )?;
    }
    f.git(&["add", "."])?;
    f.git(&["commit", "-qm", "tracked"])?;
    assert_eq!(f.sync(&root)?.status()?.file_count, 3);
    fs::remove_file(root.join("dir.rs"))?;
    fs::create_dir(root.join("dir.rs"))?;
    fs::remove_file(root.join("gone.rs"))?;
    let g = f.sync(&root)?;
    assert!(complete(&g)?, "directory invalidated extractor_version");
    assert_eq!(g.status()?.file_count, 1);
    assert!(g.search("gone", None, None, 10)?.is_empty());
    Ok(())
}
#[cfg(unix)]
#[test]
fn source_directory_link_and_fifo_invalidate_census() -> Result {
    for name in ["evil.js", "pipe.rs"] {
        let f = Fixture::new()?;
        let root = f.root();
        fs::write(root.join("keep.rs"), "fn keep(){}")?;
        fs::write(root.join(name), "")?;
        f.git(&["add", "."])?;
        fs::remove_file(root.join(name))?;
        if name == "evil.js" {
            fs::create_dir(root.join("real_dir"))?;
            std::os::unix::fs::symlink("real_dir", root.join(name))?;
        } else {
            assert!(
                Command::new("mkfifo")
                    .arg(root.join(name))
                    .status()?
                    .success()
            );
        }
        let g = f.sync(&root)?;
        assert!(!complete(&g)?, "{name}");
        assert_eq!(g.status()?.file_count, 1);
    }
    Ok(())
}
