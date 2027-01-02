//! Resolve imports before calls. Keep ambiguity explicit and only update changed bindings.
use super::*;
use crate::census::crate_bucket_for_path;
use crate::manifest::ManifestIndex;
use rusqlite::OptionalExtension;

fn is_build_rs(path: &str) -> bool {
    path == "build.rs" || path.ends_with("/build.rs")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResolutionEvidence {
    LocalFile,
    SameModule,
    ExplicitImport,
    WildcardImport,
    TypeFactChain,
    HeritageWalk,
    GlobalUnique,
    None,
}

fn relative(src: &str, scope: &str) -> Option<String> {
    if scope.starts_with('/') {
        return None;
    }
    let mut parts: Vec<_> = dir(src).split('/').filter(|s| !s.is_empty()).collect();
    for part in scope.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}
fn import_leaf(family: LangFamily, scope: &str) -> String {
    match family {
        LangFamily::Swift => format!("{scope}.swift"),
        LangFamily::PowerShell if !scope.contains('.') => format!("{scope}.psm1"),
        LangFamily::Jvm => scope.replace('.', "/"),
        _ => scope.to_owned(),
    }
}
fn suffix(file: &str, path: &str) -> bool {
    file == path || file.strip_suffix(path).is_some_and(|s| s.ends_with('/'))
}
fn jvm_class(file: &str, path: &str) -> bool {
    file.rsplit_once('.')
        .is_some_and(|(stem, ext)| matches!(ext, "java" | "kt" | "kts") && suffix(stem, path))
}
fn is_swift_base(src: &str, kind: &str) -> bool {
    matches!(kind, "extends" | "implements") && lang_family(src) == LangFamily::Swift
}

#[derive(Debug, Clone)]
struct Symbol {
    id: String,
    file: String,
    name: String,
    qualified: String,
    kind: String,
    exported: bool,
    default: bool,
    returns_self: bool,
    declaration: bool,
    objc_impl: bool,
    macro_export: bool,
    result: Option<(String, bool)>,
}
fn prefer_definitions(candidates: &mut Vec<&Symbol>) {
    if candidates.iter().any(|s| !s.declaration) {
        candidates.retain(|s| !s.declaration);
    }
}
#[derive(Default)]
struct LazyMisses {
    names: HashSet<String>,
    cpp_ids: HashSet<String>,
    import_files: HashSet<String>,
    parents: HashMap<String, Option<String>>,
    sql_defs: bool,
    rpc_providers: bool,
}
struct LazyState {
    wt: String,
    scope: VisibleScope,
    manifest: ManifestIndex,
    loaded_names: HashSet<String>,
    loaded_symbol_ids: HashSet<String>,
    loaded_cpp_ids: HashSet<String>,
    loaded_import_files: HashSet<String>,
    resolved_parent_ids: HashSet<String>,
    default_loaded: bool,
    sql_defs_loaded: bool,
    rpc_providers_loaded: bool,
    // Mutex keeps Index Sync for rayon parallel resolution in resolve/cold.rs
    // (where lazy is always None and the lock is never touched).
    misses: std::sync::Mutex<LazyMisses>,
}
impl LazyState {
    fn new(wt: &str, has_shares: bool, manifest: ManifestIndex, dirty: &HashSet<String>) -> Self {
        Self {
            wt: wt.to_owned(),
            scope: VisibleScope::with_shares(wt, has_shares),
            manifest,
            loaded_names: HashSet::new(),
            loaded_symbol_ids: HashSet::new(),
            loaded_cpp_ids: HashSet::new(),
            loaded_import_files: dirty.clone(),
            resolved_parent_ids: HashSet::new(),
            default_loaded: false,
            sql_defs_loaded: false,
            rpc_providers_loaded: false,
            misses: std::sync::Mutex::new(LazyMisses::default()),
        }
    }
    fn with_misses(&self, f: impl FnOnce(&mut LazyMisses)) {
        if let Ok(mut guard) = self.misses.lock() {
            f(&mut guard);
        }
    }
    fn record_missed_name(&self, name: &str) {
        self.with_misses(|m| {
            m.names.insert(name.to_owned());
        });
    }
    fn record_missed_cpp_id(&self, id: &str) {
        self.with_misses(|m| {
            m.cpp_ids.insert(id.to_owned());
        });
    }
    fn record_missed_import(&self, path: &str) {
        self.with_misses(|m| {
            m.import_files.insert(path.to_owned());
        });
    }
    fn record_missed_parent(&self, id: &str, objc_name: Option<&str>) {
        self.with_misses(|m| {
            m.parents
                .entry(id.to_owned())
                .or_insert_with(|| objc_name.map(str::to_owned));
        });
    }
    fn record_missed_contracts(&self, need_sql: bool, need_rpc: bool) {
        self.with_misses(|m| {
            m.sql_defs |= need_sql;
            m.rpc_providers |= need_rpc;
        });
    }
    fn take_misses(&self) -> LazyMisses {
        self.misses
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }
}
struct RawImportRow {
    id: i64,
    src: String,
    name: String,
    local: String,
    scope: String,
    owned: bool,
    old_file: Option<String>,
    old_symbol: Option<String>,
}
struct RawParentRow {
    src_symbol_id: String,
    src_rel_path: String,
    edge_kind: String,
    dst_name: String,
    dst_qualifier: String,
}
struct DirtyEdgeRow {
    id: i64,
    src_rel_path: String,
    edge_kind: String,
    dst_name: String,
    dst_qualifier: String,
    dst_scope_rel: String,
    dst_symbol_id: Option<String>,
    src_symbol_id: String,
    dst_rel_path: Option<String>,
}
struct ResolvedTarget {
    id: String,
    file: String,
    kind: String,
}
struct OwnedImportRef {
    src: String,
    idx: usize,
    id: i64,
    old_symbol: Option<String>,
    old_file: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum LoadMode {
    Auto,
    #[cfg(test)]
    ForceEager,
    #[cfg(test)]
    ForceLazy,
}

const SYMBOL_SELECT: &str = "SELECT cg_symbols.id,cg_symbols.rel_path,cg_symbols.name,cg_symbols.qualified_name,cg_symbols.kind,cg_symbols.is_exported,cg_symbols.signature LIKE 'export default %',replace(cg_symbols.signature,' ','') LIKE '%):this',cg_symbols.visibility='declaration',CASE WHEN cg_symbols.kind='class' THEN cg_symbols.signature LIKE '@implementation %' ELSE 0 END,t.target,t.factory,cg_symbols.signature GLOB '#[[]macro_export] macro_rules! *' FROM cg_symbols LEFT JOIN cg_type_facts t ON t.symbol_id=cg_symbols.id";
const SYMBOL_SELECT_COLS: &str = "cg_symbols.id,cg_symbols.rel_path,cg_symbols.name,cg_symbols.qualified_name,cg_symbols.kind,cg_symbols.is_exported,cg_symbols.signature LIKE 'export default %',replace(cg_symbols.signature,' ','') LIKE '%):this',cg_symbols.visibility='declaration',CASE WHEN cg_symbols.kind='class' THEN cg_symbols.signature LIKE '@implementation %' ELSE 0 END,t.target,t.factory,cg_symbols.signature GLOB '#[[]macro_export] macro_rules! *'";

fn symbol_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Symbol> {
    Ok(Symbol {
        id: r.get(0)?,
        file: r.get(1)?,
        name: r.get(2)?,
        qualified: r.get(3)?,
        kind: r.get(4)?,
        exported: r.get(5)?,
        default: r.get(6)?,
        returns_self: r.get(7)?,
        declaration: r.get(8)?,
        objc_impl: r.get(9)?,
        macro_export: r.get(12)?,
        result: r.get::<_, Option<String>>(10)?.zip(r.get(11)?),
    })
}

fn push_seed_parts(seeds: &mut HashSet<String>, raw: &str) {
    if raw.is_empty() || raw == "*" {
        return;
    }
    let s = raw.strip_prefix("export:").unwrap_or(raw);
    let s = s.strip_suffix('!').unwrap_or(s);
    seeds.insert(s.to_owned());
    let tail = member_name(s);
    if !tail.is_empty() && tail != "*" {
        seeds.insert(tail.to_owned());
    }
    if s.contains("::") {
        for part in s.split("::") {
            if !part.is_empty() && part != "*" {
                seeds.insert(part.to_owned());
            }
        }
    }
    if s.contains('.') {
        for part in s.split('.') {
            if !part.is_empty() && part != "*" {
                seeds.insert(part.to_owned());
            }
        }
    }
}

fn push_scope_seeds(seeds: &mut HashSet<String>, scope: &str) {
    let rest = if let Some(v) = scope.strip_prefix("@factory:") {
        v
    } else if let Some(v) = scope.strip_prefix("@variant:") {
        v
    } else if let Some(v) = scope.strip_prefix("@field:") {
        v
    } else {
        return;
    };
    for tok in rest.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$') {
        if !tok.is_empty() {
            seeds.insert(tok.to_owned());
        }
    }
}

#[derive(Default)]
struct Index {
    providers: HashMap<String, Vec<Symbol>>,
    sql_defs: HashMap<String, Vec<Symbol>>,
    rust_crates: HashMap<String, String>,
    files: HashSet<String>,
    packages: HashMap<String, Vec<String>>,
    classes: HashMap<String, Vec<String>>,
    symbols: HashMap<String, Vec<Symbol>>,
    imports: HashMap<String, Vec<Binding>>,
    parents: HashMap<String, Vec<Symbol>>,
    rust_children: HashMap<String, Option<String>>,
    rust_parents: HashMap<String, Option<String>>,
    cpp_scopes: HashMap<String, String>,
    lazy: Option<LazyState>,
}
#[derive(Default)]
struct Binding {
    id: i64,
    local: String,
    original: String,
    scope: String,
    files: Vec<String>,
    reexport: bool,
    owned: bool,
    old_file: Option<String>,
    old_symbol: Option<String>,
}
impl Binding {
    // A Rust module may re-export its namesake from the value namespace.
    fn item(&self, src: &str) -> &str {
        if self.original == "*" && lang_family(src) == LangFamily::Rust && !self.local.is_empty() {
            member_name(&self.scope)
        } else {
            &self.original
        }
    }
}
fn dir(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(p, _)| p)
}
fn rust_module_dir(file: &str) -> &str {
    match file.rsplit('/').next() {
        Some("lib.rs" | "main.rs" | "mod.rs") => dir(file),
        _ => file.trim_end_matches(".rs"),
    }
}
fn join(base: &str, leaf: &str) -> String {
    format!("{base}/{leaf}").trim_matches('/').to_owned()
}
fn unique<T>(mut iter: impl Iterator<Item = T>) -> Option<T> {
    let first = iter.next()?;
    iter.next().is_none().then_some(first)
}
fn member_name(name: &str) -> &str {
    name.rsplit("::")
        .next()
        .unwrap_or(name)
        .rsplit('.')
        .next()
        .unwrap_or(name)
}
fn add_cpp_variants(names: &mut HashSet<String>, qualified: &str) {
    // Both ::ns::Foo::bar and a lexical Foo::bar can name ns::Foo::bar.
    names.insert(format!("::{qualified}"));
    if let Some((owner, method)) = qualified.rsplit_once("::")
        && owner.contains("::")
    {
        names.insert(format!("{}::{method}", member_name(owner)));
    }
}
pub(super) fn prelude_receiver(kind: &str, qual: &str) -> bool {
    kind == "calls"
        && matches!(
            qual,
            "Vec" | "String" | "Default" | "Option" | "Result" | "Box"
        )
}

fn builtin(family: LangFamily, name: &str) -> bool {
    const RUST: &str = "Option Result Vec String HashMap BTreeMap HashSet BTreeSet VecDeque LinkedList BinaryHeap Box \
        Arc Rc Cow Path PathBuf OsStr OsString CStr CString Error Default Clone Copy Debug Display \
        PartialEq Eq PartialOrd Ord Hash Send Sync Sized Unpin Drop Fn FnMut FnOnce From Into TryFrom \
        TryInto AsRef AsMut Deref DerefMut Borrow BorrowMut Iterator IntoIterator FromIterator Extend \
        Future Pin Poll Mutex RwLock RefCell Cell OnceLock OnceCell LazyLock PhantomData NonNull \
        MaybeUninit ManuallyDrop Duration Instant SystemTime File OpenOptions Permissions Metadata \
        BufReader BufWriter Read Write Seek Command Stdio Child ExitCode ExitStatus Barrier Condvar \
        Thread JoinHandle AtomicBool AtomicU8 AtomicU16 AtomicU32 AtomicU64 AtomicUsize AtomicI8 \
        AtomicI16 AtomicI32 AtomicI64 AtomicIsize AtomicPtr Ordering Range RangeInclusive Bound Reverse \
        Wrapping Saturating NonZeroU8 NonZeroU16 NonZeroU32 NonZeroU64 NonZeroU128 NonZeroUsize \
        SocketAddr IpAddr TcpStream TcpListener UdpSocket Formatter BufRead DoubleEndedIterator \
        ExactSizeIterator ChildStdout ChildStderr ChildStdin";
    const TS: &str = "Promise PromiseLike Record Array ReadonlyArray Map ReadonlyMap WeakMap Set ReadonlySet WeakSet \
        Partial Required Readonly Pick Omit Exclude Extract NonNullable ReturnType Parameters \
        ConstructorParameters InstanceType ThisParameterType OmitThisParameter Awaited Uppercase \
        Lowercase Capitalize Uncapitalize Date RegExp Error TypeError RangeError SyntaxError \
        ReferenceError URIError EvalError AggregateError URL URLSearchParams AbortController \
        AbortSignal Headers Request Response FormData Blob File ReadableStream WritableStream \
        TransformStream ArrayBuffer SharedArrayBuffer DataView Uint8Array Int8Array Uint16Array \
        Int16Array Uint32Array Int32Array Float32Array Float64Array BigInt64Array BigUint64Array Buffer \
        Event EventTarget HTMLElement Element Node Document Window Function Object String Number \
        Boolean BigInt Symbol Iterable Iterator AsyncIterable AsyncIterator Generator AsyncGenerator \
        PromiseSettledResult PropertyKey";
    static RUST_TYPES: std::sync::LazyLock<HashSet<&str>> =
        std::sync::LazyLock::new(|| RUST.split_ascii_whitespace().collect());
    static TS_TYPES: std::sync::LazyLock<HashSet<&str>> =
        std::sync::LazyLock::new(|| TS.split_ascii_whitespace().collect());
    match family {
        LangFamily::Rust => RUST_TYPES.contains(name),
        LangFamily::JsTs => TS_TYPES.contains(name),
        _ => false,
    }
}

fn rust_std(path: &str) -> bool {
    matches!(
        path.trim_start_matches("::").split("::").next(),
        Some("std" | "core" | "alloc")
    )
}

fn accepts(edge: &str, kind: &str) -> bool {
    match edge {
        "type_ref" => matches!(
            kind,
            "class" | "struct" | "enum" | "trait" | "interface" | "type_alias"
        ),
        "calls" | "@value" => matches!(kind, "function" | "method"),
        "extends" => matches!(kind, "class" | "interface" | "struct" | "trait" | "table"),
        "implements" => matches!(kind, "trait" | "interface"),
        "sql_table" => matches!(kind, "table" | "view"),
        "route_handler" => false,
        _ => kind != "field",
    }
}
// The graph may contain cycles and several aliases for the same symbol.
fn walk<'a, T: Copy>(
    mut pending: Vec<T>,
    key: impl Fn(T) -> &'a str,
    mut visit: impl FnMut(T, &mut Vec<T>),
) {
    let mut seen = HashSet::new();
    while let Some(node) = pending.pop() {
        if seen.insert(key(node)) {
            visit(node, &mut pending);
        }
    }
}

impl Index {
    fn load(
        tx: &Connection,
        wt: &str,
        manifest: &ManifestIndex,
        local: Option<&HashSet<String>>,
    ) -> T3Result<Self> {
        Ok(Self::load_with_mode(tx, wt, manifest, local, LoadMode::Auto)?.0)
    }

