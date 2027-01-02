use super::{
    MemoryBudget, MemoryPermit,
    csr::{self, Csr, EXTERNAL, EdgeRecord, NONE, REBOUND, lexemes},
};
use crate::{
    BloatReport, BloatThresholds, EdgeHit, ImpactReport, ModuleCycle, ModuleSummary,
    ProjectSkeleton, RustGraph, RustGraphStatus, SymbolHit,
    census::module_bucket_for_path,
    query::{
        LangFamily, priority,
        walk::{self, is_type},
    },
    schema::sqlite_err,
    store::{scope_key, split_identifier_tokens},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    mem::size_of_val,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};
use t3_core::T3Result;

#[derive(PartialEq, Eq, serde::Serialize)]
pub(super) struct ResidentStamp {
    active_worktree_id: String,
    fts_external: bool,
    db_path: PathBuf,
    meta: String,
    tables: u32,
    base_generation: i64,
    stale: bool,
}
impl ResidentStamp {
    pub(super) fn precedes(&self, published: &Self) -> bool {
        self.db_path == published.db_path && self.base_generation < published.base_generation
    }

    pub fn load(g: &RustGraph) -> T3Result<Self> {
        let _snap = g.read_snapshot()?;
        let wt = g.storage_wt();
        // A single SQLite statement sees one committed generation, even outside a build.
        let tables: u32 = g
            .conn
            .prepare_cached(
                "SELECT coalesce(sum(CASE name
 WHEN 'cg_meta' THEN 1 WHEN 'cg_module_deps' THEN 2 WHEN 'cg_edge_sites' THEN 4
 WHEN 'cg_wt_shares' THEN 8 WHEN 'cg_cochange' THEN 16 WHEN 'cg_symbols_fts_tokens' THEN 32
 WHEN 'cg_pagerank' THEN 64 WHEN 'cg_type_facts' THEN 128 WHEN 'cg_contract_sites' THEN 256 WHEN 'cg_symbols_fts' THEN 512 WHEN 'cg_decl_facts' THEN 1024 WHEN 'cg_symbol_docs' THEN 2048
 ELSE 0 END),0) FROM sqlite_master WHERE type='table'",
            )
            .and_then(|mut q| q.query_row([], |r| r.get(0)))
            .map_err(sqlite_err)?;
        let (meta, base_generation) = if tables & 1 != 0 {
            g.conn
                .prepare_cached(
                    "SELECT json_group_object(key,value),
                    coalesce(max(CASE WHEN key='base_sync_gen' THEN CAST(value AS INTEGER) END),0)
                    FROM cg_meta WHERE key IN
 ('schema_version','base_sync_gen','last_sync_ms','base_edge_count','base_git_head',?1,?2,?3,?4,?5,
 'cochange_version','cochange_input','cochange_complete',?6,?7,?8,?9,?10,?11)",
                )
                .map_err(sqlite_err)?
                .query_row(
                    [
                        format!("wt_base_sync_gen:{wt}"),
                        format!("wt_git_head:{wt}"),
                        scope_key("pagerank_graph_hash", &wt),
                        scope_key("extractor_version", &wt),
                        scope_key("edge_resolver_version", &wt),
                        scope_key("cochange_version", &wt),
                        scope_key("cochange_input", &wt),
                        scope_key("cochange_complete", &wt),
                        scope_key("extractor_rev", &wt),
                        scope_key("doc_version", &wt),
                        scope_key("test_scope_version", &wt),
                    ],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(sqlite_err)?
        } else {
            (String::new(), 0)
        };
        Ok(Self {
            base_generation,
            tables,
            db_path: g.db_path.clone(),
            active_worktree_id: wt,
            fts_external: g.fts_external(),
            meta,
            stale: g.lock_busy,
        })
    }
}

/// A read handle owns immutable graph data and generation-local query caches.
pub struct GraphSnapshot {
    pub(crate) project_root: std::path::PathBuf,
    pub(super) csr: Csr,
    modules: Box<[ModuleSummary]>,
    hub_symbols: Box<[String]>,
    hub_positions: Box<[u32]>,
    module_deps: Box<[(String, String, u32)]>,
    has_module_deps: bool,
    pub(crate) has_fts: bool,
    status: RustGraphStatus,
    file_sizes: Box<[u64]>,
    dup_groups: Box<[csr::DupGroup]>,
    cycles_cache: OnceLock<Vec<ModuleCycle>>,
    bloat_default_cache: OnceLock<BloatReport>,
    bloat_custom_cache: Mutex<HashMap<BloatThresholds, BloatReport>>,
    pub(super) stamp: ResidentStamp,
    pub(super) _permit: MemoryPermit,
}

fn summaries(csr: &Csr, deps: &[(String, String, u32)]) -> Box<[ModuleSummary]> {
    let mut modules = HashMap::new();
    for f in &csr.files {
        let name = csr.text(f.module_str);
        let m = modules.entry(name).or_insert_with(|| ModuleSummary {
            module: name.to_owned(),
            file_count: 0,
            symbol_count: 0,
            incoming_deps: 0,
            outgoing_deps: 0,
        });
        m.file_count += 1;
        m.symbol_count += f.symbol_count;
    }

    for (src, dst, count) in deps {
        if let Some(m) = modules.get_mut(src.as_str()) {
            m.outgoing_deps += count;
        }
        if let Some(m) = modules.get_mut(dst.as_str()) {
            m.incoming_deps += count;
        }
    }
    let mut modules: Vec<_> = modules.into_values().collect();
    modules.sort_unstable_by(|a, b| {
        b.symbol_count
            .cmp(&a.symbol_count)
            .then(b.incoming_deps.cmp(&a.incoming_deps))
            .then_with(|| a.module.cmp(&b.module))
    });
    modules.into_boxed_slice()
}

fn oversized(
    csr: &Csr,
    metric: impl Fn(&csr::SymbolRecord) -> u32,
    threshold: u32,
) -> Vec<crate::OversizedSymbolSignal> {
    let mut matches: Vec<_> =
        csr.symbols
            .iter()
            .enumerate()
            .filter_map(|(node, s)| {
                let value = metric(s);
                (value >= threshold && matches!(csr.text(s.kind_str), "function" | "method"))
                    .then_some((
                        std::cmp::Reverse(value),
                        csr.text(csr.files[s.file as usize].path_str),
                        s.line_start,
                        csr.text(s.qname_str),
                        node,
                    ))
            })
            .collect();
    matches.sort_unstable();
    matches
        .into_iter()
        .take(25)
        .map(|(_, path, _, _, node)| {
            let s = &csr.symbols[node];
            crate::OversizedSymbolSignal {
                qualified_name: csr.text(s.qname_str).to_owned(),
                rel_path: path.to_owned(),
                line_start: s.line_start,
                line_span: s.line_span,
                param_count: s.param_count,
            }
        })
        .collect()
}

