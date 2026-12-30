//! AST rules for the additional grammars. Bindings live only for the lexical
//! scope that introduced them. No parser or symbol state is shared across files.
use super::*;
use std::{borrow::Cow, mem};

fn is_decl_name(k: &str) -> bool {
    const NAMES: &str =
        "identifier field_identifier qualified_identifier destructor_name operator_name";
    has_word(NAMES, k)
}

#[cfg(any(feature = "lang-systems", feature = "lang-apple"))]
pub(super) fn header_language(source: &str) -> Language {
    let mut lang = L::C;
    for line in source.lines().map(str::trim_start) {
        let has_pre = |ps: &str| ps.split('|').any(|p| line.starts_with(p));
        #[cfg(feature = "lang-apple")]
        if has_pre("@interface |@protocol |@class ") {
            return L::ObjC;
        }
        if cfg!(feature = "lang-systems") && has_pre("class |namespace |template<|template <") {
            lang = L::Cpp;
        }
    }
    lang
}

fn child<'t>(n: Node<'t>, kinds: &str) -> Option<Node<'t>> {
    n.named_children(&mut n.walk())
        .find(|c| has_word(kinds, c.kind()))
}

fn field_str<'a>(n: Node<'_>, key: &str, s: &'a [u8]) -> &'a str {
    super::field(n, key, s).unwrap_or("")
}

fn first<'a>(n: Node<'_>, kinds: &str, s: &'a [u8]) -> &'a str {
    child(n, kinds).map_or("", |v| node_text(v, s))
}

fn inner_declarator(n: Node<'_>) -> Option<Node<'_>> {
    if let Some(d) = n.child_by_field_name("declarator") {
        return Some(d);
    }
    const WRAPS: &str = "pointer_declarator reference_declarator parenthesized_declarator";
    has_word(WRAPS, n.kind()).then(|| {
        n.named_children(&mut n.walk()).find(|c| {
            let k = c.kind();
            k.ends_with("_declarator") || k == "type_identifier" || is_decl_name(k)
        })
    })?
}

fn unwrap_function_declarator(n: Node<'_>) -> Option<Node<'_>> {
    let (mut d, mut func) = (n.child_by_field_name("declarator")?, None);
    loop {
        match d.kind() {
            "function_declarator" => func = Some(d),
            // The operator closest to the name distinguishes *f() from (*f)().
            "pointer_declarator" | "reference_declarator" => func = None,
            "parenthesized_declarator" => {}
            k if is_decl_name(k) => return func,
            _ => return None,
        }
        d = inner_declarator(d)?;
    }
}

fn declarator<'a>(mut n: Node<'_>, s: &'a [u8]) -> &'a str {
    while let Some(d) = inner_declarator(n) {
        n = d;
    }
    node_text(n, s)
}

fn ident(raw: &str) -> &str {
    let s = raw.trim().trim_start_matches(['*', '&', '?', '[', '$']);
    s.split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or("")
}

fn type_path(raw: &str) -> &str {
    const QUALS: &str = "const volatile mut inout weak unowned struct class enum union typename \
        new signed unsigned optional any some";
    let mut raw = raw.split(['<', '(', '{']).next().unwrap_or("").trim();
    loop {
        raw = raw.trim_start_matches(|c: char| c.is_whitespace() || "*&?[]$".contains(c));
        let word = ident(raw);
        if !has_word(QUALS, word) {
            return raw;
        }
        raw = &raw[word.len()..];
    }
}

fn referenced_type(raw: &str, lang: Language) -> &str {
    let path = type_path(raw);
    if lang == L::Cpp && raw.contains("::") {
        return path;
    }
    let tail = path.rsplit("::").next().unwrap_or("");
    ident(tail.rsplit('.').next().unwrap_or(""))
}

fn qualified(owner: &str, name: &str) -> String {
    let name = name.trim_start_matches("::");
    let same = owner.is_empty()
        || name == owner
        || name
            .strip_prefix(owner)
            .is_some_and(|r| r.starts_with("::"));
    join_qname((!same).then_some(owner), "::", name)
}

fn selector<'a>(parts: impl Iterator<Item = &'a str>, args: bool) -> String {
    let mut out = parts.collect::<Vec<_>>().join(":");
    out.extend(args.then_some(':'));
    out
}

fn declaration<'a>(n: Node<'_>, s: &'a [u8], lang: Language) -> Option<(Cow<'a, str>, K)> {
    let name = field_str(n, "name", s);
    let id = || first(n, "identifier simple_name function_name", s);
    let has_body = n.child_by_field_name("body").is_some();
    let (name, k) = match n.kind() {
        "class_declaration" => {
            let head = node_text(n, s).split(['{', ':']).next()?;
            let kw = head.split_whitespace().find_map(|w| match w {
                "struct" => Some(K::Struct),
                "enum" => Some(K::Enum),
                "interface" => Some(K::Interface),
                "class" | "actor" | "extension" => Some(K::Class),
                _ => None,
            });
            (name, kw.unwrap_or(K::Class))
        }
        "protocol_declaration" | "interface_declaration" => {
            (if name.is_empty() { id() } else { name }, K::Interface)
        }
        "enum_declaration" if lang == L::Java => (name, K::Enum),
        "enum_specifier" if has_body => (name, K::Enum),
        "struct_specifier"
            if lang == L::Cpp
                && n.parent().is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "translation_unit" | "declaration_list" | "field_declaration_list"
                    )
                }) =>
        {
            (name, K::Struct)
        }
        "struct_specifier" | "union_specifier" if has_body => (name, K::Struct),
        "type_definition" => (declarator(n, s), K::TypeAlias),
        "variable_declaration" if lang == L::Zig => {
            let c = child(n, "struct_declaration enum_declaration union_declaration")?;
            (
                id(),
                if c.kind() == "enum_declaration" {
                    K::Enum
                } else {
                    K::Struct
                },
            )
        }
        k if (k == "function_definition" && lang != L::Shell)
            || (matches!(k, "declaration" | "field_declaration")
                && unwrap_function_declarator(n).is_some()) =>
        {
            (declarator(n, s), K::Function)
        }
        "init_declaration" => ("init", K::Method),
        "method_definition" | "method_declaration" if lang == L::ObjC => {
            let args = child(n, "method_parameter keyword_declarator").is_some();
            let mut cur = n.walk();
            let parts = n.named_children(&mut cur).filter_map(|x| match x.kind() {
                "identifier" => Some(node_text(x, s)),
                "keyword_declarator" => Some(first(x, "identifier", s)),
                _ => None,
            });
            let sel = selector(parts, args);
            return (!sel.is_empty()).then_some((Cow::Owned(sel), K::Method));
        }
        "record_declaration" | "object_declaration" | "class_specifier" => (name, K::Class),
        "class_implementation" | "class_interface" | "class_statement" => (id(), K::Class),
        "namespace_definition" => (name, K::Module),
        "function_declaration" | "protocol_function_declaration" | "function_definition" => {
            (name, K::Function)
        }
        "function_statement" => (id(), K::Function),
        "class_method_definition" => (id(), K::Method),
        "constructor_declaration" | "method_declaration" => (name, K::Method),
        _ => return None,
    };
    (!name.is_empty()).then_some((Cow::Borrowed(name), k))
}

