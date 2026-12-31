use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{context::*, resident::MemoryBudget, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn git(p: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(p)
        .args([
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=test@example.org",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()?;
    assert!(
        out.status.success(),
        "{args:?} {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().into())
}
impl Repo {
    fn new() -> Result<Self> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "p2a-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&d)?;
        let r = Self(d.canonicalize()?);
        fs::create_dir(r.root())?;
        Ok(r)
    }
    fn root(&self) -> PathBuf {
        self.0.join("repo")
    }
    fn hub(&self) -> PathBuf {
        self.0.join("hub")
    }
    fn open(&self, p: &Path) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(&self.hub(), &VerifiedProjectIdentity::bind(p)?)?.0)
    }
    fn history(&self, files: &[&str], n: usize) -> Result {
        let p = self.root();
        if !p.join(".git").exists() {
            git(&p, &["init"])?;
        }
        for _ in 0..n {
            for name in files {
                let f = p.join(name);
                fs::create_dir_all(f.parent().ok_or("parent")?)?;
                let mut s = fs::read_to_string(&f).unwrap_or_default();
                if s.is_empty() && name.ends_with("a.rs") {
                    s.push_str("pub fn alpha() {}");
                }
                s.push('\n');
                fs::write(f, s)?;
            }
            git(&p, &["add", "-A"])?;
            let tree = git(&p, &["write-tree"])?;
            let parent = git(&p, &["rev-list", "--all", "-1"])?;
            let mut args = vec!["commit-tree", &tree, "-m", "fixture"];
            if !parent.is_empty() {
                args.extend(["-p", &parent]);
            }
            let id = git(&p, &args)?;
            git(&p, &["update-ref", "HEAD", &id])?;
        }
        Ok(())
    }
}
fn peers(g: &RustGraph) -> Result<Vec<CoChangeHit>> {
    let paths = ["./a.rs".into(), "a.rs".into()];
    let a = cochange_peers(ContextView::Store(g), &paths, 100)?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let b = cochange_peers(ContextView::Resident(&s), &paths, 100)?;
    assert_eq!(a, b);
    for (x, y) in a.iter().zip(b) {
        assert_eq!(x.weight.to_bits(), y.weight.to_bits());
    }
    Ok(a)
}
#[test]
fn advisory() -> Result {
    let r = Repo::new()?;
    r.history(&["a.rs", "spec.json", "read.md", "tests/check.rs"], 3)?;
    r.history(&["a.rs"], 4)?;
    let g = r.open(&r.root())?;
    let a = peers(&g)?;
    assert_eq!(a.len(), 3);
    assert!(a.iter().all(|h| h.co_commits == 3 && h.weight == 0.2953));
    assert!(g.callers("alpha", 1, 10)?.is_empty());
    assert!(g.detect_cycles()?.is_empty());
    let v = ContextView::Store(&g);
    let multi = cochange_peers(v, &["a.rs".into(), "./spec.json".into()], 1)?;
    assert_eq!(multi.len(), 1);
    assert_eq!(multi[0].peer_path, "read.md");
    assert_eq!(multi[0].rel_path, "spec.json");
    assert_eq!(multi[0].weight, 0.85);
    let mut req = ContextRequestV3 {
        files: vec!["a.rs".into()],
        ..Default::default()
    };
    let p = context_pack_v3(v, &req)?;
    assert_eq!(p.cochange_related, a);
    req.budget_bytes = p.estimated_bytes - 1;
    let q = context_pack_v3(v, &req)?;
    assert!(q.cochange_related.len() < 3);
    assert_eq!(q.anchors, p.anchors);
    assert_eq!(q.tiered_items, p.tiered_items);
    assert_eq!(q.evidence_refs, p.evidence_refs);
    assert_eq!(q.estimated_bytes, serde_json::to_vec(&q)?.len());
    assert!(q.estimated_bytes <= req.budget_bytes);
    let report = impact_between(
        Some(v),
        v,
        &ImpactBetweenRequest {
            changes: vec![ChangedRange {
                rel_path: "a.rs".into(),
                old_line_start: 1,
                old_line_end: 1,
                new_line_start: 1,
                new_line_end: 1,
                kind: DiffChangeKind::Modified,
            }],
            ..Default::default()
        },
    )?;
    assert_eq!(report.cochange_related, a);
    assert!(report.obligations.is_empty());
    Ok(())
}
#[test]
fn notes() -> Result {
    let r = Repo::new()?;
    for (name, s) in [
        (
            "src/b/sub/mod.rs",
            "use crate::dst::run;\npub fn one(){run();}",
        ),
        (
            "src/billing/mod.rs",
            "use crate::dst::run;\npub fn two(){run();}",
        ),
        ("src/dst/mod.rs", "pub fn run(){}"),
        ("src/a.rs", "fn alpha(){}"),
    ] {
        let p = r.root().join(name);
        fs::create_dir_all(p.parent().ok_or("parent")?)?;
        fs::write(p, s)?;
    }
    let g = r.open(&r.root())?;
    let v = ContextView::Store(&g);
    let rules = ArchRuleSet {
        forbidden_deps: vec![ForbiddenDepRule {
            from_module: "src/b/".into(),
            to_module: "src/dst".into(),
            reason: "layer".into(),
        }],
        ..Default::default()
    };
    assert_eq!(check_arch_rules(v, None, &rules)?.new_forbidden_deps, 1);
    for (p, c) in [("./src/a.rs", "src/a.rs"), ("src/a.rs", "./src/a.rs")] {
        let profile = TestCostProfile {
            entries: vec![TestCostEntry {
                rel_path: "tests/check.rs".into(),
                covered_paths: vec![c.into()],
                ..Default::default()
            }],
        };
        assert_eq!(
            select_minimal_tests(v, &[], &[p.into()], Some(&profile), 1)?
                .selected_tests
                .len(),
            1
        );
    }
    Ok(())
}
#[test]
fn noise() -> Result {
    let r = Repo::new()?;
    r.history(&["a.rs", "ok.md", "gone.md", "hot.rs", "Cargo.lock"], 3)?;
    r.history(&["hot.rs"], 10)?;
    r.history(&["a.rs", "rare.md"], 2)?;
    let mut huge = vec!["a.rs".to_string(), "giant.md".into()];
    huge.extend((0..149).map(|i| format!("target/{i}.rs")));
    r.history(&huge.iter().map(String::as_str).collect::<Vec<_>>(), 3)?;
    fs::remove_file(r.root().join("gone.md"))?;
    let g = r.open(&r.root())?;
    let a = peers(&g)?;
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!(a[0].peer_path, "ok.md");
    assert_eq!(a[0].weight, 0.4366);
    Ok(())
}
fn stamp(g: &RustGraph) -> Result<i64> {
    Ok(Connection::open(g.db_path())?.query_row(
        "SELECT max(updated_at_ms) FROM cg_cochange",
        [],
        |r| r.get(0),
    )?)
}
#[test]
fn cache() -> Result {
    let r = Repo::new()?;
    assert!(peers(&r.open(&r.root())?)?.is_empty());
    r.history(&["sub/a.rs", "sub/x.md", "other.md"], 4)?;
    let sub = r.root().join("sub");
    let g = r.open(&sub)?;
    let a = peers(&g)?;
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].peer_path, "x.md");
    let t = stamp(&g)?;
    assert_eq!(stamp(&r.open(&sub)?)?, t);
    fs::write(
        r.root().join(".git/shallow"),
        format!("{}\n", git(&sub, &["rev-parse", "HEAD~2"])?),
    )?;
    let g = r.open(&sub)?;
    assert_ne!(stamp(&g)?, t);
    assert_eq!(peers(&g)?[0].co_commits, 3);
    Ok(())
}
#[test]
fn offline() -> Result {
    let r = Repo::new()?;
    r.history(&["a.rs", "x.md"], 3)?;
    let id = VerifiedProjectIdentity::bind(r.root())?;
    let db = r.open(&r.root())?.db_path().to_owned();
    for sql in [
        "UPDATE cg_meta SET value='0' WHERE key='cochange_complete'",
        "DROP TABLE cg_cochange; DELETE FROM cg_meta WHERE key GLOB 'cochange_*'",
    ] {
        Connection::open(&db)?.execute_batch(sql)?;
        let sig = || -> Result<_> {
            let m = fs::metadata(&db)?;
            Ok((m.modified()?, m.len()))
        };
        let before = sig()?;
        let g = RustGraph::open_readonly_offline(&r.hub(), &id)?.ok_or("graph")?;
        assert!(peers(&g)?.is_empty());
        drop(g);
        assert_eq!(sig()?, before);
    }
    let (g, report) = RustGraph::open_or_sync(&r.hub(), &id)?;
    assert_eq!(report.indexed_files, 0);
    assert_eq!(peers(&g)?.len(), 1);
    Ok(())
}
#[test]
fn overlay() -> Result {
    let r = Repo::new()?;
    r.history(&["a.rs", "other.rs", "x.md"], 3)?;
    let mut base = r.open(&r.root())?;
    let wt = r.0.join("wt");
    git(
        &r.root(),
        &["worktree", "add", "--detach", wt.to_str().ok_or("path")?],
    )?;
    let g = r.open(&wt)?;
    assert_eq!(peers(&g)?.len(), 2);
    fs::remove_file(wt.join("other.rs"))?;
    let g = r.open(&wt)?;
    assert_eq!(peers(&g)?.len(), 1);
    assert_eq!(peers(&base)?.len(), 2);
    let pool = resident::ResidentGraphPool::new(16 * 1024 * 1024);
    assert!(pool.load_or_refresh(&g)?.is_some());
    assert!(pool.try_get(&g)?.is_some());
    let c = Connection::open(g.db_path())?;
    c.execute_batch("UPDATE cg_meta SET value='0' WHERE key GLOB 'cochange_complete:*'")?;
    assert!(pool.try_get(&g)?.is_none());
    assert!(peers(&g)?.is_empty());
    c.execute_batch("DELETE FROM cg_meta WHERE key GLOB 'cochange_version:*'")?;
    assert_eq!(peers(&g)?.len(), 1);
    assert_eq!(base.prune_worktrees(&Default::default())?, 1);
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM cg_cochange WHERE worktree_id<>''",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    assert_eq!(peers(&base)?.len(), 2);
    Ok(())
}

