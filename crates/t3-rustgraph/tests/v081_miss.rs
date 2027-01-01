//! v0.8.1 miss-path regression (R3 route): the shared `Terms` expansion in
//! the SQLite store and the resident snapshot must stay out of the way for
//! a single ASCII identifier with no whitespace and no path separator.
//! Such queries resolve through the original exact/prefix, FTS and token
//! AND paths only; no symbol/doc scan runs for them (composite or infix
//! or cross-field or pure-comment recall through `Terms` is the accepted
//! tradeoff). `Terms` scanning is retained for non-ASCII, whitespace and
//! path queries. Also pins read-only zero-write behaviour and the
//! miss-query time budget on a large symbol set, plus search over a
//! schema-copied old library that has no `cg_symbol_docs` table.
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};
use t3_rustgraph::{codegraph_dir_for, resident::MemoryBudget, *};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

// The budget query is a single composite ASCII identifier, so it now
// misses through the indexed exact/FTS/token paths with no scan at all.
// Budgets stay at the original strict 250/180ms (20 iters, loop-total).
const STORE_BUDGET_MS: u128 = 250;
const RESIDENT_BUDGET_MS: u128 = 180;

struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(label: &str, files: &[(String, String)]) -> Result<(Repo, RustGraph, PathBuf)> {
    let r = Repo(std::env::temp_dir().join(format!("rgv081-{label}-{}", std::process::id())));
    let root = r.0.join("repo");
    for (rel, body) in files {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().ok_or("parent")?)?;
        fs::write(path, body)?;
    }
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let hub = r.0.join("hub");
    RustGraph::open_or_sync(&hub, &id)?;
    let g = RustGraph::open_readonly_offline(&hub, &id)?.ok_or("db")?;
    let db = g.db_path().to_path_buf();
    Ok((r, g, db))
}

fn names(hits: &[SymbolHit]) -> Vec<String> {
    let mut v: Vec<String> = hits.iter().map(|h| h.name.clone()).collect();
    v.sort();
    v.dedup();
    v
}

fn contains(names: &[String], needle: &str) -> bool {
    names.iter().any(|n| n == needle)
}

fn small_files() -> Vec<(String, String)> {
    let mut fillers = String::new();
    for i in 1..=20 {
        fillers.push_str(&format!(
            "fn filler_{i}(value_{i}: u32) -> u32 {{ value_{i} }}\n"
        ));
    }
    vec![
        (
            "src/review_hook.rs".to_owned(),
            "pub fn missing_symbol_hook(input: u32) -> u32 { input }\n".into(),
        ),
        (
            "src/plain.rs".to_owned(),
            format!(
                "{fillers}\
                 pub fn missing_symbol_only(input: u32) -> u32 {{ input }}\n\
                 // review handling for the missing symbol doc target\n\
                 pub fn missing_symbol_doc(input: u32) -> u32 {{ input }}\n\
                 pub fn missing_symbol_sig(review: u32) -> u32 {{ review }}\n\
                 // marker\u{0}missingword tail\n\
                 pub fn nul_doc_target(input: u32) -> u32 {{ input }}\n\
                 pub fn 符号处理_alpha(input: u32) -> u32 {{ input }}\n\
                 pub fn äpfel_kuchen(input: u32) -> u32 {{ input }}\n\
                 pub fn prem\u{0130}ssing_hook(input: u32) -> u32 {{ input }}\n\
                 pub fn prefix\u{01C5}xyz_hook(input: u32) -> u32 {{ input }}\n\
                 pub fn unrelated_thing(input: u32) -> u32 {{ input }}\n\
                 pub fn apply_rate_limit() -> u32 {{ 1 }}\n\
                 pub fn rate_apply_helper() -> u32 {{ 2 }}\n\
                 pub fn calculate_pressure(input: Überweisen) -> u32 {{ input }}\n\
                 /// 付款核销\n\
                 pub fn process_payment(input: u32) -> u32 {{ input }}\n"
            ),
        ),
    ]
}

