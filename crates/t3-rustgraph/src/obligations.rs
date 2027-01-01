use super::*;
use crate::{AnchorDriftState, AnchorProbe, MultiSeedRequest};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactBetweenRequest {
    pub changes: Vec<ChangedRange>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub base_files: BTreeMap<String, String>,
    #[serde(default)]
    pub memory_anchors: Vec<AnchorProbe>,
    #[serde(default = "default_ob_depth")]
    pub max_depth: u32,
    #[serde(default = "default_max_obligations")]
    pub max_obligations: usize,
    #[serde(default)]
    pub max_tests: usize,
    #[serde(default)]
    pub test_profile: Option<TestCostProfile>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Copy, Eq, Ord, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum SymbolChangeKind {
    Added,
    Deleted,
    Renamed,
    SignatureChanged,
    BodyChanged,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolChangeFact {
    pub rel_path: String,
    pub qualified_name: String,
    pub kind: String,
    pub change_type: SymbolChangeKind,
    pub old_rel_path: Option<String>,
    pub old_line_start: Option<u32>,
    pub new_line_start: Option<u32>,
    pub is_exported: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Copy, Eq, Ord, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum ObligationKind {
    CallerUpdate,
    ImplementorUpdate,
    ContractConsumerUpdate,
    MemoryAnchorReview,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeObligation {
    pub id: String,
    pub kind: ObligationKind,
    pub priority: String,
    pub source_path: String,
    pub source_symbol: String,
    pub target_path: String,
    pub target_symbol: Option<String>,
    pub line: u32,
    pub reason: String,
    pub satisfied: bool,
    pub contract_key: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeObligationReport {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cochange_related: Vec<crate::CoChangeHit>,
    pub baseline_degraded: bool,
    pub degraded_reasons: Vec<String>,
    pub changed_symbols: Vec<SymbolChangeFact>,
    pub obligations: Vec<ChangeObligation>,
    pub unresolved_obligations: Vec<ChangeObligation>,
    pub test_plan: ObligationTestPlan,
    pub risk_level: String,
    pub unknowns: Vec<String>,
}

fn default_ob_depth() -> u32 {
    2
}
fn default_max_obligations() -> usize {
    256
}
impl Default for ImpactBetweenRequest {
    fn default() -> Self {
        Self {
            changes: vec![],
            base_files: BTreeMap::new(),
            memory_anchors: vec![],
            max_depth: default_ob_depth(),
            max_obligations: default_max_obligations(),
            max_tests: 0,
            test_profile: None,
        }
    }
}

struct Decl {
    hit: SymbolHit,
    sig: Option<String>,
    body: Option<String>,
}
fn moves_file(c: &ChangedRange) -> bool {
    matches!(&c.kind, DiffChangeKind::Renamed { from } if from != &c.rel_path)
}
fn old_path(c: &ChangedRange) -> &str {
    match &c.kind {
        DiffChangeKind::Renamed { from } => from,
        _ => &c.rel_path,
    }
}
fn intersects(start: u32, end: u32, first: u32, last: u32) -> bool {
    (start, end) == (0, 0) || (start > 0 && end >= start && first <= end && start <= last)
}
fn collect(view: ContextView<'_>, paths: &BTreeSet<&str>) -> T3Result<Vec<Decl>> {
    with_adapter(view, |a| {
        let mut out = vec![];
        for &path in paths {
            let symbols = a.symbols_in_file(path)?;
            let mut fps = a.file_fingerprints(path, &symbols)?;
            for hit in symbols {
                let (sig, body) = fps.remove(&hit.id).unwrap_or_default();
                out.push(Decl { hit, sig, body });
            }
        }
        Ok(out)
    })
}
struct Provider {
    path: String,
    owner: String,
    key: String,
    line: u32,
    file_level: bool,
    sql_statement: bool,
}
fn extract_old(
    path: &str,
    src: &str,
    old: &mut Vec<Decl>,
    providers: &mut Vec<Provider>,
    unknowns: &mut BTreeSet<String>,
) -> T3Result<()> {
    let Some(lang) = crate::census::classify_source_path(path) else {
        return Ok(());
    };
    if crate::store::is_bundled_js_ts_content(lang, src) {
        return Ok(());
    }
    let mut side = crate::extract::SideFacts::default();
    let file = crate::extract::extract_with_facts("", path, lang, src, &mut Vec::new(), &mut side)?;
    if file.truncated {
        unknowns.insert(format!("ast_depth:{path}"));
    }
    let fps: HashMap<_, _> = side.fingerprints().collect();
    for (owner, key, line, evidence) in side.providers() {
        providers.push(Provider {
            path: path.into(),
            owner: owner.into(),
            key: key.into(),
            line,
            sql_statement: evidence == "sql_statement",
            file_level: !file.symbols.iter().any(|s| s.id == owner),
        });
    }
    for s in file.symbols {
        let (sig, body) = fps
            .get(&(s.qualified_name.as_str(), s.kind.as_str(), s.line_start))
            .map(|&(sig, body)| (Some(sig.to_owned()), body.map(str::to_owned)))
            .unwrap_or_default();
        let hit = SymbolHit {
            id: s.id,
            rel_path: path.into(),
            lang: lang.as_str().into(),
            name: s.name,
            qualified_name: s.qualified_name,
            kind: s.kind.as_str().into(),
            signature: s.signature,
            line_start: s.line_start,
            line_end: s.line_end,
            line_span: s.line_span,
            param_count: s.param_count,
            visibility: s.visibility,
            is_exported: s.is_exported,
            caller_count: 0,
            callee_count: 0,
            score: None,
        };
        old.push(Decl { hit, sig, body });
    }
    Ok(())
}

// An empty hunk side cannot match a line. Select the union of identities
// touched on either side so its unchanged counterpart still participates.
fn select_hunks(
    old: &mut Vec<Decl>,
    new: &mut Vec<Decl>,
    changes: &[ChangedRange],
    renames: &HashMap<String, String>,
) {
    let mut ranges = BTreeMap::<_, Vec<_>>::new();
    for c in changes {
        let moved = moves_file(c);
        if c.kind != DiffChangeKind::Added {
            ranges
                .entry((true, old_path(c)))
                .or_default()
                .push(if moved {
                    (0, 0)
                } else {
                    (c.old_line_start, c.old_line_end)
                });
        }
        if c.kind != DiffChangeKind::Deleted {
            ranges
                .entry((false, c.rel_path.as_str()))
                .or_default()
                .push(if moved {
                    (0, 0)
                } else {
                    (c.new_line_start, c.new_line_end)
                });
        }
    }
    let key = |d: &Decl, prior: bool| {
        let (path, name, kind) = identity(d);
        let mapped = if prior {
            renames.get(path).map_or(path, String::as_str)
        } else {
            path
        };
        (mapped.to_owned(), name.to_owned(), kind.to_owned())
    };
    let mut selected = HashSet::new();
    for (prior, decls) in [(true, &*old), (false, &*new)] {
        for d in decls {
            if ranges
                .get(&(prior, d.hit.rel_path.as_str()))
                .is_some_and(|rs| {
                    rs.iter()
                        .any(|&(s, e)| intersects(s, e, d.hit.line_start, d.hit.line_end))
                })
            {
                selected.insert(key(d, prior));
            }
        }
    }
    old.retain(|d| selected.contains(&key(d, true)));
    new.retain(|d| selected.contains(&key(d, false)));
}
fn identity(d: &Decl) -> (&str, &str, &str) {
    (&d.hit.rel_path, &d.hit.qualified_name, &d.hit.kind)
}
fn compare<'a>(
    old: &'a [Decl],
    new: &'a [Decl],
    missing: &HashSet<&str>,
    renames: &HashMap<String, String>,
) -> Vec<(Option<&'a Decl>, Option<&'a Decl>, SymbolChangeKind)> {
    use SymbolChangeKind::*;
    let mut out = vec![];
    let mut by_name = BTreeMap::new();
    for (i, d) in new.iter().enumerate() {
        by_name
            .entry(identity(d))
            .or_insert_with(BTreeSet::new)
            .insert(i);
    }
    let mut used = HashSet::new();
    let mut deleted = vec![];
    for d in old {
        let (path, qname, kind) = identity(d);
        let mapped = renames.get(path).map_or(path, String::as_str);
        let Some(indices) = by_name
            .get_mut(&(mapped, qname, kind))
            .filter(|s| !s.is_empty())
        else {
            deleted.push(d);
            continue;
        };
        let Some(&i) = indices.iter().min_by_key(|&&i| {
            (
                new[i].sig != d.sig,
                new[i].body != d.body,
                d.hit.line_start.abs_diff(new[i].hit.line_start),
            )
        }) else {
            continue;
        };
        indices.remove(&i);
        used.insert(i);
        let n = &new[i];
        let kind = if d.sig != n.sig || (d.sig.is_none() && d.hit.signature != n.hit.signature) {
            SignatureChanged
        } else if d.body != n.body || (d.sig.is_none() && mapped == path) {
            BodyChanged
        } else if mapped != path {
            Renamed
        } else {
            continue;
        };
        out.push((Some(d), Some(n), kind));
    }
    let mut bodies = BTreeMap::new();
    for d in &deleted {
        if let Some(b) = &d.body {
            *bodies.entry((&d.hit.kind, b)).or_insert(0) += 1;
        }
    }
    let mut added = BTreeMap::new();
    for (i, d) in new.iter().enumerate() {
        if !used.contains(&i)
            && !missing.contains(d.hit.rel_path.as_str())
            && let Some(b) = &d.body
        {
            added
                .entry((&d.hit.kind, b))
                .or_insert_with(Vec::new)
                .push(i);
        }
    }
    for d in deleted {
        if let Some(b) = &d.body
            && bodies.get(&(&d.hit.kind, b)) == Some(&1)
            && let Some([i]) = added.get(&(&d.hit.kind, b)).map(Vec::as_slice)
        {
            used.insert(*i);
            out.push((Some(d), Some(&new[*i]), Renamed));
        } else {
            out.push((Some(d), None, Deleted));
        }
    }
    for (i, d) in new.iter().enumerate() {
        if !used.contains(&i) {
            out.push((
                None,
                Some(d),
                if missing.contains(d.hit.rel_path.as_str()) {
                    BodyChanged
                } else {
                    Added
                },
            ));
        }
    }
    out
}

pub(super) fn rank(p: &str) -> u32 {
    match p {
        "critical" => 4,
        "high" => 2,
        _ => 1,
    }
}
type Obligations = BTreeMap<String, ChangeObligation>;
fn insert(out: &mut Obligations, mut o: ChangeObligation) {
    // Caller lines can move between revisions. A head witness supersedes its old location.
    let key = format!(
        "{:?}",
        (
            o.kind,
            &o.source_path,
            &o.source_symbol,
            &o.target_path,
            &o.target_symbol,
            &o.contract_key
        )
    );
    o.id = sha256_hex(key.as_bytes())[..20].into();
    out.insert(o.id.clone(), o);
}
struct Source<'a> {
    id: &'a str,
    origin: &'a SymbolHit,
    critical: bool,
}
fn live_owner<'a>(
    sites: &'a [crate::ContractSiteHit],
    peer: &crate::ContractSiteHit,
) -> Option<&'a str> {
    let providers = sites.iter().filter(|s| s.role == "provider").map(|s| {
        (
            s.owner_symbol_id.as_str(),
            s.rel_path.as_str(),
            s.evidence_kind == "sql_statement",
        )
    });
    crate::store::pick_contract(&peer.rel_path, &peer.owner_symbol_id, providers)
}

fn trace(
    view: ContextView<'_>,
    sources: &[Source<'_>],
    depth: u32,
    out: &mut Obligations,
    unknowns: &mut BTreeSet<String>,
) -> T3Result<()> {
    for batch in sources.chunks(64) {
        let bfs = multi_source_bfs(
            view,
            &MultiSeedRequest {
                targets: batch.iter().map(|s| s.id.into()).collect(),
                incoming: true,
                max_depth: depth,
                max_nodes: 16384,
                include_contract_peers: true,
            },
        )?;
        if bfs.truncated_seed_mask != 0 || bfs.seeds_truncated {
            unknowns.insert("traversal_truncated".into());
        }
        let by_id: HashMap<_, _> = batch.iter().map(|s| (s.id, s)).collect();
        for w in bfs.evidence_edges {
            let e = w.edge;
            let Some(src) = by_id.get(bfs.seeds[w.seed_index as usize].id.as_str()) else {
                continue;
            };
            let implementor = matches!(e.edge_kind.as_str(), "implements" | "extends");
            insert(
                out,
                ChangeObligation {
                    id: String::new(),
                    kind: if implementor {
                        ObligationKind::ImplementorUpdate
                    } else {
                        ObligationKind::CallerUpdate
                    },
                    priority: if src.critical { "critical" } else { "high" }.into(),
                    source_path: src.origin.rel_path.clone(),
                    source_symbol: src.origin.qualified_name.clone(),
                    target_path: e.src_rel_path,
                    target_symbol: Some(e.src_name),
                    line: e.line,
                    reason: format!("{} at depth {}", e.edge_kind, w.depth),
                    satisfied: false,
                    contract_key: None,
                },
            );
        }
        // Recover per-seed provenance for the traversal's union of contract peers.
        if !bfs.contract_peers.is_empty() {
            with_adapter(view, |a| {
                for node in bfs.nodes {
                    for site in a
                        .sites(&node.symbol_id, true)?
                        .into_iter()
                        .filter(|s| s.role == "provider")
                    {
                        let providers = if site.contract_key.starts_with("sql:")
                            || site.contract_key.starts_with("rpc:")
                        {
                            Some(a.sites(&site.contract_key, false)?)
                        } else {
                            None
                        };
                        for peer in bfs.contract_peers.iter().filter(|p| {
                            p.owner_symbol_id != node.symbol_id
                                && foundation::contract_keys_match(
                                    &p.contract_key,
                                    &site.contract_key,
                                )
                        }) {
                            if let Some(sites) = &providers
                                && live_owner(sites, peer) != Some(node.symbol_id.as_str())
                            {
                                continue;
                            }
                            for (i, seed) in bfs.seeds.iter().enumerate() {
                                if node.seed_mask & (1 << i) == 0 {
                                    continue;
                                }
                                let Some(src) = by_id.get(seed.id.as_str()) else {
                                    continue;
                                };
                                insert(
                                    out,
                                    ChangeObligation {
                                        id: String::new(),
                                        kind: ObligationKind::ContractConsumerUpdate,
                                        priority: "critical".into(),
                                        source_path: src.origin.rel_path.clone(),
                                        source_symbol: src.origin.qualified_name.clone(),
                                        target_path: peer.rel_path.clone(),
                                        target_symbol: Some(peer.owner_qualified_name.clone()),
                                        line: peer.line,
                                        reason: "contract provider changed".into(),
                                        satisfied: false,
                                        contract_key: Some(peer.contract_key.clone()),
                                    },
                                );
                            }
                        }
                    }
                }
                Ok(())
            })?;
        }
    }
    Ok(())
}
fn satisfy(
    head: ContextView<'_>,
    changes: &[ChangedRange],
    obs: &mut [ChangeObligation],
    from_base: bool,
) -> T3Result<()> {
    with_adapter(head, |a| {
        let mut cache = HashMap::new();
        for o in obs {
            if o.kind == ObligationKind::MemoryAnchorReview {
                continue;
            }
            for c in changes {
                let path = if from_base { old_path(c) } else { &c.rel_path };
                if o.target_path != path {
                    continue;
                }
                if matches!(c.kind, DiffChangeKind::Deleted) {
                    o.satisfied = true;
                    break;
                }
                if !cache.contains_key(&c.rel_path) {
                    cache.insert(&c.rel_path, a.symbols_in_file(&c.rel_path)?);
                }
                let (start, end) = if from_base {
                    (c.old_line_start, c.old_line_end)
                } else {
                    (c.new_line_start, c.new_line_end)
                };
                if (start, end) == (0, 0)
                    || (start..=end).contains(&o.line)
                    || cache[&c.rel_path].iter().any(|s| {
                        o.target_symbol
                            .as_ref()
                            .is_some_and(|t| t == &s.qualified_name || t == &s.name)
                            && ((c.new_line_start, c.new_line_end) == (0, 0)
                                || (c.new_line_start <= c.new_line_end
                                    && s.line_start <= c.new_line_end
                                    && s.line_end >= c.new_line_start))
                    })
                {
                    o.satisfied = true;
                    break;
                }
            }
        }
        Ok(())
    })
}
/// Compare visible declarations and reverse dependencies at two pinned generations.
pub fn impact_between(
    base: Option<ContextView<'_>>,
    head: ContextView<'_>,
    req: &ImpactBetweenRequest,
) -> T3Result<ChangeObligationReport> {
    // Legacy two-snapshot deletion reviews can carry a base-only caller
    // coordinate with an inverted head span. Never use that span for matching.
    // Keep this compatibility conversion outside the strict range validator.
    if base.is_some()
        && req
            .changes
            .iter()
            .any(|c| c.kind == DiffChangeKind::Deleted)
    {
        let base_only = |c: &ChangedRange| {
            c.kind == DiffChangeKind::Modified
                && c.old_line_start == c.old_line_end
                && c.old_line_start == c.new_line_start
                && c.new_line_end != 0
                && c.new_line_end < c.new_line_start
        };
        if req.changes.iter().any(base_only) {
            let mut normalized = req.clone();
            for c in &mut normalized.changes {
                if base_only(c) {
                    c.new_line_end = 0;
                }
            }
            let mut report = impact_between_inner(base, head, &normalized, true)?;
            report.unknowns.push("invalid_head_range_ignored".into());
            return Ok(report);
        }
    }
    impact_between_inner(base, head, req, true)
}

pub(super) fn impact_between_inner(
    base: Option<ContextView<'_>>,
    head: ContextView<'_>,
    req: &ImpactBetweenRequest,
    include_cochange: bool,
) -> T3Result<ChangeObligationReport> {
    impact_between_with_exports(base, head, req, include_cochange, false).map(|(report, _)| report)
}

pub(crate) fn impact_between_with_exports(
    base: Option<ContextView<'_>>,
    head: ContextView<'_>,
    req: &ImpactBetweenRequest,
    include_cochange: bool,
    collect_base_exports: bool,
) -> T3Result<(ChangeObligationReport, Vec<ExportedApiEntry>)> {
    let _h = pin(head)?;
    let _b = base.map(pin).transpose()?;
    let mut changes = req.changes.clone();
    let mut renames = HashMap::new();
    for c in &mut changes {
        for (start, end) in [
            (c.old_line_start, c.old_line_end),
            (c.new_line_start, c.new_line_end),
        ] {
            if end != 0 && (start == 0 || end < start) {
                return Err(t3_core::T3Error::Other("invalid change line range".into()));
            }
        }
        c.rel_path = checked_rel_path(&c.rel_path)?;
        if let DiffChangeKind::Renamed { from } = &mut c.kind {
            *from = checked_rel_path(from)?;
            renames.insert(from.clone(), c.rel_path.clone());
        }
    }
    let required: BTreeSet<_> = changes
        .iter()
        .filter(|c| c.kind != DiffChangeKind::Added)
        .map(old_path)
        .filter(|p| base.is_some() || crate::census::classify_source_path(p).is_some())
        .collect();
    let paths = changes
        .iter()
        .filter(|c| c.kind != DiffChangeKind::Deleted)
        .map(|c| c.rel_path.as_str())
        .collect();
    let mut unknowns = BTreeSet::new();
    let mut providers = vec![];
    let mut missing = HashSet::new();
    let mut old = if let Some(b) = base {
        collect(b, &required)?
    } else {
        let files: BTreeMap<_, _> = req
            .base_files
            .iter()
            .map(|(p, s)| Ok((checked_rel_path(p)?, s)))
            .collect::<T3Result<_>>()?;
        let mut old = vec![];
        for &path in &required {
            if let Some(src) = files.get(path) {
                extract_old(path, src, &mut old, &mut providers, &mut unknowns)?;
            } else {
                missing.insert(renames.get(path).map_or(path, String::as_str));
            }
        }
        old
    };
    // API guards compare complete files, including exports outside the hunks.
    let base_exports = if base.is_none() && collect_base_exports {
        let mut entries: Vec<_> = old.iter().filter(|d| d.hit.is_exported).collect();
        entries.sort_unstable_by_key(|d| {
            (
                &d.hit.rel_path,
                d.hit.line_start,
                &d.hit.qualified_name,
                &d.hit.id,
            )
        });
        entries
            .into_iter()
            .map(|d| ExportedApiEntry {
                rel_path: d.hit.rel_path.clone(),
                qualified_name: d.hit.qualified_name.clone(),
                kind: d.hit.kind.clone(),
                sig_fp: d.sig.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut new = collect(head, &paths)?;
    select_hunks(&mut old, &mut new, &changes, &renames);
    let mut out = BTreeMap::new();
    let mut removed = vec![];
    let mut facts = vec![];
    let mut before = vec![];
    let mut after = vec![];
    for (d, n, k) in compare(&old, &new, &missing, &renames) {
        let Some(current) = n.or(d) else { continue };
        let h = &current.hit;
        let Some(original) = d.or(n) else { continue };
        let exported = h.is_exported || original.hit.is_exported;
        facts.push(SymbolChangeFact {
            rel_path: h.rel_path.clone(),
            qualified_name: h.qualified_name.clone(),
            kind: h.kind.clone(),
            change_type: k,
            old_rel_path: d.map(|x| x.hit.rel_path.clone()),
            old_line_start: d.map(|x| x.hit.line_start),
            new_line_start: n.map(|x| x.hit.line_start),
            is_exported: exported,
        });
        let critical = exported
            && matches!(
                k,
                SymbolChangeKind::Deleted
                    | SymbolChangeKind::Renamed
                    | SymbolChangeKind::SignatureChanged
            );
        if let Some(x) = d {
            if base.is_none()
                && (matches!(k, SymbolChangeKind::Deleted | SymbolChangeKind::Renamed)
                    || n.is_some_and(|y| y.hit.rel_path != x.hit.rel_path))
            {
                removed.push((&x.hit, critical));
            }
            before.push(Source {
                id: &x.hit.id,
                origin: &original.hit,
                critical,
            });
        }
        if let Some(x) = n {
            after.push(Source {
                id: &x.hit.id,
                origin: &original.hit,
                critical,
            });
        }
    }
    if let Some(b) = base {
        with_adapter(b, |a| {
            for source in &before {
                for site in a.sites(source.id, true)?.into_iter().filter(|p| {
                    p.role == "provider"
                        && (p.contract_key.starts_with("sql:")
                            || p.contract_key.starts_with("rpc:"))
                }) {
                    providers.push(Provider {
                        path: site.rel_path,
                        owner: site.owner_symbol_id,
                        key: site.contract_key,
                        line: site.line,
                        file_level: false,
                        sql_statement: site.evidence_kind == "sql_statement",
                    });
                }
            }
            Ok(())
        })?;
    }
    if !removed.is_empty() || !providers.is_empty() {
        recall_old(
            head, &removed, &providers, &before, &after, &changes, &mut out,
        )?;
    }

    let mut prior = BTreeMap::new();
    if let Some(b) = base {
        trace(b, &before, req.max_depth, &mut prior, &mut unknowns)?;
    }
    trace(head, &after, req.max_depth, &mut out, &mut unknowns)?;
    if !req.memory_anchors.is_empty() {
        for p in verify_anchors(head, &req.memory_anchors)? {
            use AnchorDriftState::*;
            if matches!(
                p.state,
                SignatureChanged | Deleted | RenamedCandidate | BodyChanged
            ) {
                insert(
                    &mut out,
                    ChangeObligation {
                        id: String::new(),
                        kind: ObligationKind::MemoryAnchorReview,
                        priority: if p.state == BodyChanged {
                            "medium"
                        } else {
                            "high"
                        }
                        .into(),
                        source_path: p.rel_path.clone(),
                        source_symbol: p.symbol.clone().unwrap_or_default(),
                        target_path: p.current_rel_path.unwrap_or(p.rel_path),
                        target_symbol: p.current_symbol.or(p.symbol),
                        line: p.line_start.unwrap_or(1),
                        reason: format!("memory anchor {:?}", p.state),
                        satisfied: false,
                        contract_key: None,
                    },
                );
            }
        }
    }
    let mut obligations: Vec<_> = out.into_values().collect();
    satisfy(head, &changes, &mut obligations, false)?;
    for o in &obligations {
        prior.remove(&o.id);
    }
    let mut previous: Vec<_> = prior.into_values().collect();
    satisfy(head, &changes, &mut previous, true)?;
    obligations.extend(previous);
    obligations.sort_by(|a, b| {
        rank(&b.priority)
            .cmp(&rank(&a.priority))
            .then_with(|| (&a.target_path, a.line, &a.id).cmp(&(&b.target_path, b.line, &b.id)))
    });
    let paths: Vec<_> = changes
        .iter()
        .flat_map(|c| [c.rel_path.clone(), old_path(c).into()])
        .collect();
    let test_plan = select_minimal_tests(
        head,
        &obligations,
        &paths,
        req.test_profile.as_ref(),
        req.max_tests,
    )?;
    let risk_level = if obligations.iter().any(|o| o.priority == "critical")
        || test_plan.mode == "full_regression"
    {
        "high"
    } else if !obligations.is_empty() {
        "medium"
    } else {
        "low"
    }
    .into();
    if obligations.len() > req.max_obligations {
        unknowns.insert("obligations_truncated".into());
        obligations.truncate(req.max_obligations);
    }
    let unresolved_obligations = obligations
        .iter()
        .filter(|o| !o.satisfied)
        .cloned()
        .collect();
    Ok((
        ChangeObligationReport {
            cochange_related: if include_cochange {
                cochange_peers(head, &paths, 12)?
            } else {
                vec![]
            },
            baseline_degraded: !missing.is_empty(),
            degraded_reasons: if missing.is_empty() {
                vec![]
            } else if missing.len() == required.len() {
                vec!["missing_base_view".into()]
            } else {
                vec!["partial_base_files".into()]
            },
            changed_symbols: facts,
            obligations,
            unresolved_obligations,
            test_plan,
            risk_level,
            unknowns: unknowns.into_iter().collect(),
        },
        base_exports,
    ))
}

fn module_stem(path: &str, family: LangFamily) -> Option<&str> {
    let path = Path::new(path);
    let parent = path.parent().and_then(Path::file_name);
    if family == LangFamily::Go {
        parent.or_else(|| path.file_stem())
    } else if matches!(
        path.file_name()?.to_str()?,
        "mod.rs"
            | "index.ts"
            | "index.tsx"
            | "index.js"
            | "index.mjs"
            | "index.cjs"
            | "__init__.py"
    ) {
        parent
    } else {
        path.file_stem()
    }?
    .to_str()
}
// rust_descend can resolve a missing last module segment as an item in
// its parent. In that case the parent path is not proof of shadowing.
fn rust_parent_import(import: &str, target: &str, call: &str) -> bool {
    let Some((prefix, _)) = call.split_once("::") else {
        return false;
    };
    if module_stem(target, LangFamily::Rust) != Some(prefix) {
        return false;
    }
    let parent = Path::new(import);
    let dir = if matches!(
        parent.file_name().and_then(|s| s.to_str()),
        Some("lib.rs" | "main.rs" | "mod.rs")
    ) {
        parent.parent().unwrap_or(Path::new("")).to_owned()
    } else {
        parent.with_extension("")
    };
    let module = dir.join(prefix);
    let path = Path::new(target);
    path == module.with_extension("rs") || path == module.join("mod.rs")
}
fn residual_callers(
    a: &dyn ContextAdapter,
    d: &SymbolHit,
    critical: bool,
    out: &mut Obligations,
) -> T3Result<()> {
    let mut names = BTreeSet::from([d.name.clone(), d.qualified_name.clone()]);
    let family = LangFamily::from_storage(&d.lang);
    if d.name == d.qualified_name {
        let exports = a.reexport_files_for(&d.rel_path, &d.name)?;
        for stem in std::iter::once(&d.rel_path)
            .chain(&exports)
            .filter_map(|p| module_stem(p, family))
        {
            names.insert(format!("{stem}::{}", d.name));
            names.insert(format!("{stem}.{}", d.name));
        }
    }
    for name in names {
        let mut edges = a.residual_edges(&name)?;
        edges.sort_by_key(|e| std::cmp::Reverse(e.line));
        for e in edges.into_iter().filter(|e| e.compatible(d)) {
            if let Some(path) = &e.imported_from
                && path != &d.rel_path
                && !(family == LangFamily::Go
                    && Path::new(path).parent() == Path::new(&d.rel_path).parent())
                && !(family == LangFamily::Rust
                    && e.qualified
                    && rust_parent_import(path, &d.rel_path, &e.name))
                && !a.file_reexports(path)?
            {
                continue;
            }
            insert(
                out,
                ChangeObligation {
                    id: String::new(),
                    kind: if matches!(e.kind.as_str(), "implements" | "extends") {
                        ObligationKind::ImplementorUpdate
                    } else {
                        ObligationKind::CallerUpdate
                    },
                    priority: if critical { "critical" } else { "high" }.into(),
                    source_path: d.rel_path.clone(),
                    source_symbol: d.qualified_name.clone(),
                    target_path: e.path,
                    target_symbol: e.caller,
                    line: e.line,
                    reason: format!("{} at depth 1", e.kind),
                    satisfied: false,
                    contract_key: None,
                },
            );
        }
    }
    Ok(())
}
fn recall_old(
    head: ContextView<'_>,
    removed: &[(&SymbolHit, bool)],
    providers: &[Provider],
    before: &[Source<'_>],
    after: &[Source<'_>],
    changes: &[ChangedRange],
    out: &mut Obligations,
) -> T3Result<()> {
    let after_ids: HashSet<_> = after.iter().map(|s| s.id).collect();
    with_adapter(head, |a| {
        for &(d, critical) in removed {
            residual_callers(a, d, critical, out)?;
        }
        for site in providers {
            let owner = before.iter().find(|s| s.id == site.owner);
            let file_change = changes.iter().find(|c| {
                old_path(c) == site.path
                    && (moves_file(c)
                        || intersects(c.old_line_start, c.old_line_end, site.line, site.line))
            });
            if owner.is_none() && !(site.file_level && file_change.is_some()) {
                continue;
            }
            let peers = foundation::matching(a, &site.key)?;
            let contract = site.key.starts_with("sql:") || site.key.starts_with("rpc:");
            let test_provider = contract && is_test_rel_path(&site.path);
            if contract
                && peers.iter().filter(|p| p.role == "provider").any(|p| {
                    let production = !is_test_rel_path(&p.rel_path);
                    (test_provider && production)
                        || (site.key.starts_with("sql:")
                            && !site.sql_statement
                            && p.evidence_kind == "sql_statement"
                            && (test_provider || production))
                })
            {
                continue;
            }
            if !contract
                && site.file_level
                && peers.iter().any(|p| {
                    p.role == "provider" && file_change.is_some_and(|c| p.rel_path == c.rel_path)
                })
            {
                continue;
            }
            for peer in peers.iter().filter(|p| p.role == "consumer").cloned() {
                if test_provider && !is_test_rel_path(&peer.rel_path) {
                    continue;
                }
                let live = if contract {
                    live_owner(&peers, &peer)
                } else {
                    None
                };
                if live.is_some_and(|id| after_ids.contains(id)) {
                    continue;
                }
                let obligation = ChangeObligation {
                    id: String::new(),
                    kind: ObligationKind::ContractConsumerUpdate,
                    priority: "critical".into(),
                    source_path: site.path.clone(),
                    source_symbol: owner
                        .map_or_else(|| site.path.clone(), |s| s.origin.qualified_name.clone()),
                    target_path: peer.rel_path,
                    target_symbol: Some(peer.owner_qualified_name),
                    line: peer.line,
                    reason: "contract provider changed".into(),
                    satisfied: false,
                    contract_key: Some(peer.contract_key),
                };
                // Only a surviving binding witnesses a current caller. If the
                // key disappeared entirely, retain just the contract evidence.
                if live.is_some() {
                    let edge = if site.key.starts_with("sql:") {
                        "sql_table"
                    } else {
                        "rpc_dispatch"
                    };
                    insert(
                        out,
                        ChangeObligation {
                            kind: ObligationKind::CallerUpdate,
                            reason: format!("{edge} at depth 1"),
                            contract_key: None,
                            ..obligation.clone()
                        },
                    );
                }
                insert(out, obligation);
            }
        }
        Ok(())
    })
}