#[cfg(unix)]
#[test]
fn failed_log_is_cached_until_head_changes() -> Result {
    use std::os::unix::fs::PermissionsExt;
    if let Some(root) = std::env::var_os("P2A_CHILD_ROOT") {
        let root = PathBuf::from(root);
        let id = VerifiedProjectIdentity::bind(&root)?;
        let (g, _) = RustGraph::open_or_sync(&root.join("../hub").canonicalize()?, &id)?;
        assert!(peers(&g)?.is_empty());
        return Ok(());
    }
    let r = Repo::new()?;
    r.history(&["a.rs", "x.md"], 3)?;
    let g = r.open(&r.root())?;
    assert_eq!(peers(&g)?.len(), 1);
    r.history(&["a.rs", "x.md"], 1)?;
    let shim = r.0.join("git");
    fs::write(
        &shim,
        r#"#!/bin/sh
if [ "$3" = log ]; then
  printf 'partial'
  exit 1
fi
PATH="$P2A_ORIGINAL_PATH" exec git "$@"
"#,
    )?;
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o700))?;
    let path = std::env::var_os("PATH").ok_or("PATH")?;
    let paths = std::iter::once(r.0.clone()).chain(std::env::split_paths(&path));
    assert!(
        Command::new(std::env::current_exe()?)
            .args(["--exact", "failed_log_is_cached_until_head_changes"])
            .env("PATH", std::env::join_paths(paths)?)
            .env("P2A_ORIGINAL_PATH", path)
            .env("P2A_CHILD_ROOT", r.root())
            .status()?
            .success()
    );
    let c = Connection::open(g.db_path())?;
    assert_eq!(
        c.query_row(
            "SELECT value FROM cg_meta WHERE key='cochange_complete'",
            [],
            |row| row.get::<_, String>(0)
        )?,
        "0"
    );
    assert_eq!(
        c.query_row("SELECT count(*) FROM cg_cochange", [], |row| row
            .get::<_, i64>(0))?,
        0
    );
    assert!(peers(&r.open(&r.root())?)?.is_empty());
    r.history(&["a.rs", "x.md"], 1)?;
    assert_eq!(peers(&r.open(&r.root())?)?[0].co_commits, 5);
    Ok(())
}

