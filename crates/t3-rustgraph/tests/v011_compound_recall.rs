//! Part B slice 4 regression: index-only compound single-ASCII subtoken recall
//! without full-table scans, preserving `v081_miss` guards, `hook` fast-path
//! isolation, and exact `Store == Resident` parity.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Instant, UNIX_EPOCH},
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{
    SymbolHit,
    context::{ContextRequestV2, ContextView, context_pack, hook_recall_readonly},
    resident::MemoryBudget,
    *,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

const STORE_BUDGET_MS: u128 = 250;
const RESIDENT_BUDGET_MS: u128 = 180;

struct TempRepo(PathBuf);
impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(label: &str, files: &[(String, String)]) -> Result<(TempRepo, RustGraph, PathBuf)> {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!("rgv011-{label}-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let repo = TempRepo(base);
    let root = repo.0.join("repo");
    for (rel, body) in files {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().ok_or("missing parent")?)?;
        fs::write(path, body)?;
    }
    let id = VerifiedProjectIdentity::bind(&root)?;
    let hub = repo.0.join("hub");
    RustGraph::open_or_sync(&hub, &id)?;
    let g = RustGraph::open_readonly_offline(&hub, &id)?.ok_or("missing graph.sqlite")?;
    let db = g.db_path().to_path_buf();
    Ok((repo, g, db))
}

fn compound_files() -> Vec<(String, String)> {
    vec![
        (
            "src/review_hook.rs".to_owned(),
            "pub fn missing_symbol_hook(input: u32) -> u32 { input }\n".to_owned(),
        ),
        (
            "src/plain.rs".to_owned(),
            concat!(
                "pub fn missing_symbol_only(input: u32) -> u32 { input }\n",
                "// review handling for the missing symbol doc target\n",
                "pub fn missing_symbol_doc(input: u32) -> u32 { input }\n",
                "pub fn missing_symbol_sig(review: u32) -> u32 { review }\n",
                "// marker\u{0}missingword tail\n",
                "pub fn nul_doc_target(input: u32) -> u32 { input }\n",
                "pub fn review_brief(diff: &str) -> usize { diff.len() }\n",
                "pub fn single_ascii_target(miss: bool) -> bool { miss }\n",
                "pub fn unrelated_helper(x: u32) -> u32 { x }\n",
            )
            .to_owned(),
        ),
        (
            "src/auth_mod.rs".to_owned(),
            concat!(
                "pub mod AuthMod {\n",
                "    pub fn verify_token(sig: &str) -> bool { !sig.is_empty() }\n",
                "}\n",
            )
            .to_owned(),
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

fn assert_hits_parity(store: &[SymbolHit], resident: &[SymbolHit], query: &str) {
    assert_eq!(
        store.len(),
        resident.len(),
        "hit count mismatch for {query:?}: store={store:?} resident={resident:?}"
    );
    for (s, r) in store.iter().zip(resident) {
        assert_eq!(s.id, r.id, "id mismatch for {query:?}");
        assert_eq!(s.name, r.name, "name mismatch for {query:?}");
        match (s.score, r.score) {
            (Some(ss), Some(rs)) => {
                assert!(
                    (ss - rs).abs() <= 1e-6,
                    "score mismatch for {query:?} id={}: store={ss} resident={rs}",
                    s.id
                );
            }
            (a, b) => assert_eq!(a, b, "score presence mismatch for {query:?}"),
        }
    }
}

fn names(hits: &[SymbolHit]) -> Vec<&str> {
    hits.iter().map(|h| h.name.as_str()).collect()
}

#[test]
fn compound_recall_recovers_cross_field_and_matches_resident() -> Result {
    let (_r, g, _db) = fixture("recall", &compound_files())?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;

    let positive: &[(&str, &[&str])] = &[
        // Subtokens spread across name + signature.
        ("review_brief_diff", &["review_brief"]),
        ("singleAsciiMiss", &["single_ascii_target"]),
        // Namespace + CamelCase across qualified_name/rel_path + name + signature.
        ("AuthMod::verifyTokenSig", &["verify_token"]),
        // Subtokens across name + rel_path AND name + signature.
        (
            "missingSymbolReview",
            &["missing_symbol_hook", "missing_symbol_sig"],
        ),
    ];

    for &(query, expected) in positive {
        let store_hits = g.search(query, None, None, 20)?;
        let resident_hits = snap.search(query, None, None, 20);
        assert_hits_parity(&store_hits, &resident_hits, query);

        let found = names(&store_hits);
        for target in expected {
            assert!(
                found.contains(target),
                "query {query:?} must recall {target:?}, got {found:?}"
            );
        }

        // Verify lang/kind filters apply identically on compound fallback.
        let store_filtered = g.search(query, Some("rust"), Some("function"), 20)?;
        let resident_filtered = snap.search(query, Some("rust"), Some("function"), 20);
        assert_hits_parity(&store_filtered, &resident_filtered, query);
        let store_miss_lang = g.search(query, Some("python"), None, 20)?;
        let resident_miss_lang = snap.search(query, Some("python"), None, 20);
        assert!(store_miss_lang.is_empty());
        assert!(resident_miss_lang.is_empty());

        // Verify context_pack also uses compound recall and matches Store == Resident.
        let req = ContextRequestV2 {
            query: Some(query.to_owned()),
            ..ContextRequestV2::default()
        };
        let cp_store = context_pack(ContextView::Store(&g), &req)?;
        let cp_resident = context_pack(ContextView::Resident(&snap), &req)?;
        assert_eq!(cp_store, cp_resident, "context_pack mismatch for {query:?}");
    }

    // Strict v081 negative guards must stay empty / not match forbidden targets.
    let negative: &[(&str, &[&str])] = &[
        (
            "missingSymbolForReview",
            &[
                "missing_symbol_hook",
                "missing_symbol_doc",
                "missing_symbol_sig",
                "missing_symbol_only",
            ],
        ),
        ("view_hook", &["missing_symbol_hook"]),
        ("issingSymbo", &["missing_symbol_hook"]),
        ("missingword", &["nul_doc_target"]),
    ];
    for &(query, forbidden) in negative {
        let store_hits = g.search(query, None, None, 50)?;
        let resident_hits = snap.search(query, None, None, 50);
        assert_hits_parity(&store_hits, &resident_hits, query);
        let found = names(&store_hits);
        for target in forbidden {
            assert!(
                !found.contains(target),
                "query {query:?} must NOT recall {target:?}, got {found:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn explain_query_plan_has_no_full_symbol_table_scan() -> Result {
    let (_r, g, db) = fixture("eqp", &compound_files())?;
    drop(g);
    let conn =
        rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;

    let plans = [
        (
            "SELECT rowid FROM cg_symbols_fts WHERE cg_symbols_fts MATCH ?1",
            rusqlite::params!["\"review\"*"],
            "cg_symbols_fts",
        ),
        (
            "SELECT rowid FROM cg_symbols_fts_tokens WHERE cg_symbols_fts_tokens MATCH ?1",
            rusqlite::params!["\"brief\""],
            "cg_symbols_fts_tokens",
        ),
    ];

    for (sql, param, required_index) in plans {
        let eqp_sql = format!("EXPLAIN QUERY PLAN {sql}");
        let mut stmt = conn.prepare(&eqp_sql)?;
        let details: Vec<String> = stmt
            .query_map(param, |r| r.get::<_, String>(3))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        assert!(
            !details.is_empty(),
            "EXPLAIN QUERY PLAN returned no rows for {sql}"
        );
        for detail in &details {
            assert!(
                !detail.contains("SCAN cg_symbols ") && detail != "SCAN cg_symbols",
                "forbidden full table scan on cg_symbols in plan {details:?}"
            );
        }
        assert!(
            details
                .iter()
                .any(|d| d.contains(required_index) && d.contains("VIRTUAL TABLE INDEX")),
            "expected {required_index} virtual table index in plan {details:?}"
        );
    }

    // Hydration query from matched rowids must use INTEGER PRIMARY KEY lookup, never SCAN cg_symbols.
    let hydrate_eqp = "EXPLAIN QUERY PLAN \
        WITH ids(id) AS (SELECT value FROM json_each(?1)) \
        SELECT s.id, s.name, s.qualified_name, s.rel_path, s.signature \
        FROM ids CROSS JOIN cg_symbols s ON s.rowid = ids.id \
        LEFT JOIN cg_files cf ON cf.worktree_id = s.worktree_id AND cf.rel_path = s.rel_path \
        WHERE s.worktree_id = ?2 AND (?3 IS NULL OR cf.lang = ?3) AND (?4 IS NULL OR s.kind = ?4)";
    let mut stmt = conn.prepare(hydrate_eqp)?;
    let details: Vec<String> = stmt
        .query_map(
            rusqlite::params!["[1]", "", Option::<String>::None, Option::<String>::None],
            |r| r.get::<_, String>(3),
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for detail in &details {
        assert!(
            !detail.contains("SCAN cg_symbols") && !detail.contains("SCAN s "),
            "forbidden full table scan in hydrate plan {details:?}"
        );
    }
    assert!(
        details
            .iter()
            .any(|d| d.contains("SEARCH s USING INTEGER PRIMARY KEY (rowid=?)")),
        "expected rowid PK lookup in hydrate plan {details:?}"
    );
    Ok(())
}

#[test]
fn large_miss_budget_and_readonly_zero_write() -> Result {
    let (_r, g, db) = fixture("large", &large_files())?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;

    let fingerprint = |p: &PathBuf| -> Result<(Vec<u8>, u64)> {
        Ok((
            fs::read(p)?,
            fs::metadata(p)?
                .modified()?
                .duration_since(UNIX_EPOCH)?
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
        "v011 compound miss loop: store={store_ms}ms resident={resident_ms}ms (20 iters, 12000 symbols)"
    );
    assert!(
        store_ms <= STORE_BUDGET_MS,
        "store miss search too slow: {store_ms}ms > {STORE_BUDGET_MS}ms"
    );
    assert!(
        resident_ms <= RESIDENT_BUDGET_MS,
        "resident miss search too slow: {resident_ms}ms > {RESIDENT_BUDGET_MS}ms"
    );
    assert_eq!(
        fingerprint(&db)?,
        before,
        "readonly search mutated graph.sqlite"
    );
    assert_eq!(
        fs::metadata(&wal).ok().map(|m| m.len()),
        wal_before,
        "readonly search mutated WAL"
    );
    Ok(())
}

#[test]
fn hook_recall_skips_compound_fallback_with_parity() -> Result {
    let (_r, g, _db) = fixture("hook", &compound_files())?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;

    // Confirm normal search DOES recover these via compound fallback, while
    // hook_recall_readonly skips single-ASCII compound fallback on both views.
    for (tok, expected) in [
        ("review_brief_diff", "review_brief"),
        ("singleAsciiMiss", "single_ascii_target"),
        // `missing_symbol_sig` puts `review` only in its signature, so only
        // compound fallback recalls it (unlike `missing_symbol_hook`, which
        // already matches the regular token index across name + rel_path).
        ("missingSymbolReview", "missing_symbol_sig"),
    ] {
        assert!(
            names(&g.search(tok, None, None, 10)?).contains(&expected),
            "normal search must recover {expected} for {tok:?}"
        );
        assert!(
            names(&snap.search(tok, None, None, 10)).contains(&expected),
            "resident search must recover {expected} for {tok:?}"
        );

        let prompt = format!("please inspect {tok}");
        let hook_store = hook_recall_readonly(ContextView::Store(&g), Some(&prompt), 8, 8, 10)?;
        let hook_res = hook_recall_readonly(ContextView::Resident(&snap), Some(&prompt), 8, 8, 10)?;
        assert_eq!(
            hook_store, hook_res,
            "hook_recall_readonly Store/Resident mismatch for {tok:?}"
        );
        assert!(
            !hook_store
                .hits
                .iter()
                .any(|h| h.qualified_name.ends_with(expected)),
            "hook fast path must skip compound fallback for {tok:?}, got {:?}",
            hook_store.hits
        );
    }
    Ok(())
}

#[test]
fn diacritic_compound_query_matches_resident() -> Result {
    let files = vec![(
        "src/plain.rs".to_owned(),
        concat!(
            "pub fn run(café: u32, delta: u32) -> u32 { café + delta }\n",
            "pub fn café_delta() -> u32 { 1 }\n",
        )
        .to_owned(),
    )];
    let (_r, g, _db) = fixture("diacritic", &files)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;

    let store_hits = g.search("cafe_delta", None, None, 20)?;
    let resident_hits = snap.search("cafe_delta", None, None, 20);
    assert_hits_parity(&store_hits, &resident_hits, "cafe_delta");
    assert!(
        store_hits.is_empty(),
        "diacritic symbols must not match ASCII 'cafe_delta' in Store when Resident is empty: store={store_hits:?} resident={resident_hits:?}"
    );
    Ok(())
}

#[test]
fn diacritic_false_positives_do_not_starve_valid_fts_or_token_hits() -> Result {
    // 1) FTS path: 30 short-signature accented symbols rank ahead of the real
    // ASCII match under SQLite unicode61 BM25, exceeding the initial LIMIT 30.
    let mut fts_src = String::new();
    for i in 0..30 {
        fts_src.push_str(&format!(
            "pub fn run{i}(café_delta: u32) -> u32 {{ café_delta }}\n"
        ));
    }
    fts_src.push_str(
        "pub fn run30(cafe_delta_extra: u32, more: u32, last: u32) -> u32 { cafe_delta_extra + more + last }\n",
    );
    let (_r1, g1, _db1) = fixture(
        "diacritic-fts-limit",
        &[("src/plain.rs".to_owned(), fts_src)],
    )?;
    let snap1 = g1
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot1")?;
    let s1 = g1.search("cafe_delta", None, None, 1)?;
    let r1 = snap1.search("cafe_delta", None, None, 1);
    assert_eq!(
        s1.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        r1.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        "FTS hit IDs/order must match Resident when diacritic rows precede valid match: store={s1:?} resident={r1:?}"
    );
    assert_eq!(
        names(&s1),
        vec!["run30"],
        "valid FTS hit behind 30 diacritic rows must not be starved: {s1:?}"
    );

    // 2) Token FTS path: 5 accented symbol names rank ahead of the real ASCII
    // symbol name when limit=1.
    let mut tok_src = String::new();
    for i in 0..5 {
        tok_src.push_str(&format!("pub fn café_delta_{i}() -> u32 {{ {i} }}\n"));
    }
    tok_src.push_str("pub fn alpha_cafe_delta_extra_long_name() -> u32 { 99 }\n");
    let (_r2, g2, _db2) = fixture("diacritic-tok-limit", &[("src/tok.rs".to_owned(), tok_src)])?;
    let snap2 = g2
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot2")?;
    let s2 = g2.search("cafe_delta", None, None, 1)?;
    let r2 = snap2.search("cafe_delta", None, None, 1);
    assert_eq!(
        s2.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        r2.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        "token FTS hit IDs/order must match Resident when diacritic rows precede valid match: store={s2:?} resident={r2:?}"
    );
    assert_eq!(
        names(&s2),
        vec!["alpha_cafe_delta_extra_long_name"],
        "valid token FTS hit behind diacritic rows must not be starved: {s2:?}"
    );
    Ok(())
}