pub(crate) fn build(
    g: &RustGraph,
    budget: &MemoryBudget,
    reserve: impl Fn(usize) -> Option<MemoryPermit>,
) -> T3Result<Option<Arc<GraphSnapshot>>> {
    g.publication.finish();
    build_inner(g, budget, reserve, None, true).map(|(snapshot, _)| snapshot)
}

pub(crate) fn publish(g: &RustGraph, dir: &t3_core::SafePathGuard) {
    let budget = MemoryBudget::default();
    let _ = build_inner(g, &budget, |n| budget.try_acquire(n), Some(dir), false);
}

pub(crate) fn publish_and_retain(
    g: &RustGraph,
    dir: &t3_core::SafePathGuard,
    budget: &MemoryBudget,
    reserve: impl Fn(usize) -> Option<MemoryPermit>,
) -> T3Result<Option<Arc<GraphSnapshot>>> {
    g.publication.finish();
    let (snapshot, disk_published) = build_inner(g, budget, reserve, Some(dir), true)?;
    if snapshot.is_none() && !disk_published {
        publish(g, dir);
    }
    Ok(snapshot)
}

fn build_inner(
    g: &RustGraph,
    budget: &MemoryBudget,
    reserve: impl Fn(usize) -> Option<MemoryPermit>,
    writer: Option<&t3_core::SafePathGuard>,
    retain: bool,
) -> T3Result<(Option<Arc<GraphSnapshot>>, bool)> {
    let _read = g.read_snapshot()?;
    let max = budget.max_bytes().min(u32::MAX as usize);
    let base = size_of::<GraphSnapshot>() + 2 * size_of::<usize>();
    if base > max {
        return Ok((None, false));
    }
    let stamp = ResidentStamp::load(g)?;
    let wt = stamp.active_worktree_id.as_str();
    let scope = crate::store::scope::VisibleScope::for_conn(&g.conn, wt)?;
    let capabilities = crate::store::side_table_capabilities(&g.conn, wt)?;
    let has_module_deps = stamp.tables & 2 != 0;
    let cached_edges: Option<u32> = if wt.is_empty() && capabilities.2 && has_module_deps {
        g.conn
            .query_row(
                "SELECT (SELECT CAST(value AS INTEGER) FROM cg_meta WHERE key='base_edge_count')",
                [],
                |r| r.get(0),
            )
            .map_err(sqlite_err)?
    } else {
        None
    };
    // Reserve before decoding records, so a concurrent pool load sees
    // this build's lower bound without a second scan of the edge table.
    let counts = format!(
        "SELECT (SELECT count(*) FROM cg_files WHERE {}),
                (SELECT count(*) FROM cg_symbols WHERE {})",
        scope.file_visible("cg_files", 1, true),
        scope.symbol_visible("cg_symbols", 1)
    );
    let (file_count, symbol_count): (u32, u32) = g
        .conn
        .query_row(&counts, [wt], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(sqlite_err)?;
    let edge_hint = cached_edges.unwrap_or_default() as usize;
    let minimum = base
        + file_count as usize * (size_of::<csr::FileRecord>() + size_of::<u64>())
        + symbol_count as usize * 68
        + edge_hint * 36;
    if minimum > max {
        return Ok((None, false));
    }
    let Some(mut permit) = reserve(minimum) else {
        return Ok((None, false));
    };
    let mut grow = |n: usize| {
        n <= max - base && (n + base <= permit.bytes || permit.resize(n + base, &reserve))
    };
    let header = csr::cache::header(
        g,
        &stamp,
        (file_count, symbol_count, edge_hint),
        capabilities,
    );
    let cached = header
        .as_ref()
        .and_then(|key| csr::cache::read(g, key, max, &mut grow));
    let loaded = if let Some(value) = cached {
        value
    } else {
        let Some(value) = csr::load(
            g,
            (file_count as usize, symbol_count as usize, edge_hint),
            capabilities,
            has_module_deps,
            &mut grow,
        )?
        else {
            return Ok((None, false));
        };

        if let (Some(dir), Some(key)) = (writer, header) {
            csr::cache::publish(dir, key, &value);
        }
        value
    };
    if !retain {
        return Ok((None, true));
    }
    let csr::Loaded {
        csr,
        file_sizes,
        dup_groups,
        hub_symbols,
        hub_positions,
        visible_edges,
    } = loaded;
    let csr_bytes = csr.bytes();
    if !grow(csr_bytes) {
        return Ok((None, true));
    }
    let has_fts = stamp.tables & 512 != 0;

    let module_deps: Box<[(String, String, u32)]> = if has_module_deps {
        let mut stmt = g
            .conn
            .prepare(
                "SELECT src_module, dst_module, edge_count \
                 FROM cg_module_deps WHERE worktree_id = ?1 \
                 ORDER BY src_module ASC, dst_module ASC",
            )
            .map_err(sqlite_err)?;
        let rows: Vec<(String, String, u32)> = stmt
            .query_map([wt], |r| {
                let count = u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0);
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, count))
            })
            .map_err(sqlite_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_err)?;
        rows.into_boxed_slice()
    } else {
        Box::default()
    };

    let modules = summaries(&csr, &module_deps);
    let mut languages = BTreeMap::<String, u32>::new();
    for file in &csr.files {
        let lang = csr.text(file.lang_str);
        if !lang.is_empty() {
            *languages.entry(lang.to_owned()).or_default() += 1;
        }
    }
    let edge_count = cached_edges.unwrap_or(visible_edges);
    let meta = crate::store::scope::SnapshotStamp::load(&g.conn, wt)?;
    let status = RustGraphStatus {
        ok: true,
        available: true,
        stale: g.lock_busy || meta.stale(wt),
        schema_version: meta.schema_version,
        db_path: g.db_path.to_string_lossy().into_owned(),
        canonical_slug: g.canonical_slug.clone(),
        is_linked_worktree: g.is_linked_worktree,
        worktree_id: g.public_worktree_id.clone(),
        indexed_head: meta.indexed_head,
        file_count,
        symbol_count,
        edge_count,
        module_count: u32::try_from(modules.len()).unwrap_or(u32::MAX),
        cycle_count: 0,
        languages,
    };
    let mut bytes = base
        + csr_bytes
        + stamp.meta.capacity()
        + stamp.active_worktree_id.capacity()
        + stamp.db_path.capacity()
        + status.db_path.capacity()
        + status.canonical_slug.capacity()
        + status.worktree_id.capacity()
        + status.indexed_head.capacity();
    // BTreeMap does not expose node capacity. Charge a full node per language.
    bytes += status
        .languages
        .keys()
        .map(|k| k.capacity() + 512)
        .sum::<usize>();
    bytes += size_of_val(&*hub_positions);
    bytes += size_of_val(&*modules)
        + size_of_val(&*hub_symbols)
        + size_of_val(&*module_deps)
        + modules.iter().map(|m| m.module.capacity()).sum::<usize>()
        + hub_symbols.iter().map(String::capacity).sum::<usize>()
        + module_deps
            .iter()
            .map(|(s, d, _)| s.capacity() + d.capacity())
            .sum::<usize>()
        + g.project_root.as_os_str().len()
        + size_of_val(&*file_sizes)
        + size_of_val(&*dup_groups)
        + dup_groups
            .iter()
            .map(|(h, n)| h.len() + size_of_val(&**n))
            .sum::<usize>();
    if bytes > max || !permit.resize(bytes, &reserve) {
        return Ok((None, true));
    };
    Ok((
        Some(Arc::new(GraphSnapshot {
            project_root: g.project_root.clone(),
            csr,
            modules,
            hub_symbols,
            hub_positions,
            module_deps,
            has_module_deps,
            has_fts,
            status,
            file_sizes,
            dup_groups,
            cycles_cache: OnceLock::new(),
            bloat_default_cache: OnceLock::new(),
            bloat_custom_cache: Mutex::default(),
            stamp,
            _permit: permit,
        })),
        true,
    ))
}

