use std::{fs, path::PathBuf};
use t3_rustgraph::{context::*, resident::MemoryBudget, *};
type Result = std::result::Result<(), Box<dyn std::error::Error>>;
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn noisy_review_and_anchor_fallback() -> Result {
    noisy_review(false)
}

#[test]
fn saturated_direct_fanout_preserves_urgent_prefix() -> Result {
    noisy_review(true)
}

fn noisy_review(saturated: bool) -> Result {
    let dir =
        Temp(std::env::temp_dir().join(format!("rg23-review-{saturated}-{}", std::process::id())));
    let root = dir.0.join("repo");
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("tests"))?;
    let mut code = String::from(
        "pub struct Options { pub guard_flag:bool, pub synthetic_enabled:bool, pub common_enabled:bool, pub user_id:bool, pub longText:bool, pub config_path:bool, pub policy_reasons:bool }\npub fn apply_policy(o:&mut Options) { o.common_enabled=true; o.user_id=true; o.longText=true; o.config_path=true; o.policy_reasons=true; } // 示例\n#[test]\nfn synthetic_case(o:&mut Options){o.synthetic_enabled=true;}\n",
    );
    for i in 0..40 {
        code.push_str(&format!("pub fn changed_{i}(){{}}\n"));
    }
    fs::write(root.join("src/lib.rs"), code)?;
    fs::write(
        root.join("src/bridge.rs"),
        "use crate::{Options,apply_policy};\npub fn bridge(o:&mut Options){apply_policy(o); o.guard_flag=true;}\n#[test]\nfn other_case(o:&mut Options){apply_policy(o);o.synthetic_enabled=true;}",
    )?;
    fs::write(
        root.join("src/read.rs"),
        "use crate::Options;\npub fn reader(o:&Options)->bool{o.guard_flag}\npub fn noisy(o:&Options)->bool{o.user_id || o.longText || o.config_path || o.policy_reasons || o.synthetic_enabled}\n#[test]\nfn ignored(o:&Options)->bool{o.guard_flag}",
    )?;
    fs::write(
        root.join("tests/a.rs"),
        "fn test_sample(o:&mut Options){apply_policy(o);o.guard_flag=true;}",
    )?;
    // Keep 16 direct callers and 16 files reading the common field. In the
    // saturated case each caller requires its own file-level witness.
    let mut consumers = vec![String::from("use crate::{Options,apply_policy};\n"); 16];
    for i in 0..16 {
        let file = if saturated { i } else { i % 3 };
        consumers[file].push_str(&format!(
            "pub fn consumer{i}(o:&mut Options)->bool{{apply_policy(o);o.common_enabled}}\n"
        ));
        if !saturated && i >= 3 {
            consumers[i].push_str(&format!(
                "pub fn common{i}(o:&Options)->bool{{o.common_enabled}}\n"
            ));
        }
    }
    for (i, source) in consumers.into_iter().enumerate() {
        fs::write(root.join(format!("src/consumer{i}.rs")), source)?;
    }
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let (g, _) = RustGraph::open_or_sync(&dir.0.join("db"), &id)?;
    let snap = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("snapshot")?;
    let store = ContextView::Store(&g);
    let resident = ContextView::Resident(&snap);
    for budget_bytes in [4096, 6144, 12000] {
        let req = ReviewBriefRequest {
            changes: vec![ChangedRange {
                rel_path: "src/lib.rs".into(),
                old_line_start: 2,
                old_line_end: 44,
                new_line_start: 2,
                new_line_end: 44,
                kind: DiffChangeKind::Modified,
            }],
            inline_snippets: true,
            budget_bytes,
            ..Default::default()
        };
        let b = review_brief(store, None, &req)?;
        assert_eq!(b, review_brief(resident, None, &req)?);
        let md = format_review_brief(&b, budget_bytes);
        assert!(
            md.len() <= budget_bytes
                && b.estimated_bytes == serde_json::to_vec(&b)?.len()
                && b.estimated_bytes <= budget_bytes
        );
        let guards: Vec<_> = b
            .unresolved_obligations
            .iter()
            .filter(|o| o.reason.starts_with("guard field "))
            .collect();
        assert!(
            b.inline_snippets[0]
                .content
                .as_deref()
                .is_some_and(|s| s.contains("pub fn apply_policy"))
        );
        if budget_bytes == 12000 {
            let mut reversed = b.clone();
            let mut test = reversed.unmodified_callers[0].clone();
            test.rel_path = "tests/first.rs".into();
            reversed.unmodified_callers.insert(0, test);
            let output = format_review_brief(&reversed, 12000);
            assert!(
                output.find("src/bridge.rs:").ok_or("production")?
                    < output.find("tests/first.rs:").ok_or("test")?
            );
        }
        if saturated && budget_bytes < 12000 {
            let mut wide = req;
            wide.budget_bytes = 16384;
            let reference = review_brief(store, None, &wide)?;
            assert_eq!(
                reference
                    .unresolved_obligations
                    .iter()
                    .filter(|o| !o.reason.starts_with("guard field ") && o.priority == "high")
                    .count(),
                18
            );
            assert!(
                guards.is_empty() && !md.contains("## Guard field reads"),
                "{md}"
            );
            assert!(
                reference
                    .unresolved_obligations
                    .starts_with(&b.unresolved_obligations)
            );
            assert!(b.unresolved_obligations.len() >= 10 && !b.unmodified_callers.is_empty());
        } else {
            assert_eq!(guards.len(), 1, "{md}");
            assert_eq!(
                guards[0].reason,
                "guard field guard_flag cross-file read via bridge"
            );
            assert_eq!(guards[0].target_symbol.as_deref(), Some("reader"));
            let guard = md.find("## Guard field reads").ok_or("guard")?;
            for section in [
                "## Which callers need updates?",
                "## Which obligations remain?",
            ] {
                assert!(md.find(section).is_some_and(|i| i < guard), "{md}");
            }
        }
        assert!(
            (1..=3).contains(&b.inline_snippets.len())
                && md.contains("## Evidence Snippets")
                && md.contains("```\n2| pub fn"),
            "{md}"
        );
        assert!(
            b.unmodified_callers
                .iter()
                .map(|c| c.rel_path.starts_with("tests/"))
                .is_sorted()
        );
    }
    for max_evidence in [0, 16] {
        let req = ContextRequestV3 {
            query: Some("apply_policy".into()),
            budget_bytes: 3000,
            inline_snippets: true,
            max_evidence,
            ..Default::default()
        };
        let p = context_pack_v3(store, &req)?;
        assert_eq!(p, context_pack_v3(resident, &req)?);
        if max_evidence == 0 {
            assert!(p.evidence_refs.is_empty());
        }
        let md = format_context_pack_v3(&p, 3000);
        assert!(
            p.estimated_bytes <= 3000
                && md.len() <= 3000
                && md.contains("## Evidence Snippets")
                && md.contains("pub fn apply_policy"),
            "{md}"
        );
        assert!(
            (1..=3).contains(&p.inline_snippets.len())
                && p.inline_snippets
                    .iter()
                    .all(|s| s.line_end - s.line_start <= 34)
        );
    }
    Ok(())
}

