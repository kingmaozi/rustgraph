use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::{Connection, OpenFlags, params};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::CodeGraph;
use t3_rustgraph::context::{ContextRequestV2, ContextView, context_pack};
use t3_rustgraph::resident::{GraphSnapshot, MemoryBudget};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Fixture {
    root: PathBuf,
    hub: PathBuf,
    wts: Vec<PathBuf>,
}

impl Fixture {
    fn new(tag: &str) -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "l2-csr-rank-parity-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir)?;
        let f = Self {
            root: dir.join("repo"),
            hub: dir.join("hub"),
            wts: Vec::new(),
        };
        fs::create_dir_all(&f.root)?;
        Ok(f)
    }

    fn write(&self, rel: &str, content: &str) -> Result {
        write_rel(&self.root, rel, content)
    }

    fn git_init_commit(&self, msg: &str) -> Result {
        for args in [
            vec!["init", "-q"],
            vec!["add", "."],
            vec![
                "-c",
                "user.email=l2@example.invalid",
                "-c",
                "user.name=l2",
                "commit",
                "-qm",
                msg,
            ],
        ] {
            let st = Command::new("git")
                .current_dir(&self.root)
                .args(args)
                .status()?;
            assert!(st.success());
        }
        Ok(())
    }

    fn add_worktree(&mut self, name: &str) -> Result<(PathBuf, Identity)> {
        let wt = self.root.parent().ok_or("missing parent")?.join(name);
        let st = Command::new("git")
            .current_dir(&self.root)
            .args([
                "worktree",
                "add",
                "--detach",
                "-q",
                wt.to_str().ok_or("wt path")?,
            ])
            .status()?;
        assert!(st.success());
        let id = Identity::bind(&wt)?;
        self.wts.push(wt.clone());
        Ok((wt, id))
    }

    fn sync_base(&self) -> Result<CodeGraph> {
        Ok(CodeGraph::open_or_sync(&self.hub, &Identity::bind(&self.root)?)?.0)
    }

    fn sync_wt(&self, id: &Identity) -> Result<CodeGraph> {
        Ok(CodeGraph::open_or_sync(&self.hub, id)?.0)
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

fn write_rel(base: &Path, rel: &str, content: &str) -> Result {
    let path = base.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn storage_scope(g: &CodeGraph) -> Result<String> {
    let conn = Connection::open_with_flags(g.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(conn.query_row(
        "SELECT coalesce((SELECT slot FROM cg_worktrees WHERE worktree_id=?1),?1)",
        [g.status()?.worktree_id],
        |r| r.get(0),
    )?)
}

fn snapshot(g: &CodeGraph) -> Result<Arc<GraphSnapshot>> {
    Ok(g.build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("unexpected snapshot fallback")?)
}

fn compare_all_queries(g: &CodeGraph, targets: &[&str], check_scores: bool) -> Result {
    let s = snapshot(g)?;
    assert_eq!(s.status(), g.status()?);
    assert_eq!(s.project_skeleton(16, 16), g.project_skeleton(16, 16)?);
    assert_eq!(s.detect_cycles(), g.detect_cycles()?);
    assert_eq!(s.bloat_signals(), g.bloat_signals()?);

    for &q in targets {
        let mut s_hits = s.search(q, None, None, 30);
        let mut db_hits = g.search(q, None, None, 30)?;
        if check_scores {
            assert_eq!(s_hits.len(), db_hits.len(), "search len mismatch for {q}");
            s_hits.sort_by(|a, b| a.id.cmp(&b.id));
            db_hits.sort_by(|a, b| a.id.cmp(&b.id));
            for (sh, dh) in s_hits.iter().zip(&db_hits) {
                assert_eq!(sh.id, dh.id, "search id mismatch for {q}");
                if let (Some(ss), Some(ds)) = (sh.score, dh.score) {
                    assert!(
                        (ss - ds).abs() <= 1e-6,
                        "BM25 score mismatch for {q} id={}: csr={ss} sqlite={ds}",
                        sh.id
                    );
                } else {
                    assert_eq!(sh.score, dh.score, "score presence mismatch for {q}");
                }
            }
        } else {
            for h in &mut s_hits {
                h.score = None;
            }
            for h in &mut db_hits {
                h.score = None;
            }
            s_hits.sort_by(|a, b| a.id.cmp(&b.id));
            db_hits.sort_by(|a, b| a.id.cmp(&b.id));
            assert_eq!(s_hits, db_hits, "search mismatch for {q}");
        }

        let s_callers = s.callers(q, 3, 80);
        let db_callers = g.callers(q, 3, 80)?;
        assert_eq!(s_callers, db_callers, "callers mismatch for {q}");

        let s_callees = s.callees(q, 3, 80);
        let db_callees = g.callees(q, 3, 80)?;
        assert_eq!(s_callees, db_callees, "callees mismatch for {q}");

        let s_impact = s.impact(q, 3);
        let db_impact = g.impact(q, 3)?;
        assert_eq!(s_impact, db_impact, "impact mismatch for {q}");

        let req = ContextRequestV2 {
            query: Some(q.to_owned()),
            ..ContextRequestV2::default()
        };
        let cp_db = context_pack(ContextView::Store(g), &req)?;
        let cp_csr = context_pack(ContextView::Resident(&s), &req)?;
        assert_eq!(cp_csr, cp_db, "context_pack mismatch for {q}");
    }
    Ok(())
}

// Reference PageRank/community/fingerprint implementation mirroring the old SQL scope visibility.
const FNV_OFFSET: u64 = 0xcbf29ce484222325;

fn feed(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    (hash ^ 0xff).wrapping_mul(0x100000001b3)
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn ref_visible_sql(wt: &str, table: &str, edge: bool, has_shares: bool) -> String {
    let owned = format!("{table}.worktree_id=?1");
    if wt.is_empty() {
        return owned;
    }
    let (path, overrides) = if edge {
        (
            "src_rel_path",
            " UNION SELECT src_rel_path FROM cg_edges WHERE worktree_id=?1",
        )
    } else {
        ("rel_path", "")
    };
    if has_shares {
        let blocked = format!("SELECT rel_path FROM cg_files WHERE worktree_id=?1{overrides}");
        let shares = "SELECT source_wt,rel_path FROM cg_wt_shares WHERE worktree_id=?1";
        return format!(
            "({owned} OR ({table}.{path} NOT IN ({blocked}) AND (
                ({table}.worktree_id,{table}.{path}) IN ({shares}) OR
                ({table}.worktree_id='' AND {table}.{path} NOT IN (SELECT rel_path FROM cg_wt_shares WHERE worktree_id=?1)))))"
        );
    }
    format!(
        "({owned} OR ({table}.worktree_id='' AND {table}.{path} NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?1{overrides})))"
    )
}

fn ref_load_base_to_overlay(conn: &Connection, wt: &str) -> Result<HashMap<String, String>> {
    if wt.is_empty() {
        return Ok(HashMap::new());
    }
    let has_shares: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='cg_wt_shares')",
        [],
        |r| r.get(0),
    )?;
    let mut shared_sources = Vec::<String>::new();
    if has_shares {
        let mut q =
            conn.prepare("SELECT DISTINCT source_wt FROM cg_wt_shares WHERE worktree_id=?1")?;
        shared_sources = q
            .query_map([wt], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
    }
    let owned =
        "SELECT s.id,s.rel_path,s.qualified_name,s.kind,0,s.signature,s.line_start,s.worktree_id
        FROM cg_files f JOIN cg_symbols s ON s.worktree_id=f.worktree_id AND s.rel_path=f.rel_path
        WHERE f.worktree_id=?1 AND f.deleted=0 ORDER BY s.line_start,s.id";
    let base =
        "SELECT b.id,b.rel_path,b.qualified_name,b.kind,1,b.signature,b.line_start,b.worktree_id
        FROM cg_files f JOIN cg_symbols b ON b.worktree_id='' AND b.rel_path=f.rel_path
        WHERE f.worktree_id=?1 ORDER BY b.line_start,b.id";
    let shared = "WITH files AS (
            SELECT rel_path,worktree_id,deleted FROM cg_files WHERE worktree_id=?1
            UNION ALL SELECT rel_path,source_wt,0 FROM cg_wt_shares WHERE worktree_id=?1
        ), missing AS (
            SELECT f.rel_path,f.worktree_id FROM cg_files f
            WHERE f.worktree_id IN (SELECT source_wt FROM cg_wt_shares WHERE worktree_id=?1)
            AND f.deleted=0 AND NOT EXISTS (SELECT 1 FROM cg_wt_shares sh WHERE sh.worktree_id=?1
            AND sh.rel_path=f.rel_path AND sh.source_wt=f.worktree_id)
        ), candidates(rel_path,wt,original) AS (
            SELECT rel_path,worktree_id,0 FROM files WHERE deleted=0
            UNION SELECT rel_path,'',0 FROM missing WHERE rel_path NOT IN (SELECT rel_path FROM files)
            UNION SELECT rel_path,'',1 FROM files
            UNION SELECT rel_path,worktree_id,1 FROM missing)
        SELECT s.id,s.rel_path,s.qualified_name,s.kind,c.original,s.signature,s.line_start,s.worktree_id
        FROM candidates c JOIN cg_symbols s ON s.worktree_id=c.wt AND s.rel_path=c.rel_path
        ORDER BY c.original,s.line_start,s.id";
    let queries: &[&str] = if shared_sources.is_empty() {
        &[owned, base]
    } else {
        &[shared]
    };
    type Entry = (String, String, i64);
    let mut groups =
        HashMap::<(String, String, String), (Vec<Entry>, BTreeMap<String, Vec<Entry>>)>::new();
    for &sql in queries {
        let mut q = conn.prepare(sql)?;
        let mut rows = q.query([wt])?;
        while let Some(r) = rows.next()? {
            let key = (r.get(1)?, r.get(2)?, r.get(3)?);
            let sym = (r.get(0)?, r.get(5)?, r.get(6)?);
            let group = groups.entry(key).or_default();
            if r.get::<_, bool>(4)? {
                group.1.entry(r.get(7)?).or_default().push(sym);
            } else {
                group.0.push(sym);
            }
        }
    }
    let mut map = HashMap::new();
    for (live, old) in groups.into_values() {
        for originals in old.into_values() {
            let mut available = vec![true; live.len()];
            let mut matches = vec![None; originals.len()];
            for pass in 0..3 {
                let key = |sig: &str, line: i64| match pass {
                    0 => (sig.to_owned(), 0),
                    1 => (String::new(), line),
                    _ => (String::new(), 0),
                };
                let mut slots = HashMap::<_, Vec<usize>>::new();
                for (i, (_, sig, line)) in live.iter().enumerate().rev() {
                    if available[i] {
                        slots.entry(key(sig, *line)).or_default().push(i);
                    }
                }
                for (slot, (_, sig, line)) in matches.iter_mut().zip(&originals) {
                    if slot.is_none()
                        && let Some(i) = slots.get_mut(&key(sig, *line)).and_then(Vec::pop)
                    {
                        available[i] = false;
                        *slot = Some(i);
                    }
                }
                if !available.contains(&true) {
                    break;
                }
            }
            for ((id, _, _), slot) in originals.into_iter().zip(matches) {
                if let Some(i) = slot {
                    map.insert(id, live[i].0.clone());
                }
            }
        }
    }
    Ok(map)
}

