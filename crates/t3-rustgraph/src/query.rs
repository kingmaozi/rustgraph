//! Fast overlay-aware RustGraph queries, BFS impact analysis, Tarjan SCC cycles,
//! and deterministic anti-bloat reports.

pub(crate) mod hybrid;
pub(crate) mod priority;
#[cfg(test)]
mod r30_summary_tests;
pub(crate) mod walk;
use crate::census::module_bucket_for_path;
use crate::schema::sqlite_err;
use crate::store::RustGraph;
use crate::store::scope::{
    LazyRebindings, ReadSnapshot, SnapshotStamp, TargetRebind, VisibleScope,
};
use crate::types::{
    BloatReport, DuplicateWheelGroup, EdgeHit, ImpactReport, ModuleCycle, ModuleSummary,
    OversizedFileSignal, OversizedSymbolSignal, ProjectSkeleton, RustGraphStatus, SymbolHit,
};
use rusqlite::OptionalExtension;
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use t3_core::T3Result;

pub(crate) use crate::types::LangFamily;
pub use crate::types::{BloatThresholds, extract_prompt_code_tokens};

fn family_names(lang: &str) -> String {
    let family = LangFamily::from_storage(lang);
    let group: &[&str] = match family {
        LangFamily::Other => &[lang],
        _ => family.storage_names(),
    };
    serde_json::json!(group).to_string()
}

/// Oversized file line threshold for deterministic bloat signals.
pub const BLOAT_FILE_LINES: u32 = 600;
/// Oversized function/method line span threshold.
pub const BLOAT_FUNC_LINES: u32 = 120;
/// High parameter count threshold.
pub const BLOAT_PARAM_COUNT: u32 = 7;

fn build_fts_query(raw: &str) -> String {
    let mut terms = Vec::new();
    for token in raw.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-')) {
        let trimmed = token.trim();
        if trimmed.len() >= 2 {
            let escaped = trimmed.replace('"', "\"\"");
            terms.push(format!("\"{escaped}\"*"));
        }
    }
    if terms.is_empty() {
        String::new()
    } else {
        terms.join(if raw.contains('.') { " AND " } else { " OR " })
    }
}

struct SeedStub {
    id: String,
    name: String,
    kind: String,
    rel_path: String,
    qualified_name: String,
}

pub(crate) fn normalize_language(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim).filter(|s| !s.is_empty()).map(|s| {
        crate::Language::parse(s)
            .map_or_else(|| s.to_ascii_lowercase(), |lang| lang.as_str().to_owned())
    })
}

