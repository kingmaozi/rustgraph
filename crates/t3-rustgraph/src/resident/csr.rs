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
use std::{collections::HashMap, mem::size_of_val};
use t3_core::{T3Error, T3Result};

pub(super) const NONE: u32 = u32::MAX;
pub(super) const EXTERNAL: u16 = 256;
pub(super) const HIDDEN: u16 = 512;
pub(super) const REBOUND: u16 = 1024;
pub(super) const METHOD_SCOPE: u16 = 2048;
pub(super) const METHOD_GENERIC_SCOPE: u16 = 4096;
pub(super) const VARIANT_SCOPE: u16 = 8192;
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

struct Intern {
    data: String,
    offsets: Vec<u32>,
    slots: Vec<u32>,
    seed: u64,
}
impl Default for Intern {
    fn default() -> Self {
        use std::hash::{BuildHasher, RandomState};
        Self {
            data: String::new(),
            offsets: vec![0],
            slots: Vec::new(),
            seed: RandomState::new().hash_one(0u64),
        }
    }
}
impl Intern {
    const EMPTY: u32 = u32::MAX;
    fn len(&self) -> usize {
        self.offsets.len() - 1
    }
    fn mem_bytes(&self) -> usize {
        // Only the frozen data, offsets and dictionary are resident.
        self.data.len() + (self.offsets.len() + self.len()) * size_of::<u32>()
    }
    fn str_of(&self, id: u32) -> &str {
        let i = id as usize;
        &self.data[self.offsets[i] as usize..self.offsets[i + 1] as usize]
    }
    fn hash(&self, s: &str) -> usize {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let mut h = self.seed ^ s.len() as u64;
        let (words, tail) = s.as_bytes().as_chunks::<8>();
        for word in words {
            h = (h.rotate_left(5) ^ u64::from_le_bytes(*word)).wrapping_mul(K);
        }
        if !tail.is_empty() {
            let mut last = [0; 8];
            last[..tail.len()].copy_from_slice(tail);
            h = (h.rotate_left(5) ^ u64::from_le_bytes(last)).wrapping_mul(K);
        }
        h = (h ^ (h >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93);
        (h ^ (h >> 32)) as usize
    }
    // No removals. At most 70% occupancy guarantees a terminating empty slot.
    fn probe(&self, s: &str, hash: usize) -> usize {
        let mask = self.slots.len() - 1;
        let mut i = hash & mask;
        while self.slots[i] != Self::EMPTY && self.str_of(self.slots[i]) != s {
            i = (i + 1) & mask;
        }
        i
    }
    fn get(&self, s: &str) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let id = self.slots[self.probe(s, self.hash(s))];
        (id != Self::EMPTY).then_some(id)
    }
    fn put(&mut self, s: &str) -> u32 {
        let hash = self.hash(s);
        let mut slot = 0;
        if !self.slots.is_empty() {
            slot = self.probe(s, hash);
            if self.slots[slot] != Self::EMPTY {
                return self.slots[slot];
            }
        }
        if (self.len() + 1) * 10 > self.slots.len() * 7 {
            self.slots = vec![Self::EMPTY; (self.slots.len() * 2).max(16)];
            for id in 0..self.len() as u32 {
                let value = self.str_of(id);
                let i = self.probe(value, self.hash(value));
                self.slots[i] = id;
            }
            slot = self.probe(s, hash);
        }
        let id = self.len() as u32;
        self.data.push_str(s);
        self.offsets.push(self.data.len() as u32);
        self.slots[slot] = id;
        id
    }
    fn finish(self) -> StringPool {
        StringPool {
            data: self.data.into_boxed_str(),
            offsets: self.offsets.into_boxed_slice(),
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
    pub(super) module_str: u32,
    pub(super) line_count: u32,
    pub(super) symbol_count: u32,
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
    pub(super) line_span: u32,
    pub(super) param_count: u32,
    caller_count: u32,
    callee_count: u32,
    rank_bits: u32,
    pub flags: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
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
    const ZERO: Self = Self {
        src_node: 0,
        dst_node_or_none: 0,
        src_file: 0,
        dst_name_str: 0,
        dst_qname_str: 0,
        dst_rel_str: 0,
        dst_qual_str: 0,
        line: 0,
        kind_bits: 0,
        conf_x1000: 0,
    };
    pub fn kind(&self) -> &'static str {
        KINDS
            .get((self.kind_bits & 255) as usize)
            .copied()
            .unwrap_or_default()
    }
}

#[derive(Default)]
pub(super) struct PackedIndex {
    map: HashMap<u32, (u32, u32)>,
    data: Box<[u32]>,
}
impl PackedIndex {
    pub(super) fn get(&self, key: u32) -> &[u32] {
        self.map.get(&key).map_or(&[], |&(start, end)| {
            &self.data[start as usize..end as usize]
        })
    }
    pub(super) fn mem_bytes(&self) -> usize {
        map_bytes(&self.map) + size_of_val(&*self.data)
    }
    pub(super) fn sort_buckets_by_key<K: Ord>(&mut self, mut key: impl FnMut(u32) -> K) {
        for &(start, end) in self.map.values() {
            self.data[start as usize..end as usize].sort_by_key(|&id| key(id));
        }
    }
}

fn pack_pairs(
    pairs: Vec<(u32, u32)>,
    base_bytes: usize,
    grow: &mut impl FnMut(usize) -> bool,
) -> Option<PackedIndex> {
    if pairs.is_empty() {
        return Some(PackedIndex::default());
    }
    // IDs are interned, so count in a dense scratch array for hot lists.
    // Keep sparse high-numbered keys bounded (e.g. isolated declarations).
    let max = pairs.iter().map(|&(k, _)| k).max()? as usize;
    let mut map = HashMap::new();
    let mut data = vec![0; pairs.len()].into_boxed_slice();
    if max < pairs.len().saturating_mul(12) {
        let mut cursors = vec![0usize; max + 1];
        for &(key, _) in &pairs {
            cursors[key as usize] += 1;
        }
        let mut sum = 0usize;
        for n in &mut cursors {
            sum += *n;
            *n = sum;
        }
        for (key, value) in pairs.into_iter().rev() {
            let p = &mut cursors[key as usize];
            *p -= 1;
            data[*p] = value;
        }
        let mut end = data.len() as u32;
        for (key, start) in cursors.into_iter().enumerate().rev() {
            if start as u32 != end {
                map.insert(key as u32, (start as u32, end));
                end = start as u32;
            }
        }
    } else {
        for &(key, _) in &pairs {
            map.entry(key).or_insert((0u32, 0u32)).1 += 1;
        }
        let mut total = 0u32;
        for range in map.values_mut() {
            let start = total;
            total = total.checked_add(range.1)?;
            *range = (start, start);
        }
        for (key, value) in pairs {
            let cursor = &mut map.get_mut(&key)?.1;
            data[*cursor as usize] = value;
            *cursor += 1;
        }
    }
    if !grow(
        base_bytes
            .checked_add(map_bytes(&map))?
            .checked_add(size_of_val(&*data))?,
    ) {
        return None;
    }
    Some(PackedIndex { map, data })
}

// Account for hashbrown's empty buckets and control group, not only occupied pairs.
pub(super) fn map_bytes<K, V>(map: &HashMap<K, V>) -> usize {
    if map.capacity() == 0 {
        return 0;
    }
    (map.capacity() + 1).next_power_of_two() * (size_of::<(K, V)>() + 1) + 32
}
pub(super) fn lexemes(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|t| !t.is_empty())
}

