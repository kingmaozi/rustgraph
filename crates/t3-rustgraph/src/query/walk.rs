//! Visit in breadth-first order, reserving the result budget for production
//! edges across all depths. Deferred tests can still lead to production nodes.
use super::{EdgeHit, ImpactReport, SymbolHit, module_bucket_for_path};
use std::collections::{BTreeSet, HashSet, VecDeque};

pub(crate) struct Walk<K, V> {
    queue: VecDeque<(K, V, u32)>,
    visited: HashSet<K>,
    tests: Vec<(Option<(K, V)>, EdgeHit)>,
    deferred: Vec<EdgeHit>,
    results: Vec<EdgeHit>,
    limit: usize,
    pub truncated: bool,
}
impl<K: Clone + Eq + std::hash::Hash, V> Walk<K, V> {
    pub fn new(limit: usize) -> Self {
        Self {
            queue: VecDeque::new(),
            visited: HashSet::new(),
            tests: vec![],
            deferred: vec![],
            results: vec![],
            limit: limit.max(1),
            truncated: false,
        }
    }
    pub fn seed(&mut self, id: K, v: V) {
        self.visited.insert(id.clone());
        self.queue.push_back((id, v, 0));
    }
    pub fn member(&mut self, id: K, v: V) {
        if self.visited.insert(id.clone()) {
            self.queue.push_front((id, v, 0));
        }
    }
    pub fn count(&self) -> usize {
        self.visited.len()
    }
    pub fn pop(&mut self, max: u32) -> Option<(K, V, u32)> {
        let row = self.queue.pop_front()?;
        if self.results.len() >= self.limit {
            self.truncated = true;
            return None;
        }
        (row.2 < max).then_some(row)
    }
    fn add(&mut self, next: Option<(K, V)>, edge: EdgeHit) {
        if let Some((id, v)) = next
            && self.visited.insert(id.clone())
        {
            self.queue.push_back((id, v, edge.depth));
        }
        self.results.push(edge);
    }
    pub fn push(&mut self, next: Option<(K, V)>, edge: EdgeHit, test: bool) -> bool {
        if test {
            if self.tests.len() + self.deferred.len() < self.limit - self.results.len() {
                self.tests.push((next, edge));
            }
            return false;
        }
        self.add(next, edge);
        self.truncated |= self.results.len() >= self.limit;
        self.results.len() >= self.limit
    }
    pub fn finish_layer(&mut self, depth: u32) {
        if !self.tests.is_empty() && self.queue.front().is_none_or(|v| v.2 != depth) {
            for (next, edge) in std::mem::take(&mut self.tests)
                .into_iter()
                .take(self.limit - self.results.len())
            {
                if let Some((id, v)) = next
                    && self.visited.insert(id.clone())
                {
                    self.queue.push_back((id, v, edge.depth));
                }
                self.deferred.push(edge);
            }
        }
    }
    pub fn finish(mut self) -> (Vec<EdgeHit>, bool) {
        let room = self.limit - self.results.len();
        self.truncated |= self.deferred.len() > room;
        self.results.extend(self.deferred.into_iter().take(room));
        (self.results, self.truncated)
    }
}
pub(crate) fn follows(name: &str, path: &str, kind: &str, depth: u32) -> bool {
    name != path
        && (depth == 0
            || matches!(
                kind,
                "calls" | "extends" | "implements" | "rpc_dispatch" | "route_handler"
            ))
}
pub(crate) fn is_type(k: &str) -> bool {
    matches!(k, "struct" | "class" | "enum" | "trait" | "interface")
}
pub(crate) fn report(
    target: &str,
    depth: u32,
    matched_symbols: Vec<SymbolHit>,
    affected_symbols: Vec<EdgeHit>,
) -> ImpactReport {
    let files: BTreeSet<_> = matched_symbols
        .iter()
        .map(|s| s.rel_path.clone())
        .chain(affected_symbols.iter().map(|e| e.src_rel_path.clone()))
        .filter(|p| !p.is_empty())
        .collect();
    let modules: BTreeSet<_> = files.iter().map(|p| module_bucket_for_path(p)).collect();
    let risk = if files.len() >= 8 || modules.len() >= 4 || affected_symbols.len() >= 20 {
        "high"
    } else if files.len() >= 3 || modules.len() >= 2 || affected_symbols.len() >= 6 {
        "medium"
    } else {
        "low"
    };
    ImpactReport {
        target: target.trim().to_owned(),
        max_depth: depth,
        risk_level: risk.to_owned(),
        matched_symbols,
        affected_symbols,
        affected_files: files.into_iter().collect(),
        affected_modules: modules.into_iter().collect(),
    }
}

#[test]
fn full_layer_prefers_production_and_deduplicates_nodes() {
    let mut w = Walk::new(2);
    w.seed(1, ());
    w.seed(2, ());
    let edge = || EdgeHit {
        depth: 1,
        edge_kind: "calls".into(),
        src_symbol_id: String::new(),
        src_name: String::new(),
        src_rel_path: String::new(),
        dst_name: String::new(),
        dst_symbol_id: None,
        dst_rel_path: None,
        line: 1,
        confidence: 1.,
    };
    assert_eq!(w.pop(2), Some((1, (), 0)));
    assert!(!w.push(Some((3, ())), edge(), true));
    w.finish_layer(0);
    assert!(w.results.is_empty());
    assert_eq!(w.pop(2), Some((2, (), 0)));
    assert!(!w.push(Some((4, ())), edge(), false));
    assert!(w.push(Some((4, ())), edge(), false));
    w.finish_layer(0);
    assert!(w.truncated && w.visited.contains(&4) && !w.visited.contains(&3));
    assert_eq!(w.queue.len(), 1);
}