#[derive(Default)]
struct Scope<'a> {
    owner: String,
    parent: String,
    src: String,
    vars: Vec<(&'a str, &'a str)>,
}

impl<'a> Scope<'a> {
    fn bind(&mut self, n: Node<'_>, s: &'a [u8], lang: Language) -> Option<()> {
        const DECLS: &str = "parameter_declaration declaration local_variable_declaration \
            formal_parameter field_declaration";
        const PROPS: &str = "property_declaration variable_declaration parameter class_parameter";
        let (v, t) = match n.kind() {
            k if has_word(DECLS, k) => {
                let d = n
                    .child_by_field_name("declarator")
                    .or_else(|| n.child_by_field_name("name"))?;
                let (t, nm) = (field_str(n, "type", s), field_str(d, "name", s));
                let v = if nm.is_empty() { declarator(d, s) } else { nm };
                let ty = if matches!(t, "auto" | "var") {
                    field_str(d, "value", s)
                } else {
                    t
                };
                (v, ty)
            }
            k if has_word(PROPS, k) => {
                let raw = node_text(n, s);
                let (lhs, rhs) = raw.split_once('=').unwrap_or((raw, ""));
                let (lhs, ty) = lhs.split_once(':').unwrap_or((lhs, rhs));
                (lhs.split_whitespace().next_back()?, ty)
            }
            "assignment_expression" | "assignment_statement" => {
                let (l, r) = node_text(n, s).strip_prefix('$')?.split_once('=')?;
                (l, r.trim().split(']').next()?)
            }
            _ => return None,
        };
        let (v, t) = (ident(v), referenced_type(t, lang));
        (!v.is_empty() && !t.is_empty()).then(|| self.vars.push((v, t)))
    }

