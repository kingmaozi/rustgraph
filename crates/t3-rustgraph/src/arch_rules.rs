use super::*;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForbiddenDepRule {
    pub from_module: String,
    pub to_module: String,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedApiEntry {
    pub rel_path: String,
    pub qualified_name: String,
    pub kind: String,
    pub sig_fp: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PublicApiBaseline {
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub features_key: Option<String>,
    pub exported_symbols: Vec<ExportedApiEntry>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchRuleSet {
    #[serde(default)]
    pub forbidden_deps: Vec<ForbiddenDepRule>,
    #[serde(default)]
    pub max_cycles: Option<u32>,
    #[serde(default)]
    pub check_new_cycles_only: bool,
    #[serde(default)]
    pub max_file_lines: Option<u32>,
    #[serde(default)]
    pub max_fn_lines: Option<u32>,
    #[serde(default)]
    pub max_params: Option<u32>,
    #[serde(default)]
    pub exclude_path_prefixes: Vec<String>,
    #[serde(default)]
    pub public_api_baseline: Option<PublicApiBaseline>,
    #[serde(default = "default_true")]
    pub advisory_mode: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchViolation {
    pub rule: String,
    pub severity: String,
    pub rel_path: Option<String>,
    pub symbol: Option<String>,
    pub module: Option<String>,
    pub message: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ArchAuditReport {
    pub passed: bool,
    pub advisory_mode: bool,
    pub violations: Vec<ArchViolation>,
    pub new_forbidden_deps: usize,
    pub new_cycle_members: Vec<String>,
    pub public_api_breaks: usize,
    pub bloat_violations: usize,
}

impl Default for ArchRuleSet {
    fn default() -> Self {
        Self {
            forbidden_deps: vec![],
            max_cycles: None,
            check_new_cycles_only: false,
            max_file_lines: None,
            max_fn_lines: None,
            max_params: None,
            exclude_path_prefixes: vec![],
            public_api_baseline: None,
            advisory_mode: true,
        }
    }
}

fn file_lines(view: ContextView<'_>) -> T3Result<BTreeMap<String, u32>> {
    match view {
        ContextView::Resident(s) => Ok(s.file_lines()),
        ContextView::Store(g) => {
            if !has_table(&g.conn, "cg_files")? {
                return Ok(BTreeMap::new());
            }
            let wt = &g.storage_wt();
            let sql = format!(
                "SELECT rel_path,line_count FROM cg_files f WHERE {}",
                VisibleScope::new(wt).file_visible("f", 1, true)
            );
            let mut stmt = g.conn.prepare(&sql).map_err(sqlite_err)?;
            stmt.query_map([wt], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(sqlite_err)?
                .collect::<rusqlite::Result<_>>()
                .map_err(sqlite_err)
        }
    }
}
fn violation(rule: &str, message: String) -> ArchViolation {
    ArchViolation {
        rule: rule.into(),
        severity: String::new(),
        message,
        rel_path: None,
        symbol: None,
        module: None,
    }
}
fn bloat(
    report: &mut ArchAuditReport,
    path: &str,
    symbol: Option<&str>,
    rule: &str,
    value: u32,
    limit: Option<u32>,
) {
    if let Some(max) = limit
        && value > max
    {
        let mut v = violation(rule, format!("{value} exceeds {max}"));
        v.rel_path = Some(path.into());
        v.symbol = symbol.map(String::from);
        report.violations.push(v);
        report.bloat_violations += 1;
    }
}
fn excluded(r: &ArchRuleSet, path: &str) -> bool {
    r.exclude_path_prefixes.iter().any(|p| path.starts_with(p))
}
fn scan(
    view: ContextView<'_>,
    r: &ArchRuleSet,
    mut report: Option<&mut ArchAuditReport>,
    api: bool,
) -> T3Result<Vec<ExportedApiEntry>> {
    with_adapter(view, |a| {
        let mut exports = vec![];
        for (path, lines) in file_lines(view)? {
            if excluded(r, &path) {
                continue;
            }
            if let Some(p) = report.as_deref_mut() {
                bloat(p, &path, None, "max_file_lines", lines, r.max_file_lines);
            }
            if !api && r.max_fn_lines.is_none() && r.max_params.is_none() {
                continue;
            }
            let symbols = a.symbols_in_file(&path)?;
            let mut fps = if api {
                a.file_fingerprints(&path, &symbols)?
            } else {
                HashMap::new()
            };
            for s in symbols {
                if let Some(p) = report.as_deref_mut()
                    && matches!(s.kind.as_str(), "function" | "method")
                {
                    bloat(
                        p,
                        &path,
                        Some(&s.qualified_name),
                        "max_fn_lines",
                        s.line_span,
                        r.max_fn_lines,
                    );
                    bloat(
                        p,
                        &path,
                        Some(&s.qualified_name),
                        "max_params",
                        s.param_count,
                        r.max_params,
                    );
                }
                if api && s.is_exported {
                    let sig_fp = fps.remove(&s.id).unwrap_or_default().0;
                    exports.push(ExportedApiEntry {
                        rel_path: path.clone(),
                        qualified_name: s.qualified_name,
                        kind: s.kind,
                        sig_fp,
                    });
                }
            }
        }
        Ok(exports)
    })
}
fn deps(a: &dyn ContextAdapter) -> T3Result<BTreeSet<(String, String)>> {
    Ok(a.module_dependencies()?
        .into_iter()
        .map(|(x, y, _)| (x, y))
        .collect())
}
pub(super) fn prefix(m: &str, p: &str) -> bool {
    let base = if let Some(base) = p.strip_suffix("/*") {
        base
    } else if let Some(base) = p.strip_suffix('*') {
        return m.starts_with(base);
    } else {
        p.trim_end_matches('/')
    };
    m == base
        || m.strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
}
/// Audit module edges, strongly connected components and all visible declarations.
pub fn check_arch_rules(
    view: ContextView<'_>,
    baseline: Option<ContextView<'_>>,
    rules: &ArchRuleSet,
) -> T3Result<ArchAuditReport> {
    let _current = pin(view)?;
    let _previous = baseline.map(pin).transpose()?;
    let mut report = ArchAuditReport {
        advisory_mode: rules.advisory_mode,
        ..Default::default()
    };
    let previous = baseline
        .map(|v| with_adapter(v, deps))
        .transpose()?
        .unwrap_or_default();
    for (from, to) in with_adapter(view, deps)?.difference(&previous) {
        if let Some(rule) = rules
            .forbidden_deps
            .iter()
            .find(|r| prefix(from, &r.from_module) && prefix(to, &r.to_module))
        {
            let mut v = violation("forbidden_dep", format!("{from} -> {to}: {}", rule.reason));
            v.module = Some(from.clone());
            report.violations.push(v);
            report.new_forbidden_deps += 1;
        }
    }
    if let Some(max) = rules.max_cycles {
        let old = baseline
            .map(|v| with_adapter(v, |a| a.cycles()))
            .transpose()?
            .unwrap_or_default();
        let components: BTreeMap<_, _> = old
            .into_iter()
            .enumerate()
            .flat_map(|(i, c)| c.modules.into_iter().map(move |m| (m, i)))
            .collect();
        let cycles = with_adapter(view, |a| a.cycles())?;
        let new_only = rules.check_new_cycles_only && baseline.is_some();
        let mut count = 0;
        let mut all = BTreeSet::new();
        let mut added = BTreeSet::new();
        for c in cycles {
            // A union of two previous SCCs introduces new mutual reachability
            // even if every member was already cyclic.
            let prior: BTreeSet<_> = c.modules.iter().filter_map(|m| components.get(m)).collect();
            let merged = prior.len() > 1;
            if !new_only || merged || c.modules.iter().any(|m| !components.contains_key(m)) {
                count += 1;
            }
            for m in c.modules {
                if merged || !components.contains_key(&m) {
                    added.insert(m.clone());
                }
                all.insert(m);
            }
        }
        report.new_cycle_members = added.iter().cloned().collect();
        if count > max {
            for m in if new_only { added } else { all } {
                let mut v = violation("cycles", format!("{m} participates in a dependency cycle"));
                v.module = Some(m);
                report.violations.push(v);
            }
        }
    }
    let old = if let Some(api) = &rules.public_api_baseline {
        api.exported_symbols.clone()
    } else if let Some(v) = baseline {
        scan(v, rules, None, true)?
    } else {
        vec![]
    };
    let new = scan(view, rules, Some(&mut report), !old.is_empty())?;
    let mut exports = BTreeMap::new();
    for s in new {
        exports
            .entry((s.rel_path, s.qualified_name, s.kind))
            .or_insert_with(BTreeSet::new)
            .insert(s.sig_fp);
    }
    for s in old {
        if excluded(rules, &s.rel_path) {
            continue;
        }
        let msg = match exports.get(&(s.rel_path.clone(), s.qualified_name.clone(), s.kind)) {
            None => "export deleted",
            Some(set) if s.sig_fp.is_some() && !set.contains(&s.sig_fp) => {
                "export signature changed"
            }
            _ => continue,
        };
        let mut v = violation("public_api_guard", msg.into());
        v.rel_path = Some(s.rel_path);
        v.symbol = Some(s.qualified_name);
        report.violations.push(v);
        report.public_api_breaks += 1;
    }
    for v in &mut report.violations {
        v.severity = if rules.advisory_mode {
            "advisory"
        } else {
            "error"
        }
        .into();
    }
    report.passed = rules.advisory_mode || report.violations.is_empty();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::prefix;
    #[test]
    fn component_boundaries() {
        assert!(prefix("src/b/sub", "src/b"));
        assert!(prefix("src/b/sub", "src/b/*"));
        assert!(!prefix("crates/t3-core-macros", "crates/t3-core"));
        assert!(prefix("crates/t3-core-macros", "crates/t3-core*"));
    }
}