fn large_files() -> Vec<(String, String)> {
    let mut files = Vec::new();
    for f in 0..40 {
        let mut body = String::new();
        for i in 0..300 {
            let n = f * 300 + i;
            body.push_str(&format!(
                "// ordinary filler routine number {n} for catalogue coverage\n\
                 pub fn filler_{n}(value_{n}: u32) -> u32 {{ value_{n} }}\n"
            ));
        }
        files.push((format!("src/module_{f}.rs"), body));
    }
    files
}

#[test]
fn hybrid_miss_recall_equivalence() -> Result {
    let (_r, g, _db) = fixture("small", &small_files())?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    // (query, must_contain, must_not_contain)
    let cases: &[(&str, &[&str], &[&str])] = &[
        // Single composite ASCII identifier: cross-field Terms recall is
        // gone (review lives in path / doc / signature of the three
        // targets), and token AND cannot fire because no name/path
        // tokens contain every query token ("for" is absent).
        (
            "missingSymbolForReview",
            &[],
            &[
                "missing_symbol_hook",
                "missing_symbol_doc",
                "missing_symbol_sig",
                "missing_symbol_only",
            ],
        ),
        // Single ASCII infix substrings: no Terms scan, and FTS/token
        // matching is token-exact/prefix, so infix components miss.
        ("issingSymbo", &[], &["missing_symbol_hook"]),
        // Pure-comment single lowercase ASCII word: sacrificed with the
        // symbol/doc scan (see the route test below).
        ("missingword", &[], &["nul_doc_target"]),
        // Cross-field single ASCII identifier (view only inside the
        // path token "review", hook in the name): no scan, no recall.
        ("view_hook", &[], &["missing_symbol_hook"]),
        // Retained Terms paths: caseless Unicode infix.
        ("号处", &["符号处理_alpha"], &[]),
        // Retained Terms paths: cased Unicode, query upper, name lower.
        ("ÄPFEL", &["äpfel_kuchen"], &[]),
        // Retained Terms paths: İ expands to i + combining dot on
        // lowercase; the field holds the single char İ.
        ("rem\u{0130}ssing", &["prem\u{0130}ssing_hook"], &[]),
        // Retained Terms paths: titlecase digraph ǅ lowercases to ǆ.
        ("\u{01C6}xyz", &["prefix\u{01C5}xyz_hook"], &[]),
        // Retained Terms paths: multi-word partial, any term suffices.
        ("missing zzzqqq", &["missing_symbol_hook"], &[]),
        // Retained Terms paths: slash (path) query.
        ("src/review_hook", &["missing_symbol_hook"], &[]),
        // Retained Terms paths: non-ASCII doc-comment recall.
        ("付款核销", &["process_payment"], &[]),
        // Original token AND path: every query token is a name token.
        (
            "missingSymbol",
            &["missing_symbol_hook", "missing_symbol_only"],
            &[],
        ),
    ];
    for (q, yes, no) in cases {
        let store_names = names(&g.search(q, None, None, 50)?);
        let resident_names = names(&snap.search(q, None, None, 50));
        assert_eq!(
            store_names, resident_names,
            "store/resident disagree for {q:?}"
        );
        for needle in *yes {
            assert!(
                contains(&store_names, needle),
                "{q:?} must recall {needle}, got {store_names:?}"
            );
        }
        for needle in *no {
            assert!(
                !contains(&store_names, needle),
                "{q:?} must not recall {needle}, got {store_names:?}"
            );
        }
    }
    // Total miss (single identifier, no field contains every term).
    assert!(
        g.search("missingSymbolForReviewZzz", None, None, 50)?
            .is_empty()
    );
    assert!(
        snap.search("missingSymbolForReviewZzz", None, None, 50)
            .is_empty()
    );
    Ok(())
}

