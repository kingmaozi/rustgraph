//! R30: a linked overlay whose sync stayed incomplete (unreadable oversized
//! file) still publishes a hook summary. Hook reads must reuse that row via a
//! derived credential bound to the current base generation and the row's
//! `computed_at_ms`, while `stale` stays true and `wt_base_sync_gen` remains
//! absent (never forged). Any mismatch falls back to the live skeleton.

use super::*;
use rusqlite::OptionalExtension;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use t3_core::VerifiedProjectIdentity;

struct Fx {
    base: PathBuf,
    repo: PathBuf,
    wt: PathBuf,
    hub: PathBuf,
}

impl Fx {
    fn new() -> T3Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        // Claim the directory exclusively instead of recursively removing a
        // pre-existing path: a stale or planted entry must never be deleted.
        let mut created = None;
        for _ in 0..1024 {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = std::env::temp_dir().join(format!(
                "t3-rustgraph-r30summary-{}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    created = Some(candidate);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        let base = created.ok_or_else(|| {
            t3_core::T3Error::Other("could not allocate a unique temp dir".to_owned())
        })?;
        let repo = base.join("repo");
        let wt = base.join("wt");
        let hub = base.join("hub");
        fs::create_dir_all(&repo)?;
        fs::create_dir_all(&hub)?;
        Ok(Self {
            base,
            repo,
            wt,
            hub,
        })
    }

