#![cfg(all(feature = "lang-systems", feature = "lang-apple", feature = "lang-jvm"))]
//! Multi-file resolution against an isolated, real SQLite graph.
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
use t3_core::VerifiedProjectIdentity;
use t3_rustgraph::{CodeGraph, Language, SyncReport};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Temp {
    fn new() -> Result<Self> {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "rg-ext-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path)?;
        fs::create_dir(path.join("repo"))?;
        Ok(Self(path))
    }
    fn root(&self) -> PathBuf {
        self.0.join("repo")
    }
    fn sync(&self) -> Result<(CodeGraph, SyncReport)> {
        self.at(&self.root())
    }
    fn at(&self, path: &Path) -> Result<(CodeGraph, SyncReport)> {
        Ok(CodeGraph::open_or_sync(
            &self.0.join("hub"),
            &VerifiedProjectIdentity::bind(path)?,
        )?)
    }
    fn git(&self, args: &[&str]) -> Result {
        let output = Command::new("git")
            .current_dir(self.root())
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()?;
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }
}
fn read_db(g: &CodeGraph) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        g.db_path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}
fn graph(files: &[(&str, &str)], check: impl FnOnce(&Connection, &CodeGraph) -> Result) -> Result {
    let tmp = Temp::new()?;
    let root = tmp.root();
    for (p, s) in files {
        let f = root.join(p);
        fs::create_dir_all(f.parent().ok_or("parent")?)?;
        fs::write(f, s)?;
    }
    let (g, _) = tmp.sync()?;
    let db = read_db(&g)?;
    check(&db, &g)
}
fn edge(db: &Connection, src: &str, kind: &str, dst: &str, path: &str) -> Result {
    let n:i64=db.query_row("SELECT count(*) FROM cg_edges e LEFT JOIN cg_symbols a ON a.id=e.src_symbol_id LEFT JOIN cg_symbols b ON b.id=e.dst_symbol_id WHERE coalesce(a.qualified_name,e.src_rel_path)=?1 AND e.edge_kind=?2 AND (?2='imports' OR b.qualified_name=?3) AND e.dst_rel_path=?4",[src,kind,dst,path],|r|r.get(0))?;
    assert!(n > 0, "missing {src} {kind} {dst} in {path}");
    Ok(())
}
#[test]
fn shell_source() -> Result {
    graph(
        &[
            (
                "app/main.sh",
                "source ../lib.bash\nrun() { build; echo hi; }\nrun\n",
            ),
            ("lib.bash", "function build() { true; }"),
            ("other.zsh", "build() { :; }"),
        ],
        |d, _| {
            edge(d, "app/main.sh", "imports", "", "lib.bash")?;
            edge(d, "run", "calls", "build", "lib.bash")
        },
    )
}
#[test]
fn swift_protocol() -> Result {
    graph(
        &[
            (
                "Kit.swift",
                "protocol Runnable { func run() }\nclass Base { func ping() {} }",
            ),
            (
                "Main.swift",
                "import Kit\nclass Child: Base, Runnable { func run() { self.ping() } }\nextension Child { func again() { self.run() } }",
            ),
        ],
        |d, _| {
            edge(d, "Main.swift", "imports", "", "Kit.swift")?;
            edge(d, "Child", "extends", "Base", "Kit.swift")?;
            edge(d, "Child", "implements", "Runnable", "Kit.swift")?;
            edge(d, "Child::run", "calls", "Base::ping", "Kit.swift")?;
            edge(d, "Child::again", "calls", "Child::run", "Main.swift")
        },
    )
}
#[test]
fn c_header() -> Result {
    graph(
        &[
            ("include/lib.h", "int compute(void);"),
            ("src/lib.c", "int compute(void){return 1;}"),
            (
                "src/main.c",
                "#include <stdio.h>\n#include \"lib.h\"\nint run(void){return compute();}",
            ),
            ("other.c", "int compute(void){return 0;}"),
        ],
        |d, _| {
            edge(d, "src/main.c", "imports", "", "include/lib.h")?;
            edge(d, "run", "calls", "compute", "src/lib.c")
        },
    )
}
#[test]
fn cpp_members() -> Result {
    graph(
        &[
            (
                "foo.hpp",
                "class Base {}; class Foo: public Base { public: void bar(); };\nnamespace ns { inline void help() {} }",
            ),
            (
                "foo.cpp",
                "#include \"foo.hpp\"\nvoid Foo::bar(){ ns::help(); }\nvoid run(Foo* p){ p->bar(); }",
            ),
        ],
        |d, _| {
            edge(d, "Foo", "extends", "Base", "foo.hpp")?;
            edge(d, "Foo::bar", "calls", "ns::help", "foo.hpp")?;
            edge(d, "run", "calls", "Foo::bar", "foo.cpp")
        },
    )
}
#[test]
fn powershell_dot_source() -> Result {
    graph(
        &[
            (
                "main.ps1",
                r#". "$PSScriptRoot/helper.ps1"
function Invoke-Run { Invoke-Build; [Tool]::Ping() }"#,
            ),
            (
                "helper.ps1",
                "function Invoke-Build { Write-Host ok }\nclass Tool { static [void] Ping() {} }",
            ),
        ],
        |d, _| {
            edge(d, "main.ps1", "imports", "", "helper.ps1")?;
            edge(d, "Invoke-Run", "calls", "Invoke-Build", "helper.ps1")?;
            edge(d, "Invoke-Run", "calls", "Tool::Ping", "helper.ps1")
        },
    )
}
#[test]
fn java_to_kotlin() -> Result {
    graph(
        &[
            (
                "src/p/Tool.kt",
                "package p\nopen class Tool { fun ping() {} }\ninterface Job {}",
            ),
            (
                "Main.java",
                "import p.Tool; import p.Job; class Main extends Tool implements Job { void run(){ Tool t=new Tool(); t.ping(); } }",
            ),
        ],
        |d, _| {
            edge(d, "Main.java", "imports", "", "src/p/Tool.kt")?;
            edge(d, "Main", "extends", "Tool", "src/p/Tool.kt")?;
            edge(d, "Main", "implements", "Job", "src/p/Tool.kt")?;
            edge(d, "Main::run", "type_ref", "Tool", "src/p/Tool.kt")?;
            edge(d, "Main::run", "calls", "Tool::ping", "src/p/Tool.kt")
        },
    )
}
#[test]
fn kotlin_alias() -> Result {
    graph(
        &[
            (
                "p/Tool.java",
                "package p; public class Tool { public void ping(){} }",
            ),
            (
                "other/Tool.java",
                "package other; class Tool {void ping(){}}",
            ),
            (
                "app.kt",
                "import p.Tool as T\nclass App: T() { fun run() { val x = T(); x.ping() } }",
            ),
        ],
        |d, _| {
            edge(d, "app.kt", "imports", "", "p/Tool.java")?;
            edge(d, "App", "extends", "Tool", "p/Tool.java")?;
            edge(d, "App::run", "calls", "Tool::ping", "p/Tool.java")
        },
    )
}
#[test]
fn objc_message() -> Result {
    graph(
        &[
            ("Tool.h", "@interface Tool\n- (void)ping;\n@end"),
            (
                "Tool.m",
                "#import \"Tool.h\"\n@implementation Tool\n- (void)ping {}\n@end",
            ),
            (
                "App.mm",
                "#import \"Tool.h\"\n@interface App : Tool\n@end\n@implementation App\n- (void)run { Tool *obj; [obj ping]; }\n@end",
            ),
        ],
        |d, _| {
            edge(d, "App.mm", "imports", "", "Tool.h")?;
            edge(d, "App", "extends", "Tool", "Tool.m")?;
            edge(d, "App::run", "calls", "Tool::ping", "Tool.m")
        },
    )
}
#[test]
fn zig_module() -> Result {
    graph(
        &[
            (
                "lib.zig",
                "pub const S = struct { pub fn ping() void {} };\npub fn build() void { S.ping(); }",
            ),
            (
                "main.zig",
                "const foo = @import(\"./lib.zig\");\npub fn run() void { foo.build(); }",
            ),
            ("other.zig", "pub fn build() void {}"),
        ],
        |d, _| {
            edge(d, "main.zig", "imports", "", "lib.zig")?;
            edge(d, "run", "calls", "build", "lib.zig")?;
            edge(d, "build", "calls", "S::ping", "lib.zig")
        },
    )
}
#[test]
fn mixed_families() -> Result {
    graph(
        &[
            ("a.rs", "fn parse(){} fn run(){parse();}"),
            ("a.ts", "function parse(){} function run(){parse()}"),
            ("a.js", "function parse(){} function run(){parse()}"),
            ("a.py", "def parse(): pass\ndef run(): parse()"),
            ("a.go", "package a\nfunc parse(){}\nfunc run(){parse()}"),
            ("a.sql", "CREATE TABLE parse(id INT);"),
            ("a.sh", "parse() { true; }\nrun() { parse; }"),
            ("a.swift", "func parse() {}\nfunc run(){ parse() }"),
            ("a.c", "void parse(){} void run(){parse();}"),
            ("a.cpp", "void parse(){} void run(){parse();}"),
            ("a.ps1", "function parse {}\nfunction run { parse }"),
            ("a.java", "class A { void parse(){} void run(){parse();} }"),
            ("a.kt", "fun parse() {}\nfun run(){ parse() }"),
            ("a.m", "void parse(){} void run(){parse();}"),
            (
                "a.zig",
                "fn parse() void {}\nfn run() void { parse(); }\nfn fetchReportData() void {}",
            ),
        ],
        |d, g| {
            assert_eq!(g.status()?.languages.len(), 15);
            assert!(
                g.search("report", None, None, 10)?
                    .iter()
                    .any(|s| s.name == "fetchReportData")
            );
            let n:i64=d.query_row("SELECT count(distinct src_rel_path) FROM cg_edges WHERE edge_kind='calls' AND dst_rel_path=src_rel_path AND dst_name LIKE '%parse'",[],|r|r.get(0))?;
            assert_eq!(n, 14);
            assert!(!g.project_skeleton(20, 100)?.hub_symbols.is_empty());
            Ok(())
        },
    )
}
#[test]
fn language_aliases() {
    for (ext, alias, stored) in [
        ("zsh", "bash", "shell"),
        ("swift", "swift", "swift"),
        ("h", "c", "c"),
        ("hxx", "c++", "cpp"),
        ("psd1", "pwsh", "powershell"),
        ("java", "java", "java"),
        ("kts", "kt", "kotlin"),
        ("mm", "objective-c", "objc"),
        ("zig", "zig", "zig"),
    ] {
        assert_eq!(
            Language::from_extension(ext).map(Language::as_str),
            Some(stored)
        );
        assert_eq!(Language::parse(alias), Language::from_extension(ext));
    }
}