#[test]
fn r2_test_select_normalizes_obligations_and_profile_paths() -> Result {
    let r = Repo::new()?;
    let root = r.root();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("tests"))?;
    fs::write(root.join("src/a.rs"), "pub fn alpha(){}")?;
    fs::write(root.join("tests/check.rs"), "fn test_alpha(){alpha();}")?;
    let g = r.open(&root)?;
    let obligations = [ChangeObligation {
        id: "critical-a".into(),
        kind: ObligationKind::CallerUpdate,
        priority: "critical".into(),
        source_path: "./src/a.rs".into(),
        source_symbol: "alpha".into(),
        target_path: "./src/b.rs".into(),
        target_symbol: None,
        line: 1,
        reason: "caller".into(),
        satisfied: false,
        contract_key: None,
    }];
    let profile = TestCostProfile {
        entries: vec![
            TestCostEntry {
                rel_path: "./tests/check.rs".into(),
                test_symbol: Some("test_alpha".into()),
                avg_duration_ms: 37,
                covered_paths: vec!["./src/b.rs".into(), "./src/c.rs".into(), "./".into()],
                ..Default::default()
            },
            TestCostEntry {
                rel_path: "./".into(),
                covered_paths: vec!["./src/a.rs".into()],
                ..Default::default()
            },
        ],
    };
    let plan = select_minimal_tests(
        ContextView::Store(&g),
        &obligations,
        &["./".into(), "./src/c.rs".into()],
        Some(&profile),
        5,
    )?;
    assert_eq!(plan.mode, "targeted", "{plan:?}");
    assert_eq!(plan.covered_obligation_ids, ["critical-a"]);
    assert!(plan.uncovered_obligation_ids.is_empty());
    assert!(!plan.modules.iter().any(|p| p == "."));
    assert_eq!(plan.selected_tests.len(), 1);
    let test = &plan.selected_tests[0];
    assert_eq!(test.rel_path, "tests/check.rs");
    assert_eq!(test.evidence_reason, "direct_call");
    assert_eq!(test.estimated_ms, 37);
    Ok(())
}

