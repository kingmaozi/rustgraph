use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use t3_rustgraph::{
    context::*,
    resident::{GraphSnapshot, MemoryBudget},
    *,
};
type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
struct Repo(RustGraph, Arc<GraphSnapshot>, PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.2);
    }
}
impl Repo {
    fn new(files: &[(&str, &str)]) -> R<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rg21-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let root = dir.join("repo");
        for (p, s) in files {
            let file = root.join(p);
            fs::create_dir_all(file.parent().ok_or("parent")?)?;
            fs::write(file, s)?;
        }
        let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
        let (g, _) = RustGraph::open_or_sync(&dir.join("hub"), &id)?;
        let snap = g
            .build_resident_snapshot(&MemoryBudget::default())?
            .ok_or("snapshot")?;
        Ok(Self(g, snap, dir))
    }
}
fn fixture() -> R<Repo> {
    Repo::new(&[
        (
            "src/lib.rs",
            "mod reader; pub struct Options { pub retry_allowed: bool, pub state: bool }\npub fn update(o: &mut Options) { o.retry_allowed = true; o.state = false; } // 中文",
        ),
        (
            "src/reader.rs",
            "use crate::{Options,update};\npub fn consume(o: &Options)->bool { o.retry_allowed }\npub fn noisy(o: &Options)->bool { o.state }\npub fn first(o: &mut Options){update(o)}\npub fn second(o: &mut Options){update(o)}",
        ),
        (
            "tests/test.rs",
            "fn test_read(o: &Options)->bool { o.retry_allowed }",
        ),
    ])
}
fn request() -> ReviewBriefRequest {
    ReviewBriefRequest {
        changes: vec![ChangedRange {
            rel_path: "src/lib.rs".into(),
            old_line_start: 2,
            old_line_end: 2,
            new_line_start: 2,
            new_line_end: 2,
            kind: DiffChangeKind::Modified,
        }],
        budget_bytes: 4096,
        ..Default::default()
    }
}
#[test]
fn guard_read() -> R {
    let r = fixture()?;
    let b = review_brief(ContextView::Store(&r.0), None, &request())?;
    assert_eq!(
        b,
        review_brief(ContextView::Resident(&r.1), None, &request())?
    );
    let guards: Vec<_> = b
        .unresolved_obligations
        .iter()
        .filter(|o| o.reason.contains("guard field"))
        .collect();
    assert_eq!(guards.len(), 1, "{b:?}");
    assert!(
        guards[0].reason.contains("retry_allowed")
            && guards[0].target_path == "src/reader.rs"
            && guards[0].line == 2
    );
    Ok(())
}
#[test]
fn fanout() -> R {
    let r = fixture()?;
    let b = review_brief(ContextView::Store(&r.0), None, &request())?;
    assert!(
        b.unresolved_obligations
            .iter()
            .any(|o| o.reason.contains("×2 refs")),
        "{b:?}"
    );
    assert_eq!(b.unmodified_callers.len(), 1);
    assert_eq!(b.unmodified_callers[0].edge_kind, "calls");
    Ok(())
}
#[test]
fn inline() -> R {
    let r = fixture()?;
    let view = ContextView::Store(&r.0);
    let req: ContextRequestV3 =
        serde_json::from_value(serde_json::json!({"symbols":["update"],"inlineSnippets":true}))?;
    let p = context_pack_v3(view, &req)?;
    assert_eq!(p, context_pack_v3(ContextView::Resident(&r.1), &req)?);
    assert!(serde_json::to_value(&p)?["inlineSnippets"].is_array());
    assert!(format_context_pack_v3(&p, 8000).contains("中文"));
    let mut v = serde_json::to_value(request())?;
    assert!(v.get("inlineSnippets").is_none());
    v["inlineSnippets"] = true.into();
    let req = serde_json::from_value(v)?;
    let b = review_brief(view, None, &req)?;
    assert_eq!(b, review_brief(ContextView::Resident(&r.1), None, &req)?);
    assert!(format_review_brief(&b, 4096).contains("中文"));
    assert_eq!(b.estimated_bytes, serde_json::to_vec(&b)?.len());
    assert!(b.estimated_bytes <= 4096);
    for n in 0..2048 {
        assert!(format_context_pack_v3(&p, n).len() <= n && format_review_brief(&b, n).len() <= n);
    }
    Ok(())
}

#[test]
fn rpc_fanout_keeps_local_evidence() -> R {
    let clients = (0..40)
        .map(|i| format!("export function fetch{i}(){{invoke(\"demo:save\");}}\n"))
        .collect::<String>();
    let r = Repo::new(&[
        (
            "src/lib.rs",
            "mod reader; pub struct Options { pub retry_allowed: bool }\npub fn update(o: &mut Options){ o.retry_allowed=true; register(\"demo:save\"); }",
        ),
        (
            "src/reader.rs",
            "use crate::{Options, update};\npub fn consume(o: &Options)->bool {o.retry_allowed}\npub fn run(o:&mut Options){update(o)}",
        ),
        ("app.ts", &clients),
    ])?;
    let b = review_brief(ContextView::Store(&r.0), None, &request())?;
    assert_eq!(
        b,
        review_brief(ContextView::Resident(&r.1), None, &request())?
    );
    assert_eq!(b.unmodified_callers[0].edge_kind, "calls");
    assert_eq!(
        b.unmodified_callers
            .iter()
            .filter(|c| c.edge_kind == "rpc_dispatch")
            .count(),
        1,
        "{b:?}"
    );
    let md = format_review_brief(&b, 4096);
    assert!(
        md.contains("×40 refs")
            && md.contains("guard field retry_allowed")
            && md.trim_end().ends_with(
                "_Verify upstream guards & branch reachability via ONE batched read_evidence call before reporting any defect; do NOT re-read already-shown ranges or report unverified hypotheses._"
            )
            && !md.contains("_Next:"),
        "{md}"
    );
    Ok(())
}
#[test]
fn wire_round_trip_and_priority() -> R {
    let r = fixture()?;
    let view = ContextView::Store(&r.0);
    for budget in [512, 768, 1024, 1280, 1600, 2000, 2048, 4096, 8192] {
        let mut req = request();
        req.budget_bytes = budget;
        let plain = review_brief(view, None, &req)?;
        assert!(
            serde_json::to_value(&plain)?
                .get("inlineSnippets")
                .is_none()
        );
        req.inline_snippets = true;
        let b = review_brief(view, None, &req)?;
        assert_eq!(b.unresolved_obligations, plain.unresolved_obligations);
        assert_eq!(b.unmodified_callers, plain.unmodified_callers);
        let wire = serde_json::to_vec(&b)?;
        assert_eq!(wire.len(), b.estimated_bytes);
        assert!(wire.len() <= budget);
        assert_eq!(b, serde_json::from_slice(&wire)?);
        if budget >= 4096 {
            assert!(!b.inline_snippets.is_empty());
        }
    }
    Ok(())
}