#[test]
fn static_import_and_super() -> Result {
    graph(
        &[
            (
                "p/Base.java",
                "package p; public class Base { public static void build(){} public void ping(){} }",
            ),
            (
                "p/Other.java",
                "package p; class Other {static void build(){}}",
            ),
            (
                "App.java",
                "import p.Base; import static p.Base.build; class App extends Base {void run(){build();super.ping();this.more();} void more(){} }",
            ),
        ],
        |d, _| {
            edge(d, "App::run", "calls", "Base::build", "p/Base.java")?;
            edge(d, "App::run", "calls", "Base::ping", "p/Base.java")?;
            edge(d, "App::run", "calls", "App::more", "App.java")
        },
    )
}
#[test]
fn objc_protocol_selector() -> Result {
    graph(
        &[
            (
                "Api.m",
                "@protocol Job\n- (void)work:(int)x with:(int)y;\n@end\n@interface Api : NSObject <Job>\n@end\n@implementation Api\n- (void)work:(int)x with:(int)y {}\n@end",
            ),
            ("Use.mm", "void run(Api *a){ [a work:1 with:2]; }"),
        ],
        |d, _| {
            edge(d, "Api", "implements", "Job", "Api.m")?;
            edge(d, "run", "calls", "Api::work:with:", "Api.m")
        },
    )
}
#[test]
fn swift_module_and_protocol_only() -> Result {
    graph(
        &[
            (
                "Sources/Kit/Worker.swift",
                "public protocol Job { func work() }\npublic struct Tool { func ping() {} }",
            ),
            (
                "Sources/App/Main.swift",
                "import Kit\nclass App: Job { func work() { let t = Tool(); t.ping() } }",
            ),
        ],
        |d, _| {
            edge(
                d,
                "Sources/App/Main.swift",
                "imports",
                "",
                "Sources/Kit/Worker.swift",
            )?;
            edge(d, "App", "implements", "Job", "Sources/Kit/Worker.swift")?;
            edge(
                d,
                "App::work",
                "calls",
                "Tool::ping",
                "Sources/Kit/Worker.swift",
            )
        },
    )
}
#[test]
fn unresolved_isolation_and_sql() -> Result {
    graph(
        &[
            ("schema.sql", "CREATE TABLE jobs(id INTEGER);"),
            ("run.sh", "run() { parse; echo 'SELECT * FROM jobs'; }"),
            ("a.zig", "pub fn parse() void {}"),
            ("b.swift", "func scan(){ let sql = \"SELECT * FROM jobs\" }"),
            (
                "f.java",
                "class F {String s = \"words SELECT x FROM ghost\";}",
            ),
        ],
        |d, g| {
            let hits = g.search("parse", Some("zig"), None, 1)?;
            let target = hits.first().ok_or("zig parse")?;
            assert_eq!(target.caller_count, 0);
            assert!(g.callers(&target.id, 1, 10)?.is_empty());
            edge(d, "run", "sql_table", "jobs", "schema.sql")?;
            edge(d, "scan", "sql_table", "jobs", "schema.sql")?;
            let n:i64=d.query_row("SELECT count(*) FROM cg_edges WHERE dst_name IN ('ghost','echo') OR (src_rel_path='run.sh' AND edge_kind='calls' AND dst_symbol_id IS NOT NULL)",[],|r|r.get(0))?;
            assert_eq!(n, 0);
            Ok(())
        },
    )
}
#[test]
fn zig_type_and_power_module() -> Result {
    graph(
        &[
            (
                "a.zig",
                "const Box = struct { pub fn open(self: Box) void { self.close(); } fn close() void {} };\nfn run(b: Box) void { b.open(); }",
            ),
            ("foo.psm1", "function Invoke-Job {}"),
            ("app.ps1", "Import-Module ./foo.psm1\nInvoke-Job"),
        ],
        |d, _| {
            edge(d, "app.ps1", "imports", "", "foo.psm1")?;
            edge(d, "app.ps1", "calls", "Invoke-Job", "foo.psm1")?;
            edge(d, "run", "type_ref", "Box", "a.zig")?;
            edge(d, "run", "calls", "Box::open", "a.zig")?;
            edge(d, "Box::open", "calls", "Box::close", "a.zig")
        },
    )
}

#[test]
fn shared_header_and_typed_receivers() -> Result {
    graph(
        &[
            ("widget.h", "class Widget { public: void ping(); };"),
            (
                "widget.cpp",
                "#include \"widget.h\"\nvoid Widget::ping() {}",
            ),
            (
                "app.cpp",
                "#include \"widget.h\"\nvoid run(){ auto p = new Widget(); p->ping(); }",
            ),
            (
                "api.h",
                "typedef struct Point {int x;} Point; enum Color {RED};",
            ),
            (
                "api.c",
                "#include \"api.h\"\nint value(Point p){return p.x;}",
            ),
        ],
        |d, _| {
            edge(d, "run", "type_ref", "Widget", "widget.h")?;
            edge(d, "run", "calls", "Widget::ping", "widget.cpp")?;
            edge(d, "value", "type_ref", "Point", "api.h")
        },
    )
}
#[test]
fn kotlin_interface_and_swift_extension() -> Result {
    graph(
        &[
            ("p/Job.kt", "package p\ninterface Job { fun go() }"),
            (
                "App.kt",
                "import p.Job\nobject App: Job { override fun go() {} }",
            ),
            (
                "Data.swift",
                "struct Data { init() {} }\nextension Data { func fetch() {} }",
            ),
            ("View.swift", "func render(d: Data){ d.fetch() }"),
        ],
        |d, _| {
            edge(d, "App", "implements", "Job", "p/Job.kt")?;
            edge(d, "render", "calls", "Data::fetch", "Data.swift")?;
            edge(d, "render", "type_ref", "Data", "Data.swift")
        },
    )
}