    fn receiver<'b>(&'b self, raw: &'b str) -> &'b str {
        let v = raw.trim().trim_matches(['[', ']', '$', '?', '!', '*', '&']);
        match v {
            "this" | "self" | "Self" => &self.owner,
            "super" => &self.parent,
            _ => self
                .vars
                .iter()
                .rev()
                .find(|(n, _)| *n == v)
                .map_or(v, |(_, ty)| ty),
        }
    }
}

pub(super) fn extract(ctx: &mut WalkCtx<'_>, root: Node<'_>) {
    let mut scope = Scope {
        src: ctx.file_sym_id.to_owned(),
        ..Scope::default()
    };
    visit(ctx, root, &mut scope, 0);
}

fn visit<'a>(ctx: &mut WalkCtx<'a>, n: Node<'_>, scope: &mut Scope<'a>, depth: usize) {
    const SCOPES: &str = "block compound_statement function_body class_body script_block";
    const IMPS: &str = "import import_declaration preproc_include command builtin_function";
    const CALLS: &str =
        "call_expression method_invocation message_expression invokation_expression";
    const TYS: &str = "new_expression object_creation_expression user_type qualified_identifier \
        type_identifier struct_specifier enum_specifier parameter variable_declaration";
    const STRS: &str = "string_literal line_string_literal multi_line_string_literal multiline_string_literal \
        string raw_string raw_string_literal";
    if depth > 384 {
        return;
    }
    let (s, saved) = (ctx.source, scope.vars.len());
    let bounds @ (line, _, span) = WalkCtx::line_bounds(n);
    let decl = declaration(n, s, ctx.lang);
    let boundary = decl.is_some() || has_word(SCOPES, n.kind());
    let prev = if let Some((name, kind)) = decl {
        let q = qualified(&scope.owner, &name);
        let callable = matches!(kind, K::Method | K::Function);
        let in_ns = n.parent().is_some_and(|p| p.kind() == "declaration_list");
        let is_m = callable && q.contains("::") && (name.contains("::") || !in_ns);
        let kind = if is_m { K::Method } else { kind };
        let (short, raw) = (q.rsplit("::").next().unwrap_or(&q), node_text(n, s));
        let proto = (ctx.lang == L::Cpp
            && matches!(n.kind(), "class_specifier" | "struct_specifier")
            && n.child_by_field_name("body").is_none())
            || matches!(n.kind(), "declaration" | "field_declaration")
            || (ctx.lang == L::ObjC && has_word("method_declaration class_interface", n.kind()))
            || (ctx.lang == L::Swift && field_str(n, "declaration_kind", s) == "extension");
        let priv_ = raw.starts_with("private ") || (ctx.lang == L::C && raw.starts_with("static "));
        let params = n
            .child_by_field_name("parameters")
            .or_else(|| child(n, "parameters function_value_parameters"))
            .or_else(|| unwrap_function_declarator(n)?.child_by_field_name("parameters"));
        let v = if priv_ { "private" } else { "public" };
        let vis = if proto { "declaration" } else { v };
        let h = if callable {
            normalized_body_hash(raw, span)
        } else {
            String::new()
        };
        let cm = (params.map_or(0, count_params), h);
        let id = ctx.push_sym((short, &q, kind, (vis, !priv_)), (raw, 200), bounds, cm);
        ctx.record_decl(
            n,
            n.child_by_field_name("body").or_else(|| {
                child(
                    n,
                    "function_body class_body compound_statement block enum_body",
                )
            }),
        );
        if !scope.owner.is_empty() {
            ctx.push_edge(&scope.src, E::Contains, q.clone(), line, 1.0);
        }
        let owner = match kind {
            K::TypeAlias => scope.owner.clone(),
            _ if callable => q.rsplit_once("::").map_or("", |(o, _)| o).to_owned(),
            _ => q,
        };
        let parent = (!callable).then(|| mem::replace(&mut scope.parent, bases(ctx, n, &id, kind)));
        Some((
            mem::replace(&mut scope.src, id),
            mem::replace(&mut scope.owner, owner),
            parent,
        ))
    } else {
        let _ = scope.bind(n, s, ctx.lang);
        None
    };
    match n.kind() {
        nk if has_word(IMPS, nk) => imports_or_command(ctx, n, scope),
        nk if has_word(CALLS, nk) => call(ctx, n, scope),
        nk if has_word(TYS, nk) => {
            let is_f = |k| n.parent().and_then(|p| p.child_by_field_name(k)) == Some(n);
            let spec = matches!(nk, "struct_specifier" | "enum_specifier")
                && n.child_by_field_name("body").is_none();
            let raw = match nk {
                "user_type" => node_text(n, s),
                "qualified_identifier" if ctx.lang == L::Cpp && is_f("type") => node_text(n, s),
                "type_identifier"
                    if n.parent().is_some() && !is_f("name") && !is_f("declarator") =>
                {
                    node_text(n, s)
                }
                _ => field_str(n, if spec { "name" } else { "type" }, s),
            };
            let ty = referenced_type(raw, ctx.lang);
            if !ty.is_empty() && ty != scope.owner && !has_word("void int bool string var auto", ty)
            {
                ctx.push_edge(&scope.src, E::TypeRef, ty.to_owned(), line, 0.9);
            }
        }
        nk if has_word(STRS, nk) => {
            ctx.contract_literal(n, &scope.src);
            let lit = node_text(n, s).trim_matches(['"', '\'', '`']);
            let is_sql = "SELECT |INSERT |DELETE |UPDATE |CREATE TABLE "
                .split('|')
                .any(|k| {
                    lit.get(..k.len())
                        .is_some_and(|p| p.eq_ignore_ascii_case(k))
                });
            if is_sql {
                ctx.rpc_or_sql(&scope.src, lit, line);
            }
        }
        _ => {}
    }
    n.named_children(&mut n.walk())
        .for_each(|c| visit(ctx, c, scope, depth + 1));
    if boundary {
        scope.vars.truncate(saved);
    }
    if let Some((src, owner, parent)) = prev {
        (scope.src, scope.owner) = (src, owner);
        if let Some(p) = parent {
            scope.parent = p;
        }
    }
}

