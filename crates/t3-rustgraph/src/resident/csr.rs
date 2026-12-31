//! Dense records and immutable posting lists. All IDs are private to one generation.
use crate::{
    RustGraph, SymbolHit,
    census::module_bucket_for_path,
    schema::sqlite_err,
    store::{
        IdentifierTokens, is_test_rel_path,
        scope::{InheritedRebindings, VisibleScope},
    },
};
use std::{collections::HashMap, hash::Hash, mem::size_of_val};
use t3_core::{T3Error, T3Result};

pub(super) const NONE: u32 = u32::MAX;
pub(super) const EXTERNAL: u16 = 256;
pub(super) const HIDDEN: u16 = 512;
pub(super) const REBOUND: u16 = 1024;
pub(super) const METHOD_SCOPE: u16 = 2048;
pub(super) const METHOD_GENERIC_SCOPE: u16 = 4096;
const KINDS: [&str; 10] = [
    "calls",
    "imports",
    "implements",
    "extends",
    "contains",
    "references",
    "type_ref",
    "route_handler",
    "rpc_dispatch",
    "sql_table",
];

#[derive(Default)]
struct Intern {
    map: HashMap<Box<str>, u32>,
    bytes: usize,
}
impl Intern {
    fn put(&mut self, s: &str) -> u32 {
        if let Some(id) = self.map.get(s) {
            return *id;
        }
        let id = self.map.len() as u32;
        self.map.insert(s.into(), id);
        self.bytes += s.len();
        id
    }
    fn finish(self) -> StringPool {
        let mut ordered: Vec<_> = self.map.into_iter().collect();
        // Restore global row order before assigning adjacency positions and tie breaks.
        ordered.sort_unstable_by_key(|p| p.1);
        let mut data = String::with_capacity(self.bytes);
        let mut offsets = vec![0];
        for (s, _) in ordered {
            data.push_str(&s);
            offsets.push(data.len() as u32);
        }
        StringPool {
            data: data.into_boxed_str(),
            offsets: offsets.into_boxed_slice(),
        }
    }
}
struct StringPool {
    data: Box<str>,
    offsets: Box<[u32]>,
}
impl StringPool {
    fn get(&self, id: u32) -> &str {
        let Some(&[start, end]) = self.offsets.get(id as usize..id as usize + 2) else {
            return "";
        };
        self.data
            .get(start as usize..end as usize)
            .unwrap_or_default()
    }
}

#[repr(C)]
pub(super) struct FileRecord {
    pub path_str: u32,
    pub lang_str: u32,
    module_str: u32,
    pub(super) line_count: u32,
    symbol_count: u32,
    pub flags: u32,
}
#[repr(C)]
pub(super) struct SymbolRecord {
    pub id_str: u32,
    pub file: u32,
    pub name_str: u32,
    pub qname_str: u32,
    pub kind_str: u32,
    pub sig_str: u32,
    vis_str: u32,
    pub line_start: u32,
    line_end: u32,
    line_span: u32,
    param_count: u32,
    caller_count: u32,
    callee_count: u32,
    rank_bits: u32,
    pub flags: u32,
}
#[repr(C)]
pub(super) struct EdgeRecord {
    pub src_node: u32,
    pub dst_node_or_none: u32,
    pub src_file: u32,
    pub dst_name_str: u32,
    pub dst_qname_str: u32,
    pub dst_rel_str: u32,
    pub dst_qual_str: u32,
    pub line: u32,
    pub kind_bits: u16,
    pub conf_x1000: u16,
}
const _: () = {
    assert!(size_of::<FileRecord>() == 24);
    assert!(size_of::<SymbolRecord>() == 60);
    assert!(size_of::<EdgeRecord>() == 36);
};
impl EdgeRecord {
    pub fn kind(&self) -> &'static str {
        KINDS
            .get((self.kind_bits & 255) as usize)
            .copied()
            .unwrap_or_default()
    }
}

