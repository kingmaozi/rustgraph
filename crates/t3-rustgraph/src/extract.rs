//! Multi-language Tree-sitter AST extractor (Rust, TypeScript/TSX, JavaScript,
//! Python, Go) plus deterministic SQL DDL extractor.

use crate::types::{EdgeKind, EdgeKind as E, Language, Language as L, SymbolKind, SymbolKind as K};
use std::collections::{HashMap, HashSet};
use t3_core::{T3Error, T3Result, sha256_hex};
use tree_sitter::{Node, Parser};

/// Extracted structural symbol before SQLite insertion.
#[derive(Debug, Clone)]
pub struct ExtractedSymbol {
    pub id: String,
    pub name: String,
    pub qualified_name: String,
    pub kind: SymbolKind,
    pub signature: String,
    pub line_start: u32,
    pub line_end: u32,
    pub line_span: u32,
    pub param_count: u32,
    pub body_hash: String,
    pub visibility: String,
    pub is_exported: bool,
}

/// Extracted directed relationship before cross-file resolution.
#[derive(Debug, Clone)]
pub struct ExtractedEdge {
    pub src_symbol_id: String,
    pub dst_name: String,
    pub dst_qualifier: String,
    pub dst_scope_rel: String,
    pub edge_kind: EdgeKind,
    pub line: u32,
    pub confidence: f64,
}

/// Complete extraction result for a single source file.
#[derive(Debug, Clone, Default)]
pub struct FileExtraction {
    pub truncated: bool,
    pub line_count: u32,
    pub symbols: Vec<ExtractedSymbol>,
    pub edges: Vec<ExtractedEdge>,
}

mod bindings;
mod members;
mod side;
pub use side::DECL_FP_VERSION;
pub(crate) use side::SideFacts;
#[cfg(any(feature = "lang-systems", feature = "lang-apple", feature = "lang-jvm"))]
mod extended;

pub(crate) fn make_stable_symbol_key(wt: &str, rel: &str, qname: &str, kind: SymbolKind) -> String {
    let raw = format!("{wt}\0{rel}\0{qname}\0{}", kind.as_str());
    sha256_hex(raw.as_bytes())[..20].to_owned()
}

fn make_symbol_id(wt: &str, rel: &str, qname: &str, kind: SymbolKind, line_start: u32) -> String {
    let raw = format!("{wt}\0{rel}\0{qname}\0{}\0{line_start}", kind.as_str());
    sha256_hex(raw.as_bytes()).chars().take(20).collect()
}

fn file_anchor_id(wt: &str, rel: &str) -> String {
    make_symbol_id(wt, rel, rel, K::Module, 1)
}

fn node_text<'a>(node: Node<'_>, source: &'a [u8]) -> &'a str {
    node.utf8_text(source).unwrap_or("")
}

fn field<'a>(node: Node<'_>, key: &str, source: &'a [u8]) -> Option<&'a str> {
    node.child_by_field_name(key).map(|v| node_text(v, source))
}

fn named<'a>(node: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    field(node, "name", source)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn vis_flag(exported: bool) -> (&'static str, bool) {
    (if exported { "pub" } else { "private" }, exported)
}

fn join_qname(owner: Option<&str>, sep: &str, name: &str) -> String {
    owner.map_or_else(|| name.to_owned(), |o| format!("{o}{sep}{name}"))
}

fn single_line_signature(raw: &str, max_chars: usize) -> String {
    let head = raw.split('{').next().unwrap_or(raw);
    let s = head.split_whitespace().collect::<Vec<_>>().join(" ");
    s.trim_end_matches([':', ';', '='])
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

fn normalized_body_hash(raw_body: &str, line_span: u32) -> String {
    let norm = (line_span >= 8)
        .then(|| raw_body.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|n| n.len() >= 80);
    norm.map_or_else(String::new, |n| {
        sha256_hex(n.as_bytes()).chars().take(16).collect()
    })
}

fn clean_ident(raw: &str) -> String {
    raw.trim().trim_matches(['"', '\'', '`', ';']).to_owned()
}

fn tail_ident(raw: &str) -> String {
    let c = clean_ident(raw);
    c.rsplit(['.', ':', '/'])
        .find(|s| !s.is_empty())
        .unwrap_or(&c)
        .to_owned()
}

fn has_word(list: &str, w: &str) -> bool {
    list.split(' ').any(|x| x == w)
}

fn has_word_ci(list: &str, w: &str) -> bool {
    list.split(' ').any(|x| x.eq_ignore_ascii_case(w))
}

fn count_params(node: Node<'_>) -> u32 {
    const KINDS: &str = "parameter self_parameter required_parameter optional_parameter \
        rest_parameter identifier typed_parameter default_parameter typed_default_parameter \
        parameter_declaration variadic_parameter_declaration variadic_parameter formal_parameter \
        assignment_pattern rest_pattern object_pattern array_pattern";
    let n = node
        .children(&mut node.walk())
        .filter(|x| x.is_named() && has_word(KINDS, x.kind()))
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

type SymMeta<'a> = (&'a str, &'a str, K, (&'a str, bool));
type Sig<'a> = (&'a str, usize);
type Bounds = (u32, u32, u32);

fn make_symbol(
    loc: (&str, &str),
    meta: SymMeta<'_>,
    sig: Sig<'_>,
    bounds: Bounds,
    call: (u32, String),
) -> ExtractedSymbol {
    let ((wt, rel), (name, qname, kind, (vis, is_exported))) = (loc, meta);
    let (line_start, line_end, line_span) = bounds;
    ExtractedSymbol {
        id: make_symbol_id(wt, rel, qname, kind, line_start),
        name: name.to_owned(),
        qualified_name: qname.to_owned(),
        kind,
        signature: single_line_signature(sig.0, sig.1),
        line_start,
        line_end,
        line_span,
        param_count: call.0,
        body_hash: call.1,
        visibility: vis.to_owned(),
        is_exported,
    }
}

fn make_edge(src: &str, kind: E, dst: (&str, &str, &str), line: u32, conf: f64) -> ExtractedEdge {
    ExtractedEdge {
        src_symbol_id: src.to_owned(),
        dst_name: dst.0.to_owned(),
        dst_qualifier: dst.1.to_owned(),
        dst_scope_rel: dst.2.to_owned(),
        edge_kind: kind,
        line,
        confidence: conf,
    }
}

