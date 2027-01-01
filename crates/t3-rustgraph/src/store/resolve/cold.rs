//! Resolve against the complete symbol table before publishing rows in extraction order.
use super::*;
use crate::extract::ExtractedEdge;

pub(crate) struct PendingFile {
    pub path: String,
    pub edges: Vec<ExtractedEdge>,
    pub sites: HashMap<usize, Vec<u32>>,
}

pub(crate) fn insert_cold(
    tx: &Connection,
    manifest: &ManifestIndex,
    files: &[PendingFile],
    pool: Option<&rayon::ThreadPool>,
) -> T3Result<()> {
    // Only imports and heritage participate in Index::load. Keep their original
    // positions as binding IDs, including gaps for ordinary calls.
    tx.execute_batch("CREATE TEMP TABLE cg_edges AS SELECT * FROM main.cg_edges LIMIT 0")
        .map_err(sqlite_err)?;
    let mut seed=tx.prepare("INSERT INTO temp.cg_edges(
             id,worktree_id,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,edge_kind)
             VALUES(?1,'',?2,?3,?4,?5,?6,?7)").map_err(sqlite_err)?;
    let mut edges = Vec::new();
    for file in files {
        for (pos, e) in file.edges.iter().enumerate() {
            edges.push((file.path.as_str(), e, file.sites.get(&pos)));
            let kind = e.edge_kind.as_str();
            if matches!(kind, "imports" | "extends" | "implements") {
                seed.execute(params![
                    i64::try_from(edges.len())
                        .map_err(|_| T3Error::Other("edge overflow".into()))?,
                    e.src_symbol_id,
                    file.path,
                    e.dst_name,
                    e.dst_qualifier,
                    e.dst_scope_rel,
                    kind
                ])
                .map_err(sqlite_err)?;
            }
        }
    }
    drop(seed);
    let index = Index::load(tx, "", manifest, None)?;
    tx.execute_batch("DROP TABLE temp.cg_edges")
        .map_err(sqlite_err)?;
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
    let targets: Vec<_> = if let Some(pool) = pool {
        pool.install(|| (0..edges.len()).into_par_iter().map(resolve).collect())
    } else {
        (0..edges.len()).map(resolve).collect()
    };
    let mut insert=tx.prepare("INSERT INTO cg_edges(
        worktree_id,src_symbol_id,src_rel_path,dst_name,dst_qualifier,dst_scope_rel,
        dst_symbol_id,dst_rel_path,edge_kind,line,confidence) VALUES('',?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)").map_err(sqlite_err)?;
    for ((src, e, sites), target) in edges.into_iter().zip(targets) {
        let Some((kind, (sym, path))) = target else {
            continue;
        };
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
            insert_sites(tx, tx.last_insert_rowid(), lines)?;
        }
    }
    rebuild_module_deps(tx, "", &index, &HashSet::new(), &HashSet::new(), true)
}