#[test]
fn ascii_single_token_skips_terms_scan() -> Result {
    let (_r, g, _db) = fixture("route", &small_files())?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;

    // Deterministic route pin: a composite ASCII identifier whose terms
    // are spread across name/path/doc/signature must not be recalled by a
    // scan in either view, and the two views must agree.
    for q in ["missingSymbolForReview", "view_hook", "issingSymbo"] {
        let store_names = names(&g.search(q, None, None, 50)?);
        let resident_names = names(&snap.search(q, None, None, 50));
        assert_eq!(
            store_names, resident_names,
            "store/resident disagree for {q:?}"
        );
        assert!(
            !contains(&store_names, "missing_symbol_hook"),
            "{q:?} must skip the Terms scan, got {store_names:?}"
        );
    }
    // Pure lowercase single ASCII word living only in a comment.
    let store_names = names(&g.search("missingword", None, None, 50)?);
    let resident_names = names(&snap.search("missingword", None, None, 50));
    assert_eq!(store_names, resident_names);
    assert!(
        !contains(&store_names, "nul_doc_target"),
        "doc-only single ASCII word must skip the scan, got {store_names:?}"
    );

    // Original paths still recall: exact name, token AND over name
    // tokens, and the prefix path behind apply_rate ordering.
    assert!(contains(
        &names(&g.search("missing_symbol_hook", None, None, 50)?),
        "missing_symbol_hook"
    ));
    assert!(contains(
        &names(&snap.search("missing_symbol_hook", None, None, 50)),
        "missing_symbol_hook"
    ));
    assert!(contains(
        &names(&g.search("missingSymbol", None, None, 50)?),
        "missing_symbol_hook"
    ));
    for hits in [
        g.search("apply_rate", None, None, 5)?,
        snap.search("apply_rate", None, None, 5),
    ] {
        assert_eq!(hits[0].name, "apply_rate_limit", "{hits:?}");
        assert!(
            hits[0].score > hits[1].score,
            "prefix hit must outrank token AND hit: {hits:?}"
        );
    }

    // Retained Terms routes: non-ASCII with whitespace, and non-ASCII
    // doc recall, keep the scan (and its scores) in both views.
    for hits in [
        g.search("überweisen calculate", None, None, 5)?,
        snap.search("überweisen calculate", None, None, 5),
    ] {
        assert!(
            hits[0].score.is_some_and(|score| score >= 58.0),
            "Terms score band must survive: {hits:?}"
        );
    }
    assert!(contains(
        &names(&g.search("付款核销", None, None, 5)?),
        "process_payment"
    ));
    assert!(contains(
        &names(&snap.search("付款核销", None, None, 5)),
        "process_payment"
    ));
    Ok(())
}

#[test]
fn miss_large_readonly_zero_write_and_budget() -> Result {
    let (_r, g, db) = fixture("large", &large_files())?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;

    let fingerprint = |p: &PathBuf| -> Result<(Vec<u8>, u64)> {
        Ok((
            fs::read(p)?,
            fs::metadata(p)?
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos() as u64,
        ))
    };
    let wal = PathBuf::from(format!("{}-wal", db.display()));
    let before = fingerprint(&db)?;
    let wal_before = fs::metadata(&wal).ok().map(|m| m.len());

    let q = "missingSymbolForReview";
    assert!(g.search(q, None, None, 50)?.is_empty());
    assert!(snap.search(q, None, None, 50).is_empty());

    let t = Instant::now();
    for _ in 0..20 {
        assert!(g.search(q, None, None, 50)?.is_empty());
    }
    let store_ms = t.elapsed().as_millis();
    let t = Instant::now();
    for _ in 0..20 {
        assert!(snap.search(q, None, None, 50).is_empty());
    }
    let resident_ms = t.elapsed().as_millis();
    eprintln!(
        "v081 miss loop: store={store_ms}ms resident={resident_ms}ms (20 iters, 12000 symbols)"
    );
    assert!(
        store_ms <= STORE_BUDGET_MS,
        "store miss search too slow: {store_ms}ms > {STORE_BUDGET_MS}ms"
    );
    assert!(
        resident_ms <= RESIDENT_BUDGET_MS,
        "resident miss search too slow: {resident_ms}ms > {RESIDENT_BUDGET_MS}ms"
    );

    // Read-only zero-write: DB bytes/mtime and WAL size unchanged by searches.
    assert_eq!(
        fingerprint(&db)?,
        before,
        "readonly search mutated the DB file"
    );
    assert_eq!(
        fs::metadata(&wal).ok().map(|m| m.len()),
        wal_before,
        "readonly search mutated the WAL"
    );
    Ok(())
}

