//! L2a differential gate: verify lazy `Index` resolution produces byte-for-byte
//! identical `cg_edges` rows to eager resolution across all 16 supported languages,
//! high-risk re-export/alias/default/inheritance/macro/SQL/RPC cases, and linked
//! worktree overlays with tombstones and `cg_wt_shares`.

use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::RustGraph;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
type EdgeRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    Option<String>,
    f64,
);

struct Fixture {
    base: PathBuf,
    repo: PathBuf,
    wt: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> R<Self> {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "l2a-equiv-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = base.join("repo");
        let wt = base.join("wt");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&repo)?;
        Ok(Self { base, repo, wt })
    }

    fn git(&self, args: &[&str]) -> R {
        let status = Command::new("git")
            .current_dir(&self.repo)
            .args([
                "-c",
                "user.name=l2a",
                "-c",
                "user.email=l2a@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()?;
        assert!(status.success(), "git {args:?} failed");
        Ok(())
    }

    fn init_commit(&self) -> R {
        self.git(&["init", "-q"])?;
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-qm", "init"])
    }

    fn add_worktree(&self) -> R {
        self.git(&[
            "worktree",
            "add",
            "--detach",
            "-q",
            self.wt.to_str().ok_or("non-utf8 wt")?,
        ])
    }

    fn write(&self, root: &Path, rel: &str, content: &str) -> R {
        let p = root.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, content)?;
        Ok(())
    }

    fn sync(&self, hub_name: &str, root: &Path) -> R<PathBuf> {
        let id = Identity::bind(root)?;
        let (g, _) = RustGraph::open_or_sync(&self.base.join(hub_name), &id)?;
        let p = g.db_path().to_path_buf();
        drop(g);
        Ok(p)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn dump_edges(db: &Path, filter_prefix: Option<&str>) -> R<Vec<EdgeRow>> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (sql, param) = if let Some(prefix) = filter_prefix {
        (
            "SELECT src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,edge_kind,line,dst_symbol_id,dst_rel_path,confidence \
             FROM cg_edges WHERE src_rel_path NOT GLOB ?1 \
             ORDER BY worktree_id,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,edge_kind,line",
            Some(prefix.to_owned()),
        )
    } else {
        (
            "SELECT src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,edge_kind,line,dst_symbol_id,dst_rel_path,confidence \
             FROM cg_edges \
             ORDER BY worktree_id,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,edge_kind,line",
            None,
        )
    };
    let mut stmt = conn.prepare(sql)?;
    let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<EdgeRow> {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            r.get(9)?,
        ))
    };
    let rows = if let Some(p) = param {
        stmt.query_map([p], map_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        stmt.query_map([], map_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    Ok(rows)
}

fn assert_eq_edges(label: &str, expected: &[EdgeRow], actual: &[EdgeRow]) {
    assert_eq!(
        expected.len(),
        actual.len(),
        "[{label}] edge count mismatch"
    );
    for (i, (e, a)) in expected.iter().zip(actual.iter()).enumerate() {
        assert_eq!(e, a, "[{label}] edge mismatch at {i}");
    }
}

fn populate_all_16_languages(f: &Fixture, root: &Path) -> R {
    // Rust: mod:*, pub use re-export, type_alias, enum variant, macro_export
    f.write(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/core\", \"crates/app\"]\n",
    )?;
    f.write(
        root,
        "crates/core/Cargo.toml",
        "[package]\nname = \"core_lib\"\nversion = \"0.1.0\"\n",
    )?;
    f.write(
        root,
        "crates/core/src/lib.rs",
        "pub mod inner;\n#[path = \"special_mod.rs\"]\npub mod special;\npub use inner::Widget as PublicWidget;\npub type WidgetAlias = inner::Widget;\n#[macro_export]\nmacro_rules! log_event { () => { 1 }; }\n",
    )?;
    f.write(
        root,
        "crates/core/src/inner.rs",
        "pub struct Widget;\nimpl Widget { pub fn render(&self) {} }\npub enum Msg { Draw(Widget) }\n",
    )?;
    f.write(
        root,
        "crates/core/src/special_mod.rs",
        "pub fn special_fn() {}\n",
    )?;
    f.write(
        root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ncore_lib = { path = \"../core\" }\n",
    )?;
    f.write(
        root,
        "crates/app/src/main.rs",
        "use core_lib::{PublicWidget, WidgetAlias, special::special_fn, log_event};\nuse core_lib::inner::*;\npub fn entry(w: WidgetAlias, p: PublicWidget) { w.render(); p.render(); special_fn(); log_event!(); let _ = Msg::Draw(w); }\n",
    )?;

    // TypeScript, TSX, JavaScript: re-export chains, aliases, wildcards, export default, inheritance
    f.write(
        root,
        "web/base.ts",
        "export class Animal { speak() {} }\nexport function util() {}\nexport default function DefaultHome() {}\n",
    )?;
    f.write(
        root,
        "web/reexport.ts",
        "export { Animal as BaseAnimal, util as u } from './base';\nexport * from './base';\nexport { default } from './base';\n",
    )?;
    f.write(
        root,
        "web/view.tsx",
        "import DefaultHome, * as all from './reexport';\nimport { BaseAnimal, u } from './reexport';\nexport class Dog extends BaseAnimal { bark() { this.speak(); } }\nexport function View() { DefaultHome(); u(); all.util(); const d = new Dog(); d.speak(); return <div/>; }\n",
    )?;
    f.write(
        root,
        "web/legacy.js",
        "import DefaultHome, { u } from './reexport';\nexport function runLegacy() { DefaultHome(); u(); }\n",
    )?;

    // Python
    f.write(
        root,
        "py/parent.py",
        "class Parent:\n    def greet(self):\n        return 1\n",
    )?;
    f.write(
        root,
        "py/child.py",
        "from parent import Parent as P\nclass Child(P):\n    def call(self):\n        return self.greet()\n",
    )?;

    // Go
    f.write(
        root,
        "go/lib/lib.go",
        "package lib\ntype Svc struct{}\nfunc (s Svc) Run() {}\nfunc Helper() {}\n",
    )?;
    f.write(
        root,
        "go/cmd/main.go",
        "package cmd\nimport \"go/lib\"\nfunc Exec() { lib.Helper(); var s lib.Svc; s.Run() }\n",
    )?;

    // Java & Kotlin
    f.write(
        root,
        "jvm/com/demo/Alpha.java",
        "package com.demo;\npublic class Alpha { public void ping() {} }\n",
    )?;
    f.write(
        root,
        "jvm/com/demo/Beta.java",
        "package com.demo;\nimport com.demo.*;\npublic class Beta extends Alpha { public void run() { this.ping(); } }\n",
    )?;
    f.write(
        root,
        "jvm/com/demo/Gamma.kt",
        "package com.demo\nclass Gamma : Alpha() { fun go() { ping() } }\n",
    )?;

    // C, C++, Objective-C
    f.write(root, "native/math.h", "int math_inc(int x);\n")?;
    f.write(
        root,
        "native/math.c",
        "#include \"math.h\"\nint math_inc(int x) { return x + 1; }\nint math_user() { return math_inc(4); }\n",
    )?;
    f.write(
        root,
        "native/engine.hpp",
        "namespace eng { class Core { public: void step(); }; }\n",
    )?;
    f.write(
        root,
        "native/engine.cpp",
        "#include \"engine.hpp\"\nnamespace eng { void Core::step() {} }\n",
    )?;
    f.write(
        root,
        "native/driver.cpp",
        "#include \"engine.hpp\"\nnamespace eng { void drive(Core c) { c.step(); } }\n",
    )?;
    f.write(
        root,
        "native/Obj.h",
        "@interface ObjBase : NSObject\n- (void)hello;\n@end\n@interface ObjSub : ObjBase\n@end\n",
    )?;
    f.write(
        root,
        "native/Obj.m",
        "#import \"Obj.h\"\n@implementation ObjBase\n- (void)hello {}\n@end\n@implementation ObjSub\n- (void)invoke { [self hello]; }\n@end\n",
    )?;

    // Swift
    f.write(
        root,
        "swift/Base.swift",
        "protocol Greetable { func wave() }\nclass SwParent { func baseFn() {} }\n",
    )?;
    f.write(
        root,
        "swift/Child.swift",
        "class SwChild: SwParent, Greetable { func wave() { self.baseFn() } }\n",
    )?;

    // Shell
    f.write(root, "sh/helpers.sh", "greet_sh() { echo hi; }\n")?;
    f.write(root, "sh/entry.sh", "source ./helpers.sh\ngreet_sh\n")?;

    // PowerShell
    f.write(root, "ps/Mod.psm1", "function Invoke-Demo { }\n")?;
    f.write(
        root,
        "ps/App.ps1",
        "Import-Module ./Mod.psm1\nInvoke-Demo\n",
    )?;

    // Zig
    f.write(
        root,
        "zig/lib.zig",
        "pub fn z_helper(a: i32) i32 { return a + 1; }\n",
    )?;
    f.write(
        root,
        "zig/app.zig",
        "const lib = @import(\"lib.zig\");\npub fn z_main() i32 { return lib.z_helper(2); }\n",
    )?;

    // SQL
    f.write(
        root,
        "db/ddl.sql",
        "CREATE TABLE orders (id INT PRIMARY KEY);\nCREATE VIEW open_orders AS SELECT id FROM orders;\n",
    )?;
    f.write(
        root,
        "db/queries.sql",
        "SELECT id FROM orders;\nSELECT id FROM open_orders;\n",
    )?;

    // RPC contracts (provider + consumer)
    f.write(
        root,
        "web/rpc_srv.ts",
        "app.get('/api/orders', function listOrders() { return []; });\n",
    )?;
    f.write(
        root,
        "web/rpc_cli.ts",
        "export async function fetchOrders() { return fetch('/api/orders'); }\n",
    )?;

    // Unrelated dummy files for forcing Eager (`dirty.len() == 17 > 16`)
    for i in 0..17 {
        f.write(root, &format!("dummy/d_{i:02}.sh"), &format!("# d{i}\n"))?;
    }
    Ok(())
}

#[test]
fn lazy_local_matches_eager_across_all_16_languages() -> R {
    let f_lazy = Fixture::new("all16-lazy")?;
    let f_eager = Fixture::new("all16-eager")?;
    populate_all_16_languages(&f_lazy, &f_lazy.repo)?;
    populate_all_16_languages(&f_eager, &f_eager.repo)?;

    let _ = f_lazy.sync("hub", &f_lazy.repo)?;
    let _ = f_eager.sync("hub", &f_eager.repo)?;

    // Apply identical single-file local edit (comment/whitespace line change keeps local=true)
    let edits = [
        ("crates/app/src/main.rs", "// tick\n"),
        ("web/view.tsx", "// tick\n"),
        ("web/legacy.js", "// tick\n"),
        ("web/rpc_cli.ts", "// tick\n"),
        ("py/child.py", "# tick\n"),
        ("go/cmd/main.go", "// tick\n"),
        ("jvm/com/demo/Beta.java", "// tick\n"),
        ("jvm/com/demo/Gamma.kt", "// tick\n"),
        ("native/math.c", "// tick\n"),
        ("native/driver.cpp", "// tick\n"),
        ("native/Obj.m", "// tick\n"),
        ("swift/Child.swift", "// tick\n"),
        ("sh/entry.sh", "# tick\n"),
        ("ps/App.ps1", "# tick\n"),
        ("zig/app.zig", "// tick\n"),
        ("db/queries.sql", "-- tick\n"),
    ];

    for (idx, (rel, suffix)) in edits.iter().enumerate() {
        let orig = fs::read_to_string(f_lazy.repo.join(rel))?;
        let next = format!("{orig}{suffix}");
        f_lazy.write(&f_lazy.repo, rel, &next)?;
        f_eager.write(&f_eager.repo, rel, &next)?;
        // Touch 17 dummy files on f_eager so dirty.len() == 18 > 16 => forces Eager Index::load!
        for i in 0..17 {
            let d = format!("dummy/d_{i:02}.sh");
            f_eager.write(&f_eager.repo, &d, &format!("# d{i} round {idx}\n"))?;
        }
        let db_lazy = f_lazy.sync("hub", &f_lazy.repo)?;
        let db_eager = f_eager.sync("hub", &f_eager.repo)?;
        let lazy_rows = dump_edges(&db_lazy, Some("dummy/*"))?;
        let eager_rows = dump_edges(&db_eager, Some("dummy/*"))?;
        assert_eq_edges(rel, &eager_rows, &lazy_rows);
    }

    // Compare against a completely fresh full Eager sync too.
    let db_full = f_lazy.sync("hub-fresh", &f_lazy.repo)?;
    let db_lazy_final = f_lazy.sync("hub", &f_lazy.repo)?;
    assert_eq_edges(
        "final-vs-full",
        &dump_edges(&db_full, Some("dummy/*"))?,
        &dump_edges(&db_lazy_final, Some("dummy/*"))?,
    );
    Ok(())
}

#[test]
fn lazy_local_matches_eager_on_linked_worktree_overlay_and_tombstone() -> R {
    let f_lazy = Fixture::new("wt-lazy")?;
    let f_eager = Fixture::new("wt-eager")?;
    for f in [&f_lazy, &f_eager] {
        populate_all_16_languages(f, &f.repo)?;
        f.init_commit()?;
        f.add_worktree()?;
        let _ = f.sync("hub", &f.repo)?;
        // Tombstone an unused file in overlay
        fs::remove_file(f.wt.join("sh/helpers.sh"))?;
        let _ = f.sync("hub", &f.wt)?;
    }

    // Apply a small local edit in the linked worktree (<=16 dirty => Lazy)
    // vs same edit + 17 dummy files in f_eager (dirty.len() == 18 => Eager).
    let targets = [
        ("web/view.tsx", "\n// wt-edit\n"),
        ("crates/app/src/main.rs", "\n// wt-edit\n"),
        ("native/Obj.m", "\n// wt-edit\n"),
        ("jvm/com/demo/Beta.java", "\n// wt-edit\n"),
        ("py/child.py", "\n# wt-edit\n"),
    ];
    for (idx, (rel, suffix)) in targets.iter().enumerate() {
        let orig = fs::read_to_string(f_lazy.wt.join(rel))?;
        let next = format!("{orig}{suffix}");
        f_lazy.write(&f_lazy.wt, rel, &next)?;
        f_eager.write(&f_eager.wt, rel, &next)?;
        for i in 0..17 {
            let d = format!("dummy/d_{i:02}.sh");
            f_eager.write(&f_eager.wt, &d, &format!("# d{i} wt {idx}\n"))?;
        }
        let t0 = Instant::now();
        let db_lazy = f_lazy.sync("hub", &f_lazy.wt)?;
        let lazy_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let db_eager = f_eager.sync("hub", &f_eager.wt)?;
        let lazy_rows = dump_edges(&db_lazy, Some("dummy/*"))?;
        let eager_rows = dump_edges(&db_eager, Some("dummy/*"))?;
        assert_eq_edges(&format!("wt:{rel}"), &eager_rows, &lazy_rows);
        eprintln!(
            "[wt:{rel}] PASS edges={} sync_lazy={lazy_ms:.2}ms",
            lazy_rows.len()
        );
    }
    Ok(())
}
