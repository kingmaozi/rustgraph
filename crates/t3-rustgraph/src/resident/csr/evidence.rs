use super::*;
use crate::{
    context::foundation::{Declaration, SideRead, scan_sites},
    resident::GraphSnapshot,
    schema::has_table,
    types::ContractSiteHit,
};

pub(super) struct DeclFpEntry {
    pub(super) file: u32,
    qname_str: u32,
    start_byte: u32,
    pub(super) node: u32,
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
    pub co_by_file: PackedIndex,
    pub decl_fps: Box<[DeclFpEntry]>,
    pub by_body_fp: PackedIndex,
    pub contract_sites: Box<[SiteEntry]>,
    pub contracts_by_key: PackedIndex,
    pub contracts_by_owner: PackedIndex,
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
    let mut bodies = Vec::new();
    let mut sites = Vec::new();
    let mut keys = Vec::new();
    let mut owners = Vec::new();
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
            if !grow(pool.mem_bytes() + next.len() * 4) {
                return Ok(None);
            }
        }

        let scope_id = g.storage_wt();
        let wt = scope_id.as_str();
        let sql=format!("SELECT d.worktree_id,d.rel_path,d.qname,d.kind,d.start_byte,d.line_start,d.sig_fp,d.body_fp
            FROM cg_decl_facts d WHERE {} AND d.fp_version={}",VisibleScope::for_conn(&g.conn,wt)?.symbol_visible("d",1),crate::extract::DECL_FP_VERSION);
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
            let overlay = !text(r, 0)?.is_empty();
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
                if !grow(pool.mem_bytes() + decls.len() * size_of::<DeclFpEntry>()) {
                    return Ok(None);
                }
                node = next[node as usize];
            }
        }
    }
    decls.sort_unstable_by_key(|d| (d.file, d.qname_str, d.start_byte));
    for (i, d) in decls.iter().enumerate() {
        if d.body != NONE {
            bodies.push((d.body, i as u32));
            if !grow(pool.mem_bytes() + size_of_val(decls.as_slice()) + bodies.len() * 4) {
                return Ok(None);
            }
        }
    }
    let Some(by_body_fp) = pack_pairs(
        bodies,
        pool.mem_bytes() + size_of_val(decls.as_slice()),
        &mut grow,
    ) else {
        return Ok(None);
    };
    let base = size_of_val(decls.as_slice()) + by_body_fp.mem_bytes();
    if !scan_sites(g, None, |s| {
        let key = pool.put(&s.contract_key);
        let owner = pool.put(&s.owner_symbol_id);
        let i = sites.len() as u32;
        keys.push((key, i));
        owners.push((owner, i));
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
        grow(base + pool.mem_bytes() + size_of_val(sites.as_slice()) + sites.len() * 8)
    })? {
        return Ok(None);
    }
    let site_bytes = base + size_of_val(sites.as_slice()) + pool.mem_bytes();
    let Some(keys) = pack_pairs(keys, site_bytes, &mut grow) else {
        return Ok(None);
    };
    let Some(owners) = pack_pairs(owners, site_bytes + keys.mem_bytes(), &mut grow) else {
        return Ok(None);
    };
    let base = base + size_of_val(sites.as_slice()) + keys.mem_bytes() + owners.mem_bytes();
    let mut cochange = Vec::new();
    let mut by_file = Vec::new();
    if !crate::store::cochange::scan(g, None, |a, b, count, weight_x10000| {
        let (a, b) = (pool.put(a), pool.put(b));
        let i = cochange.len() as u32;
        by_file.push((a, i));
        by_file.push((b, i));
        cochange.push(CoEntry {
            a,
            b,
            count,
            weight_x10000,
        });
        grow(base + pool.mem_bytes() + size_of_val(cochange.as_slice()) + cochange.len() * 8)
    })? {
        return Ok(None);
    }
    let Some(co_by_file) = pack_pairs(
        by_file,
        base + pool.mem_bytes() + size_of_val(cochange.as_slice()),
        &mut grow,
    ) else {
        return Ok(None);
    };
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
        if let Some(key) = c.find(path) {
            for &i in c.co_by_file.get(key) {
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
                .get(key)
                .iter()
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
        if let Some(nodes) = lower_id.map(|i| c.by_name_lower.get(i)) {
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
            .map(|k| index.get(k))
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

use super::binary::{Binary, record};
record!(DeclFpEntry, file, qname_str, start_byte, node, sig, body);
record!(
    SiteEntry, path, line, start, end, owner, qname, key, role, evidence
);
record!(CoEntry, a, b, count, weight_x10000);