// Test-local mirror of the store identifier tokenizer (split on
// non-alphanumerics and camel/digit boundaries, drop one-char tokens,
// dedupe case-insensitively, ASCII-lowercase the join). Only used to
// rebuild the contentless token FTS in the copied old library: a
// contentless-delete FTS5 table stores no readable column rows (reads
// come back NULL), so its rows cannot be copied row-wise.
fn push_token(parts: &mut Vec<String>, word: &str) {
    if word.chars().nth(1).is_some() && !parts.iter().any(|t| t.eq_ignore_ascii_case(word)) {
        parts.push(word.to_owned());
    }
}
fn id_tokens(fields: &[&str]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for raw in fields {
        let mut start = 0;
        let mut prev = ' ';
        for (i, c) in raw.char_indices() {
            let next_is_lower = raw[i + c.len_utf8()..]
                .chars()
                .next()
                .is_some_and(|n| n.is_lowercase());
            let boundary = !c.is_alphanumeric()
                || (prev.is_alphanumeric()
                    && (prev.is_numeric() != c.is_numeric()
                        || (c.is_uppercase()
                            && (prev.is_lowercase() || (prev.is_uppercase() && next_is_lower)))));
            if boundary {
                push_token(&mut parts, &raw[start..i]);
                start = if c.is_alphanumeric() {
                    i
                } else {
                    i + c.len_utf8()
                };
            }
            prev = c;
        }
        push_token(&mut parts, &raw[start..]);
    }
    parts.join(" ").to_ascii_lowercase()
}

