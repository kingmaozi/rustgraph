use rusqlite::Connection;
use std::{fs, path::PathBuf, process::Command};
use t3_core::VerifiedProjectIdentity as Identity;
use t3_rustgraph::RustGraph;
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Temp {
    fn new() -> Result<Self> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "r4-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&p)?;
        Ok(Self(p))
    }
    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }
    fn write(&self, file: &str, source: &str) -> Result {
        let path = self.repo().join(file);
        fs::create_dir_all(path.parent().ok_or("parent")?)?;
        fs::write(path, source)?;
        Ok(())
    }
    fn sync(&self) -> Result<RustGraph> {
        Ok(RustGraph::open_or_sync(&self.0.join("hub"), &Identity::bind(self.repo())?)?.0)
    }
}
fn mixed(f: &Temp) -> Result {
    for (path, source) in [
        (
            "src/lib.rs",
            "mod model; mod api; mod parent; pub use api::Engine; pub type Alias = Engine;",
        ),
        ("src/api.rs", "pub use crate::model::Engine;"),
        (
            "src/model.rs",
            "pub struct Engine; pub struct Report; impl Engine { pub fn open()->Result<(Self,Report),Error>{todo!()} pub fn maybe()->Option<Self>{None} pub fn flag()->bool{false} } impl Report {pub fn print(&self){}}",
        ),
        (
            "src/other.rs",
            "use crate::Engine; impl Engine {pub fn run(&self){} pub fn start(){}}",
        ),
        (
            "src/parent.rs",
            r#"use crate::Engine; mod child; #[path = "special.rs"] mod special; fn local(){}"#,
        ),
        (
            "src/special.rs",
            "use super::*; fn explicit(){local();Engine::start();}",
        ),
        (
            "src/parent/child.rs",
            "use super::*; fn child(){local(); Engine::start();}",
        ),
        (
            "src/useit.rs",
            "use crate::{Engine,Alias}; fn demo(){let (mut g,r)=Engine::open()?; g.run();r.print();Alias::start();} fn projection(){let x=Engine::open()?.0;x.run();} fn wrapped(){let Some(g)=Engine::maybe() else{return};g.run();} fn closure(){let sync=|| Engine::open(); let (g,_)=sync()?;g.run();} fn negative(){let (_,r)=Engine::open()?;r.run();let b=Engine::flag();b.run();std::external();}",
        ),
        ("noise.rs", "fn local(){} fn external(){} fn run(){}"),
        (
            "pkg/index.cjs",
            "function save(){} function real(){} function create(){const api={save, list:real, inline(){}, arrow:()=>{}};return api;} module.exports={create,save,alias:real, direct(){}, more:()=>{}};exports.extra=real;",
        ),
        (
            "default.cjs",
            "function build(){return { ping(){} };} module.exports=build;",
        ),
        (
            "use.cjs",
            "const mod=require('./pkg');const {save=noop,alias:list=fn,create}=require('./pkg');const build=require('./default.cjs');function demo(){save();list();mod.direct();mod.more();mod.extra();const v=mod.create();v.save();v.list();v.inline();v.arrow();const u=create();u.save();const b=build();b.ping();}function negative(){const v=create();v.nonexistent();console.log();arr.push();document.querySelector();}",
        ),
        (
            "noise.js",
            "function nonexistent(){} function log(){} function push(){} function querySelector(){}",
        ),
    ] {
        f.write(path, source)?;
    }
    Ok(())
}
const NAMES: [&str; 5] = [
    "RustGraph::open_or_sync",
    "RustGraph::open_readonly_offline",
    "RustGraph::db_path",
    "RustGraph::search",
    "MemoryBudget::default",
];
#[test]
fn git_rewrites() -> Result {
    if std::env::var_os("R4_REWRITE_CHILD").is_some() {
        let f = Temp::new()?;
        let root = f.repo();
        init_git(&f)?;
        let id = Identity::bind(&root)?;
        let hub = root.with_file_name("hub");
        let sync = || RustGraph::open_or_sync(&hub, &id);
        let db = sync()?.0.db_path().to_owned();
        let fixed = std::time::SystemTime::now() - std::time::Duration::from_secs(20);
        let mut missed = vec![];
        for i in 0..18 {
            match i {
                1 => {
                    Connection::open(&db)?
                        .execute("delete from cg_meta where key='edge_resolver_version'", [])?;
                }
                2 => {
                    Connection::open(&db)?
                        .execute("delete from cg_meta where key='pagerank_version'", [])?;
                }
                3 => {
                    Connection::open(&db)?.execute(
                        "update cg_meta set value='null' where key='git_dirty_paths'",
                        [],
                    )?;
                }
                4 => fs::write(root.join(".git/info/exclude"), "other\n")?,
                5 => fs::write(root.join(".gitignore"), "other\n")?,
                6 => {
                    for j in 0..70 {
                        fs::write(root.join(format!("f{j}.txt")), "a")?;
                    }
                }
                _ => {}
            }
            let path = root.join("lib.rs");
            let name = format!("item{i:02}");
            fs::write(&path, format!("fn {name}(){{}}"))?;
            fs::File::options()
                .write(true)
                .open(path)?
                .set_modified(fixed)?;
            let (g, r) = sync()?;
            if r.indexed_files != 1 || g.search(&name, None, None, 1)?.is_empty() {
                missed.push(i);
            }
        }
        assert!(missed.is_empty(), "{missed:?}");
        assert!(
            Command::new("git")
                .env_remove("GIT_DIR")
                .env_remove("GIT_INDEX_FILE")
                .args(["-c", "core.fsmonitor=false", "checkout", "--", "lib.rs"])
                .current_dir(&root)
                .status()?
                .success()
        );
        fs::File::options()
            .write(true)
            .open(root.join("lib.rs"))?
            .set_modified(fixed)?;
        assert_eq!(sync()?.1.indexed_files, 1);
        assert_eq!(sync()?.1.indexed_files, 0);
        return Ok(());
    }
    for polluted in [false, true] {
        let f = Temp::new()?;
        let mut child = Command::new(std::env::current_exe()?);
        child
            .args(["--exact", "git_rewrites", "--nocapture"])
            .env("R4_REWRITE_CHILD", "1");
        if polluted {
            child
                .env("GIT_DIR", f.0.join("absent"))
                .env("GIT_INDEX_FILE", f.0.join("index"));
        }
        assert!(child.status()?.success());
    }
    Ok(())
}
fn init_git(f: &Temp) -> Result {
    f.write("lib.rs", "fn itemXX(){}")?;
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "base",
        ],
        vec!["config", "core.fsmonitor", "true"],
        vec!["config", "core.untrackedCache", "true"],
    ] {
        assert!(
            Command::new("git")
                .env_remove("GIT_DIR")
                .env_remove("GIT_INDEX_FILE")
                .current_dir(f.repo())
                .args(args)
                .status()?
                .success()
        );
    }
    Ok(())
}
fn edges(c: &Connection, caller: &str) -> Result<Vec<String>> {
    Ok(c.prepare("select coalesce(d.qualified_name,'?') from cg_edges e join cg_symbols s on s.id=e.src_symbol_id left join cg_symbols d on d.id=e.dst_symbol_id where s.name=?1 and edge_kind='calls' order by e.id")?.query_map([caller],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?)
}
#[test]
fn rust_modules() -> Result {
    let f = Temp::new()?;
    mixed(&f)?;
    f.write(
        "src/parent/child/nested.rs",
        "use super::super::*; fn nested(){local();}",
    )?;
    f.write("src/glob.rs", "use crate::parent::*;fn glob(){local();}")?;
    f.write(
        "src/parent/named.rs",
        "use super::local;fn named(){local();}",
    )?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    for name in ["explicit", "child", "nested", "glob", "named"] {
        assert!(edges(&c, name)?.contains(&"local".to_owned()), "{name}");
    }
    assert_eq!(c.query_row("select count(*) from cg_edges where dst_rel_path='src/parent.rs' and dst_name='local' and edge_kind='calls'",[],|r|r.get::<_,i64>(0))?,5);
    Ok(())
}
#[test]
fn rust_factory() -> Result {
    let f = Temp::new()?;
    mixed(&f)?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    let demo = edges(&c, "demo")?;
    for name in [
        "Engine::open",
        "Engine::run",
        "Report::print",
        "Engine::start",
    ] {
        assert!(demo.iter().any(|s| s == name), "{demo:?}");
    }
    for name in ["wrapped", "projection", "closure"] {
        assert!(
            edges(&c, name)?.contains(&"Engine::run".to_owned()),
            "{name}"
        );
    }
    assert_eq!(
        edges(&c, "negative")?
            .iter()
            .filter(|s| s.ends_with("run") || s.ends_with("external"))
            .count(),
        0
    );
    Ok(())
}
#[test]
fn common_js() -> Result {
    let f = Temp::new()?;
    mixed(&f)?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    let demo = edges(&c, "demo")?;
    for (name, count) in [
        ("save", 3),
        ("real", 3),
        ("direct", 1),
        ("more", 1),
        ("create.inline", 1),
        ("create.arrow", 1),
        ("build", 1),
        ("build.ping", 1),
    ] {
        assert_eq!(
            demo.iter().filter(|s| *s == name).count(),
            count,
            "{name} {demo:?}"
        );
    }
    assert!(
        edges(&c, "negative")?
            .iter()
            .all(|s| matches!(s.as_str(), "?" | "Engine::open" | "Engine::flag" | "create"))
    );
    Ok(())
}
#[test]
fn self_index() -> Result {
    let f = Temp::new()?;
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let listing = Command::new("git")
        .args(["ls-files", "-z", "--", "crates"])
        .current_dir(&src)
        .output()?;
    assert!(listing.status.success());
    for path in std::str::from_utf8(&listing.stdout)?
        .split_terminator('\0')
        .filter(|p| p.ends_with(".rs"))
    {
        f.write(path, &fs::read_to_string(src.join(path))?)?;
    }
    let g = f.sync()?;
    for (name, min) in NAMES.into_iter().zip([50, 17, 10, 10, 1]) {
        let hits = g.callers(name, 1, 1000)?;
        assert!(hits.len() >= min, "{name} {}", hits.len());
    }
    let c = Connection::open(g.db_path())?;
    let (n,h):(i64,i64)=c.query_row("select count(*),count(dst_rel_path) from cg_edges where dst_name='super::*' and edge_kind='imports'",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    assert!(n >= 18 && h * 10 >= n * 9, "{h}/{n}");
    Ok(())
}

#[test]
fn chained_factory_and_mismatched_results() -> Result {
    let f = Temp::new()?;
    f.write(
        "src/lib.rs",
        r#"
 struct Engine;
 struct View;
 impl Engine {
    fn open()->Result<(Self,View),Error>{loop{}}
    fn build(&self)->Result<Option<Arc<View>>,Error>{loop{}}
    fn new()->bool{false}
    fn run(&self){}
 }
 impl View { fn read(&self){} }
 fn chained(){let (g,_)=Engine::open()?;let view=g.build()?.ok_or(Error)?;view.read();}
 fn invalid(){let b=Engine::new();b.run();let (_,_,g)=Engine::open()?;g.run();}
 "#,
    )?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    assert!(edges(&c, "chained")?.contains(&"View::read".to_owned()));
    assert!(!edges(&c, "invalid")?.contains(&"Engine::run".to_owned()));
    Ok(())
}

#[test]
fn cjs_reexport_and_incremental_object() -> Result {
    let f = Temp::new()?;
    f.write(
        "lib.cjs",
        "exports.work=function(){};module.exports.more=()=>{};",
    )?;
    f.write(
        "bridge.cjs",
        "const {work}=require('./lib');module.exports={alias:work};",
    )?;
    f.write("main.js","const {alias}=require('./bridge');const lib=require('./lib');const {make}=require('./obj');function client(){alias();lib.more();const v=make();v.start();v.missing();}")?;
    for target in ["one", "two"] {
        f.write("obj.js",&format!("function one(){{}} function two(){{}} function make(){{return {{start:{target}}};}} module.exports={{make}};"))?;
        let g = f.sync()?;
        let c = Connection::open(g.db_path())?;
        assert_eq!(edges(&c, "client")?, ["work", "more", "make", target, "?"]);
    }
    Ok(())
}

#[test]
fn private_parent_binding_stays_local() -> Result {
    let f = Temp::new()?;
    for (path, source) in [
        (
            "src/lib.rs",
            "mod parent;mod model;pub use model::Tool as Api;",
        ),
        (
            "src/model.rs",
            "pub struct Tool; impl Tool { pub fn launch(){} }",
        ),
        ("src/parent.rs", "use crate::Api as Private; mod child;"),
        (
            "src/parent/child.rs",
            "use super::*;fn inside(){Private::launch();}",
        ),
        (
            "src/consumer.rs",
            "use crate::parent::*;fn outside(){Private::launch();}",
        ),
        (
            "crates/other/src/lib.rs",
            "struct Tool;impl Tool {fn launch(){}}",
        ),
    ] {
        f.write(path, source)?;
    }
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    assert_eq!(edges(&c, "inside")?, ["Tool::launch"]);
    assert_eq!(edges(&c, "outside")?, ["?"]);
    Ok(())
}

#[test]
fn review_callbacks() -> Result {
    let f = Temp::new()?;
    f.write("app.ts","function helper(){} function finish(){} class Service {run(){dispatch({run:()=>helper(),onDone:()=>finish()})}} function createVault(){return {save(){dispatch({cb:()=>helper()})}}} function client(s:Service){s.run()}")?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    assert_eq!(c.query_row("select count(*) from cg_symbols where qualified_name in ('Service.run','Service.onDone','createVault.cb')",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(edges(&c, "client")?, ["Service.run"]);
    let hits = edges(&c, "run")?;
    for name in ["helper", "finish"] {
        assert!(hits.iter().any(|n| n == name));
    }
    Ok(())
}

#[test]
fn review_patterns() -> Result {
    let f = Temp::new()?;
    f.write("src/lib.rs","pub struct Bundle;impl Bundle {pub fn load()->Self{loop{}} pub fn save(&self){}} pub struct RustGraph;impl RustGraph{pub fn open_readonly_offline()->Result<Option<Self>,Error>{loop{}}pub fn search(&self){}}")?;
    f.write("src/local.rs","struct Local;impl Local {fn load()->Self{loop{}}fn save(&self){}}fn local_fields(){let Local {a,engine,b}=Local::load();engine.save();}fn local_rest(){let (a,engine,..)=Local::load();engine.save();}")?;
    f.write("src/useit.rs","use crate::{Bundle,RustGraph};fn fields(){let Bundle {a,engine,b}=Bundle::load();engine.save();}fn rest(){let (a,engine,..)=Bundle::load();engine.save();}fn valid(){let mut g=RustGraph::open_readonly_offline()?.unwrap();g.search();}")?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    for name in ["fields", "rest", "local_fields", "local_rest"] {
        assert!(
            !edges(&c, name)?.iter().any(|s| s.ends_with("::save")),
            "{name}"
        );
    }
    assert!(edges(&c, "valid")?.contains(&"RustGraph::search".to_owned()));
    Ok(())
}

#[test]
fn review_object_increment() -> Result {
    let f = Temp::new()?;
    f.write("factory.cjs","const {one}=require('./impl');function createApi(){return {start:one}} module.exports={createApi};")?;
    f.write(
        "app.cjs",
        "const {createApi}=require('./factory');function client(){const v=createApi();v.start();}",
    )?;
    for (body, target) in [("", "?"), ("function one(){}", "one")] {
        f.write("impl.cjs", &format!("module.exports={{one}};\n{body}"))?;
        let g = f.sync()?;
        let c = Connection::open(g.db_path())?;
        assert_eq!(edges(&c, "client")?, ["createApi", target]);
    }
    // No import or ordinary call mentions the implementation in this case.
    for (body, target) in [("", "?"), ("function localImpl(){}", "localImpl")] {
        f.write("factory.cjs",&format!("function createApi(){{return {{start:localImpl}}}} module.exports={{createApi}};\n{body}"))?;
        let g = f.sync()?;
        let c = Connection::open(g.db_path())?;
        assert_eq!(edges(&c, "client")?, ["createApi", target]);
    }
    Ok(())
}

#[test]
fn review_module_increment() -> Result {
    let f = Temp::new()?;
    f.write(
        "src/model.rs",
        "pub struct Engine;impl Engine {pub fn run(){}}",
    )?;
    f.write("src/useit.rs", "fn invoke(){crate::api::Engine::run();}")?;
    for present in [true, false, true] {
        f.write(
            "src/api.rs",
            if present {
                "pub use crate::model::Engine;"
            } else {
                ""
            },
        )?;
        let g = f.sync()?;
        let c = Connection::open(g.db_path())?;
        assert_eq!(
            edges(&c, "invoke")?,
            [if present { "Engine::run" } else { "?" }]
        );
    }
    Ok(())
}

#[test]
fn review_cochange() -> Result {
    let f = Temp::new()?;
    if std::env::var_os("R4_COCHANGE").is_none() {
        assert!(
            Command::new(std::env::current_exe()?)
                .args(["--exact", "review_cochange", "--nocapture"])
                .env("R4_COCHANGE", "1")
                .env("GIT_DIR", f.0.join("foreign"))
                .env("GIT_WORK_TREE", f.0.join("elsewhere"))
                .status()?
                .success()
        );
        return Ok(());
    }
    let git = |args: &[&str]| -> Result {
        assert!(
            Command::new("git")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .current_dir(f.repo())
                .args(args)
                .status()?
                .success()
        );
        Ok(())
    };
    fs::create_dir(f.repo())?;
    git(&["init", "-q"])?;
    for i in 0..4 {
        for file in ["a.rs", "b.rs"] {
            f.write(file, &format!("fn f{i}(){{}}"))?;
        }
        git(&["add", "."])?;
        git(&[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "pair",
        ])?;
    }
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    assert_eq!(c.query_row("select count(*) from cg_cochange where file_a='a.rs' and file_b='b.rs' and co_commits>=3",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(
        c.query_row(
            "select value from cg_meta where key='cochange_complete'",
            [],
            |r| r.get::<_, String>(0)
        )?,
        "1"
    );
    Ok(())
}

#[test]
fn review_parent_path() -> Result {
    let f = Temp::new()?;
    f.write("src/lib.rs", "mod parent;mod sub;")?;
    f.write(
        "src/parent.rs",
        r#"mod child;mod sub;#[path="custom_child.rs"] mod custom_child;#[path="other.rs"] mod sibling;"#,
    )?;
    f.write("src/other.rs", "pub fn extra(){}")?;
    for path in ["src/sub.rs", "src/parent/sub.rs"] {
        f.write(path, "pub fn item(){}")?;
    }
    for path in ["src/parent/child.rs", "src/custom_child.rs"] {
        f.write(
            path,
            "use super::sub::item;use super::sibling::extra;pub fn call(){item();extra();}",
        )?;
    }
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    assert_eq!(c.query_row("select count(*) from cg_edges where edge_kind='calls' and dst_name='extra' and dst_rel_path='src/other.rs'",[],|r|r.get::<_,i64>(0))?,2);
    assert_eq!(c.query_row("select count(*) from cg_edges where edge_kind='calls' and dst_name='item'  and dst_rel_path='src/parent/sub.rs'",[],|r|r.get::<_,i64>(0))?,2);
    Ok(())
}
