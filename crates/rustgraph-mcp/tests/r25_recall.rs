use std::{fs, path::PathBuf, process::Command};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Repo {
    fn new(name: &str, files: &[(&str, &str)]) -> Result<Self> {
        let r = Self(std::env::temp_dir().join(format!("recall25-{name}-{}", std::process::id())));
        fs::create_dir(&r.0)?;
        for (path, src) in files {
            let p = r.0.join("src").join(path);
            fs::create_dir_all(p.parent().ok_or("no parent")?)?;
            fs::write(p, src)?;
        }
        r.cli(&["index"])?;
        Ok(r)
    }
    fn cli(&self, args: &[&str]) -> Result<String> {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustgraph"));
        cmd.arg("--root")
            .arg(self.0.join("src"))
            .arg("--data-dir")
            .arg(self.0.join("data"));
        if args[0] != "index" {
            cmd.arg("--readonly");
        }
        let o = cmd.args(args).output()?;
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        Ok(String::from_utf8(o.stdout)?)
    }
}
#[test]
fn sql_four_files() -> Result {
    let src = "pub fn build() {\n    run(\"strftime('%FT%fZ')\");\n    finish();\n}\n";
    let more = format!("{src}{}", src.replace("build", "another"));
    let r = Repo::new(
        "sql",
        &[
            ("a/lib.rs", &more),
            ("b/lib.rs", src),
            ("c/lib.rs", src),
            ("d/lib.rs", src),
        ],
    )?;
    let q = "strftime('%FT%fZ')";
    for args in [
        &["search", q, "--limit", "4"][..],
        &["context-pack", "--query", q],
    ] {
        let out = r.cli(args)?;
        for dir in ["a", "b", "c", "d"] {
            assert!(out.contains(&format!("{dir}/lib.rs:L2")), "{out}");
        }
        if args[0] == "context-pack" {
            assert_eq!(out.matches("finish();").count(), 4, "{out}");
        }
    }
    Ok(())
}
#[test]
fn error_literal() -> Result {
    let r = Repo::new(
        "err",
        &[(
            "a.ts",
            "export function validate() {\n  fail('ERR_CODE_INVALID');\n  done();\n}\n",
        )],
    )?;
    let out = r.cli(&["search", "ERR_CODE_INVALID", "--with-body"])?;
    assert!(
        out.contains("a.ts:L2") && out.contains("function validate()") && out.contains("done();"),
        "{out}"
    );
    Ok(())
}
#[test]
fn prefer_production() -> Result {
    let r = Repo::new(
        "prod",
        &[
            ("mocks/a.rs", "fn process() { fake(); }"),
            (
                "src/lib.rs",
                "#[cfg(test)]\nmod checks { pub fn process() { fake(); } }\n#[test]\nfn process_test_case(){ fake(); }\npub fn process_order(){ live(); }",
            ),
        ],
    )?;
    for args in [
        &["search", "process", "--with-body"][..],
        &["context-pack", "--query", "process"],
    ] {
        let out = r.cli(args)?;
        assert!(out.contains("live();") && !out.contains("fake();"), "{out}");
        assert!(
            out.find("process_order") < out.find("mocks/a.rs") || !out.contains("mocks/a.rs"),
            "{out}"
        );
    }
    let out = r.cli(&["search", "process", "--limit", "1"])?;
    assert!(out.contains("process_order"), "{out}");
    Ok(())
}
#[test]
fn spread_inline() -> Result {
    let r = Repo::new(
        "spread",
        &[
            (
                "a.rs",
                "fn route_a(){ left(); }\nfn route_b(){ left(); }\nfn route_c(){ left(); }\nfn route_d(){ left(); }",
            ),
            (
                "z.rs",
                "fn route_z(){ right(); }\nfn route_zz(){ right(); }",
            ),
        ],
    )?;
    let out = r.cli(&["context-pack", "--query", "route"])?;
    assert_eq!(out.matches("right();").count(), 2, "{out}");
    assert_eq!(out.matches("left();").count(), 2, "{out}");
    Ok(())
}
#[test]
fn root_commit() -> Result {
    let r = Repo::new("root", &[("lib.rs", "fn start(){}")])?;
    for args in [
        vec!["init", "-q"],
        vec!["add", "lib.rs"],
        vec![
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.org",
            "commit",
            "-qm",
            "initial",
        ],
    ] {
        assert!(
            Command::new("git")
                .current_dir(r.0.join("src"))
                .args(args)
                .status()?
                .success()
        );
    }
    let out = r.cli(&["review-brief", "--base", "HEAD~1"])?;
    assert!(
        out.contains("parent")
            && out.contains("context-pack --query")
            && out.contains("search --with-body"),
        "{out}"
    );
    Ok(())
}