// Non-destructive old-library fixture: build a brand-new isolated DB by
// copying every table definition from `sqlite_schema` except
// `cg_symbol_docs`, copy the corresponding rows, and rebuild the
// external-content FTS index from the copied symbols. The source DB is
// only read; nothing is dropped or altered in it.
fn copy_db_without_docs(src_path: &Path, dst_path: &Path) -> Result {
    use rusqlite::types::Value;
    let src = rusqlite::Connection::open(src_path)?;
    let mut dst = rusqlite::Connection::open(dst_path)?;
    let mut stmt = src.prepare(
        "SELECT type,name,tbl_name,sql FROM sqlite_schema \
         WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid",
    )?;
    let schema: Vec<(String, String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);
    let is_shadow = |name: &str| {
        name.starts_with("cg_symbols_fts")
            && ["_data", "_idx", "_content", "_docsize", "_config"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
    };
    let excluded = |name: &str, tbl: &str| {
        name == "cg_symbol_docs" || tbl == "cg_symbol_docs" || is_shadow(name)
    };
    for (kind, name, tbl, sql) in &schema {
        if kind == "table" && !excluded(name, tbl) {
            dst.execute_batch(sql)?;
        }
    }
    for (kind, name, tbl, sql) in &schema {
        if kind != "table" && !excluded(name, tbl) {
            dst.execute_batch(sql)?;
        }
    }
    let tx = dst.transaction()?;
    for (kind, name, _tbl, sql) in &schema {
        if kind != "table" || excluded(name, _tbl) {
            continue;
        }
        if sql.to_ascii_lowercase().contains("create virtual table") {
            continue;
        }
        let mut info = src.prepare(&format!("PRAGMA table_info(\"{name}\")"))?;
        let cols: Vec<String> = info
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(info);
        if cols.is_empty() {
            continue;
        }
        let col_list = cols
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(",");
        let mut read = src.prepare(&format!("SELECT {col_list} FROM \"{name}\""))?;
        let mut rows: Vec<Vec<Value>> = Vec::new();
        let mut values = read.query([])?;
        while let Some(row) = values.next()? {
            rows.push(
                (0..cols.len())
                    .map(|i| row.get(i))
                    .collect::<std::result::Result<Vec<Value>, _>>()?,
            );
        }
        drop(values);
        drop(read);
        if rows.is_empty() {
            continue;
        }
        let marks = vec!["?"; cols.len()].join(",");
        let insert = format!("INSERT INTO \"{name}\" ({col_list}) VALUES ({marks})");
        for row in &rows {
            tx.execute(&insert, rusqlite::params_from_iter(row.iter()))?;
        }
    }
    {
        // Rebuild the contentless token FTS from the copied symbols in
        // the destination (its source rows are not readable; see above).
        let symbols: Vec<(i64, String, String, String)> = {
            let mut read =
                tx.prepare("SELECT rowid,name,qualified_name,rel_path FROM cg_symbols")?;
            read.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for (rowid, name, qname, rel_path) in &symbols {
            let name_tokens = if name == qname {
                id_tokens(&[name])
            } else {
                id_tokens(&[name, qname])
            };
            tx.execute(
                "INSERT INTO cg_symbols_fts_tokens(rowid,name_tokens,path_tokens) \
                 VALUES (?1,?2,?3)",
                rusqlite::params![rowid, name_tokens, id_tokens(&[rel_path])],
            )?;
        }
    }
    tx.commit()?;
    dst.execute_batch("INSERT INTO cg_symbols_fts(cg_symbols_fts) VALUES('rebuild')")?;
    Ok(())
}

#[test]
fn old_db_without_docs_still_searches() -> Result {
    let (repo, g, db) = fixture("nodocs", &small_files())?;
    let id = t3_core::VerifiedProjectIdentity::bind(repo.0.join("repo"))?;
    // Copy into a brand-new isolated hub (source DB stays untouched).
    let old_hub = repo.0.join("hub-old");
    let old_dir = codegraph_dir_for(&old_hub, &id);
    fs::create_dir_all(&old_dir)?;
    let old_db = old_dir.join("graph.sqlite");
    copy_db_without_docs(&db, &old_db)?;
    {
        let conn = rusqlite::Connection::open(&old_db)?;
        let docs_tables: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='cg_symbol_docs'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(docs_tables, 0, "copied old library must have no docs table");
    }
    drop(g);
    let g = RustGraph::open_readonly_offline(&old_hub, &id)?.ok_or("old db")?;
    assert_eq!(g.db_path(), old_db.as_path());
    // Original paths work without the docs table: exact name and the
    // retained multi-word Terms scan over name/path/signature fields.
    let found = names(&g.search("missing_symbol_hook", None, None, 50)?);
    assert!(
        contains(&found, "missing_symbol_hook"),
        "exact name must hit without docs, got {found:?}"
    );
    let found = names(&g.search("missing zzzqqq", None, None, 50)?);
    assert!(
        contains(&found, "missing_symbol_hook"),
        "multi-word scan must hit without docs, got {found:?}"
    );
    let found = names(&g.search("missingSymbol", None, None, 50)?);
    assert!(
        contains(&found, "missing_symbol_hook"),
        "token AND must hit without docs, got {found:?}"
    );
    // Doc-only non-ASCII recall requires the docs table, so it misses
    // here even though the same query hits in the source library.
    let found = names(&g.search("付款核销", None, None, 50)?);
    assert!(
        !contains(&found, "process_payment"),
        "doc-only term must not hit without the docs table, got {found:?}"
    );
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    assert_eq!(
        names(&snap.search("missing_symbol_hook", None, None, 50)),
        names(&g.search("missing_symbol_hook", None, None, 50)?)
    );
    assert_eq!(
        names(&snap.search("付款核销", None, None, 50)),
        names(&g.search("付款核销", None, None, 50)?)
    );
    Ok(())
}