mod binary;
pub(super) mod cache;
mod evidence;
use evidence::{CoEntry, DeclFpEntry, SiteEntry};
pub(super) struct Csr {
    pub(super) fts_external: bool,
    decl_fps: Box<[DeclFpEntry]>,
    by_body_fp: PackedIndex,
    contract_sites: Box<[SiteEntry]>,
    contracts_by_key: PackedIndex,
    contracts_by_owner: PackedIndex,
    cochange: Box<[CoEntry]>,
    co_by_file: PackedIndex,
    file_shas: HashMap<u32, (u32, u32)>,
    complete: bool,
    has_decls: bool,
    pool: StringPool,
    pub files: Box<[FileRecord]>,
    pub symbols: Box<[SymbolRecord]>,
    pub edges: Box<[EdgeRecord]>,
    pub sites: HashMap<u32, Box<[u32]>>,
    outgoing_offsets: Box<[u32]>,
    incoming_offsets: Box<[u32]>,
    incoming_edge_ids: Box<[u32]>,
    pub unresolved_by_dst_name: PackedIndex,
    pub by_destination: PackedIndex,
    pub heritage_children: PackedIndex,
    pub by_name_lower: PackedIndex,
    pub by_qname_lower: PackedIndex,
    pub by_token: PackedIndex,
    pub by_file: PackedIndex,
    pub by_id: Box<[u32]>,
    pub hidden: Box<[u32]>,
    pub dictionary: Box<[u32]>,
    pub postings: PackedIndex,
    pub doc_lengths: Box<[u32]>,
    pub docs: HashMap<u32, u32>,
    pub avg_length: f64,
    pub corpus_size: usize,
    pub extra_df: HashMap<(u32, usize), [u32; 3]>,
    pub reexport_files: std::collections::HashSet<u32>,
    pub reexport_edges: Vec<u32>,
    pub test_imports_by_dst: PackedIndex,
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
            + map_bytes(&self.docs)
            + map_bytes(&self.sites)
            + self
                .sites
                .values()
                .map(|v| size_of_val(&**v))
                .sum::<usize>()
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
            &self.by_name_lower,
            &self.by_qname_lower,
            &self.by_token,
        ] {
            n += m.mem_bytes();
        }
        n + self.reexport_edges.capacity() * size_of::<u32>()
            + if self.reexport_files.is_empty() {
                0
            } else {
                (self.reexport_files.capacity() + 1).next_power_of_two() * 5 + 32
            }
            + map_bytes(&self.extra_df)
            + self.test_imports_by_dst.mem_bytes()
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
pub(super) struct Loaded {
    pub csr: Csr,
    pub hub_symbols: Box<[String]>,
    pub hub_positions: Box<[u32]>,
    pub visible_edges: u32,
    pub file_sizes: Box<[u64]>,
    pub dup_groups: Box<[DupGroup]>,
}

pub(super) type DupGroup = (Box<str>, Box<[u32]>);
enum Body {
    One(u32),
    Many(Vec<u32>),
}
impl Body {
    fn add(&mut self, node: u32) {
        match self {
            Self::One(first) => *self = Self::Many(vec![*first, node]),
            Self::Many(nodes) => nodes.push(node),
        }
    }
}
pub(super) fn duplicates(bodies: &[DupGroup], csr: &Csr) -> Vec<crate::DuplicateWheelGroup> {
    let symbols = &csr.symbols;
    let files = &csr.files;
    let mut groups: Vec<_> = bodies
        .iter()
        .filter_map(|(hash, nodes)| {
            let span = nodes.iter().map(|&n| symbols[n as usize].line_span).max()?;
            Some((std::cmp::Reverse(span), hash, nodes))
        })
        .collect();
    groups.sort_unstable_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    groups.truncate(20);
    let mut result: Vec<_> = groups
        .into_iter()
        .map(|(std::cmp::Reverse(line_span), body_hash, nodes)| {
            let mut locations: Vec<_> = nodes
                .iter()
                .map(|&n| {
                    let s = &symbols[n as usize];
                    format!(
                        "{}:{} ({})",
                        csr.text(files[s.file as usize].path_str),
                        s.line_start,
                        csr.text(s.qname_str)
                    )
                })
                .collect();
            locations.sort();
            crate::DuplicateWheelGroup {
                body_hash: body_hash.to_string(),
                line_span,
                locations,
            }
        })
        .collect();
    result.shrink_to_fit();
    result
}