fn ref_assert_pagerank_zero_diff(db_path: &Path, wt: &str) -> Result {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let has_shares: bool = !wt.is_empty()
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='cg_wt_shares')",
            [],
            |r| r.get(0),
        )?;
    let ids: Vec<String> = conn
        .prepare(&format!(
            "SELECT id FROM cg_symbols WHERE {} ORDER BY id",
            ref_visible_sql(wt, "cg_symbols", false, has_shares)
        ))?
        .query_map([wt], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let aliases = ref_load_base_to_overlay(&conn, wt)?;
    let mut index: HashMap<&str, u32> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i as u32))
        .collect();
    for (base, target) in &aliases {
        if let Some(&i) = index.get(target.as_str()) {
            index.insert(base.as_str(), i);
        }
    }
    let nodes = ids.iter().fold(FNV_OFFSET, |h, id| feed(h, id.as_bytes()));
    let (mut xor, mut sum, mut count) = (0u64, 0u64, 0u64);
    let mut fan_in = vec![0u32; ids.len()];
    let mut raw_edges = Vec::new();
    let mut q = conn.prepare(&format!(
        "SELECT src_symbol_id,dst_symbol_id,edge_kind FROM cg_edges NOT INDEXED
         WHERE dst_symbol_id IS NOT NULL AND {}",
        ref_visible_sql(wt, "cg_edges", true, has_shares)
    ))?;
    let mut rows = q.query([wt])?;
    while let Some(r) = rows.next()? {
        let src: String = r.get(0)?;
        let dst: String = r.get(1)?;
        let kind: String = r.get(2)?;
        let target = index.get(dst.as_str()).copied();
        let hash = [src.as_str(), dst.as_str(), kind.as_str()]
            .iter()
            .fold(FNV_OFFSET, |h, s| feed(h, s.as_bytes()));
        let h = splitmix64(feed(hash, &target.unwrap_or(u32::MAX).to_le_bytes()));
        xor ^= h;
        sum = sum.wrapping_add(h);
        count += 1;
        if let Some(d) = target {
            fan_in[d as usize] += 1;
            if kind != "imports"
                && let Some(&s) = index.get(src.as_str())
            {
                raw_edges.push((s, d));
            }
        }
    }
    let ref_fp = format!(
        "{:016x}{:016x}",
        xor ^ splitmix64(nodes),
        sum.wrapping_add(splitmix64(count))
    );
    let meta_key = if wt.is_empty() {
        "pagerank_graph_hash".to_owned()
    } else {
        format!("pagerank_graph_hash:{wt}")
    };
    let stored_fp: String =
        conn.query_row("SELECT value FROM cg_meta WHERE key=?1", [&meta_key], |r| {
            r.get(0)
        })?;
    assert_eq!(stored_fp, ref_fp, "fingerprint mismatch for wt={wt}");

    let n = ids.len();
    let adjacency = |pairs: &[(u32, u32)]| -> (Vec<u32>, Vec<u32>) {
        let mut offsets = vec![0u32; n + 1];
        for &(src, _) in pairs {
            offsets[src as usize] += 1;
        }
        let mut total = 0u32;
        for end in &mut offsets {
            total += *end;
            *end = total;
        }
        let mut targets = vec![0u32; total as usize];
        for &(src, dst) in pairs.iter().rev() {
            let cur = &mut offsets[src as usize];
            *cur -= 1;
            targets[*cur as usize] = dst;
        }
        (offsets, targets)
    };
    let (out_off, out_tgt) = adjacency(&raw_edges);
    let mut rank = vec![1.0 / n.max(1) as f64; n];
    let mut next = vec![0.0; n];
    let dangling_nodes: Vec<_> = (0..n).filter(|&i| out_off[i] == out_off[i + 1]).collect();
    if n > 0 {
        for _ in 0..30 {
            let dangling: f64 = dangling_nodes.iter().map(|&i| rank[i]).sum();
            next.fill((0.15 + 0.85 * dangling) / n as f64);
            for (i, w) in out_off.windows(2).enumerate() {
                let out = &out_tgt[w[0] as usize..w[1] as usize];
                if !out.is_empty() {
                    let share = 0.85 * rank[i] / out.len() as f64;
                    for &dst in out {
                        next[dst as usize] += share;
                    }
                }
            }
            let err: f64 = next.iter().zip(&rank).map(|(a, b)| (a - b).abs()).sum();
            std::mem::swap(&mut rank, &mut next);
            if err < 1e-6 {
                break;
            }
        }
    }
    let mut undir_pairs = Vec::with_capacity(out_tgt.len() * 2);
    for (src, w) in out_off.windows(2).enumerate() {
        for &dst in &out_tgt[w[0] as usize..w[1] as usize] {
            undir_pairs.push((src as u32, dst));
        }
    }
    let fwd_len = undir_pairs.len();
    for i in 0..fwd_len {
        let (s, d) = undir_pairs[i];
        undir_pairs.push((d, s));
    }
    let (u_off, u_tgt) = adjacency(&undir_pairs);
    let mut labels: Vec<u32> = (0..n as u32).collect();
    let mut votes = vec![0usize; n];
    for _ in 0..10 {
        let mut changed = false;
        for (i, w) in u_off.windows(2).enumerate() {
            let mut winner = labels[i];
            let mut best = 0;
            for &nb in &u_tgt[w[0] as usize..w[1] as usize] {
                let l = labels[nb as usize];
                votes[l as usize] += 1;
                if votes[l as usize] > best || (votes[l as usize] == best && l < winner) {
                    best = votes[l as usize];
                    winner = l;
                }
            }
            for &nb in &u_tgt[w[0] as usize..w[1] as usize] {
                votes[labels[nb as usize] as usize] = 0;
            }
            changed |= labels[i] != winner;
            labels[i] = winner;
        }
        if !changed {
            break;
        }
    }

    let mut stored_rows = HashMap::<String, (f64, u32, i64)>::new();
    let mut stmt = conn.prepare(
        "SELECT symbol_id,rank,fan_in,community_id FROM cg_pagerank WHERE worktree_id=?1",
    )?;
    let mut rows = stmt.query([wt])?;
    while let Some(r) = rows.next()? {
        stored_rows.insert(r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?));
    }
    assert_eq!(
        stored_rows.len(),
        ids.len(),
        "cg_pagerank row count mismatch for wt={wt}"
    );
    let mut max_diff = 0.0f64;
    for (i, id) in ids.iter().enumerate() {
        let (sr, sfi, scom) = stored_rows[id];
        let diff = (sr - rank[i]).abs();
        if diff > max_diff {
            max_diff = diff;
        }
        assert_eq!(
            sr.to_bits(),
            rank[i].to_bits(),
            "rank bit mismatch for wt={wt} id={id}: stored={sr} ref={}",
            rank[i]
        );
        assert_eq!(sfi, fan_in[i], "fan_in mismatch for wt={wt} id={id}");
        let expected_com = i64::from_str_radix(ids[labels[i] as usize].get(..15).unwrap_or(""), 16)
            .unwrap_or(i64::from(labels[i]));
        assert_eq!(scom, expected_com, "community mismatch for wt={wt} id={id}");
    }
    assert_eq!(max_diff, 0.0, "max_diff must be 0.0 for wt={wt}");
    Ok(())
}