impl RustGraph {
    /// Searches indexed symbols using FTS5 BM25 + exact/prefix name boost.
    pub fn search(
        &self,
        query: &str,
        lang: Option<&str>,
        kind: Option<&str>,
        limit: usize,
    ) -> T3Result<Vec<SymbolHit>> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let _snapshot = self.read_snapshot()?;
        let rebindings = LazyRebindings::open_lazy(&self.conn, &self.storage_wt())?;
        self.search_with_rebindings(query, lang, kind, limit, &rebindings)
    }

    pub(crate) fn search_with_rebindings(
        &self,
        query: &str,
        lang: Option<&str>,
        kind: Option<&str>,
        limit: usize,
        rebindings: &LazyRebindings,
    ) -> T3Result<Vec<SymbolHit>> {
        self.search_with_rebindings_mode(query, lang, kind, limit, rebindings, true)
    }

    pub(crate) fn search_with_rebindings_mode(
        &self,
        query: &str,
        lang: Option<&str>,
        kind: Option<&str>,
        limit: usize,
        rebindings: &LazyRebindings,
        allow_compound_fallback: bool,
    ) -> T3Result<Vec<SymbolHit>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let clamped_limit = limit.clamp(1, 50);
        let scope_id = self.storage_wt();
        let wt = scope_id.as_str();
        let (has_fts_tokens, _, _) = crate::store::side_table_capabilities(&self.conn, wt)?;
        let lang_norm = normalize_language(lang);
        let kind_norm = kind
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        let prefer_prod = !priority::wants_tests(trimmed);
        let mut scored: HashMap<String, f64> = HashMap::new();

        // 1. Exact and prefix symbol name hits receive highest priority.
        {
            let escaped = trimmed
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let prefix_pat = format!("{escaped}%");
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT s.id, s.name, s.qualified_name,s.rel_path,s.signature FROM cg_symbols s \
                     LEFT JOIN cg_files cf ON cf.worktree_id=s.worktree_id AND cf.rel_path=s.rel_path \
                     WHERE (s.name = ?1 OR s.qualified_name = ?1 OR s.name LIKE ?2 ESCAPE '\\') AND (?4 IS NULL OR cf.lang=?4) AND (?5 IS NULL OR s.kind=?5) \
                     AND {}
                     ORDER BY (s.name=?1 OR s.qualified_name=?1) DESC",self.visible_scope(wt).symbol_visible("+s",3)),
                )
                .map_err(sqlite_err)?;
            let mut rows = stmt
                .query(params![trimmed, prefix_pat, wt, lang_norm, kind_norm])
                .map_err(sqlite_err)?;
            let mut counts = [0; 2];
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                let field = |i: usize| {
                    row.get_ref(i)
                        .ok()
                        .and_then(|v| v.as_str().ok())
                        .unwrap_or_default()
                };
                let (name, qname) = (field(1), field(2));
                let test = prefer_prod && priority::test_parts(field(3), qname, field(4));
                let count = &mut counts[usize::from(test)];
                if *count >= 60 {
                    continue;
                }
                *count += 1;
                let id = row.get::<_, String>(0).map_err(sqlite_err)?;
                let boost = if name == trimmed || qname == trimmed {
                    100.0
                } else {
                    50.0
                };
                let entry = scored.entry(id).or_insert(0.0);
                if boost > *entry {
                    *entry = boost;
                }
                if counts[0] == 60 {
                    break;
                }
            }
        }

        let scope = self.visible_scope(wt);
        let mut routes = self
            .conn
            .prepare_cached(&format!(
                "SELECT s.id,e.edge_kind,e.worktree_id,e.src_rel_path
             FROM cg_edges e CROSS JOIN cg_symbols s ON s.id=e.src_symbol_id
             JOIN cg_files f ON f.worktree_id=s.worktree_id AND f.rel_path=s.rel_path
             WHERE +e.edge_kind IN ('route_handler','sql_table') AND e.dst_name=?1
               AND {} AND {} AND (?3 IS NULL OR f.lang=?3) AND (?4 IS NULL OR s.kind=?4) {}",
                edge_scopes(wt, 2, rebindings.has_shared_sources()),
                scope.symbol_visible("+s", 2),
                probe_limit(wt, 50)
            ))
            .map_err(sqlite_err)?;
        let mut rows = routes
            .query(params![trimmed, wt, lang_norm, kind_norm])
            .map_err(sqlite_err)?;
        let mut remaining = 50;
        while remaining > 0
            && let Some(row) = rows.next().map_err(sqlite_err)?
        {
            if !visible_row(&self.conn, row, 2, 3, wt, rebindings)? {
                continue;
            }
            remaining -= 1;
            let id = row.get(0).map_err(sqlite_err)?;
            let kind: String = row.get(1).map_err(sqlite_err)?;
            scored
                .entry(id)
                .or_insert(if kind == "route_handler" { 100.0 } else { 35.0 });
        }
        let exact_identifier =
            !trimmed.contains(char::is_whitespace) && scored.values().any(|v| *v == 100.0);
        if exact_identifier {
            // Historical IDs are lookup keys only. Count live types toward the BFS limit.
            let roots = scored
                .iter()
                .filter_map(|(id, score)| (*score == 100.0).then_some(id));
            let mut family = Vec::new();
            let mut seen = HashSet::new();
            for root in roots {
                if seen.insert(root.clone()) {
                    family.push(root.clone());
                }
                if family.len() == 512 {
                    break;
                }
            }
            let mut children = self
                .conn
                .prepare_cached(&format!(
                    "SELECT e.src_symbol_id,e.worktree_id,e.src_rel_path FROM cg_edges e
                 WHERE e.dst_symbol_id=?1 AND +e.edge_kind IN ('extends','implements')
                   AND {}",
                    edge_scopes(wt, 2, rebindings.has_shared_sources())
                ))
                .map_err(sqlite_err)?;
            let mut ensured_up_to = 0usize;
            let mut cursor = 0;
            while cursor < family.len() && family.len() < 512 {
                if cursor >= ensured_up_to {
                    rebindings.ensure_for_symbol_ids(&self.conn, &family[ensured_up_to..])?;
                    ensured_up_to = family.len();
                }
                let current = family[cursor].clone();
                cursor += 1;
                let ensured = rebindings.ensure_for_symbol_ids(&self.conn, &[])?;
                let originals = ensured.originals(&current);
                let probes = std::iter::once((current.as_str(), false))
                    .chain(originals.iter().map(|id| (id.as_str(), true)));
                for (probe, inherited_only) in probes {
                    if family.len() == 512 {
                        break;
                    }
                    let mut rows = children.query(params![probe, wt]).map_err(sqlite_err)?;
                    while family.len() < 512
                        && let Some(row) = rows.next().map_err(sqlite_err)?
                    {
                        if !visible_row(&self.conn, row, 1, 2, wt, rebindings)?
                            || (inherited_only
                                && row.get::<_, String>(1).map_err(sqlite_err)? == wt)
                        {
                            continue;
                        }
                        let id: String = row.get(0).map_err(sqlite_err)?;
                        if seen.insert(id.clone()) {
                            family.push(id);
                        }
                    }
                }
            }
            let mut stmt = self
                .conn
                .prepare_cached(&format!(
                    "WITH fam(id) AS (SELECT value FROM json_each(?1))
                 SELECT s.id FROM fam CROSS JOIN cg_symbols s ON s.id=fam.id
                 JOIN cg_files f ON f.worktree_id=s.worktree_id AND f.rel_path=s.rel_path
                 WHERE {} AND s.kind IN ('interface','class','struct','trait','enum')
                   AND (?3 IS NULL OR f.lang=?3) AND (?4 IS NULL OR s.kind=?4)
                 ORDER BY s.id LIMIT 100",
                    scope.symbol_visible("+s", 2)
                ))
                .map_err(sqlite_err)?;
            for row in stmt
                .query_map(
                    params![
                        serde_json::json!(family).to_string(),
                        wt,
                        lang_norm,
                        kind_norm
                    ],
                    |r| r.get(0),
                )
                .map_err(sqlite_err)?
            {
                scored.entry(row.map_err(sqlite_err)?).or_insert(65.0);
            }
        }
        let exact_page = exact_identifier && scored.len() >= clamped_limit;
        // A file named after a symbol does not make every declaration in that
        // file a match. Exact identifiers have structural matches above.
        let symbol_query =
            exact_identifier || (trimmed.contains('.') && !trimmed.contains(char::is_whitespace));
        // 2. FTS5 search over name, qualified_name, rel_path, and signature.
        let mut fts_q = build_fts_query(trimmed);
        if symbol_query && !fts_q.is_empty() {
            let fields = if exact_identifier {
                "name qualified_name"
            } else {
                "name qualified_name signature"
            };
            fts_q = format!("{{{fields}}} : ({fts_q})");
        }
        if !fts_q.is_empty() {
            let (id, join) = if self.fts_external() {
                ("s.id", "s.rowid=f.rowid")
            } else {
                ("f.symbol_id", "s.id=f.symbol_id")
            };
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT {id}, bm25(cg_symbols_fts, 8.0, 6.0, 2.0, 1.5) AS rank, \
                     s.name, s.qualified_name, s.rel_path, s.signature \
                     FROM cg_symbols_fts f \
                     CROSS JOIN cg_symbols s ON {join} \
                     LEFT JOIN cg_files cf ON cf.worktree_id=s.worktree_id AND cf.rel_path=s.rel_path \
                     WHERE cg_symbols_fts MATCH ?1 AND (?4 IS NULL OR cf.lang=?4) AND (?5 IS NULL OR s.kind=?5) \
                     AND {}
                     ORDER BY rank ASC \
                     LIMIT ?3",self.visible_scope(wt).symbol_visible("s",2)),
                )
                .map_err(sqlite_err)?;
            let fetch_limit = clamped_limit.saturating_mul(4).max(30);
            let fetch = i64::try_from(fetch_limit).unwrap_or(60);
            let mut fts_hits: Vec<(String, f64)> = Vec::with_capacity(fetch_limit);
            for pass in 0..2 {
                let sql_limit = if pass == 0 { fetch } else { -1 };
                fts_hits.clear();
                let mut rows = stmt
                    .query(params![fts_q, wt, sql_limit, lang_norm, kind_norm])
                    .map_err(sqlite_err)?;
                let mut raw_rows = 0usize;
                let mut skipped = 0usize;
                while let Some(r) = rows.next().map_err(sqlite_err)? {
                    raw_rows += 1;
                    let field = |i: usize| {
                        r.get_ref(i)
                            .ok()
                            .and_then(|v| v.as_str().ok())
                            .unwrap_or_default()
                    };
                    let checked_fields = [
                        field(2),
                        field(3),
                        if symbol_query { "" } else { field(4) },
                        if exact_identifier { "" } else { field(5) },
                    ];
                    if !hybrid::fts_fields_match_query(trimmed, checked_fields) {
                        skipped += 1;
                        continue;
                    }
                    let id = r.get::<_, String>(0).map_err(sqlite_err)?;
                    let bm25_rank = r.get::<_, f64>(1).map_err(sqlite_err)?;
                    fts_hits.push((id, bm25_rank));
                    if fts_hits.len() >= fetch_limit {
                        break;
                    }
                }
                if pass == 1
                    || raw_rows < fetch_limit
                    || skipped == 0
                    || fts_hits.len() >= fetch_limit
                {
                    break;
                }
            }
            for (idx, (id, bm25_rank)) in fts_hits.into_iter().enumerate() {
                let fts_score = (30.0 / (1.0 + idx as f64)) + (-bm25_rank).clamp(0.0, 20.0);
                let score = scored.entry(id).or_insert(0.0);
                // Reserve disjoint score bands without changing legacy BM25 ordering.
                *score += if !has_fts_tokens {
                    fts_score
                } else if *score >= 50.0 {
                    fts_score.min(49.0)
                } else {
                    fts_score * 0.75
                };
            }
        }

        if has_fts_tokens && !exact_page {
            let tokens = crate::store::split_identifier_tokens(trimmed);
            let raw_terms: Vec<_> = tokens.split_whitespace().collect();
            let terms: Vec<_> = raw_terms.iter().map(|t| format!(r#""{t}""#)).collect();
            // Keep single-token expansion off legacy searches. An exact miss
            // may still be a component of a new grammar's compound identifier.
            let component =
                scored.is_empty() && terms.len() == 1 && tokens == trimmed && trimmed.len() > 1;
            if component
                || terms.len() > 1
                || (terms.len() == 1 && tokens != trimmed && trimmed.chars().count() > 1
                    // A discarded version suffix must not conflate sym_v1 with sym_v2.
                    && trimmed.chars().filter(|c|c.is_alphanumeric()).count()==tokens.chars().count())
            {
                let (id, join, weights) = if self.fts_tokens_contentless() {
                    ("s.id", "s.rowid=f.rowid", "8.0,1.5")
                } else {
                    ("f.symbol_id", "s.id=f.symbol_id", "0,0,8.0,1.5")
                };
                let sql = if !component
                    && wt.is_empty()
                    && lang_norm.is_none()
                    && kind_norm.is_none()
                {
                    if self.fts_tokens_contentless() {
                        "SELECT s.id FROM cg_symbols_fts_tokens f CROSS JOIN cg_symbols s ON s.rowid=f.rowid
                     WHERE cg_symbols_fts_tokens MATCH ?1 AND s.worktree_id=?2 AND ?4 IS NULL AND ?5 IS NULL AND ?6=0
                     AND rank MATCH 'bm25(8.0,1.5)' ORDER BY rank LIMIT ?3"
                    } else {
                        "SELECT symbol_id FROM cg_symbols_fts_tokens
                     WHERE cg_symbols_fts_tokens MATCH ?1 AND worktree_id=?2 AND ?4 IS NULL AND ?5 IS NULL AND ?6=0
                     AND rank MATCH 'bm25(0,0,8.0,1.5)' ORDER BY rank LIMIT ?3"
                    }
                } else {
                    &format!("SELECT {id},bm25(cg_symbols_fts_tokens,{weights}) AS distance
                     FROM cg_symbols_fts_tokens f CROSS JOIN cg_symbols s ON {join}
                     JOIN cg_files cf ON cf.worktree_id=s.worktree_id AND cf.rel_path=s.rel_path
                     WHERE cg_symbols_fts_tokens MATCH ?1 AND (?4 IS NULL OR cf.lang=?4) AND (?5 IS NULL OR s.kind=?5)
                     AND (?6=0 OR cf.lang IN ('shell','swift','c','cpp','powershell','java','kotlin','objc','zig'))
                     AND {}
                     ORDER BY distance,{id} LIMIT ?3",self.visible_scope(wt).symbol_visible("s",2))
                };
                let mut stmt = self.conn.prepare_cached(sql).map_err(sqlite_err)?;
                let mut field_stmt = self
                    .conn
                    .prepare_cached(
                        "SELECT name, qualified_name, rel_path FROM cg_symbols WHERE id = ?1",
                    )
                    .map_err(sqlite_err)?;
                for op in [" AND ", " OR "] {
                    // Partial expansion only for multi-word input, never a code identifier.
                    if op == " OR "
                        && (terms.len() < 2
                            || !trimmed.contains(char::is_whitespace)
                            || scored.len() >= clamped_limit)
                    {
                        break;
                    }
                    let tok_limit = i64::try_from(clamped_limit).unwrap_or(50);
                    let match_expr = if symbol_query {
                        format!("name_tokens : ({})", terms.join(op))
                    } else {
                        terms.join(op)
                    };
                    let mut tok_hits: Vec<String> = Vec::with_capacity(clamped_limit);
                    for pass in 0..2 {
                        let sql_limit = if pass == 0 { tok_limit } else { -1 };
                        tok_hits.clear();
                        let mut rows = stmt
                            .query(params![
                                &match_expr,
                                wt,
                                sql_limit,
                                lang_norm,
                                kind_norm,
                                component
                            ])
                            .map_err(sqlite_err)?;
                        let mut raw_rows = 0usize;
                        let mut skipped = 0usize;
                        while let Some(r) = rows.next().map_err(sqlite_err)? {
                            raw_rows += 1;
                            let sym_id = r.get::<_, String>(0).map_err(sqlite_err)?;
                            let matched = field_stmt
                                .query_row([sym_id.as_str()], |fr| {
                                    let f = |i: usize| {
                                        fr.get_ref(i)
                                            .ok()
                                            .and_then(|v| v.as_str().ok())
                                            .unwrap_or_default()
                                    };
                                    Ok(hybrid::token_fields_match_terms(
                                        &raw_terms,
                                        op == " AND ",
                                        [f(0), f(1), if symbol_query { "" } else { f(2) }],
                                    ))
                                })
                                .optional()
                                .map_err(sqlite_err)?
                                .unwrap_or(false);
                            if !matched {
                                skipped += 1;
                                continue;
                            }
                            tok_hits.push(sym_id);
                            if tok_hits.len() >= clamped_limit {
                                break;
                            }
                        }
                        if pass == 1
                            || raw_rows < clamped_limit
                            || skipped == 0
                            || tok_hits.len() >= clamped_limit
                        {
                            break;
                        }
                    }
                    let tier = if op == " AND " { 40.0 } else { 10.0 };
                    for (pos, sym_id) in tok_hits.into_iter().enumerate() {
                        let score = scored.entry(sym_id).or_insert(0.0);
                        *score = score.max(tier + 9.0 / (1 + pos) as f64);
                    }
                }
            }
        }

        if allow_compound_fallback
            && !exact_page
            && self.has_fts()
            && scored.len() < clamped_limit
            && let Some(subtokens) = hybrid::compound_ascii_subtokens(trimmed)
        {
            self.apply_compound_fallback(
                &subtokens,
                has_fts_tokens,
                wt,
                &scope,
                lang_norm.as_deref(),
                kind_norm.as_deref(),
                &mut scored,
            )?;
        }

        if has_fts_tokens
            && let Some(terms) = hybrid::Terms::new(trimmed, exact_identifier, scored.is_empty())
            && terms.can_improve(&scored, clamped_limit)
        {
            let (doc, join) = if crate::schema::has_table(&self.conn, "cg_symbol_docs")? {
                (
                    "coalesce(d.comment,'')",
                    "LEFT JOIN cg_symbol_docs d ON d.symbol_id=s.id",
                )
            } else {
                ("''", "")
            };
            let sql=format!("SELECT s.id,s.name,s.qualified_name,s.rel_path,s.signature,{doc}
            FROM cg_symbols s {join}
            WHERE {} AND (?2 IS NULL OR s.kind=?2) AND (?3 IS NULL OR EXISTS(
            SELECT 1 FROM cg_files f WHERE f.worktree_id=s.worktree_id AND f.rel_path=s.rel_path AND f.lang=?3))",scope.symbol_visible("s",1));
            let mut stmt = self.conn.prepare_cached(&sql).map_err(sqlite_err)?;
            let mut rows = stmt
                .query(params![wt, kind_norm, lang_norm])
                .map_err(sqlite_err)?;
            while let Some(r) = rows.next().map_err(sqlite_err)? {
                let field = |i: usize| {
                    r.get_ref(i)
                        .ok()
                        .and_then(|v| v.as_str().ok())
                        .unwrap_or_default()
                };
                if let Some(score) = terms.score([field(1), field(2), field(3), field(4), field(5)])
                {
                    let current = scored.entry(field(0).to_owned()).or_default();
                    *current = current.max(score);
                }
            }
        }
        let ranked = hybrid::ranked(scored, |id| id.clone());
        let mut hits = Vec::new();
        let mut tests = Vec::new();
        for ranked in ranked.chunks(clamped_limit.max(16)) {
            let ids = ranked.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
            let mut symbols =
                hydrate_with_columns(&self.conn, &ids, wt, self.edge_features(), rebindings)?;
            for (sym_id, score) in ranked {
                let Some(mut hit) = symbols.remove(sym_id) else {
                    continue;
                };
                hit.score = Some((score * 100.0).round() / 100.0);
                if prefer_prod && priority::is_test_symbol(&hit) {
                    if tests.len() < clamped_limit {
                        tests.push(hit);
                    }
                } else {
                    hits.push(hit);
                    if hits.len() == clamped_limit {
                        return Ok(hits);
                    }
                }
            }
        }
        hits.extend(tests.into_iter().take(clamped_limit - hits.len()));
        Ok(hits)
    }

    #[allow(clippy::too_many_arguments, reason = "compound fallback helper")]
    fn apply_compound_fallback(
        &self,
        subtokens: &[String],
        has_fts_tokens: bool,
        wt: &str,
        scope: &VisibleScope,
        lang_norm: Option<&str>,
        kind_norm: Option<&str>,
        scored: &mut HashMap<String, f64>,
    ) -> T3Result<()> {
        let fts_sql = if self.fts_external() {
            "SELECT rowid FROM cg_symbols_fts WHERE cg_symbols_fts MATCH ?1"
        } else {
            "SELECT s.rowid FROM cg_symbols_fts f \
             CROSS JOIN cg_symbols s ON s.id = f.symbol_id \
             WHERE cg_symbols_fts MATCH ?1"
        };
        let tok_sql = if self.fts_tokens_contentless() {
            "SELECT rowid FROM cg_symbols_fts_tokens WHERE cg_symbols_fts_tokens MATCH ?1"
        } else {
            "SELECT s.rowid FROM cg_symbols_fts_tokens f \
             CROSS JOIN cg_symbols s ON s.id = f.symbol_id \
             WHERE cg_symbols_fts_tokens MATCH ?1"
        };
        let mut fts_stmt = self.conn.prepare_cached(fts_sql).map_err(sqlite_err)?;
        let mut tok_stmt = if has_fts_tokens {
            Some(self.conn.prepare_cached(tok_sql).map_err(sqlite_err)?)
        } else {
            None
        };

        let mut candidates: Option<HashSet<i64>> = None;
        for t in subtokens {
            let fts_pat = format!("\"{t}\"*");
            let tok_pat = format!("\"{t}\"");
            let mut next = HashSet::new();
            let mut insert = |rowid: i64| {
                if candidates.as_ref().is_none_or(|prev| prev.contains(&rowid)) {
                    next.insert(rowid);
                }
            };
            {
                let mut rows = fts_stmt.query([fts_pat.as_str()]).map_err(sqlite_err)?;
                while let Some(row) = rows.next().map_err(sqlite_err)? {
                    insert(row.get::<_, i64>(0).map_err(sqlite_err)?);
                }
            }
            if let Some(stmt) = tok_stmt.as_mut() {
                let mut rows = stmt.query([tok_pat.as_str()]).map_err(sqlite_err)?;
                while let Some(row) = rows.next().map_err(sqlite_err)? {
                    insert(row.get::<_, i64>(0).map_err(sqlite_err)?);
                }
            }
            if next.is_empty() {
                return Ok(());
            }
            candidates = Some(next);
        }

        let Some(matched) = candidates else {
            return Ok(());
        };
        let ids_vec: Vec<i64> = matched.into_iter().collect();
        let ids_json = serde_json::to_string(&ids_vec)
            .map_err(|err| t3_core::T3Error::Other(err.to_string()))?;
        let hydrate_sql = format!(
            "WITH ids(id) AS (SELECT value FROM json_each(?1)) \
             SELECT s.id, s.name, s.qualified_name, s.rel_path, s.signature \
             FROM ids CROSS JOIN cg_symbols s ON s.rowid = ids.id \
             LEFT JOIN cg_files cf ON cf.worktree_id = s.worktree_id AND cf.rel_path = s.rel_path \
             WHERE (?3 IS NULL OR cf.lang = ?3) AND (?4 IS NULL OR s.kind = ?4) AND {}",
            scope.symbol_visible("s", 2)
        );
        let mut stmt = self.conn.prepare_cached(&hydrate_sql).map_err(sqlite_err)?;
        let mut rows = stmt
            .query(params![ids_json, wt, lang_norm, kind_norm])
            .map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let field = |i: usize| {
                r.get_ref(i)
                    .ok()
                    .and_then(|v| v.as_str().ok())
                    .unwrap_or_default()
            };
            if let Some(score) = hybrid::compound_score(
                subtokens,
                field(1),
                field(2),
                field(3),
                field(4),
                has_fts_tokens,
            ) {
                let current = scored.entry(field(0).to_owned()).or_default();
                *current = current.max(score);
            }
        }
        Ok(())
    }

    /// Finds incoming callers / dependants of `target` (symbol ID, qualified name, or short name).
    pub fn callers(&self, target: &str, max_depth: u32, limit: usize) -> T3Result<Vec<EdgeHit>> {
        if target.trim().is_empty() {
            return Ok(Vec::new());
        }
        let _snapshot = self.read_snapshot()?;
        let rebindings = LazyRebindings::open_lazy(&self.conn, &self.storage_wt())?;
        self.callers_with_rebindings(target, max_depth, limit, &rebindings)
    }

    pub(crate) fn callers_with_rebindings(
        &self,
        target: &str,
        max_depth: u32,
        limit: usize,
        rebindings: &LazyRebindings,
    ) -> T3Result<Vec<EdgeHit>> {
        self.traverse_edges(target, true, max_depth, limit, None, rebindings)
    }

    /// Finds outgoing callees / dependencies of `target`.
    pub fn callees(&self, target: &str, max_depth: u32, limit: usize) -> T3Result<Vec<EdgeHit>> {
        if target.trim().is_empty() {
            return Ok(Vec::new());
        }
        let _snapshot = self.read_snapshot()?;
        let rebindings = LazyRebindings::open_lazy(&self.conn, &self.storage_wt())?;
        self.callees_with_rebindings(target, max_depth, limit, &rebindings)
    }

    pub(crate) fn callees_with_rebindings(
        &self,
        target: &str,
        max_depth: u32,
        limit: usize,
        rebindings: &LazyRebindings,
    ) -> T3Result<Vec<EdgeHit>> {
        self.traverse_edges(target, false, max_depth, limit, None, rebindings)
    }

    fn traverse_edges(
        &self,
        target: &str,
        incoming: bool,
        max_depth: u32,
        limit: usize,
        impact: Option<&[SymbolHit]>,
        rebindings: &LazyRebindings,
    ) -> T3Result<Vec<EdgeHit>> {
        self.traverse_edges_with_limit(
            target,
            incoming,
            max_depth,
            (limit.clamp(1, 100), 100),
            impact,
            rebindings,
        )
        .map(|(edges, _)| edges)
    }

    fn traverse_edges_with_limit(
        &self,
        target: &str,
        incoming: bool,
        max_depth: u32,
        (limit, step_limit): (usize, usize),
        impact: Option<&[SymbolHit]>,
        rebindings: &LazyRebindings,
    ) -> T3Result<(Vec<EdgeHit>, bool)> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Ok((Vec::new(), false));
        }
        let max_depth = max_depth.clamp(1, 4);
        let limit = limit.max(1);
        let scope_id = self.storage_wt();
        let wt = scope_id.as_str();

        let mut walk = walk::Walk::new(limit);
        let prefer_prod = impact.is_none() && !priority::wants_tests(trimmed);
        let mut covered_types = HashSet::new();
        let mut enqueue = |id: String, name: String, kind: &str, path: &str, qname: &str| {
            if walk::is_type(kind) {
                covered_types.insert((path.to_owned(), qname.to_owned()));
            }
            walk.seed(id, name);
        };
        if let Some(seeds) = impact {
            for s in seeds {
                enqueue(
                    s.id.clone(),
                    s.name.clone(),
                    &s.kind,
                    &s.rel_path,
                    &s.qualified_name,
                );
            }
        } else {
            for s in self.resolve_seed_stubs(trimmed, 24)? {
                enqueue(s.id, s.name, &s.kind, &s.rel_path, &s.qualified_name);
            }
        }
        if walk.count() == 0 {
            walk.seed(String::new(), trimmed.to_owned());
        }
        let mut seen_edges = HashSet::new();
        while let Some((sym_id, sym_name, depth)) = walk.pop(max_depth) {
            if impact.is_some() && depth == 0 && !sym_id.is_empty() && walk.count() < 200 {
                // Members share the owner's depth. Derived types enter via ordinary reverse edges.
                let mut stmt=self.conn.prepare_cached(
                    "SELECT m.id,m.name FROM cg_symbols t JOIN cg_symbols m
                    ON m.worktree_id=t.worktree_id AND m.rel_path=t.rel_path
                    WHERE t.id=?1 AND t.kind IN ('struct','class','enum','trait','interface')
                    AND m.kind IN ('method','function')
                    AND (m.qualified_name=t.qualified_name||'::'||m.name OR m.qualified_name=t.qualified_name||'.'||m.name)
                    ORDER BY m.line_start LIMIT 80"
                ).map_err(sqlite_err)?;
                let mut rows = stmt.query([&sym_id]).map_err(sqlite_err)?;
                while let Some(r) = rows.next().map_err(sqlite_err)? {
                    let id: String = r.get(0).map_err(sqlite_err)?;
                    walk.member(id, r.get(1).map_err(sqlite_err)?);
                }
            }
            let next_depth = depth + 1;
            let step_edges = if incoming {
                let (edges, step_truncated) = query_incoming_edges_with_limit(
                    &self.conn,
                    rebindings,
                    wt,
                    &sym_id,
                    &sym_name,
                    self.edge_features(),
                    (step_limit, prefer_prod),
                )?;
                walk.truncated |= step_truncated;
                edges
            } else {
                query_outgoing_edges(
                    &self.conn,
                    rebindings,
                    wt,
                    &sym_id,
                    self.has_qualifier(),
                    prefer_prod,
                )?
            };

            for (mut edge, is_test) in step_edges {
                if impact.is_some()
                    && !walk::follows(&edge.src_name, &edge.src_rel_path, &edge.edge_kind, depth)
                {
                    continue;
                }
                if impact.is_some() {
                    // A class already represented by an inheritance edge need not
                    // appear again for every internal call between its members.
                    if matches!(edge.edge_kind.as_str(), "extends" | "implements") {
                        covered_types.insert((edge.src_rel_path.clone(), edge.src_name.clone()));
                    } else if edge.edge_kind == "calls"
                        && let Some((owner, _)) = edge
                            .src_name
                            .rsplit_once("::")
                            .or_else(|| edge.src_name.rsplit_once('.'))
                        && covered_types.contains(&(edge.src_rel_path.clone(), owner.to_owned()))
                    {
                        continue;
                    }
                }
                edge.depth = next_depth;
                let dedup = (
                    edge.src_symbol_id.clone(),
                    edge.dst_symbol_id.clone(),
                    edge.dst_name.clone(),
                    edge.edge_kind.clone(),
                    edge.line,
                );
                if !seen_edges.insert(dedup) {
                    continue;
                }
                let test = prefer_prod && is_test;
                let next = if incoming {
                    (!edge.src_symbol_id.is_empty())
                        .then(|| (edge.src_symbol_id.clone(), edge.src_name.clone()))
                } else {
                    edge.dst_symbol_id
                        .as_ref()
                        .map(|id| (id.clone(), edge.dst_name.clone()))
                };
                if walk.push(next, edge, test) {
                    break;
                }
            }
            walk.finish_layer(depth);
        }
        Ok(walk.finish())
    }

    fn resolve_seed_stubs(&self, target: &str, limit: usize) -> T3Result<Vec<SeedStub>> {
        let scope_id = self.storage_wt();
        let wt = scope_id.as_str();
        // Drive visibility checks from indexed candidates. rel_path uses the composite
        // (worktree_id, rel_path) index, so restrict it to the possible source scopes.
        let mut stmt = self
            .conn
            .prepare_cached(&format!(
                "WITH cands(id) AS (
                SELECT id FROM cg_symbols WHERE id = ?1
                UNION SELECT id FROM cg_symbols WHERE qualified_name = ?1
                UNION SELECT id FROM cg_symbols WHERE name = ?1
                UNION SELECT id FROM cg_symbols WHERE worktree_id IN ({}) AND rel_path = ?1
             )
             SELECT s.id,s.name,s.kind,s.rel_path,s.qualified_name FROM cands CROSS JOIN cg_symbols s ON s.id = cands.id
             WHERE {}
             ORDER BY (s.id=?1) DESC,
                      s.kind IN ('struct','class','enum','trait','interface','table','view') DESC,
                      s.id ASC LIMIT {limit}",
                self.visible_scope(wt).file_scopes(2),self.visible_scope(wt).symbol_visible("+s", 2)
            ))
            .map_err(sqlite_err)?;
        stmt.query_map(params![target, wt], |r| {
            Ok(SeedStub {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                rel_path: r.get(3)?,
                qualified_name: r.get(4)?,
            })
        })
        .map_err(sqlite_err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(sqlite_err)
    }

    pub(crate) fn resolve_seed_symbols_with_rebindings(
        &self,
        limit: usize,
        target: &str,
        rebindings: &LazyRebindings,
    ) -> T3Result<Vec<SymbolHit>> {
        let scope_id = self.storage_wt();
        let wt = scope_id.as_str();
        let ids: Vec<_> = self
            .resolve_seed_stubs(target, limit)?
            .into_iter()
            .map(|s| s.id)
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut symbols =
            hydrate_with_columns(&self.conn, &ids, wt, self.edge_features(), rebindings)?;
        Ok(ids.iter().filter_map(|id| symbols.remove(id)).collect())
    }

    /// Computes multi-hop reverse blast radius for a symbol or relative file path.
    pub fn impact(&self, target: &str, max_depth: u32) -> T3Result<ImpactReport> {
        let _snapshot = self.read_snapshot()?;
        let rebindings = LazyRebindings::open_lazy(&self.conn, &self.storage_wt())?;
        self.impact_with_rebindings(target, max_depth, &rebindings)
    }

    pub(crate) fn impact_with_rebindings(
        &self,
        target: &str,
        max_depth: u32,
        rebindings: &LazyRebindings,
    ) -> T3Result<ImpactReport> {
        let depth = max_depth.clamp(1, 4);
        let matched_symbols =
            self.resolve_seed_symbols_with_rebindings(24, target.trim(), rebindings)?;
        let affected_symbols =
            self.traverse_edges(target, true, depth, 80, Some(&matched_symbols), rebindings)?;

        Ok(walk::report(
            target,
            depth,
            matched_symbols,
            affected_symbols,
        ))
    }

    #[allow(dead_code, reason = "standalone snapshot entry point")]
    pub(crate) fn impact_bounded(
        &self,
        target: &str,
        max_depth: u32,
        max_edges: usize,
    ) -> T3Result<(ImpactReport, bool)> {
        let _snapshot = self.read_snapshot()?;
        let rebindings = LazyRebindings::open_lazy(&self.conn, &self.storage_wt())?;
        self.impact_bounded_with_rebindings(target, max_depth, max_edges, &rebindings)
    }

    pub(crate) fn impact_bounded_with_rebindings(
        &self,
        target: &str,
        max_depth: u32,
        max_edges: usize,
        rebindings: &LazyRebindings,
    ) -> T3Result<(ImpactReport, bool)> {
        let depth = max_depth.clamp(1, 4);
        let matched_symbols =
            self.resolve_seed_symbols_with_rebindings(24, target.trim(), rebindings)?;
        let probe_limit = max_edges.saturating_add(1);
        let (mut affected_symbols, mut traversal_capped) = self.traverse_edges_with_limit(
            target,
            true,
            depth,
            (probe_limit, probe_limit),
            Some(&matched_symbols),
            rebindings,
        )?;
        if affected_symbols.len() > max_edges {
            traversal_capped = true;
            affected_symbols.truncate(max_edges);
        }

        Ok((
            walk::report(target, depth, matched_symbols, affected_symbols),
            traversal_capped,
        ))
    }

    /// Detects circular module dependencies via Tarjan's strongly connected components.
    pub fn detect_cycles(&self) -> T3Result<Vec<ModuleCycle>> {
        let _snapshot = self.read_snapshot()?;
        self.with_cycles(Clone::clone)
    }

    fn with_cycles<T>(&self, f: impl FnOnce(&Vec<ModuleCycle>) -> T) -> T3Result<T> {
        let mut cache = self.health_cache()?;
        if let Some(c) = &cache.cycles {
            return Ok(f(c));
        }
        Ok(f(cache
            .cycles
            .insert(cycles(&self.conn, &self.storage_wt())?)))
    }

    /// Produces deterministic anti-bloat and anti-blowup structural signals.
    pub fn bloat_signals(&self) -> T3Result<BloatReport> {
        self.bloat_signals_with_thresholds(BloatThresholds::DEFAULT)
    }

    pub fn bloat_signals_with_thresholds(&self, t: BloatThresholds) -> T3Result<BloatReport> {
        let _snapshot = self.read_snapshot()?;
        let scope_id = self.storage_wt();
        let wt = scope_id.as_str();

        if let Some(report) = self.health_cache()?.bloat.get(&t) {
            return Ok(report.clone());
        }
        let oversized_files = {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT rel_path, line_count, size_bytes FROM cg_files \
                     WHERE line_count >= ?1 \
                     AND {}
                     ORDER BY line_count DESC, rel_path LIMIT 25",
                    self.visible_scope(wt).file_visible("cg_files", 2, true)
                ))
                .map_err(sqlite_err)?;
            let rows = stmt
                .query_map(params![i64::from(t.file_lines), wt], |r| {
                    Ok(OversizedFileSignal {
                        rel_path: r.get(0)?,
                        line_count: u32::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                        size_bytes: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    })
                })
                .map_err(sqlite_err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_err)?
        };

        let oversized = |metric: &str, threshold: u32| -> T3Result<Vec<OversizedSymbolSignal>> {
            let visible = self.visible_scope(wt).symbol_visible("cg_symbols", 2);
            let mut stmt = self
                .conn
                .prepare_cached(&format!(
                "SELECT qualified_name,rel_path,line_start,line_span,param_count FROM cg_symbols
                 WHERE kind IN ('function','method') AND {metric}>=?1 AND {visible}
                 ORDER BY {metric} DESC, rel_path,line_start,qualified_name LIMIT 25"))
                .map_err(sqlite_err)?;
            stmt.query_map(params![threshold, wt], |r| {
                Ok(OversizedSymbolSignal {
                    qualified_name: r.get(0)?,
                    rel_path: r.get(1)?,
                    line_start: u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                    line_span: u32::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                    param_count: u32::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                })
            })
            .and_then(Iterator::collect)
            .map_err(sqlite_err)
        };
        let oversized_functions = oversized("line_span", t.func_lines)?;
        let high_param_functions = oversized("param_count", t.param_count)?;

        let duplicate_wheels = {
            // Index order also preserves the hash tie-breaker for equal spans.
            let mut dupes = Vec::<DuplicateWheelGroup>::new();
            let scope = self.visible_scope(wt);
            // Preserve the original partial-index scan on the base and legacy layouts.
            let sql = if !scope.has_shares() {
                format!(
                    "SELECT body_hash, line_span, rel_path, qualified_name, line_start \
                     FROM cg_symbols \
                     WHERE body_hash <> '' \
                     AND {} ORDER BY body_hash",
                    VisibleScope::new(wt).symbol_visible("+cg_symbols", 1)
                )
            } else {
                format!(
                    "SELECT body_hash, line_span, rel_path, qualified_name, line_start
                         FROM cg_symbols WHERE body_hash <> '' AND {} ORDER BY body_hash",
                    scope.symbol_visible("+cg_symbols", 1)
                )
            };
            let mut stmt = self.conn.prepare(&sql).map_err(sqlite_err)?;
            let rows = stmt
                .query_map([wt], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        u32::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        u32::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                    ))
                })
                .map_err(sqlite_err)?;
            for row in rows {
                let (hash, span, path, qname, line) = row.map_err(sqlite_err)?;
                let location = format!("{path}:{line} ({qname})");
                if let Some(group) = dupes.last_mut().filter(|g| g.body_hash == hash) {
                    group.line_span = group.line_span.max(span);
                    group.locations.push(location);
                } else {
                    dupes.push(DuplicateWheelGroup {
                        body_hash: hash,
                        line_span: span,
                        locations: vec![location],
                    });
                }
            }
            dupes.retain(|g| g.locations.len() >= 2);
            dupes.sort_by_key(|a| std::cmp::Reverse(a.line_span));
            dupes.truncate(20);
            dupes.shrink_to_fit();
            for group in &mut dupes {
                group.locations.sort();
            }
            dupes
        };

        let module_cycles = self.with_cycles(Clone::clone)?;

        let report = BloatReport {
            oversized_files,
            oversized_functions,
            high_param_functions,
            duplicate_wheels,
            module_cycles,
        };
        let mut cache = self.health_cache()?;
        if cache.bloat.len() >= 16 {
            cache.bloat.clear()
        }
        cache.bloat.insert(t, report.clone());
        Ok(report)
    }

    /// Builds a compact architectural skeleton for hooks, MCP `initialize`, and `context-pack`.
    pub fn project_skeleton(
        &self,
        max_modules: usize,
        max_hubs: usize,
    ) -> T3Result<ProjectSkeleton> {
        let fits = max_modules <= 24 && max_hubs <= 24;
        let direct = fits && self.read_only && !self.is_linked_worktree;
        let summary = |wt: &str| -> T3Result<_> {
            let mut result = cached_skeleton(&self.conn, wt)?;
            if let Some(skeleton) = &mut result {
                skeleton.top_modules.truncate(max_modules);
                skeleton.hub_symbols.truncate(max_hubs);
            }
            Ok(result)
        };
        // Base summaries validate their own metadata and need no layout or slot
        // lookup. Release our snapshot on a miss so read_snapshot can load it.
        if direct {
            let _snapshot = ReadSnapshot::begin(&self.conn)?;
            if let Some(result) = summary("")? {
                return Ok(result);
            }
        }
        let _snapshot = self.read_snapshot()?;
        let scope_id = self.storage_wt();
        let wt = scope_id.as_str();
        // Same-connection edits after sync (e.g. an in-place rank repair)
        // are not covered by the published summary.
        if fits
            && !direct
            && self.has_hook_summary()
            && self.conn.total_changes() == self.synced_changes
            && let Some(result) = summary(wt)?
        {
            return Ok(result);
        }
        // Recheck legacy capabilities in this snapshot, including for a reader
        // opened before a downgrade or a table replacement.
        let (_, rank, fan_in) = crate::store::side_table_capabilities(&self.conn, wt)?;
        live_skeleton(&self.conn, wt, rank, fan_in, max_modules, max_hubs)
    }

    /// Returns diagnostic statistics for this RustGraph database.
    pub fn status(&self) -> T3Result<RustGraphStatus> {
        let _snapshot = self.read_snapshot()?;
        let scope_id = self.storage_wt();
        let wt = scope_id.as_str();
        let mut languages: BTreeMap<String, u32> = BTreeMap::new();
        let mut modules: BTreeSet<String> = BTreeSet::new();
        let mut file_count = 0u32;

        {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT rel_path, lang FROM cg_files \
                 WHERE {}",
                    self.visible_scope(wt).file_visible("cg_files", 1, true)
                ))
                .map_err(sqlite_err)?;
            let rows = stmt
                .query_map([wt], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(sqlite_err)?;
            for row in rows {
                let (rel, lang) = row.map_err(sqlite_err)?;
                file_count = file_count.saturating_add(1);
                modules.insert(module_bucket_for_path(&rel));
                if !lang.is_empty() {
                    let entry = languages.entry(lang).or_insert(0);
                    *entry = entry.saturating_add(1);
                }
            }
        }

        let symbol_count = self
            .conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM cg_symbols WHERE {}",
                    self.visible_scope(wt).symbol_visible("cg_symbols", 1)
                ),
                [wt],
                |r| r.get(0),
            )
            .map_err(sqlite_err)?;
        let (_, _, fan_in) = crate::store::side_table_capabilities(&self.conn, wt)?;
        let edge_count = visible_edge_count(&self.conn, wt, fan_in)?;
        let stamp = SnapshotStamp::load(&self.conn, wt)?;
        let cycle_count = self.with_cycles(Vec::len)?;

        Ok(RustGraphStatus {
            ok: true,
            available: true,
            stale: self.lock_busy || stamp.stale(wt),
            schema_version: stamp.schema_version,
            db_path: self.db_path.to_string_lossy().into_owned(),
            canonical_slug: self.canonical_slug.clone(),
            is_linked_worktree: self.is_linked_worktree,
            worktree_id: self.public_worktree_id.clone(),
            indexed_head: stamp.indexed_head,
            file_count,
            symbol_count,
            edge_count,
            module_count: u32::try_from(modules.len()).unwrap_or(u32::MAX),
            cycle_count,
            languages,
        })
    }
}

