//! One optional source pass per user query. Token expansion and graph walks
//! stay on the index. Only the adapter touches SQLite, on its owning thread.
use super::*;
use crate::{
    census::MAX_SOURCE_FILE_BYTES,
    query::{normalize_language, priority::*},
};
use rayon::prelude::*;

#[derive(Serialize)]
pub struct SearchMatch {
    #[serde(flatten)]
    pub symbol: SymbolHit,
    #[serde(rename = "matchLine", skip_serializing_if = "Option::is_none")]
    pub match_line: Option<u32>,
    #[serde(skip)]
    pub(crate) preview: String,
    #[serde(rename = "matchLines", skip_serializing_if = "Vec::is_empty")]
    pub match_lines: Vec<u32>,
}

impl SearchMatch {
    fn indexed(symbol: SymbolHit) -> Self {
        Self {
            symbol,
            match_line: None,
            preview: String::new(),
            match_lines: Vec::new(),
        }
    }
}

fn literal(q: &str) -> bool {
    !q.is_ascii()
        || q.contains(['\'', '"', '%', '(', ')', '.', '/', '\\', '-', '`'])
        || q.split_whitespace().any(|s| {
            (s.contains('_')
                && s.contains(|c: char| c.is_ascii_uppercase())
                && !s.contains(|c: char| c.is_ascii_lowercase()))
                || matches!(
                    s.to_ascii_lowercase().as_str(),
                    "select" | "insert" | "update" | "delete" | "alter" | "create" | "join"
                ) && q.contains(char::is_whitespace)
        })
}

pub(super) fn definition(s: &SymbolHit, q: &str) -> bool {
    !q.is_empty() && (s.name == q || s.qualified_name == q)
}

fn needs_scan(q: &str, hits: &[SymbolHit], prefer_prod: bool) -> bool {
    if q.is_empty() {
        return false;
    }
    if literal(q) {
        return true;
    }
    let mut count = 0;
    for h in hits.iter().filter(|s| !prefer_prod || !is_test_symbol(s)) {
        count += 1;
        if definition(h, q) || count >= 3 {
            return false;
        }
    }
    true
}

fn anchor(path: &str, lang: &str, line: u32, test: bool) -> SymbolHit {
    let label = format!("{path}:{line}");
    SymbolHit {
        id: if test {
            format!("test-line:{label}")
        } else {
            format!("line:{label}")
        },
        rel_path: path.into(),
        lang: lang.into(),
        name: label.clone(),
        qualified_name: label,
        kind: "line".into(),
        signature: String::new(),
        line_start: line,
        line_end: line,
        line_span: 1,
        param_count: 0,
        visibility: String::new(),
        is_exported: false,
        caller_count: 0,
        callee_count: 0,
        score: None,
    }
}

struct Scan {
    sha: String,
    source: String,
    sites: Vec<(u32, bool, usize)>,
}

struct Pattern<'a> {
    query: &'a str,
    words: Vec<&'a str>,
}
impl Pattern<'_> {
    fn scan(&self, guard: &t3_core::SafePathGuard, path: &str) -> Option<Scan> {
        let bytes = guard
            .read_regular_limited(Path::new(path), MAX_SOURCE_FILE_BYTES)
            .ok()?;
        if bytes.contains(&0) {
            return None;
        }
        let src = String::from_utf8(bytes).ok()?;
        if self.words.is_empty() && !src.contains(self.query) {
            return None;
        }
        let mut sites = Vec::new();
        let mut offset = 0;
        for (i, line) in src.split_inclusive('\n').enumerate() {
            let exact = line.contains(self.query);
            if exact || self.words.iter().any(|w| line.contains(w)) {
                sites.push((i as u32 + 1, exact, offset));
            }
            offset += line.len();
        }
        if sites.is_empty() {
            return None;
        }
        sites.sort_by_key(|&(_, exact, _)| !exact);
        Some(Scan {
            sha: sha256_hex(src.as_bytes()),
            source: src,
            sites,
        })
    }
}

pub fn search_matches(
    view: ContextView<'_>,
    query: &str,
    lang: Option<&str>,
    kind: Option<&str>,
    limit: usize,
) -> T3Result<Vec<SearchMatch>> {
    with_adapter(view, |a| search(view, a, query, lang, kind, limit))
}