#[test]
fn parity_main_and_linked_overlay_tombstone_edge_only_and_multi_site() -> Result {
    let mut f = Fixture::new("overlay")?;
    f.write(
        "src/core.rs",
        "pub fn alpha_core() { multi_target(); multi_target(); multi_target(); }\n\
         pub fn multi_target() {}\n\
         pub fn supercalifragilistic_vis() {}\n",
    )?;
    f.write(
        "src/hidden_source.rs",
        "pub fn FooBarBazQuxPrefix() {}\n\
         pub fn FOOBARBAZQUXPREFIX() {}\n\
         pub fn alpha_repeated_alpha() {}\n\
         pub fn supercalifragilistic_hidden_one() {}\n\
         pub fn supercalifragilistic_hidden_two() {}\n\
         pub fn cafe_naive_sigma() { /* café naïve Σigma */ }\n",
    )?;
    f.write(
        "src/edge_only.rs",
        "pub fn edge_only_caller() { multi_target(); }\n",
    )?;
    f.write("src/tomb.rs", "pub fn doomed_fn() { multi_target(); }\n")?;
    f.write("src/reexport.rs", "pub use crate::core::alpha_core;\n")?;
    f.write(
        "tests/core_test.rs",
        "use crate::core::alpha_core;\n#[test] fn checks_core() { alpha_core(); }\n",
    )?;
    f.git_init_commit("base")?;

    let base_g = f.sync_base()?;
    ref_assert_pagerank_zero_diff(base_g.db_path(), "")?;

    let (wt_dir, wt_id) = f.add_worktree("wt1")?;
    // Modify core (triggers rebinding), modify hidden_source (hides old symbols for extra_df), delete tomb.rs.
    write_rel(
        &wt_dir,
        "src/core.rs",
        "\npub fn alpha_core() { multi_target(); multi_target(); multi_target(); }\n\
         pub fn multi_target() {}\n\
         pub fn supercalifragilistic_vis() {}\n\
         pub fn added_in_wt() { supercalifragilistic_vis(); }\n",
    )?;
    write_rel(&wt_dir, "src/hidden_source.rs", "pub fn replaced_fn() {}\n")?;
    fs::remove_file(wt_dir.join("src/tomb.rs"))?;

    let wt_g = f.sync_wt(&wt_id)?;
    let wt_slot = storage_scope(&wt_g)?;

    // Inject multi-line call site, empty "[]", and invalid JSON in cg_edge_sites, plus an edge-only override.
    {
        let conn = Connection::open(wt_g.db_path())?;
        let target_edge: Option<i64> = conn
            .query_row(
                "SELECT id FROM cg_edges WHERE worktree_id=?1 AND dst_name='multi_target' LIMIT 1",
                [&wt_slot],
                |r| r.get(0),
            )
            .ok();
        if let Some(eid) = target_edge {
            conn.execute(
                "INSERT OR REPLACE INTO cg_edge_sites(edge_id,lines) VALUES(?1,'[10,20,35]')",
                [eid],
            )?;
        }
        let mut unused_eids: Vec<i64> = conn
            .prepare("SELECT id FROM cg_edges WHERE id NOT IN (SELECT edge_id FROM cg_edge_sites) LIMIT 2")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            unused_eids.len(),
            2,
            "need 2 unused edges for edge_sites test"
        );
        let e_empty = unused_eids.pop().ok_or("e_empty")?;
        let e_bad = unused_eids.pop().ok_or("e_bad")?;
        conn.execute(
            "INSERT INTO cg_edge_sites(edge_id,lines) VALUES(?1,'[]'),(?2,'{not-json')",
            params![e_empty, e_bad],
        )?;
        let caller_id: String = conn.query_row(
            "SELECT id FROM cg_symbols WHERE worktree_id='' AND rel_path='src/edge_only.rs' LIMIT 1",
            [],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_symbol_id,dst_name,edge_kind,line,confidence)
             VALUES(?1,?2,'src/edge_only.rs',NULL,'ghost_edge_only','calls',1,1.0)",
            params![&wt_slot, caller_id],
        )?;
        // Also ensure base cg_edge_sites has multi-line entries and verify main rank parity after edits.
    }

    // Re-open readonly to ensure fresh CSR load reads mutated cg_edge_sites + edge-only override.
    let wt_ro = f.ro(&wt_id)?;
    let base_ro = f.ro(&Identity::bind(&f.root)?)?;

    // Verify CSR gracefully ignores empty "[]" and invalid JSON "{not-json" in cg_edge_sites.
    let csr_wt_with_bad_json = snapshot(&wt_ro)?;
    let bad_lines: Vec<u32> = csr_wt_with_bad_json
        .callers("multi_target", 2, 50)
        .iter()
        .map(|e| e.line)
        .collect();
    for want in [10, 20, 35] {
        assert!(
            bad_lines.contains(&want),
            "expected multi-line site {want} in callers lines={bad_lines:?}"
        );
    }
    // Remove the deliberately malformed JSON row so Store's strict site_lines() can also be compared 1:1.
    {
        let conn = Connection::open(wt_g.db_path())?;
        conn.execute("DELETE FROM cg_edge_sites WHERE lines = '{not-json'", [])?;
    }
    let wt_ro = f.ro(&wt_id)?;
    let csr_wt = snapshot(&wt_ro)?;
    let db_wt_callers = wt_ro.callers("multi_target", 2, 50)?;
    let csr_wt_callers = csr_wt.callers("multi_target", 2, 50);
    assert_eq!(csr_wt_callers, db_wt_callers);
    let lines: Vec<u32> = csr_wt_callers.iter().map(|e| e.line).collect();
    for want in [10, 20, 35] {
        assert!(
            lines.contains(&want),
            "expected multi-line site {want} in callers lines={lines:?}"
        );
    }

    compare_all_queries(
        &base_ro,
        &[
            "alpha_core",
            "multi_target",
            "doomed_fn",
            "FooBarBazQuxPrefix",
            "supercalifragilistic",
            "edge_only_caller",
            "checks_core",
        ],
        true,
    )?;
    compare_all_queries(
        &wt_ro,
        &[
            "alpha_core",
            "multi_target",
            "added_in_wt",
            "doomed_fn",
            "replaced_fn",
            "supercalifragilistic",
            "supercalifragilistic_vis",
            "foobar",
            "alpha",
            "edge_only_caller",
            "ghost_edge_only",
            "checks_core",
        ],
        true,
    )?;

    // Also verify rank.rs exact zero-diff on main and on wt_slot (empty cg_wt_shares, wt_count == 2 <= 3).
    ref_assert_pagerank_zero_diff(base_ro.db_path(), "")?;
    // Force full pagerank recompute with the injected edge-only override in place.
    {
        let conn = Connection::open(wt_g.db_path())?;
        conn.execute(
            "DELETE FROM cg_meta WHERE key=?1",
            [format!("pagerank_graph_hash:{wt_slot}")],
        )?;
        conn.execute(
            "UPDATE cg_meta SET value='0' WHERE key=?1",
            [format!("pagerank_version:{wt_slot}")],
        )?;
    }
    let wt_g2 = f.sync_wt(&wt_id)?;
    ref_assert_pagerank_zero_diff(wt_g2.db_path(), &wt_slot)?;
    Ok(())
}