fn cycles(conn: &Connection, wt: &str) -> T3Result<Vec<ModuleCycle>> {
    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut stmt = conn
        .prepare("SELECT src_module, dst_module FROM cg_module_deps WHERE worktree_id = ?1")
        .map_err(sqlite_err)?;
    let rows = stmt
        .query_map([wt], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(sqlite_err)?;
    for row in rows {
        let (src, dst) = row.map_err(sqlite_err)?;
        adj.entry(src).or_default().push(dst.clone());
        adj.entry(dst).or_default();
    }
    for neighbors in adj.values_mut() {
        neighbors.sort();
        neighbors.dedup();
    }
    Ok(tarjan_scc(&adj))
}

fn cached_skeleton(conn: &Connection, wt: &str) -> T3Result<Option<ProjectSkeleton>> {
    const SUMMARY: &str =
        "SELECT total_files,total_symbols,total_edges,cycle_count,top_modules_json,hub_symbols_json
         FROM cg_hook_summary WHERE worktree_id=?1
         AND (SELECT value FROM cg_meta WHERE key='schema_version')=CAST(?2 AS TEXT)
         AND EXISTS(SELECT 1 FROM cg_meta WHERE key=?3 AND value<>'')";
    let decode = |r: &rusqlite::Row<'_>| {
        let modules = r.get_ref(4)?.as_str()?;
        let hubs = r.get_ref(5)?.as_str()?;
        let mut result = ProjectSkeleton {
            total_files: r.get(0)?,
            total_symbols: r.get(1)?,
            total_edges: r.get(2)?,
            cycle_count: usize::try_from(r.get::<_, u32>(3)?).unwrap_or(usize::MAX),
            ..ProjectSkeleton::default()
        };
        let (Ok(m), Ok(h)) = (serde_json::from_str(modules), serde_json::from_str(hubs)) else {
            return Ok(None);
        };
        result.top_modules = m;
        result.hub_symbols = h;
        Ok(Some(result))
    };
    let version = crate::schema::SCHEMA_VERSION;
    // Only overlays depend on the generation recorded by the base writer.
    // A linked summary published by an incomplete sync has no seen row: it
    // may be reused only while the derived credential still matches the
    // current base generation and this row's computed_at_ms exactly. A
    // present-but-mismatched seen row, a missing/empty base, or a stale or
    // corrupt credential keeps the live fallback (and stale stays true).
    let row = if wt.is_empty() {
        conn.query_row(SUMMARY, params![wt, version, "pagerank_version"], decode)
    } else {
        let sql = format!(
            "{SUMMARY} AND (
                        (SELECT value FROM cg_meta WHERE key=?4)=
                            (SELECT value FROM cg_meta WHERE key='base_sync_gen')
                        OR (
                            NOT EXISTS(SELECT 1 FROM cg_meta WHERE key=?4)
                            AND EXISTS(SELECT 1 FROM cg_meta
                                       WHERE key='base_sync_gen' AND value<>'')
                            AND (SELECT value FROM cg_meta WHERE key=?5)=
                                ((SELECT value FROM cg_meta
                                  WHERE key='base_sync_gen')
                                 || ':' || CAST(computed_at_ms AS TEXT))
                        )
                     )"
        );
        conn.query_row(
            &sql,
            params![
                wt,
                version,
                crate::store::scope_key("pagerank_version", wt),
                format!("wt_base_sync_gen:{wt}"),
                format!("hook_summary_gen:{wt}")
            ],
            decode,
        )
    }
    .optional();
    // A long-lived reader may see a table dropped by a legacy writer.
    match row {
        Ok(result) => Ok(result.flatten()),
        Err(e)
            if e.sqlite_error_code() == Some(rusqlite::ErrorCode::Unknown)
                && (!crate::schema::has_table(conn, "cg_hook_summary")?
                    || !crate::schema::has_table(conn, "cg_meta")?) =>
        {
            Ok(None)
        }
        Err(e) => Err(sqlite_err(e)),
    }
}