fn owner(s: &str) -> Option<&str> {
    s.rsplit_once("::")
        .or_else(|| s.rsplit_once('.'))
        .map(|p| p.0)
}
impl GraphSnapshot {
    pub fn managed_bytes(&self) -> usize {
        self._permit.bytes
    }
    pub fn status(&self) -> RustGraphStatus {
        RustGraphStatus {
            cycle_count: self.cached_cycles().len(),
            ..self.status.clone()
        }
    }
    fn cached_cycles(&self) -> &Vec<ModuleCycle> {
        self.cycles_cache.get_or_init(|| {
            let mut adj = BTreeMap::<&str, Vec<&str>>::new();
            for (src, dst, _) in &self.module_deps {
                adj.entry(src).or_default().push(dst);
                adj.entry(dst).or_default();
            }
            crate::query::tarjan_scc(&adj)
        })
    }
    fn compute_bloat(&self, t: BloatThresholds) -> BloatReport {
        let csr = &self.csr;
        let mut files: Vec<_> = csr
            .files
            .iter()
            .zip(&self.file_sizes)
            .filter(|(f, _)| f.line_count >= t.file_lines)
            .map(|(f, &size)| (std::cmp::Reverse(f.line_count), csr.text(f.path_str), size))
            .collect();
        files.sort_unstable();
        BloatReport {
            oversized_files: files
                .into_iter()
                .take(25)
                .map(|(std::cmp::Reverse(line_count), path, size_bytes)| {
                    crate::OversizedFileSignal {
                        rel_path: path.into(),
                        line_count,
                        size_bytes,
                    }
                })
                .collect(),
            duplicate_wheels: csr::duplicates(&self.dup_groups, csr),
            module_cycles: self.detect_cycles(),
            oversized_functions: oversized(csr, |s| s.line_span, t.func_lines),
            high_param_functions: oversized(csr, |s| s.param_count, t.param_count),
        }
    }
    pub fn bloat_signals(&self) -> BloatReport {
        self.bloat_default_cache
            .get_or_init(|| self.compute_bloat(BloatThresholds::DEFAULT))
            .clone()
    }
    pub fn bloat_signals_with_thresholds(&self, t: BloatThresholds) -> BloatReport {
        if t == BloatThresholds::DEFAULT {
            return self.bloat_signals();
        }
        let mut cache = self
            .bloat_custom_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(report) = cache.get(&t) {
            return report.clone();
        }
        if cache.len() >= 16 {
            cache.clear()
        }
        cache
            .entry(t)
            .or_insert_with(|| self.compute_bloat(t))
            .clone()
    }
    pub fn detect_cycles(&self) -> Vec<ModuleCycle> {
        self.cached_cycles().clone()
    }
    pub(crate) fn symbols_in_file(&self, rel_path: &str) -> Vec<SymbolHit> {
        let Some(path_str) = self.csr.find(rel_path) else {
            return Vec::new();
        };
        let nodes = self.csr.by_file.get(path_str);
        let mut hits: Vec<SymbolHit> = nodes
            .iter()
            .filter_map(|&node| self.csr.hit(node))
            .collect();
        crate::context::sort_file_symbols(&mut hits);
        hits
    }
    pub(crate) fn file_lines(&self) -> BTreeMap<String, u32> {
        self.csr
            .files
            .iter()
            .map(|f| (self.csr.text(f.path_str).to_owned(), f.line_count))
            .collect()
    }
    pub(crate) fn annotated_tests(&self, path: &str) -> HashSet<String> {
        let c = &self.csr;
        c.find(path)
            .map(|id| c.by_file.get(id))
            .into_iter()
            .flatten()
            .map(|&node| &c.symbols[node as usize])
            .filter(|s| crate::context::test_select::test_attribute(c.text(s.sig_str)))
            .map(|s| c.text(s.id_str).to_owned())
            .collect()
    }
    pub(crate) fn test_importers(&self, targets: &[&str]) -> Vec<(String, String)> {
        let mut hits = BTreeSet::new();
        for &path in targets {
            if let Some(files) = self
                .csr
                .find(path)
                .map(|id| self.csr.test_imports_by_dst.get(id))
            {
                for &file in files {
                    hits.insert((
                        self.csr
                            .text(self.csr.files[file as usize].path_str)
                            .to_owned(),
                        path.to_owned(),
                    ));
                }
            }
        }
        hits.into_iter().collect()
    }

