//! Cross-worktree storage, isolation and read parity on the R16 fixtures.
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::CodeGraph;
use t3_rustgraph::resident::MemoryBudget;
use t3_rustgraph::{
    ArchRuleSet, ContextRequestV3, ReviewBriefRequest, check_arch_rules,
    context::{ChangedRange, ContextView, DiffChangeKind},
    context_pack_v3, review_brief, select_minimal_tests,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(label: &str) -> Result<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "r16-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(Self { path: dir })
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output()?;
    if !out.status.success() {
        return Err(format!(
            "git {args:?} failed in {}: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn init_and_commit(root: &Path, label: &str) -> Result<()> {
    run_git(root, &["init", "-q"])?;
    run_git(root, &["config", "user.email", "r16@example.invalid"])?;
    run_git(root, &["config", "user.name", "R16 Bench"])?;
    run_git(root, &["add", "."])?;
    run_git(root, &["commit", "-q", "-m", label])?;
    Ok(())
}

fn add_worktree(root: &Path, wt: &Path) -> Result<()> {
    let wt_str = wt.to_string_lossy().into_owned();
    run_git(
        root,
        &["worktree", "add", "--detach", "-q", &wt_str, "HEAD"],
    )?;
    Ok(())
}

fn hub_content(version: u32, pad_lines: usize, helper: Option<&str>) -> String {
    let mut s = String::new();
    s.push_str(&format!("// hub content v{version}\n"));
    for i in 0..pad_lines {
        s.push_str(&format!("// pad line {i}\n"));
    }
    s.push_str("pub struct HubConfig { pub threshold: u64, pub window: u64 }\n");
    s.push_str("pub struct HubState { pub count: u64, pub active: bool }\n");
    for n in 0..8 {
        s.push_str(&format!(
            "pub fn hub_op_{n}(x: u64) -> u64 {{ x + {} + {} }}\n",
            n,
            version * 1000
        ));
    }
    if let Some(h) = helper {
        s.push_str(&format!(
            "pub fn {h}(x: u64) -> u64 {{ hub_op_0(x) + hub_op_1(x) }}\n"
        ));
    }
    s
}

fn business_content(m: usize, k: usize, version: u32) -> String {
    let tag = version * 100_000;
    let base = format!("m{m}_f{k:02}");
    let neighbor = if k < 14 {
        format!("crate::mod_{m}::f_{:02}::m{m}_f{:02}_a(x)", k + 1, k + 1)
    } else {
        format!("{base}_e(x)")
    };
    format!(
        "use crate::hub::*;\n\
         pub fn {base}_a(x: u64) -> u64 {{ hub_op_{} (x) + hub_op_{} (x) + {tag} }}\n\
         pub fn {base}_b(x: u64) -> u64 {{ {base}_a(x) + hub_op_{} (x) }}\n\
         pub fn {base}_c(x: u64) -> u64 {{ hub_op_{} (x) + hub_op_{} (x) + {base}_b(x) }}\n\
         pub fn {base}_d(x: u64) -> u64 {{ {base}_c(x) + hub_op_{} (x) }}\n\
         pub fn {base}_e(x: u64) -> u64 {{ hub_op_{} (x) + hub_op_{} (x) + {base}_d(x) }}\n\
         pub fn {base}_f(x: u64) -> u64 {{ {base}_e(x) + {neighbor} }}\n",
        k % 8,
        (k + 1) % 8,
        (k + 2) % 8,
        (k + 3) % 8,
        (k + 4) % 8,
        (k + 5) % 8,
        (k + 6) % 8,
        (k + 7) % 8,
    )
}

fn build_repo(root: &Path, version: u32) -> Result<()> {
    write_file(
        &root.join("Cargo.toml"),
        "[package]\nname = \"r16-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write_file(&root.join("src/hub.rs"), &hub_content(version, 0, None))?;
    let mut lib = String::from("pub mod hub;\n");
    for m in 0..8 {
        lib.push_str(&format!("pub mod mod_{m} {{\n"));
        for k in 0..15 {
            lib.push_str(&format!("    pub mod f_{k:02};\n"));
        }
        lib.push_str("}\n");
    }
    write_file(&root.join("src/lib.rs"), &lib)?;
    for m in 0..8 {
        for k in 0..15 {
            write_file(
                &root.join(format!("src/mod_{m}/f_{k:02}.rs")),
                &business_content(m, k, version),
            )?;
        }
    }
    Ok(())
}

fn sync_timed(hub: &Path, root: &Path) -> Result<(CodeGraph, u128)> {
    let identity = Identity::bind(root)?;
    let t0 = Instant::now();
    let (graph, _report) = CodeGraph::open_or_sync(hub, &identity)?;
    Ok((graph, t0.elapsed().as_millis()))
}

fn percentile(sorted: &[u128], p: f64) -> u128 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = ((sorted.len() as f64 * p / 100.0).ceil() as usize).clamp(1, sorted.len());
    sorted[rank - 1]
}

fn bench_us<F>(label: &str, runs: usize, mut f: F) -> Result<()>
where
    F: FnMut() -> Result<usize>,
{
    let mut samples: Vec<u128> = Vec::with_capacity(runs);
    let mut count = 0usize;
    for _ in 0..runs {
        let t0 = Instant::now();
        count = f()?;
        samples.push(t0.elapsed().as_micros());
    }
    samples.sort_unstable();
    println!(
        "{label}: runs={runs} count={count} P50={}us P95={}us min={}us max={}us",
        percentile(&samples, 50.0),
        percentile(&samples, 95.0),
        samples.first().copied().unwrap_or(0),
        samples.last().copied().unwrap_or(0)
    );
    Ok(())
}

struct DbStats {
    bytes: u64,
    page_count: i64,
    page_size: i64,
    freelist_count: i64,
    counts: Vec<(String, i64)>,
    edges_by_wt: Vec<(String, i64)>,
}

fn db_stats(db_path: &Path, tables: &[&str]) -> Result<DbStats> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let page_count: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    let page_size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    let freelist_count: i64 = conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
    let mut counts = Vec::new();
    for t in tables {
        let n: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))?;
        counts.push(((*t).to_owned(), n));
    }
    let mut edges_by_wt = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT worktree_id, COUNT(*) FROM cg_edges GROUP BY worktree_id ORDER BY worktree_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            edges_by_wt.push(row?);
        }
    }
    Ok(DbStats {
        bytes: fs::metadata(db_path)?.len(),
        page_count,
        page_size,
        freelist_count,
        counts,
        edges_by_wt,
    })
}