fn live_skeleton(
    conn: &Connection,
    wt: &str,
    has_pagerank: bool,
    has_pagerank_fan_in: bool,
    max_modules: usize,
    max_hubs: usize,
) -> T3Result<ProjectSkeleton> {
    let mut modules: HashMap<String, ModuleSummary> = HashMap::new();
    let mut test_paths = Vec::new();
    let mut total_files = 0u32;

    let mut total_symbols = 0u32;
    // Older databases and overlay scopes have no materialized base summary.
    let cached = if wt.is_empty() && has_pagerank_fan_in {
        conn.query_row(
            "SELECT (SELECT value FROM cg_meta WHERE key='base_file_counts')",
            [],
            |r| r.get::<_, Option<String>>(0),
        )
        .map_err(sqlite_err)?
    } else {
        None
    };
    let sql = if cached.is_some() {
        "SELECT key,value FROM json_each(?1)"
    } else {
        &format!(
            "WITH visible AS (
             SELECT worktree_id,rel_path FROM cg_files WHERE {})
             SELECT f.rel_path,COUNT(s.rel_path) FROM visible f LEFT JOIN cg_symbols s
             ON s.worktree_id=f.worktree_id AND s.rel_path=f.rel_path GROUP BY f.rel_path",
            VisibleScope::for_conn(conn, wt)?.file_visible("cg_files", 1, true)
        )
    };
    {
        let mut stmt = conn.prepare_cached(sql).map_err(sqlite_err)?;
        let mut rows = stmt
            .query([cached.as_deref().unwrap_or(wt)])
            .map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let rel: String = row.get(0).map_err(sqlite_err)?;
            let count: u32 = row.get(1).map_err(sqlite_err)?;
            let bucket = module_bucket_for_path(&rel);
            if crate::store::is_test_rel_path(&rel) {
                test_paths.push(rel);
            }
            total_files = total_files.saturating_add(1);
            total_symbols = total_symbols.saturating_add(count);
            let module = modules.entry(bucket.clone()).or_insert(ModuleSummary {
                module: bucket,
                file_count: 0,
                symbol_count: 0,
                incoming_deps: 0,
                outgoing_deps: 0,
            });
            module.file_count += 1;
            module.symbol_count += count;
        }
    }
    let total_edges = visible_edge_count(conn, wt, has_pagerank_fan_in)?;
    let mut stmt = conn
        .prepare("SELECT src_module,dst_module,edge_count FROM cg_module_deps WHERE worktree_id=?1")
        .map_err(sqlite_err)?;
    let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
    while let Some(row) = rows.next().map_err(sqlite_err)? {
        let count = u32::try_from(row.get::<_, i64>(2).map_err(sqlite_err)?).unwrap_or(0);
        if let Some(src) = modules.get_mut(&row.get::<_, String>(0).map_err(sqlite_err)?) {
            src.outgoing_deps += count;
        }
        if let Some(dst) = modules.get_mut(&row.get::<_, String>(1).map_err(sqlite_err)?) {
            dst.incoming_deps += count;
        }
    }
    let mut top_modules: Vec<_> = modules.into_values().collect();
    top_modules.sort_by(|a, b| {
        b.symbol_count
            .cmp(&a.symbol_count)
            .then_with(|| b.incoming_deps.cmp(&a.incoming_deps))
            .then_with(|| a.module.cmp(&b.module))
    });
    top_modules.truncate(max_modules);

    let hub_symbols = {
        let hubs = if wt.is_empty() {
            "SELECT s.qualified_name AS qname, s.rel_path AS rpath, s.line_start, COUNT(e.id) AS fan_in,s.id AS sid \
                 FROM cg_edges e \
                 JOIN cg_symbols s ON s.id = e.dst_symbol_id \
                 WHERE e.worktree_id = ?1 \
                 GROUP BY s.id"
        } else {
            let scope = VisibleScope::for_conn(conn, wt)?;
            &format!(
                "SELECT live.qualified_name AS qname,live.rel_path AS rpath,live.line_start,
                COUNT(e.id) AS fan_in,live.id AS sid FROM cg_edges e
                JOIN cg_symbols raw ON raw.id=e.dst_symbol_id
                JOIN cg_symbols live ON live.id=CASE WHEN {} THEN raw.id ELSE
                (SELECT s.id FROM cg_symbols s WHERE s.rel_path=raw.rel_path
                AND s.qualified_name=raw.qualified_name AND s.kind=raw.kind AND {}
                ORDER BY s.line_start,s.id LIMIT 1) END
                WHERE {} GROUP BY live.id",
                scope.symbol_visible("raw", 1),
                scope.symbol_visible("s", 1),
                scope.edge_visible("e", 1)
            )
        };
        // Use the dependency resolver's path rules on the already visible
        // files, so cached and legacy rankings cannot disagree about tests.
        let weight = "CASE WHEN rpath IN (SELECT value FROM json_each(?3)) THEN 0.25 ELSE 1 END";
        // Small requests must see the same candidate set as the cached top 24.
        let sql = if has_pagerank && has_pagerank_fan_in {
            format!(
                "WITH top AS MATERIALIZED (
                  SELECT symbol_id,rank,fan_in FROM cg_pagerank
                  WHERE worktree_id=?1 ORDER BY rank DESC LIMIT max(384,?2*16))
                 SELECT s.qualified_name,s.rel_path AS rpath,s.line_start,t.fan_in
                 FROM top t JOIN cg_symbols s ON s.id=t.symbol_id WHERE t.fan_in>0
                 ORDER BY t.rank * {weight} DESC,t.fan_in DESC,s.qualified_name,s.id LIMIT ?2"
            )
        } else if has_pagerank {
            format!(
                    "WITH hubs AS ({hubs}) SELECT hubs.* FROM hubs
                    LEFT JOIN cg_pagerank pr ON pr.worktree_id=?1 AND pr.symbol_id=hubs.sid
                    ORDER BY COALESCE(pr.rank,0) * {weight} DESC,fan_in DESC,qname ASC,sid LIMIT ?2"
                )
        } else {
            format!("{hubs} ORDER BY fan_in * {weight} DESC,fan_in DESC,qname ASC LIMIT ?2")
        };
        let mut stmt = conn.prepare(&sql).map_err(sqlite_err)?;
        let rows = stmt
            .query_map(
                params![
                    wt,
                    i64::try_from(max_hubs).unwrap_or(6),
                    serde_json::json!(test_paths).to_string()
                ],
                |r| {
                    let qname: String = r.get(0)?;
                    let path: String = r.get(1)?;
                    let line: i64 = r.get(2)?;
                    let fan_in: i64 = r.get(3)?;
                    Ok(format!("{qname} ({path}:{line}, {fan_in} refs)"))
                },
            )
            .map_err(sqlite_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_err)?
    };

    let cycle_count = cycles(conn, wt)?.len();

    Ok(ProjectSkeleton {
        total_files,
        total_symbols,
        total_edges,
        cycle_count,
        top_modules,
        hub_symbols,
    })
}