    pub(crate) fn file_languages(&self) -> Vec<(String, String)> {
        let mut files: Vec<(String, String)> = self
            .csr
            .files
            .iter()
            .map(|f| {
                (
                    self.csr.text(f.path_str).to_owned(),
                    self.csr.text(f.lang_str).to_owned(),
                )
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }
    pub(crate) fn module_dependencies(&self) -> Vec<(String, String, u32)> {
        self.module_deps.to_vec()
    }
    pub(crate) const fn has_module_deps_table(&self) -> bool {
        self.has_module_deps
    }
    pub(crate) fn exported_symbols_by_module(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut by_module: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for idx in 0..self.csr.symbols.len() {
            let Ok(node) = u32::try_from(idx) else {
                break;
            };
            let Some(hit) = self.csr.hit(node) else {
                continue;
            };
            if hit.is_exported {
                let bucket = module_bucket_for_path(&hit.rel_path);
                by_module
                    .entry(bucket)
                    .or_default()
                    .insert(hit.qualified_name);
            }
        }
        by_module
    }
    pub fn project_skeleton(&self, max_modules: usize, max_hubs: usize) -> ProjectSkeleton {
        ProjectSkeleton {
            total_files: self.status.file_count,
            total_symbols: self.status.symbol_count,
            total_edges: self.status.edge_count,
            cycle_count: self.cached_cycles().len(),
            top_modules: self.modules.iter().take(max_modules).cloned().collect(),
            hub_symbols: self
                .hub_symbols
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    self.hub_positions
                        .get(*i)
                        .is_none_or(|&p| p as usize <= max_hubs.saturating_mul(16).max(384))
                })
                .take(max_hubs)
                .map(|(_, s)| s.clone())
                .collect(),
        }
    }
    pub fn callers(&self, target: &str, depth: usize, limit: usize) -> Vec<EdgeHit> {
        self.traverse(target.trim(), depth, limit, true, None)
    }
    pub fn callees(&self, target: &str, depth: usize, limit: usize) -> Vec<EdgeHit> {
        self.traverse(target.trim(), depth, limit, false, None)
    }
    pub fn impact(&self, target: &str, depth: usize) -> ImpactReport {
        let target = target.trim();
        let seeds = self.csr.seeds(target);
        let matched_symbols: Vec<_> = seeds.iter().filter_map(|&n| self.csr.hit(n)).collect();
        let affected_symbols = self.traverse(target, depth, 80, true, Some(&seeds));
        walk::report(
            target,
            depth.clamp(1, 4) as u32,
            matched_symbols,
            affected_symbols,
        )
    }
    pub(crate) fn impact_bounded(
        &self,
        target: &str,
        depth: usize,
        max_edges: usize,
    ) -> (ImpactReport, bool) {
        let target = target.trim();
        let seeds = self.csr.seeds(target);
        let matched_symbols: Vec<_> = seeds.iter().filter_map(|&n| self.csr.hit(n)).collect();
        let probe_limit = max_edges.saturating_add(1);
        let (mut affected_symbols, mut traversal_capped) =
            self.traverse_with_limit(target, depth, probe_limit, probe_limit, true, Some(&seeds));
        if affected_symbols.len() > max_edges {
            traversal_capped = true;
            affected_symbols.truncate(max_edges);
        }
        (
            walk::report(
                target,
                depth.clamp(1, 4) as u32,
                matched_symbols,
                affected_symbols,
            ),
            traversal_capped,
        )
    }
    fn traverse(
        &self,
        target: &str,
        depth: usize,
        limit: usize,
        incoming: bool,
        impact: Option<&[u32]>,
    ) -> Vec<EdgeHit> {
        self.traverse_with_limit(target, depth, limit.clamp(1, 100), 100, incoming, impact)
            .0
    }
    fn traverse_with_limit(
        &self,
        target: &str,
        depth: usize,
        limit: usize,
        step_limit: usize,
        incoming: bool,
        impact: Option<&[u32]>,
    ) -> (Vec<EdgeHit>, bool) {
        if target.is_empty() {
            return (Vec::new(), false);
        }
        let c = &self.csr;
        let mut walk = walk::Walk::new(limit);
        let prefer_prod = impact.is_none() && !priority::wants_tests(target);
        let depth = depth.clamp(1, 4) as u32;
        let resolved;
        let seeds = if let Some(s) = impact {
            s
        } else {
            resolved = c.seeds(target);
            &resolved
        };

        let mut seen = HashSet::new();
        let mut covered = HashSet::new();
        for &n in seeds {
            walk.seed(n, ());
            if let Some(s) = c.symbols.get(n as usize)
                && is_type(c.text(s.kind_str))
            {
                covered.insert((s.file, c.text(s.qname_str)));
            }
        }
        if seeds.is_empty() && incoming {
            walk.seed(NONE, ());
        }
        while let Some((n, (), d)) = walk.pop(depth) {
            if impact.is_some()
                && d == 0
                && walk.count() < 200
                && let Some(s) = c.symbols.get(n as usize)
                && is_type(c.text(s.kind_str))
                && let Some(f) = c.files.get(s.file as usize)
            {
                let list = c.by_file.get(f.path_str);
                let mut members: Vec<_> = list
                    .iter()
                    .filter_map(|&id| {
                        let m = c.symbols.get(id as usize)?;
                        (matches!(c.text(m.kind_str), "function" | "method")
                            && owner(c.text(m.qname_str)) == Some(c.text(s.qname_str)))
                        .then_some((m.line_start, id))
                    })
                    .collect();
                members.sort_by_key(|m| m.0);
                for (_, id) in members.into_iter().take(80) {
                    walk.member(id, ());
                }
            }
            let (step_edges, step_truncated) =
                c.step_limited(n, target, incoming, step_limit, prefer_prod);
            walk.truncated |= step_truncated;
            for (id, reference, line) in step_edges.into_iter().flat_map(|(id, reference)| {
                std::iter::once(c.edges[id as usize].line)
                    .chain(c.sites.get(&id).into_iter().flat_map(|v| v.iter().copied()))
                    .map(move |line| (id, reference, line))
            }) {
                let Some(e) = c.edges.get(id as usize) else {
                    continue;
                };
                let src = c.symbols.get(e.src_node as usize);
                let Some(file) = c.files.get(e.src_file as usize) else {
                    continue;
                };
                let name = c.text(src.map_or(file.path_str, |s| s.qname_str));
                let kind = if reference { "references" } else { e.kind() };
                if impact.is_some() {
                    if !walk::follows(name, c.text(file.path_str), kind, d) {
                        continue;
                    }
                    if matches!(kind, "extends" | "implements") {
                        covered.insert((e.src_file, name));
                    } else if kind == "calls"
                        && owner(name).is_some_and(|o| covered.contains(&(e.src_file, o)))
                    {
                        continue;
                    }
                }
                let dst_name = if kind == "calls" {
                    e.dst_qname_str
                } else {
                    e.dst_name_str
                };
                let src_id = src
                    .map(|s| s.id_str)
                    .or_else(|| c.anchors.get(&e.src_file).copied())
                    .unwrap_or(NONE);
                if !seen.insert((src_id, e.dst_node_or_none, dst_name, kind, line)) {
                    continue;
                }
                let next = if incoming {
                    e.src_node
                } else {
                    e.dst_node_or_none
                };
                let edge = EdgeHit {
                    depth: d + 1,
                    edge_kind: kind.into(),
                    src_symbol_id: c.text(src_id).into(),
                    src_name: name.into(),
                    src_rel_path: c.text(file.path_str).into(),
                    dst_name: c.text(dst_name).into(),
                    dst_symbol_id: c
                        .symbols
                        .get(e.dst_node_or_none as usize)
                        .map(|s| c.text(s.id_str).into()),
                    dst_rel_path: (e.dst_rel_str != NONE).then(|| c.text(e.dst_rel_str).into()),
                    line,
                    confidence: f64::from(e.conf_x1000) / 1000.,
                };
                let test = prefer_prod
                    && if incoming {
                        c.test_node(next) || file.flags & 1 != 0
                    } else {
                        c.test_target(e)
                    };
                if walk.push((next != NONE).then_some((next, ())), edge, test) {
                    break;
                }
            }
            walk.finish_layer(d);
        }
        walk.finish()
    }
}