// (definition file, consumer file, definition, consumer). Unique suffixes
// detect accidental resolution to another language even within one family.
const LIVE: [(&str, &str, &str, &str); 15] = [
    (
        "lib.rs",
        "main.rs",
        "pub fn TARGET() {}",
        "fn CALLER(){ TARGET(); }",
    ),
    (
        "lib.ts",
        "app.ts",
        "export function TARGET() {}",
        "import { TARGET } from './lib';\nexport function CALLER(){ TARGET(); }",
    ),
    (
        "lib.js",
        "app.js",
        "export function TARGET() {}",
        "import { TARGET } from './lib.js';\nfunction CALLER(){ TARGET(); }",
    ),
    (
        "lib.py",
        "app.py",
        "def TARGET(): pass",
        "from lib import TARGET\ndef CALLER(): TARGET()",
    ),
    (
        "lib.go",
        "app.go",
        "package main\nfunc TARGET() {}",
        "package main\nfunc CALLER(){ TARGET() }",
    ),
    (
        "lib.sql",
        "app.sql",
        "CREATE TABLE TARGET(id INT);",
        "CREATE VIEW CALLER AS SELECT * FROM TARGET;",
    ),
    (
        "lib.sh",
        "app.sh",
        "TARGET() { true; }",
        "source ./lib.sh\nCALLER() { TARGET; }",
    ),
    (
        "Lib.swift",
        "app.swift",
        "func TARGET() {}",
        "import Lib\nfunc CALLER(){ TARGET() }",
    ),
    (
        "lib.h",
        "app.c",
        "int TARGET(void);",
        "#include \"lib.h\"\nint CALLER(void){ return TARGET(); }",
    ),
    (
        "lib.hpp",
        "app.cpp",
        "class Box { public: void TARGET(); };",
        "#include \"lib.hpp\"\nvoid CALLER(Box *b){ b->TARGET(); }",
    ),
    (
        "lib.ps1",
        "app.ps1",
        "function TARGET {}",
        " . ./lib.ps1\nfunction CALLER { TARGET }",
    ),
    (
        "Tool.java",
        "use.kt",
        "class Tool { static void TARGET() {} }",
        "import Tool\nfun CALLER() { Tool.TARGET() }",
    ),
    (
        "lib.kt",
        "app.kt",
        "fun TARGET() {}",
        "fun CALLER() { TARGET() }",
    ),
    (
        "lib.m",
        "app.mm",
        "void TARGET(void) {}",
        "void CALLER(void){ TARGET(); }",
    ),
    (
        "lib.zig",
        "app.zig",
        "pub fn TARGET() void {}",
        "const lib = @import(\"lib.zig\");\nfn CALLER() void { lib.TARGET(); }",
    ),
];
fn symbol(g: &CodeGraph, name: &str) -> Result<String> {
    Ok(g.search(name, None, None, 20)?
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("missing {name}"))?
        .id)
}
fn absent(g: &CodeGraph, name: &str) -> Result {
    assert!(
        !g.search(name, None, None, 50)?
            .iter()
            .any(|s| s.name == name),
        "stale {name}"
    );
    Ok(())
}
fn linked(g: &CodeGraph, caller: &str, target: &str, path: &str) -> Result {
    let src = symbol(g, caller)?;
    let dst = symbol(g, target)?;
    let matches = |e: &t3_rustgraph::EdgeHit| {
        e.src_symbol_id == src
            && e.dst_symbol_id.as_deref() == Some(&dst)
            && matches!(e.edge_kind.as_str(), "calls" | "sql_table")
    };
    assert!(
        g.callees(&src, 1, 30)?.iter().any(matches),
        "callees {caller} -> {target}"
    );
    assert!(
        g.callers(&dst, 1, 30)?.iter().any(matches),
        "callers {target} <- {caller}"
    );
    assert!(
        g.impact(&dst, 1)?.affected_files.iter().any(|p| p == path),
        "impact {target}"
    );
    Ok(())
}
fn write_live(root: &Path, version: &str) -> Result {
    for (i, (lib, app, def, call)) in LIVE.iter().enumerate() {
        let target = format!("{version}Target{i}");
        let caller = format!("{version}Caller{i}");
        fs::write(root.join(lib), def.replace("TARGET", &target))?;
        let mut body = call.replace("TARGET", &target).replace("CALLER", &caller);
        if version == "fresh" {
            // Each template ends with its caller on a separate line.
            let extra = body
                .lines()
                .next_back()
                .ok_or("missing caller")?
                .replace(&caller, &format!("extraEntry{i}"));
            body.push('\n');
            body.push_str(&extra);
        }
        fs::write(root.join(app), body)?;
    }
    Ok(())
}

#[test]
fn adv_ext_all_15_languages_live_arbitrary_edits_and_noop() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    write_live(&root, "legacy")?;
    let (g, r) = t.sync()?;
    assert_eq!(r.indexed_files, 30);
    assert_eq!(g.status()?.languages.len(), 15);
    for (i, (_, app, _, _)) in LIVE.iter().enumerate() {
        linked(
            &g,
            &format!("legacyCaller{i}"),
            &format!("legacyTarget{i}"),
            app,
        )?;
    }
    drop(g);
    write_live(&root, "fresh")?;
    let (g, r) = t.sync()?;
    assert_eq!((r.indexed_files, r.deleted_files), (30, 0));
    let db = read_db(&g)?;
    let stale: i64 = db.query_row(
        "SELECT (SELECT count(*) FROM cg_symbols WHERE name LIKE 'legacy%') +
 (SELECT count(*) FROM cg_edges WHERE dst_name LIKE '%legacy%') +
 (SELECT count(*) FROM cg_edges e WHERE edge_kind IN ('calls','sql_table')
  AND (NOT EXISTS(SELECT 1 FROM cg_symbols WHERE id=e.src_symbol_id)
    OR NOT EXISTS(SELECT 1 FROM cg_symbols WHERE id=e.dst_symbol_id))) +
 (SELECT count(*) FROM cg_symbols_fts_tokens WHERE cg_symbols_fts_tokens MATCH 'legacy') +
 (SELECT count(*) FROM cg_symbols_fts WHERE name LIKE 'legacy%')",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(stale, 0);
    let hubs = g.project_skeleton(20, 100)?.hub_symbols;
    let tokens = g.search("fresh target", None, None, 50)?;
    for (i, (_, app, _, _)) in LIVE.iter().enumerate() {
        let target = format!("freshTarget{i}");
        linked(&g, &format!("freshCaller{i}"), &target, app)?;
        linked(&g, &format!("extraEntry{i}"), &target, app)?;
        assert!(tokens.iter().any(|h| h.name == target), "FTS {target}");
        assert!(
            hubs.iter().any(|s| s.contains(&format!("{target} ("))),
            "rank {target}"
        );
    }
    drop(db);
    drop(g);
    for i in [6, 9, 14] {
        fs::remove_file(root.join(LIVE[i].0))?;
    }
    fs::write(root.join("new.swift"), "func addedSwift() {}")?;
    fs::write(root.join("new.zig"), "pub fn addedZig() void {}")?;
    let (g, r) = t.sync()?;
    assert_eq!((r.indexed_files, r.deleted_files), (2, 3));
    for i in [6, 9, 14] {
        absent(&g, &format!("freshTarget{i}"))?;
        let caller = symbol(&g, &format!("freshCaller{i}"))?;
        assert!(
            g.callees(&caller, 1, 20)?
                .iter()
                .any(|e| e.edge_kind == "calls"
                    && e.dst_symbol_id.is_none()
                    && e.dst_rel_path.is_none())
        );
    }
    symbol(&g, "addedSwift")?;
    symbol(&g, "addedZig")?;
    let path = g.db_path().to_owned();
    drop(g);
    let bytes = fs::read(&path)?;
    let mtime = fs::metadata(&path)?.modified()?;
    let (g, r) = t.sync()?;
    assert_eq!((r.indexed_files, r.deleted_files), (0, 0));
    drop(g);
    assert!(fs::read(&path)? == bytes);
    assert_eq!(fs::metadata(&path)?.modified()?, mtime);
    for ext in ["sqlite-wal", "sqlite-shm", "sqlite-journal"] {
        assert!(!path.with_extension(ext).exists());
    }
    Ok(())
}