fn bases(ctx: &mut WalkCtx<'_>, n: Node<'_>, id: &str, kind: K) -> String {
    const EXT: &str = "base_class_clause extends_interfaces delegation_specifiers";
    const IMP: &str =
        "super_interfaces protocol_reference_list parameterized_arguments generic_arguments";
    let (s, line, mut parent, mut inherited) = (ctx.source, WalkCtx::line(n), String::new(), false);
    let mut add = |raw: &str, imp: bool| {
        let ty = referenced_type(raw, ctx.lang);
        if !ty.is_empty() {
            if !imp && parent.is_empty() {
                parent = ty.to_owned();
            }
            let ek = if imp { E::Implements } else { E::Extends };
            ctx.push_edge(id, ek, ty.to_owned(), line, 0.95);
        }
    };
    for c in n.named_children(&mut n.walk()) {
        let text = node_text(c, s);
        match c.kind() {
            "superclass" => add(text.trim_start_matches("extends "), false),
            "identifier" if Some(c) == n.child_by_field_name("superclass") => add(text, false),
            "inheritance_specifier" => {
                let imp =
                    !matches!(kind, K::Class | K::Interface) || (kind == K::Class && inherited);
                add(text, imp);
                inherited = true;
            }
            ck if has_word(IMP, ck) || has_word(EXT, ck) => {
                let impls = has_word(IMP, ck);
                for t in c
                    .named_children(&mut c.walk())
                    .filter(|t| t.kind() != "access_specifier")
                {
                    if t.kind() == "type_list" {
                        t.named_children(&mut t.walk())
                            .for_each(|b| add(node_text(b, s), impls));
                    } else {
                        let deleg = t.kind() == "delegation_specifier"
                            && kind != K::Interface
                            && child(t, "constructor_invocation").is_none();
                        add(node_text(t, s), impls || deleg);
                    }
                }
            }
            _ => {}
        }
    }
    parent
}