impl Csr {
    fn test_target(&self, e: &EdgeRecord) -> bool {
        if e.dst_node_or_none != NONE {
            return self.test_node(e.dst_node_or_none);
        }
        let path = if e.dst_rel_str == NONE {
            ""
        } else {
            self.text(e.dst_rel_str)
        };
        priority::test_parts(path, self.text(e.dst_name_str), "")
    }

    fn test_node(&self, n: u32) -> bool {
        self.symbols.get(n as usize).is_some_and(|s| {
            priority::test_parts(
                self.text(self.files[s.file as usize].path_str),
                self.text(s.qname_str),
                self.text(s.sig_str),
            )
        })
    }
    fn seeds(&self, target: &str) -> Vec<u32> {
        self.seeds_limited(target, 24)
    }
    pub(super) fn seeds_limited(&self, target: &str, limit: usize) -> Vec<u32> {
        let Some(id) = self.find(target) else {
            return Vec::new();
        };
        let lower = target.to_ascii_lowercase();
        let mut out = Vec::new();
        if let Ok(i) = self
            .by_id
            .binary_search_by_key(&id, |&n| self.symbols[n as usize].id_str)
        {
            out.push(self.by_id[i]);
        }
        let lower_id = if lower == target {
            Some(id)
        } else {
            self.find(&lower)
        };
        for list in [
            lower_id.map(|i| self.by_name_lower.get(i)),
            lower_id.map(|i| self.by_qname_lower.get(i)),
            Some(self.by_file.get(id)),
        ]
        .into_iter()
        .flatten()
        {
            out.extend(list.iter().copied().filter(|&n| {
                let s = &self.symbols[n as usize];
                s.name_str == id || s.qname_str == id || self.files[s.file as usize].path_str == id
            }));
        }
        out.sort_unstable_by_key(|&n| {
            let s = &self.symbols[n as usize];
            let k = self.text(s.kind_str);
            (
                s.id_str != id,
                !(is_type(k) || matches!(k, "table" | "view")),
                self.text(s.id_str),
            )
        });
        out.dedup();
        out.truncate(limit);
        out
    }
    pub(super) fn lexical_incoming(
        &self,
        n: u32,
        s: &csr::SymbolRecord,
    ) -> impl Iterator<Item = u32> + '_ {
        let names = [
            Some(s.name_str),
            (s.name_str != s.qname_str).then_some(s.qname_str),
        ];
        names
            .into_iter()
            .flatten()
            .flat_map(|id| self.unresolved_by_dst_name.get(id))
            .copied()
            .filter(move |&i| self.compatible(&self.edges[i as usize], n))
    }
    fn compatible(&self, e: &EdgeRecord, node: u32) -> bool {
        if e.kind_bits & csr::VARIANT_SCOPE != 0
            || self.text(e.dst_qual_str) == "@value"
            || self.text(e.dst_qual_str).starts_with("@field")
        {
            return false;
        }
        let Some(s) = self.symbols.get(node as usize) else {
            return false;
        };
        if self.text(s.kind_str) == "field" {
            return false;
        }
        let file = &self.files[s.file as usize];
        let source = &self.files[e.src_file as usize];
        let unqualified = self.text(e.dst_qual_str).is_empty();
        if unqualified && file.flags & 1 != 0 && source.flags & 1 == 0 {
            return false;
        }
        if !crate::query::method_compatible(
            LangFamily::from_storage(self.text(source.lang_str)),
            e.kind_bits & csr::METHOD_SCOPE != 0,
            e.kind_bits & csr::METHOD_GENERIC_SCOPE != 0,
            e.src_file == s.file,
            self.text(s.kind_str) == "method",
            s.flags & 1 != 0,
        ) {
            return false;
        }
        let qual = if unqualified {
            e.dst_name_str
        } else {
            if e.dst_name_str != s.qname_str {
                return false;
            }
            e.dst_qual_str
        };
        if e.kind() == "calls"
            && self
                .imports
                .get(&(e.src_file, qual))
                .is_some_and(|&path| path != file.path_str)
        {
            return false;
        }
        let lang = self.text(file.lang_str);
        let src = self.text(self.files[e.src_file as usize].lang_str);
        matches!(e.kind(), "rpc_dispatch" | "route_handler")
            || (e.kind() == "sql_table" && lang == "sql")
            || src == lang
            || (LangFamily::from_storage(lang) != LangFamily::Other
                && LangFamily::from_storage(lang) == LangFamily::from_storage(src))
    }
    fn step_limited(
        &self,
        n: u32,
        target: &str,
        incoming: bool,
        step_limit: usize,
        prod_first: bool,
    ) -> (Vec<(u32, bool)>, bool) {
        // Record the raw probe size before traversal filters or deduplicates edges.
        let finish = |out: Vec<_>| {
            let truncated = out.len() >= step_limit;
            (out, truncated)
        };
        if incoming {
            let mut prod = Vec::new();
            let mut tests = Vec::new();
            let mut collect = |id: u32| {
                if prod_first
                    && (self.files[self.edges[id as usize].src_file as usize].flags & 1 != 0
                        || self.test_node(self.edges[id as usize].src_node))
                {
                    if tests.len() < step_limit {
                        tests.push((id, false))
                    }
                } else {
                    prod.push((id, false))
                }
                prod.len() >= step_limit
            };
            if let Some(s) = self.symbols.get(n as usize) {
                self.incoming(n)
                    .chain(self.lexical_incoming(n, s))
                    .any(collect);
            } else if let Some(id) = self
                .find(target)
                .filter(|id| self.hidden.binary_search(id).is_err())
            {
                self.by_destination
                    .get(id)
                    .iter()
                    .copied()
                    .any(&mut collect);
            }
            prod.extend(tests.into_iter().take(step_limit - prod.len()));
            return finish(prod);
        }
        let mut out = Vec::new();
        let mut tests = Vec::new();
        let mut spelling = HashMap::new();
        for i in self.adjacency(n, false) {
            let e = &self.edges[i];
            if (matches!(e.kind(), "imports" | "type_ref")
                && self.text(e.dst_qual_str) != "@dynamic")
                || e.kind_bits & EXTERNAL != 0
            {
                continue;
            }
            if e.kind() == "calls" && e.dst_node_or_none != NONE && e.kind_bits & REBOUND == 0 {
                spelling
                    .entry(e.dst_node_or_none)
                    .and_modify(|v| {
                        if *v != e.dst_name_str {
                            *v = NONE
                        }
                    })
                    .or_insert(e.dst_name_str);
            }
            if prod_first && self.test_target(e) {
                if tests.len() < step_limit {
                    tests.push((i as u32, false));
                }
                continue;
            }
            out.push((i as u32, false));
            if out.len() >= step_limit {
                break;
            }
        }
        out.extend(tests.into_iter().take(step_limit - out.len()));
        for i in 0..out.len() {
            let id = out[i].0;
            let e = &self.edges[id as usize];
            if e.kind() == "calls"
                && spelling.get(&e.dst_node_or_none) == Some(&NONE)
                && e.dst_name_str != e.dst_qname_str
            {
                out.push((id, true));
            }
        }
        finish(out)
    }
}