// A promoted revision can outlive its original worktree. Salt both
// declarations and file anchors, leaving base IDs and stable keys unchanged.
pub(crate) fn id_scope<'a>(wt: &'a str, sha: &str) -> std::borrow::Cow<'a, str> {
    if wt.is_empty() {
        wt.into()
    } else {
        format!(
            "{wt}\0{sha}\0{}\0{}\0{}\0{}",
            crate::store::EXTRACTOR_VERSION,
            crate::store::EXTRACTOR_REV,
            crate::store::DOC_VERSION,
            crate::store::TEST_SCOPE_VERSION
        )
        .into()
    }
}

/// Extracts symbols and directed edges for one source file.
pub fn extract_file(wt: &str, rel: &str, lang: Language, source: &str) -> T3Result<FileExtraction> {
    let scope = if wt.is_empty() {
        wt.into()
    } else {
        id_scope(wt, &sha256_hex(source.as_bytes()))
    };
    extract_with_facts(
        &scope,
        rel,
        lang,
        source,
        &mut Vec::new(),
        &mut SideFacts::default(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeFact {
    pub symbol_id: String,
    pub target: String,
    pub factory: bool,
}

fn ts_language(lang: Language) -> Option<tree_sitter::Language> {
    Some(match lang {
        L::Rust => tree_sitter_rust::LANGUAGE.into(),
        L::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        L::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        L::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        L::Python => tree_sitter_python::LANGUAGE.into(),
        L::Go => tree_sitter_go::LANGUAGE.into(),
        #[cfg(feature = "lang-systems")]
        L::Shell => tree_sitter_bash::LANGUAGE.into(),
        #[cfg(feature = "lang-apple")]
        L::Swift => tree_sitter_swift::LANGUAGE.into(),
        #[cfg(feature = "lang-systems")]
        L::C => tree_sitter_c::LANGUAGE.into(),
        #[cfg(feature = "lang-systems")]
        L::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        #[cfg(feature = "lang-systems")]
        L::PowerShell => tree_sitter_powershell::LANGUAGE.into(),
        #[cfg(feature = "lang-jvm")]
        L::Java => tree_sitter_java::LANGUAGE.into(),
        #[cfg(feature = "lang-jvm")]
        L::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
        #[cfg(feature = "lang-apple")]
        L::ObjC => tree_sitter_objc::LANGUAGE.into(),
        #[cfg(feature = "lang-systems")]
        L::Zig => tree_sitter_zig::LANGUAGE.into(),
        _ => return None,
    })
}

pub(crate) fn extract_with_facts(
    wt: &str,
    rel: &str,
    lang: Language,
    source: &str,
    facts: &mut Vec<TypeFact>,
    side: &mut SideFacts,
) -> T3Result<FileExtraction> {
    let lines = source.lines().count().max(usize::from(!source.is_empty()));
    let line_count = u32::try_from(lines).unwrap_or(u32::MAX);
    thread_local! {
        static PARSERS: std::cell::RefCell<HashMap<Language, Parser>> = Default::default();
    }
    if lang == L::Sql {
        return Ok(extract_sql(wt, rel, source, line_count, side));
    }
    // .h remains C in the public census. Select a richer grammar only
    // when a shared header actually contains Objective-C or C++ declarations.
    #[cfg(any(feature = "lang-systems", feature = "lang-apple"))]
    let lang = if lang == L::C && rel.ends_with(".h") {
        extended::header_language(source)
    } else {
        lang
    };
    let tree = PARSERS.with_borrow_mut(|cache| -> T3Result<_> {
        let p = match cache.entry(lang) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let Some(ts) = ts_language(lang) else {
                    return Ok(None);
                };
                let mut p = Parser::new();
                p.set_language(&ts)
                    .map_err(|err| T3Error::Other(format!("tree-sitter language error: {err}")))?;
                e.insert(p)
            }
        };
        Ok(p.parse(source, None))
    })?;
    let Some(tree) = tree else {
        return Ok(FileExtraction {
            line_count,
            ..FileExtraction::default()
        });
    };
    let file_sym_id = file_anchor_id(wt, rel);
    let mut ctx = WalkCtx {
        in_test_scope: false,
        truncated: false,
        side,
        facts,
        worktree_id: wt,
        rel_path: rel,
        lang,
        source: source.as_bytes(),
        file_sym_id: &file_sym_id,
        symbols: Vec::new(),
        edges: Vec::new(),
        cjs_exports: Vec::new(),
        object_owners: HashMap::new(),
        import_names: HashSet::new(),
        call_bindings: HashMap::new(),
        hoisted_vars: HashMap::new(),
        js_block_names: std::cell::RefCell::new(HashMap::new()),
        seen_edges: HashSet::new(),
    };
    #[cfg(any(feature = "lang-systems", feature = "lang-apple", feature = "lang-jvm"))]
    if !matches!(
        lang,
        L::Rust | L::TypeScript | L::Tsx | L::JavaScript | L::Python | L::Go
    ) {
        extended::extract(&mut ctx, tree.root_node());
    } else {
        ctx.walk(tree.root_node(), None, None, false, 0);
    }
    #[cfg(not(any(feature = "lang-systems", feature = "lang-apple", feature = "lang-jvm")))]
    ctx.walk(tree.root_node(), None, None, false, 0);
    if lang == L::Rust && (rel == "build.rs" || rel.ends_with("/build.rs")) {
        ctx.audit_build(tree.root_node());
    }
    ctx.finish();
    if ctx.truncated {
        eprintln!(
            "rustgraph: ast_depth limit {MAX_AST_DEPTH} reached in {rel:?}; extraction incomplete"
        );
    }
    Ok(FileExtraction {
        line_count,
        truncated: ctx.truncated,
        symbols: ctx.symbols,
        edges: ctx.edges,
    })
}

const MAX_AST_DEPTH: usize = 384;

struct WalkCtx<'a> {
    in_test_scope: bool,
    truncated: bool,
    side: &'a mut SideFacts,
    facts: &'a mut Vec<TypeFact>,
    worktree_id: &'a str,
    rel_path: &'a str,
    lang: Language,
    source: &'a [u8],
    file_sym_id: &'a str,
    symbols: Vec<ExtractedSymbol>,
    edges: Vec<ExtractedEdge>,
    cjs_exports: Vec<(&'a str, &'a str, u32)>,
    object_owners: HashMap<usize, String>,
    import_names: HashSet<String>,
    // Transient lexical evidence, never serialized as a project qualifier.
    call_bindings: HashMap<usize, (String, bool)>,
    hoisted_vars: HashMap<usize, HashSet<String>>,
    js_block_names: std::cell::RefCell<HashMap<usize, HashSet<&'a str>>>,
    seen_edges: HashSet<(String, &'static str, String, u32)>,
}

impl<'a> WalkCtx<'a> {
    fn f(&self, n: Node<'_>, k: &str) -> Option<&'a str> {
        field(n, k, self.source)
    }

    fn txt(&self, n: Node<'_>) -> &'a str {
        node_text(n, self.source)
    }

    fn push_edge(&mut self, src: &str, kind: E, dst: String, line: u32, conf: f64) {
        let t = dst.trim();
        if !t.is_empty() {
            self.push_scoped(src, kind, (t, "", ""), t, (line, conf));
        }
    }

    fn push_scoped(&mut self, src: &str, k: E, dst: (&str, &str, &str), key: &str, at: (u32, f64)) {
        if self.seen_edges.insert((
            src.to_owned(),
            k.as_str(),
            key.to_owned(),
            if k == E::Calls || (k == E::References && !dst.1.starts_with("@field")) {
                at.0
            } else {
                0
            },
        )) {
            self.edges.push(make_edge(src, k, dst, at.0, at.1));
        }
    }

    fn rpc_or_sql(&mut self, src: &str, literal: &str, line: u32) {
        let inner = literal.trim().trim_matches(['"', '\'', '`']);
        if inner.is_empty() || inner.len() > 2048 {
            return;
        }
        if "/api/ /v1/ /rpc/".split(' ').any(|p| inner.starts_with(p))
            && !inner.contains(char::is_whitespace)
        {
            self.push_scoped(src, E::RouteHandler, (inner, "", ""), inner, (line, 0.85));
        }
    }

    fn push_sym(&mut self, m: SymMeta<'_>, s: Sig<'_>, b: Bounds, c: (u32, String)) -> String {
        let sym = make_symbol((self.worktree_id, self.rel_path), m, s, b, c);
        let id = sym.id.clone();
        self.symbols.push(sym);
        id
    }

    fn rust_attr(&self, node: Node<'_>, wanted: &[&str]) -> Option<String> {
        let mut prev = node.prev_named_sibling();
        while let Some(attr) = prev {
            match attr.kind() {
                "attribute_item" => {
                    let text: String = self.txt(attr).split_whitespace().collect();
                    if wanted.contains(&text.as_str()) {
                        return Some(text);
                    }
                }
                "line_comment" | "block_comment" => {}
                _ => break,
            }
            prev = attr.prev_named_sibling();
        }
        None
    }

    fn rust_test_attr(&self, node: Node<'_>) -> Option<&'static str> {
        let mut test_scope = self.in_test_scope;
        let mut prev = node.prev_named_sibling();
        while let Some(attr) = prev {
            match attr.kind() {
                "attribute_item" => {
                    let text: String = self.txt(attr).split_whitespace().collect();
                    test_scope |= text == "#[cfg(test)]";
                    let norm = if text == "#[test]" {
                        Some("#[test]")
                    } else if text == "#[tokio::test]" || text.starts_with("#[tokio::test(") {
                        Some("#[tokio::test]")
                    } else if text == "#[rstest]"
                        || text.starts_with("#[rstest(")
                        || text.starts_with("#[rstest::rstest")
                    {
                        Some("#[rstest]")
                    } else if text.starts_with("#[async_std::test") {
                        Some("#[async_std::test]")
                    } else if text.starts_with("#[actix_rt::test") {
                        Some("#[actix_rt::test]")
                    } else if text.starts_with("#[sqlx::test") {
                        Some("#[sqlx::test]")
                    } else if text.starts_with("#[wasm_bindgen_test") {
                        Some("#[wasm_bindgen_test]")
                    } else if text.starts_with("#[test_case(") {
                        Some("#[test_case]")
                    } else {
                        None
                    };
                    if norm.is_some() {
                        return norm;
                    }
                }
                "line_comment" | "block_comment" => {}
                _ => break,
            }
            prev = attr.prev_named_sibling();
        }
        test_scope.then_some("#[cfg(test)]")
    }

    // Signatures are outside the normal body walk. Stop at named paths so
    // their components never become additional unqualified references.
    fn signature_types(&mut self, n: Node<'_>, id: &str, depth: usize) {
        if depth >= MAX_AST_DEPTH {
            self.truncated = true;
            return;
        }
        if self.type_node(n, id) {
            return;
        }
        for child in n.named_children(&mut n.walk()) {
            if Some(child) != n.child_by_field_name("body")
                && Some(child) != n.child_by_field_name("value")
                || n.kind() == "type_alias_declaration"
            {
                self.signature_types(child, id, depth + 1);
            }
        }
    }

    fn type_node(&mut self, n: Node<'_>, src: &str) -> bool {
        if !matches!(self.lang, L::Rust | L::TypeScript | L::Tsx) {
            return false;
        }
        match n.kind() {
            "scoped_type_identifier" if self.txt(n).contains('<') => return false,
            "type_identifier" | "scoped_type_identifier" | "nested_type_identifier" => {}
            "identifier" | "member_expression"
                if n.parent().is_some_and(|p| p.kind() == "type_query") => {}
            _ => return false,
        }
        let ty = self.txt(n);
        if n.parent().is_some_and(|p| {
            matches!(
                p.kind(),
                "type_binding" | "associated_type" | "type_parameter" | "scoped_type_identifier"
            ) && p.child_by_field_name("name") == Some(n)
        }) {
            return true;
        }
        if !self.bound_type(n, ty) {
            self.type_ref(src, ty, Self::line(n));
        }
        true
    }

    fn bound_type(&self, n: Node<'_>, ty: &str) -> bool {
        let head = ty.split([':', '.']).next().unwrap_or("");
        std::iter::successors(n.parent(), |p| p.parent()).any(|p| {
            let params = if p.kind() == "type_parameters" {
                Some(p)
            } else {
                p.child_by_field_name("type_parameters")
            };
            params.is_some_and(|ps| {
                ps.named_children(&mut ps.walk())
                    .any(|t| self.f(t, "name") == Some(head) || self.txt(t) == head)
            }) || (matches!(
                p.kind(),
                "struct_item"
                    | "enum_item"
                    | "trait_item"
                    | "type_item"
                    | "type_alias_declaration"
                    | "class_declaration"
                    | "interface_declaration"
                    | "enum_declaration"
            ) && self.f(p, "name") == Some(ty))
        })
    }

    fn push_fn(&mut self, ns: (Node<'_>, Node<'_>), m: SymMeta<'_>) -> String {
        let ((sig_n, fn_n), b) = (ns, Self::line_bounds(ns.0));
        let params = fn_n
            .child_by_field_name("parameters")
            .map_or(0, count_params);
        let body = fn_n.child_by_field_name("body");
        let hash = body.map_or_else(String::new, |x| normalized_body_hash(self.txt(x), b.2));
        let mut prefix = String::new();
        if self.lang == L::Rust {
            if let Some(test_attr) = self.rust_test_attr(sig_n) {
                prefix.push_str(test_attr);
                prefix.push(' ');
            }
            if let Some(inline_attr) = self.rust_attr(sig_n, &["#[inline]", "#[inline(always)]"]) {
                prefix.push_str(&inline_attr);
                prefix.push(' ');
            }
        }
        let limit: usize = if m.3.1 { 320 } else { 180 };
        let id = self.push_sym(
            m,
            (self.txt(sig_n), limit.saturating_sub(prefix.len())),
            b,
            (params, hash),
        );
        if !prefix.is_empty()
            && let Some(sym) = self.symbols.last_mut()
        {
            sym.signature.insert_str(0, &prefix);
        }
        if matches!(self.lang, L::Rust | L::TypeScript | L::Tsx) {
            self.signature_types(fn_n, &id, 0);
            if fn_n != sig_n
                && let Some(ty) = sig_n.child_by_field_name("type")
            {
                self.signature_types(ty, &id, 0);
            }
        }
        self.record_decl(sig_n, body);
        self.return_fact(fn_n, &id, m.1);
        id
    }

    fn vis(&self, node: Node<'_>, name: &str, exported: bool) -> (&'static str, bool) {
        match self.lang {
            L::Rust => {
                let m = node
                    .children(&mut node.walk())
                    .find(|x| x.kind() == "visibility_modifier");
                let v = match m.map(|x| self.txt(x).trim()) {
                    Some("pub") => "pub",
                    Some(_) => "pub_restricted",
                    None => "private",
                };
                (v, v == "pub")
            }
            L::Python => vis_flag(!name.starts_with('_')),
            L::Go => vis_flag(name.starts_with(char::is_uppercase)),
            _ => vis_flag(exported),
        }
    }

    fn line(node: Node<'_>) -> u32 {
        Self::line_bounds(node).0
    }

    fn walk_body(&mut self, node: Node<'_>, owner: Option<&str>, src: &str, depth: usize) {
        if let Some(body) = node.child_by_field_name("body") {
            let previous = self.in_test_scope;
            self.in_test_scope = previous
                || (node.kind() == "mod_item"
                    && owner.is_some_and(|q| q.rsplit("::").next() == Some("tests")))
                || self.rust_attr(node, &["#[cfg(test)]"]).is_some();
            for ch in body.children(&mut body.walk()) {
                self.walk(ch, owner, Some(src), false, depth + 1);
            }
            self.in_test_scope = previous;
        }
    }

    fn line_bounds(node: Node<'_>) -> (u32, u32, u32) {
        let start = u32::try_from(node.start_position().row + 1).unwrap_or(u32::MAX);
        let end = u32::try_from(node.end_position().row + 1).unwrap_or(start);
        (start, end, end.saturating_sub(start).saturating_add(1))
    }

    fn walk_field(
        &mut self,
        node: Node<'_>,
        key: &str,
        owner: Option<&str>,
        sym_id: Option<&str>,
        depth: usize,
    ) {
        if let Some(child) = node.child_by_field_name(key) {
            self.walk(child, owner, sym_id, false, depth + 1);
        }
    }

    fn walk(
        &mut self,
        node: Node<'_>,
        owner: Option<&str>,
        sym_id: Option<&str>,
        exported: bool,
        depth: usize,
    ) {
        if depth >= MAX_AST_DEPTH {
            self.truncated = true;
            return;
        }
        const STRS: &str =
            "string_literal raw_string_literal string template_string interpreted_string_literal";
        let (kind, src) = (node.kind(), sym_id.unwrap_or(self.file_sym_id));
        if matches!(kind, "call_expression" | "call") {
            self.contract_call(node, src);
            return self.call(node, owner, src, depth);
        }
        self.reference(node, owner, src);
        if self.type_node(node, src) {
            return;
        }
        if has_word("struct_expression composite_literal new_expression", kind)
            && let Some(ty) = self.expression_type(node)
            && !self.bound_type(node, ty)
        {
            self.type_ref(src, ty, Self::line(node));
        }
        if self.handle(node, owner, src, exported, depth).is_some() {
            return;
        }
        let is_str = has_word(STRS, kind);
        if is_str {
            self.contract_literal(node, src);
            self.rpc_or_sql(src, self.txt(node), Self::line(node));
        }
        for child in node.named_children(&mut node.walk()) {
            if !is_str || matches!(child.kind(), "interpolation" | "template_substitution") {
                self.walk(child, owner, sym_id, exported, depth + 1);
            }
        }
    }

    fn ddl_initializer<'t>(&self, node: Node<'t>) -> Option<Node<'t>> {
        let value = match (self.lang, node.kind()) {
            (L::Python, "assignment") => node.child_by_field_name("right")?,
            (L::Go, "const_spec" | "var_spec") => {
                node.child_by_field_name("value")?.named_child(0)?
            }
            (L::Tsx | L::TypeScript | L::JavaScript, "variable_declarator") => {
                node.child_by_field_name("value")?
            }
            _ => return None,
        };
        let text = side::literal(value, self.source)?;
        (text
            .as_bytes()
            .windows(6)
            .any(|b| b.eq_ignore_ascii_case(b"create"))
            && sql_statements(text)
                .iter()
                .any(|tokens| side::inline_definition(tokens).is_some()))
        .then_some(value)
    }

    fn handle(
        &mut self,
        node: Node<'_>,
        owner: Option<&str>,
        src: &str,
        exp: bool,
        depth: usize,
    ) -> Option<()> {
        const SKIP_M: &str =
            "matches format vec println eprintln panic assert assert_eq assert_ne debug_assert";
        const JS_FNS: &str = "function_declaration function_expression \
            generator_function_declaration method_definition method_signature";
        const JS_VARS: &str = "variable_declarator public_field_definition field_definition";
        const GO_FNS: &str = "function_declaration method_declaration method_elem method_spec";
        let (kind, line, s) = (node.kind(), Self::line(node), self.source);
        let is_js = matches!(self.lang, L::TypeScript | L::Tsx | L::JavaScript);
        if is_js && kind == "assignment_expression" && src == self.file_sym_id {
            return self.common_js(node, src, depth);
        }
        if is_js
            && kind == "object"
            && let Some(q) = self.object_owners.remove(&node.start_byte())
        {
            self.object_members(node, Some(&q), src, depth);
            return Some(());
        }
        let handled = match (self.lang, kind) {
            (L::Rust, "use_declaration") => {
                if let Some(arg) = node.child_by_field_name("argument") {
                    self.rust_use(
                        arg,
                        "",
                        src,
                        self.vis(node, "", false).0 != "private",
                        depth + 1,
                    );
                }
                true
            }
            (L::Rust, "impl_item") => {
                self.signature_types(node, src, depth);
                let ty = field(node, "type", s)
                    .map_or_else(String::new, |t| single_line_signature(t, 80));
                let clean = ty.split('<').next().unwrap_or(&ty).trim();
                let tr =
                    field(node, "trait", s).map(|t| tail_ident(t.split('<').next().unwrap_or("")));
                if let Some(tr) = tr.filter(|t| !clean.is_empty() && !t.is_empty()) {
                    let sc = join_qname(owner, "::", clean);
                    self.edges
                        .push(make_edge(src, E::Implements, (&tr, "", &sc), line, 0.95));
                }
                self.walk_body(
                    node,
                    (!clean.is_empty()).then_some(clean).or(owner),
                    src,
                    depth,
                );
                true
            }
            (L::Rust, "macro_definition")
                if self.rust_attr(node, &["#[macro_export]"]).is_some() =>
            {
                let name = named(node, s)?;
                let sig = format!("#[macro_export] macro_rules! {name}");
                self.push_sym(
                    (name, name, K::Function, ("pub", true)),
                    (&sig, 320),
                    Self::line_bounds(node),
                    (0, String::new()),
                );
                self.record_decl(node, None);
                true
            }
            (L::Rust, "extern_crate_declaration")
                if self.rust_attr(node, &["#[macro_use]"]).is_some() =>
            {
                let path = format!("{}::*", named(node, s)?);
                self.import(src, (&path, "@macro_use", &path), line, false);
                true
            }
            (L::Rust, "macro_invocation") => {
                if let Some(path) =
                    field(node, "macro", s).map(|raw| raw.split_whitespace().collect::<String>())
                    && !has_word_ci(SKIP_M, &tail_ident(&path))
                {
                    let scope = path.rsplit_once("::").map_or("", |(q, _)| q);
                    self.push_scoped(
                        src,
                        E::Calls,
                        (&path, scope, "@macro"),
                        &format!("{path}!"),
                        (line, 0.75),
                    );
                }
                for c in node
                    .children(&mut node.walk())
                    .filter(|x| x.kind() != "identifier")
                {
                    self.walk(c, owner, Some(src), false, depth + 1);
                }
                true
            }
            (_, "export_statement" | "import_statement")
                if is_js && node.child_by_field_name("source").is_some() =>
            {
                self.js_import(node, src);
                true
            }
            (_, "export_statement") if is_js => {
                let is_def = node
                    .children(&mut node.walk())
                    .any(|n| n.kind() == "default");
                for child in node.named_children(&mut node.walk()) {
                    let prev = self.symbols.len();
                    self.walk(child, owner, Some(src), true, depth + 1);
                    if is_def && let Some(sym) = self.symbols.get_mut(prev) {
                        sym.signature = format!("export default {}", sym.signature);
                    }
                }
                true
            }
            (L::Python, "decorated_definition") => {
                self.walk_field(node, "definition", owner, Some(src), depth);
                true
            }
            (L::Python, "import_statement" | "import_from_statement") => {
                self.python_import(node, src);
                true
            }
            (L::Go, "import_spec") => {
                if let Some(raw) = field(node, "path", s) {
                    let path = clean_ident(raw);
                    let alias = field(node, "name", s)
                        .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(""));
                    let (original, local) = if alias == "." {
                        ("*", "")
                    } else {
                        (path.as_str(), alias)
                    };
                    self.import(src, (original, local, &path), line, false);
                }
                true
            }
            _ => false,
        };
        if handled {
            return Some(());
        }
        let fn_spec = match (self.lang, kind) {
            (L::Rust, "function_item" | "function_signature_item")
            | (L::Python, "function_definition") => {
                let sk = owner.map_or(K::Function, |_| K::Method);
                Some((node, named(node, s)?, sk, owner))
            }
            (_, k) if is_js && has_word(JS_FNS, k) => {
                let nm = field(node, "name", s).unwrap_or("default");
                let skip = (k == "function_expression" && !exp) || nm.is_empty();
                let sk = if k.starts_with("method_") {
                    K::Method
                } else {
                    K::Function
                };
                (!skip).then_some((node, nm, sk, owner))
            }
            (_, k) if is_js && has_word(JS_VARS, k) => {
                let nm = field(node, "name", s)
                    .or_else(|| field(node, "property", s))?
                    .trim();
                let vn = node.child_by_field_name("value")?;
                (!nm.is_empty() && matches!(vn.kind(), "arrow_function" | "function_expression"))
                    .then_some((vn, nm, K::Function, owner))
            }
            (L::Go, k) if has_word(GO_FNS, k) => {
                let sk = if k != "function_declaration" {
                    K::Method
                } else {
                    K::Function
                };
                Some((
                    node,
                    named(node, s)?,
                    sk,
                    self.receiver(node).map(|(_, t)| t).or(owner),
                ))
            }
            _ => None,
        };
        if let Some((fn_n, name, sk, q_owner)) = fn_spec {
            let sep = if matches!(self.lang, L::Rust | L::Go) {
                "::"
            } else {
                "."
            };
            let (q, vis) = (join_qname(q_owner, sep, name), self.vis(node, name, exp));
            if self.lang == L::Rust && src != self.file_sym_id {
                self.push_edge(src, E::Contains, q.clone(), line, 1.0);
            }
            let id = self.push_fn((node, fn_n), (name, &q, sk, vis));
            if is_js && let Some(params) = fn_n.child_by_field_name("parameters") {
                for p in params.named_children(&mut params.walk()) {
                    if let Some(v) = p
                        .child_by_field_name("value")
                        .or_else(|| p.child_by_field_name("right"))
                    {
                        self.walk(v, owner, Some(&id), false, depth + 1);
                    }
                }
            }
            if let Some(body) = fn_n.child_by_field_name("body") {
                if self.lang == L::Python {
                    self.python_decorators(node, &id, owner, depth);
                }
                let bo = (self.lang == L::Python).then_some(q.as_str()).or(owner);
                self.walk(body, bo, Some(&id), false, depth + 1);
            }
            return Some(());
        }
        let sk = match kind {
            "struct_item" => K::Struct,
            "enum_item" | "enum_declaration" => K::Enum,
            "trait_item" => K::Trait,
            "type_item" | "type_alias_declaration" => K::TypeAlias,
            "mod_item" => K::Module,
            "const_item" | "static_item" => K::Constant,
            "variable_declarator" | "assignment" | "const_spec" | "var_spec"
                if src == self.file_sym_id && self.ddl_initializer(node).is_some() =>
            {
                K::Constant
            }
            "class_declaration" | "abstract_class_declaration" | "class_definition" => K::Class,
            "interface_declaration" => K::Interface,
            "type_spec" if self.lang == L::Go => {
                match node.child_by_field_name("type").map(|t| t.kind()) {
                    Some("struct_type") => K::Struct,
                    Some("interface_type") => K::Interface,
                    _ => K::TypeAlias,
                }
            }
            _ => return None,
        };
        let name = if kind == "assignment" {
            field(node, "left", s)?
        } else {
            named(node, s)?
        };
        let q = join_qname(owner.filter(|_| self.lang == L::Rust), "::", name);
        if kind == "mod_item" && node.child_by_field_name("body").is_none() {
            let mut prev = node.prev_named_sibling();
            let mut explicit = None;
            while let Some(attr) = prev.filter(|a| a.kind() == "attribute_item") {
                if let Some((key, value)) = self
                    .txt(attr)
                    .strip_prefix("#[")
                    .and_then(|v| v.strip_suffix(']'))
                    .and_then(|v| v.split_once('='))
                    && key.trim() == "path"
                    && let Some(path) = value
                        .trim()
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                {
                    explicit = Some(format!("mod:{path}"));
                    break;
                }
                prev = attr.prev_named_sibling();
            }
            self.import(
                src,
                (name, name, explicit.as_deref().unwrap_or("mod")),
                line,
                false,
            );
        }
        let m = (name, q.as_str(), sk, self.vis(node, name, exp));
        let id = self.push_sym(
            m,
            (self.txt(node), if m.3.1 { 320 } else { 180 }),
            Self::line_bounds(node),
            (0, String::new()),
        );
        if self.lang == L::Rust
            && (self.in_test_scope || self.rust_attr(node, &["#[cfg(test)]"]).is_some())
            && let Some(sym) = self.symbols.last_mut()
        {
            sym.signature.insert_str(0, "#[cfg(test)] ");
        }
        if matches!(kind, "struct_item" | "type_item") {
            self.rust_decl_fact(node, &id);
        }
        if kind == "enum_item" {
            self.variant_facts(node, &id);
        }
        if kind == "type_item"
            && let Some(ty) = self.f(node, "type")
            && ty.split("::").all(bindings::is_ident)
        {
            self.facts.push(TypeFact {
                symbol_id: id.clone(),
                target: ty.to_owned(),
                factory: false,
            });
        }
        self.record_decl(node, node.child_by_field_name("body"));
        if matches!(
            sk,
            K::Struct | K::Enum | K::Class | K::Interface | K::TypeAlias
        ) {
            self.members(node, &q, m.3.1);
        }
        match self.lang {
            _ if sk == K::Constant => {
                self.signature_types(node, &id, depth);
                self.walk_field(
                    node,
                    if kind == "assignment" {
                        "right"
                    } else {
                        "value"
                    },
                    owner,
                    Some(&id),
                    depth,
                );
            }
            L::Rust => {
                self.signature_types(node, &id, depth);
                self.walk_body(node, Some(&q), &id, depth);
            }
            L::Python => {
                if let Some(supers) = node.child_by_field_name("superclasses") {
                    for x in supers.named_children(&mut supers.walk()) {
                        let b = tail_ident(node_text(x, s));
                        if b != "object" {
                            self.push_edge(&id, E::Extends, b, line, 0.9);
                        }
                    }
                }
                self.walk_field(node, "body", Some(name), Some(&id), depth);
            }
            L::Go => match (sk, node.child_by_field_name("type")) {
                (K::Interface, Some(ty)) => self.walk(ty, Some(name), Some(&id), false, depth + 1),
                (K::Struct, Some(ty)) => {
                    if let Some(fs) = ty.named_child(0) {
                        for f in fs.named_children(&mut fs.walk()) {
                            self.member(f, name, m.3.1);
                            if f.child_by_field_name("name").is_none()
                                && let Some(t) = field(f, "type", s)
                            {
                                self.push_edge(&id, E::Extends, tail_ident(t), line, 0.9);
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => {
                self.signature_types(node, &id, depth);
                for ch in node.children(&mut node.walk()) {
                    match ch.kind() {
                        "class_heritage" | "extends_type_clause" => {
                            self.heritage(ch, &id, E::Extends)
                        }
                        "class_body" | "interface_body" => {
                            self.walk(ch, Some(name), Some(&id), false, depth + 1)
                        }
                        _ => {}
                    }
                }
            }
        }
        Some(())
    }

    fn python_decorators(&mut self, node: Node<'_>, id: &str, owner: Option<&str>, depth: usize) {
        let Some(p) = node.parent().filter(|p| p.kind() == "decorated_definition") else {
            return;
        };
        for d in p
            .named_children(&mut p.walk())
            .filter(|d| d.kind() == "decorator")
        {
            let (text, line) = (self.txt(d), Self::line(d));
            let dec = text
                .trim_start_matches('@')
                .split('(')
                .next()
                .unwrap_or("")
                .trim();
            if let Some(sym) = self.symbols.last_mut() {
                sym.signature = format!("{text} {}", sym.signature)
                    .chars()
                    .take(240)
                    .collect();
            }
            self.push_edge(id, E::References, dec.to_owned(), line, 0.95);
            if let Some(args) = d
                .named_child(0)
                .and_then(|c| c.child_by_field_name("arguments"))
            {
                let p = args.named_child(0).filter(|a| a.kind() == "string");
                if let Some(path) = p
                    .map(|a| clean_ident(self.txt(a)))
                    .filter(|p| p.starts_with('/'))
                {
                    self.push_edge(id, E::RouteHandler, path, line, 0.95);
                }
                self.walk(args, owner, Some(id), false, depth + 1);
            }
        }
    }
}

/// Lex only the tokens needed by the structural index. Keep quoted identifiers
/// intact and skip string contents so SQL-looking data cannot become edges.
fn sql_statements(source: &str) -> Vec<Vec<(&str, u32)>> {
    let (mut stmts, mut tokens) = (Vec::new(), Vec::new());
    let mut chars = source.char_indices().peekable();
    let (mut line, mut dollar, mut routine, mut blocks) = (1u32, None, false, 0usize);
    while let Some((start, ch)) = chars.next() {
        let rest = &source[start..];
        if ch.is_whitespace() || rest.starts_with("--") {
            let nl =
                ch == '\n' || (rest.starts_with("--") && chars.by_ref().any(|(_, c)| c == '\n'));
            line += u32::from(nl);
            continue;
        }
        if rest.starts_with("/*") {
            chars.next();
            while let Some((_, c)) = chars.next() {
                line += u32::from(c == '\n');
                if c == '*' && chars.next_if(|(_, c)| *c == '/').is_some() {
                    break;
                }
            }
            continue;
        }
        if ch == '$'
            && let Some(end) = rest[1..].find('$')
            && rest[1..=end]
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_')
            && (dollar.is_none() || dollar == Some(&rest[..end + 2]))
        {
            dollar = dollar.is_none().then_some(&rest[..end + 2]);
            while chars.next_if(|(i, _)| *i < start + end + 2).is_some() {}
            continue;
        }
        if ch == ';' {
            if dollar.is_some() || blocks > 0 {
                tokens.push((&source[start..start + 1], line));
            } else if !tokens.is_empty() {
                stmts.push(std::mem::take(&mut tokens));
                routine = false;
            }
            continue;
        }
        let token_line = line;
        if matches!(ch, '\'' | '"' | '`' | '[') {
            let close = if ch == '[' { ']' } else { ch };
            while let Some((_, c)) = chars.next() {
                line += u32::from(c == '\n');
                if c == close && chars.next_if(|(_, c)| *c == close).is_none() {
                    break;
                }
            }
            if ch == '\'' {
                continue;
            }
        } else if ch.is_alphanumeric() || ch == '_' {
            while chars
                .next_if(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '$'))
                .is_some()
            {}
        }
        let word = &source[start..chars.peek().map_or(source.len(), |(i, _)| *i)];
        let up = word.to_ascii_uppercase();
        if has_word("TRIGGER FUNCTION PROCEDURE", &up)
            && tokens
                .first()
                .is_some_and(|(t, _)| t.eq_ignore_ascii_case("create"))
        {
            routine = true;
        }
        if routine && dollar.is_none() {
            blocks = blocks + usize::from(up == "BEGIN") - usize::from(blocks > 0 && up == "END");
        }
        tokens.push((word, token_line));
    }
    stmts.extend((!tokens.is_empty()).then_some(tokens));
    stmts
}

fn sql_ident<'a>(tokens: &[(&'a str, u32)], i: usize) -> Option<&'a str> {
    sql_identifier(tokens, i, false)
}

fn sql_identifier<'a>(tokens: &[(&'a str, u32)], mut i: usize, inline: bool) -> Option<&'a str> {
    const SKIP: &str = "IF NOT EXISTS ONLY";
    const RES: &str = "SELECT SET OF ON WHERE VALUES OR CASCADE NO RESTRICT";
    while tokens.get(i).is_some_and(|(s, _)| has_word_ci(SKIP, s)) {
        i += 1;
    }
    while tokens.get(i + 1).is_some_and(|t| t.0 == ".") {
        i += 2;
    }
    let w = tokens.get(i)?.0;
    if inline
        && has_word_ci(
            "SELECT INSERT UPDATE DELETE REPLACE WITH ALTER CREATE BEGIN PRAGMA DROP FROM WHERE INTO TABLE VIEW SET VALUES JOIN ON AND OR NOT NULL AS",
            w,
        )
    {
        return None;
    }
    let ok = w.starts_with(|c: char| c.is_alphabetic() || "\"`[_".contains(c));
    (ok && !has_word_ci(RES, w))
        .then(|| w.trim_matches(['"', '`', '[', ']']))
        .filter(|s| !s.is_empty())
}