fn visible_edge_count(conn: &Connection, wt: &str, has_pagerank_fan_in: bool) -> T3Result<u32> {
    let sql = if wt.is_empty() && has_pagerank_fan_in {
        "SELECT COALESCE((SELECT CAST(value AS INTEGER) FROM cg_meta WHERE key='base_edge_count'),
            (SELECT COUNT(*) FROM cg_edges WHERE worktree_id=?1))"
    } else if wt.is_empty() {
        "SELECT COUNT(*) FROM cg_edges WHERE worktree_id=?1"
    } else {
        &format!(
            "SELECT COUNT(*) FROM cg_edges WHERE {}",
            VisibleScope::for_conn(conn, wt)?.edge_visible("cg_edges", 1)
        )
    };
    conn.query_row(sql, [wt], |r| r.get(0)).map_err(sqlite_err)
}

pub(crate) fn materialize_summary(conn: &Connection, wt: &str, now: i64) -> T3Result<()> {
    let mut result = live_skeleton(conn, wt, true, true, usize::MAX, 24)?;
    conn.execute("DELETE FROM cg_arch_slice WHERE worktree_id=?1", [wt])
        .map_err(sqlite_err)?;
    let mut insert=conn.prepare("INSERT INTO cg_arch_slice(worktree_id,module,file_count,symbol_count,incoming_deps,outgoing_deps) VALUES (?1,?2,?3,?4,?5,?6)").map_err(sqlite_err)?;
    for m in &result.top_modules {
        insert
            .execute(params![
                wt,
                m.module,
                m.file_count,
                m.symbol_count,
                m.incoming_deps,
                m.outgoing_deps
            ])
            .map_err(sqlite_err)?;
    }
    result.top_modules.truncate(24);
    conn.execute(
        "INSERT OR REPLACE INTO cg_hook_summary
         (worktree_id,total_files,total_symbols,total_edges,cycle_count,top_modules_json,hub_symbols_json,computed_at_ms)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
          wt,result.total_files,result.total_symbols,result.total_edges,
          i64::try_from(result.cycle_count).unwrap_or(i64::MAX),
          serde_json::json!(result.top_modules).to_string(),
          serde_json::json!(result.hub_symbols).to_string(),now
        ]
    ).map_err(sqlite_err)?;
    if !wt.is_empty() {
        // Same transaction as the summary publish above (the caller owns the
        // transaction). An incomplete linked sync leaves no seen row, so
        // bind this row to the current base generation and its
        // computed_at_ms; hooks may then reuse it while stale stays true.
        // A complete publish has a seen row and clears any old credential.
        // Never write the seen row here: that would forge completeness.
        let seen_key = format!("wt_base_sync_gen:{wt}");
        let cred_key = format!("hook_summary_gen:{wt}");
        let seen_present: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM cg_meta WHERE key=?1)",
                [&seen_key],
                |r| r.get(0),
            )
            .map_err(sqlite_err)?;
        let base_gen: Option<String> = conn
            .query_row(
                "SELECT (SELECT value FROM cg_meta WHERE key='base_sync_gen')",
                [],
                |r| r.get(0),
            )
            .map_err(sqlite_err)?;
        if !seen_present && let Some(base_gen) = base_gen.filter(|value| !value.is_empty()) {
            conn.execute(
                "INSERT OR REPLACE INTO cg_meta(key,value) VALUES(?1,?2)",
                params![cred_key, format!("{base_gen}:{now}")],
            )
            .map_err(sqlite_err)?;
        } else {
            conn.execute("DELETE FROM cg_meta WHERE key=?1", [&cred_key])
                .map_err(sqlite_err)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct EdgeFeatures {
    qualifier: bool,
    scope: bool,
}
impl RustGraph {
    pub(crate) fn edge_features(&self) -> EdgeFeatures {
        EdgeFeatures {
            qualifier: self.has_qualifier(),
            scope: self.has_scope_rel(),
        }
    }
}
impl EdgeFeatures {
    fn lexical_columns(self) -> String {
        let scope = if self.scope {
            "CASE WHEN e.edge_kind='calls' THEN e.dst_scope_rel ELSE '' END"
        } else {
            "''"
        };
        let bare = if self.qualifier {
            "e.dst_qualifier=''"
        } else {
            "1"
        };
        format!("{scope},{bare}")
    }
}

pub(crate) fn method_compatible(
    family: LangFamily,
    method: bool,
    generic: bool,
    same_file: bool,
    target_method: bool,
    exported: bool,
) -> bool {
    match family {
        LangFamily::Rust
        | LangFamily::Go
        | LangFamily::Jvm
        | LangFamily::Swift
        | LangFamily::CCpp
            if method =>
        {
            same_file && target_method
        }
        LangFamily::JsTs | LangFamily::Python if method || generic => same_file || exported,
        _ => true,
    }
}

// calls already passed compatible_family, so the target and source families agree.
fn lexical_match(
    row: &rusqlite::Row<'_>,
    index: usize,
    source: &str,
    path: &str,
    lang: &str,
    kind: &str,
    exported: bool,
) -> rusqlite::Result<bool> {
    let scope = row.get_ref(index)?.as_str().unwrap_or_default();
    // Unresolved field and enum payload receivers are never lexical free calls.
    if kind == "field"
        || scope == "@pattern"
        || scope.starts_with("@variant:")
        || scope.starts_with("@field:")
        || (source.ends_with(".rs") && scope.starts_with("@factory:"))
    {
        return Ok(false);
    }
    Ok(method_compatible(
        LangFamily::from_storage(lang),
        scope == "@method",
        scope == "@method:generic",
        source == path,
        kind == "method",
        exported,
    ) && !(row.get::<_, bool>(index + 1)?
        && crate::store::is_test_rel_path(path)
        && !crate::store::is_test_rel_path(source)))
}

struct TargetSymbolMeta {
    kind: String,
    exported: bool,
    rel_path: String,
    lang: String,
    name: String,
    qualified_name: String,
}

fn load_target_symbol_meta(
    conn: &Connection,
    symbol_id: &str,
) -> T3Result<Option<TargetSymbolMeta>> {
    conn.query_row(
        "SELECT s.name,s.qualified_name,f.lang,s.rel_path,s.kind,s.is_exported FROM cg_symbols s
        JOIN cg_files f ON f.worktree_id=s.worktree_id AND f.rel_path=s.rel_path WHERE s.id=?1",
        [symbol_id],
        |r| {
            Ok(TargetSymbolMeta {
                kind: r.get(4)?,
                exported: r.get(5)?,
                name: r.get(0)?,
                qualified_name: r.get(1)?,
                lang: r.get(2)?,
                rel_path: r.get(3)?,
            })
        },
    )
    .optional()
    .map_err(sqlite_err)
}

const SOURCE_FILE_JOIN: &str = "JOIN cg_files f ON f.rel_path=e.src_rel_path AND f.worktree_id=COALESCE(
    (SELECT worktree_id FROM cg_files WHERE worktree_id=e.worktree_id AND rel_path=e.src_rel_path),(SELECT worktree_id FROM cg_symbols WHERE id=e.src_symbol_id),'')";