#[test]
fn adv_ext_header_and_import_ripple_invalidation() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    let cases = [8, 9, 6, 10, 14, 11];
    for i in cases {
        let (lib, app, def, call) = LIVE[i];
        fs::write(root.join(lib), def.replace("TARGET", &format!("serve{i}")))?;
        fs::write(
            root.join(app),
            call.replace("TARGET", &format!("serve{i}"))
                .replace("CALLER", &format!("invoke{i}")),
        )?;
    }
    let (g, _) = t.sync()?;
    for i in cases {
        linked(&g, &format!("invoke{i}"), &format!("serve{i}"), LIVE[i].1)?;
    }
    drop(g);
    for verb in ["renamed", "serve"] {
        for i in cases {
            let (lib, _, def, _) = LIVE[i];
            fs::write(
                root.join(lib),
                format!("\n{}", def.replace("TARGET", &format!("{verb}{i}"))),
            )?;
        }
        let (g, r) = t.sync()?;
        assert_eq!((r.indexed_files, r.deleted_files), (cases.len(), 0));
        for i in cases {
            let app = LIVE[i].1;
            let caller = format!("invoke{i}");
            let target = format!("serve{i}");
            let renamed = format!("renamed{i}");
            if verb == "serve" {
                absent(&g, &renamed)?;
                linked(&g, &caller, &target, app)?;
            } else {
                absent(&g, &target)?;
                let id = symbol(&g, &renamed)?;
                assert!(!g.callers(&id, 1, 30)?.iter().any(|e| e.src_rel_path == app));
                assert!(!g.impact(&id, 1)?.affected_files.iter().any(|f| f == app));
                let calls = g.callees(&symbol(&g, &caller)?, 1, 30)?;
                assert!(
                    calls.iter().any(|e| e.edge_kind == "calls"
                        && e.dst_name.ends_with(&target)
                        && e.dst_symbol_id.is_none()
                        && e.dst_rel_path.is_none()),
                    "{app}: {calls:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn adv_ext_git_same_second_edit_and_worktree_overlay() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    let write = |prefix: &str, stamp: std::time::SystemTime| -> Result {
        for (i, (lib, _, def, _)) in LIVE.iter().enumerate().skip(6) {
            let file = root.join(if *lib == "lib.hpp" { "lib.cpp" } else { lib });
            fs::write(&file, def.replace("TARGET", &format!("{prefix}Api{i}")))?;
            fs::File::options()
                .write(true)
                .open(file)?
                .set_modified(stamp)?;
        }
        Ok(())
    };
    let stamp = std::time::SystemTime::now();
    write("alpha", stamp)?;
    t.git(&["init", "-q"])?;
    t.git(&["add", "-A"])?;
    t.git(&["commit", "-qm", "base"])?;
    t.sync()?;
    let dirty_stamp = stamp + std::time::Duration::from_secs(1);
    for (old, new) in [("alpha", "bravo"), ("bravo", "delta")] {
        write(new, dirty_stamp)?;
        let (g, r) = t.sync()?;
        assert_eq!(r.indexed_files, 9);
        let count: i64 = read_db(&g)?.query_row(
            "SELECT json_array_length(value,'$[1]') FROM cg_meta WHERE key='git_dirty_paths'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(count, 9);
        for i in 6..15 {
            absent(&g, &format!("{old}Api{i}"))?;
            symbol(&g, &format!("{new}Api{i}"))?;
        }
    }
    t.git(&["commit", "-qam", "updated"])?;
    t.sync()?;
    let wt = t.0.join("linked");
    t.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "topic",
        &wt.to_string_lossy(),
    ])?;
    fs::write(wt.join("Lib.swift"), "func branchSwift() {}")?;
    fs::remove_file(wt.join("lib.sh"))?;
    fs::write(wt.join("branch.zig"), "pub fn branchZig() void {}")?;
    let (overlay, r) = t.at(&wt)?;
    assert!(r.is_worktree_overlay);
    assert_eq!((r.indexed_files, r.deleted_files), (2, 1));
    let base = t.sync()?.0;
    for name in ["branchSwift", "branchZig"] {
        symbol(&overlay, name)?;
        absent(&base, name)?;
    }
    for name in ["deltaApi6", "deltaApi7"] {
        absent(&overlay, name)?;
        symbol(&base, name)?;
    }
    symbol(&overlay, "deltaApi14")?;
    Ok(())
}

#[test]
fn adv_ext_malformed_hostile_inputs_all_9_new_languages() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    for (i, (lib, _, def, _)) in LIVE.iter().enumerate().skip(6) {
        let valid = def.replace("TARGET", &format!("healthyApi{i}"));
        fs::write(root.join(lib), &valid)?;
        fs::write(root.join(format!("binary-{lib}")), [0xff, 0x00, 0x80])?;
        let nested = if *lib == "lib.h" {
            format!(
                "int deep(void){{return {}0{};}}",
                "(".repeat(512),
                ")".repeat(512)
            )
        } else {
            String::new()
        };
        fs::write(
            root.join(format!("broken-{lib}")),
            format!(
                "{valid}\n{nested}\n{} {{ \"unterminated /*",
                "(".repeat(512)
            ),
        )?;
        fs::write(
            root.join(format!("huge-{lib}")),
            format!("{valid}{}", " ".repeat(600 * 1024)),
        )?;
        let outside = t.0.join(lib);
        fs::write(&outside, def.replace("TARGET", "escapedSecret"))?;
        std::os::unix::fs::symlink(outside, root.join(format!("escape-{lib}")))?;
    }
    let (g, r) = t.sync()?;
    assert_eq!(r.indexed_files, 18);
    let db = read_db(&g)?;
    let bad:i64=db.query_row("SELECT count(*) FROM cg_files WHERE rel_path GLOB 'escape-*' OR rel_path GLOB 'binary-*' OR rel_path GLOB 'huge-*'",[],|r|r.get(0))?;
    assert_eq!(bad, 0);
    absent(&g, "escapedSecret")?;
    for (i, (lib, _, _, _)) in LIVE.iter().enumerate().skip(6) {
        let name = format!("healthyApi{i}");
        assert!(
            g.search(&name, None, None, 10)?
                .iter()
                .any(|h| h.rel_path == *lib && h.name == name),
            "{lib}"
        );
    }
    Ok(())
}