#[derive(Default)]
struct Hubs {
    rows: u32,
    all_scores: Vec<f64>,
    candidates: Vec<(f64, u32, u32, u32)>,
}
impl Hubs {
    fn add(
        &mut self,
        node: u32,
        s: &SymbolRecord,
        score: f64,
        count: u32,
        weighted: bool,
        row_idx: u32,
    ) {
        if count > 0 {
            let weight = if weighted && s.flags & 2 != 0 {
                0.25
            } else {
                1.
            };
            self.candidates.push((score * weight, count, node, row_idx));
        }
    }
    fn finish(
        mut self,
        symbols: &[SymbolRecord],
        files: &[FileRecord],
        pool: &Intern,
        window: bool,
        has_deps: bool,
    ) -> (Box<[String]>, Box<[u32]>) {
        let key = |node: u32| {
            let s = &symbols[node as usize];
            (pool.str_of(s.qname_str), pool.str_of(s.id_str))
        };
        self.candidates.sort_unstable_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then(b.1.cmp(&a.1))
                .then_with(|| key(a.2).cmp(&key(b.2)))
        });
        // The SQL LIMIT precedes test weighting, even for ties across row 384.
        // Rows were scanned in WITHOUT ROWID PK order (worktree_id, symbol_id),
        // matching idx_cg_pagerank_wt_rank (worktree_id, rank DESC, symbol_id ASC).
        let positions = if window && (self.rows > 384 || symbols.len() > 384) {
            let mut order: Vec<u32> = (0..self.rows).collect();
            order.sort_unstable_by(|&a, &b| {
                self.all_scores[b as usize]
                    .total_cmp(&self.all_scores[a as usize])
                    .then_with(|| a.cmp(&b))
            });
            let mut rank_pos = vec![0u32; self.rows as usize];
            for (rank_idx, &orig_idx) in order.iter().enumerate() {
                rank_pos[orig_idx as usize] = (rank_idx + 1) as u32;
            }
            self.candidates
                .iter()
                .map(|v| rank_pos[v.3 as usize])
                .collect()
        } else {
            Box::default()
        };
        let hubs = self
            .candidates
            .into_iter()
            .map(|(_, count, node, _)| {
                let s = &symbols[node as usize];
                let name = pool.str_of(s.qname_str);
                if !has_deps {
                    return name.to_owned();
                }
                format!(
                    "{name} ({}:{}, {count} refs)",
                    pool.str_of(files[s.file as usize].path_str),
                    s.line_start
                )
            })
            .collect();
        (hubs, positions)
    }
}