const COUNT_INCOMING: &str = "(e.edge_kind<>'imports' OR EXISTS(SELECT 1 FROM cg_symbols s WHERE s.id=e.src_symbol_id AND s.kind<>'constant'))";

fn compatible_family(family: &str) -> String {
    format!("((e.edge_kind='sql_table' AND json_extract({family},'$[0]')='sql')
        OR e.edge_kind IN ('rpc_dispatch','route_handler') OR f.lang IN (SELECT value FROM json_each({family})))")
}

#[cfg(test)]
fn incoming_sql(wt: &str, filter: &str, unresolved: Option<EdgeFeatures>) -> String {
    incoming_sql_with_limit(wt, filter, unresolved, 100, false, "NULL")
}

// Keep SQLite on the selective destination index. In an overlay, only
// visible rows consume the limit, so stop stepping the cursor in Rust.
fn edge_scopes(wt: &str, param: usize, shared: bool) -> String {
    if wt.is_empty() {
        format!("+e.worktree_id=?{param}")
    } else if shared {
        format!("?{param} IS NOT NULL")
    } else {
        format!("(+e.worktree_id=?{param} OR +e.worktree_id='')")
    }
}

fn probe_limit(wt: &str, limit: usize) -> String {
    if wt.is_empty() && limit > 0 {
        format!("LIMIT {limit}")
    } else {
        String::new()
    }
}

fn visible_row(
    conn: &Connection,
    row: &rusqlite::Row<'_>,
    scope: usize,
    path: usize,
    wt: &str,
    rebindings: &LazyRebindings,
) -> T3Result<bool> {
    if wt.is_empty() {
        return Ok(true);
    }
    let edge_wt: String = row.get(scope).map_err(sqlite_err)?;
    let src: String = row.get(path).map_err(sqlite_err)?;
    rebindings.is_edge_visible(conn, wt, &edge_wt, &src)
}

fn incoming_sql_with_limit(
    wt: &str,
    filter: &str,
    unresolved: Option<EdgeFeatures>,
    step_limit: usize,
    shared: bool,
    sites: &str,
) -> String {
    let (dst, join, param, extra) = if let Some(has_q) = unresolved {
        let qualifier = unresolved_qualifier(has_q.qualifier, "?2", "?5");
        let family = compatible_family("?4");
        (
            "e.dst_name",
            SOURCE_FILE_JOIN,
            3,
            format!("{qualifier} AND {family}"),
        )
    } else {
        (
            "CASE WHEN e.edge_kind='calls' THEN COALESCE(ds.qualified_name,e.dst_name) ELSE e.dst_name END",
            "LEFT JOIN cg_symbols ds ON ds.id=e.dst_symbol_id",
            2,
            String::new(),
        )
    };
    let visible = edge_scopes(wt, param, shared);
    // A rejected lexical candidate must not consume the traversal limit.
    let (limit, columns) = unresolved.map_or_else(
        || (probe_limit(wt, step_limit), String::new()),
        |features| (String::new(), format!(",{}", features.lexical_columns())),
    );
    format!(
        "SELECT e.id,e.edge_kind,e.src_symbol_id,COALESCE(s.qualified_name,e.src_rel_path),
        e.src_rel_path,{dst},e.dst_symbol_id,e.dst_rel_path,e.line,e.confidence,e.worktree_id{columns},s.signature,{sites}
        FROM cg_edges e LEFT JOIN cg_symbols s ON s.id=e.src_symbol_id {join}
        WHERE (e.edge_kind<>'imports' OR (s.id IS NOT NULL AND s.kind<>'constant'))
          AND {filter} {extra} AND {visible} {limit}"
    )
}

