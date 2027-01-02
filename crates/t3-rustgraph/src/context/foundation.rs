//! Both adapters use the same drift and contract matching rules within one snapshot.
use super::*;
use crate::store::{lang_family, scope_key};
use crate::types::*;
use rusqlite::OptionalExtension;

pub(crate) struct Declaration {
    pub path: String,
    pub name: String,
    pub qname: String,
    pub id: String,
    pub line: u32,
    pub sig: Option<String>,
    pub body: Option<String>,
    pub sha: String,
}
pub(crate) trait SideRead {
    fn co_edges(&self, path: &str, visit: &mut dyn FnMut(&str, u32, u16)) -> T3Result<()>;
    fn snapshot_stale(&self) -> T3Result<bool>;
    fn complete(&self) -> T3Result<bool>;
    fn has_decls(&self) -> T3Result<bool>;
    fn file_sha(&self, path: &str) -> T3Result<Option<String>>;
    fn declarations(&self, value: &str, symbol: Option<&str>) -> T3Result<Vec<Declaration>>;
    fn sites(&self, value: &str, by_owner: bool) -> T3Result<Vec<ContractSiteHit>>;
    fn resolve(&self, target: &str) -> T3Result<Vec<SymbolHit>>;
}
pub(crate) fn complete(g: &RustGraph) -> T3Result<bool> {
    if !has_table(&g.conn, "cg_meta")? {
        return Ok(false);
    }
    // Incomplete censuses invalidate the extractor marker for that scope.
    g.conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM cg_meta WHERE key='extractor_version' AND value<>'')
         AND EXISTS(SELECT 1 FROM cg_meta WHERE key=?1 AND value<>'')",
            [scope_key("extractor_version", &g.storage_wt())],
            |r| r.get(0),
        )
        .map_err(sqlite_err)
}
// Streaming scans for CSR construction. Point queries select a single file, fingerprint, key or owner.
fn scan<T>(
    g: &RustGraph,
    sql: &str,
    filter: Option<(&str, &str)>,
    read: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    mut visit: impl FnMut(T) -> bool,
) -> T3Result<bool> {
    let wt = &g.storage_wt();
    let predicate = filter.map_or("1".to_owned(), |(column, _)| format!("d.{column}=?2"));
    let sql = format!(
        "{sql} WHERE {} AND {predicate}",
        g.visible_scope(wt).symbol_visible("d", 1)
    );
    let mut stmt = g.conn.prepare_cached(&sql).map_err(sqlite_err)?;
    let mut rows = if let Some((_, v)) = filter {
        stmt.query(params![wt, v])
    } else {
        stmt.query([wt])
    }
    .map_err(sqlite_err)?;
    while let Some(r) = rows.next().map_err(sqlite_err)? {
        if !visit(read(r).map_err(sqlite_err)?) {
            return Ok(false);
        }
    }
    Ok(true)
}
pub(crate) fn scan_decls(
    g: &RustGraph,
    filter: Option<(&str, &str)>,
    visit: impl FnMut(Declaration) -> bool,
) -> T3Result<bool> {
    // Disqualify global kind/qname indexes even on databases without ANALYZE statistics.
    let sql = format!(
        "SELECT d.rel_path,s.name,d.qname,s.id,d.line_start,d.sig_fp,d.body_fp,
         CASE WHEN d.file_sha<>'' THEN d.file_sha ELSE COALESCE(f.content_sha,'') END
         FROM cg_decl_facts d JOIN cg_symbols s ON s.worktree_id=d.worktree_id
         AND s.rel_path=d.rel_path AND +s.qualified_name=d.qname AND +s.kind=d.kind
         AND s.line_start=d.line_start AND d.fp_version={}
         LEFT JOIN cg_files f ON f.worktree_id=d.worktree_id AND f.rel_path=d.rel_path",
        crate::extract::DECL_FP_VERSION
    );
    scan(
        g,
        &sql,
        filter,
        |r| {
            Ok(Declaration {
                path: r.get(0)?,
                name: r.get(1)?,
                qname: r.get(2)?,
                id: r.get(3)?,
                line: r.get(4)?,
                sig: r.get(5)?,
                body: r.get(6)?,
                sha: r.get(7)?,
            })
        },
        visit,
    )
}
pub(crate) fn scan_sites(
    g: &RustGraph,
    filter: Option<(&str, &str)>,
    visit: impl FnMut(ContractSiteHit) -> bool,
) -> T3Result<bool> {
    if !has_table(&g.conn, "cg_contract_sites")? {
        return Ok(true);
    }
    let sql = "SELECT d.rel_path,d.line,d.start_byte,d.end_byte,d.owner_symbol_id,
        coalesce(s.qualified_name,d.rel_path),d.contract_key,d.role,d.evidence_kind
        FROM cg_contract_sites d LEFT JOIN cg_symbols s ON s.id=d.owner_symbol_id";
    scan(
        g,
        sql,
        filter,
        |r| {
            Ok(ContractSiteHit {
                rel_path: r.get(0)?,
                line: r.get(1)?,
                start_byte: r.get(2)?,
                end_byte: r.get(3)?,
                owner_symbol_id: r.get(4)?,
                owner_qualified_name: r.get(5)?,
                contract_key: r.get(6)?,
                role: r.get(7)?,
                evidence_kind: r.get(8)?,
            })
        },
        visit,
    )
}
impl SideRead for StoreContextSession<'_> {
    fn co_edges(&self, path: &str, visit: &mut dyn FnMut(&str, u32, u16)) -> T3Result<()> {
        crate::store::cochange::scan(self.graph, Some(path), |a, b, n, w| {
            visit(if a == path { b } else { a }, n, w);
            true
        })?;
        Ok(())
    }
    fn snapshot_stale(&self) -> T3Result<bool> {
        let g = self.graph;
        let wt = &g.storage_wt();
        Ok(g.lock_busy || (!wt.is_empty() && SnapshotStamp::load(&g.conn, wt)?.stale(wt)))
    }
    fn complete(&self) -> T3Result<bool> {
        complete(self.graph)
    }
    fn has_decls(&self) -> T3Result<bool> {
        has_table(&self.graph.conn, "cg_decl_facts")
    }
    fn file_sha(&self, path: &str) -> T3Result<Option<String>> {
        if !self.has_core_tables()? {
            return Ok(None);
        }
        let wt = &self.graph.storage_wt();
        self.graph
            .conn
            .query_row(
                &format!(
                    "SELECT content_sha FROM cg_files f WHERE rel_path=?2 AND {}",
                    self.graph.visible_scope(wt).file_visible("f", 1, true)
                ),
                params![wt, path],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_err)
    }
    fn declarations(&self, value: &str, symbol: Option<&str>) -> T3Result<Vec<Declaration>> {
        let mut out = Vec::new();
        scan_decls(
            self.graph,
            Some((
                if symbol.is_none() {
                    "body_fp"
                } else {
                    "rel_path"
                },
                value,
            )),
            |x| {
                if symbol.is_none_or(|n| x.name == n || x.qname == n) {
                    out.push(x);
                }
                true
            },
        )?;
        Ok(out)
    }
    fn sites(&self, value: &str, by_owner: bool) -> T3Result<Vec<ContractSiteHit>> {
        let mut out = Vec::new();
        scan_sites(
            self.graph,
            Some((
                if by_owner {
                    "owner_symbol_id"
                } else {
                    "contract_key"
                },
                value,
            )),
            |x| {
                out.push(x);
                true
            },
        )?;
        Ok(out)
    }
    fn resolve(&self, target: &str) -> T3Result<Vec<SymbolHit>> {
        if !self.has_core_tables()? {
            return Ok(Vec::new());
        }
        self.graph
            .resolve_seed_symbols_with_rebindings(65, target, self.rebindings()?)
    }
}
/// Verify at most 256 probes against the same visible generation.
pub fn verify_anchors(
    view: ContextView<'_>,
    probes: &[AnchorProbe],
) -> T3Result<Vec<AnchorCheckResult>> {
    with_adapter(view, |a| {
        let stale = a.snapshot_stale()?;
        let complete = a.complete()?;
        let available = a.has_decls()?;
        probes
            .iter()
            .take(256)
            .map(|p| {
                use AnchorDriftState::*;
                let mut result = AnchorCheckResult {
                    rel_path: p.rel_path.clone(),
                    symbol: p.symbol.clone(),
                    state: if !complete || stale { Stale } else { Deleted },
                    current_rel_path: None,
                    current_symbol: None,
                    current_file_sha: None,
                    current_sig_fp: None,
                    current_body_fp: None,
                    line_start: None,
                    blast_caller_count: 0,
                };
                if stale {
                    return Ok(result);
                }
                let Some(name) = &p.symbol else {
                    if let Some(sha) = a.file_sha(&p.rel_path)? {
                        result.state = match &p.prev_file_sha {
                            None => FilePresent,
                            Some(s) if s == &sha => Unchanged,
                            _ => BodyChanged,
                        };
                        result.current_rel_path = Some(p.rel_path.clone());
                        result.current_file_sha = Some(sha);
                    }
                    return Ok(result);
                };
                if !available {
                    result.state = Unknown;
                    return Ok(result);
                }
                let mut candidates = a.declarations(&p.rel_path, Some(name))?;
                let moved = candidates.is_empty();
                if moved && let Some(body) = p.prev_body_fp.as_deref().filter(|b| !b.is_empty()) {
                    candidates = a.declarations(body, None)?;
                    let family = lang_family(&p.rel_path);
                    if candidates.iter().any(|d| lang_family(&d.path) == family) {
                        candidates.retain(|d| lang_family(&d.path) == family);
                    }
                }
                if candidates.len() > 1
                    && p.prev_sig_fp.is_some()
                    && candidates.iter().any(|d| d.sig == p.prev_sig_fp)
                {
                    candidates.retain(|d| d.sig == p.prev_sig_fp);
                }
                let Some(d) = candidates.pop() else {
                    return Ok(result);
                };
                if !candidates.is_empty() {
                    result.state = Ambiguous;
                    return Ok(result);
                }
                result.state = if moved {
                    RenamedCandidate
                } else if p.prev_sig_fp.is_some() && p.prev_sig_fp != d.sig {
                    SignatureChanged
                } else if p.prev_body_fp.is_some() && p.prev_body_fp != d.body {
                    BodyChanged
                } else if p.prev_sig_fp.is_some() || p.prev_body_fp.is_some() {
                    Unchanged
                } else {
                    FilePresent
                };
                result.blast_caller_count = a.resolve(&d.id)?.first().map_or(0, |s| s.caller_count);
                result.current_rel_path = Some(d.path);
                result.current_symbol = Some(d.qname);
                result.current_sig_fp = d.sig;
                result.current_body_fp = d.body;
                result.current_file_sha = Some(d.sha);
                result.line_start = Some(d.line);
                Ok(result)
            })
            .collect()
    })
}
fn route_parts(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix("route:")?.split_once(':')
}
pub(crate) fn contract_keys_match(a: &str, b: &str) -> bool {
    a == b
        || matches!((route_parts(a),route_parts(b)), (Some((m,p)),Some((n,q))) if p==q && (m=="ANY"||n=="ANY"))
}
pub(super) fn matching(a: &dyn ContextAdapter, key: &str) -> T3Result<Vec<ContractSiteHit>> {
    let mut sites = a.sites(key, false)?;
    if let Some((method, path)) = route_parts(key) {
        let methods: &[&str] = if method == "ANY" {
            &[
                "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE", "CONNECT",
            ]
        } else {
            &["ANY"]
        };
        for m in methods {
            sites.extend(a.sites(&format!("route:{m}:{path}"), false)?);
        }
    }
    sites.retain(|s| {
        matches!(s.role.as_str(), "provider" | "consumer")
            && s.evidence_kind != "dynamic_unknown"
            && contract_keys_match(&s.contract_key, key)
    });
    Ok(sites)
}
pub(super) fn peers(
    a: &dyn ContextAdapter,
    owner: &str,
    required_source_role: Option<&str>,
    out: &mut BTreeSet<ContractSiteHit>,
) -> T3Result<()> {
    for site in a.sites(owner, true)? {
        if !matches!(site.role.as_str(), "provider" | "consumer")
            || site.evidence_kind == "dynamic_unknown"
            || required_source_role.is_some_and(|role| site.role != role)
        {
            continue;
        }
        out.extend(
            matching(a, &site.contract_key)?
                .into_iter()
                .filter(|s| s.role != site.role),
        );
    }
    Ok(())
}
/// A protocol key selects both roles. A symbol selects its opposite role.
pub fn contract_peers(view: ContextView<'_>, target: &str) -> T3Result<Vec<ContractSiteHit>> {
    with_adapter(view, |a| {
        let mut out = BTreeSet::new();
        if ["rpc:", "route:", "sql:"]
            .iter()
            .any(|prefix| target.starts_with(prefix))
        {
            out.extend(matching(a, target)?);
        } else {
            for s in a.resolve(target)? {
                peers(a, &s.id, None, &mut out)?;
            }
        }
        Ok(out.into_iter().collect())
    })
}
fn hook_recall_with(
    a: &dyn ContextAdapter,
    prompt: Option<&str>,
    max_modules: usize,
    max_hubs: usize,
    max_hits: usize,
    mut fast_search: impl FnMut(&str, usize) -> T3Result<Vec<SymbolHit>>,
) -> T3Result<HookRecallPayload> {
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for token in extract_prompt_code_tokens(prompt.unwrap_or_default())
        .into_iter()
        .take(4)
    {
        if hits.len() >= max_hits {
            break;
        }
        // Exact identifiers and paths need no FTS ranking or family expansion.
        let mut matches = a.resolve(&token)?;
        if matches.is_empty() {
            matches = fast_search(&token, max_hits)?;
        }
        for s in matches {
            if seen.insert(s.id.clone()) {
                hits.push(HookSymbolHit {
                    id: s.id,
                    kind: s.kind,
                    qualified_name: s.qualified_name,
                    rel_path: s.rel_path,
                    line_start: s.line_start,
                    caller_count: s.caller_count,
                    signature: s.signature,
                });
            }
            if hits.len() >= max_hits {
                break;
            }
        }
    }
    Ok(HookRecallPayload {
        skeleton: a.skeleton(max_modules, max_hubs)?,
        hits,
        stale: a.snapshot_stale()?,
    })
}

