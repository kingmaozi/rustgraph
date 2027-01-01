//! Audit only changed, hash-verified Rust sources. Attributes and calls must be
//! syntax nodes; comments, quoted examples and unrelated impls are not evidence.
use super::*;
use tree_sitter::Node;

fn text<'s>(n: Node<'_>, src: &'s str) -> &'s str {
    src.get(n.byte_range()).unwrap_or_default()
}
fn attrs(n: Node<'_>, src: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut prev = n.prev_named_sibling();
    while let Some(p) = prev {
        match p.kind() {
            "attribute_item" => rows.push(text(p, src).split_whitespace().collect()),
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        prev = p.prev_named_sibling();
    }
    rows
}
fn args<'a>(attrs: &'a [String], prefix: &'a str) -> impl Iterator<Item = &'a str> {
    attrs
        .iter()
        .filter_map(move |s| s.strip_prefix(prefix)?.strip_suffix(")]"))
        .flat_map(|s| s.split(','))
}
fn defaulted(attrs: &[String]) -> bool {
    args(attrs, "#[serde(").any(|t| {
        matches!(t, "default" | "skip" | "skip_deserializing" | "flatten")
            || t.starts_with("default=")
    })
}
fn struct_defaulted(attrs: &[String]) -> bool {
    args(attrs, "#[serde(").any(|t| t == "default" || t.starts_with("default="))
}
fn deny_unknown_fields(attrs: &[String]) -> bool {
    args(attrs, "#[serde(").any(|t| t == "deny_unknown_fields")
}
fn derives_deserialize(attrs: &[String]) -> bool {
    args(attrs, "#[derive(").any(|a| a == "Deserialize" || a.ends_with("::Deserialize"))
}
fn skip_deser(attrs: &[String]) -> bool {
    args(attrs, "#[serde(").any(|t| matches!(t, "skip" | "skip_deserializing"))
}
fn test(attrs: &[String]) -> bool {
    attrs.iter().any(|s| {
        s == "#[test]"
            || s.contains("::test")
            || s.starts_with("#[cfg(test")
            || s.starts_with("#[cfg_attr(test")
    })
}
fn validates(body: Node<'_>, src: &str) -> bool {
    let mut stack = vec![body];
    while let Some(n) = stack.pop() {
        if matches!(
            n.kind(),
            "function_item" | "closure_expression" | "macro_invocation"
        ) {
            continue;
        }
        if n.kind() == "call_expression"
            && let Some(f) = n.child_by_field_name("function")
        {
            let name = f
                .child_by_field_name("field")
                .or_else(|| f.child_by_field_name("name"))
                .unwrap_or(f);
            if text(name, src) == "validate" {
                return true;
            }
        }
        stack.extend(n.named_children(&mut n.walk()));
    }
    false
}
fn write(name: &str) -> bool {
    let words = crate::store::split_identifier_tokens(name);
    matches!(
        words.split_whitespace().next(),
        Some("save" | "write" | "persist" | "store" | "upsert")
    )
}

struct ParsedField {
    name: String,
    line: u32,
    is_option: bool,
    is_defaulted: bool,
    is_skip_ref: bool,
    type_tokens: Vec<String>,
}

struct ParsedStruct {
    start_byte: usize,
    scope: String,
    name: String,
    line: u32,
    derives_deserialize: bool,
    serde_default: bool,
    deny_unknown_fields: bool,
    fields: Vec<ParsedField>,
}

fn parse_struct(n: Node<'_>, scope: &str, src: &str) -> Option<ParsedStruct> {
    let name_node = n.child_by_field_name("name")?;
    let attributes = attrs(n, src);
    let mut fields = Vec::new();
    if let Some(body) = n.child_by_field_name("body") {
        for field in body.named_children(&mut body.walk()) {
            if field.kind() != "field_declaration" {
                continue;
            }
            let attr = attrs(field, src);
            if test(&attr) {
                continue;
            }
            let (Some(fname), Some(fty)) = (
                field.child_by_field_name("name"),
                field.child_by_field_name("type"),
            ) else {
                continue;
            };
            let raw_ty = text(fty, src);
            let compact_ty: String = raw_ty.split_whitespace().collect();
            let is_option = compact_ty
                .split('<')
                .next()
                .is_some_and(|p| p.rsplit("::").next() == Some("Option"));
            let type_tokens = raw_ty
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            fields.push(ParsedField {
                name: text(fname, src).to_owned(),
                line: fname.start_position().row as u32 + 1,
                is_option,
                is_defaulted: defaulted(&attr),
                is_skip_ref: skip_deser(&attr),
                type_tokens,
            });
        }
    }
    Some(ParsedStruct {
        start_byte: n.start_byte(),
        scope: scope.to_owned(),
        name: text(name_node, src).to_owned(),
        line: name_node.start_position().row as u32 + 1,
        derives_deserialize: derives_deserialize(&attributes),
        serde_default: struct_defaulted(&attributes),
        deny_unknown_fields: deny_unknown_fields(&attributes),
        fields,
    })
}

fn parse_base_structs(src: &str) -> HashMap<(String, String), ParsedStruct> {
    let mut map = HashMap::new();
    let mut parser = tree_sitter::Parser::new();
    if parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .is_err()
    {
        return map;
    }
    let Some(tree) = parser.parse(src, None) else {
        return map;
    };
    let mut pending = vec![(tree.root_node(), String::new())];
    while let Some((body, scope)) = pending.pop() {
        for n in body.named_children(&mut body.walk()) {
            if n.has_error() || test(&attrs(n, src)) {
                continue;
            }
            match n.kind() {
                "mod_item" | "impl_item" => {
                    let field = if n.kind() == "impl_item" {
                        "type"
                    } else {
                        "name"
                    };
                    if let (Some(name), Some(inner)) =
                        (n.child_by_field_name(field), n.child_by_field_name("body"))
                    {
                        let key: String = text(name, src).split_whitespace().collect();
                        if key != "tests" {
                            pending.push((inner, format!("{scope}/{}:{key}", n.kind())));
                        }
                    }
                }
                "struct_item" => {
                    if let Some(st) = parse_struct(n, &scope, src) {
                        map.insert((st.scope.clone(), st.name.clone()), st);
                    }
                }
                _ => {}
            }
        }
    }
    map
}

#[derive(Default)]
pub(super) struct Signals {
    schema_removals: Vec<String>,
    schema_additions: Vec<String>,
    coverage: Vec<String>,
}
impl Signals {
    pub(super) fn reserve_bytes(&self) -> usize {
        let mut items = self
            .schema_removals
            .iter()
            .chain(self.schema_additions.iter())
            .take(5)
            .chain(self.coverage.iter())
            .peekable();
        if items.peek().is_none() {
            return 0;
        }
        20 + items.map(|m| m.len() + 6).sum::<usize>()
    }

    pub(super) fn attach(self, b: &mut ReviewBrief, budget: usize) -> T3Result<()> {
        let schema = self
            .schema_removals
            .into_iter()
            .chain(self.schema_additions)
            .take(5);
        for message in schema.chain(self.coverage) {
            b.audit_hints.push(message);
            while b.sync_bytes()? > budget {
                let floor = b.changed_symbols.partition_point(breaking) + 1;
                if b.changed_symbols.len() > floor
                    && b.changed_symbols.last().is_some_and(|s| !breaking(s))
                {
                    b.changed_symbols.pop();
                    b.omitted_counts.changed_symbols += 1;
                    b.truncated = true;
                } else {
                    b.audit_hints.pop();
                    b.sync_bytes()?;
                    break;
                }
            }
        }
        Ok(())
    }

    fn scan(
        &mut self,
        src: &str,
        base_src: Option<&str>,
        path: &str,
        symbols: &[SymbolHit],
        changed: &[ReviewChangedSymbol],
    ) {
        let mut parser = tree_sitter::Parser::new();
        if parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .is_err()
        {
            return;
        }
        let Some(tree) = parser.parse(src, None) else {
            return;
        };
        let mut pending = vec![(tree.root_node(), String::new())];
        let mut new_structs = Vec::new();
        let mut methods = Vec::new();
        while let Some((body, scope)) = pending.pop() {
            for n in body.named_children(&mut body.walk()) {
                if n.has_error() || test(&attrs(n, src)) {
                    continue;
                }
                match n.kind() {
                    "mod_item" | "impl_item" => {
                        let field = if n.kind() == "impl_item" {
                            "type"
                        } else {
                            "name"
                        };
                        if let (Some(name), Some(inner)) =
                            (n.child_by_field_name(field), n.child_by_field_name("body"))
                        {
                            let key: String = text(name, src).split_whitespace().collect();
                            if key != "tests" {
                                pending.push((inner, format!("{scope}/{}:{key}", n.kind())));
                            }
                        }
                    }
                    "struct_item" => {
                        if let Some(st) = parse_struct(n, &scope, src) {
                            new_structs.push(st);
                        }
                    }
                    "function_item" => {
                        let (Some(name), Some(block)) =
                            (n.child_by_field_name("name"), n.child_by_field_name("body"))
                        else {
                            continue;
                        };
                        let line = n.start_position().row as u32 + 1;
                        let Some(s) = symbols.iter().find(|s| {
                            s.line_start == line
                                && s.name == text(name, src)
                                && production_function(s)
                        }) else {
                            continue;
                        };
                        let modified = changed.iter().any(|c| {
                            c.rel_path == path
                                && c.qualified_name == s.qualified_name
                                && c.line == line
                                && c.change_type != SymbolChangeKind::Deleted
                        });
                        if modified || write(&s.name) {
                            methods.push((scope.clone(), s, modified, validates(block, src)));
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(b_src) = base_src {
            new_structs.sort_by_key(|s| s.start_byte);
            let base_map = parse_base_structs(b_src);
            for st in &new_structs {
                let Some(old_st) = base_map.get(&(st.scope.clone(), st.name.clone())) else {
                    continue;
                };
                let mut has_mention = false;
                let mut all_skip = true;
                for owner in &new_structs {
                    for mf in &owner.fields {
                        if mf.type_tokens.iter().any(|t| t == &st.name) {
                            has_mention = true;
                            if !mf.is_skip_ref {
                                all_skip = false;
                            }
                        }
                    }
                }
                let skip_only = has_mention && all_skip;
                if skip_only {
                    continue;
                }
                let mut removals = Vec::new();
                if old_st.deny_unknown_fields || st.deny_unknown_fields {
                    for old_f in &old_st.fields {
                        if !st.fields.iter().any(|f| f.name == old_f.name) {
                            removals.push(format!(
                                "Schema compatibility — {path}:{} removed/renamed field `{}` with deny_unknown_fields breaks older persisted records.",
                                st.line, old_f.name
                            ));
                        }
                    }
                }
                let mut additions = Vec::new();
                if st.derives_deserialize && !st.serde_default {
                    for f in &st.fields {
                        if !f.is_option
                            && !f.is_defaulted
                            && !old_st.fields.iter().any(|of| of.name == f.name)
                        {
                            additions.push(format!(
                                "Schema compatibility — {path}:{} required field `{}` may prevent older data from deserializing.",
                                f.line, f.name
                            ));
                        }
                    }
                }
                let mut slots = 2usize;
                for msg in removals {
                    if slots == 0 {
                        break;
                    }
                    self.schema_removals.push(msg);
                    slots -= 1;
                }
                for msg in additions {
                    if slots == 0 {
                        break;
                    }
                    self.schema_additions.push(msg);
                    slots -= 1;
                }
            }
        }
        for (owner, peer, _, checked) in &methods {
            if self.coverage.len() >= 3 {
                break;
            }
            if *checked || !write(&peer.name) {
                continue;
            }
            if let Some((_, seed, _, _)) = methods.iter().find(|(scope, s, changed, checked)| {
                scope == owner && s.id != peer.id && *changed && (*checked || write(&s.name))
            }) {
                self.coverage.push(format!("Write-path validation coverage — {path}:{} {} has no direct validate() call. Compare {}.",peer.line_start,peer.qualified_name,seed.qualified_name));
            }
        }
    }
}

pub(super) fn collect(
    view: ContextView<'_>,
    a: &dyn ContextAdapter,
    files: &Files,
    changed: &[ReviewChangedSymbol],
    changes: &[ChangedRange],
    base_files: &BTreeMap<String, String>,
) -> T3Result<Signals> {
    let mut out = Signals::default();
    let root = match view {
        ContextView::Store(g) => &g.project_root,
        ContextView::Resident(g) => &g.project_root,
    };
    let Ok(guard) = t3_core::SafePathGuard::open_existing_dir_no_follow(root) else {
        return Ok(out);
    };
    let normalized_base: BTreeMap<String, &str> = base_files
        .iter()
        .filter_map(|(k, v)| checked_rel_path(k).ok().map(|p| (p, v.as_str())))
        .collect();
    for (path, symbols) in files {
        if !path.ends_with(".rs")
            || is_test_rel_path(path)
            || !symbols.iter().any(|s| s.kind == "struct" || write(&s.name))
        {
            continue;
        }
        let Some(sha) = a.file_sha(path)? else {
            continue;
        };
        let base_src = normalized_base.get(path).copied().or_else(|| {
            changes.iter().find_map(|c| match &c.kind {
                DiffChangeKind::Renamed { from } if c.rel_path == *path => {
                    normalized_base.get(from).copied()
                }
                _ => None,
            })
        });
        if let Ok(bytes) = guard.read_regular_limited(Path::new(path), 512 * 1024)
            && sha256_hex(&bytes) == sha
            && let Ok(src) = std::str::from_utf8(&bytes)
        {
            out.scan(src, base_src, path, symbols, changed);
        }
    }
    Ok(out)
}