impl Csr {
    fn prefix(&self, prefix: &str) -> impl Iterator<Item = u32> {
        let first = self.dictionary.partition_point(|&i| self.text(i) < prefix);
        self.dictionary
            .iter()
            .skip(first)
            .copied()
            .take_while(move |&i| self.text(i).starts_with(prefix))
    }
    // Legacy FTS5 counted two unindexed columns before the weighted text fields.
    fn fts(
        &self,
        query: &str,
        exact: bool,
        symbol: bool,
        accept: impl Fn(u32) -> bool,
    ) -> Vec<(u32, f64)> {
        let terms: Vec<_> = lexemes(query)
            .filter(|s| s.len() >= 2)
            .map(str::to_lowercase)
            .collect();
        let mut ranks = HashMap::<u32, (usize, f64)>::new();
        for term in &terms {
            let mut candidates = HashSet::new();
            for id in self.prefix(term) {
                candidates.extend(self.postings.get(id).iter().copied());
            }
            let (name, qname, path, sig) = if self.fts_external {
                (8., 6., 2., 1.5)
            } else {
                (2., 1.5, 1., 1.)
            };
            let mut weighted = Vec::new();
            for n in candidates {
                let s = &self.symbols[n as usize];
                let f = &self.files[s.file as usize];
                let mut freq = 0.;
                for (field, w) in [
                    (s.name_str, name),
                    (s.qname_str, qname),
                    (f.path_str, if symbol { 0. } else { path }),
                    (s.sig_str, if exact { 0. } else { sig }),
                ] {
                    if w > 0. {
                        freq += w * lexemes(self.text(field))
                            .filter(|word| word.to_lowercase().starts_with(term))
                            .count() as f64;
                    }
                }
                if freq > 0. {
                    weighted.push((n, freq));
                }
            }
            let field = if exact {
                0
            } else if symbol {
                1
            } else {
                2
            };
            let extra = self
                .prefix(term)
                .next()
                .and_then(|id| self.extra_df.get(&(id, term.len())))
                .map_or(0, |counts| counts[field]);
            let df = weighted.len() as f64 + f64::from(extra);
            let idf = (((self.corpus_size as f64 - df + 0.5) / (df + 0.5)).ln()).max(1e-6);
            for (n, freq) in weighted {
                if !accept(n) {
                    continue;
                }
                let norm = self.doc_lengths[n as usize] as f64 / self.avg_length;
                let rank = ranks.entry(n).or_default();
                rank.0 += 1;
                rank.1 += idf * freq * 2.2 / (freq + 1.2 * (0.25 + 0.75 * norm));
            }
        }
        let mut out: Vec<_> = ranks
            .into_iter()
            .filter_map(|(n, (count, score))| {
                (!query.contains('.') || count == terms.len()).then_some((n, score))
            })
            .collect();
        out.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        out
    }
}

impl GraphSnapshot {
    pub fn search(
        &self,
        query: &str,
        lang: Option<&str>,
        kind: Option<&str>,
        limit: usize,
    ) -> Vec<SymbolHit> {
        self.search_with_mode(query, lang, kind, limit, true)
    }

