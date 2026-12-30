use rusqlite::Connection;
use std::{fs, path::PathBuf};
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
            "r7-{}-{}",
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
#[test]
fn missing_database_is_sqlite_error() -> Result {
    let f = Temp::new()?;
    assert!(matches!(
        t3_rustgraph::schema::open_readonly_offline(&f.0.join("missing")),
        Err(t3_core::T3Error::Sqlite(_))
    ));
    assert_eq!(fs::read_dir(&f.0)?.count(), 0);
    Ok(())
}
fn fixture() -> Result<Temp> {
    let f = Temp::new()?;
    for (file, source) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"packages/*\",\"libs/*\"]",
        ),
        (
            "packages/model/Cargo.toml",
            "[package]\nname = \"my-api\"\n[lib]\npath = \"entry.rs\"",
        ),
        (
            "packages/model/entry.rs",
            "pub mod context; pub use context::*; pub fn root_fn(){} #[path=\"somewhere/a.rs\"] mod a;",
        ),
        (
            "packages/model/context.rs",
            "pub mod v3; pub use v3::*; pub struct Invoice; impl Invoice {pub fn pay(&self){}}",
        ),
        ("packages/model/context/v3.rs", "pub fn brief(){}"),
        ("packages/model/somewhere/a.rs", "mod c;"),
        (
            "packages/model/somewhere/a/c.rs",
            "use super::super::root_fn; fn ancestor(){root_fn();}",
        ),
        ("libs/decoy/Cargo.toml", "[package]\nname=\"decoy\""),
        (
            "libs/decoy/src/lib.rs",
            "pub struct Invoice; impl Invoice { pub fn pay(&self){} } pub fn brief(){}",
        ),
        ("libs/app/Cargo.toml", "[package]\nname=\"app\""),
        (
            "libs/app/src/lib.rs",
            r#"use my_api::{self as graph,Invoice}; use my_api::context::{self as bar};
 fn alias(){graph::brief();} fn direct_alias(){bar::brief();} fn nested(){graph::context::brief();}
 fn deep(){bar::v3::brief();} fn staticpay(){bar::Invoice::pay();}
 fn borrowed(g:&mut Invoice){g.pay();} fn cloned(g:Arc<Invoice>){let h=g.clone(); h.pay();}
 fn destructure(&g:&Invoice){g.pay();} fn tuple(){let (g,_):(Box<Invoice>,R)=make();g.pay();}
 fn wrong(){graph::unknown();} fn unknown(){}"#,
        ),
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@lib":["lib/index"]}}}"#,
        ),
        ("lib/index.ts", "export * from './barrel';"),
        (
            "lib/barrel.ts",
            "export * as api from './sub'; export * from './sub';",
        ),
        (
            "lib/sub.ts",
            "export class Billing { charge(){} } export class Other {} export async function create<T>():Promise<Billing | null | undefined>{throw 0;} export function bad():Billing|Other{throw 0;} export class T { charge(){} } export function generic<T>():T{throw 0;}",
        ),
        (
            "caller.ts",
            r#"import * as ns from '@lib'; import {api,Billing,Other,bad,generic} from './lib/barrel';
 async function awaited(){const s=await ns.create<string>();s.charge();}
 async function inline(){(await api.create()).charge();}
 function optional(s?:Billing){s.charge();} function nullable(s:Billing|null|undefined){s.charge();}
 function ctor(){new ns.Billing().charge();} function ctor2(){const s=new Billing<string>();s.charge();}
 function ambiguous(s:Billing|Other){s.charge();} function unionbad(){const s=bad();s.charge();}
 function genericbad(){const s=generic();s.charge();}"#,
        ),
        (
            "client.py",
            r#"class Client:
 def send(self): pass
class Other: pass
async def create_client() -> Awaitable[Client]: pass
def maybe() -> Union[Client,None]: pass
def flag() -> bool: pass
def bad_py() -> Client | Other: pass"#,
        ),
        (
            "caller.py",
            r#"from client import Client, create_client, maybe, flag, bad_py
async def pyawait():
 c=await create_client()
 c.send()
async def pyinline(): (await create_client()).send()
def pyparam(c:Client): c.send()
def pydefault(c:Optional[Client]=None): c.send()
def pyassign():
 c:Client | None = None
 c.send()
def pyunion():
 c=maybe()
 c.send()
def pybad():
 c=bad_py()
 c.send()
def pyflag():
 c=flag()
 c.send()"#,
        ),
        ("go.mod", "module example.org/demo\n"),
        (
            "pkg/a.go",
            r#"package pkg
type Service struct{}
func (s *Service) Charge(){}
func New() (*Service,error){return nil,nil}
func Reverse() (err error, svc *Service){return}
func Pair() (a,b *Service){return}
type Other struct{}
func NewOther() *Other{return nil}
func Single() *Service{return nil}
func helper(){}
func Exported(){}"#,
        ),
        (
            "pkg/b.go",
            r#"package pkg
func First(){s,e:=New(); s.Charge()}
func Second(){e,s:=Reverse(); s.Charge()}
func Group(){_,s:=Pair(); s.Charge()}
func Multiple(){a,b:=NewOther(),Single(); b.Charge()}
func Param(a,b *Service){b.Charge()}
func Literal(){s:=&Service{};s.Charge()}
func Same(){helper();Exported()}
func Wrong(){s,e:=New(); e.Charge(); foreign(); testOnly()}"#,
        ),
        ("pkg/a_test.go", "package pkg\nfunc testOnly(){}"),
        (
            "other/c.go",
            r#"package other
import "example.org/demo/pkg"
func foreign(){}
func Imported(){s,e:=pkg.New();s.Charge()}
func Forward()*pkg.Service{return nil}
func Qualified(){s:=Forward();s.Charge()}"#,
        ),
    ] {
        f.write(file, source)?;
    }
    Ok(f)
}
fn calls(c: &Connection, caller: &str) -> Result<Vec<String>> {
    Ok(c.prepare("select d.rel_path||':'||d.qualified_name from cg_edges e join cg_symbols s on s.id=e.src_symbol_id join cg_symbols d on d.id=e.dst_symbol_id where s.name=?1 and edge_kind='calls'")?.query_map([caller],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?)
}
#[test]
fn wave2_four_language_precision_and_recall() -> Result {
    let f = fixture()?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    let mut expected = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    let mut total = 0;
    let mut hits = 0;
    let mut stats = Vec::new();
    for (lang, groups) in [
        (
            "rust",
            vec![
                (
                    "alias direct_alias nested deep",
                    "packages/model/context/v3.rs:brief",
                ),
                ("ancestor", "packages/model/entry.rs:root_fn"),
                (
                    "staticpay borrowed cloned destructure tuple",
                    "packages/model/context.rs:Invoice::pay",
                ),
            ],
        ),
        (
            "ts",
            vec![
                ("awaited inline", "lib/sub.ts:create"),
                (
                    "awaited inline optional nullable ctor ctor2",
                    "lib/sub.ts:Billing.charge",
                ),
            ],
        ),
        (
            "py",
            vec![
                ("pyawait pyinline", "client.py:create_client"),
                ("pyunion", "client.py:maybe"),
                (
                    "pyawait pyinline pyparam pydefault pyassign pyunion",
                    "client.py:Client.send",
                ),
            ],
        ),
        (
            "go",
            vec![
                (
                    "First Second Group Multiple Param Literal Imported Qualified",
                    "pkg/a.go:Service::Charge",
                ),
                ("First Imported", "pkg/a.go:New"),
                ("Second", "pkg/a.go:Reverse"),
                ("Group", "pkg/a.go:Pair"),
                ("Multiple", "pkg/a.go:Single"),
                ("Multiple", "pkg/a.go:NewOther"),
                ("Qualified", "other/c.go:Forward"),
                ("Same", "pkg/a.go:helper"),
                ("Same", "pkg/a.go:Exported"),
            ],
        ),
    ] {
        let (mut n, mut ok) = (0, 0);
        for (names, dst) in groups {
            for name in names.split_whitespace() {
                expected.entry(name).or_default().push(dst);
                n += 1;
                let found = calls(&c, name)?;
                if found.iter().any(|x| x == dst) {
                    ok += 1;
                } else {
                    eprintln!("miss {name} {found:?}");
                }
            }
        }
        stats.push(format!("{lang}={ok}/{n}"));
        total += n;
        hits += ok;
    }
    let mut fp = 0;
    expected.extend([
        ("wrong", vec![]),
        ("ambiguous", vec![]),
        ("unionbad", vec!["lib/sub.ts:bad"]),
        ("genericbad", vec!["lib/sub.ts:generic"]),
        ("pybad", vec!["client.py:bad_py"]),
        ("pyflag", vec!["client.py:flag"]),
        ("Wrong", vec!["pkg/a.go:New"]),
    ]);
    for (name, targets) in expected {
        for item in calls(&c, name)? {
            if !targets.contains(&item.as_str()) {
                eprintln!("unexpected {name} {item}");
                fp += 1;
            }
        }
    }
    println!("Wave2 {} total={hits}/{total} fp={fp}", stats.join(" "));
    assert_eq!((hits, fp), (total, 0));
    Ok(())
}

#[test]
fn regular_file_and_readonly_guards() -> Result {
    let f = Temp::new()?;
    let path = f.0.join("graph.sqlite");
    use t3_core::{T3Error, open_regular_file_nofollow_fast as open};
    use t3_rustgraph::schema::open_readonly_offline as readonly;
    assert!(matches!(open(&path),Err(T3Error::Io(e)) if e.kind()==std::io::ErrorKind::NotFound));
    #[cfg(unix)]
    assert!(matches!(open(&f.0), Err(T3Error::PathOutsideRoot { .. })));
    fs::write(&path, b"SQLite format 3\0")?;
    assert!(readonly(&path).is_err());
    for index in [18, 19] {
        let mut header = *b"SQLite format 3\0\0\0\x01\x01";
        header[index] = 2;
        fs::write(&path, header)?;
        assert!(
            matches!(readonly(&path),Err(T3Error::Sqlite(e)) if e.contains("WAL database refused"))
        );
    }
    #[cfg(unix)]
    {
        let link = f.0.join("link");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(matches!(open(&link), Err(T3Error::SymlinkEscape { .. })));
        assert!(matches!(
            readonly(&link),
            Err(T3Error::SymlinkEscape { .. })
        ));
    }
    fs::write(f.0.join("graph.sqlite-wal"), b"x")?;
    assert!(matches!(readonly(&path),Err(T3Error::Sqlite(e)) if e.contains("missing -shm")));
    Ok(())
}

#[test]
fn hook_then_edge_lookup_preserves_files() -> Result {
    let f = Temp::new()?;
    f.write("main.rs", "fn start(){finish();} fn finish(){}")?;
    let g = f.sync()?;
    let db = g.db_path().to_owned();
    let skeleton = g.project_skeleton(24, 24)?;
    drop(g);
    let fingerprint = || -> Result<_> {
        let mut entries = Vec::new();
        for item in fs::read_dir(db.parent().ok_or("parent")?)? {
            let item = item?;
            let meta = item.metadata()?;
            entries.push((item.file_name(), meta.len(), meta.modified()?));
        }
        entries.sort();
        Ok(entries)
    };
    let before = fingerprint()?;
    let ro = RustGraph::open_readonly_offline(&f.0.join("hub"), &Identity::bind(f.repo())?)?
        .ok_or("graph")?;
    assert_eq!(ro.project_skeleton(24, 24)?, skeleton);
    for _ in 0..2 {
        assert!(
            ro.callees("start", 1, 10)?
                .iter()
                .any(|e| e.dst_symbol_id.is_some() && e.dst_name == "finish")
        );
    }
    drop(ro);
    assert_eq!(before, fingerprint()?);
    Ok(())
}

#[test]
fn incremental_mount_reexport_and_go_package() -> Result {
    let f = fixture()?;
    f.write(
        "packages/model/entry.rs",
        r#"#[path="nested/redirect.rs"] pub mod api; pub use api::*; pub mod one; pub mod two;"#,
    )?;
    f.write("packages/model/one.rs", "pub fn send(){}")?;
    f.write("packages/model/two.rs", "pub fn send(){}")?;
    f.write(
        "packages/model/nested/redirect.rs",
        "pub use crate::one::send;",
    )?;
    f.write("packages/model/nested/redirect/sub.rs", "pub fn more(){}")?;
    f.write("libs/app/src/lib.rs","fn direct(){my_api::send();} fn mounted(){my_api::api::send();} fn below(){my_api::api::sub::more();}")?;
    f.write("pkg/b.go", "package pkg\nfunc Refresh(){fresh()}")?;
    for dest in ["one", "two", "one"] {
        f.write(
            "packages/model/nested/redirect.rs",
            &format!("pub mod sub; pub use crate::{dest}::send;"),
        )?;
        f.write(
            "pkg/a.go",
            if dest == "two" {
                "package pkg\nfunc fresh(){}"
            } else {
                "package pkg\nfunc gone(){}"
            },
        )?;
        let g = f.sync()?;
        let c = Connection::open(g.db_path())?;
        for name in ["direct", "mounted"] {
            assert_eq!(
                calls(&c, name)?,
                [format!("packages/model/{dest}.rs:send")],
                "{name}"
            );
        }
        assert_eq!(
            calls(&c, "below")?,
            ["packages/model/nested/redirect/sub.rs:more"]
        );
        assert_eq!(calls(&c, "Refresh")?.len(), usize::from(dest == "two"));
    }
    Ok(())
}

#[test]
fn typed_wrappers_and_shadowing() -> Result {
    let f = fixture()?;
    f.write(
        "libs/app/src/lib.rs",
        r#"use my_api::Invoice;
 struct State { identity: Option<Invoice> }
 impl State { fn field(&self){let id=self.identity.as_ref().ok_or(())?;id.pay();} }
 fn shared(g:&Invoice){g.pay();}
 fn refpat(g:&Invoice){let &h=g;h.pay();}
 fn pinned(g:Pin<Box<Invoice>>){let h=g.as_mut();h.pay();}
 fn owned(g:Rc<Invoice>){let h=g.to_owned();h.pay();}
 fn boxed(){let g:Box<Invoice>=make();g.pay();}
 fn result(g:Result<Invoice,Error>){g.pay();}
 fn option(g:Option<Invoice>){g.pay();}
 fn unpack(g:Option<Invoice>){let h=g.as_deref().unwrap();h.pay();}
 fn missing(){my_api::missing();my_api::context::other();}
 fn other(){}"#,
    )?;
    f.write(
        "lib/more.js",
        "export class JsClient{run(){}} export async function createJs(){return new JsClient();}",
    )?;
    f.write("more.js","import * as lib from './lib/more'; async function js(){const c=await lib.createJs();c.run();}")?;
    f.write(
        "more.ts",
        r#"import {Billing,create} from '@lib';
 async function local(){const s=await create();s.charge();}
 async function genericCall(){const s=await create<string>();s.charge();}
 function typed(){const s:Billing|undefined=make();s.charge();}
 function directCtor(){new Billing().charge();}"#,
    )?;
    f.write("unrelated.py", "class Hidden:\n def send(self): pass")?;
    f.write(
        "more.py",
        r#"from client import Client
def no_import(c: Hidden): c.send()
def hidden() -> Hidden: pass
def unrelated(): hidden().send()
def wrong_union() -> Union[Client,Hidden]: pass
def nope(): wrong_union().send()
def client_a() -> Client: pass
def client_b() -> Optional[Client]: pass
def client_c() -> None | Client: pass
def client_d() -> Client | None: pass
def client_e() -> Coroutine[Any,Any,Client]: pass
def plain(): client_a().send()
def opt(): client_b().send()
def left(): client_c().send()
def right(): client_d().send()
async def coro(): (await client_e()).send()"#,
    )?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    for (names, expected) in [
        (
            "field shared refpat pinned owned boxed unpack",
            "packages/model/context.rs:Invoice::pay",
        ),
        (
            "local genericCall typed directCtor",
            "lib/sub.ts:Billing.charge",
        ),
        ("js", "lib/more.js:JsClient.run"),
        ("plain opt left right coro", "client.py:Client.send"),
    ] {
        for name in names.split_whitespace() {
            let found = calls(&c, name)?;
            assert!(found.iter().any(|p| p == expected), "{name} {found:?}");
        }
    }
    for name in [
        "result",
        "option",
        "missing",
        "no_import",
        "unrelated",
        "nope",
    ] {
        assert!(
            calls(&c, name)?
                .iter()
                .all(|p| p.ends_with(":hidden") || p.ends_with(":wrong_union")),
            "{name} {:?}",
            calls(&c, name)?
        );
    }
    Ok(())
}

#[test]
fn alias_beats_unrelated_file_and_test_imports_are_excluded() -> Result {
    let f = fixture()?;
    f.write(
        "libs/app/src/graph.rs",
        "pub fn brief(){} pub fn unknown(){}",
    )?;
    f.write(
        "other/check.go",
        r#"package other
import "example.org/demo/pkg"
func Cross(){pkg.TestOnly()}"#,
    )?;
    f.write("pkg/a_test.go", "package pkg\nfunc TestOnly(){}")?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    assert_eq!(calls(&c, "alias")?, ["packages/model/context/v3.rs:brief"]);
    assert!(calls(&c, "wrong")?.is_empty());
    assert!(calls(&c, "Cross")?.is_empty());
    Ok(())
}

#[test]
fn generic_annotations_preserve_outer_owner() -> Result {
    let f = Temp::new()?;
    f.write(
        "billing.ts",
        r#"export class Billing<T> { charge(){} }
 export class Other {}
 export async function createGeneric(): Promise<Billing<number>> {throw 0;}
 export async function createMap(): Promise<Map<string, Billing>> {throw 0;}"#,
    )?;
    f.write(
        "consumer.ts",
        r#"import {Billing,Other,createGeneric,createMap} from './billing';
 function explicitGeneric(){const s: Billing<string> | null = make();s.charge();}
 async function asyncGeneric(){const s=await createGeneric();s.charge();}
 function nestedGeneric(s: Billing<Map<string, number | null>>){s.charge();}
 function mapBinding(){const m: Map<string, Billing> = make();m.charge();}
 async function mapReturn(){const m=await createMap(); m.charge();}
 function ambiguousGeneric(s: Billing<string> | Other){s.charge();}"#,
    )?;
    let g = f.sync()?;
    let c = Connection::open(g.db_path())?;
    for name in [
        "explicitGeneric",
        "asyncGeneric",
        "nestedGeneric",
        "mapBinding",
        "mapReturn",
        "ambiguousGeneric",
    ] {
        let found = calls(&c, name)?;
        assert_eq!(
            found.iter().any(|s| s.ends_with(".charge")),
            matches!(name, "explicitGeneric" | "asyncGeneric" | "nestedGeneric"),
            "{name} {found:?}"
        );
    }
    Ok(())
}

#[test]
fn base_snapshot_refreshes_layout_after_schema_changes() -> Result {
    use t3_rustgraph::{context::ContextView, hook_recall_readonly};
    let f = Temp::new()?;
    f.write("lib.rs", "fn leaf(){} fn start(){leaf();}")?;
    let path = f.sync()?.db_path().to_owned();
    let id = Identity::bind(f.repo())?;
    let read = || RustGraph::open_readonly_offline(&f.0.join("hub"), &id);
    let ro = read()?.ok_or("graph")?;
    let db = Connection::open(&path)?;
    let recall = || hook_recall_readonly(ContextView::Store(&ro), Some("`leaf`"), 8, 6, 8);
    assert_eq!(recall()?.skeleton.total_files, 1);
    assert_eq!(recall()?.hits.first().map(|s| s.caller_count), Some(1));
    db.execute_batch("ALTER TABLE cg_edges RENAME TO hidden_edges")?;
    assert_eq!(recall()?.skeleton.total_files, 0);
    db.execute_batch("ALTER TABLE hidden_edges RENAME TO cg_edges")?;
    assert_eq!(recall()?.skeleton.total_files, 1);
    assert_eq!(recall()?.hits.first().map(|s| s.caller_count), Some(1));
    drop(db);
    drop(ro);
    fs::write(&path, b"SQLite format 3\0")?;
    assert!(read().is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn readonly_rejects_symlink_parent_before_sidecars() -> Result {
    use t3_core::{T3Error, open_regular_file_nofollow_fast as open};
    use t3_rustgraph::schema::open_readonly_offline as readonly;
    let f = Temp::new()?;
    let real = f.0.join("real");
    fs::create_dir(&real)?;
    let link = f.0.join("sym_dir");
    std::os::unix::fs::symlink(&real, &link)?;
    Connection::open(real.join("graph.sqlite"))?
        .execute_batch("CREATE TABLE sample(id INTEGER) STRICT")?;
    assert!(matches!(
        readonly(&real.join("missing.sqlite")),
        Err(T3Error::Sqlite(_))
    ));
    let mut missed = Vec::new();
    for name in ["graph.sqlite", "missing.sqlite", "../real/graph.sqlite"] {
        let path = link.join(name);
        if !matches!(open(&path), Err(T3Error::SymlinkEscape { .. })) {
            missed.push(("open", name));
        }
        if !matches!(readonly(&path), Err(T3Error::SymlinkEscape { .. })) {
            missed.push(("schema", name));
        }
    }
    assert!(missed.is_empty(), "{missed:?}");
    fs::write(real.join("graph.sqlite-wal"), b"x")?;
    assert!(matches!(
        readonly(&link.join("graph.sqlite")),
        Err(T3Error::SymlinkEscape { .. })
    ));
    Ok(())
}

#[cfg(unix)]
#[test]
fn readonly_rejects_symlink_hub_without_writes() -> Result {
    let f = Temp::new()?;
    f.write("lib.rs", "fn start(){}")?;
    let path = f.sync()?.db_path().to_owned();
    let link = f.0.join("sym_hub");
    std::os::unix::fs::symlink(f.0.join("hub"), &link)?;
    let id = Identity::bind(f.repo())?;
    let before = fs::metadata(&path)?;
    let result = RustGraph::open_readonly_offline(&link, &id);
    let after = fs::metadata(&path)?;
    assert_eq!(
        (before.len(), before.modified()?),
        (after.len(), after.modified()?)
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        assert!(
            !path
                .with_file_name(format!("graph.sqlite{suffix}"))
                .try_exists()?
        );
    }
    assert!(matches!(
        result,
        Err(t3_core::T3Error::SymlinkEscape { .. })
    ));
    Ok(())
}