fn imports_or_command(ctx: &mut WalkCtx<'_>, n: Node<'_>, scope: &Scope<'_>) {
    const SH: &str = "echo cd export local if then fi test [ printf mkdir rm cp mv cat grep sed \
        awk set return exit true false : read shift unset eval trap declare";
    const PS: &str =
        "write-host write-output write-error get-childitem set-location out-null new-object";
    let (s, line) = (ctx.source, WalkCtx::line(n));
    let raw = node_text(n, s).trim();
    let (mut alias, mut name) = ("", Cow::Borrowed("*"));
    let path = match n.kind() {
        "preproc_include" if field_str(n, "path", s).starts_with('"') => field_str(n, "path", s),
        "builtin_function" if raw.starts_with("@import(") => {
            let Some(var) = n.parent().filter(|v| v.kind() == "variable_declaration") else {
                return;
            };
            alias = first(var, "identifier", s);
            raw.trim_start_matches("@import(").trim_end_matches(')')
        }
        "preproc_include" | "builtin_function" => return,
        "command" => {
            let sh = ctx.lang == L::Shell;
            let cmd = field_str(n, if sh { "name" } else { "command_name" }, s);
            if let Some(p) = raw
                .strip_prefix('.')
                .filter(|x| x.starts_with(char::is_whitespace))
            {
                p.trim()
            } else if cmd == "source" || cmd.eq_ignore_ascii_case("Import-Module") {
                if sh {
                    field_str(n, "argument", s)
                } else {
                    let tail = raw.strip_prefix(cmd).unwrap_or("").trim();
                    tail.trim_start_matches("-Name ")
                        .split(" -")
                        .next()
                        .unwrap_or("")
                }
            } else {
                let skip = cmd.is_empty()
                    || (sh && has_word(SH, cmd))
                    || (!sh && (has_word_ci(SH, cmd) || has_word_ci(PS, cmd)));
                if !skip {
                    ctx.push_edge(&scope.src, E::Calls, clean_ident(cmd), line, 0.9);
                }
                return;
            }
        }
        _ => {
            let imp = raw
                .trim_start_matches("import")
                .trim()
                .trim_end_matches(';');
            let tr = imp.trim_start_matches("static ").trim_end();
            let (p, local) = tr.split_once(" as ").unwrap_or((tr, ""));
            let (base, item) = p.rsplit_once('.').unwrap_or(("", p));
            if ctx.lang == L::Swift {
                p.split('.').next().unwrap_or("")
            } else if item == "*" {
                base
            } else {
                alias = if local.is_empty() { item } else { local };
                if imp.starts_with("static ") && !base.is_empty() {
                    name = Cow::Owned(qualified(base.rsplit('.').next().unwrap_or(""), item));
                    base
                } else {
                    name = Cow::Borrowed(item);
                    p
                }
            }
        }
    };
    let norm = clean_ident(path).replace('\\', "/");
    let path = norm.strip_prefix("$PSScriptRoot/").unwrap_or(&norm);
    let path = path.strip_prefix("${PSScriptRoot}/").unwrap_or(path);
    if !path.is_empty() && !path.contains('$') {
        if name == "*" && !matches!(ctx.lang, L::Java | L::Kotlin) {
            name = Cow::Borrowed(path);
        }
        ctx.edges.push(make_edge(
            &scope.src,
            E::Imports,
            (&name, alias, path),
            line,
            1.0,
        ));
    }
}

fn call(ctx: &mut WalkCtx<'_>, n: Node<'_>, scope: &Scope<'_>) {
    let (s, line) = (ctx.source, WalkCtx::line(n));
    let message;
    let (receiver, method) = match n.kind() {
        "method_invocation" => (field_str(n, "object", s), field_str(n, "name", s)),
        "message_expression" => {
            let mut cur = n.walk();
            let ms = n
                .children_by_field_name("method", &mut cur)
                .map(|m| node_text(m, s));
            message = selector(ms, n.children(&mut n.walk()).any(|c| c.kind() == ":"));
            (field_str(n, "receiver", s), message.as_str())
        }
        "invokation_expression" => (
            n.named_child(0).map_or("", |c| node_text(c, s)),
            first(n, "member_name", s),
        ),
        _ => {
            let Some(f) = n
                .child_by_field_name("function")
                .or_else(|| n.named_child(0))
            else {
                return;
            };
            let expr = node_text(f, s);
            ["->", ".", "::"]
                .iter()
                .find_map(|sep| expr.rsplit_once(sep))
                .unwrap_or(("", expr))
        }
    };
    let method = method.trim().split('<').next().unwrap_or("");
    if method.is_empty() || method.contains(['(', ')', ' ', '\n']) {
        return;
    }
    if receiver.is_empty()
        && matches!(ctx.lang, L::Swift | L::Kotlin | L::Cpp)
        && method.starts_with(char::is_uppercase)
    {
        return ctx.push_edge(&scope.src, E::TypeRef, method.to_owned(), line, 0.95);
    }
    // Preserve lexical owner so resolver can bypass its own override.
    let owner: Cow<'_, str> = if ctx.lang == L::ObjC && receiver == "super" {
        if scope.owner.is_empty() {
            return;
        }
        Cow::Owned(format!("super::{}", scope.owner))
    } else {
        Cow::Borrowed(scope.receiver(receiver))
    };
    let dst = qualified(&owner, method);
    ctx.push_scoped(&scope.src, E::Calls, (&dst, &owner, ""), &dst, (line, 0.95));
}