pub(super) fn load(
    g: &RustGraph,
    (file_count, symbol_count, edge_count): (usize, usize, usize),
    (tokens, rank, fan_in): (bool, bool, bool),
    has_deps: bool,
    grow: &mut impl FnMut(usize) -> bool,
) -> T3Result<Option<Loaded>> {
    let c = &g.conn;
    let scope_id = g.storage_wt();
    let wt = scope_id.as_str();
    let scope = VisibleScope::for_conn(c, wt)?;
    let mut file_sizes = Vec::new();
    let mut pool = Intern::default();
    if symbol_count > 0 {
        let capacity = (symbol_count.min(65536) * 8).next_power_of_two();
        pool.slots = vec![Intern::EMPTY; capacity];
        pool.offsets.reserve(capacity);
        pool.data.reserve(capacity * 12);
    }
    let mut files = Vec::with_capacity(file_count);
    let mut file_is_overlay = Vec::with_capacity(file_count);
    let mut paths = HashMap::with_capacity(file_count);
    let mut file_shas = HashMap::with_capacity(file_count);
    let mut stmt = c
        .prepare(&format!(
            "SELECT rel_path,lang,line_count,content_sha,worktree_id,size_bytes FROM cg_files WHERE {}",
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
        file_sizes.push(u64::try_from(r.get::<_, i64>(5).map_err(sqlite_err)?).unwrap_or_default());
        file_shas.insert(file.path_str, (files.len() as u32, pool.put(text(r, 3)?)));
        paths.insert(path, files.len() as u32);
        files.push(file);
        file_is_overlay.push(!text(r, 4)?.is_empty());
        if !grow(pool.mem_bytes() + files.len() * 24 + map_bytes(&file_shas)) {
            return Ok(None);
        }
    }

    let file_sizes = file_sizes.into_boxed_slice();
    let mut hidden = Vec::new();
    if !wt.is_empty() {
        let mut stmt = c
            .prepare(&format!("SELECT s.id,s.name,s.qualified_name FROM cg_symbols s WHERE s.worktree_id='' AND NOT {}",scope.symbol_visible("s",1)))
            .map_err(sqlite_err)?;
        let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            for i in 0..3 {
                hidden.push(pool.put(text(r, i)?));
                if !grow(pool.mem_bytes() + hidden.len() * 4) {
                    return Ok(None);
                }
            }
        }
        hidden.sort_unstable();
    }
    let rebindings = InheritedRebindings::load(c, wt)?;
    let sym_scope =
        VisibleScope::with_shares(wt, !wt.is_empty() && !rebindings.shared_sources.is_empty());
    let wt_count: i64 = c
        .query_row(
            "SELECT COUNT(DISTINCT worktree_id) FROM cg_files",
            [],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;
    let file_bytes =
        files.len() * size_of::<FileRecord>() + map_bytes(&file_shas) + hidden.len() * 4;
    let mut bodies = HashMap::<String, Body>::new();
    let sym_scan = if wt_count <= 3 { "NOT INDEXED" } else { "" };
    let mut stmt = c
        .prepare(&format!(
            "SELECT s.id,s.rel_path,s.name,s.qualified_name,s.kind,s.signature,
             s.line_start,s.line_end,s.line_span,s.param_count,s.visibility,s.is_exported,s.body_hash
             FROM cg_symbols s {sym_scan} WHERE {} ORDER BY s.rowid",
            sym_scope.symbol_visible("s", 1)
        ))
        .map_err(sqlite_err)?;
    let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
    let mut nodes = HashMap::with_capacity(symbol_count);
    let mut symbols = Vec::with_capacity(symbol_count);
    let mut names = Vec::with_capacity(symbol_count);
    let mut qnames = Vec::with_capacity(symbol_count);
    let mut by_token = Vec::new();
    let mut by_file = Vec::with_capacity(symbol_count);
    let mut postings = Vec::new();
    let mut doc_lengths = Vec::with_capacity(symbol_count);
    let mut total = 0usize;
    let mut sym_terms = Vec::new();
    let mut lower = String::new();
    let mut last_file = NONE;
    let mut path_terms = Vec::new();
    let mut path_id_tokens = Vec::new();
    let mut sym_tok_ids = Vec::with_capacity(48);
    let mut last_path = String::new();
    let folded_id = |word: &str, pool: &mut Intern, lower: &mut String| -> u32 {
        if word.bytes().any(|b| b.is_ascii_uppercase()) {
            lower.clear();
            lower.push_str(word);
            lower.make_ascii_lowercase();
            pool.put(lower)
        } else {
            pool.put(word)
        }
    };
    let lower_id = |word: &str, pool: &mut Intern, lower: &mut String| -> u32 {
        if word.is_ascii() {
            if word.bytes().any(|b| b.is_ascii_uppercase()) {
                lower.clear();
                lower.push_str(word);
                lower.make_ascii_lowercase();
                pool.put(lower)
            } else {
                pool.put(word)
            }
        } else {
            *lower = word.to_lowercase();
            pool.put(lower)
        }
    };
    while let Some(r) = rows.next().map_err(sqlite_err)? {
        let path = text(r, 1)?;
        let file = if last_file != NONE && last_path == path {
            last_file
        } else {
            let Some(&f) = paths.get(path) else {
                continue;
            };
            f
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
        by_file.push((f.path_str, node));
        let name_has_upper = name.bytes().any(|b| b.is_ascii_uppercase());
        let name_key = if name_has_upper {
            lower.clear();
            lower.push_str(name);
            lower.make_ascii_lowercase();
            pool.put(&lower)
        } else {
            pool.put(name)
        };
        let (qname_has_upper, qname_key) = if name == qname {
            (name_has_upper, name_key)
        } else {
            let up = qname.bytes().any(|b| b.is_ascii_uppercase());
            let key = if up {
                lower.clear();
                lower.push_str(qname);
                lower.make_ascii_lowercase();
                pool.put(&lower)
            } else {
                pool.put(qname)
            };
            (up, key)
        };
        names.push((name_key, node));
        qnames.push((qname_key, node));
        if last_file != file {
            last_file = file;
            last_path.clear();
            last_path.push_str(path);
            path_terms.clear();
            for word in lexemes(path) {
                path_terms.push(lower_id(word, &mut pool, &mut lower));
            }
            if tokens {
                path_id_tokens.clear();
                for t in IdentifierTokens::new(&[path]).parts() {
                    path_id_tokens.push(folded_id(t, &mut pool, &mut lower));
                }
            }
        }
        if tokens {
            // IdentifierTokens caps at 48 parts and deduplicates by eq_ignore_ascii_case,
            // which is exact equality on ASCII-folded interned IDs.
            sym_tok_ids.clear();
            let sym_fields: &[&str] = if name == qname {
                &[name]
            } else {
                &[name, qname]
            };
            for t in IdentifierTokens::new(sym_fields).parts() {
                let tid = folded_id(t, &mut pool, &mut lower);
                sym_tok_ids.push(tid);
                by_token.push((tid, node));
            }
            if sym_tok_ids.len() < 48 {
                for &pid in &path_id_tokens {
                    if !sym_tok_ids.contains(&pid) {
                        sym_tok_ids.push(pid);
                        by_token.push((pid, node));
                        if sym_tok_ids.len() == 48 {
                            break;
                        }
                    }
                }
            }
        }
        sym_terms.clear();
        sym_terms.extend_from_slice(&path_terms);
        let mut length = path_terms.len() as u32;
        let simple = name == qname
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            && !name.is_empty();
        if simple {
            sym_terms.push(name_key);
            length += 2;
        }
        let fields = [name, qname, signature];
        for text in &fields[if simple { 2 } else { 0 }..] {
            for word in lexemes(text) {
                sym_terms.push(lower_id(word, &mut pool, &mut lower));
                length += 1;
            }
        }
        sym_terms.sort_unstable();
        sym_terms.dedup();
        postings.extend(sym_terms.iter().map(|&term| (term, node)));
        let hash = text(r, 12)?;
        if !hash.is_empty() {
            if let Some(body) = bodies.get_mut(hash) {
                body.add(node);
            } else {
                bodies.insert(hash.to_owned(), Body::One(node));
            }
        }
        doc_lengths.push(length);
        total += length as usize;
        let name_str = if name_has_upper {
            pool.put(name)
        } else {
            name_key
        };
        let qname_str = if name == qname {
            name_str
        } else if qname_has_upper {
            pool.put(qname)
        } else {
            qname_key
        };
        symbols.push(SymbolRecord {
            id_str: pool.put(id),
            file,
            name_str,
            qname_str,
            kind_str: pool.put(text(r, 4)?),
            sig_str: pool.put(signature),
            vis_str: pool.put(text(r, 10)?),
            line_start: number(6)?,
            line_end: number(7)?,
            line_span: number(8)?,
            param_count: number(9)?,
            caller_count: 0,
            callee_count: 0,
            rank_bits: 0.0f32.to_bits(),
            flags: u32::from(r.get::<_, i64>(11).map_err(sqlite_err)? != 0) | (f.flags << 1),
        });
        nodes.insert(id.to_owned(), node);
        // Records, IDs, document lengths and three one-per-symbol indexes.
        if !grow(
            file_bytes
                + pool.mem_bytes()
                + symbols.len() * 80
                + (postings.len() + by_token.len()) * 4,
        ) {
            return Ok(None);
        }
    }
    drop(sym_terms);
    let records = file_bytes + symbols.len() * 68;
    let mut packed = records + pool.mem_bytes();
    let mut pack = |pairs| {
        let index = pack_pairs(pairs, packed, grow)?;
        packed += index.mem_bytes();
        Some(index)
    };
    let Some(names) = pack(names) else {
        return Ok(None);
    };
    let Some(qnames) = pack(qnames) else {
        return Ok(None);
    };
    let Some(by_token) = pack(by_token) else {
        return Ok(None);
    };
    let Some(by_file) = pack(by_file) else {
        return Ok(None);
    };
    let Some(postings) = pack(postings) else {
        return Ok(None);
    };
    let symbol_bytes = packed - pool.mem_bytes();
    let dup_groups = bodies
        .into_iter()
        .filter_map(|(hash, body)| match body {
            Body::Many(nodes) => Some((hash.into_boxed_str(), nodes.into_boxed_slice())),
            Body::One(_) => None,
        })
        .collect();
    let mut hubs = Hubs::default();
    let mut legacy_rank = if rank && !fan_in && has_deps {
        vec![0.; symbols.len()]
    } else {
        Vec::new()
    };
    if rank {
        let track_scores = fan_in && has_deps;
        let sql = if fan_in {
            "SELECT symbol_id,rank,fan_in FROM cg_pagerank NOT INDEXED WHERE worktree_id=?1"
        } else {
            "SELECT symbol_id,rank FROM cg_pagerank NOT INDEXED WHERE worktree_id=?1"
        };
        let mut stmt = c.prepare(sql).map_err(sqlite_err)?;
        let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let row_idx = hubs.rows;
            hubs.rows += 1;
            let score: f64 = r.get(1).map_err(sqlite_err)?;
            if track_scores {
                hubs.all_scores.push(score);
            }
            let Some(&node) = nodes.get(text(r, 0)?) else {
                continue;
            };
            let s = &mut symbols[node as usize];
            s.rank_bits = (score as f32).to_bits();
            if track_scores {
                hubs.add(node, s, score, r.get(2).map_err(sqlite_err)?, true, row_idx);
            } else if let Some(value) = legacy_rank.get_mut(node as usize) {
                *value = score;
            }
        }
    }
    let mut docs = HashMap::new();
    if crate::schema::has_table(c, "cg_symbol_docs")? {
        let mut stmt = c
            .prepare("SELECT symbol_id,comment FROM cg_symbol_docs")
            .map_err(sqlite_err)?;
        let mut rows = stmt.query([]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            if let Some(&node) = nodes.get(text(r, 0)?) {
                docs.insert(node, pool.put(text(r, 1)?));
                if !grow(pool.mem_bytes() + map_bytes(&docs)) {
                    return Ok(None);
                }
            }
        }
    }
    let mut counts = if !fan_in || !has_deps {
        vec![0u32; symbols.len()]
    } else {
        Vec::new()
    };
    let mut visible_edges = 0u32;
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
    let has_edge_sites_table = crate::schema::has_table(c, "cg_edge_sites")?;
    let bulk_sites = has_edge_sites_table
        && c.prepare_cached("SELECT edge_id FROM cg_edge_sites LIMIT 0")
            .is_ok();
    let mut extra = HashMap::<i64, Box<[u32]>>::new();
    if bulk_sites {
        let mut s_stmt = c
            .prepare("SELECT edge_id,lines FROM cg_edge_sites")
            .map_err(sqlite_err)?;
        let mut s_rows = s_stmt.query([]).map_err(sqlite_err)?;
        let mut extra_value_bytes = 0usize;
        while let Some(sr) = s_rows.next().map_err(sqlite_err)? {
            let edge_id: i64 = sr.get(0).map_err(sqlite_err)?;
            let lines: Vec<u32> = match sr.get_ref(1).map_err(sqlite_err)?.as_str() {
                Ok(raw) if !raw.is_empty() && raw != "[]" => {
                    serde_json::from_str(raw).unwrap_or_default()
                }
                _ => Vec::new(),
            };
            if !lines.is_empty() {
                extra_value_bytes =
                    extra_value_bytes.saturating_add(lines.len() * size_of::<u32>());
                extra.insert(edge_id, lines.into_boxed_slice());
                if !grow(symbol_bytes + pool.mem_bytes() + extra_value_bytes + map_bytes(&extra)) {
                    return Ok(None);
                }
            }
        }
    }
    let site_column = if bulk_sites {
        None
    } else if has_edge_sites_table {
        Some(crate::store::site_column(c)?)
    } else {
        None
    };
    let site_select = site_column.map_or(String::new(), |col| format!(",{col}"));
    let single_pass_edges = wt_count <= 3;
    let base_select = format!(
        "SELECT e.src_symbol_id,e.src_rel_path,e.dst_symbol_id,e.dst_name,
        e.dst_rel_path,{qualifier},e.edge_kind,e.line,e.confidence,{scope_rel},e.id,e.worktree_id{site_select}"
    );
    let empty = pool.put("");
    let mut ordered = Vec::with_capacity(edge_count);
    let mut anchors = HashMap::new();
    let mut test_imports = Vec::new();

    let mut imports = HashMap::new();
    let mut reexport_files = std::collections::HashSet::new();
    let mut reexport_edges = Vec::new();
    let mut export_names = std::collections::HashSet::new();
    let mut external = std::collections::HashSet::new();
    let mut last_vis_wt = String::new();
    let mut last_vis_path = String::new();
    let mut last_vis_valid = false;
    let mut last_vis_ok = false;
    let mut last_e_path = String::new();
    let mut last_e_path_valid = false;
    let mut last_src_file = NONE;
    let mut last_is_test = false;
    let mut last_is_ext_lang = false;
    let mut last_src = String::new();
    let mut last_src_valid = false;
    let mut last_src_node = NONE;
    let mut process_edge_row = |r: &rusqlite::Row<'_>| -> T3Result<bool> {
        let edge_wt = text(r, 11)?;
        let path = text(r, 1)?;
        let visible = if wt.is_empty() {
            edge_wt.is_empty()
        } else if last_vis_valid && last_vis_wt == edge_wt && last_vis_path == path {
            last_vis_ok
        } else {
            let vis = rebindings.is_edge_visible(wt, edge_wt, path);
            last_vis_wt.clear();
            last_vis_wt.push_str(edge_wt);
            last_vis_path.clear();
            last_vis_path.push_str(path);
            last_vis_valid = true;
            last_vis_ok = vis;
            vis
        };
        if !visible {
            return Ok(true);
        }
        visible_edges += 1;
        let dst = optional_text(r, 2)?;
        if !counts.is_empty()
            && let Some(id) = dst
        {
            // Legacy skeletons without a dependency table join raw IDs only.
            let bound = if has_deps {
                rebindings
                    .base_to_overlay
                    .get(id)
                    .map_or(id, String::as_str)
            } else {
                id
            };
            if let Some(&node) = nodes.get(bound) {
                counts[node as usize] += 1;
            }
        }
        let (src_file, is_test_src, external_lang) = if last_e_path_valid && last_e_path == path {
            (last_src_file, last_is_test, last_is_ext_lang)
        } else {
            let Some(&sf) = paths.get(path) else {
                return Ok(true);
            };
            let is_test = crate::context::test_select::is_test_path(path);
            let ext_lang = files.get(sf as usize).is_some_and(|f| {
                matches!(
                    pool.str_of(f.lang_str),
                    "go" | "python" | "typescript" | "tsx" | "javascript"
                )
            });
            last_e_path.clear();
            last_e_path.push_str(path);
            last_e_path_valid = true;
            last_src_file = sf;
            last_is_test = is_test;
            last_is_ext_lang = ext_lang;
            (sf, is_test, ext_lang)
        };
        let src = text(r, 0)?;
        let src_node = if last_src_valid && last_src == src {
            last_src_node
        } else {
            let n = nodes.get(src).copied().unwrap_or(NONE);
            last_src.clear();
            last_src.push_str(src);
            last_src_valid = true;
            last_src_node = n;
            n
        };
        if src_node == NONE {
            anchors.insert(src_file, pool.put(src));
        }

        let name = text(r, 3)?;
        let rel = optional_text(r, 4)?;
        let qual = text(r, 5)?;
        let kind = text(r, 6)?;
        let mut kind_bits = match kind {
            "calls" => 0u16,
            "imports" => 1,
            "implements" => 2,
            "extends" => 3,
            "contains" => 4,
            "references" => 5,
            "type_ref" => 6,
            "route_handler" => 7,
            "rpc_dispatch" => 8,
            "sql_table" => 9,
            _ => return Err(T3Error::Other(format!("unknown edge kind {kind}"))),
        };
        if dst.is_none() && kind == "calls" {
            kind_bits |= match r
                .get_ref(9)
                .map_err(sqlite_err)?
                .as_str()
                .unwrap_or_default()
            {
                "@method" => METHOD_SCOPE,
                "@method:generic" => METHOD_GENERIC_SCOPE,
                "@pattern" => VARIANT_SCOPE,
                s if s.starts_with("@variant:")
                    || s.starts_with("@field:")
                    || (path.ends_with(".rs") && s.starts_with("@factory:")) =>
                {
                    VARIANT_SCOPE
                }
                _ => 0,
            };
        }
        let mapped = dst
            .filter(|_| edge_wt != wt)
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
        let dst_qual_str = if qual.is_empty() {
            empty
        } else {
            pool.put(qual)
        };
        let need_target = kind_bits & HIDDEN == 0 || (kind == "imports" && is_test_src);
        let target_file_opt = if need_target {
            rel.and_then(|p| paths.get(p).copied())
        } else {
            None
        };
        let dst_rel_str = if kind_bits & HIDDEN != 0 {
            NONE
        } else {
            match (rel, target_file_opt) {
                (None, _) => NONE,
                (Some(_), Some(tf)) => files[tf as usize].path_str,
                (Some(p), None) => pool.put(p),
            }
        };
        // File imports survive symbol ID changes, but not file tombstones.
        if kind == "imports"
            && !name.starts_with("export:")
            && is_test_src
            && let Some(target_file) = target_file_opt
        {
            let dst_path_str = files[target_file as usize].path_str;
            test_imports.push((dst_path_str, src_file));
        }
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
            if external_lang
                && rel.is_none()
                && !name.starts_with('.')
                && !text(r, 9)?.starts_with('.')
            {
                external.insert(key);
            }
        }
        let (dst_name_str, dst_qname_str) = if let Some(s) = symbols.get(node as usize) {
            let ns = if name == pool.str_of(s.name_str) {
                s.name_str
            } else {
                pool.put(name)
            };
            (ns, s.qname_str)
        } else {
            let ns = pool.put(name);
            (ns, ns)
        };
        if kind == "imports" && name.starts_with("export:") {
            export_names.insert(dst_name_str);
            reexport_files.insert(files[src_file as usize].path_str);
        }
        let row_id = r.get::<_, i64>(10).map_err(sqlite_err)?;
        if site_column.is_some() {
            let lines = crate::store::site_lines(r, 12)?;
            if !lines.is_empty() {
                extra.insert(row_id, lines.into_boxed_slice());
            }
        }
        ordered.push((
            row_id,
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
        Ok(grow(
            symbol_bytes
                + pool.mem_bytes()
                + ordered.len() * 36
                + map_bytes(&imports)
                + map_bytes(&anchors),
        ))
    };
    if single_pass_edges {
        let sql = if wt.is_empty() {
            format!("{base_select} FROM cg_edges e NOT INDEXED WHERE e.worktree_id=''")
        } else {
            format!("{base_select} FROM cg_edges e NOT INDEXED")
        };
        let mut stmt = c.prepare(&sql).map_err(sqlite_err)?;
        let mut rows = stmt.query([]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            if !process_edge_row(r)? {
                return Ok(None);
            }
        }
    } else {
        let sql = format!("{base_select} FROM cg_edges e WHERE e.worktree_id=?1");
        let mut stmt = c.prepare(&sql).map_err(sqlite_err)?;
        for scope_id in std::iter::once(wt)
            .chain((!wt.is_empty()).then_some(""))
            .chain(rebindings.shared_sources.iter().map(String::as_str))
        {
            let mut rows = stmt.query([scope_id]).map_err(sqlite_err)?;
            while let Some(r) = rows.next().map_err(sqlite_err)? {
                if !process_edge_row(r)? {
                    return Ok(None);
                }
            }
        }
    }
    drop((nodes, paths, rebindings));
    for (node, count) in counts.into_iter().enumerate() {
        let score = legacy_rank.get(node).copied().unwrap_or(f64::from(count));
        hubs.add(node as u32, &symbols[node], score, count, has_deps, 0);
    }
    drop(legacy_rank);
    let (hub_symbols, hub_positions) =
        hubs.finish(&symbols, &files, &pool, fan_in && has_deps, has_deps);
    // Restore global row order before assigning adjacency positions and tie breaks.
    if !ordered.is_sorted_by_key(|x| x.0) {
        ordered.sort_unstable_by_key(|x| x.0);
    }

    test_imports.sort_unstable();
    test_imports.dedup();
    let base_bytes = symbol_bytes
        + ordered.len() * size_of::<EdgeRecord>()
        + map_bytes(&imports)
        + map_bytes(&anchors)
        + size_of_val(&*hub_symbols)
        + size_of_val(&*hub_positions)
        + hub_symbols.iter().map(String::capacity).sum::<usize>();
    if !grow(base_bytes + pool.mem_bytes()) {
        return Ok(None);
    }
    let Some(test_imports_by_dst) = pack_pairs(test_imports, base_bytes + pool.mem_bytes(), grow)
    else {
        return Ok(None);
    };
    let base_bytes = base_bytes + test_imports_by_dst.mem_bytes();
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
    // Assign CSR positions while the original SQLite edge order is still available
    // for equal-destination incoming probes. File anchors follow real nodes.
    let outgoing_offsets = offsets(symbols.len(), ordered.iter().map(|(_, e)| e.src_node));
    let mut cursor = outgoing_offsets.to_vec();
    let mut by_destination = Vec::new();
    let mut unresolved = Vec::new();
    let mut heritage = Vec::new();
    // Count only traversable edges. Split each destination bucket into
    // ordinary and inherited rebound ranges before scattering in row order.
    let skip_import = |e: &EdgeRecord, symbols: &[SymbolRecord]| {
        e.kind() == "imports"
            && symbols
                .get(e.src_node as usize)
                .is_none_or(|s| pool.str_of(s.kind_str) == "constant")
    };
    let mut normal_cur = vec![0u32; symbols.len()];
    let mut rebound_cur = vec![0u32; symbols.len()];
    for (_, e) in &ordered {
        if e.dst_node_or_none != NONE && !skip_import(e, &symbols) {
            let counts = if e.kind_bits & REBOUND == 0 {
                &mut normal_cur
            } else {
                &mut rebound_cur
            };
            counts[e.dst_node_or_none as usize] += 1;
        }
    }
    let mut incoming_offsets = Vec::with_capacity(symbols.len() + 1);
    let mut total_in = 0;
    for (normal, rebound) in normal_cur.iter_mut().zip(&mut rebound_cur) {
        incoming_offsets.push(total_in);
        let start = total_in;
        let split = start + *normal;
        total_in = split + *rebound;
        *normal = start;
        *rebound = split;
    }
    incoming_offsets.push(total_in);
    let mut incoming_edge_ids = vec![0; total_in as usize];
    let mut edges = vec![EdgeRecord::ZERO; ordered.len()];
    let mut sites = HashMap::new();
    for (row_id, record) in ordered {
        let Some(next) = cursor.get_mut((record.src_node as usize).min(symbols.len())) else {
            return Ok(None);
        };
        let id = *next;
        *next += 1;
        if let Some(lines) = extra.remove(&row_id) {
            sites.insert(id, lines);
        }
        edges[id as usize] = record;
        let e = &mut edges[id as usize];
        if e.kind() == "imports" && export_names.contains(&e.dst_name_str) {
            reexport_edges.push(id);
        }
        if let Some(src) = symbols.get_mut(e.src_node as usize) {
            src.callee_count = src.callee_count.saturating_add(1);
        }
        if skip_import(e, &symbols) {
            continue;
        }
        by_destination.push((e.dst_name_str, id));
        if e.dst_node_or_none != NONE {
            let dst = &mut symbols[e.dst_node_or_none as usize];
            dst.caller_count = dst.caller_count.saturating_add(1);
            let cursors = if e.kind_bits & REBOUND == 0 {
                &mut normal_cur
            } else {
                &mut rebound_cur
            };
            let pos = &mut cursors[e.dst_node_or_none as usize];
            incoming_edge_ids[*pos as usize] = id;
            *pos += 1;
            if matches!(e.kind(), "extends" | "implements") && e.src_node != NONE {
                heritage.push((e.dst_node_or_none, e.src_node));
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
            unresolved.push((e.dst_name_str, id));
        }
    }
    drop((cursor, normal_cur, rebound_cur));
    let base = base_bytes
        + pool.mem_bytes()
        + size_of_val(&*decl_fps)
        + size_of_val(&*contract_sites)
        + size_of_val(&*cochange)
        + by_body_fp.mem_bytes()
        + contracts_by_key.mem_bytes()
        + contracts_by_owner.mem_bytes()
        + co_by_file.mem_bytes()
        + incoming_edge_ids.len() * 4
        + (symbols.len() + 1) * 8;
    let Some(by_destination) = pack_pairs(by_destination, base, grow) else {
        return Ok(None);
    };
    let base = base + by_destination.mem_bytes();
    let Some(unresolved) = pack_pairs(unresolved, base, grow) else {
        return Ok(None);
    };
    let Some(heritage) = pack_pairs(heritage, base + unresolved.mem_bytes(), grow) else {
        return Ok(None);
    };
    let packed_bytes = base + unresolved.mem_bytes() + heritage.mem_bytes();
    let mut entries: Vec<_> = (0..pool.len() as u32)
        .map(|id| (pool.str_of(id), id))
        .collect();
    entries.sort_unstable_by_key(|x| x.0);
    let dictionary: Vec<_> = entries.into_iter().map(|x| x.1).collect();
    let pool = pool.finish();
    // FTS5 computes BM25 over the complete corpus before applying overlay visibility.
    // Retain only aggregate frequencies for prefixes of visible terms, never hidden text.
    let mut extra_df = HashMap::<(u32, usize), [u32; 3]>::new();
    let mut corpus_size = symbols.len();
    // The base slot is the empty string, the smallest non-null TEXT key.
    let hidden_scope = if wt.is_empty() {
        "s.worktree_id > ?1".to_owned()
    } else {
        format!("NOT {}", sym_scope.symbol_visible("s", 1))
    };
    let mut buckets = [(0usize, 0usize); 256];
    {
        let mut prev = None::<u8>;
        let mut start = 0usize;
        for (i, &id) in dictionary.iter().enumerate() {
            if let Some(&b) = pool.get(id).as_bytes().first()
                && prev != Some(b)
            {
                if let Some(p) = prev {
                    buckets[p as usize] = (start, i);
                }
                prev = Some(b);
                start = i;
            }
        }
        if let Some(p) = prev {
            buckets[p as usize] = (start, dictionary.len());
        }
    }
    let mut lower = String::new();
    let mut counted = std::collections::HashSet::<(u32, usize)>::new();
    let mut other = c
        .prepare(&format!(
            "SELECT name,qualified_name,signature,rel_path FROM cg_symbols s WHERE {hidden_scope}"
        ))
        .map_err(sqlite_err)?;
    let mut other_rows = other.query([wt]).map_err(sqlite_err)?;
    while let Some(row) = other_rows.next().map_err(sqlite_err)? {
        corpus_size += 1;
        counted.clear();
        for (i, field) in [0, 0, 1, 2].into_iter().enumerate() {
            for word in lexemes(text(row, i)?) {
                total += 1;
                let folded: &str = if word.is_ascii() {
                    if word.bytes().any(|b| b.is_ascii_uppercase()) {
                        lower.clear();
                        lower.push_str(word);
                        lower.make_ascii_lowercase();
                        lower.as_str()
                    } else {
                        word
                    }
                } else {
                    lower = word.to_lowercase();
                    lower.as_str()
                };
                let Some(&b0) = folded.as_bytes().first() else {
                    continue;
                };
                let (mut lo, hi) = buckets[b0 as usize];
                if lo == hi {
                    continue;
                }
                for len in folded
                    .char_indices()
                    .map(|(idx, _)| idx)
                    .chain([folded.len()])
                    .filter(|&n| n >= 2)
                {
                    let prefix = &folded[..len];
                    let cur = pool.get(dictionary[lo]);
                    if !cur.starts_with(prefix) {
                        if cur < prefix {
                            lo += dictionary[lo..hi].partition_point(|&id| pool.get(id) < prefix);
                        }
                        if lo >= hi || !pool.get(dictionary[lo]).starts_with(prefix) {
                            break;
                        }
                    }
                    let first = dictionary[lo];
                    if counted.insert((first, len)) {
                        for count in &mut extra_df.entry((first, len)).or_default()[field..] {
                            *count += 1;
                        }
                    }
                }
            }
        }
        if !grow(packed_bytes + map_bytes(&extra_df)) {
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
        edges: edges.into(),
        sites,
        outgoing_offsets,
        incoming_offsets: incoming_offsets.into(),
        incoming_edge_ids: incoming_edge_ids.into(),
        unresolved_by_dst_name: unresolved,
        by_destination,
        heritage_children: heritage,
        by_name_lower: names,
        by_qname_lower: qnames,
        by_token,
        by_file,
        by_id: by_id.into(),
        hidden: hidden.into(),
        dictionary: dictionary.into(),
        postings,
        docs,
        doc_lengths: doc_lengths.into(),
        avg_length,
        corpus_size,
        extra_df,
        reexport_files,
        reexport_edges,
        test_imports_by_dst,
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
        map.sort_buckets_by_key(|id| {
            let s = &csr.symbols[id as usize];
            std::cmp::Reverse((s.rank_bits, s.caller_count))
        });
    }
    Ok(Some(Loaded {
        csr,
        file_sizes,
        dup_groups,
        hub_symbols,
        hub_positions,
        visible_edges,
    }))
}

#[test]
fn arena_preserves_first_ids_across_collisions_and_growth() {
    let mut pool = Intern::default();
    assert_eq!(pool.get(""), None);
    assert_eq!(pool.put(""), 0);
    let mut keys = vec![String::new()];
    for n in 0..4096 {
        let key = format!("名-{n:04}-🦀");
        let id = pool.put(&key);
        assert_eq!(id as usize, keys.len());
        assert_eq!(pool.put(&key), id);
        assert!(pool.len() * 10 <= pool.slots.len() * 7);
        keys.push(key);
    }
    assert_eq!(pool.get("absent"), None);
    for (id, key) in keys.iter().enumerate() {
        assert_eq!(pool.get(key), Some(id as u32));
        assert_eq!(pool.str_of(id as u32), key);
    }
    let frozen = pool.finish();
    for (id, key) in keys.iter().enumerate() {
        assert_eq!(frozen.get(id as u32), key);
    }
}