    pub(crate) fn search_with_mode(
        &self,
        query: &str,
        lang: Option<&str>,
        kind: Option<&str>,
        limit: usize,
        allow_compound_fallback: bool,
    ) -> Vec<SymbolHit> {
        let q = query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let c = &self.csr;
        let limit = limit.clamp(1, 50);
        let norm = |v: Option<&str>| {
            v.map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_ascii_lowercase)
        };
        let lang = crate::query::normalize_language(lang);
        let kind = norm(kind);
        let accept = |n: u32| {
            c.symbols.get(n as usize).is_some_and(|s| {
                kind.as_ref().is_none_or(|k| c.text(s.kind_str) == k)
                    && lang
                        .as_ref()
                        .is_none_or(|l| c.text(c.files[s.file as usize].lang_str) == l)
            })
        };
        let lower = q.to_ascii_lowercase();
        let mut scores = HashMap::<u32, f64>::new();
        let prefer_prod = !priority::wants_tests(q);
        let mut counts = [0; 2];
        let mut insert = |n, score| {
            let count = &mut counts[usize::from(prefer_prod && c.test_node(n))];
            if *count < 60
                && let std::collections::hash_map::Entry::Vacant(entry) = scores.entry(n)
            {
                entry.insert(score);
                *count += 1;
            }
            counts[0] >= 60
        };
        let exact = c.find(&lower);
        for map in [&c.by_name_lower, &c.by_qname_lower] {
            if let Some(ids) = exact.map(|id| map.get(id)) {
                for &n in ids.iter() {
                    let s = &c.symbols[n as usize];
                    if accept(n)
                        && (c.text(s.name_str) == q || c.text(s.qname_str) == q)
                        && insert(n, 100.)
                    {
                        break;
                    }
                }
            }
        }
        'prefix: for id in c.prefix(&lower) {
            for &n in c.by_name_lower.get(id) {
                if accept(n) && insert(n, 50.) {
                    break 'prefix;
                }
            }
        }
        if let Some(list) = c.find(q).map(|id| c.by_destination.get(id)) {
            for e in list
                .iter()
                .map(|&i| &c.edges[i as usize])
                .filter(|e| matches!(e.kind(), "route_handler" | "sql_table") && accept(e.src_node))
                .take(50)
            {
                scores
                    .entry(e.src_node)
                    .or_insert(if e.kind() == "route_handler" {
                        100.
                    } else {
                        35.
                    });
            }
        }
        let whitespace = q.contains(char::is_whitespace);
        let exact = !whitespace && scores.values().any(|&x| x == 100.);
        if exact {
            let mut family: HashSet<_> = scores
                .iter()
                .filter_map(|(&n, &v)| (v == 100.).then_some(n))
                .collect();
            let mut queue: VecDeque<_> = family.iter().copied().collect();
            while let Some(n) = queue.pop_front() {
                for &child in c.heritage_children.get(n) {
                    if family.len() >= 512 {
                        break;
                    }
                    if family.insert(child) {
                        queue.push_back(child);
                    }
                }
            }
            let mut extra: Vec<_> = family
                .into_iter()
                .filter(|&n| accept(n) && is_type(c.text(c.symbols[n as usize].kind_str)))
                .collect();
            extra.sort_unstable_by_key(|&n| c.text(c.symbols[n as usize].id_str));
            for n in extra.into_iter().take(100) {
                scores.entry(n).or_insert(65.);
            }
        }
        let full = exact && scores.len() >= limit;
        let symbol = exact || (q.contains('.') && !whitespace);
        for (i, (n, rank)) in c
            .fts(q, exact, symbol, accept)
            .into_iter()
            .take((limit * 4).max(30))
            .enumerate()
        {
            let v = scores.entry(n).or_default();
            let boost = 30. / (1 + i) as f64 + rank.clamp(0., 20.);
            *v += if !c.tokens {
                boost
            } else if *v >= 50. {
                boost.min(49.)
            } else {
                boost * 0.75
            };
        }
        if c.tokens && !full {
            let split = split_identifier_tokens(q);
            let terms: Vec<_> = split.split_whitespace().collect();
            let component = scores.is_empty() && terms.len() == 1 && split == q && q.len() > 1;
            if component
                || terms.len() > 1
                || (terms.len() == 1
                    && split != q
                    && q.chars().count() > 1
                    && q.chars().filter(|c| c.is_alphanumeric()).count() == split.chars().count())
            {
                let mut lists: Vec<_> = terms
                    .iter()
                    .map(|&t| c.find(t).map(|id| c.by_token.get(id)).unwrap_or_default())
                    .collect();
                lists.sort_by_key(|v| v.len());
                for all in [true, false] {
                    if !all && (terms.len() < 2 || !whitespace || scores.len() >= limit) {
                        break;
                    }
                    let mut matches = Vec::new();
                    let mut seen = HashSet::new();
                    for &n in lists
                        .iter()
                        .take(if all { 1 } else { lists.len() })
                        .flat_map(|v| v.iter())
                    {
                        if !accept(n)
                            || !seen.insert(n)
                            || (all && !lists.iter().all(|v| v.binary_search(&n).is_ok()))
                        {
                            continue;
                        }
                        let s = &c.symbols[n as usize];
                        let f = &c.files[s.file as usize];
                        if component
                            && !matches!(
                                c.text(f.lang_str),
                                "shell"
                                    | "swift"
                                    | "c"
                                    | "cpp"
                                    | "powershell"
                                    | "java"
                                    | "kotlin"
                                    | "objc"
                                    | "zig"
                            )
                        {
                            continue;
                        }
                        let names = split_identifier_tokens(&format!(
                            "{} {}",
                            c.text(s.name_str),
                            c.text(s.qname_str)
                        ));
                        let count = terms
                            .iter()
                            .filter(|&&t| names.split_whitespace().any(|x| x == t))
                            .count();
                        if symbol && ((all && count != terms.len()) || count == 0) {
                            continue;
                        }
                        matches.push((n, count, names.split_whitespace().count()));
                    }
                    // Filtered FTS and overlay queries break ties by symbol ID.
                    // Unfiltered base queries retain SQLite row order.
                    let by_id = component
                        || !self.stamp.active_worktree_id.is_empty()
                        || lang.is_some()
                        || kind.is_some();
                    matches.sort_by_key(|&(n, count, len)| {
                        (
                            std::cmp::Reverse(count),
                            len,
                            by_id.then(|| c.text(c.symbols[n as usize].id_str)),
                            n,
                        )
                    });
                    for (i, (n, _, _)) in matches.into_iter().take(limit).enumerate() {
                        let v = scores.entry(n).or_default();
                        *v = v.max(if all { 40. } else { 10. } + 9. / (1 + i) as f64);
                    }
                }
            }
        }
        if allow_compound_fallback
            && !full
            && self.has_fts
            && scores.len() < limit
            && let Some(subtokens) = crate::query::hybrid::compound_ascii_subtokens(q)
        {
            let mut lists: Vec<Vec<u32>> = Vec::with_capacity(subtokens.len());
            let mut empty = false;
            for t in &subtokens {
                let mut posting = Vec::new();
                if c.tokens
                    && let Some(id) = c.find(t)
                {
                    posting.extend_from_slice(c.by_token.get(id));
                }
                for id in c.prefix(t) {
                    posting.extend_from_slice(c.postings.get(id));
                }
                if posting.is_empty() {
                    empty = true;
                    break;
                }
                posting.sort_unstable();
                posting.dedup();
                lists.push(posting);
            }
            if !empty {
                lists.sort_by_key(Vec::len);
                if let Some((first, rest)) = lists.split_first() {
                    for &n in first {
                        if !accept(n) || !rest.iter().all(|v| v.binary_search(&n).is_ok()) {
                            continue;
                        }
                        let s = &c.symbols[n as usize];
                        let f = &c.files[s.file as usize];
                        if let Some(score) = crate::query::hybrid::compound_score(
                            &subtokens,
                            c.text(s.name_str),
                            c.text(s.qname_str),
                            c.text(f.path_str),
                            c.text(s.sig_str),
                            c.tokens,
                        ) {
                            let entry = scores.entry(n).or_default();
                            *entry = entry.max(score);
                        }
                    }
                }
            }
        }
        if c.tokens
            && let Some(terms) = crate::query::hybrid::Terms::new(q, exact, scores.is_empty())
            && terms.can_improve(&scores, limit)
        {
            for (i, s) in c.symbols.iter().enumerate() {
                let n = i as u32;
                if accept(n)
                    && let Some(score) = terms.score([
                        c.text(s.name_str),
                        c.text(s.qname_str),
                        c.text(c.files[s.file as usize].path_str),
                        c.text(s.sig_str),
                        c.docs.get(&n).map_or("", |&id| c.text(id)),
                    ])
                {
                    let current = scores.entry(n).or_default();
                    *current = current.max(score);
                }
            }
        }
        let mut ranked =
            crate::query::hybrid::ranked(scores, |&n| c.text(c.symbols[n as usize].id_str));
        if prefer_prod {
            ranked.sort_by_cached_key(|&(n, _)| c.test_node(n));
        }
        ranked
            .into_iter()
            .take(limit)
            .filter_map(|(n, v)| {
                let mut h = c.hit(n)?;
                h.score = Some((v * 100.).round() / 100.);
                Some(h)
            })
            .collect()
    }
}

