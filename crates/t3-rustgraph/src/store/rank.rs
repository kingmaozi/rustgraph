//! Offline centrality over the visible scope. Symbol order fixes label tie breaks.
use super::*;

pub(super) struct ColdGraph<'a> {
    pub ids: Vec<&'a str>,
    pub edges: Vec<(&'a str, &'a str, &'a str)>,
}

pub(super) fn compute_and_store_pagerank(
    tx: &Connection,
    wt: &str,
    now: i64,
    full: bool,
    aliases: &InheritedRebindings,
    cold: Option<ColdGraph<'_>>,
) -> T3Result<()> {
    let scope = VisibleScope::with_shares(wt, !wt.is_empty() && !aliases.shared_sources.is_empty());
    let stored;
    let ids = if let Some(graph) = &cold {
        graph.ids.as_slice()
    } else {
        let mut symbols = tx
            .prepare(&format!(
                "SELECT id FROM cg_symbols WHERE {} ORDER BY id",
                scope.symbol_visible("cg_symbols", 1)
            ))
            .map_err(sqlite_err)?;
        stored = symbols
            .query_map([wt], |r| r.get::<_, String>(0))
            .map_err(sqlite_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_err)?;
        &stored.iter().map(String::as_str).collect::<Vec<_>>()
    };
    let mut index: HashMap<&str, u32> = ids.iter().zip(0u32..).map(|(&id, i)| (id, i)).collect();
    // Inherited calls into an overridden file follow the same qualified symbol
    // and kind as the skeleton query. Tombstones have no replacement.

    for (base, target) in &aliases.base_to_overlay {
        if let Some(&i) = index.get(target.as_str()) {
            index.insert(base, i);
        }
    }
    let nodes = ids
        .iter()
        .fold(FNV_OFFSET, |hash, id| feed(hash, id.as_bytes()));
    let (mut xor, mut sum, mut count) = (0u64, 0u64, 0u64);
    let mut fan_in = vec![0u32; ids.len()];
    let mut raw_edges = Vec::new();
    let mut add = |src: &str, dst: &str, kind: &str| {
        let target = index.get(dst).copied();
        // Include overlay rebinding. Sum and count retain duplicate edges
        // even when pairs cancel in XOR, independent of SQLite scan order.
        let hash = [src, dst, kind]
            .iter()
            .fold(FNV_OFFSET, |h, s| feed(h, s.as_bytes()));
        let h = splitmix64(feed(hash, &target.unwrap_or(u32::MAX).to_le_bytes()));
        xor ^= h;
        sum = sum.wrapping_add(h);
        count += 1;
        if let Some(dst) = target {
            fan_in[dst as usize] += 1;
            if kind != "imports"
                && let Some(&src) = index.get(src)
            {
                raw_edges.push((src, dst));
            }
        }
    };
    if let Some(graph) = &cold {
        for &(src, dst, kind) in &graph.edges {
            add(src, dst, kind);
        }
    } else if wt.is_empty() {
        // Base edges dominate a typical database. Read them in row order to avoid
        // random table lookups for every destination in the partial index.
        let mut edges = tx
            .prepare(&format!(
                "SELECT src_symbol_id,dst_symbol_id,edge_kind FROM cg_edges NOT INDEXED
         WHERE dst_symbol_id IS NOT NULL AND {}",
                scope.edge_visible("cg_edges", 1)
            ))
            .map_err(sqlite_err)?;
        let mut rows = edges.query([wt]).map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let (src, dst, kind) = (
                text_field(row, 0)?,
                text_field(row, 1)?,
                text_field(row, 2)?,
            );
            add(src, dst, kind);
        }
    } else {
        let wt_count: i64 = tx
            .query_row(
                "SELECT COUNT(DISTINCT worktree_id) FROM cg_files",
                [],
                |r| r.get(0),
            )
            .map_err(sqlite_err)?;
        if wt_count <= 3 {
            // Single sequential scan avoids idx_cg_edges_dst_id random lookups on linked worktrees.
            let mut edges = tx
                .prepare(
                    "SELECT worktree_id,src_rel_path,src_symbol_id,dst_symbol_id,edge_kind
                     FROM cg_edges NOT INDEXED
                     WHERE dst_symbol_id IS NOT NULL",
                )
                .map_err(sqlite_err)?;
            let mut rows = edges.query([]).map_err(sqlite_err)?;
            let mut last_wt = String::new();
            let mut last_path = String::new();
            let mut last_valid = false;
            let mut last_vis = false;
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                let edge_wt = text_field(row, 0)?;
                let path = text_field(row, 1)?;
                let visible = if last_valid && last_wt == edge_wt && last_path == path {
                    last_vis
                } else {
                    let vis = aliases.is_edge_visible(wt, edge_wt, path);
                    last_wt.clear();
                    last_wt.push_str(edge_wt);
                    last_path.clear();
                    last_path.push_str(path);
                    last_valid = true;
                    last_vis = vis;
                    vis
                };
                if !visible {
                    continue;
                }
                let (src, dst, kind) = (
                    text_field(row, 2)?,
                    text_field(row, 3)?,
                    text_field(row, 4)?,
                );
                add(src, dst, kind);
            }
        } else {
            let mut edges = tx
                .prepare(&format!(
                    "SELECT src_symbol_id,dst_symbol_id,edge_kind FROM cg_edges NOT INDEXED
             WHERE dst_symbol_id IS NOT NULL AND {}",
                    scope.edge_visible("cg_edges", 1)
                ))
                .map_err(sqlite_err)?;
            let mut rows = edges.query([wt]).map_err(sqlite_err)?;
            while let Some(row) = rows.next().map_err(sqlite_err)? {
                let (src, dst, kind) = (
                    text_field(row, 0)?,
                    text_field(row, 1)?,
                    text_field(row, 2)?,
                );
                add(src, dst, kind);
            }
        }
    }
    let key = scope_key("pagerank_graph_hash", wt);
    let fingerprint = format!(
        "{:016x}{:016x}",
        xor ^ splitmix64(nodes),
        sum.wrapping_add(splitmix64(count))
    );
    if !full
        && version_matches(tx, &scope_key("pagerank_version", wt), PAGERANK_VERSION)?
        && version_matches(tx, &key, &fingerprint)?
    {
        return Ok(());
    }
    set_meta(tx, &key, &fingerprint)?;
    let (out_offsets, out_targets) = adjacency(ids.len(), || raw_edges.iter().copied())?;
    drop(raw_edges);
    let ranks = pagerank(&out_offsets, &out_targets);
    let (undir_offsets, undir_targets) = undirected(&out_offsets, &out_targets)?;
    drop((out_offsets, out_targets));
    let labels = communities(&undir_offsets, &undir_targets);
    drop((undir_offsets, undir_targets));
    let mut previous = Vec::new();
    let mut stale = Vec::new();
    if full {
        tx.execute("DELETE FROM cg_pagerank WHERE worktree_id=?1", [wt])
            .map_err(sqlite_err)?;
    } else {
        previous.resize(ids.len(), None);
        let mut stmt = tx
            .prepare(
                "SELECT symbol_id,rank,fan_in,community_id FROM cg_pagerank WHERE worktree_id=?1",
            )
            .map_err(sqlite_err)?;
        let mut rows = stmt.query([wt]).map_err(sqlite_err)?;
        while let Some(row) = rows.next().map_err(sqlite_err)? {
            let key = text_field(row, 0)?;
            // Only real IDs belong to this rank table. Overlay aliases are lookup-only.
            if let Some(&i) = index.get(key)
                && ids[i as usize] == key
            {
                previous[i as usize] = Some((
                    row.get::<_, f64>(1).map_err(sqlite_err)?,
                    row.get::<_, u32>(2).map_err(sqlite_err)?,
                    row.get::<_, i64>(3).map_err(sqlite_err)?,
                ));
            } else {
                stale.push(key.to_owned());
            }
        }
    }
    const BATCH: usize = 64;
    let sql =
        "INTO cg_pagerank(worktree_id,symbol_id,rank,community_id,computed_at_ms,fan_in) VALUES ";
    let mut insert = tx
        .prepare(&format!("INSERT OR REPLACE {sql}(?1,?2,?3,?4,?5,?6)"))
        .map_err(sqlite_err)?;
    let bulk = if full { ids.len() / BATCH * BATCH } else { 0 };
    let mut batch = if bulk > 0 {
        let values = std::iter::repeat_n("(?,?,?,?,?,?)", BATCH)
            .collect::<Vec<_>>()
            .join(",");
        Some(
            tx.prepare(&format!("INSERT {sql}{values}"))
                .map_err(sqlite_err)?,
        )
    } else {
        None
    };
    for (i, id) in ids.iter().enumerate() {
        // Persist the representative's stable identity, not its position in the
        // sorted node vector (one insertion would renumber unrelated communities).
        let community = i64::from_str_radix(ids[labels[i] as usize].get(..15).unwrap_or(""), 16)
            .unwrap_or(i64::from(labels[i]));
        if let Some(Some((rank, count, label))) = previous.get(i).copied()
            && (rank - ranks[i]).abs() <= 1e-6
            && count == fan_in[i]
            && label == community
        {
            continue;
        }
        if i < bulk
            && let Some(stmt) = &mut batch
        {
            for (j, value) in params![wt, id, ranks[i], community, now, fan_in[i]]
                .iter()
                .enumerate()
            {
                stmt.raw_bind_parameter((i % BATCH) * 6 + j + 1, *value)
                    .map_err(sqlite_err)?;
            }
            if (i + 1).is_multiple_of(BATCH) {
                stmt.raw_execute().map_err(sqlite_err)?;
            }
            continue;
        }
        insert
            .execute(params![wt, id, ranks[i], community, now, fan_in[i]])
            .map_err(sqlite_err)?;
    }
    let mut delete = tx
        .prepare("DELETE FROM cg_pagerank WHERE worktree_id=?1 AND symbol_id=?2")
        .map_err(sqlite_err)?;
    for id in stale {
        delete.execute(params![wt, id]).map_err(sqlite_err)?;
    }
    Ok(())
}

