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

#[derive(Default)]
pub(super) struct Signals {
    schema: Vec<String>,
    coverage: Vec<String>,
}
impl Signals {
    pub(super) fn attach(self, b: &mut ReviewBrief, budget: usize) -> T3Result<()> {
        for message in self.schema.into_iter().chain(self.coverage) {
            b.audit_hints.push(message);
            while b.sync_bytes()? > budget {
                if b.changed_symbols.len() > 1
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

    fn fields(
        &mut self,
        n: Node<'_>,
        src: &str,
        path: &str,
        changed: &[ReviewChangedSymbol],
        changes: &[ChangedRange],
    ) {
        let attributes = attrs(n, src);
        if defaulted(&attributes)
            || !args(&attributes, "#[derive(").any(|a| {
                matches!(
                    a,
                    "Deserialize" | "serde::Deserialize" | "::serde::Deserialize"
                )
            })
        {
            return;
        }
        let Some(fields) = n.child_by_field_name("body") else {
            return;
        };
        for field in fields.named_children(&mut fields.walk()) {
            if self.schema.len() >= 3 {
                break;
            }
            if field.kind() != "field_declaration" {
                continue;
            }
            let (Some(name), Some(ty)) = (
                field.child_by_field_name("name"),
                field.child_by_field_name("type"),
            ) else {
                continue;
            };
            let name_str = text(name, src);
            let line = name.start_position().row as u32 + 1;
            let t = text(ty, src).split_whitespace().collect::<String>();
            let attr = attrs(field, src);
            if test(&attr)
                || defaulted(&attr)
                || t.split('<')
                    .next()
                    .is_some_and(|p| p.rsplit("::").next() == Some("Option"))
            {
                continue;
            }
            if changed.iter().any(|s| {
                s.rel_path == path
                    && s.line == line
                    && s.kind == "field"
                    && s.change_type == SymbolChangeKind::Added
                    && s.qualified_name.rsplit("::").next() == Some(name_str)
            }) || changes.iter().any(|c| {
                c.rel_path == path
                    && (c.kind == DiffChangeKind::Added || c.old_line_end == 0)
                    && (c.new_line_start..=c.new_line_end).contains(&line)
            }) {
                self.schema.push(format!("Schema compatibility — {path}:{line} required field `{name_str}` may prevent older data from deserializing."));
            }
        }
    }

    fn scan(
        &mut self,
        src: &str,
        path: &str,
        symbols: &[SymbolHit],
        changed: &[ReviewChangedSymbol],
        changes: &[ChangedRange],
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
                            let key = text(name, src);
                            if key != "tests" {
                                pending.push((inner, format!("{scope}/{}:{key}", n.kind())));
                            }
                        }
                    }
                    "struct_item" => self.fields(n, src, path, changed, changes),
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
) -> T3Result<Signals> {
    let mut out = Signals::default();
    let root = match view {
        ContextView::Store(g) => &g.project_root,
        ContextView::Resident(g) => &g.project_root,
    };
    let Ok(guard) = t3_core::SafePathGuard::open_existing_dir_no_follow(root) else {
        return Ok(out);
    };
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
        if let Ok(bytes) = guard.read_regular_limited(Path::new(path), 512 * 1024)
            && sha256_hex(&bytes) == sha
            && let Ok(src) = std::str::from_utf8(&bytes)
        {
            out.scan(src, path, symbols, changed, changes);
        }
    }
    Ok(out)
}