#[test]
fn migration_window_and_filters() -> Result {
    let r = Repo::new(
        "window",
        &[
            (
                "migration.sql",
                "-- before\nSELECT 'DATA_KEY_MISSING';\n-- after\n",
            ),
            ("lib.rs", "fn lookup(){ fail(\"DATA_KEY_MISSING\"); }"),
        ],
    )?;
    let out = r.cli(&["context-pack", "--query", "DATA_KEY_MISSING"])?;
    assert!(
        out.contains("migration.sql:L2")
            && out.contains("-- before")
            && out.contains("-- after")
            && out.contains("fn lookup()"),
        "{out}"
    );
    let out = r.cli(&[
        "search",
        "DATA_KEY_MISSING",
        "--kind",
        "function",
        "--lang",
        "rust",
        "--with-body",
    ])?;
    assert!(
        out.contains("fn lookup()") && !out.contains(".sql"),
        "{out}"
    );
    Ok(())
}

#[test]
fn edge_priority_across_depths() -> Result {
    let r = Repo::new(
        "edges",
        &[(
            "lib.rs",
            "fn core_fn(){}\n#[test]\nfn sample(){core_fn();}\nfn mid(){core_fn();}\nfn entry(){sample();mid();}\n",
        )],
    )?;
    for (cmd, target) in [("callers", "core_fn"), ("callees", "entry")] {
        let out = r.cli(&[cmd, target, "--depth", "2", "--limit", "2"])?;
        assert!(out.contains("mid") && !out.contains("sample"), "{out}");
    }
    let out = r.cli(&["search", "sample test", "--with-body"])?;
    assert!(out.contains("fn sample()"), "{out}");
    Ok(())
}

#[test]
fn exact_fast_path_and_stale_body() -> Result {
    let r = Repo::new(
        "fast",
        &[
            ("one.rs", "fn chosen(){}\nfn another(){chosen();}\n"),
            ("two.rs", "fn probe(){fail(\"STALE_BODY_CODE\");}"),
        ],
    )?;
    let out = r.cli(&["search", "chosen"])?;
    assert!(
        !out.contains("another") && !out.contains(" · match "),
        "{out}"
    );
    fs::write(
        r.0.join("src/two.rs"),
        "fn changed(){fail(\"OTHER_BODY_CODE\");}",
    )?;
    let out = r.cli(&["search", "OTHER_BODY_CODE", "--with-body"])?;
    assert!(
        !out.contains("probe") && !out.contains("changed()"),
        "{out}"
    );
    Ok(())
}