type Index<K> = HashMap<K, Box<[u32]>>;
fn freeze<K: Eq + Hash>(lists: HashMap<K, Vec<u32>>) -> Index<K> {
    lists
        .into_iter()
        .map(|(k, v)| (k, v.into_boxed_slice()))
        .collect()
}
// Account for hashbrown's empty buckets and control group, not only occupied pairs.
pub(super) fn map_bytes<K, V>(map: &HashMap<K, V>) -> usize {
    if map.capacity() == 0 {
        return 0;
    }
    (map.capacity() + 1).next_power_of_two() * (size_of::<(K, V)>() + 1) + 32
}
fn index_bytes<K>(m: &Index<K>) -> usize {
    map_bytes(m) + m.values().map(|v| size_of_val(&**v)).sum::<usize>()
}
pub(super) fn lexemes(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|t| !t.is_empty())
}

mod evidence;
use evidence::{CoEntry, DeclFpEntry, SiteEntry};
pub(super) struct Csr {
    pub(super) fts_external: bool,
    decl_fps: Box<[DeclFpEntry]>,
    by_body_fp: Index<u32>,
    contract_sites: Box<[SiteEntry]>,
    contracts_by_key: Index<u32>,
    contracts_by_owner: Index<u32>,
    cochange: Box<[CoEntry]>,
    co_by_file: Index<u32>,
    file_shas: HashMap<u32, (u32, u32)>,
    complete: bool,
    has_decls: bool,
    pool: StringPool,
    pub files: Box<[FileRecord]>,
    pub symbols: Box<[SymbolRecord]>,
    pub edges: Box<[EdgeRecord]>,
    outgoing_offsets: Box<[u32]>,
    incoming_offsets: Box<[u32]>,
    incoming_edge_ids: Box<[u32]>,
    pub unresolved_by_dst_name: Index<u32>,
    pub by_destination: Index<u32>,
    pub heritage_children: Index<u32>,
    pub by_name_lower: Index<Box<str>>,
    pub by_qname_lower: Index<Box<str>>,
    pub by_token: Index<Box<str>>,
    pub by_file: Index<u32>,
    pub by_id: Box<[u32]>,
    pub hidden: Box<[u32]>,
    pub dictionary: Box<[u32]>,
    pub postings: Index<u32>,
    pub doc_lengths: Box<[u32]>,
    pub avg_length: f64,
    pub corpus_size: usize,
    pub extra_df: HashMap<(u32, usize), [u32; 3]>,
    pub reexport_files: std::collections::HashSet<u32>,
    pub reexport_edges: Vec<u32>,
    pub imports: HashMap<(u32, u32), u32>,
    pub anchors: HashMap<u32, u32>,
    pub tokens: bool,
}
impl Csr {
    pub fn text(&self, id: u32) -> &str {
        self.pool.get(id)
    }
    pub fn find(&self, s: &str) -> Option<u32> {
        self.dictionary
            .binary_search_by(|&id| self.text(id).cmp(s))
            .ok()
            .and_then(|i| self.dictionary.get(i).copied())
    }
    pub fn bytes(&self) -> usize {
        let mut n = self.pool.data.len()
            + size_of_val(&*self.pool.offsets)
            + size_of_val(&*self.files)
            + size_of_val(&*self.symbols)
            + size_of_val(&*self.edges)
            + size_of_val(&*self.decl_fps)
            + size_of_val(&*self.contract_sites)
            + size_of_val(&*self.cochange)
            + map_bytes(&self.file_shas);
        for v in [
            &self.outgoing_offsets,
            &self.incoming_offsets,
            &self.incoming_edge_ids,
            &self.dictionary,
            &self.doc_lengths,
            &self.by_id,
            &self.hidden,
        ] {
            n += size_of_val(&**v);
        }
        for m in [
            &self.by_body_fp,
            &self.contracts_by_key,
            &self.contracts_by_owner,
            &self.co_by_file,
            &self.unresolved_by_dst_name,
            &self.by_destination,
            &self.heritage_children,
            &self.by_file,
            &self.postings,
        ] {
            n += index_bytes(m);
        }
        for m in [&self.by_name_lower, &self.by_qname_lower, &self.by_token] {
            n += index_bytes(m) + m.keys().map(|s| s.len()).sum::<usize>();
        }
        n + self.reexport_edges.capacity() * size_of::<u32>()
            + if self.reexport_files.is_empty() {
                0
            } else {
                (self.reexport_files.capacity() + 1).next_power_of_two() * 5 + 32
            }
            + map_bytes(&self.extra_df)
            + map_bytes(&self.imports)
            + map_bytes(&self.anchors)
    }
    pub fn hit(&self, node: u32) -> Option<SymbolHit> {
        let s = self.symbols.get(node as usize)?;
        let f = self.files.get(s.file as usize)?;
        let string = |i| self.text(i).to_owned();
        Some(SymbolHit {
            id: string(s.id_str),
            rel_path: string(f.path_str),
            lang: string(f.lang_str),
            name: string(s.name_str),
            qualified_name: string(s.qname_str),
            kind: string(s.kind_str),
            signature: string(s.sig_str),
            line_start: s.line_start,
            line_end: s.line_end,
            line_span: s.line_span,
            param_count: s.param_count,
            visibility: string(s.vis_str),
            is_exported: s.flags & 1 != 0,
            caller_count: s.caller_count,
            callee_count: s.callee_count,
            score: None,
        })
    }
    pub fn adjacency(&self, node: u32, incoming: bool) -> std::ops::Range<usize> {
        let offsets = if incoming {
            &self.incoming_offsets
        } else {
            &self.outgoing_offsets
        };
        match offsets.get(node as usize..node as usize + 2) {
            Some(&[a, b]) => a as usize..b as usize,
            _ => 0..0,
        }
    }
    pub fn incoming(&self, node: u32) -> impl Iterator<Item = u32> + '_ {
        self.adjacency(node, true)
            .filter_map(|i| self.incoming_edge_ids.get(i).copied())
    }
}

