use super::*;
use crate::{
    context::foundation::{Declaration, SideRead, scan_sites},
    resident::GraphSnapshot,
    schema::has_table,
    types::ContractSiteHit,
};

pub(super) struct DeclFpEntry {
    file: u32,
    qname_str: u32,
    start_byte: u32,
    node: u32,
    sig: u32,
    body: u32,
}
pub(super) struct SiteEntry {
    path: u32,
    line: u32,
    start: u32,
    end: u32,
    owner: u32,
    qname: u32,
    key: u32,
    role: u32,
    evidence: u32,
}
pub(super) struct CoEntry {
    a: u32,
    b: u32,
    count: u32,
    weight_x10000: u16,
}
pub(super) struct Loaded {
    pub cochange: Box<[CoEntry]>,
    pub co_by_file: Index<u32>,
    pub decl_fps: Box<[DeclFpEntry]>,
    pub by_body_fp: Index<u32>,
    pub contract_sites: Box<[SiteEntry]>,
    pub contracts_by_key: Index<u32>,
    pub contracts_by_owner: Index<u32>,
    pub has_decls: bool,
}
pub(super) fn load(
    g: &RustGraph,
    pool: &mut Intern,
    file_shas: &HashMap<u32, (u32, u32)>,
    file_is_overlay: &[bool],
    symbols: &[SymbolRecord],
    mut grow: impl FnMut(usize) -> bool,
) -> T3Result<Option<Loaded>> {
    let has_decls = has_table(&g.conn, "cg_decl_facts")?;
    let mut decls = Vec::new();
    let mut bodies = HashMap::<u32, Vec<u32>>::new();
    let mut sites = Vec::new();
    let mut keys = HashMap::<u32, Vec<u32>>::new();
    let mut owners = HashMap::<u32, Vec<u32>>::new();
    if has_decls {
        // A chain per key preserves every join match, including same-line overloads.
        let mut heads = HashMap::new();
        let mut next = Vec::new();
        for (node, s) in symbols.iter().enumerate() {
            let key = (
                file_is_overlay[s.file as usize],
                s.file,
                s.qname_str,
                s.kind_str,
                s.line_start,
            );
            next.push(heads.insert(key, node as u32).unwrap_or(NONE));
            if !grow(pool.mem_bytes() + map_bytes(&heads) + next.capacity() * 4) {
                return Ok(None);
            }
        }
        let temporary = map_bytes(&heads) + next.capacity() * 4;
        let scope_id = g.storage_wt();
        let wt = scope_id.as_str();
        let sql=format!("SELECT d.worktree_id,d.rel_path,d.qname,d.kind,d.start_byte,d.line_start,d.sig_fp,d.body_fp
            FROM cg_decl_facts d WHERE {} AND d.fp_version={}",VisibleScope::new(wt).symbol_visible("d",1),crate::extract::DECL_FP_VERSION);
        let mut stmt = g.conn.prepare(&sql).map_err(sqlite_err)?;
        let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
        while let Some(r) = rows.next().map_err(sqlite_err)? {
            let path = text(r, 1)?;
            let Some(&(file, _)) = pool.get(path).and_then(|id| file_shas.get(&id)) else {
                continue;
            };
            let Some(qname_str) = pool.get(text(r, 2)?) else {
                continue;
            };
            let Some(kind) = pool.get(text(r, 3)?) else {
                continue;
            };
            let overlay = !wt.is_empty() && text(r, 0)? == wt;
            let line = r.get::<_, u32>(5).map_err(sqlite_err)?;
            let Some(&head) = heads.get(&(overlay, file, qname_str, kind, line)) else {
                continue;
            };
            let mut node = head;
            let start_byte = r.get(4).map_err(sqlite_err)?;
            let sig = optional_text(r, 6)?.map_or(NONE, |v| pool.put(v));
            let body = optional_text(r, 7)?.map_or(NONE, |v| pool.put(v));
            while node != NONE {
                decls.push(DeclFpEntry {
                    file,
                    qname_str,
                    start_byte,
                    node,
                    sig,
                    body,
                });
                if !grow(pool.mem_bytes() + temporary + decls.capacity() * size_of::<DeclFpEntry>())
                {
                    return Ok(None);
                }
                node = next[node as usize];
            }
        }
    }
    decls.sort_unstable_by_key(|d| (d.file, d.qname_str, d.start_byte));
    let mut count = 0;
    for (i, d) in decls.iter().enumerate() {
        if d.body != NONE {
            bodies.entry(d.body).or_default().push(i as u32);
            count += 1;
            if !grow(
                pool.mem_bytes() + size_of_val(decls.as_slice()) + map_bytes(&bodies) + count * 4,
            ) {
                return Ok(None);
            }
        }
    }
    let by_body_fp = freeze(bodies);
    let base = size_of_val(decls.as_slice()) + index_bytes(&by_body_fp);
    if !scan_sites(g, None, |s| {
        let key = pool.put(&s.contract_key);
        let owner = pool.put(&s.owner_symbol_id);
        let i = sites.len() as u32;
        keys.entry(key).or_default().push(i);
        owners.entry(owner).or_default().push(i);
        sites.push(SiteEntry {
            path: pool.put(&s.rel_path),
            line: s.line,
            start: s.start_byte,
            end: s.end_byte,
            owner,
            qname: pool.put(&s.owner_qualified_name),
            key,
            role: pool.put(&s.role),
            evidence: pool.put(&s.evidence_kind),
        });
        grow(
            base + pool.mem_bytes()
                + size_of_val(sites.as_slice())
                + sites.len() * 8
                + map_bytes(&keys)
                + map_bytes(&owners),
        )
    })? {
        return Ok(None);
    }
    let keys = freeze(keys);
    let owners = freeze(owners);
    let base = base + size_of_val(sites.as_slice()) + index_bytes(&keys) + index_bytes(&owners);
    let mut cochange = Vec::new();
    let mut by_file = HashMap::<u32, Vec<u32>>::new();
    if !crate::store::cochange::scan(g, None, |a, b, count, weight_x10000| {
        let (a, b) = (pool.put(a), pool.put(b));
        let i = cochange.len() as u32;
        by_file.entry(a).or_default().push(i);
        by_file.entry(b).or_default().push(i);
        cochange.push(CoEntry {
            a,
            b,
            count,
            weight_x10000,
        });
        grow(
            base + pool.mem_bytes()
                + size_of_val(cochange.as_slice())
                + map_bytes(&by_file)
                + cochange.len() * 8,
        )
    })? {
        return Ok(None);
    }
    let co_by_file = freeze(by_file);
    if !grow(base + pool.mem_bytes() + size_of_val(cochange.as_slice()) + index_bytes(&co_by_file))
    {
        return Ok(None);
    }
    Ok(Some(Loaded {
        cochange: cochange.into(),
        co_by_file,
        decl_fps: decls.into(),
        by_body_fp,
        contract_sites: sites.into(),
        contracts_by_key: keys,
        contracts_by_owner: owners,
        has_decls,
    }))
}
impl SideRead for GraphSnapshot {
    fn co_edges(&self, path: &str, visit: &mut dyn FnMut(&str, u32, u16)) -> T3Result<()> {
        let c = &self.csr;
        if let Some(key) = c.find(path)
            && let Some(ids) = c.co_by_file.get(&key)
        {
            for &i in ids {
                let e = &c.cochange[i as usize];
                visit(
                    c.text(if e.a == key { e.b } else { e.a }),
                    e.count,
                    e.weight_x10000,
                );
            }
        }
        Ok(())
    }
    fn snapshot_stale(&self) -> T3Result<bool> {
        Ok(self.status().stale)
    }
    fn complete(&self) -> T3Result<bool> {
        Ok(self.csr.complete)
    }
    fn has_decls(&self) -> T3Result<bool> {
        Ok(self.csr.has_decls)
    }
    fn file_sha(&self, path: &str) -> T3Result<Option<String>> {
        let c = &self.csr;
        Ok(c.find(path)
            .and_then(|k| c.file_shas.get(&k))
            .map(|&(_, sha)| c.text(sha).into()))
    }
    fn declarations(&self, value: &str, symbol: Option<&str>) -> T3Result<Vec<Declaration>> {
        let c = &self.csr;
        let Some(key) = c.find(value) else {
            return Ok(Vec::new());
        };
        let decode = |d: &DeclFpEntry| {
            let s = &c.symbols[d.node as usize];
            let path = c.files[d.file as usize].path_str;
            let string = |id| c.text(id).to_owned();
            Declaration {
                path: string(path),
                name: string(s.name_str),
                qname: string(d.qname_str),
                id: string(s.id_str),
                line: s.line_start,
                sig: (d.sig != NONE).then(|| string(d.sig)),
                body: (d.body != NONE).then(|| string(d.body)),
                sha: string(c.file_shas[&path].1),
            }
        };
        let Some(name) = symbol else {
            return Ok(c
                .by_body_fp
                .get(&key)
                .into_iter()
                .flatten()
                .map(|&i| decode(&c.decl_fps[i as usize]))
                .collect());
        };
        let Some(&(file, _)) = c.file_shas.get(&key) else {
            return Ok(Vec::new());
        };
        let Some(id) = c.find(name) else {
            return Ok(Vec::new());
        };
        let mut qnames = vec![id];
        let lower = name.to_ascii_lowercase();
        let lower_id = if lower == name {
            Some(id)
        } else {
            c.find(&lower)
        };
        if let Some(nodes) = lower_id.and_then(|i| c.by_name_lower.get(&i)) {
            for &node in nodes {
                let s = &c.symbols[node as usize];
                if s.file == file && s.name_str == id {
                    qnames.push(s.qname_str);
                }
            }
        }
        qnames.sort_unstable();
        qnames.dedup();
        let mut results = Vec::new();
        for qname in qnames {
            let first = c
                .decl_fps
                .partition_point(|d| (d.file, d.qname_str) < (file, qname));
            results.extend(
                c.decl_fps[first..]
                    .iter()
                    .take_while(|d| (d.file, d.qname_str) == (file, qname))
                    .map(decode),
            );
        }
        Ok(results)
    }
    fn sites(&self, value: &str, by_owner: bool) -> T3Result<Vec<ContractSiteHit>> {
        let c = &self.csr;
        let index = if by_owner {
            &c.contracts_by_owner
        } else {
            &c.contracts_by_key
        };
        let string = |id| c.text(id).to_owned();
        Ok(c.find(value)
            .and_then(|k| index.get(&k))
            .into_iter()
            .flatten()
            .map(|&i| {
                let d = &c.contract_sites[i as usize];
                ContractSiteHit {
                    rel_path: string(d.path),
                    line: d.line,
                    start_byte: d.start,
                    end_byte: d.end,
                    owner_symbol_id: string(d.owner),
                    owner_qualified_name: string(d.qname),
                    contract_key: string(d.key),
                    role: string(d.role),
                    evidence_kind: string(d.evidence),
                }
            })
            .collect())
    }
    fn resolve(&self, target: &str) -> T3Result<Vec<SymbolHit>> {
        Ok(self
            .csr
            .seeds_limited(target, 65)
            .into_iter()
            .filter_map(|n| self.csr.hit(n))
            .collect())
    }
}