#[test]
fn r1_prototype_definition_flip() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("include"))?;
    fs::write(root.join("include/lib.h"), "int compute(void);")?;
    fs::write(
        root.join("src/main.c"),
        "#include \"lib.h\"\nint run(void){return compute();}",
    )?;
    fs::write(root.join("other.c"), "int compute(void){return 0;}")?;
    for (body, path) in [
        (";", "other.c"),
        ("{return 1;}", "src/lib.c"),
        (";", "other.c"),
    ] {
        fs::write(root.join("src/lib.c"), format!("int compute(void){body}"))?;
        let (g, _) = t.sync()?;
        edge(&read_db(&g)?, "run", "calls", "compute", path)?;
        for hit in g
            .search("compute", None, None, 10)?
            .iter()
            .filter(|s| s.name == "compute")
        {
            let active = hit.rel_path == path;
            assert_eq!(
                g.callers(&hit.id, 1, 10)?
                    .iter()
                    .any(|e| e.src_name == "run"),
                active
            );
            assert_eq!(
                g.impact(&hit.id, 1)?
                    .affected_files
                    .iter()
                    .any(|p| p == "src/main.c"),
                active
            );
        }
    }
    Ok(())
}
#[test]
fn r1_swift_modified_extensions() -> Result {
    graph(
        &[
            (
                "Types.swift",
                "public struct Data { public init() {} }\nopen class Base { public func ping() {} }\npublic protocol Job {}\npublic extension Data { func fetch() {} }",
            ),
            (
                "Extra.swift",
                "@MainActor extension Base { func extra() {} }\ninternal extension Job {}",
            ),
            (
                "View.swift",
                "import Extra\nfunc render(d: Data){ d.fetch() }\nclass View: Base, Job { func run(){ self.ping() } }",
            ),
        ],
        |d, _| {
            edge(d, "render", "type_ref", "Data", "Types.swift")?;
            edge(d, "View", "extends", "Base", "Types.swift")?;
            edge(d, "View", "implements", "Job", "Types.swift")?;
            edge(d, "View::run", "calls", "Base::ping", "Types.swift")
        },
    )
}
#[test]
fn r1_objc_inheritance() -> Result {
    graph(
        &[
            ("Tool.h", "@interface Tool\n- (void)ping;\n@end"),
            (
                "Tool.m",
                "#import \"Tool.h\"\n@implementation Tool\n- (void)ping {}\n@end",
            ),
            ("App.h", "#import \"Tool.h\"\n@interface App : Tool\n@end"),
            (
                "App.m",
                "#import \"App.h\"\n@implementation App\n- (void)run { [self ping]; }\n- (void)viaLocal { App *a; [a ping]; }\n- (void)viaSuper { [super ping]; }\n@end",
            ),
            (
                "Other.mm",
                "@interface Other : Tool\n@end\n@implementation Other\n- (void)ping {}\n- (void)overrideCall { [super ping]; }\n@end",
            ),
        ],
        |d, _| {
            for src in [
                "App::run",
                "App::viaLocal",
                "App::viaSuper",
                "Other::overrideCall",
            ] {
                edge(d, src, "calls", "Tool::ping", "Tool.m")?;
            }
            Ok(())
        },
    )
}
fn suffix_conflict(add: bool) -> Result {
    let t = Temp::new()?;
    let root = t.root();
    let libs = [
        ("util.h", "int foo(void);"),
        (
            "src/p/Tool.java",
            "package p; public class Tool { public static void work(){} }",
        ),
        ("Kit.swift", "func swiftWork() {}"),
        ("Job.psm1", "function Invoke-Job {}"),
    ];
    let write = |dir: &str| -> Result {
        fs::create_dir_all(root.join(dir).join("src/p"))?;
        for (file, body) in libs {
            fs::write(root.join(dir).join(file), body)?;
        }
        Ok(())
    };
    write("a")?;
    if !add {
        write("b")?;
    }
    fs::write(root.join("a/util.c"), "int foo(void){return 1;}")?;
    fs::write(root.join("other.c"), "int foo(void){return 2;}")?;
    fs::create_dir(root.join("client"))?;
    for (file, body) in [
        ("app.c", "#include \"util.h\"\nint run(void){return foo();}"),
        (
            "App.java",
            "import p.Tool; class App {void run(){Tool.work();}}",
        ),
        ("View.swift", "import Kit\nfunc render(){swiftWork()}"),
        (
            "app.ps1",
            "Import-Module Job\nfunction Start-App { Invoke-Job }",
        ),
    ] {
        fs::write(root.join("client").join(file), body)?;
    }
    for unique in [add, !add] {
        let (g, _) = t.sync()?;
        let db = read_db(&g)?;
        let counts:(i64,i64,i64)=db.query_row("SELECT count(*),count(dst_rel_path),(SELECT coalesce(sum(edge_count),0) FROM cg_module_deps WHERE src_module='client') FROM cg_edges WHERE edge_kind='imports'",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        assert_eq!(counts, if unique { (4, 4, 4) } else { (4, 0, 0) });
        let calls: i64 = db.query_row(
            "SELECT count(*) FROM cg_edges WHERE edge_kind='calls' AND dst_rel_path LIKE 'a/%'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(calls, if unique { 4 } else { 0 });
        if unique == add {
            if add {
                write("b")?;
            } else {
                fs::remove_dir_all(root.join("b"))?;
            }
        }
    }
    Ok(())
}
#[test]
fn r1_suffix_add() -> Result {
    suffix_conflict(true)
}
#[test]
fn r1_suffix_remove() -> Result {
    suffix_conflict(false)
}

#[test]
fn r3_c_body_edit_keeps_implementation_include() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    for dir in ["app", "src", "include"] {
        fs::create_dir(root.join(dir))?;
    }
    fs::write(root.join("include/api.h"), "int compute(void);")?;
    fs::write(
        root.join("src/worker.c"),
        "#include \"api.h\"\nint compute(void){return 1;}",
    )?;
    fs::write(root.join("other.c"), "int compute(void){return 2;}")?;
    let main =
        |space: &str| format!("#include \"api.h\"\nint run(void){{{space}return compute();}}");
    fs::write(root.join("app/main.c"), main(""))?;
    t.git(&["init", "-q"])?;
    t.git(&["add", "-A"])?;
    t.git(&["commit", "-qm", "fixture"])?;
    edge(
        &read_db(&t.sync()?.0)?,
        "run",
        "calls",
        "compute",
        "src/worker.c",
    )?;
    // Moving the call changes its edge line without changing any bindings.
    fs::write(root.join("app/main.c"), main("\n"))?;
    let (g, r) = t.sync()?;
    assert_eq!(r.indexed_files, 1);
    edge(&read_db(&g)?, "run", "calls", "compute", "src/worker.c")?;
    drop(g);
    let wt = t.0.join("linked");
    t.git(&["worktree", "add", "-q", "--detach", &wt.to_string_lossy()])?;
    fs::write(wt.join("app/main.c"), main("\n\n"))?;
    for expected in [Some("src/worker.c"), None] {
        if expected.is_none() {
            // The override hides the base file's include, so both definitions tie.
            fs::write(wt.join("src/worker.c"), "int compute(void){return 3;}")?;
        }
        let (overlay, r) = t.at(&wt)?;
        assert!(r.is_worktree_overlay);
        let dst: Option<String> = read_db(&overlay)?.query_row(
            "SELECT dst_rel_path FROM cg_edges WHERE worktree_id<>'' AND src_rel_path='app/main.c' AND edge_kind='calls'",
            [], |r| r.get(0),
        )?;
        assert_eq!(dst.as_deref(), expected);
    }
    Ok(())
}

#[test]
fn r3_swift_protocol_becomes_class_in_one_sync() -> Result {
    let t = Temp::new()?;
    fs::write(
        t.root().join("Child.swift"),
        "class Child: Base { func run() { self.ping() } }",
    )?;
    for (source, kind, indexed) in [
        ("protocol Base { func ping() }", "implements", 2),
        ("class Base { func ping() {} }", "extends", 1),
    ] {
        fs::write(t.root().join("Base.swift"), source)?;
        let (g, r) = t.sync()?;
        assert_eq!(r.indexed_files, indexed);
        let db = read_db(&g)?;
        edge(&db, "Child", kind, "Base", "Base.swift")?;
        edge(&db, "Child::run", "calls", "Base::ping", "Base.swift")?;
    }
    Ok(())
}

#[test]
fn r3_cpp_namespaced_receiver_and_definition() -> Result {
    graph(
        &[
            (
                "foo.hpp",
                "namespace ns { class Foo { public: void bar(); void baz(); }; }\nnamespace other { class Foo { public: void bar() {} }; }",
            ),
            (
                "foo.cpp",
                "#include \"foo.hpp\"\nnamespace ns { void Foo::bar() {} void ns::Foo::baz() {} }",
            ),
            (
                "app.cpp",
                "#include \"foo.hpp\"\nvoid run(ns::Foo* p, ::ns::Foo& r) { p->bar(); r.baz(); }",
            ),
        ],
        |d, _| {
            edge(d, "run", "calls", "ns::Foo::bar", "foo.cpp")?;
            edge(d, "run", "calls", "ns::Foo::baz", "foo.cpp")?;
            edge(d, "run", "type_ref", "ns::Foo", "foo.hpp")
        },
    )
}

#[test]
fn r3_zig_const_pointer_receiver() -> Result {
    graph(
        &[(
            "box.zig",
            "const Box = struct { fn open(self: *const Box) void {} };\nfn run(b: *const Box) void { b.open(); }",
        )],
        |d, _| edge(d, "run", "calls", "Box::open", "box.zig"),
    )
}

#[test]
fn r3_swift_inout_receiver() -> Result {
    graph(
        &[(
            "Box.swift",
            "struct Box { func open() {} }\nstruct mutableBox { func test() {} }\nfunc run(_ b: inout Box, _ m: mutableBox) { b.open(); m.test() }",
        )],
        |d, _| {
            edge(d, "run", "calls", "Box::open", "Box.swift")?;
            edge(d, "run", "calls", "mutableBox::test", "Box.swift")
        },
    )
}

#[test]
fn r3_wrapped_function_declarators() -> Result {
    graph(
        &[
            (
                "api.h",
                "typedef struct Widget Widget; Widget *create_widget(int id); void (*Callback)(int);",
            ),
            (
                "api.c",
                "#include \"api.h\"\nWidget *create_widget(int id) {return 0;}",
            ),
            (
                "box.hpp",
                "class Foo {}; class Box { public: Box *clone(); }; class Bar { public: const Foo& baz(int a, int b); }; int (work)(int id);",
            ),
            (
                "box.cpp",
                "#include \"box.hpp\"\nBox *Box::clone(){return this;}\nconst Foo& Bar::baz(int a, int b){return foo;}",
            ),
        ],
        |d, _| {
            for (file, name, params, visibility) in [
                ("api.h", "create_widget", 1, "declaration"),
                ("api.c", "create_widget", 1, "public"),
                ("box.hpp", "Box::clone", 0, "declaration"),
                ("box.cpp", "Box::clone", 0, "public"),
                ("box.hpp", "Bar::baz", 2, "declaration"),
                ("box.cpp", "Bar::baz", 2, "public"),
                ("box.hpp", "work", 1, "declaration"),
            ] {
                let count: i64 = d.query_row(
                    "SELECT count(*) FROM cg_symbols WHERE rel_path=?1 AND qualified_name=?2 AND param_count=?3 AND visibility=?4 AND kind IN ('function','method')",
                    rusqlite::params![file, name, params, visibility], |r| r.get(0),
                )?;
                assert_eq!(count, 1, "{file}: {name}({params})");
            }
            let callbacks: i64 = d.query_row(
                "SELECT count(*) FROM cg_symbols WHERE kind IN ('function','method') AND name LIKE '%Callback%'",
                [], |r| r.get(0),
            )?;
            assert_eq!(callbacks, 0);
            Ok(())
        },
    )
}

#[test]
fn r3_cpp_inherited_method_prefers_source() -> Result {
    graph(
        &[
            ("base.hpp", "class Base { public: void ping(); };"),
            ("base.cpp", "#include \"base.hpp\"\nvoid Base::ping() {}"),
            (
                "child.cpp",
                "#include \"base.hpp\"\nclass Child: public Base { void run() { this->ping(); } };",
            ),
        ],
        |d, _| edge(d, "Child::run", "calls", "Base::ping", "base.cpp"),
    )
}

#[test]
fn r3_swift_inherited_extension_and_ambiguity() -> Result {
    graph(
        &[
            ("Base.swift", "class Base {}"),
            (
                "Ext.swift",
                "extension Base { func ping() {}\nfunc clash(_ i: Int) {} }",
            ),
            (
                "Other.swift",
                "extension Base { func clash(_ s: String) {} }",
            ),
            (
                "Child.swift",
                "class Child: Base { func run() { self.ping(); self.clash(1) } }",
            ),
        ],
        |d, _| {
            edge(d, "Child::run", "calls", "Base::ping", "Ext.swift")?;
            let unresolved: bool = d.query_row(
                "SELECT dst_symbol_id IS NULL AND dst_rel_path IS NULL FROM cg_edges WHERE dst_name='Child::clash'",
                [], |r| r.get(0),
            )?;
            assert!(unresolved);
            Ok(())
        },
    )
}

#[test]
fn r3_jvm_package_wildcards_cycle_and_targets() -> Result {
    graph(
        &[
            (
                "a/App.java",
                "package a; import b.*; class App { void run(){ Tool t = new Tool(); t.ping(); } }",
            ),
            (
                "b/Tool.kt",
                "package b\nimport a.*\nclass Tool { fun ping() {} }",
            ),
            ("extra/b/More.kts", "package b\nfun more() {}"),
            (
                "nested/b/sub/Tool.java",
                "package b.sub; class Tool { void ping(){} }",
            ),
            (
                "other/Tool.java",
                "package other; class Tool { void ping(){} }",
            ),
        ],
        |d, g| {
            assert!(g.detect_cycles()?.iter().any(|c| c.modules == ["a", "b"]));
            edge(d, "a/App.java", "imports", "", "b/Tool.kt")?;
            edge(d, "b/Tool.kt", "imports", "", "a/App.java")?;
            edge(d, "App::run", "type_ref", "Tool", "b/Tool.kt")?;
            edge(d, "App::run", "calls", "Tool::ping", "b/Tool.kt")?;
            let mut stmt = d.prepare(
                "SELECT dst_module FROM cg_module_deps WHERE src_module='a' ORDER BY dst_module",
            )?;
            let modules = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            assert_eq!(modules, ["b", "extra"]);
            Ok(())
        },
    )
}

#[test]
fn r3_jvm_static_wildcard_selects_class() -> Result {
    graph(
        &[
            (
                "src/p/Base.java",
                "package p; public class Base { public static void helper(){} } class Spare { static void helper(){} }",
            ),
            (
                "src/p/Other.java",
                "package p; class Other { static void helper(){} }",
            ),
            (
                "app/Use.java",
                "import static p.Base.*; class Use { void run(){ helper(); } }",
            ),
        ],
        |d, _| {
            edge(d, "Use::run", "calls", "Base::helper", "src/p/Base.java")?;
            let scope: String = d.query_row(
                "SELECT dst_scope_rel FROM cg_edges WHERE edge_kind='imports' AND dst_name='*' AND dst_qualifier='' AND dst_rel_path='src/p/Base.java'",
                [], |r| r.get(0),
            )?;
            assert_eq!(scope, "p.Base");
            Ok(())
        },
    )
}

#[test]
fn r3_jvm_wildcard_package_add_remove() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    for dir in ["a/p", "z/p", "client"] {
        fs::create_dir_all(root.join(dir))?;
    }
    fs::write(
        root.join("a/p/Tool.java"),
        "package p; public class Tool { public void ping(){} }",
    )?;
    fs::write(
        root.join("client/App.java"),
        "import p.*; class App extends Tool { void run(){ this.ping(); } }",
    )?;
    for (added, changes) in [(false, (2, 0)), (true, (1, 0)), (false, (0, 1))] {
        let alt = root.join("z/p/Tool.kt");
        if added {
            fs::write(&alt, "package p\nopen class Tool { fun ping() {} }")?;
        } else if alt.exists() {
            fs::remove_file(&alt)?;
        }
        let (g, r) = t.sync()?;
        assert_eq!((r.indexed_files, r.deleted_files), changes);
        let d = read_db(&g)?;
        let imported: String = d.query_row(
            "SELECT dst_rel_path FROM cg_edges WHERE edge_kind='imports' AND dst_name='*' AND dst_qualifier='' AND dst_scope_rel='p'",
            [], |r| r.get(0),
        )?;
        assert_eq!(imported, "a/p/Tool.java");
        let path: Option<String> = d.query_row(
            "SELECT dst_rel_path FROM cg_edges WHERE edge_kind='calls' AND dst_name='App::ping'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(path.as_deref(), (!added).then_some("a/p/Tool.java"));
        let deps: i64 = d.query_row(
            "SELECT count(*) FROM cg_module_deps WHERE src_module='client'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(deps, if added { 2 } else { 1 });
    }
    Ok(())
}

fn unresolved_call(db: &Connection, target: &str) -> Result {
    let unresolved: bool = db.query_row(
        "SELECT dst_symbol_id IS NULL AND dst_rel_path IS NULL FROM cg_edges
         WHERE edge_kind='calls' AND dst_name=?1",
        [target],
        |r| r.get(0),
    )?;
    assert!(unresolved, "unexpected binding for {target}");
    Ok(())
}

#[test]
fn r4_swift_extension_changes_reach_descendants() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    fs::write(root.join("Base.swift"), "class Base {}")?;
    fs::write(
        root.join("Child.swift"),
        "class Child: Base { func run() { self.ping() } }",
    )?;
    fs::write(
        root.join("Leaf.swift"),
        "class Leaf: Child { func work() { self.ping() } }",
    )?;
    let ext = root.join("Ext.swift");
    for (method, changes) in [
        (None, (3, 0)),
        (Some("ping"), (1, 0)),
        (Some("renamed"), (1, 0)),
        (Some("ping"), (1, 0)),
        (None, (0, 1)),
    ] {
        if let Some(name) = method {
            fs::write(&ext, format!("extension Base {{ func {name}() {{}} }}"))?;
        } else if ext.exists() {
            fs::remove_file(&ext)?;
        }
        let (g, r) = t.sync()?;
        assert_eq!((r.indexed_files, r.deleted_files), changes);
        let db = read_db(&g)?;
        if method == Some("ping") {
            edge(&db, "Child::run", "calls", "Base::ping", "Ext.swift")?;
            edge(&db, "Leaf::work", "calls", "Base::ping", "Ext.swift")?;
        } else {
            unresolved_call(&db, "Child::ping")?;
            unresolved_call(&db, "Leaf::ping")?;
        }
    }
    Ok(())
}

#[test]
fn r4_swift_removed_extension_restores_unique_method() -> Result {
    let t = Temp::new()?;
    for (file, body) in [
        ("Base.swift", "class Base {}"),
        ("Ext.swift", "extension Base { func clash(_ i: Int) {} }"),
        (
            "Other.swift",
            "extension Base { func clash(_ s: String) {} }",
        ),
        (
            "Child.swift",
            "class Child: Base { func run() { self.clash(1) } }",
        ),
    ] {
        fs::write(t.root().join(file), body)?;
    }
    unresolved_call(&read_db(&t.sync()?.0)?, "Child::clash")?;
    fs::remove_file(t.root().join("Other.swift"))?;
    let (g, r) = t.sync()?;
    assert_eq!((r.indexed_files, r.deleted_files), (0, 1));
    edge(
        &read_db(&g)?,
        "Child::run",
        "calls",
        "Base::clash",
        "Ext.swift",
    )
}

#[test]
fn r4_cpp_inherited_method_follows_definition_add_remove() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    fs::write(
        root.join("base.hpp"),
        "class Base { public: void ping(); };",
    )?;
    fs::write(
        root.join("child.cpp"),
        "#include \"base.hpp\"\nclass Child: public Base { void run() { this->ping(); } };",
    )?;
    let implementation = root.join("base.cpp");
    for path in ["base.hpp", "base.cpp", "base.hpp", "base.cpp"] {
        if path == "base.cpp" {
            fs::write(
                &implementation,
                "#include \"base.hpp\"\nvoid Base::ping() {}",
            )?;
        } else if implementation.exists() {
            fs::remove_file(&implementation)?;
        }
        let (g, _) = t.sync()?;
        edge(&read_db(&g)?, "Child::run", "calls", "Base::ping", path)?;
    }
    Ok(())
}

