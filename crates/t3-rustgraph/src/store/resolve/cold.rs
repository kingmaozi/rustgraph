//! Resolve against the complete symbol table before publishing rows in extraction order.
use super::*;
use crate::extract::ExtractedEdge;

pub(crate) struct PendingFile {
    pub path: String,
    symbols: Vec<Symbol>,
    pub edges: Vec<ExtractedEdge>,
    pub sites: HashMap<usize, Vec<u32>>,
}

impl PendingFile {
    pub(crate) fn new(
        path: String,
        edges: Vec<ExtractedEdge>,
        sites: HashMap<usize, Vec<u32>>,
    ) -> Self {
        Self {
            path,
            edges,
            sites,
            symbols: Vec::new(),
        }
    }
    pub(crate) fn add(&mut self, s: &crate::extract::ExtractedSymbol, fact: Option<&TypeFact>) {
        let sig = s.signature.as_str();
        let kind = s.kind.as_str();
        let prefix = |p: &str| {
            sig.get(..p.len())
                .is_some_and(|x| x.eq_ignore_ascii_case(p))
        };
        self.symbols.push(Symbol {
            id: s.id.clone(),
            file: self.path.clone(),
            name: s.name.clone(),
            qualified: s.qualified_name.clone(),
            kind: kind.into(),
            exported: s.is_exported,
            default: prefix("export default "),
            returns_self: sig.trim_end_matches(' ').ends_with(['s', 'S'])
                && sig
                    .replace(' ', "")
                    .to_ascii_lowercase()
                    .ends_with("):this"),
            declaration: s.visibility == "declaration",
            objc_impl: kind == "class" && prefix("@implementation "),
            macro_export: sig.starts_with("#[macro_export] macro_rules! "),
            result: fact.map(|f| (f.target.clone(), f.factory)),
        });
    }
}