/// Recall from the indexed snapshot only, with at most four distinct prompt tokens.
pub fn hook_recall_readonly(
    view: ContextView<'_>,
    prompt: Option<&str>,
    max_modules: usize,
    max_hubs: usize,
    max_hits: usize,
) -> T3Result<HookRecallPayload> {
    match view {
        ContextView::Resident(snap) => {
            hook_recall_with(snap, prompt, max_modules, max_hubs, max_hits, |tok, lim| {
                let mut hits = snap.search_with_mode(tok, None, None, lim, false);
                if !snap.has_fts {
                    for (index, hit) in hits.iter_mut().enumerate() {
                        hit.score = Some(legacy_score(index));
                    }
                }
                Ok(hits)
            })
        }
        ContextView::Store(store) => {
            let _snap = store.read_snapshot()?;
            let session = StoreContextSession::new(store);
            hook_recall_with(
                &session,
                prompt,
                max_modules,
                max_hubs,
                max_hits,
                |tok, lim| {
                    if !session.has_core_tables()? {
                        return Ok(Vec::new());
                    }
                    if !session.graph.has_fts() {
                        return legacy_search(
                            session.graph,
                            session.rebindings()?,
                            tok,
                            None,
                            None,
                            lim,
                        );
                    }
                    session.graph.search_with_rebindings_mode(
                        tok,
                        None,
                        None,
                        lim,
                        session.rebindings()?,
                        false,
                    )
                },
            )
        }
    }
}