    fn load_with_mode(
        tx: &Connection,
        wt: &str,
        manifest: &ManifestIndex,
        local: Option<&HashSet<String>>,
        mode: LoadMode,
    ) -> T3Result<(Self, Option<Vec<DirtyEdgeRow>>)> {
        let use_lazy = match mode {
            LoadMode::Auto => local.is_some_and(|d| !d.is_empty() && d.len() <= 16),
            #[cfg(test)]
            LoadMode::ForceEager => false,
            #[cfg(test)]
            LoadMode::ForceLazy => local.is_some(),
        };
        if use_lazy && let Some(dirty) = local {
            let (index, dirty_edges) = Self::load_lazy(tx, wt, manifest, dirty)?;
            return Ok((index, Some(dirty_edges)));
        }
        let mut index = Self {
            rust_crates: manifest.rust_crates().clone(),
            ..Self::default()
        };
        let scope = VisibleScope::for_conn(tx, wt)?;
        let mut stmt = tx
            .prepare(&format!(
                "SELECT rel_path FROM cg_files WHERE {}",
                scope.file_visible("cg_files", 1, true)
            ))
            .map_err(sqlite_err)?;
        index.files = stmt
            .query_map([wt], |r| r.get(0))
            .map_err(sqlite_err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sqlite_err)?;
        let mut stmt = tx
            .prepare(&format!(
                "{SYMBOL_SELECT} WHERE {}",
                scope.symbol_visible("cg_symbols", 1)
            ))
            .map_err(sqlite_err)?;
        let rows = stmt.query_map([wt], symbol_from_row).map_err(sqlite_err)?;
        for row in rows {
            let s = row.map_err(sqlite_err)?;
            index.add_symbol(s);
        }
        index.prepare_files(tx, wt, &scope)?;
        // Prefer the selective non-call index over all edges of the base scope.
        // Cold builds temporarily drop secondary indexes, so INDEXED BY is unsafe.
        let visible = if scope.is_overlay() {
            scope.edge_visible("cg_edges", 1)
        } else {
            "+cg_edges.worktree_id=?1".to_owned()
        };
        // Resolve explicit parents before reading child imports, regardless
        // of insertion order or which side of the overlay owns the module.
        let mut paths = tx
            .prepare(&format!(
                "SELECT src_rel_path,dst_scope_rel,dst_qualifier FROM cg_edges
             WHERE edge_kind='imports' AND edge_kind <> 'calls'
             AND dst_scope_rel GLOB 'mod:*' AND {visible}"
            ))
            .map_err(sqlite_err)?;
        let mut rows = paths.query([wt]).map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let parent = text_field(row, 0)?;
            index.add_module(parent, text_field(row, 1)?, text_field(row, 2)?);
        }
        let mut sql = format!(
            "SELECT id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,worktree_id=?1,dst_rel_path,dst_symbol_id
             FROM cg_edges WHERE edge_kind='imports' AND edge_kind <> 'calls' AND {visible}"
        );
        // A C-family call can be disambiguated by an unchanged implementation
        // including the same header. Other local edits need no such bindings.
        if local.is_some() {
            sql.push_str(&format!(
                " AND (src_rel_path IN (SELECT value FROM json_each(?2))
                 OR dst_name GLOB 'export:*' OR src_rel_path GLOB '*.rs' OR src_rel_path IN (SELECT rel_path FROM cg_type_facts WHERE worktree_id=?1 AND target IS NOT NULL) OR src_rel_path IN
                    (SELECT src_rel_path FROM cg_edges WHERE edge_kind IN ('extends','implements') AND edge_kind <> 'calls' AND {visible})
                 OR (?3 AND EXISTS (SELECT 1 FROM cg_files f WHERE f.worktree_id=cg_edges.worktree_id
                    AND f.rel_path=cg_edges.src_rel_path AND f.deleted=0 AND f.lang IN ('c','cpp','objc'))))"
            ));
        }
        let mut stmt = tx.prepare(&sql).map_err(sqlite_err)?;
        let mut rows = if let Some(files) = local {
            let includes = files.iter().any(|p| lang_family(p) == LangFamily::CCpp);
            stmt.query(params![wt, json!(files).to_string(), includes])
        } else {
            stmt.query([wt])
        }
        .map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let src = text_field(r, 1)?.to_owned();
            let name = text_field(r, 2)?;
            let scope = text_field(r, 4)?.to_owned();
            index.add_import(
                manifest,
                src,
                name,
                scope,
                Binding {
                    id: r.get(0).map_err(sqlite_err)?,
                    local: r.get(3).map_err(sqlite_err)?,
                    owned: r.get(5).map_err(sqlite_err)?,
                    old_file: r.get(6).map_err(sqlite_err)?,
                    old_symbol: r.get(7).map_err(sqlite_err)?,
                    ..Binding::default()
                },
            );
        }
        let mut stmt = tx
            .prepare(&format!(
                "SELECT src_symbol_id,src_rel_path,edge_kind,dst_name,dst_qualifier FROM cg_edges
            WHERE edge_kind IN ('extends','implements') AND edge_kind <> 'calls' AND {visible}
            ORDER BY edge_kind,id"
            ))
            .map_err(sqlite_err)?;
        let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let src = text_field(r, 1)?;
            let kind = text_field(r, 2)?;
            index.add_parent(
                src,
                kind,
                text_field(r, 0)?,
                text_field(r, 3)?,
                text_field(r, 4)?,
            );
        }
        index.copy_objc_parents();
        Ok((index, None))
    }

    fn load_lazy(
        tx: &Connection,
        wt: &str,
        manifest: &ManifestIndex,
        dirty: &HashSet<String>,
    ) -> T3Result<(Self, Vec<DirtyEdgeRow>)> {
        let has_shares = !wt.is_empty()
            && has_table(tx, "cg_wt_shares")?
            && tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM cg_wt_shares WHERE worktree_id=?1)",
                    [wt],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sqlite_err)?;
        let scope = VisibleScope::with_shares(wt, has_shares);
        let mut index = Self {
            rust_crates: manifest.rust_crates().clone(),
            lazy: Some(LazyState::new(wt, has_shares, manifest.clone(), dirty)),
            ..Self::default()
        };
        let mut stmt = tx
            .prepare(&format!(
                "SELECT rel_path FROM cg_files WHERE {}",
                scope.file_visible("cg_files", 1, true)
            ))
            .map_err(sqlite_err)?;
        index.files = stmt
            .query_map([wt], |r| r.get(0))
            .map_err(sqlite_err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sqlite_err)?;
        index.prepare_package_maps();

        let dirty_json = json!(dirty).to_string();
        let has_dirty_rs = dirty.iter().any(|p| p.ends_with(".rs"));
        if has_dirty_rs {
            let visible = if scope.is_overlay() {
                scope.edge_visible("cg_edges", 1)
            } else {
                "+cg_edges.worktree_id=?1".to_owned()
            };
            let mut paths = tx
                .prepare(&format!(
                    "SELECT src_rel_path,dst_scope_rel,dst_qualifier FROM cg_edges
                 WHERE edge_kind='imports' AND edge_kind <> 'calls'
                 AND dst_scope_rel GLOB 'mod:*' AND {visible}"
                ))
                .map_err(sqlite_err)?;
            let mut rows = paths.query([wt]).map_err(sqlite_err)?;
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                let parent = text_field(row, 0)?;
                index.add_module(parent, text_field(row, 1)?, text_field(row, 2)?);
            }
        }

        // Materialize dirty non-import edges once; reuse them in resolve_edges.
        let mut seed_names = HashSet::new();
        let mut seed_cpp_ids = HashSet::new();
        let mut need_sql = false;
        let mut need_rpc = false;
        let mut dirty_edges = Vec::new();
        {
            let mut stmt = tx
                .prepare_cached(
                    "SELECT cg_edges.id,cg_edges.src_rel_path,cg_edges.edge_kind,cg_edges.dst_name,cg_edges.dst_qualifier,cg_edges.dst_scope_rel,cg_edges.dst_symbol_id,cg_edges.src_symbol_id,cg_edges.dst_rel_path \
                     FROM json_each(?2) j \
                     CROSS JOIN cg_edges ON cg_edges.worktree_id=?1 AND cg_edges.src_rel_path=j.value \
                     WHERE cg_edges.edge_kind<>'imports'",
                )
                .map_err(sqlite_err)?;
            let mut rows = stmt.query(params![wt, &dirty_json]).map_err(sqlite_err)?;
            while let Some(r) = rows.next().map_err(sqlite_err)? {
                let src_rel_path = text_field(r, 1)?.to_owned();
                let edge_kind = text_field(r, 2)?.to_owned();
                let dst_name = text_field(r, 3)?.to_owned();
                let dst_qualifier = text_field(r, 4)?.to_owned();
                let dst_scope_rel = text_field(r, 5)?.to_owned();
                let dst_symbol_id: Option<String> = r.get(6).map_err(sqlite_err)?;
                let src_symbol_id = text_field(r, 7)?.to_owned();
                let dst_rel_path: Option<String> = r.get(8).map_err(sqlite_err)?;
                push_seed_parts(&mut seed_names, &dst_name);
                push_seed_parts(&mut seed_names, &dst_qualifier);
                push_scope_seeds(&mut seed_names, &dst_scope_rel);
                if edge_kind == "sql_table" {
                    need_sql = true;
                } else if edge_kind == "rpc_dispatch" {
                    need_rpc = true;
                }
                if lang_family(&src_rel_path) == LangFamily::CCpp {
                    seed_cpp_ids.insert(src_symbol_id.clone());
                }
                dirty_edges.push(DirtyEdgeRow {
                    id: r.get(0).map_err(sqlite_err)?,
                    src_rel_path,
                    edge_kind,
                    dst_name,
                    dst_qualifier,
                    dst_scope_rel,
                    dst_symbol_id,
                    src_symbol_id,
                    dst_rel_path,
                });
            }
        }

        // Load only dirty files' own import edges; other files load lazily on demand.
        let dirty_imports = index.fetch_import_rows(tx, &dirty_json)?;
        for row in &dirty_imports {
            push_seed_parts(&mut seed_names, &row.name);
            push_seed_parts(&mut seed_names, &row.local);
            let fam = lang_family(&row.src);
            if fam == LangFamily::JsTs
                && (row.name == "default" || (row.name == "*" && !row.local.is_empty()))
            {
                seed_names.insert("default".to_owned());
            } else if fam == LangFamily::Jvm {
                push_seed_parts(&mut seed_names, &row.scope);
            }
        }

        if !seed_names.is_empty() {
            index.load_symbols_by_names(tx, &seed_names)?;
        }
        if !seed_cpp_ids.is_empty() {
            index.load_cpp_scopes_by_ids(tx, &seed_cpp_ids)?;
        }
        if need_sql || need_rpc {
            index.load_contracts_lazy(tx, need_sql, need_rpc)?;
        }
        index.add_import_rows_lazy(tx, dirty_imports)?;
        Ok((index, dirty_edges))
    }

    fn add_symbol(&mut self, s: Symbol) {
        if let Some((scope, _)) = s.qualified.rsplit_once("::")
            && lang_family(&s.file) == LangFamily::CCpp
        {
            self.cpp_scopes.insert(s.id.clone(), scope.to_owned());
        }
        if s.default && s.name != "default" {
            self.symbols
                .entry("default".to_owned())
                .or_default()
                .push(s.clone());
        }
        self.symbols.entry(s.name.clone()).or_default().push(s);
    }
    fn add_symbol_lazy(&mut self, s: Symbol) {
        if let Some(lazy) = &mut self.lazy {
            lazy.loaded_cpp_ids.insert(s.id.clone());
            if !lazy.loaded_symbol_ids.insert(s.id.clone()) {
                return;
            }
        }
        self.add_symbol(s);
    }
    fn load_symbols_by_names(&mut self, tx: &Connection, names: &HashSet<String>) -> T3Result<()> {
        let mut to_load = Vec::new();
        let mut load_default = false;
        let (wt, sym_vis) = {
            let Some(lazy) = self.lazy.as_mut() else {
                return Ok(());
            };
            for name in names {
                if lazy.loaded_names.insert(name.clone()) {
                    if name == "default" && !lazy.default_loaded {
                        load_default = true;
                        lazy.default_loaded = true;
                    }
                    to_load.push(name.as_str());
                }
            }
            (lazy.wt.clone(), lazy.scope.symbol_visible("cg_symbols", 1))
        };
        if to_load.is_empty() && !load_default {
            return Ok(());
        }
        let mut rows_out = Vec::new();
        if !to_load.is_empty() {
            let sql = format!(
                "SELECT {SYMBOL_SELECT_COLS} FROM json_each(?2) j \
                 CROSS JOIN cg_symbols ON cg_symbols.name=j.value \
                 LEFT JOIN cg_type_facts t ON t.symbol_id=cg_symbols.id \
                 WHERE {sym_vis}"
            );
            let mut stmt = tx.prepare_cached(&sql).map_err(sqlite_err)?;
            let json_names = json!(to_load).to_string();
            let rows = stmt
                .query_map(params![wt, json_names], symbol_from_row)
                .map_err(sqlite_err)?;
            for r in rows {
                rows_out.push(r.map_err(sqlite_err)?);
            }
        }
        if load_default {
            let sql = format!(
                "{SYMBOL_SELECT} WHERE cg_symbols.signature LIKE 'export default %' AND {sym_vis}"
            );
            let mut stmt = tx.prepare_cached(&sql).map_err(sqlite_err)?;
            let rows = stmt.query_map([&wt], symbol_from_row).map_err(sqlite_err)?;
            for r in rows {
                rows_out.push(r.map_err(sqlite_err)?);
            }
        }
        for s in rows_out {
            self.add_symbol_lazy(s);
        }
        Ok(())
    }
    fn load_cpp_scopes_by_ids(&mut self, tx: &Connection, ids: &HashSet<String>) -> T3Result<()> {
        let mut to_load = Vec::new();
        let (wt, sym_vis) = {
            let Some(lazy) = self.lazy.as_mut() else {
                return Ok(());
            };
            for id in ids {
                if lazy.loaded_cpp_ids.insert(id.clone()) {
                    to_load.push(id.as_str());
                }
            }
            (lazy.wt.clone(), lazy.scope.symbol_visible("cg_symbols", 1))
        };
        if to_load.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "SELECT cg_symbols.id,cg_symbols.rel_path,cg_symbols.qualified_name \
             FROM json_each(?2) j \
             CROSS JOIN cg_symbols ON cg_symbols.id=j.value \
             WHERE {sym_vis}"
        );
        let mut stmt = tx.prepare_cached(&sql).map_err(sqlite_err)?;
        let json_ids = json!(to_load).to_string();
        let mut rows = stmt.query(params![wt, json_ids]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let file = text_field(r, 1)?;
            if lang_family(file) == LangFamily::CCpp {
                let qual = text_field(r, 2)?;
                if let Some((scope, _)) = qual.rsplit_once("::") {
                    self.cpp_scopes
                        .insert(text_field(r, 0)?.to_owned(), scope.to_owned());
                }
            }
        }
        Ok(())
    }
    fn load_contracts_lazy(
        &mut self,
        tx: &Connection,
        need_sql: bool,
        need_rpc: bool,
    ) -> T3Result<()> {
        let (wt, sym_vis, do_sql, do_rpc) = {
            let Some(lazy) = self.lazy.as_mut() else {
                return Ok(());
            };
            let do_sql = need_sql && !lazy.sql_defs_loaded;
            let do_rpc = need_rpc && !lazy.rpc_providers_loaded;
            if do_sql {
                lazy.sql_defs_loaded = true;
            }
            if do_rpc {
                lazy.rpc_providers_loaded = true;
            }
            (
                lazy.wt.clone(),
                lazy.scope.symbol_visible("cg_symbols", 1),
                do_sql,
                do_rpc,
            )
        };
        if !do_sql && !do_rpc {
            return Ok(());
        }
        if !tx
            .query_row("SELECT EXISTS(SELECT 1 FROM cg_contract_sites)", [], |r| {
                r.get::<_, bool>(0)
            })
            .map_err(sqlite_err)?
        {
            return Ok(());
        }
        let c_vis = self
            .lazy
            .as_ref()
            .map(|l| l.scope.symbol_visible("c", 1))
            .unwrap_or_default();
        if do_sql {
            let sql = format!(
                "{SYMBOL_SELECT} WHERE cg_symbols.kind IN ('table','view') AND cg_symbols.is_exported=1 AND {sym_vis}"
            );
            let mut stmt = tx.prepare_cached(&sql).map_err(sqlite_err)?;
            let rows = stmt.query_map([&wt], symbol_from_row).map_err(sqlite_err)?;
            for r in rows {
                let sym = r.map_err(sqlite_err)?;
                self.sql_defs
                    .entry(sym.name.to_ascii_lowercase())
                    .or_default()
                    .push(sym);
            }
        }
        let filter = match (do_sql, do_rpc) {
            (true, true) => "(contract_key GLOB 'rpc:*' OR evidence_kind='sql_ddl')",
            (true, false) => "evidence_kind='sql_ddl'",
            (false, true) => "contract_key GLOB 'rpc:*'",
            (false, false) => return Ok(()),
        };
        let mut keys = HashMap::<String, HashSet<String>>::new();
        let mut stmt = tx
            .prepare(&format!(
                "SELECT owner_symbol_id,contract_key FROM cg_contract_sites c WHERE role='provider' AND {filter} AND {c_vis}"
            ))
            .map_err(sqlite_err)?;
        let mut sites = stmt.query([&wt]).map_err(sqlite_err)?;
        while let Some(row) = sites.next().map_err(sqlite_err)? {
            keys.entry(text_field(row, 0)?.into())
                .or_default()
                .insert(text_field(row, 1)?.into());
        }
        drop(sites);
        drop(stmt);
        if !keys.is_empty() {
            let owner_ids: Vec<&str> = keys.keys().map(String::as_str).collect();
            let json_ids = json!(owner_ids).to_string();
            let sql = format!(
                "SELECT {SYMBOL_SELECT_COLS} FROM json_each(?2) j \
                 CROSS JOIN cg_symbols ON cg_symbols.id=j.value \
                 LEFT JOIN cg_type_facts t ON t.symbol_id=cg_symbols.id \
                 WHERE {sym_vis}"
            );
            let mut stmt = tx.prepare_cached(&sql).map_err(sqlite_err)?;
            let rows = stmt
                .query_map(params![wt, json_ids], symbol_from_row)
                .map_err(sqlite_err)?;
            for r in rows {
                let sym = r.map_err(sqlite_err)?;
                if let Some(owned) = keys.remove(&sym.id) {
                    for key in owned {
                        self.providers.entry(key).or_default().push(sym.clone());
                    }
                }
            }
        }
        Ok(())
    }
    fn fetch_import_rows(&self, tx: &Connection, files_json: &str) -> T3Result<Vec<RawImportRow>> {
        let Some(lazy) = &self.lazy else {
            return Ok(Vec::new());
        };
        let sql = if lazy.scope.is_overlay() {
            let vis = lazy.scope.edge_visible("cg_edges", 1);
            let scopes = lazy.scope.file_scopes(1);
            format!(
                "SELECT cg_edges.id,cg_edges.src_rel_path,cg_edges.dst_name,cg_edges.dst_qualifier,cg_edges.dst_scope_rel,cg_edges.worktree_id=?1,cg_edges.dst_rel_path,cg_edges.dst_symbol_id \
                 FROM json_each(?2) j \
                 CROSS JOIN cg_edges ON cg_edges.worktree_id IN ({scopes}) AND cg_edges.src_rel_path=j.value \
                 WHERE +cg_edges.edge_kind='imports' AND {vis}"
            )
        } else {
            "SELECT cg_edges.id,cg_edges.src_rel_path,cg_edges.dst_name,cg_edges.dst_qualifier,cg_edges.dst_scope_rel,cg_edges.worktree_id=?1,cg_edges.dst_rel_path,cg_edges.dst_symbol_id \
             FROM json_each(?2) j \
             CROSS JOIN cg_edges ON cg_edges.worktree_id=?1 AND cg_edges.src_rel_path=j.value \
             WHERE +cg_edges.edge_kind='imports'"
                .to_owned()
        };
        let mut stmt = tx.prepare_cached(&sql).map_err(sqlite_err)?;
        let mut rows = stmt
            .query(params![lazy.wt, files_json])
            .map_err(sqlite_err)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            out.push(RawImportRow {
                id: r.get(0).map_err(sqlite_err)?,
                src: text_field(r, 1)?.to_owned(),
                name: text_field(r, 2)?.to_owned(),
                local: r.get(3).map_err(sqlite_err)?,
                scope: text_field(r, 4)?.to_owned(),
                owned: r.get(5).map_err(sqlite_err)?,
                old_file: r.get(6).map_err(sqlite_err)?,
                old_symbol: r.get(7).map_err(sqlite_err)?,
            });
        }
        Ok(out)
    }
    fn flush_names_only(&mut self, tx: &Connection) -> T3Result<bool> {
        let names = {
            let Some(lazy) = self.lazy.as_ref() else {
                return Ok(false);
            };
            lazy.misses
                .lock()
                .map(|mut g| std::mem::take(&mut g.names))
                .unwrap_or_default()
        };
        if names.is_empty() {
            return Ok(false);
        }
        self.load_symbols_by_names(tx, &names)?;
        Ok(true)
    }
    fn add_import_rows_lazy(&mut self, tx: &Connection, rows: Vec<RawImportRow>) -> T3Result<()> {
        let manifest = match self.lazy.as_ref() {
            Some(l) => l.manifest.clone(),
            None => return Ok(()),
        };
        for row in rows {
            let (mut files, mut original) = loop {
                let res = self.targets(&row.src, &row.name, &row.scope);
                if !self.flush_names_only(tx)? {
                    break res;
                }
            };
            let family = lang_family(&row.src);
            if ((files.is_empty() && family != LangFamily::Rust) || family == LangFamily::Go)
                && let Some(path) = manifest.resolve(&row.src, &row.scope, family, &self.files)
            {
                if family == LangFamily::Go {
                    original = "*".to_owned();
                    files = self
                        .packages
                        .get(dir(&path))
                        .into_iter()
                        .flatten()
                        .filter(|p| p.ends_with(".go") && dir(p) == dir(&path))
                        .cloned()
                        .collect();
                } else {
                    files = vec![path];
                }
            }
            if family == LangFamily::Go && !is_test_rel_path(&row.src) {
                files.retain(|file| !is_test_rel_path(file));
            }
            let reexport = row.name.starts_with("export:");
            self.imports.entry(row.src).or_default().push(Binding {
                id: row.id,
                local: row.local,
                original,
                scope: row.scope,
                files,
                reexport,
                owned: row.owned,
                old_file: row.old_file,
                old_symbol: row.old_symbol,
            });
        }
        Ok(())
    }
    fn load_imports_for_files(&mut self, tx: &Connection, files: &HashSet<String>) -> T3Result<()> {
        let to_load: Vec<String> = {
            let Some(lazy) = self.lazy.as_mut() else {
                return Ok(());
            };
            files
                .iter()
                .filter(|f| lazy.loaded_import_files.insert((*f).clone()))
                .cloned()
                .collect()
        };
        if to_load.is_empty() {
            return Ok(());
        }
        let json_files = json!(to_load).to_string();
        let rows = self.fetch_import_rows(tx, &json_files)?;
        self.add_import_rows_lazy(tx, rows)
    }
    fn fetch_raw_parents(
        &self,
        tx: &Connection,
        ids: &[String],
    ) -> T3Result<HashMap<String, Vec<RawParentRow>>> {
        let Some(lazy) = &self.lazy else {
            return Ok(HashMap::new());
        };
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let sql = if lazy.scope.is_overlay() {
            let vis = lazy.scope.edge_visible("cg_edges", 1);
            let scopes = lazy.scope.file_scopes(1);
            format!(
                "SELECT cg_edges.src_symbol_id,cg_edges.src_rel_path,cg_edges.edge_kind,cg_edges.dst_name,cg_edges.dst_qualifier \
                 FROM json_each(?2) j \
                 CROSS JOIN cg_edges ON cg_edges.worktree_id IN ({scopes}) AND cg_edges.src_symbol_id=j.value \
                 WHERE +cg_edges.edge_kind IN ('extends','implements') AND {vis} \
                 ORDER BY cg_edges.edge_kind,cg_edges.id"
            )
        } else {
            "SELECT cg_edges.src_symbol_id,cg_edges.src_rel_path,cg_edges.edge_kind,cg_edges.dst_name,cg_edges.dst_qualifier \
             FROM json_each(?2) j \
             CROSS JOIN cg_edges ON cg_edges.worktree_id=?1 AND cg_edges.src_symbol_id=j.value \
             WHERE +cg_edges.edge_kind IN ('extends','implements') \
             ORDER BY cg_edges.edge_kind,cg_edges.id"
                .to_owned()
        };
        let mut stmt = tx.prepare_cached(&sql).map_err(sqlite_err)?;
        let json_ids = json!(ids).to_string();
        let mut rows = stmt.query(params![lazy.wt, json_ids]).map_err(sqlite_err)?;
        let mut grouped: HashMap<String, Vec<RawParentRow>> = HashMap::new();
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let src_symbol_id = text_field(r, 0)?.to_owned();
            grouped
                .entry(src_symbol_id.clone())
                .or_default()
                .push(RawParentRow {
                    src_symbol_id,
                    src_rel_path: text_field(r, 1)?.to_owned(),
                    edge_kind: text_field(r, 2)?.to_owned(),
                    dst_name: text_field(r, 3)?.to_owned(),
                    dst_qualifier: text_field(r, 4)?.to_owned(),
                });
        }
        Ok(grouped)
    }
    fn load_parents_for_symbols(
        &mut self,
        tx: &Connection,
        reqs: &HashMap<String, Option<String>>,
    ) -> T3Result<()> {
        let mut pending: Vec<(String, Option<String>)> = {
            let Some(lazy) = self.lazy.as_ref() else {
                return Ok(());
            };
            reqs.iter()
                .filter(|(id, _)| !lazy.resolved_parent_ids.contains(*id))
                .map(|(id, name)| (id.clone(), name.clone()))
                .collect()
        };
        if pending.is_empty() {
            return Ok(());
        }
        // For ObjC @implementation symbols, load the full name group so we match
        // Eager copy_objc_parents semantics identically.
        let objc_names: HashSet<String> = pending
            .iter()
            .filter_map(|(_, name)| name.clone())
            .collect();
        if !objc_names.is_empty() {
            self.load_symbols_by_names(tx, &objc_names)?;
        }
        let mut query_ids: Vec<String> = pending.iter().map(|(id, _)| id.clone()).collect();
        let mut objc_ifaces: HashMap<String, Vec<String>> = HashMap::new();
        for (id, objc_name) in &pending {
            if let Some(name) = objc_name
                && let Some(group) = self.symbols.get(name)
                && let Some(imp) = unique(group.iter().filter(|s| s.objc_impl))
                && imp.id == *id
            {
                let ifaces: Vec<String> = group
                    .iter()
                    .filter(|s| {
                        s.kind == "class"
                            && s.declaration
                            && lang_family(&s.file) == LangFamily::CCpp
                    })
                    .map(|s| s.id.clone())
                    .collect();
                for iface_id in &ifaces {
                    query_ids.push(iface_id.clone());
                }
                objc_ifaces.insert(id.clone(), ifaces);
            }
        }
        query_ids.sort_unstable();
        query_ids.dedup();
        let mut grouped = self.fetch_raw_parents(tx, &query_ids)?;
        let mut raw_by_target: Vec<(String, Vec<RawParentRow>)> = Vec::with_capacity(pending.len());
        for (id, _) in pending.drain(..) {
            let mut rows = grouped.remove(&id).unwrap_or_default();
            if let Some(ifaces) = objc_ifaces.get(&id) {
                for iface_id in ifaces {
                    if let Some(iface_rows) = grouped.get(iface_id) {
                        for r in iface_rows {
                            rows.push(RawParentRow {
                                src_symbol_id: r.src_symbol_id.clone(),
                                src_rel_path: r.src_rel_path.clone(),
                                edge_kind: r.edge_kind.clone(),
                                dst_name: r.dst_name.clone(),
                                dst_qualifier: r.dst_qualifier.clone(),
                            });
                        }
                    }
                }
            }
            raw_by_target.push((id, rows));
        }
        for (id, rows) in raw_by_target {
            if rows.is_empty() {
                if let Some(lazy) = &mut self.lazy {
                    lazy.resolved_parent_ids.insert(id);
                }
                continue;
            }
            loop {
                let mut resolved = Vec::with_capacity(rows.len());
                for r in &rows {
                    let kind = if is_swift_base(&r.src_rel_path, &r.edge_kind) {
                        "extends"
                    } else {
                        r.edge_kind.as_str()
                    };
                    let name = self
                        .cpp_type(&r.src_symbol_id, &r.dst_name)
                        .unwrap_or(&r.dst_name);
                    if let Some(parent) = self
                        .pick(&r.src_rel_path, kind, name, &r.dst_qualifier)
                        .cloned()
                    {
                        resolved.push(parent);
                    }
                }
                if !self.flush_misses(tx)? {
                    if !resolved.is_empty() {
                        self.parents.insert(id.clone(), resolved);
                    }
                    if let Some(lazy) = &mut self.lazy {
                        lazy.resolved_parent_ids.insert(id);
                    }
                    break;
                }
            }
        }
        Ok(())
    }
    fn flush_misses(&mut self, tx: &Connection) -> T3Result<bool> {
        let missed = match self.lazy.as_ref() {
            Some(lazy) => lazy.take_misses(),
            None => return Ok(false),
        };
        if missed.names.is_empty()
            && missed.cpp_ids.is_empty()
            && missed.import_files.is_empty()
            && missed.parents.is_empty()
            && !missed.sql_defs
            && !missed.rpc_providers
        {
            return Ok(false);
        }
        if !missed.names.is_empty() {
            self.load_symbols_by_names(tx, &missed.names)?;
        }
        if !missed.cpp_ids.is_empty() {
            self.load_cpp_scopes_by_ids(tx, &missed.cpp_ids)?;
        }
        if missed.sql_defs || missed.rpc_providers {
            self.load_contracts_lazy(tx, missed.sql_defs, missed.rpc_providers)?;
        }
        if !missed.import_files.is_empty() {
            self.load_imports_for_files(tx, &missed.import_files)?;
        }
        if !missed.parents.is_empty() {
            self.load_parents_for_symbols(tx, &missed.parents)?;
        }
        Ok(true)
    }
    fn prepare_package_maps(&mut self) {
        for file in &self.files {
            if !matches!(
                lang_family(file),
                LangFamily::Go | LangFamily::Swift | LangFamily::Jvm
            ) {
                continue;
            }
            let mut package = dir(file);
            loop {
                self.packages
                    .entry(package.into())
                    .or_default()
                    .push(file.clone());
                let Some((_, rest)) = package.split_once('/') else {
                    break;
                };
                package = rest;
            }
            if let Some((stem, "java" | "kt" | "kts")) = file.rsplit_once('.') {
                self.classes
                    .entry(stem.rsplit('/').next().unwrap_or(stem).into())
                    .or_default()
                    .push(file.clone());
            }
        }
    }
    fn prepare_files(&mut self, tx: &Connection, wt: &str, scope: &VisibleScope) -> T3Result<()> {
        self.prepare_package_maps();
        // Site ownership is physical (base, overlay or shared revision).
        // Resolve only owners from this scope's visible symbol census.
        if tx
            .query_row("SELECT EXISTS(SELECT 1 FROM cg_contract_sites)", [], |r| {
                r.get::<_, bool>(0)
            })
            .map_err(sqlite_err)?
        {
            let mut keys = HashMap::<String, HashSet<String>>::new();
            let mut providers = tx
                .prepare(&format!(
                "SELECT owner_symbol_id,contract_key FROM cg_contract_sites c WHERE role='provider'
             AND (contract_key GLOB 'rpc:*' OR evidence_kind='sql_ddl') AND {}",
                scope.symbol_visible("c", 1)
            ))
                .map_err(sqlite_err)?;
            let mut sites = providers.query([wt]).map_err(sqlite_err)?;
            while let Some(row) = sites.next().map_err(sqlite_err)? {
                keys.entry(text_field(row, 0)?.into())
                    .or_default()
                    .insert(text_field(row, 1)?.into());
            }
            for sym in self.symbols.values().flatten() {
                if matches!(sym.kind.as_str(), "table" | "view") && sym.exported {
                    self.sql_defs
                        .entry(sym.name.to_ascii_lowercase())
                        .or_default()
                        .push(sym.clone());
                }
                if let Some(owned) = keys.remove(&sym.id) {
                    for key in owned {
                        self.providers.entry(key).or_default().push(sym.clone());
                    }
                }
            }
        }
        Ok(())
    }
    fn add_module(&mut self, parent: &str, scope: &str, qualifier: &str) {
        if parent.ends_with(".rs")
            && let Some(path) = scope.strip_prefix("mod:")
            && let Some(child) = relative(parent, path)
        {
            let stem = join(self.module_dir(parent), qualifier);
            self.rust_children
                .entry(stem)
                .and_modify(|p| *p = None)
                .or_insert_with(|| Some(child.clone()));
            self.rust_parents
                .entry(child)
                .and_modify(|p| *p = None)
                .or_insert_with(|| Some(parent.to_owned()));
        }
    }
    fn add_import(
        &mut self,
        manifest: &ManifestIndex,
        src: String,
        name: &str,
        scope: String,
        binding: Binding,
    ) {
        let (mut files, mut original) = self.targets(&src, name, &scope);
        let family = lang_family(&src);
        if ((files.is_empty() && family != LangFamily::Rust) || family == LangFamily::Go)
            && let Some(path) = manifest.resolve(&src, &scope, family, &self.files)
        {
            if family == LangFamily::Go {
                original = "*".to_owned();
                files = self
                    .packages
                    .get(dir(&path))
                    .into_iter()
                    .flatten()
                    .filter(|p| p.ends_with(".go") && dir(p) == dir(&path))
                    .cloned()
                    .collect();
            } else {
                files = vec![path];
            }
        }
        if family == LangFamily::Go && !is_test_rel_path(&src) {
            files.retain(|file| !is_test_rel_path(file));
        }
        self.imports.entry(src).or_default().push(Binding {
            original,
            scope,
            files,
            reexport: name.starts_with("export:"),
            ..binding
        });
    }
    fn add_parent(&mut self, src: &str, kind: &str, id: &str, name: &str, qualifier: &str) {
        // Swift conformance may still reflect the previous version of the parent.
        let kind = if is_swift_base(src, kind) {
            "extends"
        } else {
            kind
        };
        let name = self.cpp_type(id, name).unwrap_or(name);
        if let Some(parent) = self.pick(src, kind, name, qualifier).cloned() {
            self.parents.entry(id.to_owned()).or_default().push(parent);
        }
    }
    fn copy_objc_parents(&mut self) {
        // Objective-C puts the inheritance list on the interface, but
        // message sends resolve against the implementation, often in another file.
        if !self.parents.is_empty() {
            for group in self.symbols.values() {
                let Some(implementation) = unique(group.iter().filter(|s| s.objc_impl)) else {
                    continue;
                };
                for interface in group.iter().filter(|s| {
                    s.kind == "class" && s.declaration && lang_family(&s.file) == LangFamily::CCpp
                }) {
                    if let Some(parents) = self.parents.get(&interface.id).cloned() {
                        self.parents
                            .entry(implementation.id.clone())
                            .or_default()
                            .extend(parents);
                    }
                }
            }
        }
    }
    fn crate_entry(&self, file: &str) -> Option<&str> {
        self.rust_crates
            .values()
            .map(String::as_str)
            .filter(|entry| {
                let base = dir(entry);
                base.is_empty() || file.strip_prefix(base).is_some_and(|p| p.starts_with('/'))
            })
            .max_by_key(|entry| dir(entry).len())
    }
    fn crate_root_for(&self, file: &str) -> Option<String> {
        self.crate_entry(file)
            .map(|p| dir(p).to_owned())
            .or_else(|| rust_crate_root(file))
    }
    fn module_dir<'a>(&self, file: &'a str) -> &'a str {
        if self.rust_crates.values().any(|p| p == file) {
            dir(file)
        } else {
            rust_module_dir(file)
        }
    }
    fn module_file(&self, stem: &str) -> Option<String> {
        if let Some(child) = self.rust_children.get(stem) {
            return child.clone().filter(|p| self.files.contains(p));
        }
        [
            format!("{stem}.rs"),
            join(stem, "mod.rs"),
            join(stem, "lib.rs"),
            join(stem, "main.rs"),
        ]
        .into_iter()
        .find(|p| self.files.contains(p))
    }
    // A path attribute changes the directory used for all subsequent segments.
    fn rust_descend(
        &self,
        base: &str,
        entry: Option<&str>,
        parts: &[&str],
        decl: bool,
    ) -> Option<(String, String)> {
        let mut base = base.to_owned();
        let mut file = entry.map(str::to_owned);
        for (idx, part) in parts.iter().enumerate() {
            let stem = join(&base, part);
            if let Some(child) = self.module_file(&stem) {
                base = self.module_dir(&child).to_owned();
                file = Some(child);
            } else if self.rust_children.contains_key(&stem) {
                return None;
            } else if !decl
                && idx + 1 < parts.len()
                && let Some(current) = file.as_ref()
                && let Some(leaf) = parts.last()
                && self.named(leaf).any(|s| {
                    s.file == *current
                        && accepts("type_ref", &s.kind)
                        && s.qualified.split("::").eq(parts[idx..].iter().copied())
                })
            {
                // A module file may contain further inline modules. Only
                // accept the complete suffix in that exact file.
                return Some((current.clone(), parts[idx..].join("::")));
            } else if !decl && idx + 1 == parts.len() {
                return Some((file?, (*part).to_owned()));
            } else {
                base = stem;
                file = None;
            }
        }
        Some((file?, "*".to_owned()))
    }
    fn rust_target(&self, src: &str, name: &str, decl: bool) -> (Option<String>, String) {
        let name = name.trim_start_matches("::");
        let segments = name.split("::").collect::<Vec<_>>();
        let mut parts = segments.as_slice();
        let missing = || (None, name.rsplit("::").next().unwrap_or("").to_owned());
        let mut cur = src.to_owned();
        while parts.first() == Some(&"super") {
            let parent = if let Some(explicit) = self.rust_parents.get(&cur) {
                explicit.clone()
            } else {
                let base = dir(self.module_dir(&cur));
                self.crate_entry(&cur)
                    .filter(|p| dir(p) == base && *p != cur && self.files.contains(*p))
                    .map(str::to_owned)
                    .or_else(|| self.module_file(base))
                    // Partial source trees can omit the parent module file.
                    .or_else(|| Some(join(base, "mod.rs")))
            };
            let Some(parent) = parent else {
                return missing();
            };
            cur = parent;
            parts = &parts[1..];
        }
        let relative = cur != src || parts.first() == Some(&"self");
        if parts.first() == Some(&"self") {
            parts = &parts[1..];
        }
        let local = self.module_dir(&cur);
        let entry = self.crate_entry(&cur);
        let root = entry.map(dir).unwrap_or_else(|| {
            cur.rsplit_once("/src/").map_or_else(
                || if cur.starts_with("src/") { "src" } else { "" },
                |(p, _)| &cur[..p.len() + 4],
            )
        });
        if relative || decl || (local != root && parts.first() != Some(&"crate")) {
            if let Some((file, item)) = self.rust_descend(
                local,
                (relative && self.files.contains(&cur)).then_some(cur.as_str()),
                parts,
                decl,
            ) {
                return (Some(file), item);
            }
            if relative {
                return missing();
            }
            if dir(&cur) != root
                && dir(&cur) != local
                && let Some((file, item)) = self.rust_descend(dir(&cur), None, parts, decl)
            {
                return (Some(file), item);
            }
        }
        let first = parts.first().copied().unwrap_or("");
        let mut base = root.to_owned();
        let mut start = None;
        if !decl && first == "crate" {
            parts = &parts[1..];
            start = entry
                .filter(|p| self.files.contains(*p))
                .map(str::to_owned)
                .or_else(|| self.module_file(root));
        } else if !decl && let Some(external) = self.rust_crates.get(&first.replace('-', "_")) {
            if !self.files.contains(external) {
                return missing();
            }
            parts = &parts[1..];
            base = dir(external).to_owned();
            start = Some(external.clone());
        } else if !decl
            && let Some(path) = ["rust/crates", "crates"]
                .into_iter()
                .map(|d| format!("{d}/{}/src", first.replace('_', "-")))
                .find(|d| {
                    self.files.contains(&join(d, "lib.rs"))
                        || self.files.contains(&join(d, "main.rs"))
                })
        {
            parts = &parts[1..];
            start = self.module_file(&path);
            base = path;
        }
        if let Some((file, item)) = self.rust_descend(&base, start.as_deref(), parts, decl) {
            return (Some(file), item);
        }
        if first == "crate" && root.is_empty() {
            let mut ancestor = dir(src);
            while !ancestor.is_empty() {
                let parent = self.module_file(ancestor);
                if let Some((file, item)) =
                    self.rust_descend(ancestor, parent.as_deref(), parts, false)
                {
                    return (Some(file), item);
                }
                if parent.is_none() {
                    break;
                }
                ancestor = dir(ancestor);
            }
        }
        missing()
    }
    fn targets(&self, src: &str, name: &str, scope: &str) -> (Vec<String>, String) {
        let name = name.strip_prefix("export:").unwrap_or(name);
        let mut orig = name.to_owned();
        let path = match lang_family(src) {
            LangFamily::Rust => {
                if let Some(explicit) = scope.strip_prefix("mod:") {
                    return (
                        relative(src, explicit)
                            .filter(|p| self.files.contains(p))
                            .into_iter()
                            .collect(),
                        "*".to_owned(),
                    );
                }
                let (path, item) = self.rust_target(src, name, scope == "mod");
                orig = item;
                path
            }
            LangFamily::JsTs if scope == "@local" => Some(src.to_owned()),
            LangFamily::JsTs => resolve_relative_import(src, scope, &self.files),
            LangFamily::Python => {
                let dots = scope.bytes().take_while(|b| *b == b'.').count();
                let rel_mod = scope[dots..].replace('.', "/");
                if name == scope {
                    orig = "*".to_owned();
                }
                let bases: Vec<String> = if dots == 0 {
                    let mut roots = Vec::new();
                    if let Some((prefix, _)) = src.rsplit_once("/src/") {
                        roots.push(format!("{prefix}/src"));
                    } else if src.starts_with("src/") {
                        roots.push("src".to_owned());
                    }
                    roots.push(String::new());
                    if !roots.iter().any(|r| r == "src") {
                        roots.push("src".to_owned());
                    }
                    roots
                } else {
                    let mut base = dir(src);
                    for _ in 1..dots {
                        base = dir(base);
                    }
                    vec![base.to_owned()]
                };
                let mut resolved = None;
                for base in &bases {
                    let stem = join(base, &rel_mod);
                    let module = join(&stem, name);
                    let mut options = vec![format!("{stem}.py"), join(&stem, "__init__.py")];
                    if name != scope && name != "*" {
                        options.insert(0, format!("{module}.py"));
                        options.insert(1, join(&module, "__init__.py"));
                    }
                    if let Some(file) = options.into_iter().find(|p| self.files.contains(p)) {
                        if file == format!("{module}.py") || file == join(&module, "__init__.py") {
                            orig = "*".to_owned();
                        }
                        resolved = Some(file);
                        break;
                    }
                }
                resolved
            }
            LangFamily::Go => {
                let mut suffix = scope;
                loop {
                    let paths: Vec<_> = self
                        .packages
                        .get(suffix)
                        .into_iter()
                        .flatten()
                        .filter(|p| p.ends_with(".go"))
                        .cloned()
                        .collect();
                    if !paths.is_empty() {
                        return (paths, "*".to_owned());
                    }
                    let Some((_, next)) = suffix.split_once('/') else {
                        break;
                    };
                    suffix = next;
                }
                None
            }
            family @ (LangFamily::Shell
            | LangFamily::PowerShell
            | LangFamily::Zig
            | LangFamily::CCpp
            | LangFamily::Swift) => {
                orig = "*".to_owned();
                let leaf = import_leaf(family, scope);
                if family == LangFamily::Swift {
                    let module: Vec<_> = self
                        .packages
                        .get(scope)
                        .into_iter()
                        .flatten()
                        .filter(|f| f.ends_with(".swift") && suffix(dir(f), scope))
                        .cloned()
                        .collect();
                    if !module.is_empty() {
                        return (module, orig);
                    }
                }
                let exact = relative(src, &leaf).filter(|p| self.files.contains(p));
                exact.or_else(|| match family {
                    LangFamily::CCpp | LangFamily::Swift | LangFamily::PowerShell => unique(
                        self.files
                            .iter()
                            .filter(|f| lang_family(f) == family && suffix(f, &leaf)),
                    )
                    .cloned(),
                    _ => None,
                })
            }
            LangFamily::Jvm => {
                let path = import_leaf(LangFamily::Jvm, scope);
                let production = name == "*" && !is_test_rel_path(src);
                let visible = |file: &str| !production || !is_test_rel_path(file);
                let mut classes = self
                    .classes
                    .get(path.rsplit('/').next().unwrap_or(&path))
                    .into_iter()
                    .flatten()
                    .filter(|f| jvm_class(f, &path) && visible(f))
                    .peekable();
                if name == "*" {
                    // A static wildcard names a class. A package wildcard covers
                    // its direct members across source roots, never subpackages.
                    if classes.peek().is_some() {
                        return (unique(classes).cloned().into_iter().collect(), orig);
                    }
                    let mut files: Vec<_> = self
                        .packages
                        .get(&path)
                        .into_iter()
                        .flatten()
                        .filter(|f| {
                            suffix(dir(f), &path) && lang_family(f) == LangFamily::Jvm && visible(f)
                        })
                        .cloned()
                        .collect();
                    files.sort_unstable();
                    return (files, orig);
                }
                let (package, item) = path.rsplit_once('/').unwrap_or(("", &path));
                unique(classes).cloned().or_else(|| {
                    unique(self.named(item).filter(|s| {
                        lang_family(&s.file) == LangFamily::Jvm && suffix(dir(&s.file), package)
                    }))
                    .map(|s| s.file.clone())
                })
            }
            _ => None,
        };
        (
            path.filter(|p| lang_family(p) == lang_family(src))
                .into_iter()
                .collect(),
            orig,
        )
    }
    fn named(&self, name: &str) -> impl Iterator<Item = &Symbol> {
        if let Some(lazy) = &self.lazy
            && !lazy.loaded_names.contains(name)
        {
            lazy.record_missed_name(name);
            return [].iter();
        }
        self.symbols.get(name).map_or(&[][..], Vec::as_slice).iter()
    }
    fn imports_of(&self, path: &str) -> &[Binding] {
        if let Some(lazy) = &self.lazy
            && !lazy.loaded_import_files.contains(path)
        {
            lazy.record_missed_import(path);
            return &[];
        }
        self.imports.get(path).map_or(&[][..], Vec::as_slice)
    }
    fn cpp_scope(&self, src_id: &str) -> Option<&str> {
        if let Some(lazy) = &self.lazy
            && !lazy.loaded_cpp_ids.contains(src_id)
        {
            lazy.record_missed_cpp_id(src_id);
            return None;
        }
        self.cpp_scopes.get(src_id).map(String::as_str)
    }
    fn parents_of(&self, sym: &Symbol) -> &[Symbol] {
        if let Some(lazy) = &self.lazy
            && !lazy.resolved_parent_ids.contains(&sym.id)
        {
            lazy.record_missed_parent(&sym.id, sym.objc_impl.then_some(sym.name.as_str()));
            return &[];
        }
        self.parents.get(&sym.id).map_or(&[][..], Vec::as_slice)
    }
    // The source symbol already records both namespace and class scopes.
    // Try the innermost scope first, without rewriting explicit qualification.
    fn cpp_scoped(&self, src_id: &str, kind: &str, name: &str) -> Option<&str> {
        if name.is_empty() || name.contains("::") {
            return None;
        }
        let mut scope = self.cpp_scope(src_id)?;
        loop {
            let qualified = format!("{scope}::{name}");
            if let Some(s) = self.named(name).find(|s| {
                s.qualified == qualified
                    && accepts(kind, &s.kind)
                    && lang_family(&s.file) == LangFamily::CCpp
            }) {
                return Some(&s.qualified);
            }
            scope = scope.rsplit_once("::")?.0;
        }
    }
    fn cpp_type(&self, src_id: &str, name: &str) -> Option<&str> {
        self.cpp_scoped(src_id, "type_ref", name)
    }
    // Follow named and wildcard exports with a visited (file, binding) set.
    fn exported<'a>(
        &'a self,
        file: &str,
        name: &str,
        edge: &str,
    ) -> impl Iterator<Item = &'a Symbol> + use<'a> {
        self.lookup(file, name, edge, false)
    }
    fn lookup<'a>(
        &'a self,
        file: &str,
        name: &str,
        edge: &str,
        inherit: bool,
    ) -> impl Iterator<Item = &'a Symbol> + use<'a> {
        use std::borrow::Cow;
        let mut queue = Vec::new();
        let mut current = Some((file, Cow::Borrowed(name)));
        let mut seen = HashSet::new();
        // The typical lookup has at most one hit and follows no re-export.
        let mut first = None;
        let mut rest = Vec::new();
        while let Some((path, item)) = current.take().or_else(|| queue.pop()) {
            if !seen.is_empty() && !seen.insert((path, item.clone())) {
                continue;
            }
            let tail = member_name(&item);
            for hit in self.named(tail).filter(|s| {
                s.file == path
                    && accepts(edge, &s.kind)
                    && (s.qualified == item || (item == "default" && s.default))
            }) {
                if first.is_none() {
                    first = Some(hit);
                } else {
                    rest.push(hit);
                }
            }
            for b in self.imports_of(path).iter().filter(|b| {
                b.reexport
                    || (inherit && path == file && b.scope != "mod" && !b.scope.starts_with("mod:"))
            }) {
                let next = if b.local == item && !item.is_empty() {
                    Cow::Borrowed(b.item(path))
                } else if b.original == "*" && b.local.is_empty() && item != "default" {
                    item.clone()
                } else if !b.local.is_empty()
                    && let Some(suffix) = item.strip_prefix(&b.local)
                    && let Some(rest) = suffix
                        .strip_prefix("::")
                        .or_else(|| suffix.strip_prefix('.'))
                {
                    if b.original == "*" {
                        Cow::Owned(rest.to_owned())
                    } else {
                        Cow::Owned(format!("{}{suffix}", b.original))
                    }
                } else {
                    continue;
                };
                for target in &b.files {
                    if seen.is_empty() {
                        seen.insert((path, item.clone()));
                    }
                    queue.push((target.as_str(), next.clone()));
                }
            }
        }
        first.into_iter().chain(rest)
    }
    fn factory_call(&self, src: &str, path: &str) -> Option<&Symbol> {
        if let Some((qual, tail)) = path.rsplit_once("::") {
            return self
                .resolve(src, "", "calls", path, qual, qual)
                .filter(|s| s.name == tail);
        }
        if let Some((qual, _)) = path.rsplit_once('.') {
            if lang_family(src) == LangFamily::Rust {
                return None;
            }
            return self.pick(src, "calls", path, qual);
        }
        self.pick(src, "calls", path, "")
    }
    // Unlike ordinary type search, proving a wrapper requires a lexical
    // witness even if only one crate contains a symbol of this name.
    fn visible_type(&self, src: &str, path: &str) -> Option<&Symbol> {
        if path.contains("::") {
            return self.rust_type_target(src, path);
        }
        let suffix = format!("::{path}");
        let local = self.named(path).filter(|s| {
            s.file == src
                && (s.qualified == path || s.qualified.ends_with(&suffix))
                && accepts("type_ref", &s.kind)
        });
        let imports = self
            .imports_of(src)
            .iter()
            .filter(|b| b.local == path || (b.local.is_empty() && b.original == "*"));
        let mut found = HashMap::new();
        for ty in local {
            found.insert(&ty.id, ty);
        }
        for b in imports {
            let name = if b.original == "*" { path } else { &b.original };
            for file in &b.files {
                for ty in self.lookup(file, name, "type_ref", b.scope == "super::*") {
                    found.insert(&ty.id, ty);
                }
            }
        }
        unique(found.into_values())
    }

    fn payload<'a>(&self, src: &str, mut target: &'a str) -> Option<&'a str> {
        for _ in 0..12 {
            let Some(wrapped) = target.strip_prefix("@wrap:") else {
                return Some(target);
            };
            let (path, inner) = wrapped.split_once('|')?;
            let mut alias = self.visible_type(src, path)?;
            let mut seen = HashSet::new();
            loop {
                if alias.kind != "type_alias" {
                    return Some(path);
                }
                if seen.len() >= 12 || !seen.insert(&alias.id) {
                    return None;
                }
                let (fact, false) = alias.result.as_ref()? else {
                    return None;
                };
                if matches!(
                    fact.as_str(),
                    "@unwrap_alias:Option" | "@unwrap_alias:Result"
                ) {
                    break;
                }
                alias = self.visible_type(&alias.file, fact.strip_prefix("@unwrap_alias_ref:")?)?;
            }
            target = inner;
        }
        None
    }

    fn field_method(&self, src: &str, scope: &str, tail: &str) -> Option<&Symbol> {
        let (path, ops) = scope.split_once('|')?;
        let (owner, field) = path.rsplit_once("::")?;
        let item = self.underlying(self.visible_type(src, owner)?)?;
        if item.kind != "struct" || self.crate_root_for(src) != self.crate_root_for(&item.file) {
            return None;
        }
        let (facts, false) = item.result.as_ref()? else {
            return None;
        };
        let (_, ty) = facts
            .strip_prefix("@fields:")?
            .split(',')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == field)?;
        let mut steps = ops.split_terminator('|').peekable();
        let mut layers = ty.split('|');
        let target = layers.next_back()?;
        for layer in layers {
            match layer {
                "Arc" | "Box" | "Rc" | "Pin" => {
                    steps.next_if(|op| matches!(*op, "as_ref" | "as_mut"));
                }
                "RefCell" if matches!(steps.next()?, "borrow" | "borrow_mut") => {}
                "Mutex" | "RwLock" => {
                    if !matches!(
                        (layer, steps.next()?),
                        ("Mutex", "lock") | ("RwLock", "read" | "write")
                    ) || !matches!(steps.next()?, "unwrap" | "expect")
                    {
                        return None;
                    }
                }
                "Option" | "Result" => {
                    steps.next_if(|op| matches!(*op, "as_ref" | "as_deref" | "as_mut"));
                    if !matches!(steps.next()?, "unwrap" | "expect") {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        if steps.next().is_some() {
            return None;
        }
        let ty = self.visible_type(&item.file, target)?;
        self.method(ty, tail, ResolutionEvidence::TypeFactChain)
    }

    fn factory_owner(&self, src: &str, name: &str, tail: &str) -> Option<&Symbol> {
        // A single member factory can consume a projected factory result.
        let (base, name) = name
            .split_once('>')
            .map_or((None, name), |(a, b)| (Some(a), b));
        let (path, slot) = match name.rsplit_once('#') {
            Some((path, idx)) => (path, Some(idx.parse::<usize>().ok()?)),
            None => (name, None),
        };
        let mut current = if let Some(base) = base {
            self.factory_owner(src, base, path)?
        } else {
            self.factory_call(src, path)?
        };
        let mut seen = HashSet::new();
        for _ in 0..4 {
            if !seen.insert(&current.id) {
                return None;
            }
            let (target, factory) = current.result.as_ref()?;
            if *factory {
                current = self.factory_call(&current.file, target)?;
                continue;
            }
            if let Some(entries) = target.strip_prefix("@obj:") {
                let (_, value) = entries
                    .split(',')
                    .filter_map(|kv| kv.split_once('='))
                    .find(|(key, _)| *key == tail)?;
                if !value.contains('.')
                    && self
                        .imports_of(&current.file)
                        .iter()
                        .any(|b| !b.reexport && b.local == value)
                {
                    return self.pick(&current.file, "calls", value, "");
                }
                return unique(self.named(member_name(value)).filter(|s| {
                    s.file == current.file && s.qualified == value && accepts("calls", &s.kind)
                }));
            }
            let wrapped = target.contains("@wrap:");
            let target = self.payload(&current.file, target)?;
            let ty = if let Some(idx) = slot {
                target
                    .strip_prefix('(')?
                    .strip_suffix(')')?
                    .split(',')
                    .nth(idx)?
            } else {
                target
            };
            if ty.is_empty() || ty.starts_with('(') {
                return None;
            }
            let ty = self.payload(&current.file, ty)?;
            if current.file.ends_with(".rs") && (wrapped || ty.contains("::")) {
                let owner = self.visible_type(&current.file, ty)?;
                return self.method(owner, tail, ResolutionEvidence::TypeFactChain);
            }
            let qual = ty.rsplit_once('.').map_or("", |p| p.0);
            let owner = self.pick(&current.file, "type_ref", ty, qual)?;
            return self.method(owner, tail, ResolutionEvidence::TypeFactChain);
        }
        None
    }
    fn rust_module_member(&self, binding: &Binding, rest: &str) -> Option<(String, String)> {
        let file = unique(binding.files.iter())?;
        self.rust_descend(
            self.module_dir(file),
            Some(file),
            &rest.split("::").collect::<Vec<_>>(),
            false,
        )
    }
    // Keep the path's intermediate module as well as its current definition.
    // Re-exports can change without touching either endpoint of a call.
    fn rust_type_dep_files(&self, src: &str, target: &str) -> Vec<&str> {
        let mut deps = Vec::new();
        if let Some((root, rest)) = target.split_once("::") {
            for path in [target, root] {
                if let (Some(file), _) = self.rust_target(src, path, false)
                    && let Some(file) = self.files.get(&file)
                {
                    deps.push(file.as_str());
                }
            }
            if let Some(entry) = self.rust_crates.get(root) {
                deps.push(entry.as_str());
            }
            for b in self
                .imports_of(src)
                .iter()
                .filter(|b| b.local == root && b.original == "*")
            {
                if let Some((file, _)) = self.rust_module_member(b, rest)
                    && let Some(file) = self.files.get(&file)
                {
                    deps.push(file.as_str());
                }
            }
        }
        if let Some(dst) = self.rust_type_target(src, target)
            && dst.file != src
        {
            deps.push(dst.file.as_str());
        }
        deps.sort_unstable();
        deps.dedup();
        deps
    }
    fn rust_type_target(&self, src: &str, target: &str) -> Option<&Symbol> {
        if let Some((root, rest)) = target.split_once("::") {
            let mut modules = self
                .imports_of(src)
                .iter()
                .filter(|b| b.local == root && b.original == "*");
            if let Some(binding) = modules.next() {
                if modules.next().is_some() {
                    return None;
                }
                let (path, item) = self.rust_module_member(binding, rest)?;
                return unique(self.exported(&path, &item, "type_ref"));
            }
            // A failed explicit path must never fall back to the leaf spelling.
            let (file, item) = self.rust_target(src, target, false);
            if let Some(file) = file {
                return unique(self.exported(&file, &item, "type_ref"));
            }
            // Standalone Rust sources can be crate roots without a manifest.
            if root == "crate" && self.crate_entry(src).is_none() && !rest.contains("::") {
                return unique(self.named(rest).filter(|s| {
                    s.file == src && s.qualified == rest && accepts("type_ref", &s.kind)
                }));
            }
            // A public module alias has no physical child under the facade.
            // Follow its exported path from the package entry, never its leaf.
            let entry = self.rust_crates.get(&root.replace('-', "_"))?;
            return unique(self.exported(entry, rest, "type_ref"));
        }
        let ty = self.pick(src, "type_ref", target, "")?;
        if self.crate_root_for(src) == self.crate_root_for(&ty.file) {
            return Some(ty);
        }
        // Require a real import witness, even in partial trees without manifests.
        self.imports_of(src)
            .iter()
            .any(|b| {
                let item = if b.local == target {
                    &b.original
                } else if b.local.is_empty() && b.original == "*" {
                    target
                } else {
                    return false;
                };
                b.files
                    .iter()
                    .any(|f| self.exported(f, item, "type_ref").any(|s| s.id == ty.id))
            })
            .then_some(ty)
    }
    fn underlying<'a>(&'a self, mut ty: &'a Symbol) -> Option<&'a Symbol> {
        if lang_family(&ty.file) != LangFamily::Rust {
            return Some(ty);
        }
        for _ in 0..8 {
            if ty.kind != "type_alias" {
                return Some(ty);
            }
            let (target, false) = ty.result.as_ref()? else {
                return None;
            };
            if target.starts_with("@unwrap_alias:") {
                return None;
            }
            ty = self.rust_type_target(
                &ty.file,
                target.strip_prefix("@unwrap_alias_ref:").unwrap_or(target),
            )?;
        }
        (ty.kind != "type_alias").then_some(ty)
    }
    fn method<'a>(
        &'a self,
        owner: &'a Symbol,
        tail: &str,
        evidence: ResolutionEvidence,
    ) -> Option<&'a Symbol> {
        let owner = self.underlying(owner)?;
        let family = lang_family(&owner.file);
        let sep = if matches!(family, LangFamily::Rust | LangFamily::Go) {
            "::"
        } else {
            "."
        };
        let q = format!("{}{sep}{tail}", owner.qualified);
        let mut candidates = self
            .named(tail)
            .filter(|m| {
                m.qualified == q && lang_family(&m.file) == family && accepts("calls", &m.kind)
            })
            .collect::<Vec<_>>();
        if family == LangFamily::Rust {
            candidates.retain(|m| self.crate_root_for(&m.file) == self.crate_root_for(&owner.file));
            // Several modules can define an identically named type. Prefer
            // its own impl only if the owner is itself duplicated.
            if candidates.len() > 1
                && self
                    .named(&owner.name)
                    .filter(|s| {
                        s.kind == owner.kind
                            && self.crate_root_for(&s.file) == self.crate_root_for(&owner.file)
                    })
                    .nth(1)
                    .is_some()
            {
                candidates.retain(|m| m.file == owner.file);
            }
            // Prefer a unique public method on the established type
            // over non-public implementations of the same spelling.
            if candidates.len() > 1
                && candidates.iter().any(|s| s.exported)
                && evidence == ResolutionEvidence::TypeFactChain
            {
                candidates.retain(|s| s.exported);
            }
            return unique(candidates.into_iter());
        }
        if family == LangFamily::Go {
            candidates.retain(|m| {
                dir(&m.file) == dir(&owner.file)
                    && (is_test_rel_path(&owner.file) || !is_test_rel_path(&m.file))
            });
            return unique(candidates.into_iter());
        }
        if candidates.len() > 1
            || evidence == ResolutionEvidence::TypeFactChain
                && family != LangFamily::Rust
                && family != LangFamily::Go
        {
            candidates.retain(|m| m.file == owner.file);
        }
        unique(candidates.into_iter())
    }
    // Macro exports belong to the crate root, not their physical module.
    // Feed qualified names and alias importers to the existing indexed probes.
    fn dirty_macro_names(
        &self,
        dirty: &HashSet<String>,
        removed: &HashSet<String>,
        affected: &mut HashSet<String>,
    ) -> HashSet<String> {
        let mut names: HashSet<_> = self
            .symbols
            .values()
            .flatten()
            .filter(|s| s.macro_export && dirty.contains(&s.file))
            .map(|s| s.name.as_str())
            .collect();
        names.extend(removed.iter().map(String::as_str));
        if names.is_empty() {
            return HashSet::new();
        }
        let mut entries = HashSet::new();
        let mut buckets = HashSet::new();
        for path in dirty.iter().filter(|p| p.ends_with(".rs")) {
            if let Some(entry) = self.crate_entry(path) {
                entries.insert(entry);
            } else {
                buckets.insert(crate_bucket_for_path(path));
            }
        }
        if entries.is_empty() && buckets.is_empty() {
            return HashSet::new();
        }
        let mut prefixes =
            HashSet::from(["crate".to_owned(), "self".to_owned(), "super".to_owned()]);
        for (pkg, entry) in &self.rust_crates {
            if entries.contains(entry.as_str()) {
                prefixes.insert(pkg.replace('-', "_"));
            }
        }
        for bucket in &buckets {
            if bucket != "root"
                && let Some(pkg) = bucket.rsplit('/').next()
            {
                prefixes.insert(pkg.replace('-', "_"));
            }
        }
        for (src, bindings) in &self.imports {
            if src.ends_with(".rs")
                && bindings
                    .iter()
                    .flat_map(|b| &b.files)
                    .any(|path| match self.crate_entry(path) {
                        Some(entry) => entries.contains(entry),
                        None => buckets.contains(&crate_bucket_for_path(path)),
                    })
            {
                affected.insert(src.clone());
            }
        }
        let mut probes: HashSet<_> = names.iter().map(|name| format!("{name}!")).collect();
        for prefix in prefixes {
            for name in &names {
                probes.insert(format!("{prefix}::{name}"));
            }
        }
        probes
    }

    fn same_rust_macro_crate(&self, a: &str, b: &str) -> bool {
        match (self.crate_entry(a), self.crate_entry(b)) {
            (Some(x), Some(y)) => x == y,
            (None, None) => {
                is_test_rel_path(a) == is_test_rel_path(b)
                    && is_build_rs(a) == is_build_rs(b)
                    && crate_bucket_for_path(a) == crate_bucket_for_path(b)
            }
            _ => false,
        }
    }

    // Resolve only the prefix. The last segment belongs to the macro
    // namespace even when a module with the same name exists.
    fn rust_macro_target(&self, src: &str, raw_path: &str) -> Option<(Vec<String>, String)> {
        let (prefix, item) = raw_path.trim_start_matches("::").rsplit_once("::")?;
        let entry = if prefix == "crate" {
            self.crate_entry(src)
        } else if !prefix.contains("::") {
            self.rust_crates
                .get(&prefix.replace('-', "_"))
                .map(String::as_str)
        } else {
            None
        };
        if let Some(file) = entry {
            return Some((vec![file.into()], item.into()));
        }
        if !prefix.contains("::") && prefix != "crate" {
            let files: Vec<_> = self
                .imports_of(src)
                .iter()
                .filter(|b| b.local == prefix && b.original == "*")
                .flat_map(|b| b.files.iter().cloned())
                .collect();
            if !files.is_empty() {
                return Some((files, item.into()));
            }
        }
        // Declaration lookup skips manifest-free crate roots. In that case
        // accept only a module result, never a value in the enclosing module.
        let file = self.rust_target(src, prefix, true).0.or_else(|| {
            let (file, kind) = self.rust_target(src, prefix, false);
            file.filter(|_| kind == "*")
        })?;
        Some((vec![file], item.into()))
    }

    fn rust_macro(&self, src: &str, name: &str, qual: &str) -> Option<&Symbol> {
        let tail = member_name(name);
        let in_crate = |s: &Symbol, file: &str| {
            s.macro_export
                && (s.file == file
                    || self.crate_entry(&s.file) == Some(file)
                    || (file.ends_with("/src/lib.rs")
                        && self.crate_entry(&s.file).is_none()
                        && self.crate_entry(file).is_none()
                        && !is_test_rel_path(&s.file)
                        && !is_build_rs(&s.file)
                        && crate_bucket_for_path(&s.file) == crate_bucket_for_path(file)))
        };
        if !qual.is_empty() {
            let (files, item) = self.rust_macro_target(src, name)?;
            return unique(
                self.named(&item)
                    .filter(|s| files.iter().any(|f| in_crate(s, f))),
            );
        }
        let mut found = HashMap::new();
        for b in self.imports_of(src) {
            let target;
            let (files, item) = if b.local == tail && b.original == "*" {
                let Some(pair) = self.rust_macro_target(src, &b.scope) else {
                    continue;
                };
                target = pair;
                (&target.0, target.1.as_str())
            } else if b.local == tail {
                (&b.files, b.original.as_str())
            } else if matches!(b.local.as_str(), "" | "@macro_use") && b.original == "*" {
                (&b.files, tail)
            } else {
                continue;
            };
            for sym in self
                .named(item)
                .filter(|s| files.iter().any(|f| in_crate(s, f)))
            {
                found.insert(&sym.id, sym);
            }
        }
        if !found.is_empty() {
            return unique(found.into_values());
        }
        unique(
            self.named(tail)
                .filter(|s| s.macro_export && self.same_rust_macro_crate(&s.file, src)),
        )
    }

    fn suppress_edge(
        &self,
        src: &str,
        id: &str,
        kind: &str,
        name: &str,
        qual: &str,
        sym: Option<&Symbol>,
    ) -> bool {
        if kind == "type_ref" {
            sym.is_some_and(|s| s.id == id)
                || (sym.is_none() && self.suppress_builtin(src, name, qual))
        } else {
            sym.is_none()
                && src.ends_with(".rs")
                && prelude_receiver(kind, qual)
                && self.suppress_builtin(src, qual, "")
        }
    }
    fn suppress_builtin(&self, src: &str, name: &str, qual: &str) -> bool {
        let lang = lang_family(src);
        if !builtin(lang, name) {
            return false;
        }
        if !qual.is_empty() {
            return lang == LangFamily::Rust && rust_std(qual);
        }
        // Preserve ambiguous project references and explicit third-party imports.
        !self
            .named(name)
            .any(|s| lang_family(&s.file) == lang && accepts("type_ref", &s.kind))
            && !self
                .imports_of(src)
                .iter()
                .any(|b| b.local == name && !(lang == LangFamily::Rust && rust_std(&b.scope)))
    }

    fn resolve(
        &self,
        src: &str,
        src_id: &str,
        kind: &str,
        name: &str,
        qual: &str,
        scope: &str,
    ) -> Option<&Symbol> {
        let tail = member_name(name);
        if kind == "references" && qual.starts_with("@field") {
            let family = lang_family(src);
            let receiver = qual.strip_prefix("@field:");
            let owner = receiver.and_then(|ty| {
                if family == LangFamily::Rust {
                    self.rust_type_target(src, ty)
                } else {
                    self.pick(src, "type_ref", ty, "")
                }
            });
            return unique(self.named(tail).filter(|s| {
                if s.kind != "field"
                    || lang_family(&s.file) != family
                    || (!is_test_rel_path(src) && is_test_rel_path(&s.file))
                {
                    return false;
                }
                let parent = s
                    .qualified
                    .rsplit_once("::")
                    .or_else(|| s.qualified.rsplit_once('.'))
                    .map(|v| v.0);
                if let Some(ty) = owner {
                    return s.file == ty.file && parent == Some(&ty.qualified);
                }
                receiver.is_none_or(|t| parent.map(member_name) == Some(member_name(t)))
                    && (family != LangFamily::Rust
                        || self.crate_root_for(src) == self.crate_root_for(&s.file)
                        || self
                            .imports_of(src)
                            .iter()
                            .any(|b| b.files.contains(&s.file)))
            }));
        }
        if kind == "references" && qual == "@value" {
            let target = if scope.is_empty() {
                self.pick(src, "@value", name, "")
            } else {
                self.resolve(src, src_id, "calls", name, scope, scope)
            }?;
            return (is_test_rel_path(src) || !is_test_rel_path(&target.file)).then_some(target);
        }
        if scope == "@macro" && kind == "calls" {
            return self.rust_macro(src, name.strip_suffix('!').unwrap_or(name), qual);
        }
        if let Some(path) = scope.strip_prefix("@field:") {
            return self.field_method(src, path, tail);
        }
        if let Some(path) = scope.strip_prefix("@variant:") {
            let (name, variant) = path.rsplit_once("::")?;
            let en = self.rust_type_target(src, name)?;
            let (facts, false) = en.result.as_ref()? else {
                return None;
            };
            let (_, target) = facts
                .strip_prefix("@variants:")?
                .split(',')
                .filter_map(|v| v.split_once('='))
                .find(|(v, _)| *v == variant)?;
            let owner = self.rust_type_target(&en.file, target)?;
            return self.method(owner, tail, ResolutionEvidence::TypeFactChain);
        }
        if scope == "@pattern" {
            return None;
        }
        if kind == "calls"
            && let Some(factory) = scope.strip_prefix("@factory:")
        {
            let result = self.factory_owner(src, factory, tail);
            if result.is_some()
                || factory.contains(['#', '>'])
                || (matches!(lang_family(src), LangFamily::Rust | LangFamily::Go)
                    && self
                        .factory_call(src, factory)
                        .is_some_and(|s| s.result.is_some()))
                || matches!(lang_family(src), LangFamily::JsTs | LangFamily::Python)
            {
                return result;
            }
            if matches!(
                lang_family(src),
                LangFamily::Rust
                    | LangFamily::Go
                    | LangFamily::Jvm
                    | LangFamily::Swift
                    | LangFamily::CCpp
            ) {
                return unique(
                    self.named(tail)
                        .filter(|s| s.file == src && s.kind == "method"),
                );
            }
            return self.pick(src, kind, tail, "");
        }
        if matches!(kind, "rpc_dispatch" | "sql_table") {
            if let Some(lazy) = &self.lazy {
                let need_sql = kind == "sql_table" && !lazy.sql_defs_loaded;
                let need_rpc = kind == "rpc_dispatch" && !lazy.rpc_providers_loaded;
                if need_sql || need_rpc {
                    lazy.record_missed_contracts(need_sql, need_rpc);
                    return None;
                }
            }
            let (key, defs) = if kind == "sql_table" {
                let lower = name.to_ascii_lowercase();
                (format!("sql:{lower}"), self.sql_defs.get(&lower))
            } else {
                (format!("rpc:{name}"), None)
            };
            let candidates = defs.into_iter().flatten().map(|s| (s, true)).chain(
                self.providers
                    .get(&key)
                    .into_iter()
                    .flatten()
                    .map(|s| (s, false)),
            );
            let id = pick_contract(
                src,
                src_id,
                candidates
                    .clone()
                    .map(|(s, standalone)| (s.id.as_str(), s.file.as_str(), standalone)),
            )?;
            return candidates.map(|(s, _)| s).find(|s| s.id == id);
        }
        if kind == "extends" && src.ends_with(".sql") {
            return unique(
                self.named(name)
                    .filter(|s| s.exported && matches!(s.kind.as_str(), "table" | "view")),
            );
        }
        if kind == "references" && name.contains('.') {
            return self.pick(src, kind, name, name.rsplit_once('.')?.0);
        }
        let lang = lang_family(src);
        if kind == "calls"
            && scope == "@method"
            && matches!(
                lang,
                LangFamily::Rust
                    | LangFamily::Go
                    | LangFamily::Jvm
                    | LangFamily::Swift
                    | LangFamily::CCpp
            )
        {
            // Without a receiver type, a unique global spelling is not evidence of ownership.
            return unique(
                self.named(tail)
                    .filter(|s| s.file == src && s.kind == "method"),
            );
        }
        if lang == LangFamily::Go
            && let Some((pkg, ty)) = scope.split_once('.')
        {
            let item = if kind == "calls" {
                format!("{ty}::{tail}")
            } else {
                ty.to_owned()
            };
            return unique(
                self.imports_of(src)
                    .iter()
                    .filter(|b| b.local == pkg)
                    .flat_map(|b| &b.files)
                    .flat_map(|f| self.exported(f, &item, kind)),
            );
        }
        if lang == LangFamily::Rust && !scope.is_empty() && matches!(kind, "calls" | "type_ref") {
            // An explicit module binding takes precedence over a coincidentally
            // named source file. Do not retry a missing member in another crate.
            let (alias, rest) = scope.split_once("::").unwrap_or((scope, ""));
            let mut modules = self
                .imports_of(src)
                .iter()
                .filter(|b| b.local == alias && b.original == "*");
            if let Some(binding) = modules.next() {
                if modules.next().is_some() {
                    return None;
                }
                let file = unique(binding.files.iter())?;
                if rest.is_empty() {
                    return unique(self.exported(file, tail, kind));
                }
                let parts = rest.split("::").collect::<Vec<_>>();
                let (target, item) =
                    self.rust_descend(self.module_dir(file), Some(file), &parts, false)?;
                if item == "*" {
                    return unique(self.exported(&target, tail, kind));
                }
                if kind == "type_ref" {
                    return unique(self.exported(&target, &item, kind));
                }
                let owner = unique(self.exported(&target, &item, "type_ref"))?;
                return self.method(owner, tail, ResolutionEvidence::ExplicitImport);
            }
            let full = if kind == "calls" {
                format!("{scope}::{tail}")
            } else {
                scope.to_owned()
            };
            if let (Some(file), item) = self.rust_target(src, &full, false)
                && item != "*"
            {
                return unique(self.exported(&file, &item, kind));
            }
            if kind == "calls"
                && scope.contains("::")
                && let (Some(file), ty) = self.rust_target(src, scope, false)
                && ty != "*"
            {
                let mut direct = self
                    .exported(&file, &format!("{ty}::{tail}"), kind)
                    .peekable();
                if direct.peek().is_some() {
                    return unique(direct);
                }
                let owner = unique(self.exported(&file, &ty, "type_ref"))?;
                return self.method(owner, tail, ResolutionEvidence::ExplicitImport);
            }
            if kind == "calls"
                && scope.contains("::")
                && let Some(owner) = self.rust_type_target(src, scope)
            {
                return self.method(owner, tail, ResolutionEvidence::ExplicitImport);
            }
            // An empty or deleted module disappears from the census. Its
            // explicit path must not fall back to a globally unique type.
            if kind == "type_ref" && scope.contains("::") {
                return self.rust_type_target(src, scope);
            }
            if name == full && scope.starts_with("crate::") && scope.matches("::").count() >= 2 {
                return None;
            }
        }
        if kind == "calls"
            && lang == LangFamily::JsTs
            && let Some((root, steps)) = scope.split_once('.')
        {
            for member in steps.split('.') {
                let method =
                    self.resolve(src, src_id, kind, &format!("{root}.{member}"), root, "")?;
                if !method.returns_self {
                    return None;
                }
            }
            return self.resolve(src, src_id, kind, &format!("{root}.{tail}"), root, "");
        }
        if matches!(kind, "type_ref" | "extends" | "implements")
            && let Some(ty) = self.cpp_type(src_id, name)
        {
            return self.pick(src, kind, ty, qual);
        }
        if kind == "calls"
            && lang == LangFamily::CCpp
            && qual.is_empty()
            && !name.contains("::")
            && let Some(scoped) = self.cpp_scoped(src_id, kind, name)
        {
            return self.pick(src, kind, scoped, "");
        }
        let owner_name = if kind == "calls"
            && let Some(owner) = qual.strip_prefix("super::")
            && lang == LangFamily::CCpp
        {
            owner
        } else if kind == "calls"
            && let Some(owner) = self.cpp_type(src_id, qual)
        {
            owner
        } else {
            let direct = self.pick(src, kind, name, qual).filter(|s| {
                !matches!(scope, "@method" | "@method:generic") || s.file == src || s.exported
            });
            if direct.is_some() || kind != "calls" || qual.is_empty() {
                return direct;
            }
            qual
        };
        let owner = self.pick(src, "type_ref", owner_name, "")?;
        let mut seen = HashSet::from([&owner.id]);
        let mut level = vec![owner];
        let sep = if name.contains("::") { "::" } else { "." };
        let super_call = qual.starts_with("super::");
        // Direct lookup already honored explicit imports. Only a newly qualified
        // C++ receiver needs a second pass over the owner's own methods.
        let retry_owner = !super_call && owner.qualified != qual && lang == LangFamily::CCpp;
        let exclude_tests = lang == LangFamily::Jvm && !is_test_rel_path(src);
        for depth in 0..=8 {
            let mut next = Vec::new();
            for ty in level {
                if (depth > 0 || lang == LangFamily::Rust)
                    && matches!(
                        lang,
                        LangFamily::Python | LangFamily::JsTs | LangFamily::Rust | LangFamily::Go
                    )
                {
                    if let Some(m) = self.method(ty, tail, ResolutionEvidence::HeritageWalk) {
                        return Some(m);
                    }
                } else if depth > 0 || retry_owner {
                    let q = format!("{}{sep}{tail}", ty.qualified);
                    let family = lang_family(&ty.file);
                    let mut methods: Vec<_> = self
                        .named(tail)
                        .filter(|m| {
                            m.qualified == q
                                && lang_family(&m.file) == family
                                && accepts(kind, &m.kind)
                                && (!exclude_tests || !is_test_rel_path(&m.file))
                        })
                        .collect();
                    if !methods.is_empty() {
                        prefer_definitions(&mut methods);
                        if methods.len() > 1 {
                            methods.retain(|m| m.file == ty.file);
                        }
                        return unique(methods.into_iter());
                    }
                }
                for parent in self.parents_of(ty) {
                    if !(super_call && parent.kind == "interface") && seen.insert(&parent.id) {
                        next.push(parent);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            level = next;
        }
        None
    }
    fn pick(&self, src: &str, kind: &str, name: &str, qual: &str) -> Option<&Symbol> {
        if kind == "route_handler" {
            return None;
        }
        let tail = member_name(name);
        let bindings = self.imports_of(src);
        if lang_family(src) == LangFamily::JsTs
            && let Some((namespace, ty)) = qual.split_once('.')
        {
            let owner = self.pick(src, "type_ref", &format!("{namespace}.{ty}"), namespace)?;
            return self.method(owner, tail, ResolutionEvidence::ExplicitImport);
        }
        let key = if qual.is_empty() { tail } else { qual };
        let mut evidence = ResolutionEvidence::None;
        let mut found = HashMap::new();
        for b in bindings.iter().filter(|b| {
            b.local == key
                && !b.local.is_empty()
                && (!b.reexport || lang_family(src) != LangFamily::JsTs)
        }) {
            evidence = ResolutionEvidence::ExplicitImport;
            let item =
                if qual.is_empty() && b.original == "*" && lang_family(src) == LangFamily::JsTs {
                    "default".to_owned()
                } else if qual.is_empty() {
                    b.item(src).to_owned()
                } else if b.original == "*" {
                    tail.to_owned()
                } else {
                    let sep = if name.contains("::") { "::" } else { "." };
                    format!("{}{sep}{tail}", b.original)
                };
            for file in &b.files {
                for s in self.exported(file, &item, kind) {
                    found.insert(&s.id, s);
                }
            }
        }
        if !found.is_empty() {
            return unique(found.into_values());
        }
        if evidence == ResolutionEvidence::ExplicitImport {
            return None;
        }
        let lang = lang_family(src);
        let mut jvm_wildcard = false;
        if matches!(lang, LangFamily::Jvm | LangFamily::Rust)
            || (qual.is_empty() && lang != LangFamily::CCpp)
        {
            for b in bindings.iter().filter(|b| {
                b.local.is_empty() && b.original == "*" && (!b.reexport || lang != LangFamily::JsTs)
            }) {
                if lang == LangFamily::Jvm {
                    jvm_wildcard = true;
                    let static_item;
                    let item = if qual.is_empty()
                        && let [file] = b.files.as_slice()
                        && jvm_class(file, &import_leaf(lang, &b.scope))
                    {
                        static_item = format!("{}::{tail}", member_name(&b.scope));
                        &static_item
                    } else {
                        name
                    };
                    // Probe the name index, not every file in a large package.
                    for s in self.named(tail).filter(|s| {
                        s.qualified == item
                            && accepts(kind, &s.kind)
                            && b.files.binary_search(&s.file).is_ok()
                    }) {
                        found.insert(&s.id, s);
                    }
                    continue;
                }
                for file in &b.files {
                    let item = if lang == LangFamily::Rust { name } else { tail };
                    for s in self.lookup(
                        file,
                        item,
                        kind,
                        lang == LangFamily::Rust && b.scope == "super::*",
                    ) {
                        // A Swift module may contain only an extension of a
                        // type declared elsewhere. Let the main lookup decide.
                        if s.declaration && lang == LangFamily::Swift {
                            continue;
                        }
                        found.insert(&s.id, s);
                    }
                }
            }
            if !found.is_empty() {
                return unique(found.into_values());
            }
        }
        // Imports (including wildcard re-exports) were exhausted above. A bare
        // value has no project-wide lexical fallback.
        if kind == "@value" {
            return unique(
                self.named(tail)
                    .filter(|s| s.file == src && s.qualified == name && accepts(kind, &s.kind)),
            );
        }
        let qualified = !qual.is_empty() || (lang == LangFamily::CCpp && name.contains("::"));
        let name = if lang == LangFamily::CCpp {
            name.trim_start_matches("::")
        } else {
            name
        };
        // Unqualified production references and missing JVM wildcards exclude test-only symbols.
        let exclude_tests = !is_test_rel_path(src);
        let mut candidates: Vec<_> = self
            .named(tail)
            .filter(|s| {
                (lang != LangFamily::Go
                    || (dir(&s.file) == dir(src)
                        && s.qualified == name
                        && (is_test_rel_path(src) || !is_test_rel_path(&s.file))))
                    && (lang != LangFamily::Python
                        || (kind != "type_ref" && !qualified)
                        || s.file == src)
                    && (!qualified || s.qualified == name)
                    && !((qualified || !self.rust_crates.is_empty())
                        && lang == LangFamily::Rust
                        && self.crate_root_for(src) != self.crate_root_for(&s.file))
                    && accepts(kind, &s.kind)
                    && lang_family(&s.file) == lang
                    && (!exclude_tests
                        || !is_test_rel_path(&s.file)
                        || (qualified
                            && !jvm_wildcard
                            && bindings.iter().any(|b| b.files.contains(&s.file))))
            })
            .collect();
        if matches!(lang, LangFamily::CCpp | LangFamily::Swift) {
            // After lexical lookup, a global symbol outranks unrelated namespaces.
            if lang == LangFamily::CCpp
                && !qualified
                && matches!(kind, "type_ref" | "extends" | "calls")
                && candidates.iter().any(|s| s.qualified == name)
            {
                candidates.retain(|s| s.qualified == name);
            }
            // C's tag and typedef namespaces often share a spelling
            // (typedef struct Point {...} Point). Prefer the ordinary name.
            if lang == LangFamily::CCpp && kind == "type_ref" {
                let aliases: HashSet<_> = candidates
                    .iter()
                    .filter(|s| s.kind == "type_alias")
                    .map(|s| s.file.as_str())
                    .collect();
                candidates.retain(|s| s.kind == "type_alias" || !aliases.contains(s.file.as_str()));
            }
            // Prototypes and extensions remain searchable. Prefer a definition
            // matching the imported header, even across include/ and src/.
            prefer_definitions(&mut candidates);
            if lang == LangFamily::CCpp
                && candidates.len() > 1
                && !candidates.iter().any(|s| s.file == src)
                && let Some(def) = unique(candidates.iter().copied().filter(|s| {
                    bindings.iter().flat_map(|b| &b.files).any(|file| {
                        Path::new(file).file_stem() == Path::new(&s.file).file_stem()
                            || self
                                .imports_of(&s.file)
                                .iter()
                                .any(|b| b.files.contains(file))
                    })
                }))
            {
                return Some(def);
            }
        }
        if kind == "type_ref"
            && matches!(lang, LangFamily::Rust | LangFamily::JsTs)
            && candidates.len() > 1
        {
            return unique(candidates.into_iter().filter(|s| s.file == src));
        }
        if candidates.len() <= 1 {
            return candidates.first().copied();
        }
        let bucket = module_bucket_for_path(src);
        for stage in [
            ResolutionEvidence::LocalFile,
            ResolutionEvidence::WildcardImport,
            ResolutionEvidence::SameModule,
            ResolutionEvidence::GlobalUnique,
        ] {
            let mut eligible = candidates.iter().copied().filter(|s| match stage {
                ResolutionEvidence::LocalFile => s.file == src,
                ResolutionEvidence::WildcardImport => {
                    bindings.iter().any(|b| b.files.contains(&s.file))
                }
                ResolutionEvidence::SameModule => {
                    qual.is_empty() && s.exported && module_bucket_for_path(&s.file) == bucket
                }
                _ => true,
            });
            if let Some(first) = eligible.next() {
                return eligible.next().is_none().then_some(first);
            }
        }
        None
    }
    fn changed_owners<'a>(
        &'a self,
        dirty: &HashSet<String>,
        removed: &'a HashSet<String>,
    ) -> HashSet<(LangFamily, &'a str)> {
        let mut owners = HashSet::new();
        let mut record = |family, name: &'a str, is_type| {
            if is_type {
                owners.extend([(family, name), (family, member_name(name))]);
            }
            if let Some((owner, _)) = name.rsplit_once("::").or_else(|| name.rsplit_once('.')) {
                owners.extend([(family, owner), (family, member_name(owner))]);
            }
        };
        for s in self
            .symbols
            .values()
            .flatten()
            .filter(|s| dirty.contains(&s.file))
        {
            record(
                lang_family(&s.file),
                &s.qualified,
                accepts("type_ref", &s.kind),
            );
        }
        // Deleted rows retain their names but no longer carry a file or kind.
        if !removed.is_empty() {
            for family in dirty.iter().map(|p| lang_family(p)).collect::<HashSet<_>>() {
                for name in removed {
                    record(family, name, true);
                }
            }
        }
        owners
    }
    fn affected(
        &self,
        dirty: &HashSet<String>,
        removed: &HashSet<String>,
    ) -> (HashSet<String>, HashSet<String>) {
        // Ordinary imports invalidate only the importer. Re-exports also
        // invalidate its consumers, including when the old target disappeared.
        let mut reverse: HashMap<&str, Vec<(&str, bool)>> = HashMap::new();
        let dirty_go_dirs: HashSet<&str> = dirty
            .iter()
            .filter(|p| p.ends_with(".go"))
            .map(|p| dir(p))
            .collect();
        // A newly introduced or removed suffix collision can be absent
        // from both old_file and files. Group dirty paths once per sync.
        let mut changed: HashMap<LangFamily, Vec<&str>> = HashMap::new();
        for path in dirty {
            let family = lang_family(path);
            if matches!(
                family,
                LangFamily::CCpp | LangFamily::Jvm | LangFamily::Swift | LangFamily::PowerShell
            ) {
                changed.entry(family).or_default().push(path);
            }
        }
        let mut affected = dirty.clone();
        if !dirty_go_dirs.is_empty() {
            affected.extend(
                self.files
                    .iter()
                    .filter(|p| p.ends_with(".go") && dirty_go_dirs.contains(dir(p)))
                    .cloned(),
            );
        }
        for (src, bindings) in &self.imports {
            let is_go_src = src.ends_with(".go");
            let family = lang_family(src);
            if let Some(paths) = changed.get(&family)
                && bindings.iter().any(|b| {
                    let leaf = import_leaf(family, &b.scope);
                    paths.iter().any(|p| match family {
                        LangFamily::Jvm => {
                            jvm_class(p, &leaf)
                                || if b.original == "*" {
                                    suffix(dir(p), &leaf)
                                } else {
                                    leaf.rsplit_once('/')
                                        .is_some_and(|(pkg, _)| suffix(dir(p), pkg))
                                }
                        }
                        LangFamily::Swift => suffix(p, &leaf) || suffix(dir(p), &b.scope),
                        _ => suffix(p, &leaf),
                    })
                })
            {
                affected.insert(src.clone());
            }
            for b in bindings {
                for path in b.files.iter().chain(&b.old_file) {
                    reverse
                        .entry(path)
                        .or_default()
                        .push((src, b.reexport || family == LangFamily::Rust));
                }
                if is_go_src && !dirty_go_dirs.is_empty() && !b.scope.is_empty() {
                    let matches_dirty_pkg = dirty_go_dirs.iter().any(|d| {
                        b.scope == *d
                            || (b.scope.len() > d.len()
                                && b.scope.ends_with(d)
                                && b.scope.as_bytes()[b.scope.len() - d.len() - 1] == b'/')
                    });
                    if matches_dirty_pkg {
                        affected.insert(src.clone());
                    }
                }
            }
        }
        // Qualified type facts can bypass use declarations entirely.
        for sym in self
            .symbols
            .values()
            .flatten()
            .filter(|s| s.file.ends_with(".rs"))
        {
            let Some((fact, false)) = &sym.result else {
                continue;
            };
            let mut depend_on = |target: &str| {
                for dep in self.rust_type_dep_files(&sym.file, target) {
                    reverse.entry(dep).or_default().push((&sym.file, true));
                }
            };
            if sym.kind == "type_alias" {
                depend_on(fact.strip_prefix("@unwrap_alias_ref:").unwrap_or(fact));
            } else if sym.kind == "enum"
                && let Some(list) = fact.strip_prefix("@variants:")
            {
                for (_, target) in list.split(',').filter_map(|pair| pair.split_once('=')) {
                    depend_on(target);
                }
            }
        }
        let mut pending: Vec<_> = dirty.iter().map(String::as_str).collect();
        let owners = self.changed_owners(dirty, removed);
        let changed_owner = |s: &Symbol| {
            let family = lang_family(&s.file);
            owners.contains(&(family, s.qualified.as_str()))
                || owners.contains(&(family, s.name.as_str()))
        };
        // A Swift extension or C++ implementation can live outside the
        // parent file. Build both reverse graphs in the same pass.
        let mut children_of: HashMap<&str, Vec<&Symbol>> = HashMap::new();
        let mut queue = Vec::new();
        if !self.parents.is_empty() || !owners.is_empty() {
            for sym in self.symbols.values().flatten() {
                if accepts("type_ref", &sym.kind) && changed_owner(sym) {
                    queue.push(sym);
                }
                for parent in self.parents.get(&sym.id).into_iter().flatten() {
                    reverse
                        .entry(&parent.file)
                        .or_default()
                        .push((&sym.file, true));
                    children_of.entry(&parent.id).or_default().push(sym);
                    if changed_owner(parent) {
                        affected.insert(sym.file.clone());
                        pending.push(&sym.file);
                        queue.push(sym);
                    }
                }
            }
        }
        walk(
            pending,
            |p| p,
            |path, pending| {
                for &(src, reexport) in reverse.get(path).into_iter().flatten() {
                    affected.insert(src.to_owned());
                    if reexport {
                        pending.push(src);
                    }
                }
            },
        );
        // Callers in unrelated files may refer to inherited methods.
        let mut quals = HashSet::new();
        let mut push_qual = |name: &str, qualified: &str| {
            quals.insert(name.to_owned());
            quals.insert(qualified.to_owned());
            quals.insert(format!("super::{name}"));
            quals.insert(format!("super::{qualified}"));
        };
        walk(
            queue,
            |s| &s.id,
            |sym, pending| {
                let children = children_of.get(sym.id.as_str());
                if children.is_some()
                    || self.parents.contains_key(&sym.id)
                    || dirty.contains(&sym.file)
                {
                    push_qual(&sym.name, &sym.qualified);
                }
                if let Some(children) = children {
                    pending.extend_from_slice(children);
                }
            },
        );
        for name in removed.iter().filter(|n| !n.is_empty()) {
            push_qual(name, member_name(name));
        }
        (affected, quals)
    }
}
// Prove unchanged lookup semantics before discarding the old file rows. A new
// free function is local only if no stored reference can name it, even via a
// qualified path. Anything ambiguous takes the complete invalidation path.
pub(super) enum Edit {
    Global,
    Local,
    ReuseEdges { added_symbols: bool },
}

pub(super) fn classify_edit(
    tx: &Connection,
    wt: &str,
    path: &str,
    output: &crate::extract::FileExtraction,
    facts: &[TypeFact],
) -> T3Result<Edit> {
    // Linked revisions salt every symbol and the file anchor with the content hash.
    // Compare declarations by their stable structural identity before relabelling edges.
    let mut ids = HashMap::<String, String>::new();
    if !wt.is_empty() {
        let new: HashMap<_, _> = output
            .symbols
            .iter()
            .map(|s| {
                (
                    (s.qualified_name.as_str(), s.kind.as_str(), s.line_start),
                    &s.id,
                )
            })
            .collect();
        if new.len() != output.symbols.len() {
            return Ok(Edit::Global);
        }
        let mut q=tx.prepare_cached("SELECT id,qualified_name,kind,line_start FROM cg_symbols WHERE worktree_id=?1 AND rel_path=?2").map_err(sqlite_err)?;
        let mut rows = q.query([wt, path]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let Some(id) = new.get(&(
                text_field(r, 1)?,
                text_field(r, 2)?,
                r.get(3).map_err(sqlite_err)?,
            )) else {
                return Ok(Edit::Global);
            };
            ids.insert(text_field(r, 0)?.into(), (*id).clone());
        }
        // A promoted caller can still point directly at a private revision.
        if tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM cg_edges WHERE dst_symbol_id IN
            (SELECT id FROM cg_symbols WHERE worktree_id=?1 AND rel_path=?2)
            AND worktree_id IN (SELECT source_wt FROM cg_wt_shares WHERE worktree_id=?1))",
                [wt, path],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sqlite_err)?
        {
            return Ok(Edit::Global);
        }
        let declared: HashSet<_> = output.symbols.iter().map(|s| &s.id).collect();
        if let Some(anchor) = output
            .edges
            .iter()
            .map(|e| &e.src_symbol_id)
            .find(|id| !declared.contains(id))
        {
            let mut q=tx.prepare_cached("SELECT DISTINCT src_symbol_id FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2").map_err(sqlite_err)?;
            for old in q
                .query_map([wt, path], |r| r.get::<_, String>(0))
                .map_err(sqlite_err)?
            {
                ids.entry(old.map_err(sqlite_err)?)
                    .or_insert_with(|| anchor.clone());
            }
        }
    }
    let mut old=tx.prepare_cached("SELECT symbol_id,target,factory FROM cg_type_facts WHERE worktree_id=?2 AND rel_path=?1 AND target IS NOT NULL").map_err(sqlite_err)?;
    let mut rows = old.query([path, wt]).map_err(sqlite_err)?;
    let mut remaining: HashMap<_, _> = facts.iter().map(|f| (f.symbol_id.as_str(), f)).collect();
    while let Some(row) = rows.next().map_err(sqlite_err)? {
        let old_id = text_field(row, 0)?;
        let id = ids.get(old_id).map_or(old_id, String::as_str);
        let Some(f) = remaining.remove(id) else {
            return Ok(Edit::Global);
        };
        if f.target != row.get::<_, String>(1).map_err(sqlite_err)?
            || f.factory != row.get::<_, bool>(2).map_err(sqlite_err)?
        {
            return Ok(Edit::Global);
        }
    }
    let mut symbols: HashMap<_, _> = output.symbols.iter().map(|s| (s.id.as_str(), s)).collect();
    if symbols.len() != output.symbols.len() {
        return Ok(Edit::Global);
    }
    let mut removed = Vec::new();
    let mut stmt = tx
        .prepare_cached(
            "SELECT id,signature,is_exported,visibility,name,qualified_name,kind FROM cg_symbols WHERE worktree_id=?2 AND rel_path=?1",
        )
        .map_err(sqlite_err)?;
    let mut rows = stmt.query([path, wt]).map_err(sqlite_err)?;
    while let Some(row) = rows.next().map_err(sqlite_err)? {
        let old_id = text_field(row, 0)?;
        let id = ids.get(old_id).map_or(old_id, String::as_str);
        let Some(sym) = symbols.remove(id) else {
            // An isolated free function may be renamed without changing any
            // binding. Prove isolation for both spellings, including aliases.
            let signature = text_field(row, 1)?;
            if !wt.is_empty()
                || !output.edges.is_empty()
                || removed.len() >= 16
                || text_field(row, 6)? != "function"
                || text_field(row, 4)? != text_field(row, 5)?
                || signature.starts_with("export default ")
                || signature.starts_with("#[macro_export] macro_rules!")
            {
                return Ok(Edit::Global);
            }
            removed.push(text_field(row, 4)?.to_owned());
            continue;
        };
        if sym.signature != row.get::<_, String>(1).map_err(sqlite_err)?
            || sym.is_exported != row.get::<_, bool>(2).map_err(sqlite_err)?
            || sym.visibility != row.get::<_, String>(3).map_err(sqlite_err)?
        {
            return Ok(Edit::Global);
        }
    }
    // Return facts on newly declared functions are local only when the
    // function itself is unreferenced. A new fact on an old ID can retarget
    // an arbitrary factory chain, even with unchanged call edges.
    if remaining.keys().any(|id| !symbols.contains_key(id)) {
        return Ok(Edit::Global);
    }
    if !removed.is_empty()
        && tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM cg_edges WHERE worktree_id='' AND src_rel_path=?1)
          OR EXISTS(SELECT 1 FROM cg_edges WHERE worktree_id='' AND dst_rel_path=?1)
          OR EXISTS(SELECT 1 FROM cg_contract_sites WHERE worktree_id='' AND rel_path=?1)",
                [path],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sqlite_err)?
    {
        return Ok(Edit::Global);
    }
    if !symbols.is_empty() || !removed.is_empty() {
        if symbols.len() + removed.len() > 16
            || symbols.values().any(|s| {
                s.kind != crate::types::SymbolKind::Function
                    || s.name != s.qualified_name
                    || s.signature.starts_with("export default ")
                    || s.signature.starts_with("#[macro_export] macro_rules!")
            })
        {
            return Ok(Edit::Global);
        }
        let names: Vec<_> = symbols
            .values()
            .map(|s| s.name.as_str())
            .chain(removed.iter().map(String::as_str))
            .collect();
        let probes = names
            .iter()
            .zip(1..)
            .map(|(name, i)| {
                if name.contains(['*', '?', '[']) {
                    format!("substr(dst_name,-length(?{i}))=?{i}")
                } else {
                    format!("dst_name GLOB '*'||?{i}")
                }
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        // Factory references can also be stored as receiver metadata.
        // Unary + lets SQLite scan the sparse has_receiver index.
        let factory_probes = |column: &str| {
            (1..=names.len())
                .map(|i| format!("substr({column},-length(?{i}))=?{i}"))
                .collect::<Vec<_>>()
                .join(" OR ")
        };
        let facts = factory_probes("target");
        let obj_probes = (1..=names.len())
            .map(|i| {
                format!(
                    "instr(target||',','='||?{i}||',')>0 OR instr(target||',','.'||?{i}||',')>0"
                )
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        // Both the root factory and a chained member may have a #slot.
        let receivers = (1..=names.len())
            .map(|i| format!("instr(substr(dst_scope_rel,10),?{i})>0"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let scopes = VisibleScope::for_conn(tx, wt)?.file_scopes(names.len() + 1);
        let referenced: bool = tx
            .query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM cg_edges WHERE worktree_id IN ({scopes}) AND ({probes}))
             OR EXISTS(SELECT 1 FROM cg_type_facts WHERE worktree_id IN ({scopes}) AND target GLOB '@obj:*' AND ({obj_probes}))
             OR EXISTS(SELECT 1 FROM cg_type_facts WHERE worktree_id IN ({scopes}) AND factory=1 AND ({facts}))
             OR EXISTS(SELECT 1 FROM cg_edges WHERE worktree_id IN ({scopes}) AND src_symbol_id IN
                 (SELECT symbol_id FROM cg_type_facts WHERE has_receiver=1 AND +worktree_id IN ({scopes}))
                 AND dst_scope_rel GLOB '@factory:*' AND ({receivers}))"
                ),
                rusqlite::params_from_iter(names.into_iter().chain([wt])),
                |r| r.get(0),
            )
            .map_err(sqlite_err)?;
        if referenced {
            return Ok(Edit::Global);
        }
    }
    // IDs include line_start, so exact identity also preserves hub locations.
    let reuse = same_edges(tx, wt, path, output, &ids, false)?;
    if !reuse && !same_edges(tx, wt, path, output, &ids, true)? {
        return Ok(Edit::Global);
    }
    for (old, new) in ids {
        if reuse {
            tx.prepare_cached(
                "UPDATE cg_edges SET src_symbol_id=?1 WHERE src_symbol_id=?2 AND worktree_id=?3",
            )
            .and_then(|mut q| q.execute([&new, &old, wt]))
            .map_err(sqlite_err)?;
        }
        tx.prepare_cached(
            "UPDATE cg_edges SET dst_symbol_id=?1 WHERE dst_symbol_id=?2 AND worktree_id=?3",
        )
        .and_then(|mut q| q.execute([&new, &old, wt]))
        .map_err(sqlite_err)?;
    }
    Ok(if reuse {
        Edit::ReuseEdges {
            added_symbols: !symbols.is_empty() || !removed.is_empty(),
        }
    } else {
        Edit::Local
    })
}

fn same_edges(
    tx: &Connection,
    wt: &str,
    path: &str,
    output: &crate::extract::FileExtraction,
    ids: &HashMap<String, String>,
    bindings_only: bool,
) -> T3Result<bool> {
    let mut stmt=tx.prepare_cached("SELECT edge_kind,dst_name,dst_qualifier,dst_scope_rel,src_symbol_id,line,confidence
        FROM cg_edges WHERE worktree_id=?3 AND src_rel_path=?1 AND (?2=0 OR edge_kind IN ('imports','extends','implements')) ORDER BY id").map_err(sqlite_err)?;
    let mut rows = stmt
        .query(params![path, bindings_only, wt])
        .map_err(sqlite_err)?;
    for e in output.edges.iter().filter(|e| {
        !bindings_only || matches!(e.edge_kind.as_str(), "imports" | "extends" | "implements")
    }) {
        let Some(row) = rows.next().map_err(sqlite_err)? else {
            return Ok(false);
        };
        for (i, value) in [
            e.edge_kind.as_str(),
            &e.dst_name,
            &e.dst_qualifier,
            &e.dst_scope_rel,
            &e.src_symbol_id,
        ]
        .iter()
        .enumerate()
        {
            let stored = row.get_ref(i).map_err(sqlite_err)?.as_str();
            if i == 1
                && e.dst_scope_rel == "@macro"
                && stored
                    .as_ref()
                    .is_ok_and(|name| name.strip_suffix('!') == Some(*value))
            {
                continue;
            }
            if i == 4
                && stored
                    .as_ref()
                    .is_ok_and(|old| ids.get(*old).is_some_and(|new| new == *value))
            {
                continue;
            }
            if stored != Ok(*value) {
                return Ok(false);
            }
        }
        if !bindings_only
            && (row.get::<_, u32>(5).map_err(sqlite_err)? != e.line
                || row.get::<_, f64>(6).map_err(sqlite_err)? != e.confidence)
        {
            return Ok(false);
        }
    }
    Ok(rows.next().map_err(sqlite_err)?.is_none())
}

// An inherited source retains its base symbols. Only sources whose bindings
// differ need a private edge set. Rebuild those sets when the overlay changes,
// so reverting a deletion also restores ambiguous base calls.
fn inherited_overrides(
    tx: &Connection,
    wt: &str,
    index: &Index,
    restored: &HashSet<String>,
    rebindings: &InheritedRebindings,
    candidates: Option<&HashSet<String>>,
) -> T3Result<(HashSet<String>, HashSet<String>)> {
    let mut counts = HashMap::<String, (bool, bool)>::new();
    let filter = if candidates.is_some() {
        "AND src_rel_path IN (SELECT value FROM json_each(?2))"
    } else {
        ""
    };
    let mut stmt=tx.prepare(&format!("SELECT src_rel_path,src_symbol_id,edge_kind,dst_name,dst_qualifier,
                dst_scope_rel,dst_symbol_id,dst_rel_path,id,worktree_id
         FROM cg_edges WHERE worktree_id IN (SELECT '' UNION SELECT source_wt FROM cg_wt_shares WHERE worktree_id=?1)
         AND src_rel_path NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?1) {filter}")).map_err(sqlite_err)?;
    let mut rows = if let Some(paths) = candidates {
        stmt.query(params![wt, json!(paths).to_string()])
    } else {
        stmt.query([wt])
    }
    .map_err(sqlite_err)?;
    while let Some(r) = rows.next().map_err(sqlite_err)? {
        let text = |i| text_field(r, i);
        let src = text(0)?;
        if text(9)? != rebindings.shared_path(src) || counts.get(src) == Some(&(true, true)) {
            continue;
        }
        let kind = text(2)?;
        let (sym, path) = if kind == "imports" {
            let id: i64 = r.get(8).map_err(sqlite_err)?;
            let (local, scope) = (text(4)?, text(5)?);
            let Some(b) = index.imports.get(src).and_then(|bs| {
                bs.iter()
                    .find(|b| b.id == id || (b.owned && b.local == local && b.scope == scope))
            }) else {
                continue;
            };
            index.import_target(src, b)
        } else {
            let sym = index.resolve(
                src,
                text(1)?,
                if is_swift_base(src, kind) {
                    "extends"
                } else {
                    kind
                },
                text(3)?,
                text(4)?,
                text(5)?,
            );
            (sym, sym.map(|s| s.file.as_str()))
        };
        let raw = r.get_ref(6).map_err(sqlite_err)?.as_str().ok();
        let effective = raw.map(|d| rebindings.base_to_overlay.get(d).map_or(d, String::as_str));
        let id = text(1)?;
        let suppress = index.suppress_edge(src, id, kind, text(3)?, text(4)?, sym);
        let (changed, surviving) = counts.entry(src.into()).or_default();
        *surviving |= !suppress;
        if suppress
            || raw.is_some_and(|d| rebindings.hidden.contains(d))
            || effective != sym.map(|s| s.id.as_str())
            || r.get_ref(7).map_err(sqlite_err)?.as_str().ok() != path
        {
            *changed = true;
        }
    }
    let mut sources = HashSet::new();
    let mut empty = HashSet::new();
    for (path, (changed, surviving)) in counts {
        if changed {
            if !surviving && !restored.contains(&path) {
                empty.insert(path);
            } else {
                sources.insert(path);
            }
        }
    }
    Ok((sources, empty))
}

impl Index {
    fn import_target<'a>(
        &'a self,
        src: &str,
        b: &'a Binding,
    ) -> (Option<&'a Symbol>, Option<&'a str>) {
        if b.original == "*" && lang_family(src) == LangFamily::Jvm {
            return (None, b.files.first().map(String::as_str));
        }
        let sym = unique(
            b.files
                .iter()
                .flat_map(|f| self.exported(f, b.item(src), "imports")),
        );
        let path = unique(b.files.iter())
            .map(String::as_str)
            .or_else(|| sym.map(|s| s.file.as_str()))
            .or_else(|| b.files.iter().min().map(String::as_str));
        (sym, path)
    }

    fn import_target_owned(
        &mut self,
        tx: &Connection,
        src: &str,
        idx: usize,
    ) -> T3Result<(Option<String>, Option<String>)> {
        loop {
            let res = {
                let b = &self.imports[src][idx];
                let (sym, path) = self.import_target(src, b);
                (sym.map(|s| s.id.clone()), path.map(str::to_owned))
            };
            if !self.flush_misses(tx)? {
                return Ok(res);
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors Index::resolve arguments plus original edge kind"
    )]
    fn resolve_and_check_suppress(
        &mut self,
        tx: &Connection,
        src: &str,
        src_id: &str,
        resolve_kind: &str,
        orig_kind: &str,
        name: &str,
        qual: &str,
        scope_rel: &str,
    ) -> T3Result<(Option<ResolvedTarget>, bool)> {
        loop {
            let res = {
                let sym = self.resolve(src, src_id, resolve_kind, name, qual, scope_rel);
                let suppressed = self.suppress_edge(src, src_id, orig_kind, name, qual, sym);
                (
                    sym.map(|s| ResolvedTarget {
                        id: s.id.clone(),
                        file: s.file.clone(),
                        kind: s.kind.clone(),
                    }),
                    suppressed,
                )
            };
            if !self.flush_misses(tx)? {
                return Ok(res);
            }
        }
    }
}

// Qualified Rust references can bypass imports entirely. A re-export or
// type-alias module can change their binding without changing definition names.
fn dirty_rust_modules(
    index: &Index,
    dirty: &HashSet<String>,
    affected: &HashSet<String>,
) -> HashSet<String> {
    let mut modules = HashSet::new();
    let alias_files: HashSet<&str> = index
        .symbols
        .values()
        .flatten()
        .filter(|s| s.kind == "type_alias" && s.file.ends_with(".rs"))
        .map(|s| s.file.as_str())
        .collect();
    let relevant = |path: &String| {
        dirty.contains(path)
            || (affected.contains(path)
                && (alias_files.contains(path.as_str())
                    || index
                        .imports
                        .get(path)
                        .is_some_and(|bs| bs.iter().any(|b| b.reexport))))
    };
    // A qualified call can start at the package name even if the entry
    // only declares modules, without re-exporting any of their members.
    for (name, entry) in &index.rust_crates {
        if affected.contains(entry) {
            modules.insert(name.replace('-', "_"));
        }
    }
    let logical = index.rust_children.iter().filter_map(|(stem, child)| {
        child
            .as_ref()
            .filter(|p| relevant(p))
            .map(|_| stem.as_str())
    });
    for stem in affected
        .iter()
        .filter(|p| relevant(p))
        .filter_map(|path| path.strip_suffix(".rs"))
        .chain(logical)
    {
        let (prefix, path) = stem
            .rsplit_once("/src/")
            .unwrap_or(("", stem.strip_prefix("src/").unwrap_or(stem)));
        if matches!(path, "lib" | "main")
            || index
                .rust_crates
                .values()
                .any(|entry| entry.strip_suffix(".rs") == Some(stem))
        {
            modules.insert("crate".to_owned());
            if !prefix.is_empty() {
                modules.insert(
                    prefix
                        .rsplit('/')
                        .next()
                        .unwrap_or(prefix)
                        .replace('-', "_"),
                );
            }
            continue;
        }
        let mut suffix = path.strip_suffix("/mod").unwrap_or(path);
        loop {
            let m = suffix.replace('/', "::");
            modules.extend([
                format!("crate::{m}"),
                format!("self::{m}"),
                format!("super::{m}"),
                m,
            ]);
            let Some((_, rest)) = suffix.split_once('/') else {
                break;
            };
            suffix = rest;
        }
    }
    modules
}

// Pruned built-ins have no persisted lexical edge. A new project definition
// can shadow them. Replay only matching, hash-verified sources and map owners
// by declaration coordinates (promoted revisions keep their original IDs).
fn has_reference(tx: &Connection, wt: &str, e: &crate::extract::ExtractedEdge) -> T3Result<bool> {
    tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM cg_edges WHERE worktree_id=?1 AND src_symbol_id=?2 AND edge_kind=?3 AND dst_name=?4 AND dst_qualifier=?5 AND dst_scope_rel=?6 AND line=?7)")
        .and_then(|mut q|q.query_row(params![wt,e.src_symbol_id,e.edge_kind.as_str(),e.dst_name,e.dst_qualifier,e.dst_scope_rel,e.line],|r|r.get(0))).map_err(sqlite_err)
}

fn shadow_refs(
    tx: &Connection,
    wt: &str,
    index: &Index,
    (dirty, reused): (&HashSet<String>, &HashSet<String>),
    aliases: &InheritedRebindings,
    guard: &SafePathGuard,
    full: bool,
) -> T3Result<Vec<(String, crate::extract::ExtractedEdge)>> {
    let mut scan_all = full;
    let mut shadows = HashMap::<LangFamily, HashSet<&str>>::new();
    for sym in index.symbols.values().flatten() {
        if !accepts("type_ref", &sym.kind) {
            continue;
        }
        let family = lang_family(&sym.file);
        if builtin(family, &sym.name) {
            scan_all |= dirty.contains(&sym.file);
            shadows.entry(family).or_default().insert(&sym.name);
        }
    }
    let mut refs = Vec::new();
    if shadows.is_empty() {
        return Ok(refs);
    }
    let scope = VisibleScope::for_conn(tx, wt)?;
    let mut stmt = tx
        .prepare(&format!(
            "SELECT rel_path,content_sha,worktree_id FROM cg_files f WHERE {}",
            scope.file_visible("f", 1, true)
        ))
        .map_err(sqlite_err)?;
    let mut files = stmt.query([wt]).map_err(sqlite_err)?;
    while let Some(row) = files.next().map_err(sqlite_err)? {
        let path = text_field(row, 0)?;
        let physical = text_field(row, 2)?;
        if (!scan_all && !dirty.contains(path))
            || (physical == wt && dirty.contains(path) && !reused.contains(path))
        {
            continue;
        }
        let Some(lang) = crate::census::classify_source_path(path) else {
            continue;
        };
        let Some(names) = shadows.get(&lang.family()) else {
            continue;
        };
        let Ok(bytes) = guard.read_regular_limited(Path::new(path), MAX_READ_BYTES) else {
            continue;
        };
        let Ok(source) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if !names.iter().any(|n| source.contains(n)) || sha256_hex(&bytes) != text_field(row, 1)? {
            continue;
        }
        let edge_wt = if !wt.is_empty() && aliases.has_override(path) {
            wt
        } else {
            physical
        };
        let parsed = crate::extract::extract_file(physical, path, lang, source)?;
        for mut e in parsed.edges.into_iter().filter(|e| {
            (e.edge_kind == crate::EdgeKind::TypeRef && names.contains(e.dst_name.as_str()))
                || (prelude_receiver(e.edge_kind.as_str(), &e.dst_qualifier)
                    && names.contains(e.dst_qualifier.as_str()))
        }) {
            if !physical.is_empty()
                && let Some(owner) = parsed.symbols.iter().find(|s| s.id == e.src_symbol_id)
            {
                let Some(actual)=tx.prepare_cached("SELECT id FROM cg_symbols WHERE worktree_id=?1 AND rel_path=?2 AND qualified_name=?3 AND kind=?4 AND line_start=?5").map_err(sqlite_err)?
                    .query_row(params![physical,path,owner.qualified_name,owner.kind.as_str(),owner.line_start],|r|r.get(0)).optional().map_err(sqlite_err)? else {continue};
                e.src_symbol_id = actual;
            }
            // Existing references already participate in normal rebinding.
            // In particular, don't clone an inherited edge set for those.
            let kind = e.edge_kind.as_str();
            let sym = index.resolve(
                path,
                &e.src_symbol_id,
                kind,
                &e.dst_name,
                &e.dst_qualifier,
                &e.dst_scope_rel,
            );
            if !index.suppress_edge(
                path,
                &e.src_symbol_id,
                kind,
                &e.dst_name,
                &e.dst_qualifier,
                sym,
            ) && !has_reference(tx, edge_wt, &e)?
            {
                refs.push((path.to_owned(), e));
            }
        }
    }
    Ok(refs)
}

// A retained override may have pruned a physical type reference when it
// resolved to its own declaration or to a builtin in an earlier generation.
fn restore_pruned_refs(
    tx: &Connection,
    wt: &str,
    index: &Index,
    aliases: &InheritedRebindings,
    existing: &HashSet<String>,
    sources: &HashSet<String>,
) -> T3Result<()> {
    let mut retained: Vec<_> = existing.intersection(sources).collect();
    if retained.is_empty() {
        return Ok(());
    }
    retained.sort_unstable();
    let mut probe=tx.prepare_cached(
        "SELECT p.id,p.src_symbol_id,p.dst_name,p.dst_qualifier,p.dst_scope_rel,p.edge_kind
         FROM cg_edges p WHERE p.worktree_id=?1 AND p.src_rel_path=?2 AND p.edge_kind IN ('type_ref','calls')
         AND NOT EXISTS(SELECT 1 FROM cg_edges o WHERE o.worktree_id=?3 AND o.src_rel_path=?2
             AND o.edge_kind=p.edge_kind AND o.src_symbol_id=p.src_symbol_id AND o.dst_name=p.dst_name
             AND o.dst_qualifier=p.dst_qualifier AND o.dst_scope_rel=p.dst_scope_rel AND o.line=p.line)
         ORDER BY p.id").map_err(sqlite_err)?;
    let mut missing = Vec::<i64>::new();
    for path in retained {
        let mut rows = probe
            .query([aliases.shared_path(path), path, wt])
            .map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let src = text_field(row, 1)?;
            let name = text_field(row, 2)?;
            let qual = text_field(row, 3)?;
            let kind = text_field(row, 5)?;
            if kind != "type_ref" && !prelude_receiver(kind, qual) {
                continue;
            }
            let sym = index.resolve(path, src, kind, name, qual, text_field(row, 4)?);
            if index.suppress_edge(path, src, kind, name, qual, sym) {
                continue;
            }
            missing.push(row.get(0).map_err(sqlite_err)?);
        }
    }
    // Finish the probes before mutating their source table.
    for id in missing {
        tx.prepare_cached(
            "INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,
             dst_qualifier,dst_scope_rel,edge_kind,line,confidence)
             SELECT ?1,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,
             edge_kind,line,confidence FROM cg_edges WHERE id=?2",
        )
        .and_then(|mut q| q.execute(params![wt, id]))
        .map_err(sqlite_err)?;
    }
    Ok(())
}

fn incremental_probes(column: &str, qualifiers: bool, rust_modules: bool) -> String {
    let receivers = if !qualifiers {
        String::new()
    } else {
        format!(
            " UNION SELECT {column} FROM cg_edges WHERE worktree_id=?1 AND edge_kind='calls' AND dst_qualifier IN (SELECT value FROM json_each(?5))"
        )
    };
    let module_edges = if !rust_modules {
        String::new()
    } else {
        format!(" UNION SELECT {column} FROM cg_edges WHERE worktree_id=?1 AND edge_kind IN ('calls','type_ref','references')
          AND dst_scope_rel<>'' AND src_rel_path GLOB '*.rs'
          AND (dst_scope_rel IN (SELECT value FROM json_each(?6))
               OR EXISTS (SELECT 1 FROM json_each(?6) p WHERE instr(dst_scope_rel,p.value||'::')=1))")
    };
    format!(
            "
        SELECT {column} FROM cg_edges WHERE worktree_id=?1 AND src_rel_path IN (SELECT value FROM json_each(?2))
        UNION SELECT {column} FROM cg_edges WHERE worktree_id=?1 AND src_symbol_id IN (SELECT symbol_id FROM cg_type_facts WHERE has_receiver=1 AND +worktree_id=?1) AND (dst_scope_rel GLOB '@factory:*' OR dst_scope_rel GLOB '@variant:*' OR dst_scope_rel GLOB '@field:*')
        UNION SELECT {column} FROM cg_edges WHERE worktree_id=?1 AND dst_rel_path IN (SELECT value FROM json_each(?3))
        UNION SELECT {column} FROM cg_edges WHERE worktree_id=?1 AND dst_name IN (SELECT value FROM json_each(?4)){receivers}{module_edges}")
}

pub(super) fn resolve_edges(
    tx: &Connection,
    (manifest, guard, aliases): (&ManifestIndex, &SafePathGuard, &mut InheritedRebindings),
    wt: &str,
    (dirty, reused): (&HashSet<String>, &HashSet<String>),
    removed_names: &HashSet<String>,
    full: bool,
    local: bool,
) -> T3Result<usize> {
    resolve_edges_with_mode(
        tx,
        (manifest, guard, aliases),
        wt,
        (dirty, reused),
        removed_names,
        full,
        local,
        LoadMode::Auto,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal wrapper adding LoadMode for eager-vs-lazy differential tests"
)]
fn resolve_edges_with_mode(
    tx: &Connection,
    (manifest, guard, aliases): (&ManifestIndex, &SafePathGuard, &mut InheritedRebindings),
    wt: &str,
    (dirty, reused): (&HashSet<String>, &HashSet<String>),
    removed_names: &HashSet<String>,
    full: bool,
    local: bool,
    mode: LoadMode,
) -> T3Result<usize> {
    let mut pruned = 0;
    if !wt.is_empty() && full {
        pruned=tx.execute("DELETE FROM cg_edges WHERE worktree_id=?1 AND src_rel_path NOT IN (SELECT rel_path FROM cg_files WHERE worktree_id=?1)",[wt]).map_err(sqlite_err)?;
    }
    let (mut index, preloaded_dirty_edges) =
        Index::load_with_mode(tx, wt, manifest, local.then_some(dirty), mode)?;
    let restored =
        if local || (full && wt.is_empty() && index.files.iter().all(|p| dirty.contains(p))) {
            Vec::new()
        } else {
            shadow_refs(tx, wt, &index, (dirty, reused), aliases, guard, full)?
        };
    let (mut affected, descendant_quals) = if local {
        (dirty.clone(), HashSet::new())
    } else if full {
        Default::default()
    } else {
        index.affected(dirty, removed_names)
    };
    let macro_names = if !full && !local && dirty.iter().any(|p| p.ends_with(".rs")) {
        index.dirty_macro_names(dirty, removed_names, &mut affected)
    } else {
        HashSet::new()
    };
    let modules = if full || local {
        HashSet::new()
    } else {
        dirty_rust_modules(&index, dirty, &affected)
    };

    let mut changed_names = HashSet::new();
    if !full && !local {
        changed_names = removed_names.clone();
        changed_names.extend(macro_names);
        if !removed_names.is_empty() && dirty.iter().any(|p| lang_family(p) == LangFamily::CCpp) {
            for name in removed_names {
                add_cpp_variants(&mut changed_names, name);
            }
        }
        for sym in index
            .symbols
            .values()
            .flatten()
            .filter(|s| dirty.contains(&s.file))
        {
            changed_names.extend([sym.name.clone(), sym.qualified.clone()]);
            if lang_family(&sym.file) == LangFamily::CCpp {
                add_cpp_variants(&mut changed_names, &sym.qualified);
            }
            // Direct Rust paths need not have an import edge, including when a
            // previously absent module appears. Probe the indexed name variants.
            if let Some(stem) = sym.file.strip_suffix(".rs") {
                let module = stem
                    .strip_suffix("/mod")
                    .or_else(|| stem.strip_suffix("/lib"))
                    .unwrap_or(stem);
                let module = module.rsplit_once("/src/").map_or_else(
                    || module.strip_prefix("src/").unwrap_or(module),
                    |(_, suffix)| suffix,
                );
                let mut suffix = module;
                loop {
                    let qualified = format!("{}::{}", suffix.replace('/', "::"), sym.qualified);
                    changed_names.extend([
                        format!("crate::{qualified}"),
                        format!("self::{qualified}"),
                        format!("super::{qualified}"),
                        qualified,
                    ]);
                    let Some((_, rest)) = suffix.split_once('/') else {
                        break;
                    };
                    suffix = rest;
                }
            }
        }
    }
    let mut sources = HashSet::new();
    if !wt.is_empty() && !local {
        let existing = if full {
            HashSet::new()
        } else {
            aliases.overrides()
        };
        let mut candidates = existing.clone();
        if !full {
            // Reuse the same indexed probes for physical sources and private updates.
            let mut q = tx
                .prepare(&incremental_probes(
                    "src_rel_path",
                    !descendant_quals.is_empty(),
                    !modules.is_empty(),
                ))
                .map_err(sqlite_err)?;
            let filters = [
                json!(affected),
                json!(dirty),
                json!(changed_names),
                json!(descendant_quals),
                json!(modules),
            ]
            .map(|x| x.to_string());
            let n = q.parameter_count();
            for scope in
                std::iter::once("").chain(aliases.shared_sources.iter().map(String::as_str))
            {
                let args = std::iter::once(scope)
                    .chain(filters.iter().map(String::as_str))
                    .take(n);
                for row in q
                    .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(0))
                    .map_err(sqlite_err)?
                {
                    candidates.insert(row.map_err(sqlite_err)?);
                }
            }
        }
        let paths = restored
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<HashSet<_>>();
        candidates.extend(paths.iter().cloned());
        let (clones, empty) = inherited_overrides(
            tx,
            wt,
            &index,
            &paths,
            aliases,
            (!full).then_some(&candidates),
        )?;
        sources = clones;
        if !empty.is_empty() {
            for path in empty {
                materialize_empty_overlay_file(tx, wt, &path, guard)?;
            }
            index = Index::load(tx, wt, manifest, None)?;
            *aliases = InheritedRebindings::load(tx, wt)?;
            sources = inherited_overrides(tx, wt, &index, &paths, aliases, None)?.0;
        }
        for path in &paths {
            if !tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM cg_files WHERE worktree_id=?1 AND rel_path=?2)",
                    [wt, path],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(sqlite_err)?
            {
                sources.insert(path.clone());
            }
        }
        // References restored from source have no corresponding physical row.
        // Keep them across unrelated edits while their shadow still exists.
        if !existing.is_empty() {
            let mut q=tx.prepare("SELECT src_rel_path,dst_name,dst_qualifier,edge_kind FROM cg_edges WHERE worktree_id=?1 AND edge_kind IN ('type_ref','calls') AND src_rel_path IN (SELECT value FROM json_each(?2))").map_err(sqlite_err)?;
            let mut rows = q
                .query(params![wt, json!(existing).to_string()])
                .map_err(sqlite_err)?;
            while let Some(r) = rows.next().map_err(sqlite_err)? {
                let (src, name, qual) = (text_field(r, 0)?, text_field(r, 1)?, text_field(r, 2)?);
                let kind = text_field(r, 3)?;
                if (kind == "type_ref" && builtin(lang_family(src), name)
                    || prelude_receiver(kind, qual))
                    && !index.suppress_edge(src, "", kind, name, qual, None)
                {
                    sources.insert(src.into());
                }
            }
        }
        for path in existing.difference(&sources) {
            // A later insert can reuse a deleted rowid. These imports are now inherited.
            if let Some(bindings) = index.imports.get_mut(path) {
                for b in bindings {
                    b.owned = false;
                }
            }
            pruned += tx
                .prepare_cached("DELETE FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=?2")
                .and_then(|mut q| q.execute([wt, path]))
                .map_err(sqlite_err)?;
        }
        let mut reload = false;
        let mut additions: Vec<_> = sources.difference(&existing).collect();
        additions.sort_unstable();
        for path in additions {
            tx.prepare_cached(
                "INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,
                    dst_qualifier,dst_scope_rel,edge_kind,line,confidence)
                 SELECT ?1,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,
                    edge_kind,line,confidence FROM cg_edges
                 WHERE worktree_id=?2 AND src_rel_path=?3 ORDER BY id",
            )
            .and_then(|mut q| q.execute([wt, aliases.shared_path(path), path]))
            .map_err(sqlite_err)?;
            copy_sites(tx, wt, aliases.shared_path(path), path)?;
            reload |= index.imports.contains_key(path);
        }
        affected.extend(sources.iter().cloned());

        if reload {
            index = Index::load(tx, wt, manifest, None)?;
        }
        restore_pruned_refs(tx, wt, &index, aliases, &existing, &sources)?;
        aliases.set_overrides(sources.clone());
    }
    for (path, e) in restored {
        affected.insert(path.clone());
        if has_reference(tx, wt, &e)? {
            continue;
        }
        tx.prepare_cached("INSERT INTO cg_edges(worktree_id,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,edge_kind,line,confidence)
        VALUES(?1,?2,?3,?4,?5,?6,?9,?7,?8)")
        .map_err(sqlite_err)?.execute(params![wt,e.src_symbol_id,path,e.dst_name,e.dst_qualifier,e.dst_scope_rel,e.line,e.confidence,e.edge_kind.as_str()]).map_err(sqlite_err)?;
    }
    // Resolve against a stable snapshot. Do not mutate indexes under a live
    // cursor. Only changed destinations need a write on the incremental path.
    let mut bindings_to_write: Vec<(i64, Option<String>, Option<String>)> = Vec::new();
    let mut suppressed = Vec::<i64>::new();
    let mut spellings = Vec::<(i64, String)>::new();
    let mut kinds = Vec::<(i64, &str)>::new();
    if index.lazy.is_some() {
        let mut owned_imports: Vec<OwnedImportRef> = Vec::new();
        for src in dirty {
            if let Some(bindings) = index.imports.get(src) {
                for (idx, b) in bindings.iter().enumerate() {
                    if b.owned {
                        owned_imports.push(OwnedImportRef {
                            src: src.clone(),
                            idx,
                            id: b.id,
                            old_symbol: b.old_symbol.clone(),
                            old_file: b.old_file.clone(),
                        });
                    }
                }
            }
        }
        for imp in owned_imports {
            let (id, path) = index.import_target_owned(tx, &imp.src, imp.idx)?;
            if id != imp.old_symbol || path != imp.old_file {
                bindings_to_write.push((imp.id, id, path));
            }
        }
    } else {
        for (src, bindings) in &index.imports {
            if !full && !affected.contains(src) {
                continue;
            }
            for b in bindings.iter().filter(|b| b.owned) {
                let (sym, path) = index.import_target(src, b);
                let id = sym.map(|s| s.id.as_str());
                if (id, path) != (b.old_symbol.as_deref(), b.old_file.as_deref()) {
                    bindings_to_write.push((b.id, id.map(str::to_owned), path.map(str::to_owned)));
                }
            }
        }
    }
    // The incremental branch probes indexed source, previous destination and exact
    // name keys. Materialize IDs before updating the destination index.
    if let Some(dirty_edges) = preloaded_dirty_edges {
        for e in dirty_edges {
            let swift_base = is_swift_base(&e.src_rel_path, &e.edge_kind);
            let resolve_kind = if swift_base { "extends" } else { &e.edge_kind };
            let (sym, is_suppressed) = index.resolve_and_check_suppress(
                tx,
                &e.src_rel_path,
                &e.src_symbol_id,
                resolve_kind,
                &e.edge_kind,
                &e.dst_name,
                &e.dst_qualifier,
                &e.dst_scope_rel,
            )?;
            if is_suppressed {
                suppressed.push(e.id);
                continue;
            }
            if e.edge_kind == "calls"
                && e.dst_scope_rel == "@macro"
                && e.dst_qualifier.is_empty()
                && sym.is_none() != e.dst_name.ends_with('!')
            {
                let spelling = if sym.is_none() {
                    format!("{}!", e.dst_name)
                } else {
                    e.dst_name.trim_end_matches('!').to_owned()
                };
                spellings.push((e.id, spelling));
            }
            if swift_base && let Some(ref base) = sym {
                let actual = if base.kind == "interface" {
                    "implements"
                } else {
                    "extends"
                };
                if actual != e.edge_kind {
                    kinds.push((e.id, actual));
                }
            }
            let (id, path) = match sym {
                Some(t) => (Some(t.id), Some(t.file)),
                None => (None, None),
            };
            if id != e.dst_symbol_id || path != e.dst_rel_path {
                bindings_to_write.push((e.id, id, path));
            }
        }
    } else {
        let select =
            "SELECT id,src_rel_path,edge_kind,dst_name,dst_qualifier,dst_scope_rel,dst_symbol_id,src_symbol_id,dst_rel_path FROM cg_edges
                WHERE worktree_id=?1 AND edge_kind<>'imports'";
        let probes = incremental_probes("id", !descendant_quals.is_empty(), !modules.is_empty());
        let incremental = format!("{select} AND id IN ({probes})");
        let local_sql = format!("{select} AND src_rel_path IN (SELECT value FROM json_each(?2))");
        let mut stmt = tx
            .prepare(if full {
                select
            } else if local {
                &local_sql
            } else {
                &incremental
            })
            .map_err(sqlite_err)?;
        let mut rows = if full {
            stmt.query([wt])
        } else if local {
            stmt.query(params![wt, json!(dirty).to_string()])
        } else {
            let args = params![
                wt,
                json!(affected).to_string(),
                json!(dirty).to_string(),
                json!(changed_names).to_string(),
                json!(descendant_quals).to_string(),
                json!(modules).to_string()
            ];
            let n = stmt.parameter_count();
            stmt.query(&args[..n])
        }
        .map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let text = |i| text_field(r, i);
            // Swift lists a possible superclass and protocol conformances in
            // the same syntactic position. A peer file can disambiguate them.
            let src = text(1)?;
            let kind = text(2)?;
            let swift_base = is_swift_base(src, kind);
            let sym = index.resolve(
                src,
                text(7)?,
                if swift_base { "extends" } else { kind },
                text(3)?,
                text(4)?,
                text(5)?,
            );
            let src_id = text(7)?;
            if index.suppress_edge(src, src_id, kind, text(3)?, text(4)?, sym) {
                suppressed.push(r.get(0).map_err(sqlite_err)?);
                continue;
            }
            // Unresolved bare macro calls must not participate in lexical
            // function lookup. Keep the invocation suffix until a binding exists.
            if kind == "calls" && text(5)? == "@macro" && text(4)?.is_empty() {
                let name = text(3)?;
                if sym.is_none() != name.ends_with('!') {
                    let spelling = if sym.is_none() {
                        format!("{name}!")
                    } else {
                        name.trim_end_matches('!').to_owned()
                    };
                    spellings.push((r.get(0).map_err(sqlite_err)?, spelling));
                }
            }
            if swift_base && let Some(base) = sym {
                let actual = if base.kind == "interface" {
                    "implements"
                } else {
                    "extends"
                };
                if actual != kind {
                    kinds.push((r.get(0).map_err(sqlite_err)?, actual));
                }
            }
            let id = sym.map(|s| s.id.as_str());
            let path = sym.map(|s| s.file.as_str());
            let old = |i| {
                r.get_ref(i)
                    .map_err(sqlite_err)?
                    .as_str_or_null()
                    .map_err(|e| T3Error::Sqlite(e.to_string()))
            };
            if id != old(6)? || path != old(8)? {
                bindings_to_write.push((
                    r.get::<_, i64>(0).map_err(sqlite_err)?,
                    id.map(str::to_owned),
                    path.map(str::to_owned),
                ));
            }
        }
        drop(rows);
    }
    apply_batches(
        tx,
        "DELETE FROM cg_edges WHERE id IN (SELECT value FROM json_each(?1))",
        &suppressed,
    )?;
    apply_batches(
        tx,
        "UPDATE cg_edges SET dst_name=j.value->>1 FROM json_each(?1) j WHERE cg_edges.id=j.value->>0",
        &spellings,
    )?;
    apply_batches(tx,"UPDATE cg_edges SET edge_kind=j.value->>1 FROM json_each(?1) j
        WHERE cg_edges.id=j.value->>0 AND EXISTS (SELECT 1 FROM cg_symbols WHERE id=cg_edges.src_symbol_id AND kind<>'interface')",&kinds)?;
    apply_batches(
        tx,
        "UPDATE cg_edges SET dst_symbol_id=j.value->>1,dst_rel_path=j.value->>2
        FROM json_each(?1) j WHERE cg_edges.id=j.value->>0",
        &bindings_to_write,
    )?;
    if !sources.is_empty() {
        let missing=tx.prepare("SELECT value FROM json_each(?2) WHERE NOT EXISTS(SELECT 1 FROM cg_edges WHERE worktree_id=?1 AND src_rel_path=value) AND NOT EXISTS(SELECT 1 FROM cg_files WHERE worktree_id=?1 AND rel_path=value)").map_err(sqlite_err)?
            .query_map(params![wt,json!(sources).to_string()],|r|r.get::<_,String>(0)).map_err(sqlite_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(sqlite_err)?;
        if !missing.is_empty() {
            for path in missing {
                materialize_empty_overlay_file(tx, wt, &path, guard)?;
            }
            index = Index::load(tx, wt, manifest, None)?;
            *aliases = InheritedRebindings::load(tx, wt)?;
        }
    }
    if !local {
        rebuild_module_deps(tx, wt, &index, dirty, &affected, full)?;
    }
    Ok(pruned)
}
fn apply_batches<T: serde::Serialize>(tx: &Connection, sql: &str, rows: &[T]) -> T3Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare_cached(sql).map_err(sqlite_err)?;
    for chunk in rows.chunks(1024) {
        let batch = serde_json::to_string(chunk).map_err(|e| T3Error::Other(e.to_string()))?;
        stmt.execute([batch]).map_err(sqlite_err)?;
    }
    Ok(())
}

fn rebuild_module_deps(
    tx: &Connection,
    wt: &str,
    index: &Index,
    dirty: &HashSet<String>,
    affected: &HashSet<String>,
    full: bool,
) -> T3Result<()> {
    if !full && index.imports.is_empty() {
        // Last import may have disappeared. Avoid a module-by-module rebuild.
        tx.execute("DELETE FROM cg_module_deps WHERE worktree_id=?1", [wt])
            .map_err(sqlite_err)?;
        return Ok(());
    }
    let mut modules: HashSet<_> = affected.iter().map(|p| module_bucket_for_path(p)).collect();
    if !full && !dirty.is_empty() {
        let dirty_modules: HashSet<_> = dirty.iter().map(|p| module_bucket_for_path(p)).collect();
        let mut rev = tx
            .prepare_cached(
                "SELECT DISTINCT src_module FROM cg_module_deps \
                 WHERE worktree_id=?1 AND dst_module IN (SELECT value FROM json_each(?2))",
            )
            .map_err(sqlite_err)?;
        for row in rev
            .query_map(params![wt, json!(dirty_modules).to_string()], |r| {
                r.get::<_, String>(0)
            })
            .map_err(sqlite_err)?
        {
            modules.insert(row.map_err(sqlite_err)?);
        }
    }
    if full {
        tx.execute("DELETE FROM cg_module_deps WHERE worktree_id=?1", [wt])
            .map_err(sqlite_err)?;
    } else {
        let mut del = tx
            .prepare_cached("DELETE FROM cg_module_deps WHERE worktree_id=?1 AND src_module=?2")
            .map_err(sqlite_err)?;
        for m in &modules {
            del.execute(params![wt, m]).map_err(sqlite_err)?;
        }
    }
    let mut counts = HashMap::new();
    for (src, bindings) in &index.imports {
        let from = module_bucket_for_path(src);
        if (!full && !modules.contains(&from)) || is_test_rel_path(src) {
            continue;
        }
        for b in bindings {
            let targets: HashSet<_> = b
                .files
                .iter()
                .filter(|p| !is_test_rel_path(p))
                .map(|p| module_bucket_for_path(p))
                .collect();
            for to in targets {
                if from != to {
                    *counts.entry((from.clone(), to)).or_insert(0i64) += 1;
                }
            }
        }
    }
    let mut ins = tx
        .prepare_cached(
            "INSERT INTO cg_module_deps(worktree_id,src_module,dst_module,edge_count)
         VALUES (?1,?2,?3,?4)",
        )
        .map_err(sqlite_err)?;
    for ((from, to), count) in counts {
        ins.execute(params![wt, from, to, count])
            .map_err(sqlite_err)?;
    }
    Ok(())
}

mod cold;
pub(super) use cold::{PendingFile, insert_cold};

#[cfg(test)]
mod l2a_diff_tests {
    use super::*;
    use rusqlite::OpenFlags;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;
    use t3_core::VerifiedProjectIdentity as Identity;

    type EdgeTuple = (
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

    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "l2a-unit-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir temp");
        dir
    }

    fn write(root: &Path, rel: &str, content: &str) {
        let p = root.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::write(p, content).expect("write fixture");
    }

    fn dump_edges(conn: &Connection) -> Vec<EdgeTuple> {
        let mut stmt = conn
            .prepare(
                "SELECT src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,edge_kind,line,dst_symbol_id,dst_rel_path,confidence \
                 FROM cg_edges ORDER BY worktree_id,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,edge_kind,line",
            )
            .expect("prepare dump");
        stmt.query_map([], |r| {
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
        })
        .expect("query dump")
        .map(|r| r.expect("row"))
        .collect()
    }

    fn run_both_modes(db_path: &Path, repo: &Path, wt: &str, dirty: &HashSet<String>, label: &str) {
        let dir = db_path.parent().expect("parent");
        let eager_db = dir.join(format!("{label}-eager.db"));
        let lazy_db = dir.join(format!("{label}-lazy.db"));
        fs::copy(db_path, &eager_db).expect("copy eager");
        fs::copy(db_path, &lazy_db).expect("copy lazy");

        let guard = SafePathGuard::open_existing_dir_no_follow(repo).expect("guard");
        let manifest = ManifestIndex::load(repo);

        let run = |path: &Path, mode: LoadMode| -> (Vec<EdgeTuple>, std::time::Duration) {
            let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                .expect("open rw");
            // Scramble dst bindings on dirty rows so resolve_edges must re-derive them!
            let dirty_json = json!(dirty).to_string();
            conn.execute(
                "UPDATE cg_edges SET dst_symbol_id=NULL, dst_rel_path=NULL \
                 WHERE worktree_id=?1 AND src_rel_path IN (SELECT value FROM json_each(?2))",
                params![wt, dirty_json],
            )
            .expect("clear dirty bindings");
            let mut aliases = InheritedRebindings::load(&conn, wt).expect("load aliases");
            let reused = HashSet::new();
            let removed = HashSet::new();
            let t0 = Instant::now();
            resolve_edges_with_mode(
                &conn,
                (&manifest, &guard, &mut aliases),
                wt,
                (dirty, &reused),
                &removed,
                false,
                true,
                mode,
            )
            .expect("resolve");
            let dt = t0.elapsed();
            (dump_edges(&conn), dt)
        };

        let (eager_edges, t_eager) = run(&eager_db, LoadMode::ForceEager);
        let (lazy_edges, t_lazy) = run(&lazy_db, LoadMode::ForceLazy);
        assert_eq!(
            eager_edges.len(),
            lazy_edges.len(),
            "[{label}] edge count mismatch"
        );
        for (i, (e, l)) in eager_edges.iter().zip(lazy_edges.iter()).enumerate() {
            assert_eq!(e, l, "[{label}] edge mismatch at idx {i}");
        }
        eprintln!(
            "[{label}] PASS edges={} eager={:.2}ms lazy={:.2}ms",
            eager_edges.len(),
            t_eager.as_secs_f64() * 1000.0,
            t_lazy.as_secs_f64() * 1000.0
        );
    }

    #[test]
    fn force_eager_vs_force_lazy_exact_equivalence_and_speed() {
        let base = temp_dir("exact");
        let repo = base.join("repo");
        let hub = base.join("hub");
        fs::create_dir_all(&repo).expect("mkdir repo");

        // Rust: mod:*, pub use, type_alias, enum variant, macro_export
        write(
            &repo,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\"]\n",
        );
        write(
            &repo,
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\n",
        );
        write(
            &repo,
            "crates/a/src/lib.rs",
            "pub mod inner;\n#[path = \"alt_mod.rs\"]\npub mod alt;\npub use inner::Target as Renamed;\npub type TargetAlias = inner::Target;\n#[macro_export]\nmacro_rules! ping_mac { () => { 1 }; }\n",
        );
        write(
            &repo,
            "crates/a/src/inner.rs",
            "pub struct Target;\nimpl Target { pub fn fire(&self) {} }\npub enum Ev { Go(Target) }\n",
        );
        write(&repo, "crates/a/src/alt_mod.rs", "pub fn alt_fn() {}\n");
        write(
            &repo,
            "crates/a/src/consumer.rs",
            "use crate::{Renamed, TargetAlias, alt::alt_fn, ping_mac};\nuse crate::inner::*;\npub fn run(x: TargetAlias, r: Renamed) { x.fire(); r.fire(); alt_fn(); ping_mac!(); let _ = Ev::Go(x); }\n",
        );

        // TS / TSX / JS: default export, re-export chain, namespace wildcard, inheritance
        write(
            &repo,
            "web/leaf.ts",
            "export class Base { greet() {} }\nexport function helper() {}\nexport default function defFn() {}\n",
        );
        write(
            &repo,
            "web/mid.ts",
            "export { Base as MidBase, helper as h } from './leaf';\nexport * from './leaf';\nexport { default } from './leaf';\n",
        );
        write(
            &repo,
            "web/app.tsx",
            "import defFn, * as ns from './mid';\nimport { MidBase, h } from './mid';\nclass Child extends MidBase { run() { this.greet(); } }\nexport function App() { defFn(); h(); ns.helper(); const c = new Child(); c.greet(); return <div/>; }\n",
        );
        write(
            &repo,
            "web/plain.js",
            "import defFn from './mid';\nexport function j() { defFn(); }\n",
        );

        // Python: alias import + inheritance
        write(
            &repo,
            "py/base.py",
            "class PyBase:\n    def ping(self):\n        pass\n",
        );
        write(
            &repo,
            "py/sub.py",
            "from base import PyBase as B\nclass PyChild(B):\n    def call(self):\n        self.ping()\n",
        );

        // Go: package import
        write(
            &repo,
            "go/pkg/util.go",
            "package pkg\ntype Box struct{}\nfunc (b Box) Run() {}\nfunc Helper() {}\n",
        );
        write(
            &repo,
            "go/app/main.go",
            "package app\nimport \"go/pkg\"\nfunc Main() { pkg.Helper(); var b pkg.Box; b.Run() }\n",
        );

        // Java + Kotlin
        write(
            &repo,
            "jvm/com/ex/Base.java",
            "package com.ex;\npublic class Base { public void baseMethod() {} }\n",
        );
        write(
            &repo,
            "jvm/com/ex/Child.java",
            "package com.ex;\nimport com.ex.*;\npublic class Child extends Base { public void go() { this.baseMethod(); } }\n",
        );
        write(
            &repo,
            "jvm/com/ex/K.kt",
            "package com.ex\nclass K : Base() { fun run() { baseMethod() } }\n",
        );

        // C / C++ / ObjC
        write(
            &repo,
            "native/foo.hpp",
            "namespace ns { struct Cls { void work(); }; }\n",
        );
        write(
            &repo,
            "native/foo.cpp",
            "#include \"foo.hpp\"\nnamespace ns { void Cls::work() {} }\n",
        );
        write(
            &repo,
            "native/main.cpp",
            "#include \"foo.hpp\"\nnamespace ns { void caller(Cls c) { c.work(); } }\n",
        );
        write(&repo, "native/c_hdr.h", "int c_add(int a, int b);\n");
        write(
            &repo,
            "native/c_src.c",
            "#include \"c_hdr.h\"\nint c_add(int a, int b) { return a + b; }\nint c_main() { return c_add(1, 2); }\n",
        );
        write(
            &repo,
            "native/Base.h",
            "@interface ObjBase : NSObject\n- (void)say;\n@end\n@interface ObjChild : ObjBase\n@end\n",
        );
        write(
            &repo,
            "native/Child.m",
            "#import \"Base.h\"\n@implementation ObjBase\n- (void)say {}\n@end\n@implementation ObjChild\n- (void)run { [self say]; }\n@end\n",
        );

        // Swift, Shell, PowerShell, Zig, SQL
        write(
            &repo,
            "swift/Proto.swift",
            "protocol Speak { func hi() }\nclass SwBase { func yo() {} }\n",
        );
        write(
            &repo,
            "swift/Sub.swift",
            "class SwSub: SwBase, Speak { func hi() { self.yo() } }\n",
        );
        write(&repo, "sh/lib.sh", "sh_helper() { echo ok; }\n");
        write(&repo, "sh/run.sh", "source ./lib.sh\nsh_helper\n");
        write(&repo, "ps/Util.psm1", "function Invoke-Util { }\n");
        write(
            &repo,
            "ps/Run.ps1",
            "Import-Module ./Util.psm1\nInvoke-Util\n",
        );
        write(
            &repo,
            "zig/util.zig",
            "pub fn zadd(a: i32, b: i32) i32 { return a + b; }\n",
        );
        write(
            &repo,
            "zig/main.zig",
            "const util = @import(\"util.zig\");\npub fn zrun() i32 { return util.zadd(1, 2); }\n",
        );
        write(
            &repo,
            "db/schema.sql",
            "CREATE TABLE users (id INT PRIMARY KEY);\nCREATE VIEW active_users AS SELECT id FROM users;\n",
        );
        write(
            &repo,
            "db/query.sql",
            "SELECT id FROM users;\nSELECT id FROM active_users;\n",
        );

        // Add bulk noise files to exercise lazy pruning & measure speedup (200 files * ~15 symbols = ~3K symbols)
        for i in 0..200 {
            let mut body = String::new();
            for j in 0..15 {
                body.push_str(&format!(
                    "pub fn filler_{i}_{j}(x: i32) -> i32 {{ x + {j} }}\n"
                ));
            }
            write(&repo, &format!("crates/a/src/filler_{i}.rs"), &body);
        }

        let id = Identity::bind(&repo).expect("bind");
        let (graph, _) = RustGraph::open_or_sync(&hub, &id).expect("sync");
        let db_path = graph.db_path().to_path_buf();
        drop(graph);

        for (label, files) in [
            ("rust_consumer", vec!["crates/a/src/consumer.rs"]),
            ("ts_app", vec!["web/app.tsx"]),
            ("js_plain", vec!["web/plain.js"]),
            ("py_sub", vec!["py/sub.py"]),
            ("go_main", vec!["go/app/main.go"]),
            ("java_child", vec!["jvm/com/ex/Child.java"]),
            ("kt_k", vec!["jvm/com/ex/K.kt"]),
            ("cpp_main", vec!["native/main.cpp"]),
            ("c_src", vec!["native/c_src.c"]),
            ("objc_child", vec!["native/Child.m"]),
            ("swift_sub", vec!["swift/Sub.swift"]),
            ("sh_run", vec!["sh/run.sh"]),
            ("ps_run", vec!["ps/Run.ps1"]),
            ("zig_main", vec!["zig/main.zig"]),
            ("sql_query", vec!["db/query.sql"]),
            (
                "multi_batch_15",
                vec![
                    "crates/a/src/consumer.rs",
                    "web/app.tsx",
                    "web/plain.js",
                    "py/sub.py",
                    "go/app/main.go",
                    "jvm/com/ex/Child.java",
                    "jvm/com/ex/K.kt",
                    "native/main.cpp",
                    "native/c_src.c",
                    "native/Child.m",
                    "swift/Sub.swift",
                    "sh/run.sh",
                    "ps/Run.ps1",
                    "zig/main.zig",
                    "db/query.sql",
                ],
            ),
        ] {
            let dirty: HashSet<String> = files.into_iter().map(str::to_owned).collect();
            run_both_modes(&db_path, &repo, "", &dirty, label);
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn force_eager_vs_force_lazy_high_risk_overlay_shares_and_eqp() {
        use std::process::Command;

        let base = temp_dir("highrisk");
        let repo = base.join("repo");
        let wt1 = base.join("wt1");
        let wt2 = base.join("wt2");
        let hub = base.join("hub");
        fs::create_dir_all(&repo).expect("mkdir repo");

        // Rust: multi-hop re-export, alias chain, enum variant, field_method, macro_export, super::*, builtin shadow
        write(
            &repo,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/m\"]\n",
        );
        write(
            &repo,
            "crates/m/Cargo.toml",
            "[package]\nname = \"m\"\nversion = \"0.1.0\"\n",
        );
        write(
            &repo,
            "crates/m/src/lib.rs",
            "pub mod a;\npub mod b;\npub use b::reexp;\n#[macro_export]\nmacro_rules! shared_mac { () => { 42 }; }\n",
        );
        write(
            &repo,
            "crates/m/src/a.rs",
            "pub struct Inner;\nimpl Inner { pub fn ping(&self) {} }\npub type Alias1 = Inner;\npub type Alias2 = Alias1;\npub struct Holder { pub inner: Inner }\npub enum Choice { Wrap(Inner) }\npub struct Option;\npub fn make_inner() -> Inner { Inner }\npub fn a_fn() {}\n",
        );
        write(
            &repo,
            "crates/m/src/b.rs",
            "pub use super::a::{Alias2 as PublicAlias, Holder, Choice, make_inner, a_fn};\npub mod reexp { pub use crate::a::*; }\n",
        );
        write(
            &repo,
            "crates/m/src/use_all.rs",
            "use super::*;\nuse crate::b::reexp::*;\nuse crate::shared_mac;\npub fn drive(h: Holder, x: PublicAlias, o: Option) { h.inner.ping(); x.ping(); make_inner().ping(); a_fn(); shared_mac!(); let _ = Choice::Wrap(x); let _ = o; }\n",
        );

        // TS: multi-level inheritance + default re-export chain + Promise builtin
        write(
            &repo,
            "ts/grand.ts",
            "export class Grand { root() {} }\nexport default class DefCls { greet() {} }\n",
        );
        write(
            &repo,
            "ts/mid.ts",
            "import { Grand } from './grand';\nexport class Mid extends Grand { middle() {} }\nexport { default } from './grand';\n",
        );
        write(
            &repo,
            "ts/leaf.ts",
            "import DefCls, { Mid } from './mid';\nexport class Leaf extends Mid { run() { this.root(); this.middle(); const d = new DefCls(); d.greet(); return Promise.resolve(1); } }\n",
        );

        // C++: header disambiguation across peer .cpp files + nested ns::Class::method
        write(
            &repo,
            "cc/api.hpp",
            "namespace outer { namespace inner { struct Svc { void exec(); }; } }\n",
        );
        write(
            &repo,
            "cc/api_impl.cpp",
            "#include \"api.hpp\"\nnamespace outer { namespace inner { void Svc::exec() {} } }\n",
        );
        write(
            &repo,
            "cc/other.cpp",
            "namespace alt { struct Svc { void exec() {} }; }\n",
        );
        write(
            &repo,
            "cc/caller.cpp",
            "#include \"api.hpp\"\nnamespace outer { namespace inner { void go(Svc s) { s.exec(); } } }\n",
        );

        // ObjC: @interface in .h + @implementation in .m
        write(
            &repo,
            "objc/Base.h",
            "@interface OBase : NSObject\n- (void)baseOp;\n@end\n@interface OChild : OBase\n@end\n",
        );
        write(
            &repo,
            "objc/Impl.m",
            "#import \"Base.h\"\n@implementation OBase\n- (void)baseOp {}\n@end\n@implementation OChild\n- (void)run { [self baseOp]; }\n@end\n",
        );

        // SQL + RPC contracts
        write(
            &repo,
            "sql/schema.sql",
            "CREATE TABLE items (id INT PRIMARY KEY);\nCREATE VIEW active_items AS SELECT id FROM items;\n",
        );
        write(
            &repo,
            "sql/app.sql",
            "SELECT id FROM items;\nSELECT id FROM active_items;\n",
        );
        write(
            &repo,
            "ts/srv.ts",
            "app.post('/api/items', function createItem() { return 1; });\n",
        );
        write(
            &repo,
            "ts/cli.ts",
            "export function callCreate() { return fetch('/api/items', { method: 'POST' }); }\n",
        );

        // Commit base and create two linked worktrees to trigger cg_wt_shares
        for args in [
            vec!["init", "-q"],
            vec!["add", "-A"],
            vec![
                "-c",
                "user.name=l2a",
                "-c",
                "user.email=l2a@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "init",
            ],
        ] {
            assert!(
                Command::new("git")
                    .current_dir(&repo)
                    .args(args)
                    .status()
                    .expect("git")
                    .success()
            );
        }
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args([
                    "worktree",
                    "add",
                    "--detach",
                    "-q",
                    wt1.to_str().expect("wt1")
                ])
                .status()
                .expect("wt1")
                .success()
        );
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args([
                    "worktree",
                    "add",
                    "--detach",
                    "-q",
                    wt2.to_str().expect("wt2")
                ])
                .status()
                .expect("wt2")
                .success()
        );

        let (g_base, _) =
            RustGraph::open_or_sync(&hub, &Identity::bind(&repo).expect("id")).expect("sync base");
        let db_path = g_base.db_path().to_path_buf();
        drop(g_base);

        // Identical edit in wt1 and wt2 triggers cg_wt_shares in v3!
        let shared_edit = "\npub fn shared_extra() {}\n";
        for wt in [&wt1, &wt2] {
            let orig = fs::read_to_string(wt.join("crates/m/src/a.rs")).expect("read");
            fs::write(wt.join("crates/m/src/a.rs"), format!("{orig}{shared_edit}")).expect("write");
            // Also tombstone a file in wt2? Keep wt2 clean except shared edit + local edit
        }
        let wt2_orig = fs::read_to_string(wt2.join("ts/leaf.ts")).expect("read leaf");
        fs::write(wt2.join("ts/leaf.ts"), format!("{wt2_orig}\n// edit\n")).expect("write leaf");
        fs::remove_file(wt2.join("cc/other.cpp")).expect("remove");

        let _ =
            RustGraph::open_or_sync(&hub, &Identity::bind(&wt1).expect("id")).expect("sync wt1");
        let _ =
            RustGraph::open_or_sync(&hub, &Identity::bind(&wt2).expect("id")).expect("sync wt2");

        let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open ro");
        let share_count: i64 = conn
            .query_row("SELECT count(*) FROM cg_wt_shares", [], |r| r.get(0))
            .expect("shares");
        let contract_count: i64 = conn
            .query_row("SELECT count(*) FROM cg_contract_sites", [], |r| r.get(0))
            .expect("contracts");
        let wt2_id: String = conn
            .query_row(
                "SELECT DISTINCT worktree_id FROM cg_wt_shares LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or_default();
        assert!(contract_count > 0, "expected cg_contract_sites rows");
        assert!(
            share_count > 0 && !wt2_id.is_empty(),
            "expected cg_wt_shares rows, got {share_count}"
        );

        // Verify EXPLAIN QUERY PLAN uses indexes for lazy symbol/cpp/import/parent lookups.
        let eqp_name: Vec<String> = conn
            .prepare(&format!(
                "EXPLAIN QUERY PLAN SELECT {SYMBOL_SELECT_COLS} FROM json_each(?2) j \
                 CROSS JOIN cg_symbols ON cg_symbols.name=j.value \
                 LEFT JOIN cg_type_facts t ON t.symbol_id=cg_symbols.id \
                 WHERE cg_symbols.worktree_id=?1"
            ))
            .expect("prepare eqp")
            .query_map(params!["", "[\"foo\"]"], |r| r.get::<_, String>(3))
            .expect("query eqp")
            .map(|r| r.expect("row"))
            .collect();
        eprintln!("[EQP name lookup] {eqp_name:?}");
        assert!(
            eqp_name.iter().any(|d| d.contains("idx_cg_symbols_name")),
            "expected idx_cg_symbols_name in EQP: {eqp_name:?}"
        );
        let eqp_imp: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT cg_edges.id FROM json_each(?2) j \
                 CROSS JOIN cg_edges ON cg_edges.worktree_id=?1 AND cg_edges.src_rel_path=j.value \
                 WHERE +cg_edges.edge_kind='imports'",
            )
            .expect("prepare eqp imp")
            .query_map(params!["", "[\"a.rs\"]"], |r| r.get::<_, String>(3))
            .expect("query eqp imp")
            .map(|r| r.expect("row"))
            .collect();
        eprintln!("[EQP import lookup] {eqp_imp:?}");
        assert!(
            eqp_imp.iter().any(|d| d.contains("idx_cg_edges_wt_file")),
            "expected idx_cg_edges_wt_file in EQP: {eqp_imp:?}"
        );
        let eqp_par: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT cg_edges.src_symbol_id FROM json_each(?2) j \
                 CROSS JOIN cg_edges ON cg_edges.worktree_id=?1 AND cg_edges.src_symbol_id=j.value \
                 WHERE +cg_edges.edge_kind IN ('extends','implements')",
            )
            .expect("prepare eqp par")
            .query_map(params!["", "[\"s1\"]"], |r| r.get::<_, String>(3))
            .expect("query eqp par")
            .map(|r| r.expect("row"))
            .collect();
        eprintln!("[EQP parent lookup] {eqp_par:?}");
        assert!(
            eqp_par.iter().any(|d| d.contains("idx_cg_edges_wt_src")),
            "expected idx_cg_edges_wt_src in EQP: {eqp_par:?}"
        );
        drop(conn);

        // Diff ForceEager vs ForceLazy on base AND on wt with cg_wt_shares!
        for (label, root, wt, files) in [
            (
                "base_rust_all",
                repo.as_path(),
                "",
                vec!["crates/m/src/use_all.rs"],
            ),
            ("base_ts_leaf", repo.as_path(), "", vec!["ts/leaf.ts"]),
            ("base_cc_caller", repo.as_path(), "", vec!["cc/caller.cpp"]),
            ("base_objc_impl", repo.as_path(), "", vec!["objc/Impl.m"]),
            ("base_sql_app", repo.as_path(), "", vec!["sql/app.sql"]),
            ("base_rpc_cli", repo.as_path(), "", vec!["ts/cli.ts"]),
            (
                "wt_shares_rust",
                wt2.as_path(),
                wt2_id.as_str(),
                vec!["crates/m/src/use_all.rs"],
            ),
            (
                "wt_shares_ts",
                wt2.as_path(),
                wt2_id.as_str(),
                vec!["ts/leaf.ts"],
            ),
            (
                "wt_shares_cc",
                wt2.as_path(),
                wt2_id.as_str(),
                vec!["cc/caller.cpp"],
            ),
            (
                "wt_shares_objc",
                wt2.as_path(),
                wt2_id.as_str(),
                vec!["objc/Impl.m"],
            ),
            (
                "wt_shares_sql",
                wt2.as_path(),
                wt2_id.as_str(),
                vec!["sql/app.sql"],
            ),
            (
                "wt_shares_rpc",
                wt2.as_path(),
                wt2_id.as_str(),
                vec!["ts/cli.ts"],
            ),
        ] {
            let dirty: HashSet<String> = files.into_iter().map(str::to_owned).collect();
            run_both_modes(&db_path, root, wt, &dirty, label);
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    #[ignore = "25K-symbol benchmark; run manually with --ignored --nocapture"]
    fn bench_25k_symbols_eager_vs_lazy() {
        let base = temp_dir("bench25k");
        let repo = base.join("repo");
        let hub = base.join("hub");
        fs::create_dir_all(&repo).expect("mkdir repo");
        write(
            &repo,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/big\"]\n",
        );
        write(
            &repo,
            "crates/big/Cargo.toml",
            "[package]\nname = \"big\"\nversion = \"0.1.0\"\n",
        );
        write(
            &repo,
            "crates/big/src/lib.rs",
            "pub fn root_helper() -> i32 { 7 }\n",
        );
        // 1000 files * 26 symbols = 26,000+ symbols
        for i in 0..1000 {
            let mut body = String::new();
            for j in 0..26 {
                body.push_str(&format!("pub fn f_{i}_{j}(x: i32) -> i32 {{ x + {j} }}\n"));
            }
            write(&repo, &format!("crates/big/src/m_{i}.rs"), &body);
        }
        // Plus a TS file & a Python file
        write(
            &repo,
            "web/helper.ts",
            "export function tsHelp() { return 1; }\nexport default function tsDef() {}\n",
        );
        write(
            &repo,
            "web/main.ts",
            "import tsDef, { tsHelp } from './helper';\nexport function run() { tsHelp(); tsDef(); }\n",
        );
        write(&repo, "py/util.py", "def py_help():\n    return 1\n");
        write(
            &repo,
            "py/main.py",
            "from util import py_help\ndef run():\n    return py_help()\n",
        );

        let (g, _) =
            RustGraph::open_or_sync(&hub, &Identity::bind(&repo).expect("id")).expect("sync");
        let db_path = g.db_path().to_path_buf();
        drop(g);

        let sym_count: i64 =
            Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("open")
                .query_row("SELECT count(*) FROM cg_symbols", [], |r| r.get(0))
                .expect("count");
        eprintln!("[bench25k] total cg_symbols={sym_count}");

        let _guard = SafePathGuard::open_existing_dir_no_follow(&repo).expect("guard");
        let manifest = ManifestIndex::load(&repo);
        for (label, file) in [
            ("bench_py_main", "py/main.py"),
            ("bench_ts_main", "web/main.ts"),
            ("bench_rs_m0", "crates/big/src/m_0.rs"),
        ] {
            let dirty: HashSet<String> = [file.to_owned()].into_iter().collect();
            let measure = |mode: LoadMode| -> f64 {
                let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .expect("open ro");
                let t0 = Instant::now();
                let (mut idx, _) =
                    Index::load_with_mode(&conn, "", &manifest, Some(&dirty), mode).expect("load");
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                let _ = idx.flush_misses(&conn);
                dt
            };
            // Warm OS page cache first
            let _ = measure(LoadMode::ForceEager);
            let e_ms = measure(LoadMode::ForceEager);
            let l_ms = measure(LoadMode::ForceLazy);
            eprintln!(
                "[{label}] index_load eager={e_ms:.2}ms lazy={l_ms:.2}ms speedup={:.1}x",
                e_ms / l_ms.max(0.01)
            );
        }
        let _ = fs::remove_dir_all(&base);
    }
}