fn print_db_stats(tag: &str, st: &DbStats) {
    println!(
        "{tag} db_bytes={} page_count={} page_size={} freelist_count={}",
        st.bytes, st.page_count, st.page_size, st.freelist_count
    );
    for (name, n) in &st.counts {
        println!("{tag} count {name} = {n}");
    }
    for (wt, n) in &st.edges_by_wt {
        println!("{tag} cg_edges worktree_id='{wt}' count={n}");
    }
}

/// Runs the system `sqlite3` CLI dbstat query, prints the full table, and
/// returns `(name, bytes, pages)` rows plus the cg_edges summaries.
fn dbstat_report(db_path: &Path) -> Result<Vec<(String, i64, i64)>> {
    let sql = "SELECT name, SUM(pgsize) AS bytes, COUNT(*) AS pages FROM dbstat GROUP BY name ORDER BY bytes DESC;";
    let out = Command::new("sqlite3").arg(db_path).arg(sql).output()?;
    if !out.status.success() {
        return Err(format!(
            "sqlite3 dbstat failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    println!("dbstat full output:\n{text}");
    let mut rows: Vec<(String, i64, i64)> = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() == 3 {
            let bytes: i64 = parts[1].trim().parse().unwrap_or(0);
            let pages: i64 = parts[2].trim().parse().unwrap_or(0);
            rows.push((parts[0].trim().to_owned(), bytes, pages));
        }
    }
    let cg_edges_bytes: i64 = rows
        .iter()
        .filter(|(n, _, _)| n == "cg_edges")
        .map(|(_, b, _)| *b)
        .sum();
    let idx_cg_edges_bytes: i64 = rows
        .iter()
        .filter(|(n, _, _)| n.starts_with("idx_cg_edges"))
        .map(|(_, b, _)| *b)
        .sum();
    println!(
        "dbstat summary: cg_edges_bytes={cg_edges_bytes} idx_cg_edges_total_bytes={idx_cg_edges_bytes} ({} idx_cg_edges* entries)",
        rows.iter()
            .filter(|(n, _, _)| n.starts_with("idx_cg_edges"))
            .count()
    );
    assert_eq!(
        rows.iter()
            .filter(|(n, _, _)| n.starts_with("idx_cg_edges"))
            .count(),
        8
    );
    Ok(rows)
}

#[test]
fn bench_scenario_a_hub_edit_4_worktrees() -> Result<()> {
    println!("=== SCENARIO A hub-edit x4 worktrees ===");
    let tmp = TempRoot::new("r16a")?;
    let root = tmp.path.join("repo");
    let hub = tmp.path.join("hub");
    fs::create_dir_all(&root)?;
    fs::create_dir_all(&hub)?;
    build_repo(&root, 1)?;
    init_and_commit(&root, "base")?;
    let (base_graph, base_ms) = sync_timed(&hub, &root)?;
    let db_path = base_graph.db_path().to_path_buf();
    println!("A base sync ms={base_ms} db={}", db_path.display());
    drop(base_graph);

    let mut graphs: Vec<(String, CodeGraph)> = Vec::new();
    for k in 1..=4usize {
        let wt = tmp.path.join(format!("wt{k}"));
        add_worktree(&root, &wt)?;
        let helper = format!("helper_wt{k}");
        write_file(
            &wt.join("src/hub.rs"),
            &hub_content(1, k * 3, Some(&helper)),
        )?;
        let (g, ms) = sync_timed(&hub, &wt)?;
        println!("A wt{k} sync ms={ms}");
        graphs.push((format!("wt{k}"), g));
    }

    let st = db_stats(
        &db_path,
        &[
            "cg_wt_shares",
            "cg_files",
            "cg_symbols",
            "cg_edges",
            "cg_decl_facts",
            "cg_type_facts",
            "cg_symbol_keys",
        ],
    )?;
    print_db_stats("A", &st);
    assert_eq!(st.edges_by_wt.len(), 5);
    assert!(st.edges_by_wt[0].1 > 1900);
    assert!(st.edges_by_wt[1..].iter().all(|(_, n)| *n == 2));
    assert_eq!(
        scalar(
            &db_path,
            "SELECT count(*) FROM cg_edges WHERE worktree_id<>'' AND src_rel_path<>'src/hub.rs'"
        )?,
        0
    );
    dbstat_report(&db_path)?;

    for (name, g) in &graphs {
        parity(
            g,
            &["hub_op_0", "m0_f00_a", &format!("helper_{name}")],
            &["src/hub.rs", "src/mod_0/f_00.rs"],
        )?;
        let hits = g.callers("hub_op_0", 2, 50)?;
        println!("A {name} callers(hub_op_0,d2,l50) count={}", hits.len());
        bench_us(&format!("A {name} Store callers hub_op_0"), 15, || {
            Ok(g.callers("hub_op_0", 2, 50)?.len())
        })?;
        bench_us(&format!("A {name} Store impact hub_op_0"), 15, || {
            Ok(g.impact("hub_op_0", 2)?.affected_symbols.len())
        })?;
    }
    println!("=== SCENARIO A DONE ===");
    Ok(())
}

#[test]
fn bench_scenario_b_sibling_shared_90pct_4_worktrees() -> Result<()> {
    println!("=== SCENARIO B sibling-shared 110/120 x4 worktrees ===");
    let tmp = TempRoot::new("r16b")?;
    let root = tmp.path.join("repo");
    let hub = tmp.path.join("hub");
    fs::create_dir_all(&root)?;
    fs::create_dir_all(&hub)?;
    build_repo(&root, 1)?;
    init_and_commit(&root, "base")?;
    let (base_graph, base_ms) = sync_timed(&hub, &root)?;
    let db_path = base_graph.db_path().to_path_buf();
    println!("B base sync ms={base_ms} db={}", db_path.display());
    drop(base_graph);

    // 110 identical v2 files shared by all 4 worktrees: hub.rs + 109 module files.
    let mut shared_v2: Vec<(String, String)> =
        vec![("src/hub.rs".to_owned(), hub_content(2, 0, None))];
    for m in 0..8 {
        for k in 0..15 {
            if m == 7 && k >= 4 {
                continue;
            }
            shared_v2.push((
                format!("src/mod_{m}/f_{k:02}.rs"),
                business_content(m, k, 2),
            ));
        }
    }
    println!("B shared v2 file count={}", shared_v2.len());

    let mut graphs: Vec<(String, CodeGraph)> = Vec::new();
    for k in 1..=4usize {
        let wt = tmp.path.join(format!("wt{k}"));
        add_worktree(&root, &wt)?;
        for (rel, content) in &shared_v2 {
            write_file(&wt.join(rel), content)?;
        }
        // 4 independent deltas per worktree.
        write_file(
            &wt.join("src/mod_7/f_04.rs"),
            &business_content(7, 4, u32::try_from(100 + k).unwrap_or(100)),
        )?;
        write_file(
            &wt.join("src/mod_7/f_05.rs"),
            &business_content(7, 5, u32::try_from(200 + k).unwrap_or(200)),
        )?;
        write_file(
            &wt.join(format!("src/delta_w{k}.rs")),
            &format!(
                "use crate::hub::*;\npub fn delta_w{k}_entry(x: u64) -> u64 {{ hub_op_0(x) + hub_op_2(x) }}\n"
            ),
        )?;
        fs::remove_file(wt.join(format!("src/mod_7/f_{:02}.rs", 5 + k)))?;
        let (g, ms) = sync_timed(&hub, &wt)?;
        println!("B wt{k} sync ms={ms}");
        graphs.push((format!("wt{k}"), g));
    }

    let st = db_stats(
        &db_path,
        &[
            "cg_wt_shares",
            "cg_files",
            "cg_symbols",
            "cg_edges",
            "cg_decl_facts",
            "cg_contract_sites",
            "cg_type_facts",
            "cg_symbol_keys",
        ],
    )?;
    print_db_stats("B", &st);
    dbstat_report(&db_path)?;

    assert!(st.bytes <= 3_153_920, "{}", st.bytes);
    assert_eq!(st.freelist_count, 0);
    assert_eq!(
        scalar(
            &db_path,
            "SELECT count(*) FROM cg_wt_shares WHERE source_wt='s1'"
        )?,
        440
    );
    assert_eq!(
        scalar(
            &db_path,
            "SELECT count(*) FROM cg_files WHERE worktree_id GLOB 's*'"
        )?,
        110
    );
    for (table, n) in &st.counts {
        let bound = match table.as_str() {
            "cg_edges" => 3800,
            "cg_type_facts" => 1450,
            "cg_files" => 248,
            "cg_wt_shares" => 440,
            _ => 1600,
        };
        assert!(*n <= bound, "{table} {n}");
    }
    for (i, (_, g)) in graphs.iter().enumerate() {
        let k = i + 1;
        parity(
            g,
            &[
                "hub_op_0",
                "m0_f00_a",
                "m7_f04_a",
                &format!("delta_w{k}_entry"),
            ],
            &[
                "src/hub.rs",
                "src/mod_0/f_00.rs",
                "src/mod_7/f_04.rs",
                &format!("src/delta_w{k}.rs"),
            ],
        )?;
    }
    let (wt4_name, wt4) = graphs.last().ok_or("missing wt4 graph")?;
    println!("B resident branch on {wt4_name}");
    let budget = MemoryBudget::default();
    let t0 = Instant::now();
    let snap_opt = wt4.build_resident_snapshot(&budget)?;
    let build_ms = t0.elapsed().as_millis();
    match &snap_opt {
        Some(snap) => {
            println!(
                "B Resident build ms={build_ms} managed_bytes={}",
                snap.managed_bytes()
            );
            bench_us("B Resident search hub_op_0", 15, || {
                Ok(snap.search("hub_op_0", None, None, 10).len())
            })?;
            bench_us("B Resident callers hub_op_0", 15, || {
                Ok(snap.callers("hub_op_0", 2, 50).len())
            })?;
            bench_us("B Resident callees m0_f00_a", 15, || {
                Ok(snap.callees("m0_f00_a", 2, 50).len())
            })?;
            bench_us("B Resident impact hub_op_0", 15, || {
                Ok(snap.impact("hub_op_0", 2).affected_symbols.len())
            })?;
            bench_us("B Resident project_skeleton(24,24)", 15, || {
                let sk = snap.project_skeleton(24, 24);
                Ok(sk.top_modules.len() + sk.hub_symbols.len())
            })?;
        }
        None => return Err("missing B snapshot".into()),
    }
    bench_us("B Store search hub_op_0", 15, || {
        Ok(wt4.search("hub_op_0", None, None, 10)?.len())
    })?;
    bench_us("B Store callers hub_op_0", 15, || {
        Ok(wt4.callers("hub_op_0", 2, 50)?.len())
    })?;
    bench_us("B Store callees m0_f00_a", 15, || {
        Ok(wt4.callees("m0_f00_a", 2, 50)?.len())
    })?;
    bench_us("B Store impact hub_op_0", 15, || {
        Ok(wt4.impact("hub_op_0", 2)?.affected_symbols.len())
    })?;
    bench_us("B Store project_skeleton(24,24)", 15, || {
        let sk = wt4.project_skeleton(24, 24)?;
        Ok(sk.top_modules.len() + sk.hub_symbols.len())
    })?;
    println!("=== SCENARIO B DONE ===");
    Ok(())
}

fn sidecars_of(db_path: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = db_path.as_os_str().to_owned();
        name.push(suffix);
        if Path::new(&name).exists() {
            out.push(suffix.to_string());
        }
    }
    out
}

#[test]
fn bench_scenario_d_single_repo_and_hook_ro() -> Result<()> {
    println!("=== SCENARIO D single-repo cold/incr + RO hook + resident ===");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    println!("D repo={}", repo.display());

    let tmp = TempRoot::new("r16d")?;

    // Cold index x3, median.
    let mut cold_ms: Vec<u128> = Vec::new();
    let mut first_hub: Option<PathBuf> = None;
    let mut first_db: Option<PathBuf> = None;
    for i in 0..3 {
        let hub = tmp.path.join(format!("cold{i}"));
        fs::create_dir_all(&hub)?;
        let (g, ms) = sync_timed(&hub, &repo)?;
        println!("D cold#{i} ms={ms} db={}", g.db_path().display());
        cold_ms.push(ms);
        if first_hub.is_none() {
            first_hub = Some(hub);
            first_db = Some(g.db_path().to_path_buf());
        }
        drop(g);
    }
    cold_ms.sort_unstable();
    let cold_median = cold_ms.get(1).copied().unwrap_or(0);
    println!("D cold ms runs={cold_ms:?} median_ms={cold_median}");
    let cold_hub = first_hub.ok_or("missing cold hub")?;
    let db_path = first_db.ok_or("missing cold db")?;

    // Checkpoint-truncate so RO measurements start from a sidecar-free DB.
    {
        let conn = Connection::open(&db_path)?;
        let _: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    }
    println!("D db after checkpoint: {:?}", sidecars_of(&db_path));

    // Single-file incremental: temp 120-file repo, change one file each round.
    let iroot = tmp.path.join("inc-repo");
    let ihub = tmp.path.join("inc-hub");
    fs::create_dir_all(&iroot)?;
    fs::create_dir_all(&ihub)?;
    build_repo(&iroot, 1)?;
    init_and_commit(&iroot, "base")?;
    let (_g, inc_cold_ms) = sync_timed(&ihub, &iroot)?;
    println!("D inc-repo cold sync ms={inc_cold_ms}");
    drop(_g);
    let mut inc_samples: Vec<u128> = Vec::new();
    for i in 0..5usize {
        write_file(
            &iroot.join("src/mod_3/f_07.rs"),
            &business_content(3, 7, u32::try_from(10 + i).unwrap_or(10)),
        )?;
        let (_g, ms) = sync_timed(&ihub, &iroot)?;
        println!("D inc#{i} single-file sync ms={ms}");
        inc_samples.push(ms);
        drop(_g);
    }
    inc_samples.sort_unstable();
    println!(
        "D inc ms runs={inc_samples:?} P50={}ms P95={}ms",
        percentile(&inc_samples, 50.0),
        percentile(&inc_samples, 95.0)
    );

    // Release RO hook: open_readonly_offline + project_skeleton(24,24) x25.
    let identity = Identity::bind(&repo)?;
    let meta_before = fs::metadata(&db_path)?;
    let len_before = meta_before.len();
    let mtime_before = meta_before.modified().ok();
    let sidecar_before = sidecars_of(&db_path);
    let mut ro_samples: Vec<u128> = Vec::new();
    for i in 0..25 {
        let t0 = Instant::now();
        let ro = CodeGraph::open_readonly_offline(&cold_hub, &identity)?
            .ok_or("open_readonly_offline returned None on indexed repo")?;
        let sk = ro.project_skeleton(24, 24)?;
        ro_samples.push(t0.elapsed().as_micros());
        if i == 0 {
            println!(
                "D RO skeleton modules={} hubs={}",
                sk.top_modules.len(),
                sk.hub_symbols.len()
            );
        }
        drop(ro);
    }
    ro_samples.sort_unstable();
    println!(
        "D RO hook (open+skeleton24) runs=25 P50={}us P95={}us min={}us max={}us",
        percentile(&ro_samples, 50.0),
        percentile(&ro_samples, 95.0),
        ro_samples.first().copied().unwrap_or(0),
        ro_samples.last().copied().unwrap_or(0)
    );
    if !cfg!(debug_assertions) {
        assert!(percentile(&ro_samples, 50.0) < 500, "{ro_samples:?}");
    }
    assert!(sidecar_before.is_empty());
    let meta_after = fs::metadata(&db_path)?;
    let len_after = meta_after.len();
    let mtime_after = meta_after.modified().ok();
    let sidecar_after = sidecars_of(&db_path);
    println!(
        "D RO zero-write check: len_before={len_before} len_after={len_after} mtime_same={} sidecar_before={sidecar_before:?} sidecar_after={sidecar_after:?}",
        mtime_before == mtime_after
    );
    if len_before != len_after || mtime_before != mtime_after {
        return Err("RO open/skeleton changed db len/mtime (write detected)".into());
    }
    if sidecar_after.len() > sidecar_before.len() {
        return Err(format!(
            "RO open created new sidecars: before={sidecar_before:?} after={sidecar_after:?}"
        )
        .into());
    }

    // Resident CSR + Store on this repo's DB (via a fresh RO handle).
    let ro = CodeGraph::open_readonly_offline(&cold_hub, &identity)?
        .ok_or("open_readonly_offline returned None on indexed repo")?;
    let budget = MemoryBudget::default();
    let t0 = Instant::now();
    let snap_opt = ro.build_resident_snapshot(&budget)?;
    let build_ms = t0.elapsed().as_millis();
    match &snap_opt {
        Some(snap) => {
            println!(
                "D Resident build ms={build_ms} managed_bytes={}",
                snap.managed_bytes()
            );
            assert_eq!(
                snap.callers("open_or_sync", 2, 50),
                ro.callers("open_or_sync", 2, 50)?
            );
            assert_eq!(
                snap.impact("open_or_sync", 2),
                ro.impact("open_or_sync", 2)?
            );
            bench_us("D Resident search open_or_sync", 25, || {
                Ok(snap.search("open_or_sync", None, None, 10).len())
            })?;
            bench_us("D Resident callers open_or_sync", 25, || {
                Ok(snap.callers("open_or_sync", 2, 50).len())
            })?;
            bench_us("D Resident callees open_or_sync", 25, || {
                Ok(snap.callees("open_or_sync", 2, 50).len())
            })?;
            bench_us("D Resident impact open_or_sync", 25, || {
                Ok(snap.impact("open_or_sync", 2).affected_symbols.len())
            })?;
        }
        None => return Err("missing D snapshot".into()),
    }
    bench_us("D Store callers open_or_sync", 25, || {
        Ok(ro.callers("open_or_sync", 2, 50)?.len())
    })?;
    bench_us("D Store impact open_or_sync", 25, || {
        Ok(ro.impact("open_or_sync", 2)?.affected_symbols.len())
    })?;
    println!("=== SCENARIO D DONE ===");
    Ok(())
}

fn scalar(path: &Path, sql: &str) -> Result<i64> {
    Ok(
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?.query_row(
            sql,
            [],
            |r| r.get(0),
        )?,
    )
}
fn parity(g: &CodeGraph, targets: &[&str], files: &[&str]) -> Result {
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("missing snapshot")?;
    for q in targets {
        let hits = g.search(q, None, None, 10)?;
        assert!(hits.iter().any(|s| s.name == *q), "{q}");
        assert_eq!(hits, snap.search(q, None, None, 10), "{q}");
        assert_eq!(g.callers(q, 2, 50)?, snap.callers(q, 2, 50), "{q}");
        assert_eq!(g.callees(q, 2, 50)?, snap.callees(q, 2, 50), "{q}");
        assert_eq!(g.impact(q, 2)?, snap.impact(q, 2), "{q}");
    }
    assert_eq!(g.project_skeleton(24, 24)?, snap.project_skeleton(24, 24));
    let store = ContextView::Store(g);
    let mem = ContextView::Resident(&snap);
    let req = ContextRequestV3 {
        symbols: targets.iter().map(|s| s.to_string()).collect(),
        files: files.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    assert_eq!(context_pack_v3(store, &req)?, context_pack_v3(mem, &req)?);
    let rules = ArchRuleSet {
        max_file_lines: Some(4),
        ..Default::default()
    };
    assert_eq!(
        check_arch_rules(store, None, &rules)?,
        check_arch_rules(mem, None, &rules)?
    );
    assert_eq!(
        select_minimal_tests(store, &[], &req.files, None, 8)?,
        select_minimal_tests(mem, &[], &req.files, None, 8)?
    );
    let brief = ReviewBriefRequest {
        changes: req
            .files
            .into_iter()
            .map(|rel_path| ChangedRange {
                rel_path,
                old_line_start: 1,
                old_line_end: 15,
                new_line_start: 1,
                new_line_end: 15,
                kind: DiffChangeKind::Modified,
            })
            .collect(),
        ..Default::default()
    };
    assert_eq!(
        review_brief(store, None, &brief)?,
        review_brief(mem, None, &brief)?
    );
    Ok(())
}

fn helper_target(g: &CodeGraph) -> Result<Option<String>> {
    let edges = g.callees("entry", 1, 10)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    assert_eq!(edges, snap.callees("entry", 1, 10));
    assert_eq!(g.callers("helper", 1, 10)?, snap.callers("helper", 1, 10));
    Ok(edges
        .iter()
        .find(|e| e.dst_name == "helper")
        .ok_or("missing call")?
        .dst_symbol_id
        .clone())
}

#[test]
fn scenario_c_transfer_isolation_gc() -> Result {
    let tmp = TempRoot::new("transfer")?;
    let root = tmp.path.join("repo");
    let hub = tmp.path.join("hub");
    fs::create_dir_all(&hub)?;
    write_file(&root.join("a.rs"), "pub fn base_entry() {}")?;
    write_file(&root.join("b.rs"), "pub fn base_helper() {}")?;
    init_and_commit(&root, "base")?;
    let (mut base, _) = sync_timed(&hub, &root)?;
    let db = base.db_path().to_owned();
    let [w1, w2, w3] = ["one", "two", "three"].map(|n| tmp.path.join(n));
    let helper = "pub fn helper() -> u32 { 1 }";
    let mut ms = Vec::new();
    for wt in [&w1, &w2, &w3] {
        add_worktree(&root, wt)?;
        write_file(&wt.join("a.rs"), "pub fn entry() { helper(); }")?;
        write_file(&wt.join("b.rs"), helper)?;
        for i in 0..24 {
            write_file(
                &wt.join(format!("extra_{i}.rs")),
                &business_content(0, i, 2),
            )?;
        }
        ms.push(sync_timed(&hub, wt)?.1);
    }
    let open = |wt: &Path| -> Result<CodeGraph> {
        CodeGraph::open_readonly_offline(&hub, &Identity::bind(wt)?)?
            .ok_or_else(|| "missing graph".into())
    };
    let first = open(&w1)?;
    let second = open(&w2)?;
    let third = open(&w3)?;
    let old = helper_target(&first)?.ok_or("unresolved helper")?;
    assert_eq!(scalar(&db, "SELECT count(*) FROM cg_wt_shares")?, 78);
    assert_eq!(helper_target(&second)?.as_deref(), Some(old.as_str()));
    fs::remove_file(w2.join("b.rs"))?;
    ms.push(sync_timed(&hub, &w2)?.1);
    assert_eq!(helper_target(&second)?, None);
    assert_eq!(helper_target(&first)?.as_deref(), Some(old.as_str()));
    assert_eq!(helper_target(&third)?.as_deref(), Some(old.as_str()));
    write_file(&w2.join("b.rs"), helper)?;
    ms.push(sync_timed(&hub, &w2)?.1);
    assert_eq!(helper_target(&second)?.as_deref(), Some(old.as_str()));
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) FROM cg_edges WHERE worktree_id='w2' AND src_rel_path='a.rs'"
        )?,
        0
    );
    write_file(&w1.join("b.rs"), "pub fn helper() -> u32 { 2 }")?;
    ms.push(sync_timed(&hub, &w1)?.1);
    let new = helper_target(&first)?.ok_or("modified helper")?;
    assert_ne!(new, old);
    assert_eq!(helper_target(&second)?.as_deref(), Some(old.as_str()));
    assert_eq!(helper_target(&third)?.as_deref(), Some(old.as_str()));
    write_file(&w1.join("b.rs"), helper)?;
    ms.push(sync_timed(&hub, &w1)?.1);
    assert_eq!(helper_target(&first)?.as_deref(), Some(old.as_str()));
    write_file(&w1.join("b.rs"), "pub fn helper() -> u32 { 2 }")?;
    fs::remove_file(w1.join("a.rs"))?;
    ms.push(sync_timed(&hub, &w1)?.1);
    let changed = first.search("helper", None, None, 10)?;
    assert!(changed.iter().any(|s| s.name == "helper" && s.id != old));
    assert!(
        first
            .search("entry", None, None, 10)?
            .iter()
            .all(|s| s.name != "entry")
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT deleted FROM cg_files WHERE worktree_id='w1' AND rel_path='a.rs'"
        )?,
        1
    );
    let before = fs::metadata(&db)?.len();
    fs::remove_dir_all(&w1)?;
    let keep = ["w2".to_string(), "w3".to_string()].into();
    assert_eq!(base.prune_worktrees(&keep)?, 1);
    for g in [&second, &third] {
        assert_eq!(helper_target(g)?.as_deref(), Some(old.as_str()));
        parity(g, &["entry", "helper"], &["a.rs", "b.rs"])?;
    }
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) FROM cg_wt_shares sh WHERE NOT EXISTS(SELECT 1 FROM cg_files f WHERE f.worktree_id=sh.source_wt AND f.rel_path=sh.rel_path)"
        )?,
        0
    );
    fs::remove_dir_all(&w2)?;
    fs::remove_dir_all(&w3)?;
    assert_eq!(base.prune_worktrees(&Default::default())?, 2);
    for table in [
        "cg_files",
        "cg_symbols",
        "cg_symbol_keys",
        "cg_edges",
        "cg_type_facts",
        "cg_contract_sites",
        "cg_decl_facts",
        "cg_wt_shares",
    ] {
        assert_eq!(
            scalar(
                &db,
                &format!("SELECT count(*) FROM {table} WHERE worktree_id<>''")
            )?,
            0,
            "{table}"
        );
    }
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) FROM cg_meta WHERE key GLOB '*:s[1-9]*'"
        )?,
        0
    );
    let after = fs::metadata(&db)?.len();
    println!(
        "C sync_ms={ms:?} before={before} after={after} freelist={}",
        scalar(&db, "PRAGMA freelist_count")?
    );
    assert!(after < before);
    assert_eq!(scalar(&db, "PRAGMA freelist_count")?, 0);
    Ok(())
}