#[test]
fn cold_sites_and_readonly_hook() -> R {
    let r = Repo::new(&[(
        "src/lib.rs",
        "pub fn verify_retry_allowed(){}\npub fn run(){\n verify_retry_allowed();\n verify_retry_allowed();\n}\n",
    )])?;
    let path = r.0.db_path();
    let before = fs::read(path)?;
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    for (sql, expected) in [
        ("PRAGMA freelist_count", 0),
        (
            "SELECT count(*) FROM cg_edge_sites s JOIN cg_edges e ON e.id=s.edge_id WHERE e.dst_symbol_id IS NOT NULL",
            1,
        ),
    ] {
        assert_eq!(db.query_row(sql, [], |row| row.get::<_, i64>(0))?, expected);
    }
    for view in [ContextView::Store(&r.0), ContextView::Resident(&r.1)] {
        let mut times = Vec::new();
        for _ in 0..21 {
            let start = std::time::Instant::now();
            let h = hook_recall_readonly(view, Some("verify_retry_allowed"), 4, 4, 3)?;
            times.push(start.elapsed());
            assert!(!h.hits.is_empty());
        }
        times.sort();
        eprintln!("Hook P50 {:?}, P95 {:?}", times[10], times[19]);
    }
    assert_eq!(fs::read(path)?, before);
    Ok(())
}

#[test]
fn stale_source_is_never_inlined() -> R {
    let r = fixture()?;
    fs::write(
        r.2.join("repo/src/lib.rs"),
        "// unrelated\npub fn replacement(){}",
    )?;
    let req = ReviewBriefRequest {
        inline_snippets: true,
        ..request()
    };
    for view in [ContextView::Store(&r.0), ContextView::Resident(&r.1)] {
        let b = review_brief(view, None, &req)?;
        assert!(b.inline_snippets.iter().all(|s| s.rel_path != "src/lib.rs"));
        let p = context_pack_v3(
            view,
            &ContextRequestV3 {
                symbols: vec!["update".into()],
                inline_snippets: true,
                ..Default::default()
            },
        )?;
        assert!(p.inline_snippets.iter().all(|s| s.rel_path != "src/lib.rs"));
    }
    Ok(())
}

#[test]
fn native_defaults_and_top_three() -> R {
    assert!(!ContextRequestV3::default().inline_snippets);
    assert!(!ReviewBriefRequest::default().inline_snippets);
    let r = Repo::new(&[
        ("a.rs", "pub fn alpha_choice(){}"),
        ("b.rs", "pub fn beta_choice(){}"),
        ("c.rs", "pub fn gamma_choice(){}"),
        ("d.rs", "pub fn delta_choice(){}"),
    ])?;
    let mut q = ContextRequestV3 {
        symbols: [
            "alpha_choice",
            "beta_choice",
            "gamma_choice",
            "delta_choice",
        ]
        .map(String::from)
        .into(),
        budget_bytes: 16000,
        ..Default::default()
    };
    let view = ContextView::Store(&r.0);
    let plain = context_pack_v3(view, &q)?;
    assert!(
        serde_json::to_value(&plain)?
            .get("inlineSnippets")
            .is_none()
    );
    q.inline_snippets = true;
    let p = context_pack_v3(view, &q)?;
    assert_eq!(p.inline_snippets.len(), 3);
    assert_eq!(p.anchors, plain.anchors);
    Ok(())
}
#[test]
fn breaking_guard_and_direct_caller_survive_snippets() -> R {
    let r = fixture()?;
    let mut req = request();
    req.base_files.insert("src/lib.rs".into(),"mod reader; pub struct Options { pub retry_allowed: bool, pub state: bool }\npub fn update(o: &mut Options, old: bool) { o.retry_allowed = old; }".into());
    req.inline_snippets = true;
    let b = review_brief(ContextView::Store(&r.0), None, &req)?;
    assert!(
        b.changed_symbols
            .iter()
            .any(|s| s.change_type == SymbolChangeKind::SignatureChanged),
        "{b:?}"
    );
    assert!(
        b.unresolved_obligations
            .iter()
            .any(|o| o.reason.contains("guard field retry_allowed"))
    );
    assert!(!b.unmodified_callers.is_empty());
    assert!((1..=3).contains(&b.inline_snippets.len()));
    assert!(b.estimated_bytes <= 4096);
    Ok(())
}