// Unary `+` on `e.dst_symbol_id` prevents SQLite from choosing the low-selectivity NULL bucket
// of `idx_cg_edges_dst_id` and guarantees an O(log E) probe on `idx_cg_edges_dst_name`.
fn unresolved_qualifier(has_qualifier: bool, qualified_name: &str, target_path: &str) -> String {
    if !has_qualifier {
        return String::new();
    }
    format!("AND e.dst_qualifier NOT IN ('@value','@field') AND e.dst_qualifier NOT LIKE '@field:%' AND (e.dst_qualifier='' OR e.dst_name={qualified_name})
        AND NOT (e.edge_kind='calls' AND EXISTS(
            SELECT 1 FROM cg_edges imp WHERE imp.worktree_id=e.worktree_id AND imp.src_rel_path=e.src_rel_path
            AND imp.edge_kind='imports' AND imp.dst_symbol_id IS NULL
            AND (imp.dst_rel_path IS NULL OR imp.dst_rel_path<>{target_path})
            AND imp.dst_qualifier=COALESCE(NULLIF(e.dst_qualifier,''),e.dst_name)))")
}

#[cfg(test)]
fn incoming_unresolved_sql(wt: &str, has_qualifier: bool) -> String {
    incoming_unresolved_sql_with_limit(
        wt,
        EdgeFeatures {
            qualifier: has_qualifier,
            scope: has_qualifier,
        },
        100,
        false,
        "NULL",
    )
}

fn incoming_unresolved_sql_with_limit(
    wt: &str,
    has_qualifier: EdgeFeatures,
    step_limit: usize,
    shared: bool,
    sites: &str,
) -> String {
    incoming_sql_with_limit(
        wt,
        "+e.dst_symbol_id IS NULL AND e.dst_name IN (?1,?2)",
        Some(has_qualifier),
        step_limit,
        shared,
        sites,
    )
}

/// SQL used by search, exposed for SQLite plan diagnostics.
#[doc(hidden)]
#[must_use]
pub fn unresolved_counts_sql(wt: &str, has_q: bool) -> String {
    unresolved_probe_sql(
        &VisibleScope::new(wt).edge_visible("+e", 2),
        EdgeFeatures {
            qualifier: has_q,
            scope: has_q,
        },
    )
}

fn unresolved_probe_sql(probe_visible: &str, features: EdgeFeatures) -> String {
    let columns = features.lexical_columns();
    let qualified = unresolved_qualifier(features.qualifier, "t.q", "t.path");
    let family = compatible_family("t.family");
    format!("WITH input AS (
         SELECT value->>0 id,value->>1 name,value->>2 q,value->>3 family,value->>4 path FROM json_each(?1)),
         targets(id,lookup_name,q,family,path) AS (
           SELECT id,name,q,family,path FROM input
           UNION ALL SELECT id,q,q,family,path FROM input WHERE q<>name)
         SELECT t.id,e.worktree_id,e.src_rel_path,{columns} FROM targets t CROSS JOIN cg_edges e
         {SOURCE_FILE_JOIN}
         WHERE e.dst_name=t.lookup_name AND +e.dst_symbol_id IS NULL {qualified}
           AND {COUNT_INCOMING} AND {probe_visible} AND {family}")
}

fn count_probes(wt: &str, has_q: EdgeFeatures, shared: bool) -> [String; 3] {
    let ids = "WITH ids(id) AS (SELECT value FROM json_each(?1))";
    let scopes = edge_scopes(wt, 2, shared);
    if wt.is_empty() {
        return [
            format!("{ids} SELECT e.src_symbol_id,count(*) FROM ids CROSS JOIN cg_edges e
                WHERE e.worktree_id=?2 AND e.src_symbol_id=ids.id GROUP BY e.src_symbol_id"),
            format!("{ids} SELECT e.dst_symbol_id,count(*) FROM ids CROSS JOIN cg_edges e
                WHERE e.dst_symbol_id=ids.id AND {scopes} AND {COUNT_INCOMING} GROUP BY e.dst_symbol_id"),
            unresolved_probe_sql(&scopes,has_q),
        ];
    }
    let wts = edge_sources(shared);
    [
        format!("{ids}, wts(wt) AS ({wts})
            SELECT e.src_symbol_id,e.worktree_id,e.src_rel_path FROM wts CROSS JOIN ids CROSS JOIN cg_edges e
            WHERE e.worktree_id=wts.wt AND e.src_symbol_id=ids.id"),
        format!("{ids} SELECT e.dst_symbol_id,e.worktree_id,e.src_rel_path FROM ids CROSS JOIN cg_edges e
            WHERE e.dst_symbol_id=ids.id AND {scopes} AND {COUNT_INCOMING}"),
        unresolved_probe_sql(&scopes, has_q),
    ]
}

pub(crate) fn hydrate_symbols(
    conn: &Connection,
    ids: &[String],
    wt: &str,
    has_q: bool,
    scope: bool,
    rebindings: &LazyRebindings,
) -> T3Result<HashMap<String, SymbolHit>> {
    hydrate_with_columns(
        conn,
        ids,
        wt,
        EdgeFeatures {
            qualifier: has_q,
            scope,
        },
        rebindings,
    )
}
pub(crate) fn hydrate_with_columns(
    conn: &Connection,
    ids: &[String],
    wt: &str,
    has_q: EdgeFeatures,
    rebindings: &LazyRebindings,
) -> T3Result<HashMap<String, SymbolHit>> {
    let mut hits = HashMap::with_capacity(ids.len());
    if ids.is_empty() {
        return Ok(hits);
    }
    let requested = serde_json::json!(ids).to_string();
    let mut stmt = conn
        .prepare_cached(
            "SELECT s.id, s.worktree_id, s.rel_path, COALESCE(f.lang, ''), s.name, \
                    s.qualified_name, s.kind, s.signature, s.line_start, s.line_end, \
                    s.line_span, s.param_count, s.visibility, s.is_exported \
             FROM cg_symbols s \
             LEFT JOIN cg_files f ON f.worktree_id = s.worktree_id AND f.rel_path = s.rel_path \
             WHERE s.id IN (SELECT value FROM json_each(?1))",
        )
        .map_err(sqlite_err)?;
    let rows = stmt
        .query_map([&requested], |r| {
            let number = |i: usize| r.get::<_, i64>(i).map(|n| u32::try_from(n).unwrap_or(0));
            Ok(SymbolHit {
                id: r.get(0)?,
                rel_path: r.get(2)?,
                lang: r.get(3)?,
                name: r.get(4)?,
                qualified_name: r.get(5)?,
                kind: r.get(6)?,
                signature: r.get(7)?,
                line_start: number(8)?,
                line_end: number(9)?,
                line_span: number(10)?,
                param_count: number(11)?,
                visibility: r.get(12)?,
                is_exported: r.get::<_, i64>(13)? != 0,
                caller_count: 0,
                callee_count: 0,
                score: None,
            })
        })
        .map_err(sqlite_err)?;
    let mut unresolved = Vec::with_capacity(ids.len());
    for row in rows {
        let hit = row.map_err(sqlite_err)?;
        unresolved.push(serde_json::json!([
            hit.id,
            hit.name,
            hit.qualified_name,
            family_names(&hit.lang),
            hit.rel_path
        ]));
        hits.insert(hit.id.clone(), hit);
    }
    if hits.is_empty() {
        return Ok(hits);
    }
    let rebinds = if rebindings.is_overlay() {
        let keys: Vec<_> = hits
            .values()
            .map(|h| (h.rel_path.clone(), h.qualified_name.clone(), h.kind.clone()))
            .collect();
        rebindings.ensure_groups(conn, keys)?
    } else {
        rebindings.ensure_groups(conn, [])?
    };
    // The old IN probes counted each key once, even for repeated input IDs.
    let sources: Vec<String> = hits.keys().cloned().collect();
    let mut destinations = sources.clone();
    if rebindings.is_overlay() {
        for target in &sources {
            for base in rebinds.originals(target) {
                if !hits.contains_key(&base) {
                    destinations.push(base);
                }
            }
        }
    }
    let [sources, destinations, unresolved] = [
        serde_json::json!(sources).to_string(),
        serde_json::json!(destinations).to_string(),
        serde_json::json!(unresolved).to_string(),
    ];
    let [outgoing, resolved, lexical] = count_probes(wt, has_q, rebindings.has_shared_sources());
    let mut stmt = conn.prepare_cached(&lexical).map_err(sqlite_err)?;
    let mut rows = stmt.query(params![unresolved, wt]).map_err(sqlite_err)?;
    while let Some(row) = rows.next().map_err(sqlite_err)? {
        if !visible_row(conn, row, 1, 2, wt, rebindings)? {
            continue;
        }
        let id: String = row.get(0).map_err(sqlite_err)?;
        let Some(hit) = hits.get_mut(&id) else {
            continue;
        };
        let source: String = row.get(2).map_err(sqlite_err)?;
        if lexical_match(
            row,
            3,
            &source,
            &hit.rel_path,
            &hit.lang,
            &hit.kind,
            hit.is_exported,
        )
        .map_err(sqlite_err)?
        {
            hit.caller_count = hit.caller_count.saturating_add(1);
        }
    }
    for (sql, input, is_outgoing) in [
        (&outgoing, &sources, true),
        (&resolved, &destinations, false),
    ] {
        let mut stmt = conn.prepare_cached(sql).map_err(sqlite_err)?;
        let mut rows = stmt.query(params![input, wt]).map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let id: String = row.get(0).map_err(sqlite_err)?;
            let count = if wt.is_empty() {
                row.get(1).map_err(sqlite_err)?
            } else {
                let edge_wt: String = row.get(1).map_err(sqlite_err)?;
                let path: String = row.get(2).map_err(sqlite_err)?;
                // Only inherited base edges may reference a shadowed original ID.
                if !rebinds.is_edge_visible(conn, wt, &edge_wt, &path)?
                    || (edge_wt == wt && !hits.contains_key(&id))
                {
                    continue;
                }
                1
            };
            let mapped = if rebindings.is_overlay() {
                rebinds.base_to_overlay(&id)
            } else {
                None
            };
            let target = mapped.as_deref().unwrap_or(&id);
            if let Some(hit) = hits.get_mut(target) {
                let total = if is_outgoing {
                    &mut hit.callee_count
                } else {
                    &mut hit.caller_count
                };
                *total = total.saturating_add(count);
            }
        }
    }
    Ok(hits)
}

fn edge_hit(r: &rusqlite::Row<'_>) -> rusqlite::Result<EdgeHit> {
    Ok(EdgeHit {
        depth: 1,
        edge_kind: r.get(1)?,
        src_symbol_id: r.get(2)?,
        src_name: r.get(3)?,
        src_rel_path: r.get(4)?,
        dst_name: r.get(5)?,
        dst_symbol_id: r.get(6)?,
        dst_rel_path: r.get(7)?,
        line: u32::try_from(r.get::<_, i64>(8)?).unwrap_or(0),
        confidence: r.get(9)?,
    })
}

type RankedEdge = (EdgeHit, bool);
fn query_incoming_edges_with_limit(
    conn: &Connection,
    rebindings: &LazyRebindings,
    wt: &str,
    dst_symbol_id: &str,
    dst_name: &str,
    has_qualifier: EdgeFeatures,
    (step_limit, prod_first): (usize, bool),
) -> T3Result<(Vec<RankedEdge>, bool)> {
    let mut out = Vec::new();
    let sql_limit = if prod_first { 0 } else { step_limit };
    let mut tests = Vec::new();
    let finish = |mut prod: Vec<(RankedEdge, Vec<u32>)>, tests: Vec<_>, capped: bool| {
        prod.extend(tests.into_iter().take(step_limit - prod.len()));
        let capped = capped || prod.len() >= step_limit;
        let mut hits = Vec::new();
        for ((edge, test), lines) in prod {
            hits.push((edge, test));
            if !lines.is_empty() {
                let first = hits.len() - 1;
                for line in lines {
                    hits.push((
                        EdgeHit {
                            line,
                            ..hits[first].0.clone()
                        },
                        test,
                    ));
                }
            }
        }
        (hits, capped)
    };
    let site_column = crate::store::site_column(conn)?;
    let mut seen_ids = HashSet::new();
    let mut probe = |sql: &str,
                     args: &[&dyn rusqlite::ToSql],
                     remap: bool,
                     target: Option<&TargetSymbolMeta>|
     -> T3Result<bool> {
        let mut stmt = conn.prepare_cached(sql).map_err(sqlite_err)?;
        let n = stmt.parameter_count();
        let mut rows = stmt.query(&args[..n]).map_err(sqlite_err)?;
        // Count visible rows per statement, before ID deduplication and impact filtering.
        let mut stmt_rows = 0;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            if !visible_row(conn, r, 10, 4, wt, rebindings)? {
                continue;
            }
            if let Some(t) = target {
                let source: String = r.get(4).map_err(sqlite_err)?;
                if !lexical_match(r, 11, &source, &t.rel_path, &t.lang, &t.kind, t.exported)
                    .map_err(sqlite_err)?
                {
                    continue;
                }
            }
            stmt_rows += 1;
            if seen_ids.insert(r.get::<_, i64>(0).map_err(sqlite_err)?) {
                let mut hit = edge_hit(r).map_err(sqlite_err)?;
                if remap {
                    hit.dst_symbol_id = Some(dst_symbol_id.to_owned());
                }
                let lines = crate::store::site_lines(r, r.as_ref().column_count() - 1)?;
                let test = prod_first
                    && priority::test_parts(
                        &hit.src_rel_path,
                        &hit.src_name,
                        r.get_ref(r.as_ref().column_count() - 2)
                            .map_err(sqlite_err)?
                            .as_str()
                            .unwrap_or_default(),
                    );
                let dest = if test { &mut tests } else { &mut out };
                if dest.len() < step_limit {
                    dest.push(((hit, test), lines));
                }
            }
            if (!prod_first && stmt_rows >= step_limit) || out.len() >= step_limit {
                return Ok(true);
            }
        }
        Ok(false)
    };

    if dst_symbol_id.is_empty() {
        // Preserve lookup of external names, but do not expose lexical
        // references to a definition explicitly hidden by this overlay.
        if !wt.is_empty()
            && conn
                .query_row(
                    &format!("SELECT EXISTS(SELECT 1 FROM cg_symbols b WHERE b.worktree_id='' AND NOT {} AND (b.name=?2 OR b.qualified_name=?2 OR b.id=?2))",VisibleScope::for_conn(conn,wt)?.symbol_visible("b",1)),
                    params![wt, dst_name],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sqlite_err)?
        {
            return Ok(finish(out,tests, false));
        }
        let step_truncated = probe(
            &incoming_sql_with_limit(
                wt,
                "e.dst_name=?1",
                None,
                sql_limit,
                rebindings.has_shared_sources(),
                site_column,
            ),
            params![dst_name, wt],
            false,
            None,
        )?;
        return Ok(finish(out, tests, step_truncated));
    }
    if probe(
        &incoming_sql_with_limit(
            wt,
            "e.dst_symbol_id=?1",
            None,
            sql_limit,
            rebindings.has_shared_sources(),
            site_column,
        ),
        params![dst_symbol_id, wt],
        false,
        None,
    )? {
        return Ok(finish(out, tests, true));
    }
    if let Some(meta) = load_target_symbol_meta(conn, dst_symbol_id)? {
        let originals = if rebindings.is_overlay() {
            rebindings
                .ensure_groups(
                    conn,
                    [(
                        meta.rel_path.clone(),
                        meta.qualified_name.clone(),
                        meta.kind.clone(),
                    )],
                )?
                .originals(dst_symbol_id)
        } else {
            Vec::new()
        };
        for base_id in originals {
            if base_id != dst_symbol_id
                && probe(
                    &incoming_sql_with_limit(
                        wt,
                        "e.dst_symbol_id=?1 AND +e.worktree_id<>?2",
                        None,
                        sql_limit,
                        rebindings.has_shared_sources(),
                        site_column,
                    ),
                    params![base_id, wt],
                    true,
                    None,
                )?
            {
                return Ok(finish(out, tests, true));
            }
        }
        let step_truncated = probe(
            &incoming_unresolved_sql_with_limit(
                wt,
                has_qualifier,
                sql_limit,
                rebindings.has_shared_sources(),
                site_column,
            ),
            params![
                meta.name,
                meta.qualified_name,
                wt,
                family_names(&meta.lang),
                meta.rel_path
            ],
            false,
            Some(&meta),
        )?;
        return Ok(finish(out, tests, step_truncated));
    }
    Ok(finish(out, tests, false))
}

#[cfg(test)]
pub(crate) fn explain_incoming_edge_plans(
    conn: &Connection,
    wt: &str,
    dst_symbol_id: &str,
    dst_name: &str,
    has_qualifier: bool,
) -> T3Result<(Vec<String>, Vec<String>)> {
    let mut resolved_stmt = conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            incoming_sql(wt, "e.dst_symbol_id=?1", None)
        ))
        .map_err(sqlite_err)?;
    let resolved = resolved_stmt
        .query_map(params![dst_symbol_id, wt], |r| r.get::<_, String>(3))
        .map_err(sqlite_err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_err)?;

    let qname = load_target_symbol_meta(conn, dst_symbol_id)?
        .map_or_else(|| dst_name.to_owned(), |m| m.qualified_name);
    let mut unresolved_stmt = conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            incoming_unresolved_sql(wt, has_qualifier)
        ))
        .map_err(sqlite_err)?;
    let args = params![dst_name, qname, wt, family_names("rust"), ""];
    let unresolved = unresolved_stmt
        .query_map(&args[..unresolved_stmt.parameter_count()], |r| {
            r.get::<_, String>(3)
        })
        .map_err(sqlite_err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_err)?;
    Ok((resolved, unresolved))
}

fn edge_sources(shared: bool) -> &'static str {
    if shared {
        "SELECT ?2 UNION ALL SELECT '' UNION ALL SELECT DISTINCT source_wt FROM cg_wt_shares WHERE worktree_id=?2"
    } else {
        "VALUES (?2),('')"
    }
}
fn outgoing_sql(wt: &str, has_q: bool, shared: bool, sites: &str) -> String {
    let external = if has_q {
        "AND NOT (e.edge_kind='calls' AND e.dst_symbol_id IS NULL AND e.dst_qualifier<>'' AND EXISTS(
            SELECT 1 FROM cg_edges imp WHERE imp.worktree_id=e.worktree_id AND imp.src_rel_path=e.src_rel_path
            AND imp.edge_kind='imports' AND imp.dst_symbol_id IS NULL AND imp.dst_rel_path IS NULL
            AND imp.dst_qualifier=e.dst_qualifier AND imp.dst_name NOT LIKE '.%'
            AND EXISTS(SELECT 1 FROM cg_files source WHERE source.worktree_id=s.worktree_id
                AND source.rel_path=e.src_rel_path AND source.lang IN ('go','python','typescript','tsx','javascript'))
            AND imp.dst_scope_rel NOT LIKE '.%'))"
    } else {
        ""
    };
    let dynamic = if has_q {
        " OR (e.edge_kind='imports' AND e.dst_qualifier='@dynamic')"
    } else {
        ""
    };
    let sources = format!("WITH wts(wt) AS ({})", edge_sources(shared));
    let (cte, driver, scope) = if wt.is_empty() {
        ("", "", "?2")
    } else {
        (sources.as_str(), "wts CROSS JOIN", "wts.wt")
    };
    format!("{cte} SELECT e.id,e.edge_kind,e.src_symbol_id,COALESCE(s.qualified_name,e.src_rel_path),
            e.src_rel_path,e.dst_name,e.dst_symbol_id,e.dst_rel_path,e.line,e.confidence,ds.qualified_name,e.worktree_id,{sites},ds.signature,ds.rel_path,ds.kind
            FROM {driver} cg_edges e
            LEFT JOIN cg_symbols s ON s.id=e.src_symbol_id LEFT JOIN cg_symbols ds ON ds.id=e.dst_symbol_id
            WHERE e.worktree_id={scope} AND e.src_symbol_id=?1 AND (e.edge_kind NOT IN ('imports','type_ref'){dynamic}) {external}")
}

/// Production SQL for read-only query plan diagnostics.
#[doc(hidden)]
#[must_use]
pub fn edge_probe_sql(wt: &str, has_q: bool) -> [String; 6] {
    let [outgoing, resolved, lexical] = count_probes(
        wt,
        EdgeFeatures {
            qualifier: has_q,
            scope: has_q,
        },
        false,
    );
    [
        outgoing,
        resolved,
        lexical,
        outgoing_sql(wt, has_q, false, "NULL"),
        incoming_sql_with_limit(wt, "e.dst_symbol_id=?1", None, 100, false, "NULL"),
        incoming_unresolved_sql_with_limit(
            wt,
            EdgeFeatures {
                qualifier: has_q,
                scope: has_q,
            },
            100,
            false,
            "NULL",
        ),
    ]
}