#[test]
fn scenario_c_legacy_v3() -> Result {
    let tmp = TempRoot::new("legacy")?;
    let root = tmp.path.join("repo");
    let hub = tmp.path.join("hub");
    let wt = tmp.path.join("wt");
    fs::create_dir_all(&hub)?;
    write_file(&root.join("a.rs"), "pub fn entry() { helper(); }")?;
    write_file(&root.join("b.rs"), "pub fn helper() {}")?;
    init_and_commit(&root, "base")?;
    add_worktree(&root, &wt)?;
    write_file(&wt.join("b.rs"), "\npub fn helper() {}")?;
    let db = sync_timed(&hub, &wt)?.0.db_path().to_owned();
    Connection::open(&db)?.execute_batch("DROP TABLE cg_wt_shares")?;
    let before = fs::metadata(&db)?;
    assert!(sidecars_of(&db).is_empty());
    for (dir, line) in [(&root, 1), (&wt, 2)] {
        let g = CodeGraph::open_readonly_offline(&hub, &Identity::bind(dir)?)?
            .ok_or("missing legacy graph")?;
        let hit = g
            .search("helper", None, None, 10)?
            .into_iter()
            .find(|s| s.name == "helper")
            .ok_or("helper")?;
        assert_eq!(hit.line_start, line);
        assert_eq!(helper_target(&g)?, Some(hit.id));
        parity(&g, &["entry", "helper"], &["a.rs", "b.rs"])?;
        assert!(sidecars_of(&db).is_empty());
        assert_eq!(fs::metadata(&db)?.modified()?, before.modified()?);
        assert_eq!(fs::metadata(&db)?.len(), before.len());
    }
    println!(
        "C legacy bytes={} sidecars={:?}",
        before.len(),
        sidecars_of(&db)
    );
    sync_timed(&hub, &wt)?;
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) FROM sqlite_master WHERE name IN ('cg_wt_shares','idx_cg_wt_shares_source')"
        )?,
        2
    );
    Ok(())
}