#[test]
fn r2_cochange_sha256_and_no_show_signature() -> Result {
    let sha = Repo::new()?;
    git(&sha.root(), &["init", "--object-format=sha256"])?;
    sha.history(&["a.rs", "x.md"], 4)?;
    let sha_hits = peers(&sha.open(&sha.root())?)?;
    let signed = Repo::new()?;
    signed.history(&["a.rs", "x.md"], 3)?;
    let root = signed.root();
    let raw = git(&root, &["cat-file", "commit", "HEAD"])?;
    let raw = raw.replacen(
        "\n\n",
        "\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n ZmFrZQ==\n -----END PGP SIGNATURE-----\n\n",
        1,
    );
    fs::write(root.join(".git/fixture-commit"), format!("{raw}\n"))?;
    let oid = git(
        &root,
        &["hash-object", "-t", "commit", "-w", ".git/fixture-commit"],
    )?;
    git(&root, &["update-ref", "HEAD", &oid])?;
    signed.history(&["a.rs", "x.md"], 1)?;
    git(&root, &["config", "log.showSignature", "true"])?;
    let marker = root.join(".git/verifier-called");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let verifier = root.join(".git/fixture-gpg");
        fs::write(
            &verifier,
            "#!/bin/sh\ntouch .git/verifier-called\necho 'fixture signature' >&2\necho 'second line' >&2\nexit 1\n",
        )?;
        fs::set_permissions(&verifier, fs::Permissions::from_mode(0o700))?;
        git(
            &root,
            &["config", "gpg.program", verifier.to_str().ok_or("path")?],
        )?;
        git(&root, &["log", "--format=%H"])?;
        assert!(marker.exists());
        fs::remove_file(&marker)?;
    }
    let signed_hits = peers(&signed.open(&root)?)?;
    let counts = |hits: &[CoChangeHit]| hits.iter().map(|h| h.co_commits).collect::<Vec<_>>();
    assert_eq!(
        (counts(&sha_hits), counts(&signed_hits), marker.exists()),
        (vec![4], vec![4], false)
    );
    Ok(())
}