fn offsets(n: usize, ids: impl Iterator<Item = u32>) -> Box<[u32]> {
    let mut v = vec![0u32; n + 1];
    for id in ids {
        if let Some(x) = v.get_mut(id as usize + 1) {
            *x += 1;
        }
    }
    let mut sum = 0;
    for x in &mut v {
        sum += *x;
        *x = sum;
    }
    v.into_boxed_slice()
}

fn text<'a>(r: &'a rusqlite::Row<'_>, i: usize) -> T3Result<&'a str> {
    r.get_ref(i)
        .map_err(sqlite_err)?
        .as_str()
        .map_err(|e| T3Error::Other(e.to_string()))
}
fn optional_text<'a>(r: &'a rusqlite::Row<'_>, i: usize) -> T3Result<Option<&'a str>> {
    r.get_ref(i)
        .map_err(sqlite_err)?
        .as_str_or_null()
        .map_err(|e| T3Error::Other(e.to_string()))
}
fn append(map: &mut HashMap<Box<str>, Vec<u32>>, key: &str, node: u32) {
    if let Some(list) = map.get_mut(key) {
        list.push(node)
    } else {
        map.insert(key.into(), vec![node]);
    }
}

pub(super) fn load(g: &RustGraph, grow: &mut impl FnMut(usize) -> bool) -> T3Result<Option<Csr>> {
    let c = &g.conn;
    let scope_id = g.storage_wt();
    let wt = scope_id.as_str();
    let scope = VisibleScope::new(wt);
    let (tokens, rank, _) = crate::store::side_table_capabilities(c, wt)?;
    let mut pool = Intern::default();
    let mut files = Vec::new();
    let mut file_is_overlay = Vec::new();
    let mut paths = HashMap::new();
    let mut file_shas = HashMap::new();
    let mut stmt = c
        .prepare(&format!(
            "SELECT rel_path,lang,line_count,content_sha,worktree_id FROM cg_files WHERE {}",
            scope.file_visible("cg_files", 1, true)
        ))
        .map_err(sqlite_err)?;
    let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
    while let Some(r) = rows.next().map_err(sqlite_err)? {
        let path: String = r.get(0).map_err(sqlite_err)?;
        let lang = text(r, 1)?;
        let file = FileRecord {
            path_str: pool.put(&path),
            lang_str: pool.put(lang),
            module_str: pool.put(&module_bucket_for_path(&path)),
            line_count: r.get(2).map_err(sqlite_err)?,
            symbol_count: 0,
            flags: u32::from(is_test_rel_path(&path)),
        };
        file_shas.insert(file.path_str, (files.len() as u32, pool.put(text(r, 3)?)));
        paths.insert(path, files.len() as u32);
        files.push(file);
        file_is_overlay.push(!text(r, 4)?.is_empty());
        if !grow(pool.bytes + files.len() * 24 + map_bytes(&file_shas)) {
            return Ok(None);
        }
    }

    let mut hidden = Vec::new();
    if !wt.is_empty() {
        let mut stmt = c
            .prepare(
                "SELECT s.id,s.name,s.qualified_name FROM cg_symbols s
            JOIN cg_files f ON f.rel_path=s.rel_path AND f.worktree_id=?1 WHERE s.worktree_id=''",
            )
            .map_err(sqlite_err)?;
        let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            for i in 0..3 {
                hidden.push(pool.put(text(r, i)?));
                if !grow(pool.bytes + hidden.len() * 4 + pool.map.len() * 8) {
                    return Ok(None);
                }
            }
        }
        hidden.sort_unstable();
    }
    let rebindings = InheritedRebindings::load(c, wt)?;
    let rank_sql = if rank {
        "coalesce((SELECT rank FROM cg_pagerank WHERE worktree_id=?1 AND symbol_id=s.id),0.0)"
    } else {
        "0.0"
    };
    let mut stmt = c
        .prepare(&format!(
            "SELECT s.id,s.rel_path,s.name,s.qualified_name,s.kind,s.signature,
             s.line_start,s.line_end,s.line_span,s.param_count,s.visibility,s.is_exported,{rank_sql} FROM cg_symbols s WHERE {} ORDER BY s.rowid",
            scope.symbol_visible("s", 1)
        ))
        .map_err(sqlite_err)?;
    let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
    let mut nodes = HashMap::new();
    let mut symbols = Vec::new();
    let mut names = HashMap::<Box<str>, Vec<u32>>::new();
    let mut qnames = HashMap::<Box<str>, Vec<u32>>::new();
    let mut by_token = HashMap::<Box<str>, Vec<u32>>::new();
    let mut by_file = HashMap::<u32, Vec<u32>>::new();
    let mut postings = HashMap::<u32, Vec<u32>>::new();
    let mut doc_lengths = Vec::new();
    let mut total = 0usize;
    let mut posting_count = 0usize;
    let mut lower = String::new();
    while let Some(r) = rows.next().map_err(sqlite_err)? {
        let path = text(r, 1)?;
        let Some(&file) = paths.get(path) else {
            continue;
        };
        let (id, name, qname, signature) = (text(r, 0)?, text(r, 2)?, text(r, 3)?, text(r, 5)?);
        let number = |i: usize| {
            r.get::<_, i64>(i)
                .map(|n| u32::try_from(n).unwrap_or_default())
                .map_err(sqlite_err)
        };
        let Some(f) = files.get_mut(file as usize) else {
            continue;
        };
        f.symbol_count += 1;
        let node = symbols.len() as u32;
        by_file.entry(f.path_str).or_default().push(node);
        for (key, map) in [(qname, &mut qnames), (name, &mut names)] {
            lower.clear();
            lower.push_str(key);
            lower.make_ascii_lowercase();
            append(map, &lower, node);
        }
        pool.put(&lower);
        if tokens {
            for t in IdentifierTokens::new(&[name, qname, path]).parts() {
                lower.clear();
                lower.push_str(t);
                lower.make_ascii_lowercase();
                append(&mut by_token, &lower, node);
                posting_count += 1;
            }
        }
        let mut length = 0;
        for text in [name, qname, path, signature] {
            for word in lexemes(text) {
                lower.clear();
                if word.is_ascii() {
                    lower.push_str(word);
                    lower.make_ascii_lowercase()
                } else {
                    lower = word.to_lowercase();
                }
                let list = postings.entry(pool.put(&lower)).or_default();
                if list.last() != Some(&node) {
                    list.push(node);
                    posting_count += 1;
                }
                length += 1;
            }
        }
        doc_lengths.push(length);
        total += length as usize;
        symbols.push(SymbolRecord {
            id_str: pool.put(id),
            file,
            name_str: pool.put(name),
            qname_str: pool.put(qname),
            kind_str: pool.put(text(r, 4)?),
            sig_str: pool.put(signature),
            vis_str: pool.put(text(r, 10)?),
            line_start: number(6)?,
            line_end: number(7)?,
            line_span: number(8)?,
            param_count: number(9)?,
            caller_count: 0,
            callee_count: 0,
            rank_bits: r.get::<_, f32>(12).map_err(sqlite_err)?.to_bits(),
            flags: u32::from(r.get::<_, i64>(11).map_err(sqlite_err)? != 0) | (f.flags << 1),
        });
        nodes.insert(id.to_owned(), node);
        if !grow(
            pool.bytes
                + symbols.len() * 68
                + posting_count * 4
                + pool.map.len() * 8
                + map_bytes(&names)
                + map_bytes(&qnames)
                + map_bytes(&by_token)
                + map_bytes(&postings)
                + map_bytes(&by_file),
        ) {
            return Ok(None);
        }
    }
    let mut by_id: Vec<_> = nodes.values().copied().collect();
    by_id.sort_unstable_by_key(|n| symbols.get(*n as usize).map(|s| s.id_str));
    let qualifier = if g.has_qualifier() {
        "e.dst_qualifier"
    } else {
        "''"
    };
    let scope_rel = if g.has_scope_rel() {
        "e.dst_scope_rel"
    } else {
        "''"
    };
    let sql = format!(
        "SELECT e.src_symbol_id,e.src_rel_path,e.dst_symbol_id,e.dst_name,
        e.dst_rel_path,{qualifier},e.edge_kind,e.line,e.confidence,{scope_rel},e.id,e.worktree_id
        FROM cg_edges e WHERE e.worktree_id=?1"
    );
    let mut stmt = c.prepare(&sql).map_err(sqlite_err)?;
    let mut ordered = Vec::new();
    let mut anchors = HashMap::new();
    let mut imports = HashMap::new();
    let mut reexport_files = std::collections::HashSet::new();
    let mut reexport_edges = Vec::new();
    let mut export_names = std::collections::HashSet::new();
    let mut external = std::collections::HashSet::new();
    for scope_id in std::iter::once(wt).chain((!wt.is_empty()).then_some("")) {
        let mut rows = stmt.query([scope_id]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let edge_wt = text(r, 11)?;
            let path = text(r, 1)?;
            if !rebindings.is_edge_visible(wt, edge_wt, path) {
                continue;
            }
            let Some(&src_file) = paths.get(path) else {
                continue;
            };
            let src = text(r, 0)?;
            let src_node = nodes.get(src).copied().unwrap_or(NONE);
            if src_node == NONE {
                anchors.insert(src_file, pool.put(src));
            }
            let dst = optional_text(r, 2)?;
            let name = text(r, 3)?;
            let rel = optional_text(r, 4)?;
            let qual = text(r, 5)?;
            let kind = text(r, 6)?;
            let mut kind_bits = KINDS
                .iter()
                .position(|&k| k == kind)
                .ok_or_else(|| T3Error::Other(format!("unknown edge kind {kind}")))?
                as u16;
            if dst.is_none() && kind == "calls" {
                kind_bits |= match r
                    .get_ref(9)
                    .map_err(sqlite_err)?
                    .as_str()
                    .unwrap_or_default()
                {
                    "@method" => METHOD_SCOPE,
                    "@method:generic" => METHOD_GENERIC_SCOPE,
                    _ => 0,
                };
            }
            let mapped = dst
                .filter(|_| edge_wt.is_empty())
                .and_then(|id| rebindings.base_to_overlay.get(id));
            if mapped.is_some() {
                kind_bits |= REBOUND
            }
            let node = mapped
                .map(String::as_str)
                .or(dst)
                .and_then(|id| nodes.get(id))
                .copied()
                .unwrap_or(NONE);
            if dst.is_some() && node == NONE {
                kind_bits |= HIDDEN;
            }
            let dst_qual_str = pool.put(qual);
            let dst_rel_str = rel
                .filter(|_| kind_bits & HIDDEN == 0)
                .map_or(NONE, |p| pool.put(p));
            if g.has_qualifier() && kind == "imports" && dst.is_none() {
                let key = (src_file, dst_qual_str);
                imports
                    .entry(key)
                    .and_modify(|v| {
                        if *v != dst_rel_str {
                            *v = NONE
                        }
                    })
                    .or_insert(dst_rel_str);
                let external_lang = files.get(src_file as usize).is_some_and(|f| {
                    ["go", "python", "typescript", "tsx", "javascript"]
                        .iter()
                        .any(|&lang| pool.map.get(lang) == Some(&f.lang_str))
                });
                if external_lang
                    && rel.is_none()
                    && !name.starts_with('.')
                    && !text(r, 9)?.starts_with('.')
                {
                    external.insert(key);
                }
            }
            if kind == "imports" && name.starts_with("export:") {
                export_names.insert(pool.put(name));
                reexport_files.insert(files[src_file as usize].path_str);
            }
            let dst_name_str = pool.put(name);
            let dst_qname_str = symbols
                .get(node as usize)
                .map_or(dst_name_str, |s| s.qname_str);
            ordered.push((
                r.get::<_, i64>(10).map_err(sqlite_err)?,
                EdgeRecord {
                    src_node,
                    dst_node_or_none: node,
                    src_file,
                    dst_name_str,
                    dst_qname_str,
                    dst_rel_str,
                    dst_qual_str,
                    line: r.get(7).map_err(sqlite_err)?,
                    kind_bits,
                    conf_x1000: (r.get::<_, f64>(8).map_err(sqlite_err)? * 1000.).round() as u16,
                },
            ));
            if !grow(
                pool.bytes
                    + symbols.len() * 68
                    + posting_count * 4
                    + pool.map.len() * 8
                    + size_of_val(ordered.as_slice())
                    + map_bytes(&names)
                    + map_bytes(&qnames)
                    + map_bytes(&by_token)
                    + map_bytes(&postings)
                    + map_bytes(&by_file),
            ) {
                return Ok(None);
            }
        }
    }
    // Restore global row order before assigning adjacency positions and tie breaks.
    ordered.sort_unstable_by_key(|x| x.0);
    let mut raw: Vec<_> = ordered.into_iter().map(|(_, e)| e).collect();
    drop(nodes);
    drop(paths);
    drop(rebindings);
    let base_bytes = files.len() * size_of::<FileRecord>()
        + symbols.len() * 68
        + raw.len() * 40
        + posting_count * 4
        + map_bytes(&file_shas)
        + map_bytes(&names)
        + map_bytes(&qnames)
        + map_bytes(&by_token)
        + map_bytes(&postings)
        + map_bytes(&by_file);
    let Some(evidence::Loaded {
        decl_fps,
        by_body_fp,
        contract_sites,
        contracts_by_key,
        contracts_by_owner,
        cochange,
        co_by_file,
        has_decls,
    }) = evidence::load(g, &mut pool, &file_shas, &file_is_overlay, &symbols, |n| {
        grow(base_bytes + n)
    })?
    else {
        return Ok(None);
    };
    let empty = pool.put("");
    // Assign CSR positions while the original SQLite edge order is still available
    // for equal-destination incoming probes. File anchors follow real nodes.
    let outgoing_offsets = offsets(symbols.len(), raw.iter().map(|e| e.src_node));
    let mut cursor = outgoing_offsets.to_vec();
    let mut by_destination = HashMap::<u32, Vec<u32>>::new();
    let mut unresolved = HashMap::<u32, Vec<u32>>::new();
    let mut heritage = HashMap::<u32, Vec<u32>>::new();
    let mut incoming = Vec::new();
    for e in &mut raw {
        let Some(next) = cursor.get_mut((e.src_node as usize).min(symbols.len())) else {
            return Ok(None);
        };
        let id = *next;
        *next += 1;
        if e.kind() == "imports" && export_names.contains(&e.dst_name_str) {
            reexport_edges.push(id);
        }
        if let Some(src) = symbols.get_mut(e.src_node as usize) {
            src.callee_count = src.callee_count.saturating_add(1);
        }
        if e.kind() == "imports"
            && symbols
                .get(e.src_node as usize)
                .is_none_or(|s| pool.map.get("constant") == Some(&s.kind_str))
        {
            continue;
        }
        by_destination.entry(e.dst_name_str).or_default().push(id);
        if e.dst_node_or_none != NONE {
            let dst = &mut symbols[e.dst_node_or_none as usize];
            dst.caller_count = dst.caller_count.saturating_add(1);
            incoming.push((e.dst_node_or_none, e.kind_bits & REBOUND, id));
            if matches!(e.kind(), "extends" | "implements") && e.src_node != NONE {
                heritage
                    .entry(e.dst_node_or_none)
                    .or_default()
                    .push(e.src_node);
            }
        } else if e.kind_bits & HIDDEN == 0 {
            if e.kind() == "calls" && g.has_qualifier() {
                if e.dst_qual_str != empty && external.contains(&(e.src_file, e.dst_qual_str)) {
                    e.kind_bits |= EXTERNAL;
                }
                let probe = if e.dst_qual_str == empty {
                    e.dst_name_str
                } else {
                    e.dst_qual_str
                };
                if imports.get(&(e.src_file, probe)) == Some(&NONE) {
                    continue;
                }
            }
            unresolved.entry(e.dst_name_str).or_default().push(id);
        }
    }
    raw.sort_by_key(|e| e.src_node);
    incoming.sort_by_key(|&(dst, rebound, _)| (dst, rebound));

    let incoming_offsets = offsets(symbols.len(), incoming.iter().map(|t| t.0));
    let mut dictionary: Vec<_> = pool.map.values().copied().collect();
    let pool = pool.finish();
    dictionary.sort_unstable_by_key(|&id| pool.get(id));
    // FTS5 computes BM25 over the complete corpus before applying overlay visibility.
    // Retain only aggregate frequencies for prefixes of visible terms, never hidden text.
    let mut extra_df = HashMap::<(u32, usize), [u32; 3]>::new();
    let mut corpus_size = symbols.len();
    // The base slot is the empty string, the smallest non-null TEXT key.
    let hidden_scope = if wt.is_empty() {
        "s.worktree_id > ?1".to_owned()
    } else {
        format!("NOT {}", scope.symbol_visible("s", 1))
    };
    let mut other = c
        .prepare(&format!(
            "SELECT name,qualified_name,signature,rel_path FROM cg_symbols s WHERE {hidden_scope}"
        ))
        .map_err(sqlite_err)?;
    let mut other_rows = other.query([wt]).map_err(sqlite_err)?;
    while let Some(row) = other_rows.next().map_err(sqlite_err)? {
        corpus_size += 1;
        let mut counted = std::collections::HashSet::new();
        for (i, field) in [0, 0, 1, 2].into_iter().enumerate() {
            for word in lexemes(text(row, i)?) {
                total += 1;
                let word = word.to_lowercase();
                for len in word
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain([word.len()])
                    .filter(|&n| n >= 2)
                {
                    let prefix = &word[..len];
                    let pos = dictionary.partition_point(|&id| pool.get(id) < prefix);
                    let Some(&first) = dictionary
                        .get(pos)
                        .filter(|&&id| pool.get(id).starts_with(prefix))
                    else {
                        break;
                    };
                    if counted.insert((first, len)) {
                        for count in &mut extra_df.entry((first, len)).or_default()[field..] {
                            *count += 1;
                        }
                    }
                }
            }
        }
        if !grow(pool.data.len() + map_bytes(&extra_df)) {
            return Ok(None);
        }
    }
    let avg_length = total as f64 / corpus_size.max(1) as f64;
    let mut csr = Csr {
        fts_external: g.fts_external(),
        decl_fps,
        by_body_fp,
        contract_sites,
        contracts_by_key,
        contracts_by_owner,
        cochange,
        co_by_file,
        file_shas,
        has_decls,
        complete: crate::context::foundation::complete(g)?,
        pool,
        files: files.into(),
        symbols: symbols.into(),
        edges: raw.into(),
        outgoing_offsets,
        incoming_offsets,
        incoming_edge_ids: incoming.into_iter().map(|t| t.2).collect(),
        unresolved_by_dst_name: freeze(unresolved),
        by_destination: freeze(by_destination),
        heritage_children: freeze(heritage),
        by_name_lower: freeze(names),
        by_qname_lower: freeze(qnames),
        by_token: freeze(by_token),
        by_file: freeze(by_file),
        by_id: by_id.into(),
        hidden: hidden.into(),
        dictionary: dictionary.into(),
        postings: freeze(postings),
        doc_lengths: doc_lengths.into(),
        avg_length,
        corpus_size,
        extra_df,
        reexport_files,
        reexport_edges,
        imports,
        anchors,
        tokens,
    };
    // Use exactly the same lexical filters as incoming traversal, without its result limit.
    for node in 0..csr.symbols.len() {
        let s = &csr.symbols[node];
        let count = csr
            .lexical_incoming(node as u32, s)
            .fold(s.caller_count, |count, _| count.saturating_add(1));
        csr.symbols[node].caller_count = count;
    }
    for map in [&mut csr.by_name_lower, &mut csr.by_qname_lower] {
        for list in map.values_mut() {
            list.sort_by_key(|&id| {
                let s = &csr.symbols[id as usize];
                std::cmp::Reverse((s.rank_bits, s.caller_count))
            });
        }
    }
    Ok(Some(csr))
}