#[test]
fn r4_cpp_inline_namespace_and_self_parameter() -> Result {
    graph(
        &[(
            "inline.cpp",
            "namespace ns { class Foo { public: void bar() {} void baz(Foo* other) { other->bar(); } }; void run(Foo* p) { p->bar(); } }",
        )],
        |db, _| {
            for caller in ["ns::run", "ns::Foo::baz"] {
                edge(db, caller, "calls", "ns::Foo::bar", "inline.cpp")?;
            }
            Ok(())
        },
    )
}

#[test]
fn r4_cpp_namespace_lookup_across_files_and_global_fallback() -> Result {
    graph(
        &[
            (
                "foo.hpp",
                "namespace ns { class Foo { public: static void bar(); }; }\nnamespace other { class Foo { public: static void bar() {} }; class GlobalWidget {}; }\nclass Foo { public: static void bar() {} }; class GlobalWidget { public: void go() {} };",
            ),
            (
                "foo.cpp",
                "#include \"foo.hpp\"\nnamespace ns { void Foo::bar() {} }",
            ),
            (
                "app.cpp",
                "#include \"foo.hpp\"\nnamespace ns { void run(Foo* p, GlobalWidget* w) { p->bar(); w->go(); } void direct() { Foo::bar(); } void foreign(other::Foo* p) { p->bar(); } void global(::Foo* p) { p->bar(); } namespace sub { void nested(Foo* p) { p->bar(); } } }",
            ),
        ],
        |db, _| {
            edge(db, "ns::run", "type_ref", "ns::Foo", "foo.hpp")?;
            for caller in ["ns::run", "ns::direct", "ns::sub::nested"] {
                edge(db, caller, "calls", "ns::Foo::bar", "foo.cpp")?;
            }
            edge(db, "ns::run", "type_ref", "GlobalWidget", "foo.hpp")?;
            edge(db, "ns::run", "calls", "GlobalWidget::go", "foo.hpp")?;
            edge(db, "ns::global", "type_ref", "Foo", "foo.hpp")?;
            edge(db, "ns::global", "calls", "Foo::bar", "foo.hpp")?;
            edge(db, "ns::foreign", "calls", "other::Foo::bar", "foo.hpp")
        },
    )
}