#[test]
fn parity_wt_shares_multi_source_hub_positions_and_wt_count_branches() -> Result {
    let mut f = Fixture::new("shares")?;
    // Create enough symbols so cg_pagerank > 384 rows, exercising Hubs::finish rank_pos tie-breaks.
    let mut bulk = String::new();
    for i in 0..410 {
        bulk.push_str(&format!("pub fn hub_sym_{i:04}() {{}}\n"));
    }
    f.write("src/bulk.rs", &bulk)?;
    f.write("src/s1.rs", "pub fn shared_one() { hub_sym_0001(); }\n")?;
    f.write("src/s2.rs", "pub fn shared_two() { hub_sym_0002(); }\n")?;
    f.write("src/miss.rs", "pub fn missing_from_share() {}\n")?;
    f.write("src/tomb.rs", "pub fn shared_tomb() {}\n")?;
    f.git_init_commit("base")?;
    let base_g = f.sync_base()?;

    let (wt1_dir, wt1_id) = f.add_worktree("src1")?;
    let (wt2_dir, wt2_id) = f.add_worktree("src2")?;
    let (wt3_dir, wt3_id) = f.add_worktree("active")?;

    // src1 modifies s1.rs & miss.rs
    write_rel(
        &wt1_dir,
        "src/s1.rs",
        "pub fn shared_one() { hub_sym_0001(); hub_sym_0003(); }\n",
    )?;
    write_rel(
        &wt1_dir,
        "src/miss.rs",
        "pub fn missing_from_share_src1() {}\n",
    )?;
    let g1 = f.sync_wt(&wt1_id)?;
    let slot1 = storage_scope(&g1)?;

    // src2 modifies s2.rs
    write_rel(
        &wt2_dir,
        "src/s2.rs",
        "pub fn shared_two() { hub_sym_0002(); hub_sym_0004(); }\n",
    )?;
    let g2 = f.sync_wt(&wt2_id)?;
    let slot2 = storage_scope(&g2)?;

    // active deletes tomb.rs and shares s1.rs from src1 and s2.rs from src2 (wt_count == 4 > 3!).
    fs::remove_file(wt3_dir.join("src/tomb.rs"))?;
    let g3 = f.sync_wt(&wt3_id)?;
    let slot3 = storage_scope(&g3)?;

    {
        let conn = Connection::open(g3.db_path())?;
        // Ensure active has 2 distinct shared sources (src1, src2) and leaves miss.rs unshared.
        conn.execute(
            "INSERT OR REPLACE INTO cg_wt_shares(worktree_id,rel_path,source_wt) VALUES(?1,'src/s1.rs',?2),(?1,'src/s2.rs',?3)",
            params![&slot3, &slot1, &slot2],
        )?;
        // Force a tie across row 384 in cg_pagerank for base and active to test Hubs::finish ordering.
        for wt_key in ["", slot3.as_str()] {
            let mut ids: Vec<String> = conn
                .prepare(
                    "SELECT symbol_id FROM cg_pagerank WHERE worktree_id=?1 ORDER BY symbol_id",
                )?
                .query_map([wt_key], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            ids.sort();
            if ids.len() > 395 {
                for (idx, sid) in ids.iter().enumerate() {
                    let score = if idx < 380 {
                        0.05
                    } else if idx < 395 {
                        0.01 // tie crossing row 384!
                    } else {
                        0.001
                    };
                    conn.execute(
                        "UPDATE cg_pagerank SET rank=?1, fan_in=?2 WHERE worktree_id=?3 AND symbol_id=?4",
                        params![score, (idx % 5 + 1) as i64, wt_key, sid],
                    )?;
                }
            }
        }
        conn.execute("DELETE FROM cg_hook_summary", [])?;
    }

    // Verify CSR vs SQLite parity including tied hub_positions across row 384 AND multi-source cg_wt_shares.
    let base_ro = f.ro(&Identity::bind(&f.root)?)?;
    let g3_ro = f.ro(&wt3_id)?;
    let base_csr = snapshot(&base_ro)?;
    let g3_csr = snapshot(&g3_ro)?;
    assert_eq!(
        base_csr.project_skeleton(16, 24),
        base_ro.project_skeleton(16, 24)?
    );
    assert_eq!(
        g3_csr.project_skeleton(16, 24),
        g3_ro.project_skeleton(16, 24)?
    );
    compare_all_queries(
        &g3_ro,
        &[
            "shared_one",
            "shared_two",
            "missing_from_share",
            "shared_tomb",
            "hub_sym_0001",
            "hub_sym_0003",
            "hub_sym_0004",
        ],
        false,
    )?;

    // Force pagerank recompute with wt_count == 4 (> 3 fallback branch) and verify bit-for-bit parity.
    {
        let conn = Connection::open(g3.db_path())?;
        conn.execute(
            "DELETE FROM cg_meta WHERE key=?1",
            [format!("pagerank_graph_hash:{slot3}")],
        )?;
        conn.execute(
            "UPDATE cg_meta SET value='0' WHERE key=?1",
            [format!("pagerank_version:{slot3}")],
        )?;
    }
    let g3_recomputed = f.sync_wt(&wt3_id)?;
    let wt_count: i64 =
        Connection::open_with_flags(g3_recomputed.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?
            .query_row(
                "SELECT COUNT(DISTINCT worktree_id) FROM cg_files",
                [],
                |r| r.get(0),
            )?;
    assert!(
        wt_count > 3,
        "expected wt_count > 3 for fallback test, got {wt_count}"
    );
    ref_assert_pagerank_zero_diff(g3_recomputed.db_path(), &slot3)?;

    // Also test wt_count == 3 WITH active cg_wt_shares (single-pass NOT INDEXED branch).
    let mut f3 = Fixture::new("shares-3wt")?;
    f3.write("src/a.rs", "pub fn a() { b(); }\npub fn b() {}\n")?;
    f3.write("src/c.rs", "pub fn c() { a(); }\n")?;
    f3.git_init_commit("base")?;
    let _ = f3.sync_base()?;
    let (s1_dir, s1_id) = f3.add_worktree("s1")?;
    let (act_dir, act_id) = f3.add_worktree("act")?;
    write_rel(
        &s1_dir,
        "src/a.rs",
        "pub fn a() { b(); b(); }\npub fn b() {}\n",
    )?;
    let gs1 = f3.sync_wt(&s1_id)?;
    let sl1 = storage_scope(&gs1)?;
    write_rel(&act_dir, "src/c.rs", "pub fn c() { b(); }\n")?;
    let ga = f3.sync_wt(&act_id)?;
    let sla = storage_scope(&ga)?;
    {
        let conn = Connection::open(ga.db_path())?;
        conn.execute(
            "INSERT OR REPLACE INTO cg_wt_shares(worktree_id,rel_path,source_wt) VALUES(?1,'src/a.rs',?2)",
            params![&sla, &sl1],
        )?;
        conn.execute(
            "DELETE FROM cg_meta WHERE key=?1",
            [format!("pagerank_graph_hash:{sla}")],
        )?;
        conn.execute(
            "DELETE FROM cg_meta WHERE key=?1",
            [format!("pagerank_version:{sla}")],
        )?;
    }
    let ga2 = f3.sync_wt(&act_id)?;
    let wt_count3: i64 =
        Connection::open_with_flags(ga2.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?.query_row(
            "SELECT COUNT(DISTINCT worktree_id) FROM cg_files",
            [],
            |r| r.get(0),
        )?;
    assert_eq!(wt_count3, 3, "expected exactly 3 worktrees");
    ref_assert_pagerank_zero_diff(ga2.db_path(), &sla)?;
    let ga2_ro = f3.ro(&act_id)?;
    compare_all_queries(&ga2_ro, &["a", "b", "c"], true)?;
    drop(base_g);
    Ok(())
}

#[test]
fn parity_extra_df_hidden_ascii_upper_unicode_repeated_and_long_prefixes() -> Result {
    let mut f = Fixture::new("extra-df")?;
    f.write(
        "src/vis.rs",
        "pub fn longPrefixAlphaBetaGamma() {}\n\
         pub fn caf_handler() {}\n\
         pub fn repeated_word_fn() {}\n",
    )?;
    f.write(
        "src/hid.rs",
        "pub fn LongPrefixAlphaBetaGammaOne() {}\n\
         pub fn LONGPREFIXALPHABETAGAMMATWO() {}\n\
         pub fn repeated_repeated_word_word() {}\n\
         pub fn unicode_note() { let _ = \"café naïve Σigma\"; }\n",
    )?;
    f.git_init_commit("base")?;
    let base_g = f.sync_base()?;

    let (wt_dir, wt_id) = f.add_worktree("wt")?;
    // Hide src/hid.rs via tombstone and sync a second worktree with Unicode & long-prefix symbols
    // so both cg_symbols and SQLite FTS5 contain the hidden corpus entries.
    fs::remove_file(wt_dir.join("src/hid.rs"))?;
    let _wt_g = f.sync_wt(&wt_id)?;
    let (other_dir, other_id) = f.add_worktree("other_wt")?;
    write_rel(
        &other_dir,
        "src/u.rs",
        "pub fn sigma_cafe_naive(cafe: &str) {}\n\
         pub fn longPrefixAlphaBetaGammaThree() {}\n\
         pub fn REPEATED_REPEATED_WORD() {}\n",
    )?;
    let _other_g = f.sync_wt(&other_id)?;
    let wt_ro = f.ro(&wt_id)?;
    compare_all_queries(
        &wt_ro,
        &[
            "long",
            "longprefix",
            "longprefixalpha",
            "longprefixalphabetagamma",
            "repeated",
            "word",
            "caf",
            "caf_handler",
            "LONGPREFIXALPHABETAGAMMA",
        ],
        true,
    )?;
    let base_ro = f.ro(&Identity::bind(&f.root)?)?;
    compare_all_queries(
        &base_ro,
        &["longprefix", "longprefixalphabetagamma", "repeated"],
        true,
    )?;
    drop(base_g);
    Ok(())
}