impl GraphSnapshot {
    pub(crate) fn neighbors(
        &self,
        ids: &[String],
        incoming: bool,
        limit: usize,
    ) -> HashMap<String, Vec<EdgeHit>> {
        let c = &self.csr;
        let mut out = crate::context::bfs::Neighbors::default();
        for id in ids {
            let Some(key) = c.find(id) else { continue };
            let Ok(pos) = c
                .by_id
                .binary_search_by_key(&key, |&n| c.symbols[n as usize].id_str)
            else {
                continue;
            };
            let node = c.by_id[pos];
            let mut add = |i: usize| {
                let e = &c.edges[i];
                let Some(src) = c.symbols.get(e.src_node as usize) else {
                    return;
                };
                let dst = c.symbols.get(e.dst_node_or_none as usize);
                let string = |k| c.text(k).to_owned();
                let hit = EdgeHit {
                    depth: 1,
                    edge_kind: e.kind().into(),
                    src_symbol_id: string(src.id_str),
                    src_name: string(src.qname_str),
                    src_rel_path: string(c.files[src.file as usize].path_str),
                    dst_name: string(if e.kind() == "calls" {
                        e.dst_qname_str
                    } else {
                        e.dst_name_str
                    }),
                    dst_symbol_id: dst.map(|s| string(s.id_str)),
                    dst_rel_path: dst.map(|s| string(c.files[s.file as usize].path_str)),
                    line: e.line,
                    confidence: f64::from(e.conf_x1000) / 1000.,
                };
                crate::context::add_neighbor(&mut out, id, hit, incoming, limit);
            };
            if incoming {
                for i in c.incoming(node) {
                    add(i as usize);
                }
                let s = &c.symbols[node as usize];
                for key in [
                    Some(s.name_str),
                    (s.qname_str != s.name_str).then_some(s.qname_str),
                ]
                .into_iter()
                .flatten()
                {
                    for &i in c.unresolved_by_dst_name.get(key) {
                        if c.compatible(&c.edges[i as usize], node) {
                            add(i as usize);
                        }
                    }
                }
            } else {
                for i in c.adjacency(node, false) {
                    if !matches!(c.edges[i].kind(), "imports" | "type_ref") {
                        add(i);
                    }
                }
            }
        }
        out.finish()
    }
}

impl GraphSnapshot {
    pub(crate) fn file_reexports(&self, path: &str) -> bool {
        self.csr
            .find(path)
            .is_some_and(|id| self.csr.reexport_files.contains(&id))
    }
    pub(crate) fn reexport_files_for(&self, target: &str, name: &str) -> Vec<String> {
        let c = &self.csr;
        c.reexport_edges
            .iter()
            .filter_map(|&id| {
                let e = &c.edges[id as usize];
                crate::context::reexport_matches(
                    target,
                    name,
                    c.text(e.dst_name_str),
                    c.text(e.dst_qual_str),
                    (e.dst_rel_str != NONE).then(|| c.text(e.dst_rel_str)),
                )
                .then(|| c.text(c.files[e.src_file as usize].path_str).to_owned())
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
    pub(crate) fn residual_edges(&self, name: &str) -> Vec<crate::context::ResidualEdge> {
        let c = &self.csr;
        let Some(key) = c.find(name) else {
            return vec![];
        };
        c.by_destination
            .get(key)
            .iter()
            .filter_map(|&id| {
                let e = &c.edges[id as usize];
                if e.dst_node_or_none != NONE
                    || e.kind_bits & (csr::HIDDEN | csr::VARIANT_SCOPE) != 0
                    || !matches!(e.kind(), "calls" | "call" | "implements" | "extends")
                {
                    return None;
                }
                let qualified = !c.text(e.dst_qual_str).is_empty();
                let probe = if qualified { e.dst_qual_str } else { key };
                let imported_from = c
                    .imports
                    .get(&(e.src_file, probe))
                    .copied()
                    .filter(|&p| p != NONE)
                    .map(|p| c.text(p).to_owned());
                let f = &c.files[e.src_file as usize];
                Some(crate::context::ResidualEdge {
                    imported_from,
                    path: c.text(f.path_str).into(),
                    lang: c.text(f.lang_str).into(),
                    caller: c
                        .symbols
                        .get(e.src_node as usize)
                        .map(|s| c.text(s.qname_str).into()),
                    line: e.line,
                    kind: e.kind().into(),
                    name: name.into(),
                    qualified,
                    method: e.kind_bits & csr::METHOD_SCOPE != 0,
                    generic: e.kind_bits & csr::METHOD_GENERIC_SCOPE != 0,
                })
            })
            .collect()
    }
}
