//! A disposable accelerator. The pinned SQLite transaction is authoritative.
use super::{binary::Binary, *};
use crate::resident::snapshot::ResidentStamp;
use t3_core::SafePathGuard;
// Use the same accelerated digest as source stamps. The disposable v1
// cache falls back to SQLite until the next writable publish.
const DIGEST_BYTES: usize = 64;

const NAME: &str = "graph.csr.bin";
const MAGIC: &[u8; 8] = b"RGCSR\x02\0\0";

pub(in crate::resident) fn header(
    g: &RustGraph,
    stamp: &ResidentStamp,
    counts: (u32, u32, usize),
    features: (bool, bool, bool),
) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(g.db_path()).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut out = MAGIC.to_vec();
    let key =
        serde_json::to_vec(&(stamp, counts, features, meta.len(), meta.modified().ok()?)).ok()?;
    key.len().put(&mut out);
    out.extend(key);
    Some(out)
}

pub(in crate::resident) fn read(
    g: &RustGraph,
    header: &[u8],
    max: usize,
    grow: &mut impl FnMut(usize) -> bool,
) -> Option<Loaded> {
    let guard = SafePathGuard::open_existing_dir_no_follow(g.db_path().parent()?).ok()?;
    let bytes = guard.read_regular_limited(NAME.as_ref(), max as u64).ok()?;
    let (body, hash) = bytes.split_at_checked(bytes.len().checked_sub(DIGEST_BYTES)?)?;
    let mut input = body.strip_prefix(header)?;
    if t3_core::sha256_hex(body).as_bytes() != hash || !grow(usize::get(&mut input)?) {
        return None;
    }
    let value = Loaded::get(&mut input)?;
    (input.is_empty() && value.valid()).then_some(value)
}

pub(in crate::resident) fn publish(dir: &SafePathGuard, mut header: Vec<u8>, value: &Loaded) {
    let bytes = value.csr.bytes();
    header.reserve(bytes);
    bytes.put(&mut header);
    value.put(&mut header);

    header.extend_from_slice(t3_core::sha256_hex(&header).as_bytes());

    let _ = dir.atomic_cache_0600(NAME, &header);
}

impl Loaded {
    fn valid(&self) -> bool {
        let c = &self.csr;
        let files = c.files.len();
        let nodes = c.symbols.len();
        let edges = c.edges.len();
        let offsets = |v: &[u32], n: usize| {
            v.len() == nodes + 1 && v.last().is_some_and(|&x| x as usize <= n) && v.is_sorted()
        };
        let within = |v: &[u32], n: usize| v.iter().all(|&i| (i as usize) < n);
        let index = |m: &PackedIndex, n: usize| {
            m.map
                .values()
                .all(|&(a, b)| a <= b && b as usize <= m.data.len())
                && within(&m.data, n)
        };
        files == self.file_sizes.len()
            && self.dup_groups.iter().all(|(_, ids)| within(ids, nodes))
            && c.files.iter().enumerate().all(|(i, f)| {
                c.file_shas
                    .get(&f.path_str)
                    .is_some_and(|&(id, _)| id as usize == i)
            })
            && c.decl_fps
                .iter()
                .all(|d| (d.node as usize) < nodes && (d.file as usize) < files)
            && index(&c.heritage_children, nodes)
            && index(&c.test_imports_by_dst, files)
            && c.reexport_files.iter().all(|i| c.file_shas.contains_key(i))
            && c.pool.offsets.is_sorted()
            && c.pool
                .offsets
                .last()
                .is_some_and(|&n| n as usize == c.pool.data.len())
            && c.pool
                .offsets
                .iter()
                .all(|&n| c.pool.data.is_char_boundary(n as usize))
            && c.corpus_size >= nodes
            && c.avg_length.is_finite()
            && nodes == c.doc_lengths.len()
            && offsets(&c.outgoing_offsets, edges)
            && offsets(&c.incoming_offsets, c.incoming_edge_ids.len())
            && within(&c.incoming_edge_ids, edges)
            && within(&c.by_id, nodes)
            && within(&c.reexport_edges, edges)
            && c.symbols.iter().all(|s| (s.file as usize) < files)
            && c.edges.iter().all(|e| {
                (e.src_file as usize) < files
                    && [e.src_node, e.dst_node_or_none]
                        .into_iter()
                        .all(|n| n == NONE || (n as usize) < nodes)
            })
            && [
                &c.by_name_lower,
                &c.by_qname_lower,
                &c.by_token,
                &c.by_file,
                &c.postings,
            ]
            .iter()
            .all(|m| index(m, nodes))
            && [&c.unresolved_by_dst_name, &c.by_destination]
                .iter()
                .all(|m| index(m, edges))
            && index(&c.by_body_fp, c.decl_fps.len())
            && index(&c.contracts_by_key, c.contract_sites.len())
            && index(&c.contracts_by_owner, c.contract_sites.len())
            && index(&c.co_by_file, c.cochange.len())
    }
}

#[test]
fn exact_generation_hit_and_same_count_replacement() -> Result<(), Box<dyn std::error::Error>> {
    use std::fs;
    let tmp = std::env::temp_dir().join(format!("cache-generation-{}", std::process::id()));
    let root = tmp.join("repo");
    fs::create_dir_all(&root)?;
    let id = t3_core::VerifiedProjectIdentity::bind(&root)?;
    let hub = tmp.join("hub");
    let check = |g: &RustGraph| -> Result<bool, Box<dyn std::error::Error>> {
        let stamp = ResidentStamp::load(g)?;
        let s = g.status()?;
        let key = header(
            g,
            &stamp,
            (s.file_count, s.symbol_count, s.edge_count as usize),
            crate::store::side_table_capabilities(&g.conn, "")?,
        )
        .ok_or("header")?;
        Ok(read(g, &key, 90_000_000, &mut |_| true).is_some())
    };
    fs::write(root.join("lib.rs"), "pub fn alpha() { alpha(); }\n")?;
    RustGraph::open_or_sync(&hub, &id)?;
    let g = RustGraph::open_readonly_offline(&hub, &id)?.ok_or("graph")?;
    let bin = g.db_path().with_file_name(NAME);
    assert!(check(&g)?);
    let old = fs::read(&bin)?;
    fs::write(root.join("lib.rs"), "pub fn bravo() { bravo(); }\n")?;
    RustGraph::open_or_sync(&hub, &id)?;
    assert!(check(&g)?);
    fs::write(&bin, &old)?;
    assert!(!check(&g)?);
    let s = g
        .build_resident_snapshot(&crate::resident::MemoryBudget::default())?
        .ok_or("snapshot")?;
    assert_eq!(s.search("bravo", None, None, 1).len(), 1);
    assert_eq!(fs::read(&bin)?, old);
    drop(g);
    fs::remove_dir_all(tmp)?;
    Ok(())
}