const FNV_OFFSET: u64 = 0xcbf29ce484222325;

fn feed(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    (hash ^ 0xff).wrapping_mul(0x100000001b3)
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

// Use bucket ends as backwards scatter cursors. After the second pass
// they are the starts, with no separate cursor allocation.
fn adjacency<I>(n: usize, pairs: impl Fn() -> I) -> T3Result<(Vec<u32>, Vec<u32>)>
where
    I: DoubleEndedIterator<Item = (u32, u32)>,
{
    let mut offsets = vec![0u32; n + 1];
    let overflow = || T3Error::Other("rank adjacency exceeds u32".into());
    for (src, _) in pairs() {
        let count = &mut offsets[src as usize];
        *count = count.checked_add(1).ok_or_else(overflow)?;
    }
    let mut total = 0u32;
    for end in &mut offsets {
        total = total.checked_add(*end).ok_or_else(overflow)?;
        *end = total;
    }
    let mut targets = vec![0; total as usize];
    for (src, dst) in pairs().rev() {
        let cursor = &mut offsets[src as usize];
        *cursor -= 1;
        targets[*cursor as usize] = dst;
    }
    Ok((offsets, targets))
}
fn buckets<'a>(
    offsets: &'a [u32],
    targets: &'a [u32],
) -> impl DoubleEndedIterator<Item = &'a [u32]> + ExactSizeIterator {
    offsets
        .windows(2)
        .map(|w| &targets[w[0] as usize..w[1] as usize])
}
fn undirected(offsets: &[u32], targets: &[u32]) -> T3Result<(Vec<u32>, Vec<u32>)> {
    // All original neighbors precede reverse edges in ascending source order.
    let edges = || {
        buckets(offsets, targets)
            .enumerate()
            .flat_map(|(src, out)| out.iter().map(move |&dst| (src as u32, dst)))
    };
    adjacency(offsets.len() - 1, || {
        edges().chain(edges().map(|(src, dst)| (dst, src)))
    })
}
fn pagerank(offsets: &[u32], targets: &[u32]) -> Vec<f64> {
    let n = offsets.len() - 1;
    if n == 0 {
        return Vec::new();
    }
    let mut rank = vec![1.0 / n as f64; n];
    let mut next = vec![0.0; n];
    let dangling_nodes: Vec<_> = (0..n).filter(|&i| offsets[i] == offsets[i + 1]).collect();
    for _ in 0..30 {
        let dangling: f64 = dangling_nodes.iter().map(|&i| rank[i]).sum();
        next.fill((0.15 + 0.85 * dangling) / n as f64);
        for (out, r) in buckets(offsets, targets).zip(&rank) {
            if !out.is_empty() {
                let share = 0.85 * r / out.len() as f64;
                for &dst in out {
                    next[dst as usize] += share;
                }
            }
        }
        let error: f64 = next.iter().zip(&rank).map(|(a, b)| (a - b).abs()).sum();
        std::mem::swap(&mut rank, &mut next);
        if error < 1e-6 {
            break;
        }
    }
    rank
}

fn communities(offsets: &[u32], targets: &[u32]) -> Vec<u32> {
    let n = offsets.len() - 1;
    let mut labels: Vec<_> = (0u32..).take(n).collect();
    let mut votes = vec![0usize; n];
    for _ in 0..10 {
        let mut changed = false;
        for (i, neighbors) in buckets(offsets, targets).enumerate() {
            let mut winner = labels[i];
            let mut best = 0;
            for &neighbor in neighbors {
                let label = labels[neighbor as usize];
                let count = &mut votes[label as usize];
                *count += 1;
                if *count > best || (*count == best && label < winner) {
                    best = *count;
                    winner = label;
                }
            }
            for &neighbor in neighbors {
                votes[labels[neighbor as usize] as usize] = 0;
            }
            changed |= labels[i] != winner;
            labels[i] = winner;
        }
        if !changed {
            break;
        }
    }
    labels
}
