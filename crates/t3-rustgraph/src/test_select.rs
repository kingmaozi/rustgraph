use super::*;
use crate::MultiSeedRequest;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TestCostEntry {
    pub rel_path: String,
    #[serde(default)]
    pub test_symbol: Option<String>,
    pub avg_duration_ms: u32,
    #[serde(default)]
    pub recent_failures: u32,
    #[serde(default)]
    pub covered_paths: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TestCostProfile {
    #[serde(default)]
    pub entries: Vec<TestCostEntry>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedTest {
    pub rel_path: String,
    pub test_symbol: Option<String>,
    pub covered_obligation_ids: Vec<String>,
    pub evidence_reason: String,
    pub estimated_ms: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ObligationTestPlan {
    pub mode: String,
    pub escalation_reason: Option<String>,
    pub selected_tests: Vec<SelectedTest>,
    pub covered_obligation_ids: Vec<String>,
    pub uncovered_obligation_ids: Vec<String>,
    pub modules: Vec<String>,
}

type Key = (String, Option<String>);
#[derive(Clone, Copy)]
enum Signal {
    Direct,
    Transitive,
    Profile,
    Import,
    InFile,
    Cochange,
    Fallback,
}
struct Candidate {
    bits: Vec<u64>,
    rank: u8,
    direct: Vec<u64>,
    transitive: Vec<u64>,
    import: Vec<u64>,
    profile: Vec<u64>,
    in_file: Vec<u64>,
    cochange: Vec<u64>,
    cost: u32,
    failures: u32,
}
impl Candidate {
    fn new(n: usize) -> Self {
        let bits = vec![0; n.div_ceil(64)];
        Self {
            rank: 0,
            direct: bits.clone(),
            transitive: bits.clone(),
            import: bits.clone(),
            profile: bits.clone(),
            in_file: bits.clone(),
            cochange: bits.clone(),
            bits,
            cost: 100,
            failures: 0,
        }
    }
    fn mark(&mut self, i: usize, signal: Signal) {
        let mask = 1u64 << (i % 64);
        self.bits[i / 64] |= mask;
        let dst = match signal {
            Signal::Direct => &mut self.direct,
            Signal::Transitive => &mut self.transitive,
            Signal::Profile => &mut self.profile,
            Signal::Import => &mut self.import,
            Signal::InFile => &mut self.in_file,
            Signal::Cochange => &mut self.cochange,
            Signal::Fallback => return,
        };
        dst[i / 64] |= mask;
    }
    fn max_strength(&self) -> u8 {
        if self.direct.iter().any(|&v| v != 0) {
            10
        } else if self.transitive.iter().any(|&v| v != 0) {
            6
        } else if self.profile.iter().any(|&v| v != 0) {
            5
        } else if self.import.iter().any(|&v| v != 0) {
            4
        } else if self.in_file.iter().any(|&v| v != 0) {
            3
        } else if self.cochange.iter().any(|&v| v != 0) {
            2
        } else {
            1
        }
    }
    fn reason(&self) -> &'static str {
        if self.direct.iter().any(|&v| v != 0) {
            "direct_call"
        } else if self.transitive.iter().any(|&v| v != 0) {
            "transitive_call"
        } else if self.profile.iter().any(|&v| v != 0) {
            "profile_coverage"
        } else if self.import.iter().any(|&v| v != 0) {
            "test_import"
        } else if self.in_file.iter().any(|&v| v != 0) {
            "in_file_test"
        } else if self.cochange.iter().any(|&v| v != 0) {
            "cochange_test"
        } else {
            "module_or_stem"
        }
    }
    fn gain(&self, covered: &[u64], obs: &[ChangeObligation]) -> u128 {
        let mut gain = 0u128;
        for (j, word) in self.bits.iter().enumerate() {
            let mut fresh = word & !covered[j];
            while fresh != 0 {
                let i = j * 64 + fresh.trailing_zeros() as usize;
                let bit = 1 << (i % 64);
                let strength = if self.direct[j] & bit != 0 {
                    10
                } else if self.transitive[j] & bit != 0 {
                    6
                } else if self.profile[j] & bit != 0 {
                    5
                } else if self.import[j] & bit != 0 {
                    4
                } else if self.in_file[j] & bit != 0 || self.cochange[j] & bit != 0 {
                    3
                } else {
                    1
                };
                gain +=
                    strength * u128::from(obs.get(i).map_or(1, |o| obligations::rank(&o.priority)));
                fresh &= fresh - 1;
            }
        }
        gain * (1 + u128::from(self.failures.min(10)))
    }
}
fn set(bits: &[u64], i: usize) -> bool {
    bits[i / 64] & (1 << (i % 64)) != 0
}
fn test_stem(path: &str) -> &str {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
}
fn strip_suffix(stem: &str) -> Option<&str> {
    [
        "Test", "Tests", "Spec", "Specs", "_test", "-test", ".test", ".spec", "_tests", "-tests",
        ".tests",
    ]
    .into_iter()
    .find_map(|suffix| stem.strip_suffix(suffix))
}
fn extension(path: &str) -> String {
    path.rsplit_once('.')
        .map_or_else(String::new, |(_, ext)| ext.to_ascii_lowercase())
}
pub(crate) fn is_test_path(path: &str) -> bool {
    if is_test_rel_path(path) {
        return true;
    }
    let stem = test_stem(path);
    let lower_stem = stem.to_ascii_lowercase();
    match extension(path).as_str() {
        "kts" => {
            lower_stem == "test"
                || lower_stem == "tests"
                || stem.ends_with("Test")
                || stem.ends_with("Tests")
                || ["_test", "_tests", "-test", "-tests", ".test", ".tests"]
                    .iter()
                    .any(|s| lower_stem.ends_with(s))
        }
        "js" | "ts" | "tsx" | "jsx" | "cjs" | "mjs" | "mts" | "cts" => {
            let lower_path = path.to_ascii_lowercase();
            let has_test_dir = lower_path
                .rsplit('/')
                .skip(1)
                .any(|seg| matches!(seg, "scripts" | "test" | "tests" | "__tests__"));
            let has_contract_dir = lower_path
                .rsplit('/')
                .skip(1)
                .any(|seg| matches!(seg, "scripts" | "test" | "tests"));
            ["-test", "-tests", "_tests", ".tests"]
                .iter()
                .any(|s| lower_stem.ends_with(s))
                || ((lower_stem.starts_with("test-") || lower_stem.starts_with("test_"))
                    && (has_test_dir || !path.contains('/')))
                || (lower_stem.contains("contract") && has_contract_dir)
        }
        _ => false,
    }
}
fn matches_stem(test: &str, lower: &str, stem: &str) -> bool {
    if stem.is_empty() {
        return false;
    }
    let name = test_stem(test);
    let base = name
        .strip_prefix("test_")
        .or_else(|| name.strip_prefix("tests_"))
        .unwrap_or(name);
    if base.eq_ignore_ascii_case(stem)
        || strip_suffix(base).is_some_and(|b| b.eq_ignore_ascii_case(stem))
    {
        return true;
    }
    stem.len() >= 3
        && lower.match_indices(stem).any(|(pos, _)| {
            let left = lower[..pos].chars().next_back();
            let right = lower[pos + stem.len()..].chars().next();
            !left.is_some_and(char::is_alphanumeric) && !right.is_some_and(char::is_alphanumeric)
        })
}
fn named_test(path: &str, name: &str) -> bool {
    let n = name.rsplit("::").next().unwrap_or(name);
    let n = n.rsplit('.').next().unwrap_or(n);
    let ext = extension(path);
    if ext == "rs" {
        return n.starts_with("test_") || n.ends_with("_test") || n.starts_with("regression_");
    }
    if !is_test_path(path) {
        return false;
    }
    let test_prefix = n
        .strip_prefix("test")
        .is_some_and(|tail| tail.starts_with(|c: char| c == '_' || c.is_ascii_uppercase()));
    match ext.as_str() {
        "go" => {
            test_stem(path).ends_with("_test")
                && ["Test", "Benchmark", "Fuzz", "Example"]
                    .iter()
                    .any(|prefix| {
                        n.strip_prefix(prefix)
                            .is_some_and(|tail| !tail.starts_with(|c: char| c.is_ascii_lowercase()))
                    })
        }
        "py" => n.starts_with("test_"),
        "js" | "ts" | "tsx" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => {
            matches!(n, "test" | "it") || test_prefix
        }
        "java" | "kt" | "kts" => {
            test_prefix || n.ends_with("_test") || (n.ends_with("Test") && n != test_stem(path))
        }
        "swift" => test_prefix,
        _ => false,
    }
}
fn test_name_rank(path: &str, name: &str) -> u8 {
    if named_test(path, name) {
        return 2;
    }
    if extension(path) != "rs"
        || !is_test_path(path)
        || name.contains("::")
        || matches!(
            name,
            "new"
                | "drop"
                | "default"
                | "main"
                | "setup"
                | "teardown"
                | "helper"
                | "write"
                | "read"
                | "put"
                | "git"
                | "init"
                | "commit"
                | "sync"
                | "run"
                | "cmd"
                | "cli"
                | "open"
                | "build"
                | "make"
                | "create"
                | "fixture"
                | "repo"
                | "check"
                | "range"
                | "state"
                | "temp"
                | "cleanup"
                | "reset"
                | "v"
                | "hub"
                | "root"
                | "err"
                | "hit"
                | "absent"
                | "snapshot"
                | "clean"
                | "scalar"
                | "pair"
                | "linked"
                | "branch"
                | "hubs"
                | "downgrade"
                | "token"
                | "complete"
                | "to_json"
                | "assert_camel_keys"
        )
    {
        return 0;
    }
    1
}

pub(crate) fn test_attribute(signature: &str) -> bool {
    [
        "#[test]",
        "#[tokio::test]",
        "#[tokio::test(",
        "#[rstest]",
        "#[rstest(",
        "#[rstest::rstest",
        "#[async_std::test",
        "#[actix_rt::test",
        "#[sqlx::test",
        "#[wasm_bindgen_test",
        "#[test_case(",
        "#[test_case]",
        "@Test",
    ]
    .iter()
    .any(|attr| signature.contains(attr))
}
#[derive(Default)]
struct TestRanks {
    annotated: HashMap<String, HashSet<String>>,
}
impl TestRanks {
    fn rank(&mut self, a: &dyn ContextAdapter, e: &EdgeHit) -> T3Result<Option<u8>> {
        let path = &e.src_rel_path;
        let test_file = is_test_path(path);
        let rust = extension(path) == "rs";
        if !test_file && !rust {
            return Ok(None);
        }
        let mut rank = test_name_rank(path, &e.src_name);
        if rank < 2 && (rust || matches!(extension(path).as_str(), "java" | "kt" | "kts")) {
            if !self.annotated.contains_key(path) {
                let ids = a.annotated_tests(path)?;
                self.annotated.insert(path.clone(), ids);
            }
            if self.annotated[path].contains(&e.src_symbol_id) {
                rank = 2;
            }
        }
        Ok((test_file || rank == 2).then_some(rank))
    }
}
/// Greedy weighted set cover. Changed files without obligations receive internal
/// coverage bits so a standalone file change can still select direct tests.
pub fn select_minimal_tests(
    view: ContextView<'_>,
    obligations: &[ChangeObligation],
    changed_files: &[String],
    profile: Option<&TestCostProfile>,
    max_tests: usize,
) -> T3Result<ObligationTestPlan> {
    select(view, obligations, changed_files, profile, max_tests, None)
}
pub(super) fn select(
    view: ContextView<'_>,
    obligations: &[ChangeObligation],
    changed_files: &[String],
    profile: Option<&TestCostProfile>,
    max_tests: usize,
    walk: Option<&crate::MultiSeedTraversal>,
) -> T3Result<ObligationTestPlan> {
    let _pin = pin(view)?;
    let mut paths = BTreeMap::<&str, BTreeSet<usize>>::new();
    let norm_obligations: Vec<_> = obligations
        .iter()
        .map(|o| {
            (
                normalize_rel_path(&o.source_path),
                normalize_rel_path(&o.target_path),
            )
        })
        .collect();
    for (i, (source, target)) in norm_obligations.iter().enumerate() {
        for p in [source, target].into_iter().filter(|p| !p.is_empty()) {
            paths.entry(p).or_default().insert(i);
        }
    }
    let changed_files: Vec<_> = changed_files
        .iter()
        .map(|p| normalize_rel_path(p))
        .filter(|p| !p.is_empty())
        .collect();
    let mut n = obligations.len();
    for file in &changed_files {
        paths.entry(file).or_insert_with(|| {
            n += 1;
            BTreeSet::from([n - 1])
        });
    }
    let mut candidates = BTreeMap::<Key, Candidate>::new();
    let mut targets = BTreeMap::<String, BTreeSet<usize>>::new();
    with_adapter(view, |a| {
        if let Some(walk) = walk {
            for seed in &walk.seeds {
                if let Some(indices) = paths.get(seed.rel_path.as_str()) {
                    targets.insert(seed.id.clone(), indices.clone());
                }
            }
        } else {
            for (&path, indices) in &paths {
                for s in a.symbols_in_file(path)? {
                    for &i in indices {
                        if let Some(o) = obligations.get(i) {
                            let matches = |x: &String| x == &s.name || x == &s.qualified_name;
                            if !(norm_obligations[i].0 == path && matches(&o.source_symbol)
                                || norm_obligations[i].1 == path
                                    && o.target_symbol.as_ref().is_some_and(matches))
                            {
                                continue;
                            }
                        }
                        targets.entry(s.id.clone()).or_default().insert(i);
                    }
                }
            }
        }
        let fallback_paths: Vec<_> = paths
            .iter()
            .map(|(&path, indices)| {
                (
                    path,
                    indices,
                    is_test_path(path),
                    module_bucket_for_path(path),
                    file_stem_lower(path),
                )
            })
            .collect();
        for (test, _) in a.file_languages()? {
            if !is_test_path(&test) {
                continue;
            }
            let module = module_bucket_for_path(&test);
            let lower = test.to_ascii_lowercase();
            let module_match = !matches!(
                module.as_str(),
                "root" | "tests" | "test" | "__tests__" | "spec"
            );
            for &(path, indices, is_test, ref bucket, ref stem) in &fallback_paths {
                let fallback = if is_test {
                    test == path
                } else {
                    (module_match && bucket == &module) || matches_stem(&test, &lower, stem)
                };
                if fallback {
                    let c = candidates
                        .entry((test.clone(), None))
                        .or_insert_with(|| Candidate::new(n));
                    for &i in indices {
                        c.mark(i, Signal::Fallback);
                    }
                }
            }
        }
        let mut imports: BTreeMap<String, BTreeSet<usize>> = paths
            .iter()
            .filter(|(p, _)| !is_test_path(p))
            .map(|(&p, indices)| (p.to_owned(), indices.clone()))
            .collect();
        let mut ranks = TestRanks::default();
        let mut collect = |bfs: &crate::MultiSeedTraversal| -> T3Result<()> {
            for node in bfs
                .nodes
                .iter()
                .filter(|n| n.min_depth == 1 && !is_test_path(&n.rel_path))
            {
                let mut mask = node.seed_mask;
                while mask != 0 {
                    if let Some(indices) =
                        targets.get(&bfs.seeds[mask.trailing_zeros() as usize].id)
                    {
                        imports
                            .entry(node.rel_path.clone())
                            .or_default()
                            .extend(indices);
                    }
                    mask &= mask - 1;
                }
            }
            // BFS appends layers in order. Walk back from real tests before scoring
            // their helpers, keeping witnesses separate for each originating seed.
            let mut by_symbol = HashMap::new();
            let mut reached_rank = HashMap::<_, u8>::new();
            let mut unresolved_rank = HashMap::<_, u8>::new();
            for w in bfs.evidence_edges.iter().rev().filter(|w| w.depth >= 1) {
                let e = &w.edge;
                let Some(indices) = targets.get(&bfs.seeds[w.seed_index as usize].id) else {
                    continue;
                };
                let rank = match by_symbol.entry(e.src_symbol_id.as_str()) {
                    std::collections::hash_map::Entry::Occupied(v) => *v.get(),
                    std::collections::hash_map::Entry::Vacant(v) => *v.insert(ranks.rank(a, e)?),
                };
                let Some(rank) = rank else {
                    continue;
                };
                let reached = reached_rank
                    .get(&(w.seed_index, e.src_symbol_id.as_str()))
                    .copied()
                    .unwrap_or(0)
                    .max(
                        unresolved_rank
                            .get(&(w.seed_index, e.src_rel_path.as_str(), e.src_name.as_str()))
                            .copied()
                            .unwrap_or(0),
                    );
                let helper = rank < 2 && ((rank == 0 && reached >= 1) || reached == 2);
                let propagated = rank.max(reached);
                if w.depth >= 2 && propagated > 0 {
                    if let Some(dst) = &e.dst_symbol_id {
                        let entry = reached_rank
                            .entry((w.seed_index, dst.as_str()))
                            .or_insert(0);
                        *entry = (*entry).max(propagated);
                    } else {
                        let entry = unresolved_rank
                            .entry((w.seed_index, e.src_rel_path.as_str(), e.dst_name.as_str()))
                            .or_insert(0);
                        *entry = (*entry).max(propagated);
                    }
                }
                if helper {
                    continue;
                }
                let c = candidates
                    .entry((e.src_rel_path.clone(), Some(e.src_name.clone())))
                    .or_insert_with(|| Candidate::new(n));
                c.rank = c.rank.max(rank);
                for &i in indices {
                    c.mark(
                        i,
                        if w.depth == 1 {
                            Signal::Direct
                        } else {
                            Signal::Transitive
                        },
                    );
                }
            }
            Ok(())
        };
        if let Some(walk) = walk {
            collect(walk)?;
        } else {
            for chunk in targets.keys().cloned().collect::<Vec<_>>().chunks(64) {
                collect(&multi_source_bfs(
                    view,
                    &MultiSeedRequest {
                        targets: chunk.to_vec(),
                        incoming: true,
                        max_depth: 4,
                        max_nodes: 16384,
                        include_contract_peers: false,
                    },
                )?)?;
            }
        }
        for (&path, indices) in &paths {
            if is_test_path(path) {
                continue;
            }
            let annotated = a.annotated_tests(path)?;
            if annotated.is_empty() {
                continue;
            }
            for s in a.symbols_in_file(path)? {
                if annotated.contains(&s.id) {
                    let c = candidates
                        .entry((path.to_owned(), Some(s.qualified_name)))
                        .or_insert_with(|| Candidate::new(n));
                    c.rank = c.rank.max(2);
                    for &i in indices {
                        c.mark(i, Signal::InFile);
                    }
                }
            }
        }
        for (path, dst) in
            a.test_importers(&imports.keys().map(String::as_str).collect::<Vec<_>>())?
        {
            let c = candidates
                .entry((path, None))
                .or_insert_with(|| Candidate::new(n));
            for &i in &imports[&dst] {
                c.mark(i, Signal::Import);
            }
        }
        Ok(())
    })?;
    let seed_paths: Vec<String> = paths.keys().map(|&p| p.to_owned()).collect();
    for hit in cochange_peers(view, &seed_paths, 16)? {
        if hit.co_commits >= 3
            && is_test_path(&hit.peer_path)
            && let Some(indices) = paths.get(hit.rel_path.as_str())
        {
            let c = candidates
                .entry((hit.peer_path, None))
                .or_insert_with(|| Candidate::new(n));
            for &i in indices {
                c.mark(i, Signal::Cochange);
            }
        }
    }
    for entry in profile.into_iter().flat_map(|p| &p.entries) {
        let rel = normalize_rel_path(&entry.rel_path);
        if rel.is_empty() {
            continue;
        }
        let rank = entry
            .test_symbol
            .as_deref()
            .map_or(0, |name| test_name_rank(&rel, name));
        let key = (rel, entry.test_symbol.clone());
        let c = candidates.entry(key).or_insert_with(|| Candidate::new(n));
        c.rank = c.rank.max(rank);
        c.cost = entry.avg_duration_ms;
        c.failures = entry.recent_failures;
        for path in &entry.covered_paths {
            let path = normalize_rel_path(path);
            if !path.is_empty()
                && let Some(indices) = paths.get(path.as_str())
            {
                for &i in indices {
                    c.mark(i, Signal::Profile);
                }
            }
        }
    }
    let cap = if max_tests == 0 {
        10
    } else {
        max_tests.min(30)
    };
    let mut covered = vec![0u64; n.div_ceil(64)];
    let mut plan = ObligationTestPlan::default();
    let mut selected_keys = HashSet::<Key>::new();
    let mut selected_paths = HashSet::<String>::new();
    let make_selected = |path: &String, name: &Option<String>, c: &Candidate| SelectedTest {
        rel_path: path.clone(),
        test_symbol: name.clone(),
        covered_obligation_ids: obligations
            .iter()
            .enumerate()
            .filter(|(i, _)| set(&c.bits, *i))
            .map(|(_, o)| o.id.clone())
            .collect(),
        evidence_reason: c.reason().into(),
        estimated_ms: c.cost,
    };
    for _ in 0..cap {
        let mut best = None;
        let mut top = 0;
        let mut denom = 1;
        let mut best_rank = 0;
        for (key, c) in &candidates {
            let score = c.gain(&covered, obligations);
            let cost = u128::from(c.cost.max(1));
            if score == 0 || score * denom < top * cost {
                continue;
            }
            if score * denom > top * cost || c.rank > best_rank {
                best_rank = c.rank;
                top = score;
                denom = cost;
                best = Some((key, c));
            }
        }
        let Some((key @ (path, name), c)) = best else {
            break;
        };
        selected_keys.insert(key.clone());
        selected_paths.insert(path.clone());
        plan.selected_tests.push(make_selected(path, name, c));
        for (dst, src) in covered.iter_mut().zip(&c.bits) {
            *dst |= src;
        }
    }
    if plan.selected_tests.len() < cap {
        let mut extra: Vec<_> = candidates
            .iter()
            .filter(|(key, c)| !selected_keys.contains(*key) && c.max_strength() > 1)
            .collect();
        extra.sort_by(|(ka, ca), (kb, cb)| {
            cb.max_strength()
                .cmp(&ca.max_strength())
                .then_with(|| cb.rank.cmp(&ca.rank))
                .then_with(|| ca.cost.cmp(&cb.cost))
                .then_with(|| ka.cmp(kb))
        });
        for &(key @ (path, name), c) in &extra {
            if plan.selected_tests.len() >= cap {
                break;
            }
            if !selected_paths.contains(path) {
                selected_keys.insert(key.clone());
                selected_paths.insert(path.clone());
                plan.selected_tests.push(make_selected(path, name, c));
            }
        }
        for &(key @ (path, name), c) in &extra {
            if plan.selected_tests.len() >= cap {
                break;
            }
            if name.is_some() && c.rank >= 2 && !selected_keys.contains(key) {
                selected_keys.insert(key.clone());
                plan.selected_tests.push(make_selected(path, name, c));
            }
        }
    }
    let mut critical = false;
    for (i, o) in obligations.iter().enumerate() {
        if set(&covered, i) {
            plan.covered_obligation_ids.push(o.id.clone());
        } else {
            critical |= o.priority == "critical";
            plan.uncovered_obligation_ids.push(o.id.clone());
        }
    }
    plan.modules = paths
        .keys()
        .map(|p| module_bucket_for_path(p))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    plan.escalation_reason = paths
        .keys()
        .find(|p| {
            p.to_ascii_lowercase()
                .split(['/', '.', '_', '-'])
                .any(|w| HARD_PATH_KEYWORDS.contains(&w))
        })
        .map(|p| format!("hard path touched: {p}"))
        .or_else(|| critical.then(|| "uncovered critical obligation".into()));
    plan.mode = if plan.escalation_reason.is_some() {
        "full_regression"
    } else if (0..n).any(|i| !set(&covered, i)) {
        "module"
    } else {
        "targeted"
    }
    .into();
    Ok(plan)
}