#[test]
fn scenario_c_last_target_release_preserves_unsynced_borrower() -> Result {
    let tmp = TempRoot::new("last_target")?;
    let root = tmp.path.join("repo");
    let hub = tmp.path.join("hub");
    fs::create_dir_all(&hub)?;
    write_file(&root.join("a.rs"), "pub fn base_entry() {}")?;
    write_file(&root.join("b.rs"), "pub fn helper() {}")?;
    init_and_commit(&root, "base")?;
    let mut base = sync_timed(&hub, &root)?.0;
    let [one, two, three] = ["one", "two", "three"].map(|n| tmp.path.join(n));
    for dir in [&one, &two, &three] {
        add_worktree(&root, dir)?;
        write_file(&dir.join("a.rs"), "pub fn entry() { helper(); }")?;
        if dir != &three {
            write_file(&dir.join("b.rs"), "pub fn helper() { let n=3; }")?;
        }
        sync_timed(&hub, dir)?;
    }
    let g = sync_timed(&hub, &three)?.0;
    let id = helper_target(&g)?.ok_or("inherited target")?;
    assert_eq!(
        scalar(
            g.db_path(),
            "SELECT count(*) FROM cg_edges WHERE worktree_id='w3'"
        )?,
        0
    );
    base.prune_worktrees(&["w3".into()].into())?;
    assert_eq!(helper_target(&g)?, Some(id));
    Ok(())
}

