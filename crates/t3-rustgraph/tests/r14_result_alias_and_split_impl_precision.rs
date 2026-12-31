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
            "r14-{}-{}",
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
const ALIAS: &str =
    "pub type Res<T> = core::result::Result<T, Error>; pub type Opt<T> = std::option::Option<T>;";
const STORE: &str = "use t3_core::Foo as Item; pub struct Owner { direct: Item, shared: Arc<Item>, cell: RefCell<Item>, lock: Mutex<Item>, opt: Option<Item>, list: Vec<Item> }";
const MAKE: &str = "use t3_core::{T3Result as Res, Foo, Opt}; type Local<T> = Res<T>; pub fn make()->Local<Foo>{loop{}} pub fn pair()->Res<(Foo,Other)>{loop{}} pub fn double()->Res<Opt<Foo>>{loop{}} pub fn both()->Opt<(Foo,Other)>{loop{}} pub struct Other; impl Other {pub fn second(&self){}}";
fn fixture() -> Result<Temp> {
    let f = Temp::new()?;
    for (path, body) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers=[\"core\",\"app\",\"decoy\"]",
        ),
        ("core/Cargo.toml", "[package]\nname=\"t3-core\""),
        ("app/Cargo.toml", "[package]\nname=\"app\""),
        ("decoy/Cargo.toml", "[package]\nname=\"decoy\""),
        (
            "decoy/src/lib.rs",
            "pub struct Owner { direct:Foo } pub struct Foo; impl Foo {pub fn hit(&self){} pub fn start(){}}",
        ),
        (
            "core/src/lib.rs",
            "mod types; mod methods; mod errors; pub use errors::{Res as T3Result,Opt}; pub use types::{Foo,Alias};",
        ),
        ("core/src/errors.rs", ALIAS),
        ("core/src/types.rs", "pub struct Foo; pub type Alias=Foo;"),
        (
            "core/src/methods.rs",
            "use crate::Foo; impl Foo {pub fn start(){} pub fn hit(&self){} pub fn map(&self){} pub fn len(&self){} pub fn is_some(&self){} pub fn nested()->crate::T3Result<Option<Self>>{loop{}} pub fn tuple()->crate::T3Result<(Self,Report)>{loop{}}}",
        ),
        ("app/src/store.rs", STORE),
        ("app/src/make.rs", MAKE),
        (
            "app/src/extra.rs",
            "use crate::store::Owner; impl Owner {fn extra(&self){self.shared.hit();} fn guarded(&self){self.lock.lock().unwrap().hit();}}",
        ),
        (
            "app/src/actions.rs",
            r#"use crate::store::Owner;
 impl Owner {
 fn direct(&self){self.direct.hit();}
 fn cell(&self){self.cell.borrow().hit();}
 fn optional(&self){self.opt.as_ref().unwrap().hit();}
 fn bad(&self){self.opt.hit();self.list.hit();self.opt.as_ref().map(f);self.list.len();self.opt.is_some();self.missing.leak();self.cell.hit();}
 }"#,
        ),
        (
            "app/src/lib.rs",
            r#"pub use t3_core as api; mod store; mod actions; mod extra; mod make;
 use make::{make,pair,both,double}; use t3_core::{Foo,Alias as Graph};
 type Here<T>=Option<T>; fn here()->Here<Foo>{loop{}}
 fn local(){here().unwrap().hit();}
 fn imported(){make().unwrap().hit();}
 fn nested(){Foo::nested().unwrap().unwrap().hit();}
 fn double_slot(){double().unwrap().unwrap().hit();}
 fn first(){let Ok((x,_))=pair() else{return};x.hit();}
 fn slots(){let Option::Some((a,b))=both() else{return};a.hit();b.second();}
 fn tuple(){let (x,_)=Foo::tuple()?;x.hit();}
 fn static_call(){Graph::start();t3_core::Alias::start();}
 fn leak(){}"#,
        ),
        ("app/tests/api.rs", "fn facade(){app::api::Alias::start();}"),
        (
            "app/src/negative.rs",
            r#"use t3_core::Foo; use crate::make::pair;
 struct Wrapper<T>(T); type BoxedList<T>=Vec<T>; type FakeResult<T>=Vec<T>;
 type Cycle<T>=Loop<T>; type Loop<T>=Cycle<T>;
 type FixedResult=Result<Foo,Err>; type Swapped<A,B>=Result<B,A>; fn swapped()->Swapped<Foo,Other>{loop{}} fn fixed()->FixedResult{loop{}}
 fn a()->Vec<Foo>{loop{}} fn b()->Wrapper<Foo>{loop{}} fn c()->BoxedList<Foo>{loop{}}
 fn d()->FakeResult<Foo>{loop{}} fn e()->T3Result<Foo>{loop{}} fn f()->Cycle<Foo>{loop{}}
 fn bad_wrap(){fixed().hit();swapped().hit();a().hit();b().hit();c().hit();d().hit();e().hit();f().hit();}
 fn rest(){let Ok((..,x))=pair() else{return};x.hit();}
 fn shadow(){let (x,_)=pair()?; let x=b();x.hit();}"#,
        ),
    ] {
        f.write(path, body)?;
    }
    Ok(f)
}
fn edges(g: &RustGraph) -> Result<Vec<String>> {
    let db = Connection::open(g.db_path())?;
    let mut s=db.prepare("SELECT a.name||'|'||e.dst_name||'|'||coalesce(b.rel_path||':'||b.qualified_name,'-') FROM cg_edges e JOIN cg_symbols a ON a.id=e.src_symbol_id LEFT JOIN cg_symbols b ON b.id=e.dst_symbol_id WHERE e.edge_kind='calls' ORDER BY 1")?;
    Ok(s.query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
#[test]
fn precision() -> Result {
    let f = fixture()?;
    let e = edges(&f.sync()?)?;
    let hits: Vec<_> = e
        .iter()
        .filter(|x| x.ends_with("core/src/methods.rs:Foo::hit"))
        .map(|x| x.split('|').next().unwrap_or(""))
        .collect();
    assert_eq!(
        hits,
        [
            "cell",
            "direct",
            "double_slot",
            "extra",
            "first",
            "guarded",
            "imported",
            "local",
            "nested",
            "optional",
            "slots",
            "tuple"
        ],
        "{e:#?}"
    );
    assert_eq!(
        e.iter()
            .filter(|x| x.ends_with("core/src/methods.rs:Foo::start"))
            .count(),
        3
    );
    assert!(
        e.iter()
            .any(|x| x == "slots|second|app/src/make.rs:Other::second")
    );
    assert!(
        e.iter()
            .filter(|x| x.starts_with("bad|")
                || x.contains("|hit|")
                    && ["bad_wrap", "shadow", "rest"]
                        .iter()
                        .any(|s| x.starts_with(s)))
            .all(|x| x.ends_with("|-"))
    );
    Ok(())
}
fn parity(g: &RustGraph) -> Result {
    use t3_rustgraph::context::*;
    let s = g
        .build_resident_snapshot(&Default::default())?
        .ok_or("snapshot")?;
    for q in [
        "hit", "leak", "map", "len", "is_some", "bad", "direct", "first", "start", "second",
    ] {
        assert_eq!(s.callers(q, 2, 50), g.callers(q, 2, 50)?);
        assert_eq!(s.callees(q, 2, 50), g.callees(q, 2, 50)?);
        assert_eq!(s.impact(q, 2), g.impact(q, 2)?);
        let req = ContextRequestV3 {
            symbols: vec![q.into()],
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(context_pack_v3(ContextView::Store(g), &req)?)?,
            serde_json::to_value(context_pack_v3(ContextView::Resident(&s), &req)?)?
        );
    }
    assert!(g.callers("leak", 2, 50)?.is_empty());
    assert!(g.impact("leak", 2)?.affected_symbols.is_empty());
    Ok(())
}
#[test]
fn field_residuals() -> Result {
    let f = fixture()?;
    let g = f.sync()?;
    parity(&g)?;
    assert!(edges(&g)?.contains(&"bad|leak|-".to_string()));
    let db = Connection::open(g.db_path())?;
    let count:i64=db.query_row("SELECT count(*) FROM cg_edges WHERE dst_scope_rel GLOB '@field:Owner::missing|*' AND dst_name='leak' AND dst_symbol_id IS NULL",[],|r|r.get(0))?;
    assert_eq!(count, 1);
    Ok(())
}
#[test]
fn incremental() -> Result {
    let f = fixture()?;
    let initial = edges(&f.sync()?)?;
    for (i, (path, src)) in [
        (
            "core/src/errors.rs",
            ALIAS.replace("core::result::Result<T, Error>", "Vec<T>"),
        ),
        (
            "core/src/errors.rs",
            ALIAS.replace("core::result::Result<T, Error>", "Option<T>"),
        ),
        ("core/src/errors.rs", ALIAS.into()),
        (
            "app/src/store.rs",
            STORE.replace("direct: Item", "direct: Other"),
        ),
        ("app/src/store.rs", STORE.replace("direct: Item,", "")),
        ("app/src/store.rs", STORE.into()),
        (
            "app/src/make.rs",
            MAKE.replace("Local<Foo>", "Local<Other>"),
        ),
        ("app/src/make.rs", MAKE.into()),
    ]
    .into_iter()
    .enumerate()
    {
        f.write(path, &src)?;
        let warm = edges(&f.sync()?)?;
        let cold =
            RustGraph::open_or_sync(&f.0.join(format!("cold{i}")), &Identity::bind(f.repo())?)?.0;
        assert_eq!(warm, edges(&cold)?, "{i}");
        if matches!(i, 0 | 3 | 4 | 6) {
            assert_ne!(warm, initial, "{i}");
        }
    }
    Ok(())
}
#[test]
fn linked_overlay() -> Result {
    let f = fixture()?;
    let wt = f.0.join("linked");
    for args in [
        vec!["init", "-q"],
        vec![
            "worktree",
            "add",
            "--orphan",
            "-b",
            "overlay",
            wt.to_str().ok_or("path")?,
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .current_dir(f.repo())
                .args(args)
                .status()?
                .success()
        );
    }
    fn copy(src: &std::path::Path, dst: &std::path::Path) -> Result {
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            if e.file_name() == ".git" {
                continue;
            }
            let p = dst.join(e.file_name());
            if e.path().is_dir() {
                copy(&e.path(), &p)?;
            } else {
                fs::copy(e.path(), p)?;
            }
        }
        Ok(())
    }
    copy(&f.repo(), &wt)?;
    let id = Identity::bind(&wt)?;
    let base = f.sync()?.callers("hit", 1, 50)?;
    for (i, (path, change)) in [
        ("app/src/store.rs", Some(STORE)),
        ("app/src/store.rs", Some("pub struct Owner;")),
        ("app/src/store.rs", None),
        ("app/src/store.rs", Some(STORE)),
        ("core/src/errors.rs", Some("pub type Res<T>=Vec<T>;")),
        ("core/src/errors.rs", None),
        ("core/src/errors.rs", Some(ALIAS)),
        ("app/src/make.rs", Some("pub fn make()->usize{0}")),
        ("app/src/make.rs", None),
        ("app/src/make.rs", Some(MAKE)),
    ]
    .into_iter()
    .enumerate()
    {
        let file = wt.join(path);
        if let Some(src) = change {
            fs::write(file, src)?;
        } else {
            fs::remove_file(file)?;
        }
        let warm = RustGraph::open_or_sync(&f.0.join("hub"), &id)?.0;
        assert!(warm.status()?.is_linked_worktree);
        let cold = RustGraph::open_or_sync(&f.0.join(format!("cold{i}")), &id)?.0;
        assert_eq!(edges(&warm)?, edges(&cold)?);
        assert_eq!(warm.callers("hit", 1, 50)?, cold.callers("hit", 1, 50)?);
        assert_eq!(
            warm.callers("hit", 1, 50)?.len() < base.len(),
            matches!(i, 1 | 2 | 4 | 5 | 7 | 8)
        );
        parity(&warm)?;
    }
    assert_eq!(base, f.sync()?.callers("hit", 1, 50)?);
    Ok(())
}

#[test]
fn annotated_pair_slots() -> Result {
    let f = Temp::new()?;
    f.write(
        "p.ts",
        r#"class A { run(){} } class B { run(){} }
async function pair():Promise<[A, B]>{throw 0}
async function ts(){const [a,b]=await pair(); a.run(); b.run();}"#,
    )?;
    f.write(
        "p.py",
        r#"class Left:
    def act(self): pass
class Right:
    def act(self): pass
def make() -> Optional[Tuple[Left, Right]]: pass
def py():
    a,b = make()
    a.act()
    b.act()
"#,
    )?;
    let e = edges(&f.sync()?)?;
    for expected in [
        "ts|run|p.ts:A.run",
        "ts|run|p.ts:B.run",
        "py|act|p.py:Left.act",
        "py|act|p.py:Right.act",
    ] {
        assert!(e.iter().any(|x| x == expected), "{e:?}");
    }
    Ok(())
}

#[test]
fn lifetime_and_generic_owners() -> Result {
    let f = Temp::new()?;
    f.write(
        "src/lib.rs",
        r#"mod actions;
pub struct Snap<'a>(&'a str); impl<'a> Snap<'a>{pub fn owns(&self){}}
pub struct Foo; impl Foo {pub fn hit(&self){}}
pub struct Response<T>(T); impl<T> Response<T>{pub fn status(&self){}}
pub type MyResp<T>=Response<T>;
pub type BorrowedResult<'a,T>=Result<T,&'a str>;
pub type T3Result<T>=Result<T,Error>;
pub struct Holder<'a>{snap:Snap<'a>,resp:Response<Foo>}
impl<'a> Holder<'a>{fn local(&self){self.snap.owns();self.resp.status();}}
pub fn snap<'a>()->Snap<'a>{loop{}}
pub fn wrapped<'a>()->T3Result<Snap<'a>>{loop{}}
pub fn borrowed<'a>()->BorrowedResult<'a,Foo>{loop{}}
pub fn plain()->Response<Foo>{loop{}}
pub fn nested()->T3Result<Response<Foo>>{loop{}}
pub fn alias()->MyResp<Foo>{loop{}}
pub fn dynamic()->Response<dyn Read>{loop{}}
pub fn tuple()->Response<(Foo,Bar)>{loop{}}
fn same(){snap().owns();plain().status();}"#,
    )?;
    f.write("src/actions.rs",r#"use super::*;
impl<'a> Holder<'a>{fn split(&self){self.snap.owns();self.resp.status();} fn wrong(&self){self.resp.hit();}}
fn client(){snap().owns();wrapped().unwrap().owns();borrowed().unwrap().hit();plain().status();nested().unwrap().status();alias().status();dynamic().status();}
fn invalid(){plain().hit();alias().hit();let (x,_)=tuple();x.hit();}"#)?;
    let e = edges(&f.sync()?)?;
    for (method, expected) in [
        (
            "Snap::owns",
            vec!["client", "client", "local", "same", "split"],
        ),
        (
            "Response::status",
            vec![
                "client", "client", "client", "client", "local", "same", "split",
            ],
        ),
        ("Foo::hit", vec!["client"]),
    ] {
        let calls = e
            .iter()
            .filter(|x| x.ends_with(method))
            .filter_map(|x| x.split('|').next())
            .collect::<Vec<_>>();
        assert_eq!(calls, expected, "{e:#?}");
    }
    Ok(())
}