#[test]
fn r4_cpp_namespace_inheritance_and_late_implementation() -> Result {
    let t = Temp::new()?;
    let root = t.root();
    fs::write(
        root.join("base.hpp"),
        "namespace ns { class Base { public: void ping(); }; }\nnamespace other { class Base { public: void ping() {} }; }",
    )?;
    fs::write(
        root.join("child.cpp"),
        "#include \"base.hpp\"\nnamespace ns { class Child: public Base { void run() { this->ping(); } }; }",
    )?;
    fs::write(
        root.join("app.cpp"),
        "#include \"base.hpp\"\nnamespace ns { void use(Base* b) { b->ping(); } void global(::Base* b) { b->ping(); } }",
    )?;
    for file in ["base.hpp", "base.cpp"] {
        if file == "base.cpp" {
            fs::write(
                root.join(file),
                "#include \"base.hpp\"\nnamespace ns { void Base::ping() {} }\nclass Base { public: void ping() {} };",
            )?;
        }
        let (g, _) = t.sync()?;
        let db = read_db(&g)?;
        edge(&db, "ns::Child", "extends", "ns::Base", "base.hpp")?;
        for caller in ["ns::Child::run", "ns::use"] {
            edge(&db, caller, "calls", "ns::Base::ping", file)?;
        }
        if file == "base.cpp" {
            edge(&db, "ns::global", "type_ref", "Base", file)?;
            edge(&db, "ns::global", "calls", "Base::ping", file)?;
        } else {
            unresolved_call(&db, "::Base::ping")?;
        }
    }
    Ok(())
}

#[test]
fn r4_jvm_production_wildcard_excludes_test_sources_and_cycles() -> Result {
    graph(
        &[
            (
                "core/src/main/java/p/Tool.java",
                "package p; public class Tool {}",
            ),
            (
                "core/src/test/java/p/ToolTest.java",
                "package p; import app.Client; public class ToolTest {}",
            ),
            (
                "core/src/test/java/p/Tool.java",
                "package p; class Tool { void testOnly(){} }",
            ),
            (
                "app/src/main/java/app/Client.java",
                "package app; import p.*; public class Client extends Tool { Tool tool; void run(){ this.testOnly(); } }",
            ),
        ],
        |db, g| {
            assert!(g.detect_cycles()?.is_empty());
            assert!(g.bloat_signals()?.module_cycles.is_empty());
            unresolved_call(db, "Client::testOnly")?;
            let skeleton = g.project_skeleton(10, 10)?;
            assert_eq!(skeleton.cycle_count, 0);
            assert!(
                skeleton
                    .top_modules
                    .iter()
                    .any(|m| m.module == "app/src/main" && m.outgoing_deps == 1)
            );
            edge(
                db,
                "app/src/main/java/app/Client.java",
                "imports",
                "",
                "core/src/main/java/p/Tool.java",
            )?;
            edge(
                db,
                "Client",
                "type_ref",
                "Tool",
                "core/src/main/java/p/Tool.java",
            )
        },
    )
}

#[test]
fn r4_jvm_test_only_package_is_visible_to_test_importers() -> Result {
    graph(
        &[
            (
                "lib/p/OnlyTests.java",
                "package p; public class OnlyTests { public static void help() {} }",
            ),
            ("lib/p/MoreTests.kt", "package p\nclass MoreTests"),
            (
                "app/Use.java",
                "import p.*; class Use { void run(){ OnlyTests.help(); } }",
            ),
            (
                "app/test/Check.java",
                "import p.*; class Check { void run(){ OnlyTests.help(); } }",
            ),
        ],
        |db, _| {
            let missing: bool = db.query_row(
                "SELECT dst_rel_path IS NULL FROM cg_edges WHERE edge_kind='imports' AND src_rel_path='app/Use.java'",
                [], |r| r.get(0),
            )?;
            assert!(missing);
            let resolved: i64 = db.query_row(
                "SELECT count(*) FROM cg_edges WHERE src_rel_path='app/Use.java' AND dst_rel_path IS NOT NULL AND edge_kind='calls'",
                [], |r| r.get(0),
            )?;
            assert_eq!(resolved, 0);
            edge(
                db,
                "Check::run",
                "calls",
                "OnlyTests::help",
                "lib/p/OnlyTests.java",
            )
        },
    )
}

#[test]
fn r4_skeleton_demotes_test_roots_and_language_suffixes() -> Result {
    // Each target has exactly one caller. Equal ranks expose missing path rules.
    let files = [
        (
            "src/main/z.c",
            "void zProduction(){} void run(){ zProduction(); }",
        ),
        (
            "mod/src/test/java/p/Aux.java",
            "class Aux { void helper(){} }",
        ),
        ("p/JavaTests.java", "class JavaTests { void helper(){} }"),
        ("p/KitTests.kt", "fun aKt() {}\nfun run() { aKt() }"),
        (
            "p/BoxTest.swift",
            "func aSwift() {}\nfunc run() { aSwift() }",
        ),
        ("p/fixture_test.cc", "void aCc(){} void run(){ aCc(); }"),
        ("p/fixture_test.cxx", "void aCxx(){} void run(){ aCxx(); }"),
        (
            "p/fixture_test.zig",
            "fn aZig() void {}\nfn run() void { aZig(); }",
        ),
        ("p/AppTests.m", "void aObj(){} void run(){ aObj(); }"),
        ("p/AppTests.mm", "void aObjCpp(){} void run(){ aObjCpp(); }"),
        ("p/util_test.py", "def a_py(): pass\ndef run(): a_py()"),
        (
            "test/helpers.c",
            "void aHelper(){} void run(){ aHelper(); }",
        ),
    ];
    graph(&files, |_, g| {
        let hubs = g.project_skeleton(5, files.len())?.hub_symbols;
        assert_eq!(hubs.len(), files.len(), "{hubs:?}");
        assert!(hubs[0].starts_with("zProduction "), "{hubs:?}");
        Ok(())
    })
}