#[test]
fn rebound_child_preserves_grandchild_search() -> Result {
    let tmp = TempRoot::new("family")?;
    let root = tmp.path.join("repo");
    let hub = tmp.path.join("hub");
    let wt = tmp.path.join("wt");
    fs::create_dir_all(&hub)?;
    let child = r#"import { Parent } from "./a"; export class Child implements Parent {}"#;
    write_file(&root.join("a.ts"), "export interface Parent {}")?;
    write_file(&root.join("b.ts"), child)?;
    write_file(
        &root.join("c.ts"),
        r#"import { Child } from "./b"; export class GrandChild extends Child {}"#,
    )?;
    init_and_commit(&root, "base")?;
    sync_timed(&hub, &root)?;
    add_worktree(&root, &wt)?;
    write_file(&wt.join("b.ts"), &format!("// shifted\n{child}"))?;
    let g = sync_timed(&hub, &wt)?.0;
    assert_eq!(
        scalar(
            g.db_path(),
            "SELECT count(*) FROM cg_edges WHERE worktree_id='w1' AND src_rel_path='c.ts'"
        )?,
        0
    );
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let hits = g.search("Parent", None, None, 10)?;
    assert!(
        hits.iter().any(|s| s.name == "GrandChild"),
        "missing GrandChild"
    );
    assert_eq!(hits, snap.search("Parent", None, None, 10));
    Ok(())
}