#[test]
fn cold_graph_and_noop() -> Result {
    let dir = Temp(std::env::temp_dir().join(format!("rg23-index-{}", std::process::id())));
    let root = dir.0.join("repo");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("lib.rs"),
        "pub fn leaf(){}\npub fn run(){\n leaf();\n leaf();\n}\n",
    )?;
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let db = dir.0.join("db");
    let (g, report) = RustGraph::open_or_sync(&db, &id)?;
    assert_eq!(report.indexed_files, 1);
    let before = fs::read(g.db_path())?;
    let c = rusqlite::Connection::open_with_flags(
        g.db_path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    for (sql, n) in [
        ("PRAGMA freelist_count", 0),
        ("SELECT COUNT(*) FROM cg_symbols", 2),
        ("SELECT COUNT(*) FROM cg_edges", 1),
        ("SELECT COUNT(dst_symbol_id) FROM cg_edges", 1),
        ("SELECT COUNT(*) FROM cg_edge_sites", 1),
        ("SELECT COUNT(*) FROM cg_pagerank", 2),
        ("SELECT SUM(fan_in) FROM cg_pagerank", 1),
    ] {
        assert_eq!(c.query_row(sql, [], |r| r.get::<_, i64>(0))?, n, "{sql}");
    }
    let (_, report) = RustGraph::open_or_sync(&db, &id)?;
    assert_eq!(
        (
            report.indexed_files,
            report.deleted_files,
            report.unchanged_files
        ),
        (0, 0, 1)
    );
    assert_eq!(before, fs::read(g.db_path())?);
    Ok(())
}