pub(super) fn search(
    view: ContextView<'_>,
    a: &dyn ContextAdapter,
    query: &str,
    lang: Option<&str>,
    kind: Option<&str>,
    limit: usize,
) -> T3Result<Vec<SearchMatch>> {
    let q = query.trim();
    let limit = limit.clamp(1, 50);
    let mut hits = a.search(q, lang, kind, limit.max(3))?;
    let prefer_prod = !wants_tests(q);
    hits.sort_by_cached_key(|s| (prefer_prod && is_test_symbol(s), !definition(s, q)));
    if !needs_scan(q, &hits, prefer_prod)
        || hits
            .iter()
            .take_while(|s| definition(s, q) && (!prefer_prod || !is_test_symbol(s)))
            .count()
            >= limit
    {
        return Ok(hits
            .into_iter()
            .take(limit)
            .map(SearchMatch::indexed)
            .collect());
    }
    let mut rows = Vec::<(_, SearchMatch)>::new();
    let mut seen = HashSet::new();
    let root = match view {
        ContextView::Store(g) => &g.project_root,
        ContextView::Resident(g) => &g.project_root,
    };
    if let Ok(guard) = t3_core::SafePathGuard::open_existing_dir_no_follow(root) {
        let lang = normalize_language(lang);
        let kind = kind.map(str::trim).filter(|s| !s.is_empty());
        let mut files = a.file_languages()?;
        files.retain(|(_, l)| lang.as_ref().is_none_or(|v| v == l));
        if prefer_prod {
            files.sort_by_cached_key(|(p, _)| is_test_rel_path(p));
        }
        let mut words: Vec<_> = q
            .split_whitespace()
            .filter(|s| s.len() >= 3)
            .take(12)
            .collect();
        if words.len() < 2 {
            words.clear();
        }
        let pattern = Pattern { query: q, words };
        // Bound transient memory even for a repository full of repeated terms.
        let mut exact_files = 0;
        'scan: for batch in files.chunks(64) {
            let found: Vec<_> = batch
                .par_iter()
                .map(|(p, _)| pattern.scan(&guard, p))
                .collect();
            for ((path, l), result) in batch.iter().zip(found) {
                let Some(Scan { sha, source, sites }) = result else {
                    continue;
                };
                if a.file_sha(path)?.as_ref() != Some(&sha) {
                    continue;
                }
                let symbols = a.symbols_in_file(path)?;
                let mut counts = [[0; 2]; 2];
                let file_test = is_test_rel_path(path);
                let mut local = HashMap::<_, usize>::new();
                for (line, exact, offset) in sites {
                    let owner = symbols
                        .iter()
                        .filter(|s| {
                            (matches!(s.kind.as_str(), "function" | "method") || definition(s, q))
                                && s.line_start <= line
                                && line <= s.line_end
                        })
                        .min_by_key(|s| {
                            (s.line_end - s.line_start, std::cmp::Reverse(s.line_start))
                        });
                    if kind
                        .is_some_and(|k| !k.eq_ignore_ascii_case(owner.map_or("line", |s| &s.kind)))
                    {
                        continue;
                    }
                    let test = prefer_prod
                        && (file_test
                            || owner.map_or_else(
                                || {
                                    symbols.iter().any(|s| {
                                        s.line_start <= line
                                            && line <= s.line_end
                                            && is_test_symbol(s)
                                    })
                                },
                                is_test_symbol,
                            ));
                    if !exact && owner.is_some_and(|s| hits.iter().any(|h| h.id == s.id)) {
                        continue;
                    }
                    let n = &mut counts[usize::from(test)][usize::from(!exact)];
                    if let Some(&idx) = owner.and_then(|s| local.get(&s.id)) {
                        let prev = &mut rows[idx].1;
                        if prev.match_lines.is_empty() {
                            prev.match_lines.extend(prev.match_line);
                        }
                        prev.match_lines.push(line);
                        continue;
                    }
                    if *n >= limit || exact_files == limit {
                        continue;
                    }
                    let mut symbol = owner
                        .cloned()
                        .unwrap_or_else(|| anchor(path, l, line, test && !file_test));
                    symbol.score = Some(if exact { 150. } else { 20. });
                    if hits.iter().any(|h| h.id == symbol.id) {
                        seen.insert(symbol.id.clone());
                    }
                    if let Some(s) = owner {
                        local.insert(&s.id, rows.len());
                    }
                    rows.push((
                        (test, !definition(&symbol, q), !exact, *n),
                        SearchMatch {
                            symbol,
                            match_line: Some(line),
                            match_lines: Vec::new(),
                            preview: crate::format::preview(
                                source[offset..].lines().next().unwrap_or_default(),
                            ),
                        },
                    ));
                    *n += 1;
                    if !test && exact && *n == 1 {
                        exact_files += 1;
                    }
                }
                // Finish the last owner’s line list without admitting further hits.
                if exact_files == limit {
                    break 'scan;
                }
            }
            rows.sort_by_key(|r| r.0);
            rows.truncate(limit);
        }
    }
    // File traversal is stable. Sorting by occurrence number deals one row
    // per file before taking a second row of the same quality.
    for symbol in hits {
        if !seen.contains(&symbol.id) {
            let test = prefer_prod && is_test_symbol(&symbol);
            rows.push((
                (test, !definition(&symbol, q), false, limit),
                SearchMatch::indexed(symbol),
            ));
        }
    }
    rows.sort_by_key(|r| r.0);
    Ok(rows.into_iter().take(limit).map(|r| r.1).collect())
}
