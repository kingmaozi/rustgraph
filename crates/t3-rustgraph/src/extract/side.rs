//! Declaration and protocol evidence collected independently of legacy edges and bloat hashes.
use super::*;
use crate::schema::sqlite_err;
use rusqlite::{Connection, params};

pub const DECL_FP_VERSION: u32 = 1;
#[derive(Default)]
pub(crate) struct SideFacts {
    decls: Vec<Decl>,
    sites: Vec<Site>,
}
struct Decl {
    start: usize,
    end: usize,
    line: u32,
    kind: K,
    qname: String,
    sig: String,
    body: Option<String>,
}
struct Site {
    start: usize,
    end: usize,
    line: u32,
    owner: String,
    key: String,
    role: &'static str,
    evidence: &'static str,
}
fn fp(bytes: &[u8]) -> String {
    sha256_hex(bytes)[..32].into()
}
fn token(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u64).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}
// Iterative traversal keeps deeply nested expressions off the call stack.
fn tokens(out: &mut Vec<u8>, node: Node<'_>, skip: Option<Node<'_>>, source: &[u8]) {
    let mut cursor = node.walk();
    loop {
        let n = cursor.node();
        if Some(n) != skip && !n.kind().contains("comment") {
            if !n.kind().contains("string") && cursor.goto_first_child() {
                continue;
            }
            let text = node_text(n, source);
            if !text.trim().is_empty() {
                token(out, text);
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}
// SQL lexer tokens must be slices of this exact source allocation.
fn source_span(source: &str, part: &str) -> Option<(usize, usize)> {
    let base = source.as_ptr() as usize;
    let ptr = part.as_ptr() as usize;
    let end = ptr.checked_add(part.len())?;
    if ptr < base || end > base.checked_add(source.len())? {
        return None;
    }
    Some((ptr - base, end - base))
}
impl SideFacts {
    // Go may declare multiple names in a single field declaration. Their
    // signatures share a type but their storage keys need distinct offsets.
    pub(super) fn member_start(&mut self, start: usize) {
        if let Some(d) = self.decls.last_mut() {
            d.start = start;
        }
    }
    pub(crate) fn insert(self, tx: &Connection, wt: &str, path: &str) -> T3Result<()> {
        let mut d=tx.prepare_cached(
            "INSERT OR REPLACE INTO cg_decl_facts
             (worktree_id,rel_path,start_byte,end_byte,line_start,kind,qname,sig_fp,body_fp,file_sha,fp_version)
             VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        ).map_err(sqlite_err)?;
        for x in self.decls {
            d.execute(params![
                wt,
                path,
                x.start as i64,
                x.end as i64,
                x.line,
                x.kind.as_str(),
                x.qname,
                x.sig,
                x.body,
                "",
                DECL_FP_VERSION
            ])
            .map_err(sqlite_err)?;
        }
        let mut c=tx.prepare_cached(
            "INSERT OR REPLACE INTO cg_contract_sites
             (worktree_id,rel_path,start_byte,end_byte,line,owner_symbol_id,contract_key,role,evidence_kind)
             VALUES(?,?,?,?,?,?,?,?,?)",
        ).map_err(sqlite_err)?;
        for x in self.sites {
            c.execute(params![
                wt,
                path,
                x.start as i64,
                x.end as i64,
                x.line,
                x.owner,
                x.key,
                x.role,
                x.evidence
            ])
            .map_err(sqlite_err)?;
        }
        Ok(())
    }
    pub(super) fn alias(
        &mut self,
        source: &[u8],
        statement: Node<'_>,
        item: Node<'_>,
        sym: &ExtractedSymbol,
    ) {
        let mut bytes = Vec::new();
        tokens(&mut bytes, statement, None, source);
        self.decls.push(Decl {
            start: item.start_byte(),
            end: item.end_byte(),
            line: sym.line_start,
            kind: sym.kind,
            qname: sym.qualified_name.clone(),
            sig: fp(&bytes),
            body: None,
        });
    }
    pub(super) fn sql_read(&mut self, source: &str, table: &str, line: u32, owner: &str) {
        let Some((start, end)) = source_span(source, table) else {
            return;
        };
        self.sites.push(Site {
            start,
            end,
            line,
            owner: owner.into(),
            key: format!("sql:{}", table.to_ascii_lowercase()),
            role: "consumer",
            evidence: "sql_statement",
        });
    }
    pub(super) fn sql_ref(&mut self, source: &str, table: &str, sym: &ExtractedSymbol) {
        let Some((start, end)) = source_span(source, table) else {
            return;
        };
        self.decls.push(Decl {
            start,
            end,
            line: sym.line_start,
            kind: sym.kind,
            qname: sym.qualified_name.clone(),
            sig: fp(table.as_bytes()),
            body: None,
        });
    }
    pub(super) fn sql(
        &mut self,
        source: &str,
        words: &[(&str, u32)],
        sym: &ExtractedSymbol,
        refs: &[(E, &str, u32)],
    ) {
        let Some((start, end)) = words
            .iter()
            .filter_map(|(word, _)| source_span(source, word))
            .reduce(|(lo, hi), (start, end)| (lo.min(start), hi.max(end)))
        else {
            return;
        };
        let mut bytes = Vec::new();
        for (w, _) in words {
            token(&mut bytes, w);
        }
        self.decls.push(Decl {
            start,
            end,
            line: sym.line_start,
            kind: sym.kind,
            qname: sym.qualified_name.clone(),
            sig: fp(&bytes),
            body: None,
        });
        let mut add = |name: &str, line, role| {
            self.sites.push(Site {
                start,
                end,
                line,
                owner: sym.id.clone(),
                key: format!("sql:{}", name.to_ascii_lowercase()),
                role,
                evidence: "sql_statement",
            })
        };
        if matches!(sym.kind, K::Table | K::View) {
            add(&sym.name, sym.line_start, "provider");
        }
        for (_, name, line) in refs {
            add(name, *line, "consumer");
        }
    }
}
pub(super) fn inline_definition<'a>(tokens: &[(&'a str, u32)]) -> Option<&'a str> {
    if !tokens.first()?.0.eq_ignore_ascii_case("CREATE") {
        return None;
    }
    let i = if has_word_ci("TEMP TEMPORARY VIRTUAL", tokens.get(1)?.0) {
        2
    } else {
        1
    };
    if !has_word_ci("TABLE VIEW", tokens.get(i)?.0) {
        return None;
    }
    sql_identifier(tokens, i + 1, true)
}
fn legacy_rpc(s: &str) -> bool {
    s.split_once(':').is_some_and(|(prefix, _)| {
        has_word(
            "companion memory codegraph rustgraph hub fleet wiki plan",
            prefix,
        )
    })
}
fn rpc(s: &str) -> bool {
    let ident = |p: &str| {
        p.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && p.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    };
    let mut parts = s.split(':');
    let first = parts.next().unwrap_or("");
    !has_word_ci(
        "http https file ws wss ftp mailto data blob javascript about urn tel sms hover focus active dark before after nth-child sm md lg xl disabled visited checked focus-visible focus-within group-hover first last odd even print motion-safe motion-reduce",
        first,
    ) && ident(first)
        && parts.next().is_some_and(ident)
        && parts.next().is_none_or(ident)
        && parts.next().is_none()
}
fn path_key(method: &str, path: &str) -> String {
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .split('/')
        .map(|part| {
            if part.starts_with(':')
                || (part.starts_with('{') && part.ends_with('}'))
                || (part.starts_with('<') && part.ends_with('>'))
            {
                "*"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    format!("route:{}:{path}", method.to_ascii_uppercase())
}
pub(super) fn literal<'a>(n: Node<'_>, s: &'a [u8]) -> Option<&'a str> {
    if !has_word(
        "string_literal raw_string_literal string template_string interpreted_string_literal line_string_literal multiline_string_literal multi_line_string_literal raw_string",
        n.kind(),
    ) || n.named_children(&mut n.walk()).any(|c| {
        matches!(
            c.kind(),
            "interpolation"
                | "template_substitution"
                | "interpolated_expression"
                | "interpolated_identifier"
                | "string_interpolation"
                | "expansion"
                | "command_substitution"
                | "simple_expansion"
                | "raw_str_interpolation"
        )
    }) {
        return None;
    }
    let raw = node_text(n, s);
    let raw = if n.kind() == "raw_string_literal" {
        raw.trim_start_matches('r').trim_matches('#')
    } else {
        raw
    };
    let quote = raw.chars().next()?;
    if !matches!(quote, '\'' | '"' | '`') {
        return None;
    }
    let inner = raw.strip_prefix(quote)?.strip_suffix(quote)?;
    let pair = if quote == '"' { "\"\"" } else { "''" };
    Some(
        inner
            .strip_prefix(pair)
            .and_then(|s| s.strip_suffix(pair))
            .unwrap_or(inner),
    )
}
impl WalkCtx<'_> {
    pub(super) fn audit_build(&mut self, root: Node<'_>) {
        let mut cursor = root.walk();
        'scan: loop {
            let n = cursor.node();
            match n.kind() {
                "line_comment" | "block_comment" => {}
                "string_literal" | "raw_string_literal" => {
                    let literal = self.txt(n).trim_matches(['r', '#', '"']);
                    if literal.contains("cargo:rerun-if-changed=")
                        || literal.contains("cargo::rerun-if-changed=")
                    {
                        return;
                    }
                }
                _ if cursor.goto_first_child() => continue,
                _ => {}
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break 'scan;
                }
            }
        }
        self.side.sites.push(Site {
            start: 0,
            end: 0,
            line: 1,
            owner: self.file_sym_id.into(),
            key: "build_rs:missing_rerun_if_changed".into(),
            role: "build_audit",
            evidence: "ast_scan",
        });
    }

    pub(super) fn record_decl(&mut self, n: Node<'_>, body: Option<Node<'_>>) {
        let Some(sym) = self.symbols.last() else {
            return;
        };
        let mut root = n;
        while let Some(p) = root.parent().filter(|p| {
            matches!(
                p.kind(),
                "export_statement"
                    | "decorated_definition"
                    | "lexical_declaration"
                    | "variable_declaration"
                    | "template_declaration"
            )
        }) {
            root = p;
        }
        let mut bytes = Vec::new();
        let mut attrs = Vec::new();
        let mut prev = root.prev_named_sibling();
        while let Some(item) = prev.filter(|x| {
            matches!(
                x.kind(),
                "attribute_item" | "decorator" | "line_comment" | "block_comment"
            )
        }) {
            attrs.push(item);
            prev = item.prev_named_sibling();
        }
        for attr in attrs.into_iter().rev() {
            tokens(&mut bytes, attr, None, self.source);
        }
        tokens(&mut bytes, root, body, self.source);
        let sig = fp(&bytes);
        let body = body.map(|b| {
            bytes.clear();
            tokens(&mut bytes, b, None, self.source);
            fp(&bytes)
        });
        self.side.decls.push(Decl {
            start: n.start_byte(),
            end: n.end_byte(),
            line: sym.line_start,
            kind: sym.kind,
            qname: sym.qualified_name.clone(),
            sig,
            body,
        });
    }
    fn site(
        &mut self,
        n: Node<'_>,
        src: &str,
        key: String,
        role: &'static str,
        evidence: &'static str,
    ) {
        self.side.sites.push(Site {
            start: n.start_byte(),
            end: n.end_byte(),
            line: Self::line(n),
            owner: src.into(),
            key,
            role,
            evidence,
        });
    }
    pub(super) fn contract_call(&mut self, n: Node<'_>, src: &str) {
        let Some(args) = n.child_by_field_name("arguments") else {
            return;
        };
        let Some(arg) = args
            .named_children(&mut args.walk())
            .find(|x| !x.kind().contains("comment"))
        else {
            return;
        };
        let f = self.f(n, "function").unwrap_or("");
        let f = f.split('<').next().unwrap_or(f).trim_end_matches("::");
        let (receiver, name) = f
            .rsplit_once('.')
            .or_else(|| f.rsplit_once("::"))
            .unwrap_or(("", f));
        let value = literal(arg, self.source);
        if matches!(
            name,
            "hubRpc"
                | "invoke"
                | "rpc"
                | "sendRpc"
                | "call"
                | "send_rpc"
                | "hub_rpc"
                | "rpc_call"
                | "request_rpc"
        ) || (name == "send" && value.is_some_and(legacy_rpc))
        {
            match value {
                Some(v) if rpc(v) => {
                    self.site(arg, src, format!("rpc:{v}"), "consumer", "literal_call");
                    self.push_scoped(src, E::RpcDispatch, (v, "", ""), v, (Self::line(arg), 0.9));
                }
                None => self.site(
                    arg,
                    src,
                    "rpc:<dynamic>".into(),
                    "consumer",
                    "dynamic_unknown",
                ),
                _ => {}
            }
        }
        let Some(v) = value else { return };
        if self.lang == L::Rust && matches!(name, "register" | "route" | "handle") && rpc(v) {
            self.site(arg, src, format!("rpc:{v}"), "provider", "literal_match");
        }
        if !v.starts_with('/') {
            return;
        }
        let method = matches!(
            name,
            "get" | "post" | "put" | "patch" | "delete" | "head" | "options"
        );
        let (role, m) = match name {
            "fetch" => {
                let mut m = "GET";
                if let Some(opts) = args.named_child(1) {
                    m = "ANY";
                    for pair in opts.named_children(&mut opts.walk()) {
                        if self
                            .f(pair, "key")
                            .is_some_and(|k| k.trim_matches(['\'', '"']) == "method")
                        {
                            m = pair
                                .child_by_field_name("value")
                                .and_then(|x| literal(x, self.source))
                                .unwrap_or("ANY");
                        }
                    }
                }
                ("consumer", m)
            }
            "route" => (
                "provider",
                args.named_child(1)
                    .and_then(|x| self.f(x, "function"))
                    .filter(|x| has_word("get post put patch delete head options", x))
                    .unwrap_or("ANY"),
            ),
            _ if method && receiver == "axios" => ("consumer", name),
            _ if method && matches!(receiver, "app" | "router" | "server") => ("provider", name),
            _ => return,
        };
        self.site(arg, src, path_key(m, v), role, "literal_call");
    }
    fn inline_sql_site(&mut self, n: Node<'_>, src: &str, table: &str, line: u32, provider: bool) {
        // A batch may both define and read a table. Site identity includes
        // the byte span but not the role, so use the identifier's own span.
        let Some((start, end)) = source_span(self.txt(n), table) else {
            return;
        };
        self.side.sites.push(Site {
            start: n.start_byte() + start,
            end: n.start_byte() + end,
            line,
            owner: src.into(),
            key: format!("sql:{}", table.to_ascii_lowercase()),
            role: if provider { "provider" } else { "consumer" },
            evidence: if provider { "sql_ddl" } else { "sql_statement" },
        });
    }
    pub(super) fn contract_literal(&mut self, n: Node<'_>, src: &str) {
        let Some(v) = literal(n, self.source) else {
            return;
        };
        if self.lang == L::Rust
            && n.parent()
                .is_some_and(|x| matches!(x.kind(), "match_pattern" | "or_pattern"))
            && rpc(v)
        {
            self.site(n, src, format!("rpc:{v}"), "provider", "literal_match");
        }
        // Call arguments are classified by contract_call. Only a standalone
        // legacy literal may act as an implicit dispatch.
        if legacy_rpc(v)
            && rpc(v)
            && n.parent().is_some_and(|p| {
                !matches!(
                    p.kind(),
                    "arguments" | "argument_list" | "match_pattern" | "or_pattern" | "token_tree"
                )
            })
        {
            self.push_scoped(src, E::RpcDispatch, (v, "", ""), v, (Self::line(n), 0.9));
        }
        let v = v.trim_start();
        let verb = v.split_whitespace().next().unwrap_or("");
        if !(has_word_ci(
            "SELECT INSERT UPDATE DELETE REPLACE WITH ALTER CREATE BEGIN PRAGMA DROP",
            verb,
        ) || v.starts_with("--")
            || v.starts_with("/*"))
        {
            return;
        }
        if n.parent()
            .and_then(|p| p.parent())
            .and_then(|p| self.f(p, "function").or_else(|| self.f(p, "macro")))
            .is_some_and(|f| {
                has_word_ci(
                    "log print println printf eprintln debug info warn error trace",
                    f.rsplit(['.', ':']).next().unwrap_or(""),
                )
            })
        {
            return;
        }
        for words in sql_statements(v) {
            let verb = words[0].0.to_ascii_uppercase();
            let def = if verb == "CREATE" {
                let Some(table) = inline_definition(&words) else {
                    continue;
                };
                self.inline_sql_site(n, src, table, Self::line(n) + words[0].1 - 1, true);
                Some(table)
            } else if has_word("SELECT INSERT UPDATE DELETE REPLACE WITH ALTER", &verb) {
                None
            } else {
                continue;
            };
            for (_, table, line) in sql_refs(&words, &verb, false, true) {
                if def.is_some_and(|d| d.eq_ignore_ascii_case(table)) {
                    continue;
                }
                self.inline_sql_site(n, src, table, Self::line(n) + line - 1, false);
                let table = table.to_ascii_lowercase();
                self.push_scoped(
                    src,
                    E::SqlTable,
                    (&table, "", ""),
                    &table,
                    (Self::line(n) + line - 1, 0.85),
                );
            }
        }
    }
}

impl SideFacts {
    pub(crate) fn fingerprints(
        &self,
    ) -> impl Iterator<Item = ((&str, &str, u32), (&str, Option<&str>))> {
        self.decls.iter().map(|d| {
            (
                (d.qname.as_str(), d.kind.as_str(), d.line),
                (d.sig.as_str(), d.body.as_deref()),
            )
        })
    }
    pub(crate) fn providers(&self) -> impl Iterator<Item = (&str, &str, u32, &str)> {
        self.sites
            .iter()
            .filter(|s| s.role == "provider" && s.evidence != "dynamic_unknown")
            .map(|s| (s.owner.as_str(), s.key.as_str(), s.line, s.evidence))
    }
}