#[test]
fn r4_final_descendant_receiver_incremental_swift_java_cpp() -> Result {
    // 1. Swift: external App.swift calling Child receiver on extension add, conflict add/remove,
    //    and GrandBase inheritance disconnect on Base.swift.
    let swift = Temp::new()?;
    let sr = swift.root();
    fs::write(
        sr.join("Grand.swift"),
        "class GrandBase { func legacy() {} }",
    )?;
    fs::write(sr.join("Base.swift"), "class Base: GrandBase {}")?;
    fs::write(sr.join("Child.swift"), "class Child: Base {}")?;
    fs::write(
        sr.join("App.swift"),
        "func render(c: Child) { c.ping(); c.legacy() }",
    )?;
    let (g, _) = swift.sync()?;
    let db = read_db(&g)?;
    unresolved_call(&db, "Child::ping")?;
    edge(&db, "render", "calls", "GrandBase::legacy", "Grand.swift")?;
    drop(db);
    drop(g);

    // Add Ext.swift -> App.swift's c.ping() must resolve incrementally.
    fs::write(sr.join("Ext.swift"), "extension Base { func ping() {} }")?;
    let (g, _) = swift.sync()?;
    edge(&read_db(&g)?, "render", "calls", "Base::ping", "Ext.swift")?;
    drop(g);

    // Add conflicting Other.swift -> App.swift's c.ping() must become NULL (no ghost edge).
    fs::write(
        sr.join("Other.swift"),
        "extension Base { func ping(_ s: String) {} }",
    )?;
    let (g, _) = swift.sync()?;
    unresolved_call(&read_db(&g)?, "Child::ping")?;
    drop(g);

    // Remove conflicting Other.swift -> App.swift's c.ping() must re-bind to Ext.swift.
    fs::remove_file(sr.join("Other.swift"))?;
    let (g, _) = swift.sync()?;
    edge(&read_db(&g)?, "render", "calls", "Base::ping", "Ext.swift")?;
    drop(g);

    // Remove : GrandBase from Base.swift -> App.swift's c.legacy() must clear ghost edge.
    fs::write(sr.join("Base.swift"), "class Base {}")?;
    let (g, _) = swift.sync()?;
    unresolved_call(&read_db(&g)?, "Child::legacy")?;
    drop(g);

    // 2. Java same-package external caller App.java on Base.java method add.
    let java = Temp::new()?;
    let jr = java.root();
    fs::create_dir_all(jr.join("p"))?;
    fs::write(jr.join("p/Base.java"), "package p; public class Base {}")?;
    fs::write(
        jr.join("p/Child.java"),
        "package p; public class Child extends Base {}",
    )?;
    fs::write(
        jr.join("p/App.java"),
        "package p; public class App { void run(Child c) { c.ping(); } }",
    )?;
    unresolved_call(&read_db(&java.sync()?.0)?, "Child::ping")?;
    fs::write(
        jr.join("p/Base.java"),
        "package p; public class Base { public void ping() {} }",
    )?;
    let (g, _) = java.sync()?;
    edge(
        &read_db(&g)?,
        "App::run",
        "calls",
        "Base::ping",
        "p/Base.java",
    )?;
    drop(g);

    // 3. C++ umbrella header app.cpp -> api.hpp -> child.hpp re-binds from base.hpp to base.cpp.
    let cpp = Temp::new()?;
    let cr = cpp.root();
    fs::write(cr.join("base.hpp"), "class Base { public: void ping(); };")?;
    fs::write(
        cr.join("child.hpp"),
        "#include \"base.hpp\"\nclass Child : public Base {};",
    )?;
    fs::write(cr.join("api.hpp"), "#include \"child.hpp\"\n")?;
    fs::write(
        cr.join("app.cpp"),
        "#include \"api.hpp\"\nvoid run(Child* c) { c->ping(); }",
    )?;
    let (g, _) = cpp.sync()?;
    edge(&read_db(&g)?, "run", "calls", "Base::ping", "base.hpp")?;
    drop(g);
    fs::write(
        cr.join("base.cpp"),
        "#include \"base.hpp\"\nvoid Base::ping() {}",
    )?;
    let (g, _) = cpp.sync()?;
    edge(&read_db(&g)?, "run", "calls", "Base::ping", "base.cpp")
}

#[test]
fn r4_final_production_words_ending_in_test_are_not_test_files() -> Result {
    graph(
        &[
            (
                "core/src/main/java/p/Contest.java",
                "package p; import app.Latest; public class Contest { public static void score() {} public void start() { Latest.check(); } }",
            ),
            (
                "app/src/main/java/app/Latest.java",
                "package app; import p.*; public class Latest extends Contest { public static void check() {} public void run() { this.start(); } }",
            ),
            (
                "app/src/main/java/app/UseStatic.java",
                "package app; import static p.Contest.*; public class UseStatic { void go() { score(); } }",
            ),
            (
                "app/src/main/kotlin/app/Attest.kt",
                "package app\nclass Attest { fun verify() {} }\nfun callAttest(a: Attest) { a.verify() }",
            ),
            (
                "ios/Speedtest.swift",
                "class Speedtest { func measure() {} }\nfunc runSpeed(s: Speedtest) { s.measure() }",
            ),
            (
                "ios/Protests.m",
                "void aProtest(void) {}\nvoid callProtest(void) { aProtest(); }",
            ),
            (
                "core/src/main/java/p/ToolTest.java",
                "package p; public class ToolTest { public static void aTestHelper() {} void t() { aTestHelper(); } }",
            ),
        ],
        |db, g| {
            // Production inheritance, wildcard import, and static wildcard import all resolve.
            edge(
                db,
                "Latest::run",
                "calls",
                "Contest::start",
                "core/src/main/java/p/Contest.java",
            )?;
            edge(
                db,
                "UseStatic::go",
                "calls",
                "Contest::score",
                "core/src/main/java/p/Contest.java",
            )?;
            // Production cycle core <-> app is preserved (Contest.java & Latest.java are NOT ignored as tests).
            assert!(
                !g.detect_cycles()?.is_empty(),
                "expected cycle between core and app"
            );
            // Real ToolTest.java is still demoted behind production Contest/Latest/Attest/Speedtest/Protests.
            let hubs = g.project_skeleton(8, 25)?.hub_symbols;
            let test_pos = hubs
                .iter()
                .position(|h| h.contains("ToolTest.java"))
                .ok_or_else(|| format!("missing ToolTest in {hubs:?}"))?;
            let prod_pos = hubs
                .iter()
                .position(|h| h.contains("Protests.m"))
                .ok_or_else(|| format!("missing Protests.m in {hubs:?}"))?;
            assert!(
                prod_pos < test_pos,
                "production Protests.m must rank above ToolTest.java: {hubs:?}"
            );
            Ok(())
        },
    )
}

#[test]
fn r4_final_cpp_namespace_unqualified_free_call_and_global_precedence() -> Result {
    graph(
        &[
            ("a.hpp", "namespace ns { void help(); }\nvoid glob();"),
            (
                "a.cpp",
                "#include \"a.hpp\"\nnamespace ns { void help() {} }\nvoid glob() {}",
            ),
            (
                "other.hpp",
                "namespace other { inline void help() {} inline void glob() {} }",
            ),
            (
                "app.cpp",
                "#include \"a.hpp\"\n#include \"other.hpp\"\nnamespace ns { void run() { help(); glob(); } namespace inner { void deep() { help(); } } }",
            ),
        ],
        |db, _| {
            edge(db, "ns::run", "calls", "ns::help", "a.cpp")?;
            edge(db, "ns::inner::deep", "calls", "ns::help", "a.cpp")?;
            edge(db, "ns::run", "calls", "glob", "a.cpp")
        },
    )
}