pub(crate) fn insert_cold(
    tx: &Connection,
    manifest: &ManifestIndex,
    files: &mut [PendingFile],
    pool: Option<&rayon::ThreadPool>,
    now: i64,
) -> T3Result<()> {
    let mut index = Index {
        rust_crates: manifest.rust_crates().clone(),
        ..Index::default()
    };
    let mut edges = Vec::new();
    for file in files {
        index.files.insert(file.path.clone());
        for sym in file.symbols.drain(..) {
            index.add_symbol(sym);
        }
        for (pos, e) in file.edges.iter().enumerate() {
            edges.push((file.path.as_str(), e, file.sites.get(&pos)));
            if e.edge_kind.as_str() == "imports" {
                index.add_module(&file.path, &e.dst_scope_rel, &e.dst_qualifier);
            }
        }
    }
    index.prepare_files(tx, "", &VisibleScope::for_conn(tx, "")?)?;
    // Preserve physical edge positions as import IDs and the SQL heritage order.
    for (i, &(src, e, _)) in edges.iter().enumerate() {
        if e.edge_kind.as_str() == "imports" {
            index.add_import(
                manifest,
                src.into(),
                &e.dst_name,
                e.dst_scope_rel.clone(),
                Binding {
                    id: i64::try_from(i + 1).map_err(|_| T3Error::Other("edge overflow".into()))?,
                    local: e.dst_qualifier.clone(),
                    owned: true,
                    ..Binding::default()
                },
            );
        }
    }
    for kind in ["extends", "implements"] {
        for &(src, e, _) in &edges {
            if e.edge_kind.as_str() == kind {
                index.add_parent(src, kind, &e.src_symbol_id, &e.dst_name, &e.dst_qualifier);
            }
        }
    }
    index.copy_objc_parents();
    let mut bindings = HashMap::new();
    for (src, bs) in &index.imports {
        for b in bs {
            bindings.insert(b.id, index.import_target(src, b));
        }
    }
    let swift_types: HashSet<_> = index
        .symbols
        .values()
        .flatten()
        .filter(|s| s.file.ends_with(".swift") && s.kind != "interface")
        .map(|s| s.id.as_str())
        .collect();
    let resolve = |i: usize| {
        let (src, e, _) = edges[i];
        let mut kind = e.edge_kind.as_str();
        if kind == "imports" {
            let target = i64::try_from(i + 1)
                .ok()
                .and_then(|id| bindings.get(&id))
                .copied()
                .unwrap_or_default();
            return Some((kind, target));
        }
        let swift = is_swift_base(src, kind);
        let sym = index.resolve(
            src,
            &e.src_symbol_id,
            if swift { "extends" } else { kind },
            &e.dst_name,
            &e.dst_qualifier,
            &e.dst_scope_rel,
        );
        if index.suppress_edge(
            src,
            &e.src_symbol_id,
            kind,
            &e.dst_name,
            &e.dst_qualifier,
            sym,
        ) {
            return None;
        }
        if swift
            && let Some(base) = sym
            && swift_types.contains(e.src_symbol_id.as_str())
        {
            kind = if base.kind == "interface" {
                "implements"
            } else {
                "extends"
            };
        }
        Some((kind, (sym, sym.map(|s| s.file.as_str()))))
    };
    // Rebuilding the text index only reads the already inserted symbols.
    // Keep SQLite on the caller thread and overlap the in-memory resolution.
    let rebuild = || {
        tx.execute_batch("INSERT INTO cg_symbols_fts(cg_symbols_fts) VALUES('rebuild')")
            .map_err(sqlite_err)
    };
    let sorted_ids = || {
        let mut ids: Vec<_> = index
            .symbols
            .values()
            .flatten()
            .map(|s| s.id.as_str())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    };
    let (targets, ids) = if let Some(pool) = pool {
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                pool.install(|| {
                    rayon::join(
                        || {
                            (0..edges.len())
                                .into_par_iter()
                                .map(resolve)
                                .collect::<Vec<_>>()
                        },
                        sorted_ids,
                    )
                })
            });
            let status = rebuild();
            let result = worker
                .join()
                .map_err(|_| T3Error::Other("cold resolution worker failed".into()))?;
            status.map(|()| result)
        })?
    } else {
        rebuild()?;
        ((0..edges.len()).map(resolve).collect(), sorted_ids())
    };
    let mut graph = rank::ColdGraph {
        ids,
        edges: Vec::with_capacity(edges.len()),
    };
    let mut sites_stmt = tx
        .prepare("INSERT INTO cg_edge_sites(edge_id,lines) VALUES(?1,?2)")
        .map_err(sqlite_err)?;
    let mut insert=tx.prepare("INSERT INTO cg_edges(
        worktree_id,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,
        dst_symbol_id,dst_rel_path,edge_kind,line,confidence) VALUES('',?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)").map_err(sqlite_err)?;
    for ((src, e, sites), target) in edges.into_iter().zip(targets) {
        let Some((kind, (sym, path))) = target else {
            continue;
        };
        if let Some(dst) = sym {
            graph.edges.push((&e.src_symbol_id, &dst.id, kind));
        }
        let mut name = std::borrow::Cow::Borrowed(e.dst_name.as_str());
        if kind == "calls"
            && e.dst_scope_rel == "@macro"
            && e.dst_qualifier.is_empty()
            && sym.is_none() != name.ends_with('!')
        {
            name = if sym.is_none() {
                format!("{name}!").into()
            } else {
                e.dst_name.trim_end_matches('!').into()
            };
        }
        insert
            .execute(params![
                e.src_symbol_id,
                src,
                name,
                e.dst_qualifier,
                e.dst_scope_rel,
                sym.map(|s| &s.id),
                path,
                kind,
                e.line,
                e.confidence
            ])
            .map_err(sqlite_err)?;
        if let Some(lines) = sites {
            let encoded =
                serde_json::to_string(lines).map_err(|e| T3Error::Other(e.to_string()))?;
            sites_stmt
                .execute(params![tx.last_insert_rowid(), encoded])
                .map_err(sqlite_err)?;
        }
    }
    rank::compute_and_store_pagerank(
        tx,
        "",
        now,
        true,
        &InheritedRebindings::default(),
        Some(graph),
    )?;
    rebuild_module_deps(tx, "", &index, &HashSet::new(), &HashSet::new(), true)
}
