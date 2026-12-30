use super::*;
use crate::{AnchorDriftState, AnchorProbe, MultiSeedRequest};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactBetweenRequest {
    pub changes: Vec<ChangedRange>,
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
fn old_path(c: &ChangedRange) -> &str {
    match &c.kind {
        DiffChangeKind::Renamed { from } => from,
        _ => &c.rel_path,
    }
}
fn collect(view: ContextView<'_>, changes: &[ChangedRange], old: bool) -> T3Result<Vec<Decl>> {
    with_adapter(view, |a| {
        let mut paths = BTreeMap::<_, Vec<_>>::new();
        for c in changes {
            if matches!(
                (&c.kind, old),
                (DiffChangeKind::Added, true) | (DiffChangeKind::Deleted, false)
            ) {
                continue;
            }
            let (path, start, end) = if old {
                (old_path(c), c.old_line_start, c.old_line_end)
            } else {
                (c.rel_path.as_str(), c.new_line_start, c.new_line_end)
            };
            paths.entry(path).or_default().push((start, end));
        }
        let mut out = vec![];
        for (path, ranges) in paths {
            let mut symbols = a.symbols_in_file(path)?;
            symbols.retain(|hit| {
                ranges.iter().any(|&(start, end)| {
                    (start == 0 && end == 0) || (hit.line_start <= end && start <= hit.line_end)
                })
            });
            let mut fps = a.file_fingerprints(path, &symbols)?;
            for hit in symbols {
                let (sig, body) = fps.remove(&hit.id).unwrap_or_default();
                out.push(Decl { hit, sig, body });
            }
        }
        Ok(out)
    })
}
fn identity(d: &Decl) -> (&str, &str, &str) {
    (&d.hit.rel_path, &d.hit.qualified_name, &d.hit.kind)
}
fn compare<'a>(
    old: &'a [Decl],
    new: &'a [Decl],
    degraded: bool,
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
            out.push((None, Some(d), if degraded { BodyChanged } else { Added }));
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
                        for peer in bfs.contract_peers.iter().filter(|p| {
                            foundation::contract_keys_match(&p.contract_key, &site.contract_key)
                        }) {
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
    impact_between_inner(base, head, req, true)
}

pub(super) fn impact_between_inner(
    base: Option<ContextView<'_>>,
    head: ContextView<'_>,
    req: &ImpactBetweenRequest,
    include_cochange: bool,
) -> T3Result<ChangeObligationReport> {
    let _h = pin(head)?;
    let _b = base.map(pin).transpose()?;
    let mut changes = req.changes.clone();
    let mut renames = HashMap::new();
    for c in &mut changes {
        c.rel_path = normalize_rel_path(&c.rel_path);
        if let DiffChangeKind::Renamed { from } = &mut c.kind {
            *from = normalize_rel_path(from);
            renames.insert(from.clone(), c.rel_path.clone());
        }
    }
    let old = if let Some(b) = base {
        collect(b, &changes, true)?
    } else {
        vec![]
    };
    let new = collect(head, &changes, false)?;
    let mut facts = vec![];
    let mut before = vec![];
    let mut after = vec![];
    for (d, n, mut k) in compare(&old, &new, base.is_none(), &renames) {
        let Some(current) = n.or(d) else { continue };
        let h = &current.hit;
        let Some(original) = d.or(n) else { continue };
        if base.is_none()
            && changes
                .iter()
                .any(|c| c.rel_path == h.rel_path && c.kind == DiffChangeKind::Added)
        {
            k = SymbolChangeKind::Added;
        }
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
    let mut out = BTreeMap::new();
    let mut unknowns = BTreeSet::new();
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
    Ok(ChangeObligationReport {
        cochange_related: if include_cochange {
            cochange_peers(head, &paths, 12)?
        } else {
            vec![]
        },
        baseline_degraded: base.is_none(),
        degraded_reasons: if base.is_none() {
            vec!["missing_base_view".into()]
        } else {
            vec![]
        },
        changed_symbols: facts,
        obligations,
        unresolved_obligations,
        test_plan,
        risk_level,
        unknowns: unknowns.into_iter().collect(),
    })
}