fn query_outgoing_edges(
    conn: &Connection,
    rebindings: &LazyRebindings,
    wt: &str,
    src_symbol_id: &str,
    has_q: bool,
    prefer_prod: bool,
) -> T3Result<Vec<RankedEdge>> {
    if src_symbol_id.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = conn
        .prepare_cached(&outgoing_sql(
            wt,
            has_q,
            rebindings.has_shared_sources(),
            crate::store::site_column(conn)?,
        ))
        .map_err(sqlite_err)?;
    let mut rows = stmt.query(params![src_symbol_id, wt]).map_err(sqlite_err)?;
    let mut raw_edges = Vec::new();
    let mut tests = Vec::new();
    let mut base_count = 0;
    let mut test_count = 0;
    while base_count < 100
        && let Some(row) = rows.next().map_err(sqlite_err)?
    {
        if visible_row(conn, row, 11, 4, wt, rebindings)? {
            let mut hit = edge_hit(row).map_err(sqlite_err)?;
            let mut canonical = row.get::<_, Option<String>>(10).map_err(sqlite_err)?;
            // Rebindings preserve path and qualified name, but can change
            // attributes. A hidden declaration contributes no metadata.
            let state = if let Some(id) = hit.dst_symbol_id.as_deref() {
                if let (Some(rel_path), Some(qname), Some(kind)) = (
                    row.get::<_, Option<String>>(14).map_err(sqlite_err)?,
                    canonical.as_ref(),
                    row.get::<_, Option<String>>(15).map_err(sqlite_err)?,
                ) {
                    rebindings.lookup_outgoing_target(conn, id, &(rel_path, qname.clone(), kind))?
                } else {
                    TargetRebind::Hidden
                }
            } else {
                TargetRebind::Normal
            };
            let test = match state {
                TargetRebind::Mapped {
                    id: mapped,
                    is_rebound_test,
                } => {
                    hit.dst_symbol_id = Some(mapped);
                    prefer_prod && is_rebound_test
                }
                TargetRebind::Hidden => {
                    hit.dst_symbol_id = None;
                    hit.dst_rel_path = None;
                    canonical = None;
                    prefer_prod
                        && priority::test_parts(
                            hit.dst_rel_path.as_deref().unwrap_or_default(),
                            canonical.as_deref().unwrap_or(&hit.dst_name),
                            "",
                        )
                }
                TargetRebind::Normal => {
                    prefer_prod
                        && priority::test_parts(
                            hit.dst_rel_path.as_deref().unwrap_or_default(),
                            canonical.as_deref().unwrap_or(&hit.dst_name),
                            row.get_ref(13)
                                .map_err(sqlite_err)?
                                .as_str()
                                .unwrap_or_default(),
                        )
                }
            };
            let dest = if test {
                if test_count >= 100 {
                    continue;
                }
                test_count += 1;
                &mut tests
            } else {
                base_count += 1;
                &mut raw_edges
            };
            let lines = crate::store::site_lines(row, 12)?;
            dest.push((hit, canonical, test, lines));
        }
    }
    raw_edges.extend(tests.into_iter().take(100 - base_count));
    let mut out = Vec::with_capacity(raw_edges.len());
    // Retain lexical references when several spellings in one body collapse to one call target.
    let mut spellings = HashMap::<&str, HashSet<&str>>::new();
    for (edge, _, _, _) in &raw_edges {
        if edge.edge_kind == "calls"
            && let Some(id) = edge.dst_symbol_id.as_deref()
        {
            spellings.entry(id).or_default().insert(&edge.dst_name);
        }
    }
    let multiple: HashSet<String> = spellings
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(k, _)| k.to_owned())
        .collect();
    let mut references = Vec::new();
    for (mut edge, canonical, test, lines) in raw_edges {
        if edge.edge_kind == "calls"
            && let (Some(id), Some(name)) = (&edge.dst_symbol_id, canonical)
        {
            if multiple.contains(id) && edge.dst_name != name {
                for line in std::iter::once(edge.line).chain(lines.iter().copied()) {
                    references.push((
                        EdgeHit {
                            edge_kind: "references".into(),
                            line,
                            ..edge.clone()
                        },
                        test,
                    ));
                }
            }
            edge.dst_name = name;
        }
        let first = out.len();
        out.push((edge, test));
        for line in lines {
            out.push((
                EdgeHit {
                    line,
                    ..out[first].0.clone()
                },
                test,
            ));
        }
    }
    out.extend(references);
    Ok(out)
}

/// A DFS frame retains the next outgoing edge while a child runs.
pub(crate) fn tarjan_scc<K: Ord + AsRef<str>>(adj: &BTreeMap<K, Vec<K>>) -> Vec<ModuleCycle> {
    let mut indices = HashMap::new();
    let mut low = Vec::new();
    let mut active = HashSet::new();
    let mut stack = Vec::new();
    let mut cycles = Vec::new();
    for root in adj.keys() {
        if indices.contains_key(root.as_ref()) {
            continue;
        }
        let mut dfs = vec![(root, 0)];
        while let Some((node, next)) = dfs.last_mut() {
            let v = (*node).as_ref();
            if *next == 0 {
                let i = low.len();
                indices.insert(v, i);
                low.push(i);
                stack.push(v);
                active.insert(v);
            }
            let i = indices[v];
            if let Some(w) = adj.get(*node).and_then(|children| children.get(*next)) {
                *next += 1;
                if let Some(&j) = indices.get(w.as_ref()) {
                    if active.contains(w.as_ref()) {
                        low[i] = low[i].min(j);
                    }
                } else {
                    dfs.push((w, 0));
                }
                continue;
            }
            dfs.pop();
            if let Some((parent, _)) = dfs.last() {
                let j = indices[parent.as_ref()];
                low[j] = low[j].min(low[i]);
            }
            if low[i] == i {
                let mut modules = Vec::new();
                while let Some(w) = stack.pop() {
                    active.remove(w);
                    if w != v || !modules.is_empty() {
                        modules.push(w.to_owned());
                    }
                    if w == v {
                        break;
                    }
                }
                if modules.len() >= 2 {
                    modules.sort_unstable();
                    cycles.push(ModuleCycle {
                        size: modules.len(),
                        modules,
                    });
                }
            }
        }
    }
    cycles.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.modules.cmp(&b.modules)));
    cycles
}

impl RustGraph {
    /// Resolve all edges in a frontier chunk in one statement. Include original
    /// destination IDs for inherited edges rebound to an overlay declaration.
    pub(crate) fn neighbors(
        &self,
        ids: &[String],
        incoming: bool,
        limit: usize,
        rebindings: &LazyRebindings,
    ) -> T3Result<HashMap<String, Vec<EdgeHit>>> {
        let scope_id = self.storage_wt();
        let wt = scope_id.as_str();
        let incoming_ensured = if incoming && rebindings.is_overlay() && !ids.is_empty() {
            Some(rebindings.ensure_for_symbol_ids(&self.conn, ids)?)
        } else {
            None
        };
        let mut pairs = Vec::new();
        let mut orig_holders: Vec<Vec<String>> = Vec::new();
        if let Some(ensured) = incoming_ensured {
            for id in ids {
                orig_holders.push(ensured.originals(id));
            }
        }
        for (idx, id) in ids.iter().enumerate() {
            pairs.push((id.as_str(), id.as_str()));
            if let Some(origs) = orig_holders.get(idx) {
                pairs.extend(origs.iter().map(|base| (id.as_str(), base.as_str())));
            }
        }
        let visible = edge_scopes(wt, 2, rebindings.has_shared_sources());
        let driver = if incoming {
            "e.dst_symbol_id=p.probe"
        } else {
            "e.src_symbol_id=p.probe AND e.dst_symbol_id IS NOT NULL AND e.edge_kind NOT IN ('imports','type_ref')"
        };
        let incoming_filter = if incoming { COUNT_INCOMING } else { "1" };
        let unresolved = if incoming {
            let qualifier =
                unresolved_qualifier(self.has_qualifier(), "t.qualified_name", "t.rel_path");
            let lexical = self.edge_features().lexical_columns();
            format!("UNION ALL SELECT e.id,e.edge_kind,e.src_symbol_id,s.qualified_name,e.src_rel_path,e.dst_name,NULL,NULL,e.line,e.confidence,e.worktree_id,p.target,
 {lexical},t.rel_path,tf.lang,t.kind,t.is_exported,f.lang,NULL,NULL
 FROM p CROSS JOIN cg_symbols t ON t.id=p.target
 JOIN cg_files tf ON tf.worktree_id=t.worktree_id AND tf.rel_path=t.rel_path
 CROSS JOIN cg_edges e ON e.dst_name IN (t.name,t.qualified_name)
 JOIN cg_symbols s ON s.id=e.src_symbol_id {SOURCE_FILE_JOIN}
 WHERE p.probe=p.target AND +e.dst_symbol_id IS NULL AND {COUNT_INCOMING} AND {visible} {qualifier}")
        } else {
            String::new()
        };
        let sql=format!("WITH p(target,probe) AS (SELECT value->>0,value->>1 FROM json_each(?1))
 SELECT e.id,e.edge_kind,e.src_symbol_id,s.qualified_name,e.src_rel_path,
 CASE WHEN e.edge_kind='calls' THEN ds.qualified_name ELSE e.dst_name END,
 ds.id,ds.rel_path,e.line,e.confidence,e.worktree_id,p.target,NULL,NULL,NULL,NULL,NULL,NULL,NULL,ds.qualified_name,ds.kind
 FROM p CROSS JOIN cg_edges e ON {driver} JOIN cg_symbols s ON s.id=e.src_symbol_id JOIN cg_symbols ds ON ds.id=e.dst_symbol_id
 WHERE {visible} AND {incoming_filter} AND (p.target=p.probe OR e.worktree_id<>?2) {unresolved}");
        let mut stmt = self.conn.prepare_cached(&sql).map_err(sqlite_err)?;
        let mut rows = stmt
            .query(params![serde_json::json!(pairs).to_string(), wt])
            .map_err(sqlite_err)?;
        let mut out = crate::context::bfs::Neighbors::default();
        if let Some(ensured) = incoming_ensured {
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                if !visible_row(&self.conn, row, 10, 4, wt, rebindings)? {
                    continue;
                }
                let mut edge = edge_hit(row).map_err(sqlite_err)?;
                let string = |i: usize| row.get::<_, String>(i).map_err(sqlite_err);
                let key = string(11)?;
                if let Some(dst) = edge.dst_symbol_id.as_mut() {
                    if let Some(mapped) = ensured.base_to_overlay(dst) {
                        *dst = mapped;
                    } else if ensured.hidden(dst) {
                        continue;
                    }
                } else {
                    let lang = string(15)?;
                    let source = string(18)?;
                    let family = LangFamily::from_storage(&lang);
                    if !(matches!(edge.edge_kind.as_str(), "route_handler" | "rpc_dispatch")
                        || (edge.edge_kind == "sql_table" && lang == "sql")
                        || source == lang
                        || (family != LangFamily::Other
                            && family == LangFamily::from_storage(&source)))
                        || !lexical_match(
                            row,
                            12,
                            &edge.src_rel_path,
                            &string(14)?,
                            &lang,
                            &string(16)?,
                            row.get(17).map_err(sqlite_err)?,
                        )
                        .map_err(sqlite_err)?
                    {
                        continue;
                    }
                }
                crate::context::add_neighbor(&mut out, &key, edge, incoming, limit);
            }
            return Ok(out.finish());
        }
        let mut pending_rows = Vec::new();
        let mut pending_keys = Vec::new();
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            if !visible_row(&self.conn, row, 10, 4, wt, rebindings)? {
                continue;
            }
            let edge = edge_hit(row).map_err(sqlite_err)?;
            let string = |i: usize| row.get::<_, String>(i).map_err(sqlite_err);
            let key = string(11)?;
            if edge.dst_symbol_id.is_none() {
                let lang = string(15)?;
                let source = string(18)?;
                let family = LangFamily::from_storage(&lang);
                if !(matches!(edge.edge_kind.as_str(), "route_handler" | "rpc_dispatch")
                    || (edge.edge_kind == "sql_table" && lang == "sql")
                    || source == lang
                    || (family != LangFamily::Other && family == LangFamily::from_storage(&source)))
                    || !lexical_match(
                        row,
                        12,
                        &edge.src_rel_path,
                        &string(14)?,
                        &lang,
                        &string(16)?,
                        row.get(17).map_err(sqlite_err)?,
                    )
                    .map_err(sqlite_err)?
                {
                    continue;
                }
            } else if rebindings.is_overlay()
                && let Some(rel_path) = edge.dst_rel_path.as_deref()
                && rebindings.is_rebind_relevant_path(&self.conn, rel_path)?
            {
                let qname: String = row.get(19).map_err(sqlite_err)?;
                let kind: String = row.get(20).map_err(sqlite_err)?;
                pending_keys.push((rel_path.to_owned(), qname, kind));
            }
            if !rebindings.is_overlay() {
                crate::context::add_neighbor(&mut out, &key, edge, incoming, limit);
            } else {
                pending_rows.push((key, edge));
            }
        }
        if rebindings.is_overlay() {
            let ensured = rebindings.ensure_groups(&self.conn, pending_keys)?;
            for (key, mut edge) in pending_rows {
                if let Some(dst) = edge.dst_symbol_id.as_mut() {
                    if let Some(mapped) = ensured.base_to_overlay(dst) {
                        *dst = mapped;
                    } else if ensured.hidden(dst) {
                        continue;
                    }
                }
                crate::context::add_neighbor(&mut out, &key, edge, incoming, limit);
            }
        }
        Ok(out.finish())
    }
}