    fn git(&self, args: &[&str]) -> T3Result<()> {
        let status = Command::new("git")
            .current_dir(&self.repo)
            .args([
                "-c",
                "user.name=r30",
                "-c",
                "user.email=r30@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()?;
        assert!(status.success(), "git {args:?} failed");
        Ok(())
    }

    fn write_at(root: &Path, rel: &str, content: &str) -> T3Result<()> {
        let full = root.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(full, content)?;
        Ok(())
    }

    fn sync_wt(&self) -> T3Result<RustGraph> {
        let identity = VerifiedProjectIdentity::bind(&self.wt)?;
        let (graph, _) = RustGraph::open_or_sync(&self.hub, &identity)?;
        Ok(graph)
    }

    fn open_ro(&self) -> T3Result<RustGraph> {
        let identity = VerifiedProjectIdentity::bind(&self.wt)?;
        RustGraph::open_readonly_offline(&self.hub, &identity)?
            .ok_or_else(|| t3_core::T3Error::Other("missing readonly db".to_owned()))
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn meta(conn: &Connection, key: &str) -> T3Result<Option<String>> {
    conn.query_row("SELECT value FROM cg_meta WHERE key=?1", [key], |r| {
        r.get(0)
    })
    .optional()
    .map_err(sqlite_err)
}

fn raw_conn(path: &Path) -> T3Result<Connection> {
    Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(sqlite_err)
}

type SkelFields = (u32, u32, u32, usize, Vec<ModuleSummary>, Vec<String>);

fn fields(s: &ProjectSkeleton) -> SkelFields {
    (
        s.total_files,
        s.total_symbols,
        s.total_edges,
        s.cycle_count,
        s.top_modules.clone(),
        s.hub_symbols.clone(),
    )
}

fn assert_cached_none(fx: &Fx, slot: &str, why: &str) -> T3Result<()> {
    let ro = fx.open_ro()?;
    assert!(
        cached_skeleton(&ro.conn, slot)?.is_none(),
        "{why}: must fall back to live"
    );
    let live = live_skeleton(&ro.conn, slot, true, true, 24, 24)?;
    assert_eq!(live.total_files, 3, "{why}: live content must stay intact");
    assert_eq!(
        live.total_symbols, 5,
        "{why}: live content must stay intact"
    );
    Ok(())
}

fn assert_cached_hit(fx: &Fx, slot: &str, why: &str) -> T3Result<()> {
    let ro = fx.open_ro()?;
    assert_eq!(ro.storage_wt(), slot, "{why}");
    let cached = cached_skeleton(&ro.conn, slot)?
        .ok_or_else(|| t3_core::T3Error::Other("expected cached skeleton hit".to_owned()))?;
    let live = live_skeleton(&ro.conn, slot, true, true, 24, 24)?;
    assert_eq!(fields(&cached), fields(&live), "{why}: cached != live");
    let hooked = ro.project_skeleton(24, 24)?;
    assert_eq!(fields(&hooked), fields(&live), "{why}: hook != live");
    Ok(())
}

#[test]
fn r30_linked_incomplete_summary_cached_while_stale() -> Result<(), Box<dyn std::error::Error>> {
    let fx = Fx::new()?;
    fx.git(&["init", "-q"])?;
    Fx::write_at(
        &fx.repo,
        "base.rs",
        "pub fn base_leaf() {}\npub fn base_entry() { base_leaf(); }\n",
    )?;
    // Readable in base, so the overlay inherits it; the linked copy below
    // grows past the limit, which is what makes the overlay sync incomplete.
    Fx::write_at(&fx.repo, "big.rs", "pub fn big_leaf() {}\n")?;
    Fx::write_at(&fx.repo, "big2.rs", "pub fn big2_leaf() {}\n")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "base"])?;
    let wt_str = fx
        .wt
        .to_str()
        .ok_or_else(|| t3_core::T3Error::Other("non-utf8 wt path".to_owned()))?;
    fx.git(&["worktree", "add", "--detach", "-q", wt_str])?;

    Fx::write_at(
        &fx.wt,
        "valid.rs",
        "pub fn valid_leaf() {}\npub fn valid_entry() { valid_leaf(); base_leaf(); }\n",
    )?;
    let mut oversize = String::new();
    while oversize.len() <= 512 * 1024 {
        oversize.push_str("// r30 oversize padding padding padding padding padding\n");
    }
    oversize.push_str("pub fn oversize_leaf() {}\n");
    Fx::write_at(&fx.wt, "big.rs", &oversize)?;

    let db_path = {
        let graph = fx.sync_wt()?;
        let path = graph.db_path().to_path_buf();
        drop(graph);
        path
    };

    let (slot, computed_at, base_gen) = {
        let raw = raw_conn(&db_path)?;
        let overlays: i64 = raw.query_row(
            "SELECT COUNT(*) FROM cg_hook_summary WHERE worktree_id<>''",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(overlays, 1, "exactly one linked summary");
        let slot: String = raw.query_row(
            "SELECT worktree_id FROM cg_hook_summary WHERE worktree_id<>'' LIMIT 1",
            [],
            |r| r.get(0),
        )?;
        let computed_at: i64 = raw.query_row(
            "SELECT computed_at_ms FROM cg_hook_summary WHERE worktree_id=?1",
            [&slot],
            |r| r.get(0),
        )?;
        let base_gen = meta(&raw, "base_sync_gen")?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                t3_core::T3Error::Other("base generation must be published".to_owned())
            })?;
        assert!(
            meta(&raw, &format!("wt_base_sync_gen:{slot}"))?.is_none(),
            "incomplete sync must leave wt_base_sync_gen absent"
        );
        assert_eq!(
            meta(&raw, &format!("hook_summary_gen:{slot}"))?,
            Some(format!("{base_gen}:{computed_at}")),
            "incomplete publish must store the derived credential"
        );
        (slot, computed_at, base_gen)
    };
    let seen_key = format!("wt_base_sync_gen:{slot}");
    let cred_key = format!("hook_summary_gen:{slot}");

    // Read-only hook: stale stays true, cached content equals live, zero writes.
    let bytes_before = fs::read(&db_path)?;
    let mtime_before = fs::metadata(&db_path)?.modified()?;
    {
        let ro = fx.open_ro()?;
        assert!(
            ro.status()?.stale,
            "stale must stay true while wt_base_sync_gen is absent"
        );
        assert_cached_hit(&fx, &slot, "incomplete linked summary")?;
        assert_eq!(ro.project_skeleton(24, 24)?.total_files, 3);
        assert_eq!(ro.project_skeleton(24, 24)?.total_symbols, 5);
        assert!(
            ro.search("valid_entry", None, None, 10)?
                .iter()
                .any(|hit| hit.rel_path == "valid.rs")
        );
        assert!(ro.search("oversize_leaf", None, None, 10)?.is_empty());
    }
    assert_eq!(fs::read(&db_path)?, bytes_before, "RO hook must not write");
    assert_eq!(
        fs::metadata(&db_path)?.modified()?,
        mtime_before,
        "RO hook must not write"
    );

    // Base generation moves on: credential no longer matches, live fallback.
    {
        let raw = raw_conn(&db_path)?;
        raw.execute(
            "INSERT OR REPLACE INTO cg_meta(key,value) VALUES('base_sync_gen','999999999')",
            [],
        )?;
    }
    assert_cached_none(&fx, &slot, "base generation moved")?;
    {
        let raw = raw_conn(&db_path)?;
        raw.execute(
            "INSERT OR REPLACE INTO cg_meta(key,value) VALUES('base_sync_gen',?1)",
            [&base_gen],
        )?;
    }
    assert_cached_hit(&fx, &slot, "base generation restored")?;

    // Seen present but mismatched must never reuse the derived credential.
    {
        let raw = raw_conn(&db_path)?;
        raw.execute(
            "INSERT OR REPLACE INTO cg_meta(key,value) VALUES(?1,'424242424')",
            [&seen_key],
        )?;
    }
    assert_cached_none(&fx, &slot, "present-but-mismatched seen")?;
    {
        let raw = raw_conn(&db_path)?;
        raw.execute("DELETE FROM cg_meta WHERE key=?1", [&seen_key])?;
    }
    assert_cached_hit(&fx, &slot, "seen removed again")?;

    // Row timestamp moves: the credential no longer matches this row, so the
    // read falls back to live; restoring it makes the credential match again.
    {
        let raw = raw_conn(&db_path)?;
        raw.execute(
            "UPDATE cg_hook_summary SET computed_at_ms=?1 WHERE worktree_id=?2",
            params![computed_at + 1, &slot],
        )?;
    }
    assert_cached_none(&fx, &slot, "computed_at_ms moved")?;
    {
        let raw = raw_conn(&db_path)?;
        raw.execute(
            "UPDATE cg_hook_summary SET computed_at_ms=?1 WHERE worktree_id=?2",
            params![computed_at, &slot],
        )?;
    }
    assert_cached_hit(&fx, &slot, "computed_at_ms restored")?;

    // Corrupt credential, then summary deletion: both fall back to live.
    {
        let raw = raw_conn(&db_path)?;
        raw.execute("UPDATE cg_meta SET value='bogus' WHERE key=?1", [&cred_key])?;
    }
    assert_cached_none(&fx, &slot, "corrupt credential")?;
    {
        let raw = raw_conn(&db_path)?;
        raw.execute("DELETE FROM cg_hook_summary WHERE worktree_id=?1", [&slot])?;
    }
    assert_cached_none(&fx, &slot, "summary deleted")?;

    // Retry while still incomplete republishes summary plus fresh credential.
    // A second inherited file (big2.rs, still readable above) grows past the
    // limit in the overlay, so this sync is incomplete in its own right.
    Fx::write_at(&fx.wt, "big2.rs", &oversize)?;
    drop(fx.sync_wt()?);
    {
        let raw = raw_conn(&db_path)?;
        let fresh_at: i64 = raw.query_row(
            "SELECT computed_at_ms FROM cg_hook_summary WHERE worktree_id=?1",
            [&slot],
            |r| r.get(0),
        )?;
        assert!(meta(&raw, &seen_key)?.is_none(), "seen stays absent");
        assert_eq!(
            meta(&raw, &cred_key)?,
            Some(format!("{base_gen}:{fresh_at}")),
            "retry publish must rebind the credential"
        );
    }
    assert_cached_hit(&fx, &slot, "republished incomplete summary")?;
    assert!(fx.open_ro()?.status()?.stale, "still stale before recovery");

    // Recovery: inherited file back to its readable base revision, complete
    // sync sets seen, clears the credential, and the summary is served by
    // the original seen path again.
    Fx::write_at(&fx.wt, "big.rs", "pub fn big_leaf() {}\n")?;
    Fx::write_at(&fx.wt, "big2.rs", "pub fn big2_leaf() {}\n")?;
    drop(fx.sync_wt()?);
    {
        let raw = raw_conn(&db_path)?;
        assert_eq!(meta(&raw, &seen_key)?, Some(base_gen));
        assert!(
            meta(&raw, &cred_key)?.is_none(),
            "complete publish must clear the derived credential"
        );
    }
    let ro = fx.open_ro()?;
    assert!(!ro.status()?.stale, "complete recovery clears stale");
    assert_cached_hit(&fx, &slot, "recovered complete summary")?;
    assert_eq!(ro.project_skeleton(24, 24)?.total_files, 4);
    assert_eq!(ro.project_skeleton(24, 24)?.total_symbols, 6);
    assert!(
        ro.search("big_leaf", None, None, 10)?
            .iter()
            .any(|hit| hit.rel_path == "big.rs")
    );
    assert!(
        ro.search("big2_leaf", None, None, 10)?
            .iter()
            .any(|hit| hit.rel_path == "big2.rs")
    );
    assert!(
        ro.search("valid_entry", None, None, 10)?
            .iter()
            .any(|hit| hit.rel_path == "valid.rs")
    );
    assert!(ro.search("oversize_leaf", None, None, 10)?.is_empty());
    Ok(())
}