#[test]
fn orphan_target_removed_after_base_rename() -> Result {
    let tmp = TempRoot::new("orphan_rename")?;
    let root = tmp.path.join("repo");
    let hub = tmp.path.join("hub");
    fs::create_dir_all(&hub)?;
    write_file(&root.join("a.rs"), "pub fn base_entry() {}")?;
    write_file(&root.join("b.rs"), "pub fn helper() {}")?;
    init_and_commit(&root, "base")?;
    sync_timed(&hub, &root)?;
    let [one, two, three] = ["one", "two", "three"].map(|n| tmp.path.join(n));
    for dir in [&one, &two, &three] {
        add_worktree(&root, dir)?;
        write_file(&dir.join("a.rs"), "pub fn entry() { helper(); }")?;
        if dir != &three {
            write_file(&dir.join("b.rs"), "pub fn helper() { let n = 3; }")?;
        }
        sync_timed(&hub, dir)?;
    }
    fs::remove_dir_all(one)?;
    fs::remove_dir_all(two)?;
    write_file(&root.join("b.rs"), "pub fn renamed() {}")?;
    sync_timed(&hub, &root)?;
    let g = CodeGraph::open_readonly_offline(&hub, &Identity::bind(&three)?)?
        .ok_or("missing borrower")?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let hits = g.callers("helper", 1, 10)?;
    assert_eq!(
        scalar(
            g.db_path(),
            "SELECT count(*) FROM cg_edges e WHERE e.dst_symbol_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM cg_symbols s WHERE s.id=e.dst_symbol_id)"
        )?,
        0
    );
    assert_eq!(hits, snap.callers("helper", 1, 10));
    assert!(hits.iter().any(|e| e.src_name == "entry"));
    assert!(
        hits.iter()
            .all(|e| e.dst_symbol_id.is_none() && e.dst_rel_path.is_none())
    );
    Ok(())
}