// For each FROM/JOIN that reads a CTE, record the keyword position. Match
// parentheses once so deeply nested WITH clauses do not rescan their bodies.
fn sql_cte_reads(tokens: &[(&str, u32)]) -> HashSet<usize> {
    let mut reads = HashSet::new();
    if !tokens.iter().any(|t| t.0.eq_ignore_ascii_case("with")) {
        return reads;
    }
    let mut ends = vec![tokens.len(); tokens.len()];
    let (mut stack, mut pending) = (Vec::new(), Vec::new());
    for (i, &(word, _)) in tokens.iter().enumerate() {
        match word {
            "(" => stack.push(i),
            ")" | ";" => {
                while pending.last().is_some_and(|(d, _)| *d == stack.len()) {
                    if let Some((_, s)) = pending.pop() {
                        ends[s] = i;
                    }
                }
                if word == ")"
                    && let Some(open) = stack.pop()
                {
                    ends[open] = i;
                }
            }
            w if w.eq_ignore_ascii_case("with") => pending.push((stack.len(), i)),
            _ => {}
        }
    }
    let at = |i: usize| tokens.get(i).map_or("", |t| t.0);
    let mut bindings = HashMap::<String, Vec<(usize, usize)>>::new();
    for (i, (word, _)) in tokens.iter().enumerate() {
        match word.to_ascii_uppercase().as_str() {
            "WITH" => {
                let (end, rec) = (ends[i], at(i + 1).eq_ignore_ascii_case("recursive"));
                let mut j = i + 1 + usize::from(rec);
                while let Some(name) = sql_ident(tokens, j) {
                    let p = at(j + 1) == "(";
                    j = if p { ends[j + 1] } else { j } + 1;
                    let n = j + 1 + usize::from(at(j + 1).eq_ignore_ascii_case("not"));
                    let open = n + usize::from(at(n).eq_ignore_ascii_case("materialized"));
                    if !at(j).eq_ignore_ascii_case("as") || at(open) != "(" {
                        break;
                    }
                    // Ordinary CTEs may read a physical table of the same name.
                    let next = ends[open] + 1;
                    let start = if rec { open } else { next };
                    bindings
                        .entry(name.to_ascii_lowercase())
                        .or_default()
                        .push((start, end));
                    j = next + 1;
                    if at(next) != "," {
                        break;
                    }
                }
            }
            "FROM" | "JOIN" if at(i + 2) != "." => {
                let key = at(i + 1)
                    .trim_matches(['"', '`', '[', ']'])
                    .to_ascii_lowercase();
                if let Some(scopes) = bindings.get_mut(&key) {
                    scopes.retain(|&(_, end)| i < end);
                    if scopes.iter().any(|&(s, _)| i >= s) {
                        reads.insert(i);
                    }
                }
            }
            _ => {}
        }
    }
    reads
}