/// Return advisory co-change peers without adding edges to static traversals.
pub fn cochange_peers(
    view: ContextView<'_>,
    paths: &[String],
    limit: usize,
) -> T3Result<Vec<CoChangeHit>> {
    use std::cmp::Reverse;
    let seeds: BTreeSet<_> = paths
        .iter()
        .map(|p| normalize_rel_path(p))
        .filter(|p| !p.is_empty())
        .collect();
    if limit == 0 || seeds.is_empty() {
        return Ok(vec![]);
    }
    with_adapter(view, |a| {
        let mut best = BTreeMap::new();
        for path in &seeds {
            a.co_edges(path, &mut |peer, n, w| {
                if !seeds.contains(peer) {
                    let rank = (Reverse(w), Reverse(n), path);
                    let entry = best.entry(peer.to_owned()).or_insert(rank);
                    *entry = rank.min(*entry);
                }
            })?;
        }
        let mut ranked: Vec<_> = best
            .into_iter()
            .map(|(peer, (w, n, p))| (w, n, peer, p))
            .collect();
        ranked.sort_unstable();
        let mut hits = Vec::new();
        for (Reverse(w), Reverse(n), peer, path) in ranked {
            if crate::census::classify_source_path(&peer).is_some() && a.file_sha(&peer)?.is_none()
            {
                continue;
            }
            hits.push(CoChangeHit {
                rel_path: path.clone(),
                peer_path: peer,
                co_commits: n,
                weight: crate::store::cochange::weight(w),
            });
            if hits.len() == limit {
                break;
            }
        }
        Ok(hits)
    })
}
