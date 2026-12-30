//! Integration tests for M1-B1: unified `LangFamily`, upgraded
//! `extract_prompt_code_tokens`, and static `ManifestIndex`.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use t3_rustgraph::manifest::ManifestIndex;
use t3_rustgraph::query::extract_prompt_code_tokens as query_extract_tokens;
use t3_rustgraph::types::{LangFamily, Language, extract_prompt_code_tokens};

struct Repo {
    base: PathBuf,
    root: PathBuf,
}

impl Repo {
    fn new(label: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let base = std::env::temp_dir().join(format!(
            "rg-m1b1-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("repo");
        assert!(fs::create_dir_all(&root).is_ok());
        Self { base, root }
    }

    fn put(&self, rel: &str, content: impl AsRef<[u8]>) {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            assert!(fs::create_dir_all(parent).is_ok());
        }
        assert!(fs::write(path, content).is_ok());
    }

    fn mkdir(&self, rel: &str) {
        assert!(fs::create_dir_all(self.root.join(rel)).is_ok());
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn indexed(paths: &[&str]) -> HashSet<String> {
    paths.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn lang_family_covers_all_16_variants_and_round_trips() {
    let cases = [
        (Language::Rust, LangFamily::Rust),
        (Language::TypeScript, LangFamily::JsTs),
        (Language::Tsx, LangFamily::JsTs),
        (Language::JavaScript, LangFamily::JsTs),
        (Language::Python, LangFamily::Python),
        (Language::Go, LangFamily::Go),
        (Language::Sql, LangFamily::Sql),
        (Language::Shell, LangFamily::Shell),
        (Language::Swift, LangFamily::Swift),
        (Language::C, LangFamily::CCpp),
        (Language::Cpp, LangFamily::CCpp),
        (Language::ObjC, LangFamily::CCpp),
        (Language::PowerShell, LangFamily::PowerShell),
        (Language::Java, LangFamily::Jvm),
        (Language::Kotlin, LangFamily::Jvm),
        (Language::Zig, LangFamily::Zig),
    ];
    assert_eq!(cases.len(), 16);
    for (lang, expected_family) in cases {
        assert_eq!(lang.family(), expected_family);
        assert_ne!(lang.family(), LangFamily::Other);
    }

    let family_names: &[(LangFamily, &[&str])] = &[
        (LangFamily::Rust, &["rust"]),
        (LangFamily::JsTs, &["typescript", "tsx", "javascript"]),
        (LangFamily::Python, &["python"]),
        (LangFamily::Go, &["go"]),
        (LangFamily::Sql, &["sql"]),
        (LangFamily::Shell, &["shell"]),
        (LangFamily::Swift, &["swift"]),
        (LangFamily::CCpp, &["c", "cpp", "objc"]),
        (LangFamily::PowerShell, &["powershell"]),
        (LangFamily::Jvm, &["java", "kotlin"]),
        (LangFamily::Zig, &["zig"]),
        (LangFamily::Other, &[]),
    ];
    for &(family, names) in family_names {
        assert_eq!(family.storage_names(), names);
        for &name in names {
            assert_eq!(LangFamily::from_storage(name), family);
        }
    }

    assert_eq!(LangFamily::from_storage("typescript"), LangFamily::JsTs);
    assert_eq!(LangFamily::from_storage("c"), LangFamily::CCpp);
    assert_eq!(LangFamily::from_storage("kotlin"), LangFamily::Jvm);
    assert_eq!(LangFamily::from_storage("unknown"), LangFamily::Other);
    assert_eq!(LangFamily::from_storage(""), LangFamily::Other);
}

#[test]
fn extract_prompt_code_tokens_handles_backticks_chinese_and_dedup() {
    // 1. Backtick lowercase identifier `resolve`
    let t1 = extract_prompt_code_tokens("`resolve`");
    assert!(t1.contains(&"resolve".to_owned()), "{t1:?}");

    // 2. Backtick lowercase identifier `pick`
    let t2 = extract_prompt_code_tokens("`pick`");
    assert!(t2.contains(&"pick".to_owned()), "{t2:?}");

    // 3. Backtick file:symbol pair drops bare lowercase file stem
    let t3 = extract_prompt_code_tokens("`store.rs:resolve_edges`");
    assert!(t3.contains(&"resolve_edges".to_owned()), "{t3:?}");
    assert!(!t3.contains(&"store".to_owned()), "{t3:?}");

    // 4. Backtick snake_case and snake_case file stem
    let t4a = extract_prompt_code_tokens("`verify_balance`");
    assert!(t4a.contains(&"verify_balance".to_owned()), "{t4a:?}");
    let t4b = extract_prompt_code_tokens("`wiki_compiler.rs`");
    assert!(t4b.contains(&"wiki_compiler".to_owned()), "{t4b:?}");

    // 5. Chinese + CamelCase
    let t5 = extract_prompt_code_tokens("查 BillingEngine 结算");
    assert!(t5.contains(&"BillingEngine".to_owned()), "{t5:?}");

    // 6. Chinese + snake_case + snake_case file + CamelCase
    let t6 =
        extract_prompt_code_tokens("排查 verify_and_finalize 在 wiki_compiler.rs 调用 MemoryVault");
    assert!(t6.contains(&"verify_and_finalize".to_owned()), "{t6:?}");
    assert!(t6.contains(&"wiki_compiler".to_owned()), "{t6:?}");
    assert!(t6.contains(&"MemoryVault".to_owned()), "{t6:?}");

    // 7. Pure Chinese returns empty
    let t7 = extract_prompt_code_tokens("请帮我看看这个接口有没有问题");
    assert!(t7.is_empty(), "{t7:?}");

    // 8. Bare lowercase file stem in free text is dropped
    let t8 = extract_prompt_code_tokens("检查 engine.rs 的逻辑");
    assert!(t8.is_empty(), "{t8:?}");

    // Contract sentence via query re-export
    let contract =
        query_extract_tokens("please check verify_balance in engine.rs and BillingEngine");
    assert!(
        contract.contains(&"verify_balance".to_owned()),
        "{contract:?}"
    );
    assert!(
        contract.contains(&"BillingEngine".to_owned()),
        "{contract:?}"
    );
    assert!(!contract.contains(&"engine".to_owned()), "{contract:?}");

    // Case-insensitive dedup preserving first form + cap at 8
    let dedup_prompt = "AlphaBeta alphabeta ALPHABETA tok_one tok_two tok_three tok_four tok_five tok_six tok_seven tok_eight tok_nine tok_ten";
    let dedup = extract_prompt_code_tokens(dedup_prompt);
    assert_eq!(dedup.len(), 8, "{dedup:?}");
    assert_eq!(dedup[0], "AlphaBeta");
    assert_eq!(
        dedup
            .iter()
            .filter(|t| t.eq_ignore_ascii_case("alphabeta"))
            .count(),
        1
    );
}

#[test]
fn manifest_index_resolves_rust_workspace_crates() {
    let repo = Repo::new("rust-ws");
    repo.put(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/foo\", \"crates/bar\"]\n",
    );
    repo.put(
        "crates/foo/Cargo.toml",
        "[package]\nname = \"my-crate\"\n[lib]\npath = \"src/main_lib.rs\"\n",
    );
    repo.put("crates/bar/Cargo.toml", "[package]\nname = \"bar_crate\"\n");

    let idx = ManifestIndex::load(&repo.root);
    let files = indexed(&["crates/foo/src/main_lib.rs", "crates/bar/src/lib.rs"]);

    assert_eq!(
        idx.resolve("src/app.rs", "my_crate::foo::Bar", LangFamily::Rust, &files),
        Some("crates/foo/src/main_lib.rs".to_owned())
    );
    assert_eq!(
        idx.resolve("src/app.rs", "my_crate", LangFamily::Rust, &files),
        Some("crates/foo/src/main_lib.rs".to_owned())
    );
    assert_eq!(
        idx.resolve("src/app.rs", "bar_crate::x", LangFamily::Rust, &files),
        Some("crates/bar/src/lib.rs".to_owned())
    );
    assert_eq!(
        idx.resolve("src/app.rs", "unknown_crate::x", LangFamily::Rust, &files),
        None
    );

    let other_files = indexed(&["crates/other/src/lib.rs"]);
    assert_eq!(
        idx.resolve(
            "src/app.rs",
            "my_crate::foo",
            LangFamily::Rust,
            &other_files
        ),
        None
    );
}

#[test]
fn manifest_index_resolves_tsconfig_jsonc_and_relative() {
    let repo = Repo::new("ts-jsonc");
    repo.put(
        "tsconfig.json",
        r#"{
  // line comment
  "compilerOptions": {
    /* block comment */
    "baseUrl": ".",
    "paths": {
      "@/*": ["src/*",],
      "@core/*": ["lib/core/*"],
      "exact-alias": ["src/exact.ts"],
    },
  },
}
"#,
    );

    let idx = ManifestIndex::load(&repo.root);
    let files = indexed(&[
        "src/foo.ts",
        "lib/core/bar.tsx",
        "src/exact.ts",
        "src/util/index.ts",
    ]);

    assert_eq!(
        idx.resolve("src/main.ts", "@/foo", LangFamily::JsTs, &files),
        Some("src/foo.ts".to_owned())
    );
    assert_eq!(
        idx.resolve("src/main.ts", "@/util", LangFamily::JsTs, &files),
        Some("src/util/index.ts".to_owned())
    );
    assert_eq!(
        idx.resolve("src/main.ts", "@core/bar", LangFamily::JsTs, &files),
        Some("lib/core/bar.tsx".to_owned())
    );
    assert_eq!(
        idx.resolve("src/main.ts", "exact-alias", LangFamily::JsTs, &files),
        Some("src/exact.ts".to_owned())
    );
    assert_eq!(
        idx.resolve("src/main.ts", "@/missing", LangFamily::JsTs, &files),
        None
    );
    assert_eq!(
        idx.resolve("src/main.ts", "./foo", LangFamily::JsTs, &files),
        Some("src/foo.ts".to_owned())
    );
}

#[test]
fn manifest_index_resolves_go_mod_and_replaces() {
    let repo = Repo::new("go-mod");
    repo.put(
        "go.mod",
        "module example.com/proj\n\nreplace example.com/lib => ./local/lib\n",
    );

    let idx = ManifestIndex::load(&repo.root);
    let files = indexed(&["pkg/foo/foo.go", "local/lib/baz/baz.go"]);

    assert_eq!(
        idx.resolve(
            "main.go",
            "example.com/proj/pkg/foo",
            LangFamily::Go,
            &files
        ),
        Some("pkg/foo/foo.go".to_owned())
    );
    assert_eq!(
        idx.resolve("main.go", "example.com/lib/baz", LangFamily::Go, &files),
        Some("local/lib/baz/baz.go".to_owned())
    );
    assert_eq!(
        idx.resolve("main.go", "example.com/unknown/pkg", LangFamily::Go, &files),
        None
    );
}

#[test]
fn manifest_index_resolves_pyproject_src_layout() {
    let repo = Repo::new("py-src");
    repo.put("pyproject.toml", "[project]\nname = \"my-pkg\"\n");
    repo.mkdir("src/my_pkg");

    let idx = ManifestIndex::load(&repo.root);
    let files = indexed(&["src/my_pkg/__init__.py", "src/my_pkg/mod.py"]);

    assert_eq!(
        idx.resolve("tests/t.py", "my_pkg.mod", LangFamily::Python, &files),
        Some("src/my_pkg/mod.py".to_owned())
    );
    assert_eq!(
        idx.resolve("tests/t.py", "my_pkg", LangFamily::Python, &files),
        Some("src/my_pkg/__init__.py".to_owned())
    );
    assert_eq!(
        idx.resolve("tests/t.py", "other_pkg.mod", LangFamily::Python, &files),
        None
    );
}

#[test]
fn manifest_index_adversarial_inputs_never_panic() {
    // 1. Oversized tsconfig (>64KiB)
    {
        let repo = Repo::new("adv-oversized");
        let mut content = String::from("// ");
        content.push_str(&"x".repeat(70 * 1024));
        content.push_str(
            "\n{\"compilerOptions\":{\"baseUrl\":\".\",\"paths\":{\"@/*\":[\"src/*\"]}}}\n",
        );
        repo.put("tsconfig.json", content);
        let idx = ManifestIndex::load(&repo.root);
        let files = indexed(&["src/foo.ts"]);
        assert_eq!(
            idx.resolve("src/main.ts", "@/foo", LangFamily::JsTs, &files),
            None
        );
    }

    // 2. Malformed JSON tsconfig
    {
        let repo = Repo::new("adv-bad-json");
        repo.put("tsconfig.json", "{ not valid json !!! @@@");
        let idx = ManifestIndex::load(&repo.root);
        let files = indexed(&["src/foo.ts"]);
        assert_eq!(
            idx.resolve("src/main.ts", "@/foo", LangFamily::JsTs, &files),
            None
        );
    }

    // 3. Out-of-repo symlinked Cargo.toml
    #[cfg(unix)]
    {
        let repo = Repo::new("adv-symlink");
        let outside_file = repo.base.join("evil_cargo.toml");
        fs::write(&outside_file, "[package]\nname = \"evil\"\n").unwrap();
        std::os::unix::fs::symlink(&outside_file, repo.root.join("Cargo.toml")).unwrap();
        let idx = ManifestIndex::load(&repo.root);
        let files = indexed(&["src/lib.rs"]);
        assert_eq!(
            idx.resolve("src/main.rs", "evil", LangFamily::Rust, &files),
            None
        );
    }

    // 4. Non-existent directory
    {
        let missing =
            std::env::temp_dir().join(format!("rg-m1b1-nonexistent-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&missing);
        let idx = ManifestIndex::load(&missing);
        let files = indexed(&["src/lib.rs"]);
        assert_eq!(
            idx.resolve("src/main.rs", "anything", LangFamily::Rust, &files),
            None
        );
    }

    // 5. Garbage go.mod
    {
        let repo = Repo::new("adv-bad-gomod");
        repo.put("go.mod", "!!!\n=> => =>\nreplace (\n((((\nmodule\n");
        let idx = ManifestIndex::load(&repo.root);
        let files = indexed(&["pkg/a.go"]);
        assert_eq!(
            idx.resolve("main.go", "example.com/proj/pkg", LangFamily::Go, &files),
            None
        );
    }
}

#[test]
fn manifest_index_r1_glob_budget_and_boundaries() {
    // 1. Repeated identical glob members must not exhaust the 64-read budget
    //    before an explicit solo member is reached (review R1 P1 BLOCK).
    {
        let repo = Repo::new("r1-glob");
        let repeated: Vec<&str> = (0..300).map(|_| "\"crates/*\"").collect();
        let members = format!("{}, \"libs/solo\"", repeated.join(","));
        repo.put(
            "Cargo.toml",
            format!("[workspace]\nmembers = [{members}]\n"),
        );
        repo.put("crates/a/Cargo.toml", "[package]\nname = \"a_crate\"\n");
        repo.put("crates/b/Cargo.toml", "[package]\nname = \"b_crate\"\n");
        repo.put("libs/solo/Cargo.toml", "[package]\nname = \"solo_crate\"\n");
        let idx = ManifestIndex::load(&repo.root);
        let idx_again = ManifestIndex::load(&repo.root);
        let files = indexed(&[
            "crates/a/src/lib.rs",
            "crates/b/src/lib.rs",
            "libs/solo/src/lib.rs",
        ]);
        for (name, expected) in [
            ("a_crate", "crates/a/src/lib.rs"),
            ("b_crate", "crates/b/src/lib.rs"),
            ("solo_crate", "libs/solo/src/lib.rs"),
        ] {
            let spec = format!("{name}::x");
            assert_eq!(
                idx.resolve("src/app.rs", &spec, LangFamily::Rust, &files),
                Some(expected.to_owned()),
                "{spec}"
            );
            assert_eq!(
                idx.resolve("src/app.rs", &spec, LangFamily::Rust, &files),
                idx_again.resolve("src/app.rs", &spec, LangFamily::Rust, &files),
                "non-deterministic load for {spec}"
            );
        }
    }

    // 2. Absolute lib path must never be mapped into the repo (norm_rel guard).
    {
        let repo = Repo::new("r1-abspath");
        repo.put(
            "Cargo.toml",
            "[package]\nname = \"abs_crate\"\n[lib]\npath = \"/outside/lib.rs\"\n",
        );
        let idx = ManifestIndex::load(&repo.root);
        let files = indexed(&["outside/lib.rs"]);
        assert_eq!(
            idx.resolve("src/app.rs", "abs_crate", LangFamily::Rust, &files),
            None
        );
    }

    // 3. TS paths targets starting with ./ resolve relative to baseUrl.
    {
        let repo = Repo::new("r1-ts-base");
        repo.put(
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":"src","paths":{"@/*":["./lib/*"]}}}"#,
        );
        let idx = ManifestIndex::load(&repo.root);
        let files = indexed(&["src/lib/foo.ts"]);
        assert_eq!(
            idx.resolve("src/main.ts", "@/foo", LangFamily::JsTs, &files),
            Some("src/lib/foo.ts".to_owned())
        );
    }

    // 4. Go package match only considers direct .go files, not subpackages.
    {
        let repo = Repo::new("r1-go-direct");
        repo.put("go.mod", "module example.com/proj\n");
        let idx = ManifestIndex::load(&repo.root);
        let only_sub = indexed(&["pkg/sub/a.go"]);
        assert_eq!(
            idx.resolve("main.go", "example.com/proj/pkg", LangFamily::Go, &only_sub),
            None
        );
        let with_top = indexed(&["pkg/top.go", "pkg/sub/a.go"]);
        assert_eq!(
            idx.resolve("main.go", "example.com/proj/pkg", LangFamily::Go, &with_top),
            Some("pkg/top.go".to_owned())
        );
    }
}

#[test]
fn extract_prompt_code_tokens_skips_backticked_urls() {
    let url_only = extract_prompt_code_tokens("`https://example.com`");
    assert!(!url_only.contains(&"https".to_owned()), "{url_only:?}");
    assert!(url_only.is_empty(), "{url_only:?}");
}