#[test]
fn inline_module_owners() -> Result {
    let f = Temp::new()?;
    f.write("lib.rs",r#"pub struct Foo; impl Foo{pub fn hit(&self){}}
mod tests{use super::Foo; struct Owner{direct:Foo} impl Owner{fn check(&self){self.direct.hit();}}
type Local<T>=Option<T>;fn create()->Local<Foo>{loop{}} fn check_alias(){create().unwrap().hit();}}"#)?;
    f.write(
        "other.rs",
        r#"use crate::Foo;
mod a{struct Owner{direct:Foo} impl Owner{fn ambiguous(&self){self.direct.hit();}}}
mod b{struct Owner{direct:Foo}}"#,
    )?;
    let e = edges(&f.sync()?)?;
    for caller in ["check", "check_alias"] {
        assert!(
            e.iter()
                .any(|x| x.starts_with(&format!("{caller}|")) && x.ends_with("lib.rs:Foo::hit")),
            "{e:?}"
        );
    }
    assert!(e.iter().any(|x| x == "ambiguous|hit|-"), "{e:?}");
    Ok(())
}

#[test]
fn unsupported_patterns_are_nonlexical() -> Result {
    use t3_rustgraph::context::*;
    let f = Temp::new()?;
    f.write(
        "lib.rs",
        "struct Foo; impl Foo{fn rust_probe(&self){}} fn pair()->Result<(Foo,Foo),Error>{loop{}}",
    )?;
    f.write(
        "bad.rs",
        "fn false_rust(){let Ok((..,x))=pair() else{return};x.rust_probe();}",
    )?;
    f.write("model.ts","export class Model {ts_probe(){}} export async function pair():Promise<[Model,Model]>{throw 0}")?;
    f.write(
        "bad.ts",
        "import {pair} from './model'; function false_ts(){const [a,b]=pair();a.ts_probe();}",
    )?;
    let g = f.sync()?;
    let s = g
        .build_resident_snapshot(&Default::default())?
        .ok_or("snapshot")?;
    for (q, bad) in [("rust_probe", "false_rust"), ("ts_probe", "false_ts")] {
        let markers:i64=Connection::open(g.db_path())?.query_row("SELECT count(*) FROM cg_edges WHERE dst_name=?1 AND dst_scope_rel='@pattern' AND dst_symbol_id IS NULL",[q],|row|row.get(0))?;
        assert_eq!(markers, 1, "{q}");
        assert_eq!(g.callers(q, 1, 50)?, s.callers(q, 1, 50));
        assert!(g.callers(q, 1, 50)?.is_empty(), "{q}");
        assert_eq!(g.impact(q, 2)?, s.impact(q, 2));
        assert!(g.impact(q, 2)?.affected_symbols.is_empty());
        let req = ContextRequestV3 {
            symbols: vec![q.into()],
            ..Default::default()
        };
        let pack = serde_json::to_string(&context_pack_v3(ContextView::Store(&g), &req)?)?;
        assert_eq!(
            pack,
            serde_json::to_string(&context_pack_v3(ContextView::Resident(&s), &req)?)?
        );
        assert!(!pack.contains(bad), "{pack}");
    }
    Ok(())
}
