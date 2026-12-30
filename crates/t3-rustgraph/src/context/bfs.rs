use super::*;
use crate::types::*;

// A single deterministic witness per adjacent symbol suffices for shortest paths.
// Keep at most limit distinct neighbors even for a very high fan-in hub.
#[derive(Default)]
pub(crate) struct Neighbors(HashMap<String, BTreeMap<String, EdgeHit>>);
impl Neighbors {
    pub(crate) fn add(&mut self, key: &str, next: &str, edge: EdgeHit, limit: usize) {
        let list = self.0.entry(key.into()).or_default();
        if list.len() >= limit
            && list
                .last_key_value()
                .is_some_and(|(last, _)| last.as_str() < next)
        {
            return;
        }
        if let Some(old) = list.get_mut(next) {
            if (&edge.edge_kind, edge.line, &edge.dst_name)
                < (&old.edge_kind, old.line, &old.dst_name)
            {
                *old = edge;
            }
        } else {
            list.insert(next.into(), edge);
            if list.len() > limit {
                list.pop_last();
            }
        }
    }
    pub(crate) fn finish(self) -> HashMap<String, Vec<EdgeHit>> {
        self.0
            .into_iter()
            .map(|(k, v)| (k, v.into_values().collect()))
            .collect()
    }
}
/// Layer-synchronous traversal. Every bit moves exactly once through each reached node.
pub fn multi_source_bfs(
    view: ContextView<'_>,
    req: &MultiSeedRequest,
) -> T3Result<MultiSeedTraversal> {
    with_adapter(view, |a| {
        let mut result = MultiSeedTraversal {
            seeds: Vec::new(),
            nodes: Vec::new(),
            evidence_edges: Vec::new(),
            contract_peers: Vec::new(),
            truncated_seed_mask: 0,
            seeds_truncated: false,
        };
        let cap = req.max_nodes.clamp(1, 16384);
        let mut positions = HashMap::new();
        let mut frontier = BTreeMap::new();
        let mut seen = HashSet::new();
        'targets: for target in &req.targets {
            for s in a.resolve(target.trim())? {
                if !seen.insert(s.id.clone()) {
                    continue;
                }
                if result.seeds.len() == 64 {
                    result.seeds_truncated = true;
                    break 'targets;
                }
                let bit = 1u64 << result.seeds.len();
                if result.nodes.len() == cap {
                    result.truncated_seed_mask |= bit;
                } else {
                    positions.insert(s.id.clone(), result.nodes.len());
                    result.nodes.push(MultiSeedNode {
                        symbol_id: s.id.clone(),
                        qualified_name: s.qualified_name.clone(),
                        rel_path: s.rel_path.clone(),
                        seed_mask: bit,
                        min_depth: 0,
                    });
                    frontier.insert(s.id.clone(), bit);
                }
                result.seeds.push(s);
            }
        }
        let max_depth = req.max_depth.clamp(1, 4);
        // Inspect one more frontier to distinguish an exhausted graph from a depth cutoff.
        for depth in 1..=max_depth + 1 {
            if frontier.is_empty() {
                break;
            }
            let ids: Vec<_> = frontier.keys().cloned().collect();
            let mut next = BTreeMap::new();
            // A full 64-seed frontier fits one statement at the default limit.
            // Chunk larger layers to bound temporary edge storage.
            const MAX_BATCH_EDGES: usize = 64 * (2048 + 1);
            for chunk in ids.chunks((MAX_BATCH_EDGES / (cap + 1)).max(1)) {
                let mut batch = a.batch_neighbors(chunk, req.incoming, cap + 1)?;
                for id in chunk {
                    let bits = frontier[id];
                    for mut edge in batch.remove(id).unwrap_or_default() {
                        let (dest, name, path) = if req.incoming {
                            (&edge.src_symbol_id, &edge.src_name, &edge.src_rel_path)
                        } else if let (Some(dst), Some(path)) =
                            (&edge.dst_symbol_id, &edge.dst_rel_path)
                        {
                            (dst, &edge.dst_name, path)
                        } else {
                            continue;
                        };
                        let pos = positions.get(dest).copied();
                        let fresh = bits & !pos.map_or(0, |i| result.nodes[i].seed_mask);
                        if fresh == 0 {
                            continue;
                        }
                        if depth > max_depth || (pos.is_none() && result.nodes.len() >= cap) {
                            result.truncated_seed_mask |= fresh;
                            continue;
                        }
                        let i = pos.unwrap_or_else(|| {
                            let i = result.nodes.len();
                            positions.insert(dest.clone(), i);
                            result.nodes.push(MultiSeedNode {
                                symbol_id: dest.clone(),
                                qualified_name: name.clone(),
                                rel_path: path.clone(),
                                seed_mask: 0,
                                min_depth: depth,
                            });
                            i
                        });
                        result.nodes[i].seed_mask |= fresh;
                        *next.entry(dest.clone()).or_default() |= fresh;
                        edge.depth = depth;
                        let mut left = fresh;
                        while left != 0 {
                            result.evidence_edges.push(SeedPathEdge {
                                seed_index: left.trailing_zeros() as u8,
                                depth,
                                edge: edge.clone(),
                            });
                            left &= left - 1;
                        }
                    }
                }
            }
            frontier = next;
        }
        if req.include_contract_peers {
            let mut out = BTreeSet::new();
            let source_role = if req.incoming { "provider" } else { "consumer" };
            for n in &result.nodes {
                foundation::peers(a, &n.symbol_id, Some(source_role), &mut out)?;
            }
            result.contract_peers = out.into_iter().collect();
        }
        Ok(result)
    })
}