#[test]
fn isolated_rename_refreshes_rank_and_rechecks_new_references() -> Result {
    let dir = Temp(std::env::temp_dir().join(format!("rg23-rename-{}", std::process::id())));
    let root = dir.0.join("repo");
    fs::create_dir_all(&root)?;
    let path = root.join("api.ts");
    let db = dir.0.join("db");
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    fs::write(
        root.join("user.ts"),
        "import { live } from './api'; export function run(){live();}",
    )?;
    fs::write(root.join("alone.ts"), "export function before(){}")?;
    fs::write(&path, "export function live(){}")?;
    let (g, _) = RustGraph::open_or_sync(&db, &id)?;
    let rank = || -> rusqlite::Result<Vec<(String, f64, i64, i64)>> {
        let c = rusqlite::Connection::open_with_flags(
            g.db_path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let mut stmt=c.prepare("SELECT s.name,p.rank,p.fan_in,p.community_id FROM cg_pagerank p JOIN cg_symbols s ON s.id=p.symbol_id ORDER BY s.id")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect()
    };
    assert!(
        rank()?
            .iter()
            .any(|(name, _, fan, _)| name == "live" && *fan > 0)
    );
    fs::write(root.join("alone.ts"), "export function after_rename(){}")?;
    RustGraph::open_or_sync(&db, &id)?;
    let changed = rank()?;
    assert!(changed.iter().any(|(name, _, _, _)| name == "after_rename"));
    assert!(!changed.iter().any(|(name, _, _, _)| name == "before"));
    fs::write(&path, "export function absent(){}")?;
    RustGraph::open_or_sync(&db, &id)?;
    assert!(rank()?.iter().all(|(_, _, fan, _)| *fan == 0));
    fs::write(&path, "export function live(){}")?;
    RustGraph::open_or_sync(&db, &id)?;
    assert_eq!(rank()?, changed);
    Ok(())
}

fn priority_fixture(
    label: &str,
    noise: bool,
) -> std::result::Result<(Temp, RustGraph, ReviewBriefRequest), Box<dyn std::error::Error>> {
    let dir = Temp(std::env::temp_dir().join(format!("rg23-{label}-{}", std::process::id())));
    let root = dir.0.join("repo");
    for path in ["src", "tests", "crates/util/src"] {
        fs::create_dir_all(root.join(path))?;
    }
    let mut body = String::from("register(\"demo:save\");");
    if noise {
        body.push_str("o.retry_allowed=true;");
        let mut helpers = String::new();
        for i in 0..12 {
            helpers.push_str(&format!(
                "pub fn helper_{i}(long_parameter_name:usize){{}}\n"
            ));
            body.push_str(&format!("helper_{i}(0);"));
        }
        fs::write(root.join("crates/util/src/lib.rs"), helpers)?;
        fs::write(
            root.join("src/reader.rs"),
            "use crate::Options; pub fn reader(o:&Options)->bool{o.retry_allowed}",
        )?;
        for i in 0..3 {
            fs::write(
                root.join(format!("src/user{i}.rs")),
                format!(
                    "use crate::{{update,Options}}; pub fn user{i}(o:&mut Options){{update(o)}}"
                ),
            )?;
        }
    }
    let header = "pub struct Options { pub retry_allowed:bool }";
    fs::write(
        root.join("src/lib.rs"),
        format!("{header}\npub fn update(o:&mut Options){{{body}}}"),
    )?;
    fs::write(
        root.join("src/direct.rs"),
        "use crate::{update,Options}; pub fn direct(o:&mut Options){update(o)}\npub fn indirect(o:&mut Options){direct(o)}",
    )?;
    fs::write(
        root.join("tests/check.rs"),
        "use crate::{update,Options}; fn test_update(o:&mut Options){update(o)}",
    )?;
    fs::write(
        root.join("client.ts"),
        "export function dispatch(){invoke(\"demo:save\");}",
    )?;
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let (g, _) = RustGraph::open_or_sync(&dir.0.join("db"), &id)?;
    let req = ReviewBriefRequest {
        budget_bytes: 8192,
        changes: vec![ChangedRange {
            rel_path: "src/lib.rs".into(),
            old_line_start: 2,
            old_line_end: 2,
            new_line_start: 2,
            new_line_end: 2,
            kind: DiffChangeKind::Modified,
        }],
        base_files: [(
            "src/lib.rs".into(),
            format!("{header}\npub fn update(o:&mut Options,old:bool){{register(\"demo:save\");}}"),
        )]
        .into(),
        ..Default::default()
    };
    Ok((dir, g, req))
}

#[test]
fn caller_partitions_preserve_direct_tests() -> Result {
    let (_dir, g, mut req) = priority_fixture("partitions", false)?;
    let view = ContextView::Store(&g);
    let mut full = review_brief(view, None, &req)?;
    let mut projected = full.clone();
    projected.suggested_tests.clear();
    projected
        .unmodified_callers
        .retain(|c| c.depth == 1 && c.edge_kind != "rpc_dispatch");
    projected
        .unresolved_obligations
        .retain(|o| matches!(o.priority.as_str(), "critical" | "high"));
    full.unmodified_callers.push(ReviewCallerHit {
        rel_path: "tests/check.rs".into(),
        symbol: "test_update".into(),
        line: 1,
        depth: 1,
        edge_kind: "calls".into(),
        target_symbol: "update".into(),
    });
    full.unmodified_callers.reverse();
    let md = format_review_brief(&full, 8192);
    let direct = md
        .split_once("## Which callers need updates?")
        .ok_or("direct")?
        .1
        .split("## ")
        .next()
        .ok_or("section")?;
    let rest = md
        .split_once("## Indirect and RPC callers")
        .ok_or("indirect")?
        .1
        .split("## ")
        .next()
        .ok_or("section")?;
    assert!(
        direct.contains("src/direct.rs")
            && direct.contains("test_update")
            && direct.find("src/direct.rs") < direct.find("tests/check.rs")
            && !direct.contains("depth 2")
            && !direct.contains("rpc_dispatch"),
        "{md}"
    );
    assert!(
        rest.contains("depth 2") && rest.contains("rpc_dispatch") && !rest.contains("test_update"),
        "{md}"
    );
    req.budget_bytes = serde_json::to_vec(&projected)?.len() + 8;
    let tight = review_brief(view, None, &req)?;
    assert_eq!(tight.unmodified_callers, projected.unmodified_callers);
    assert_eq!(
        tight.unresolved_obligations,
        projected.unresolved_obligations
    );
    assert_eq!(tight.changed_symbols, full.changed_symbols);
    assert_eq!(tight.incremental_arch_alerts, full.incremental_arch_alerts);
    Ok(())
}

#[test]
fn urgent_obligations_outlive_optional_sections() -> Result {
    let (_dir, g, mut req) = priority_fixture("urgent", true)?;
    let view = ContextView::Store(&g);
    let full = review_brief(view, None, &req)?;
    let urgent = |b: &ReviewBrief| {
        b.unresolved_obligations
            .iter()
            .filter(|o| {
                !o.reason.starts_with("guard field ")
                    && matches!(o.priority.as_str(), "high" | "critical")
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let expected = urgent(&full);
    assert!(
        expected.len() >= 3
            && full
                .unresolved_obligations
                .iter()
                .any(|o| o.reason.starts_with("guard field "))
            && full.cross_crate_callees.len() >= 6,
        "{full:?}"
    );
    req.budget_bytes =
        full.estimated_bytes - serde_json::to_vec(&full.cross_crate_callees)?.len() / 2;
    let tight = review_brief(view, None, &req)?;
    assert_eq!(urgent(&tight), expected);
    assert!(tight.cross_crate_callees.len() < full.cross_crate_callees.len());
    Ok(())
}