#[test]
fn store_and_resident_agree() -> Result {
    use t3_rustgraph::{
        RustGraph,
        context::{ContextRequestV3, ContextView, context_pack_v3, search_matches},
        resident::MemoryBudget,
    };
    let r = Repo::new(
        "parity",
        &[
            (
                "src/run.rs",
                "fn work() {\n fail(\"ERR_BODY_CODE\");\n}\n#[test]\nfn check(){work();}\nfn live(){work();}\nfn main(){check();live();}",
            ),
            ("fixtures/run.rs", "fn work(){ fail(\"ERR_BODY_CODE\"); }"),
        ],
    )?;
    let id = t3_core::VerifiedProjectIdentity::bind(r.0.join("src"))?;
    let g = RustGraph::open_readonly_offline(&r.0.join("data"), &id)?.ok_or("db")?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let (store, resident) = (ContextView::Store(&g), ContextView::Resident(&s));
    let req = ContextRequestV3 {
        query: Some("ERR_BODY_CODE".into()),
        inline_snippets: true,
        ..Default::default()
    };
    let pack = context_pack_v3(store, &req)?;
    assert_eq!(pack, context_pack_v3(resident, &req)?);
    assert_eq!(pack.inline_snippets.len(), 1);
    assert_eq!(pack.anchors[0].match_line, Some(2));
    assert_eq!(g.callers("work", 2, 2)?, s.callers("work", 2, 2));
    assert_eq!(g.callees("main", 2, 2)?, s.callees("main", 2, 2));
    for view in [store, resident] {
        let hits = search_matches(view, "ERR_BODY_CODE", None, None, 1)?;
        assert_eq!(hits[0].symbol.rel_path, "src/run.rs");
        assert_eq!(hits[0].match_line, Some(2));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn no_follow_after_index() -> Result {
    let r = Repo::new(
        "link",
        &[("dir/a.rs", "fn work() { fail(\"ERR_LINK_CODE\"); }")],
    )?;
    let dir = r.0.join("src/dir");
    let moved = r.0.join("outside");
    fs::rename(&dir, &moved)?;
    std::os::unix::fs::symlink(&moved, &dir)?;
    let out = r.cli(&["search", "ERR_LINK_CODE", "--with-body"])?;
    assert!(!out.contains("work") && !out.contains(" · match "), "{out}");
    Ok(())
}

#[test]
fn exact_definitions_survive_literal_recall() -> Result {
    let r = Repo::new(
        "defs",
        &[
            (
                "a.rs",
                "fn caller(){use_value(MAX_RETRIES);test_case();}\n// Service.process",
            ),
            (
                "b.rs",
                "fn b(){use_value(MAX_RETRIES);}\n// Service.process",
            ),
            (
                "c.rs",
                "fn c(){use_value(MAX_RETRIES);}\n// Service.process",
            ),
            (
                "d.rs",
                "fn d(){use_value(MAX_RETRIES);}\n// Service.process",
            ),
            ("z.rs", "pub const MAX_RETRIES: usize = 7;\n"),
            (
                "z.py",
                "class Service:\n    def process(self):\n        return 42\n",
            ),
            ("tests/z.rs", "#[test]\nfn test_case(){ verify(); }"),
        ],
    )?;
    for (q, body) in [
        ("MAX_RETRIES", "const MAX_RETRIES"),
        ("Service.process", "def process"),
        ("test_case", "fn test_case"),
    ] {
        let out = r.cli(&["search", q, "--limit", "1", "--with-body"])?;
        assert!(out.contains(body), "{q}: {out}");
        let full = r.cli(&["search", q, "--with-body"])?;
        assert!(full.contains(body), "{q}: {full}");
        let context = r.cli(&["context-pack", "--query", q])?;
        assert!(context.contains(body), "{q}: {context}");
    }
    let out = r.cli(&["search", "MAX_RETRIES"])?;
    assert_eq!(
        out.lines().filter(|s| s.contains("z.rs:")).count(),
        1,
        "{out}"
    );
    assert!(out.contains("caller"), "{out}");
    Ok(())
}

#[test]
fn unresolved_tests_do_not_fill_the_step_limit() -> Result {
    use t3_rustgraph::{RustGraph, resident::MemoryBudget};
    let calls = (0..125)
        .map(|i| format!("test_missing_{i}();\n"))
        .collect::<String>();
    let src = format!("fn fanout(){{\n{calls}zz_live();\n}}");
    let r = Repo::new("fanout", &[("lib.rs", &src)])?;
    let id = t3_core::VerifiedProjectIdentity::bind(r.0.join("src"))?;
    let g = RustGraph::open_readonly_offline(&r.0.join("data"), &id)?.ok_or("db")?;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let hits = g.callees("fanout", 1, 1)?;
    assert_eq!(hits[0].dst_name, "zz_live");
    assert_eq!(hits, s.callees("fanout", 1, 1));
    Ok(())
}

#[test]
fn inherited_targets_use_visible_test_attributes() -> Result {
    use t3_core::VerifiedProjectIdentity as Id;
    use t3_rustgraph::{RustGraph, resident::MemoryBudget};
    let r = Repo::new(
        "rebind",
        &[
            ("a.rs", "pub fn helper(){}"),
            ("lib.rs", "fn entry(){helper();prod();}\nfn prod(){}"),
        ],
    )?;
    let root = r.0.join("src");
    let wt = r.0.join("linked");
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.org",
            "commit",
            "-qm",
            "base",
        ],
        vec![
            "worktree",
            "add",
            "--detach",
            "-q",
            wt.to_str().ok_or("path")?,
        ],
    ] {
        assert!(
            Command::new("git")
                .current_dir(&root)
                .args(args)
                .status()?
                .success()
        );
    }
    let db = r.0.join("linked-data");
    RustGraph::open_or_sync(&db, &Id::bind(&root)?)?;
    fs::write(wt.join("a.rs"), "#[cfg(test)]\npub fn helper(){}")?;
    let g = RustGraph::open_or_sync(&db, &Id::bind(&wt)?)?.0;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let hits = g.callees("entry", 1, 2)?;
    assert_eq!(hits, s.callees("entry", 1, 2));
    assert_eq!(hits[0].dst_name, "prod");
    assert!(hits[1].dst_symbol_id.is_some());
    drop(g);
    fs::write(root.join("a.rs"), "#[cfg(test)]\npub fn helper(){}")?;
    RustGraph::open_or_sync(&db, &Id::bind(&root)?)?;
    fs::remove_file(wt.join("a.rs"))?;
    let g = RustGraph::open_or_sync(&db, &Id::bind(&wt)?)?.0;
    let s = g
        .build_resident_snapshot(&MemoryBudget::default())?
        .ok_or("budget")?;
    let hits = g.callees("entry", 1, 2)?;
    assert_eq!(hits, s.callees("entry", 1, 2));
    assert!(
        hits.iter().any(|e| e.dst_name == "helper"
            && e.dst_symbol_id.is_none()
            && e.dst_rel_path.is_none())
    );
    Ok(())
}
