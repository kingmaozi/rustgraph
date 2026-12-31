use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::{
    CodeGraph,
    context::*,
    resident::{MemoryBudget, ResidentGraphPool},
};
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
            "r13-resident-{}-{}",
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
                "user.email=fixture",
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
fn compare(g: &CodeGraph, deps: bool) -> Result {
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let size = s.managed_bytes();
    assert_eq!(
        g.build_resident_snapshot(&MemoryBudget::new(size))?
            .ok_or("exact")?
            .managed_bytes(),
        size
    );
    for n in [1, size - 1] {
        let budget = MemoryBudget::new(n);
        assert!(g.build_resident_snapshot(&budget)?.is_none());
        assert_eq!(budget.used_bytes(), 0);
    }
    if deps {
        assert_eq!(s.status(), g.status()?);
        assert_eq!(s.detect_cycles(), g.detect_cycles()?);
        assert_eq!(s.bloat_signals(), g.bloat_signals()?);
        for (m, h) in [(0, 0), (1, 1), (12, 12), (24, 24), (30, 25), (99, 500)] {
            assert_eq!(s.project_skeleton(m, h), g.project_skeleton(m, h)?);
        }
    }
    for q in ["needle", "entry"] {
        assert_eq!(s.search(q, None, None, 20), g.search(q, None, None, 20)?);
        assert_eq!(s.callers(q, 2, 50), g.callers(q, 2, 50)?);
        assert_eq!(s.callees(q, 2, 50), g.callees(q, 2, 50)?);
        assert_eq!(s.impact(q, 2), g.impact(q, 2)?);
    }
    let a = ContextView::Store(g);
    let b = ContextView::Resident(&s);
    let req = ContextRequestV3 {
        symbols: vec!["needle".into()],
        ..Default::default()
    };
    let review = ReviewBriefRequest {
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
    macro_rules! same {
        ($f:ident, $($arg:expr),*) => {
            assert_eq!(
                serde_json::to_value($f(a, $($arg),*)?)?,
                serde_json::to_value($f(b, $($arg),*)?)?,
                stringify!($f)
            )
        };
    }
    same!(context_pack_v3, &req);
    same!(architecture_slice, &ArchitectureRequest::default());
    same!(review_brief, None, &review);
    same!(select_minimal_tests, &[], &["a.rs".into()], None, 10);
    Ok(())
}
#[test]
fn missing_deps() -> Result {
    let f = Fixture::new()?;
    let db = Connection::open(f.sync()?.db_path())?;
    db.execute_batch("DROP TABLE cg_module_deps")?;
    compare(&f.ro(&Identity::bind(&f.root)?)?, false)
}
#[test]
fn incremental_ties_and_legacy() -> Result {
    let f = Fixture::new()?;
    for (a, b) in [("one", "two"), ("two", "one")] {
        fs::create_dir(f.root.join(a))?;
        fs::write(
            f.root.join(format!("{a}/index.ts")),
            format!("import {{ {b} }} from '../{b}/index';\nexport function {a}() {{ {b}(); }}"),
        )?;
    }
    for i in 0..30 {
        let mut body = format!(
            "pub fn long_{i}(a:i32,b:i32,c:i32,d:i32,e:i32,f:i32,g:i32){{\n{} }}\n",
            "let _x=a+b;\n".repeat(600)
        );
        for j in 0..22 {
            body += &format!(
                "pub fn part_{i}_{j}(){{\n{} }}\n",
                format!("let _value={j};\n").repeat(10)
            );
        }
        fs::write(f.root.join(format!("p{i:02}.rs")), body)?;
    }
    fs::write(
        f.root.join("tests_units.rs"),
        "pub fn test_entry(){ needle(); }",
    )?;
    fs::write(f.root.join("gone.rs"), "pub fn gone(){}")?;
    fs::write(
        f.root.join("a.rs"),
        "pub fn needle(){original();}\npub fn original(){}",
    )?;
    let id = f.linked()?;
    drop(f.sync()?);
    let edit = |root: &std::path::Path, p: &str| -> Result {
        let path = root.join(p);
        fs::write(&path, fs::read_to_string(&path)? + "// edited")?;
        Ok(())
    };
    edit(&f.root, "p01.rs")?;
    let g = f.sync()?;
    let b = g.bloat_signals()?;
    assert_eq!(
        (
            b.oversized_files.len(),
            b.oversized_functions.len(),
            b.high_param_functions.len(),
            b.duplicate_wheels.len(),
            b.module_cycles.len()
        ),
        (25, 25, 25, 20, 1)
    );
    compare(&g, true)?;
    drop(g);
    fs::remove_file(f.wt.join("gone.rs"))?;
    fs::write(
        f.wt.join("a.rs"),
        "pub fn needle(){renamed();}\npub fn renamed(){}",
    )?;
    edit(&f.wt, "p02.rs")?;
    drop(CodeGraph::open_or_sync(&f.hub, &id)?);
    edit(&f.wt, "p00.rs")?;
    let g = CodeGraph::open_or_sync(&f.hub, &id)?.0;
    let status = g.status()?;
    assert!(status.is_linked_worktree && status.symbol_count > 384);
    assert!(g.search("gone", None, None, 10)?.is_empty());
    assert!(g.search("original", None, None, 10)?.is_empty());
    assert_eq!(g.search("renamed", None, None, 10)?.len(), 1);
    compare(&g, true)?;
    let db = Connection::open(g.db_path())?;
    drop(g);
    for sql in [
        "DROP TABLE cg_arch_slice; DROP TABLE cg_hook_summary; UPDATE cg_pagerank SET rank=0.125,fan_in=1",
        "ALTER TABLE cg_pagerank DROP COLUMN fan_in",
        "DROP TABLE cg_pagerank",
        "DELETE FROM cg_module_deps",
        "DROP TABLE cg_module_deps",
    ] {
        db.execute_batch(sql)?;
        for view in [&id, &Identity::bind(&f.root)?] {
            compare(&f.ro(view)?, sql != "DROP TABLE cg_module_deps")?;
        }
    }
    Ok(())
}
#[test]
fn pool_lru() -> Result {
    let fixtures = [Fixture::new()?, Fixture::new()?, Fixture::new()?];
    let graphs = fixtures
        .iter()
        .map(Fixture::sync)
        .collect::<Result<Vec<_>>>()?;
    let n = graphs[0]
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?
        .managed_bytes();
    let pool = ResidentGraphPool::new(n * 2 + 256);
    for i in [0, 1, 0, 2] {
        drop(pool.load_or_refresh(&graphs[i])?.ok_or("pool")?);
    }
    assert_eq!(pool.stats().evictions, 1);
    assert!(pool.get_snapshot(&graphs[1].resident_key()).is_none());
    assert!(pool.get_snapshot(&graphs[0].resident_key()).is_some());
    Ok(())
}
// Independent oracle from the pre-CSR implementation, including the scan order.
fn verify_rank(db: &Connection, wt: &str) -> Result {
    use std::collections::HashMap;
    let ids = db
        .prepare(
            "SELECT id FROM cg_symbols WHERE worktree_id=?1 OR (worktree_id=''
         AND rel_path NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?1))
         ORDER BY id",
        )?
        .query_map([wt], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut index: HashMap<_, _> = ids.iter().cloned().zip(0u32..).collect();
    if !wt.is_empty() {
        let (base,live):(String,String)=db.query_row(
            "SELECT b.id,s.id FROM cg_symbols b JOIN cg_symbols s
             ON b.qualified_name=s.qualified_name WHERE b.worktree_id='' AND s.worktree_id=?1 AND b.name='needle'",
             [wt],|r|Ok((r.get(0)?,r.get(1)?))
        )?;
        index.insert(base, index[&live]);
    }
    let mut links = vec![Vec::new(); ids.len()];
    let mut fan = vec![0u32; ids.len()];
    let sql = if wt.is_empty() {
        "SELECT src_symbol_id,dst_symbol_id,edge_kind FROM cg_edges NOT INDEXED WHERE dst_symbol_id IS NOT NULL AND worktree_id=?1"
    } else {
        "SELECT src_symbol_id,dst_symbol_id,edge_kind FROM cg_edges WHERE dst_symbol_id IS NOT NULL AND (worktree_id=?1 OR (worktree_id='' AND src_rel_path NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?1 UNION SELECT src_rel_path FROM cg_edges WHERE worktree_id=?1)))"
    };
    let (mut xor, mut sum, mut count) = (0u64, 0u64, 0u64);
    for row in db.prepare(sql)?.query_map([wt], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (src, dst, kind) = row?;
        let target = index.get(&dst).copied();
        let hash = [&src, &dst, &kind]
            .iter()
            .fold(FNV_OFFSET, |h, s| feed(h, s.as_bytes()));
        let h = splitmix64(feed(hash, &target.unwrap_or(u32::MAX).to_le_bytes()));
        xor ^= h;
        sum = sum.wrapping_add(h);
        count += 1;
        if let Some(d) = target {
            fan[d as usize] += 1;
            if kind != "imports"
                && let Some(&s) = index.get(&src)
            {
                links[s as usize].push(d);
            }
        }
    }
    assert!(links.iter().any(Vec::is_empty));
    assert!(
        links
            .iter()
            .enumerate()
            .any(|(i, v)| v.contains(&(i as u32)))
    );
    assert!(
        links
            .iter()
            .any(|v| v.iter().enumerate().any(|(i, x)| v[..i].contains(x)))
    );
    let nodes = ids.iter().fold(FNV_OFFSET, |h, id| feed(h, id.as_bytes()));
    let key = if wt.is_empty() {
        "pagerank_graph_hash".to_owned()
    } else {
        format!("pagerank_graph_hash:{wt}")
    };
    assert_eq!(
        db.query_row("SELECT value FROM cg_meta WHERE key=?1", [key], |r| r
            .get::<_, String>(0))?,
        format!(
            "{:016x}{:016x}",
            xor ^ splitmix64(nodes),
            sum.wrapping_add(splitmix64(count))
        )
    );
    let ranks = pagerank(&links);
    let labels = communities(links);
    assert_eq!(
        ids.len() as u32,
        db.query_row(
            "SELECT count(*) FROM cg_pagerank WHERE worktree_id=?1",
            [wt],
            |r| r.get::<_, u32>(0)
        )?
    );
    for (i, id) in ids.iter().enumerate() {
        let (rank, label, n): (f64, i64, u32) = db.query_row(
            "SELECT rank,community_id,fan_in FROM cg_pagerank
             WHERE worktree_id=?1 AND symbol_id=?2",
            [wt, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(
            (rank.to_bits(), label, n),
            (
                ranks[i].to_bits(),
                i64::from_str_radix(&ids[labels[i] as usize][..15], 16)?,
                fan[i]
            )
        );
    }
    Ok(())
}
#[test]
fn rank_bits_and_graph_hash() -> Result {
    let f = Fixture::new()?;
    fs::write(
        f.root.join("entry.rs"),
        "pub fn entry(){entry();\nentry();\nneedle();\nneedle();}\npub fn dangling(){}\npub fn separate(){dangling();}",
    )?;
    let id = f.linked()?;
    let db = Connection::open(f.sync()?.db_path())?;
    // Extraction coalesces repeated calls. Insert a second self-edge
    // and invalidate the version so sync must recompute the whole graph.
    db.execute_batch("INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_symbol_id,dst_rel_path,edge_kind,line)
        SELECT worktree_id,src_symbol_id,src_rel_path,dst_name,dst_symbol_id,dst_rel_path,edge_kind,line+100
        FROM cg_edges WHERE src_symbol_id=dst_symbol_id;
        DELETE FROM cg_meta WHERE key='pagerank_version'")?;
    drop(f.sync()?);
    verify_rank(&db, "")?;
    fs::write(f.wt.join("a.rs"), "pub fn needle(){needle();}")?;
    drop(CodeGraph::open_or_sync(&f.hub, &id)?);
    let wt: String = db.query_row(
        "SELECT worktree_id FROM cg_pagerank WHERE worktree_id<>'' LIMIT 1",
        [],
        |r| r.get(0),
    )?;
    verify_rank(&db, &wt)
}
const FNV_OFFSET: u64 = 0xcbf29ce484222325;

fn feed(hash: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .copied()
        .chain([0xff])
        .fold(hash, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn pagerank(links: &[Vec<u32>]) -> Vec<f64> {
    let n = links.len();
    if n == 0 {
        return Vec::new();
    }
    let mut rank = vec![1.0 / n as f64; n];
    let mut next = vec![0.0; n];
    for _ in 0..30 {
        let dangling: f64 = links
            .iter()
            .zip(&rank)
            .filter(|(out, _)| out.is_empty())
            .map(|(_, r)| r)
            .sum();
        next.fill((0.15 + 0.85 * dangling) / n as f64);
        for (out, r) in links.iter().zip(&rank) {
            if !out.is_empty() {
                let share = 0.85 * r / out.len() as f64;
                for &dst in out {
                    next[dst as usize] += share;
                }
            }
        }
        let error: f64 = next.iter().zip(&rank).map(|(a, b)| (a - b).abs()).sum();
        std::mem::swap(&mut rank, &mut next);
        if error < 1e-6 {
            break;
        }
    }
    rank
}

fn communities(mut links: Vec<Vec<u32>>) -> Vec<u32> {
    let n = links.len();
    let degrees: Vec<_> = links.iter().map(Vec::len).collect();
    let mut labels: Vec<_> = (0u32..).take(n).collect();
    for (src, &degree) in degrees.iter().enumerate() {
        for j in 0..degree {
            let dst = links[src][j] as usize;
            links[dst].push(labels[src]);
        }
    }
    let mut votes = vec![0usize; n];
    for _ in 0..10 {
        let mut changed = false;
        for (i, neighbors) in links.iter().enumerate() {
            let mut winner = labels[i];
            let mut best = 0;
            for &neighbor in neighbors {
                let label = labels[neighbor as usize];
                let count = &mut votes[label as usize];
                *count += 1;
                if *count > best || (*count == best && label < winner) {
                    best = *count;
                    winner = label;
                }
            }
            for &neighbor in neighbors {
                votes[labels[neighbor as usize] as usize] = 0;
            }
            changed |= labels[i] != winner;
            labels[i] = winner;
        }
        if !changed {
            break;
        }
    }
    labels
}