fn sql_refs<'a>(
    tokens: &[(&'a str, u32)],
    verb: &str,
    mut on_table: bool,
    inline: bool,
) -> Vec<(E, &'a str, u32)> {
    let (mut refs, mut seen, cte) = (Vec::new(), HashSet::new(), sql_cte_reads(tokens));
    for (i, (word, line)) in tokens.iter().enumerate().filter(|(i, _)| !cte.contains(i)) {
        let ek = match word.to_ascii_uppercase().as_str() {
            "REFERENCES" => E::Extends,
            "FROM" | "JOIN" | "INTO" | "UPDATE" => E::SqlTable,
            "TABLE" if verb == "ALTER" => E::SqlTable,
            "ON" if std::mem::take(&mut on_table) => E::SqlTable,
            _ => continue,
        };
        if let Some(table) = sql_identifier(tokens, i + 1, inline)
            && seen.insert((ek, table))
        {
            refs.push((ek, table, *line));
        }
    }
    refs
}

fn extract_sql(
    wt: &str,
    rel: &str,
    source: &str,
    line_count: u32,
    side: &mut SideFacts,
) -> FileExtraction {
    let mut out = FileExtraction {
        line_count,
        ..FileExtraction::default()
    };
    let mut standalone = Vec::new();
    let sql_sym = |n: &str, k: K, vis: (&str, bool), sig: &str, b| {
        make_symbol((wt, rel), (n, n, k, vis), (sig, 180), b, (0, String::new()))
    };
    for tokens in sql_statements(source) {
        let (first, line_start) = tokens[0];
        let verb = first.to_ascii_uppercase();
        let (mut kind, mut def, mut on_table) = (K::Module, None, false);
        if verb == "CREATE" {
            const MODS: &str = "TEMP TEMPORARY UNIQUE OR REPLACE MATERIALIZED UNLOGGED";
            let mut it = tokens.iter().enumerate().skip(1);
            let Some((i, (w, _))) = it.find(|(_, (w, _))| !has_word_ci(MODS, w)) else {
                continue;
            };
            let k = match w.to_ascii_uppercase().as_str() {
                "TABLE" => K::Table,
                "VIEW" => K::View,
                "FUNCTION" | "PROCEDURE" => K::Function,
                "TRIGGER" => K::Trigger,
                "INDEX" => K::Constant,
                _ => continue,
            };
            let Some(name) = sql_ident(&tokens, i + 1) else {
                continue;
            };
            (kind, on_table, def) = (k, matches!(k, K::Trigger | K::Constant), Some(name));
        } else if !has_word("SELECT WITH INSERT DELETE UPDATE ALTER REPLACE", &verb)
            && !(first == "("
                && tokens
                    .get(1)
                    .is_some_and(|t| t.0.eq_ignore_ascii_case("with")))
        {
            continue;
        }
        let refs = sql_refs(&tokens, &verb, on_table, false);
        if refs.is_empty() && def.is_none() {
            continue;
        }
        let line_end = tokens.last().map_or(line_start, |t| t.1);
        let sig = tokens
            .iter()
            .map(|t| t.0)
            .take(180)
            .collect::<Vec<_>>()
            .join(" ");
        let bounds = (line_start, line_end, line_end - line_start + 1);
        let Some(name) = def.filter(|_| kind != K::Constant) else {
            standalone.push((refs, bounds, sig));
            continue;
        };
        let sym = sql_sym(name, kind, ("pub", true), &sig, bounds);
        side.sql(source, &tokens, &sym, &refs);
        for (ek, table, line) in refs {
            out.edges
                .push(make_edge(&sym.id, ek, (table, "", ""), line, 0.95));
        }
        out.symbols.push(sym);
    }
    let defined: HashSet<_> = out
        .symbols
        .iter()
        .filter(|s| matches!(s.kind, K::Table | K::View))
        .map(|s| s.name.clone())
        .collect();
    let (mut referenced, file_id) = (HashSet::new(), file_anchor_id(wt, rel));
    for (refs, bounds, sig) in standalone {
        for (_, table, line) in refs {
            side.sql_read(source, table, line, &file_id);
            if defined.contains(table) {
                continue;
            }
            let id = if referenced.insert(table) {
                let sym = sql_sym(table, K::Table, ("ref", false), &sig, bounds);
                side.sql_ref(source, table, &sym);
                out.symbols.push(sym);
                out.symbols
                    .last()
                    .map_or(file_id.as_str(), |s| s.id.as_str())
            } else {
                &file_id
            };
            out.edges
                .push(make_edge(id, E::SqlTable, (table, "", ""), line, 0.95));
        }
    }
    out
}
