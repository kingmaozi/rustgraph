//! Language-specific import bindings and lexical receiver resolution.
use super::*;

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn valid_type(raw: &str) -> Option<&str> {
    let r = raw.trim().trim_start_matches(':').trim();
    let r = r
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(r);
    r.split(',').next()?.split('|').find_map(|part| {
        let ty = base_type(part.trim()).rsplit([':', '.']).next()?;
        let ok = !matches!(ty, "null" | "undefined")
            && ty.starts_with(|c: char| c == '_' || c.is_alphabetic())
            && is_ident(ty);
        ok.then_some(ty)
    })
}

fn base_type(raw: &str) -> &str {
    let s = raw
        .trim_start_matches(['&', '*', ' '])
        .trim_start_matches("mut ");
    s.split(['<', '[']).next().unwrap_or("").trim()
}

fn last_child<'t>(n: Node<'t>) -> Option<Node<'t>> {
    n.named_child(n.named_child_count().checked_sub(1)?.try_into().ok()?)
}

fn scan_block_decls<'t>(p: Node<'t>, before: usize, all: bool, mut f: impl FnMut(Node<'t>)) {
    for d in p
        .named_children(&mut p.walk())
        .take_while(|d| d.start_byte() < before)
    {
        let k = d.kind();
        if matches!(k, "lexical_declaration" | "variable_declaration")
            || (all && k == "expression_statement")
        {
            d.named_children(&mut d.walk()).for_each(&mut f);
        } else if all && matches!(k, "let_declaration" | "short_var_declaration") {
            f(d);
        }
    }
}

fn ancestors<T>(mut n: Node<'_>, mut f: impl FnMut(Node<'_>, Node<'_>) -> Option<T>) -> Option<T> {
    while let Some(p) = n.parent() {
        if let Some(res) = f(n, p) {
            return Some(res);
        }
        n = p;
    }
    None
}

fn object_bindings<'a>(pat: Node<'_>, s: &'a [u8]) -> Vec<(&'a str, &'a str)> {
    pat.named_children(&mut pat.walk())
        .filter_map(|p| match p.kind() {
            "shorthand_property_identifier_pattern" => Some((node_text(p, s), node_text(p, s))),
            _ => Some((field(p, "key", s)?, field(p, "value", s)?)),
        })
        .collect()
}

impl<'a> WalkCtx<'a> {
    pub(super) fn import(&mut self, src: &str, dst: (&str, &str, &str), line: u32, reexport: bool) {
        let (raw, local, scope) = dst;
        let full = reexport.then(|| format!("export:{raw}"));
        let name = full.as_deref().unwrap_or(raw);
        if !name.is_empty() {
            self.import_names
                .extend((!local.is_empty()).then(|| local.to_owned()));
            let key = format!("{scope}\0{local}\0{name}");
            self.push_scoped(src, E::Imports, (name, local, scope), &key, (line, 0.95));
        }
    }

    pub(super) fn rust_use(
        &mut self,
        n: Node<'_>,
        prefix: &str,
        src: &str,
        public: bool,
        depth: usize,
    ) {
        if depth >= MAX_AST_DEPTH {
            return;
        }
        match n.kind() {
            "scoped_use_list" => {
                if let Some(l) = n.child_by_field_name("list") {
                    let p = format!("{prefix}{}::", self.f(n, "path").unwrap_or(""));
                    self.rust_use(l, &p, src, public, depth + 1);
                }
            }
            "use_list" => {
                for c in n.named_children(&mut n.walk()) {
                    self.rust_use(c, prefix, src, public, depth + 1);
                }
            }
            "line_comment" | "block_comment" => {}
            k => {
                let raw = (k == "use_as_clause").then(|| self.f(n, "path")).flatten();
                let raw = raw.unwrap_or_else(|| self.txt(n));
                let full = format!("{prefix}{raw}");
                let s = if raw == "self" {
                    prefix.trim_end_matches("::")
                } else {
                    &full
                };
                let path: String = s.split_whitespace().collect();
                let wild = k == "use_wildcard" || raw == "*" || path.ends_with("::*");
                let al = self
                    .f(n, "alias")
                    .unwrap_or_else(|| path.rsplit("::").next().unwrap_or(""));
                self.import(
                    src,
                    (&path, if wild { "" } else { al }, &path),
                    Self::line(n),
                    public,
                );
            }
        }
    }

    pub(super) fn js_import(&mut self, n: Node<'_>, src: &str) {
        const WRAP: &str =
            "import_statement export_statement import_clause named_imports export_clause";
        let path = clean_ident(self.f(n, "source").unwrap_or(""));
        let (exp, line) = (n.kind() == "export_statement", Self::line(n));
        let (mut stack, mut found) = (vec![n], false);
        while let Some(it) = stack.pop() {
            let (orig, alias) = match it.kind() {
                k if has_word(WRAP, k) => {
                    stack.extend(it.named_children(&mut it.walk()));
                    continue;
                }
                "import_specifier" | "export_specifier" => {
                    let nm = self.f(it, "name").unwrap_or("");
                    (nm, self.f(it, "alias").unwrap_or(nm))
                }
                "namespace_import" | "namespace_export" => {
                    ("*", it.named_child(0).map_or("", |a| self.txt(a)))
                }
                "identifier" => ("default", self.txt(it)),
                _ => continue,
            };
            self.import(src, (orig, alias, &path), line, exp);
            found = true;
        }
        if !found {
            self.import(src, (if exp { "*" } else { &path }, "", &path), line, exp);
        }
    }

    pub(super) fn python_import(&mut self, n: Node<'_>, src: &str) {
        let module = self.f(n, "module_name");
        let reexp = module.is_some() && self.rel_path.rsplit('/').next() == Some("__init__.py");
        let (sig, mut found) = (self.txt(n), false);
        for item in n.children_by_field_name("name", &mut n.walk()) {
            let orig = self.f(item, "name").unwrap_or_else(|| self.txt(item));
            let (local, b) = (
                self.f(item, "alias").unwrap_or(orig),
                Self::line_bounds(item),
            );
            let aid = (reexp && orig != local && !local.starts_with('_')).then(|| {
                let m = (local, local, K::Constant, ("pub", true));
                let id = self.push_sym(m, (sig, 180), b, (0, String::new()));
                if let Some(sym) = self.symbols.last() {
                    self.side.alias(self.source, n, item, sym);
                }
                id
            });
            let dst = (orig, local, module.unwrap_or(orig));
            self.import(aid.as_deref().unwrap_or(src), dst, b.0, reexp);
            found = true;
        }
        if !found
            && let Some(m) = module
            && n.named_children(&mut n.walk())
                .any(|c| c.kind() == "wildcard_import")
        {
            self.import(src, ("*", "", m), Self::line(n), reexp);
        }
    }

    pub(super) fn heritage(&mut self, n: Node<'_>, src: &str, kind: EdgeKind) {
        for p in n.named_children(&mut n.walk()) {
            match p.kind() {
                "extends_clause" => self.heritage(p, src, E::Extends),
                "implements_clause" => self.heritage(p, src, E::Implements),
                "type_arguments" | "comment" => {}
                _ => self.push_edge(
                    src,
                    kind,
                    tail_ident(base_type(self.txt(p))),
                    Self::line(p),
                    0.9,
                ),
            }
        }
    }

    pub(super) fn receiver(&self, n: Node<'_>) -> Option<(&'a str, &'a str)> {
        let p = n.child_by_field_name("receiver")?.named_child(0)?;
        Some((
            self.f(p, "name").unwrap_or(""),
            base_type(self.f(p, "type")?),
        ))
    }

    fn binds(&self, d: Node<'_>, raw: &str) -> bool {
        ["pattern", "name", "left"]
            .iter()
            .find_map(|k| self.f(d, k))
            .is_some_and(|p| {
                p.trim_start_matches("mut ")
                    .split(',')
                    .any(|s| s.trim() == raw)
            })
    }

    fn expr_receiver(&self, val: Node<'_>, bind: bool) -> Option<(&'a str, bool)> {
        if let Some(ty) = self.expression_type(val) {
            return Some((ty, false));
        }
        if val.kind() == "identifier" && self.lang == L::Rust {
            let s = self.txt(val);
            return (!bind || s.starts_with(char::is_uppercase)).then_some((s, false));
        }
        let v = (val.kind() == "expression_list")
            .then(|| val.named_child(0))
            .flatten();
        let f = self.f(v.unwrap_or(val), "function")?;
        (!bind || (f != "require" && is_ident(f))).then_some((f, true))
    }

    pub(super) fn return_fact(&mut self, node: Node<'_>, id: &str) {
        let decl = self
            .f(node, "return_type")
            .or_else(|| self.f(node, "result"));
        let fact = decl.and_then(valid_type).map(|ty| (ty, false)).or_else(|| {
            let body = node.child_by_field_name("body")?;
            let implicit = node.kind() == "arrow_function" && body.kind() != "statement_block";
            let mut e = if implicit { body } else { last_child(body)? };
            if e.kind() == "statement_list" {
                e = last_child(e)?;
            }
            let e = match e.kind() {
                "expression_statement" if self.lang == L::Rust => match e.named_child(0)? {
                    f if f.kind() == "return_expression" => f.named_child(0)?,
                    _ if self.txt(e).ends_with(';') => return None,
                    f => f,
                },
                "return_statement" | "return_expression" => e.named_child(0)?,
                _ if implicit || self.lang == L::Rust => e,
                _ => return None,
            };
            self.expr_receiver(e, false)
        });
        if let Some((t, factory)) = fact.filter(|(t, _)| is_ident(t)) {
            let (symbol_id, target) = (id.to_owned(), t.to_owned());
            self.facts.push(TypeFact {
                symbol_id,
                target,
                factory,
            });
        }
    }

    fn binding_type(&self, d: Node<'_>) -> Option<(&'a str, bool)> {
        if let Some(ty) = self.f(d, "type") {
            return Some((base_type(ty.trim_start_matches(':').trim()), false));
        }
        let v = d
            .child_by_field_name("value")
            .or_else(|| d.child_by_field_name("right"))?;
        self.expr_receiver(v, true)
    }

    pub(super) fn expression_type(&self, mut v: Node<'_>) -> Option<&'a str> {
        const UNWRAP: &str =
            "expression_list parenthesized_expression unary_expression reference_expression";
        while has_word(UNWRAP, v.kind()) {
            v = v
                .child_by_field_name("value")
                .or_else(|| v.named_child(0))?;
        }
        match (self.lang, v.kind()) {
            (_, "struct_expression") => self.f(v, "name").map(base_type),
            (_, "composite_literal") => self.f(v, "type").map(base_type),
            (_, "new_expression") => self.f(v, "constructor"),
            (L::Python, "call") => self
                .f(v, "function")
                .filter(|s| s.starts_with(char::is_uppercase)),
            (L::Rust, "call_expression") => {
                self.f(v, "function")?.strip_suffix("::new").map(base_type)
            }
            _ => None,
        }
    }

    pub(super) fn type_ref(&mut self, src: &str, ty: &str, line: u32) {
        let ty = base_type(ty).trim_end_matches("::");
        let name = tail_ident(ty);
        if !name.is_empty() {
            let qual = ty
                .strip_suffix(&name)
                .unwrap_or("")
                .trim_end_matches([':', '.']);
            self.push_scoped(src, E::TypeRef, (&name, qual, ty), ty, (line, 0.95));
        }
    }

    fn js_chain(&self, mut e: Node<'_>, o: Option<&str>) -> Option<String> {
        let mut ms = Vec::new();
        while e.kind() == "call_expression" && ms.len() < 8 {
            let m = e.child_by_field_name("function")?;
            ms.push(self.f(m, "property")?);
            e = m.child_by_field_name("object")?;
        }
        (!ms.is_empty()).then_some(())?;
        let base = self.expression_type(e).or_else(|| {
            self.owner(e, self.txt(e), o)
                .filter(|(_, f)| !f)
                .map(|(t, _)| t)
        })?;
        ms.push(base);
        ms.reverse();
        Some(ms.join("."))
    }

    fn destructured(&self, n: Node<'_>, r: &str, o: Option<&str>) -> Option<(String, String)> {
        ancestors(n, |cur, p| {
            matches!(p.kind(), "statement_block" | "program").then_some(())?;
            let mut hit = None;
            scan_block_decls(p, cur.start_byte(), false, |it| {
                if self.binds(it, r) {
                    hit = None;
                }
                let pat = it
                    .child_by_field_name("name")
                    .filter(|x| x.kind() == "object_pattern");
                if let Some((pat, val)) = pat.zip(it.child_by_field_name("value"))
                    && let Some((k, _)) = object_bindings(pat, self.source)
                        .into_iter()
                        .find(|(_, v)| *v == r)
                {
                    let t = self.txt(val);
                    let ty = self
                        .expression_type(val)
                        .or_else(|| self.owner(it, t, o).filter(|(_, f)| !f).map(|(x, _)| x))
                        .or_else(|| self.import_names.contains(t).then_some(t));
                    hit = ty.map(|ty| (ty.to_owned(), k.to_owned()));
                }
            });
            hit
        })
    }

    fn owner<'b>(&self, n: Node<'_>, r: &'b str, o: Option<&'b str>) -> Option<(&'b str, bool)>
    where
        'a: 'b,
    {
        const BLKS: &str = "block statement_block module program statement_list source_file";
        (!r.is_empty()).then_some(())?;
        if r == "this" || (self.lang == L::Rust && matches!(r, "self" | "Self")) {
            return Some((o.unwrap_or(r), false));
        }
        let py_self = self.lang == L::Python && matches!(r, "self" | "cls" | "super()");
        ancestors(n, |cur, p| {
            if py_self {
                return match p.kind() {
                    "function_definition" if r != "super()" => {
                        let d = p.parent().filter(|d| d.kind() == "decorated_definition");
                        let has = |t| {
                            d.is_some_and(|d| {
                                d.named_children(&mut d.walk()).any(|x| self.txt(x) == t)
                            })
                        };
                        (has("@staticmethod") || (r == "cls") != has("@classmethod"))
                            .then_some(None)
                    }
                    "class_definition" if r == "super()" => {
                        let s = p
                            .child_by_field_name("superclasses")
                            .and_then(|s| s.named_child(0));
                        Some(s.map(|s| (base_type(self.txt(s)), false)))
                    }
                    "class_definition" => Some(self.f(p, "name").map(|t| (t, false))),
                    _ => None,
                };
            }
            if r == "super" && has_word("class_declaration abstract_class_declaration", p.kind()) {
                let h = p
                    .named_children(&mut p.walk())
                    .find(|x| x.kind() == "class_heritage");
                let b = h.and_then(|h| h.named_child(0)).and_then(|b| {
                    if b.kind() == "extends_clause" {
                        b.named_child(0)
                    } else {
                        Some(b)
                    }
                });
                return Some(b.map(|b| (base_type(self.txt(b)), false)));
            }
            if self.lang == L::Go && self.receiver(p).is_some_and(|(nm, _)| nm == r) {
                return Some(self.receiver(p).map(|(_, ty)| (ty, false)));
            }
            if let Some(ps) = p.child_by_field_name("parameters")
                && let Some(param) = ps
                    .named_children(&mut ps.walk())
                    .find(|x| self.binds(*x, r))
            {
                return Some(self.binding_type(param));
            }
            if self.lang == L::Rust && p.kind() == "function_item" {
                return Some(None);
            }
            if has_word(BLKS, p.kind()) {
                let mut hit = None;
                scan_block_decls(p, cur.start_byte(), true, |it| {
                    hit = self.binds(it, r).then_some(it).or(hit);
                });
                return hit.map(|decl| self.binding_type(decl));
            }
            None
        })
        .flatten()
    }

    fn js_require(&mut self, n: Node<'_>, src: &str, line: u32) {
        let arg = n
            .child_by_field_name("arguments")
            .and_then(|a| a.named_child(0));
        let Some(arg) = arg.filter(|a| a.kind() == "string") else {
            return;
        };
        let path = clean_ident(self.txt(arg));
        let name = n
            .parent()
            .filter(|p| p.kind() == "variable_declarator")
            .and_then(|p| p.child_by_field_name("name"));
        match name.map(|p| (p.kind(), p)) {
            Some(("object_pattern", p)) => object_bindings(p, self.source)
                .into_iter()
                .for_each(|(k, v)| self.import(src, (k, v, &path), line, false)),
            Some(("identifier", id)) => self.import(src, ("*", self.txt(id), &path), line, false),
            _ => self.import(src, (&path, "", &path), line, false),
        }
    }

    pub(super) fn call(&mut self, n: Node<'_>, owner: Option<&str>, src: &str, depth: usize) {
        const WRAP_T: &str = "generic_function parenthesized_expression instantiation_expression";
        const SIMPLE_R: &str = "identifier self this super type_identifier";
        'edge: {
            let Some(f) = n.child_by_field_name("function") else {
                break 'edge;
            };
            let line = Self::line(n);
            if f.named_child_count() > 0 {
                self.walk(f, owner, Some(src), false, depth + 1);
            }
            let mut tgt = f;
            while has_word(WRAP_T, tgt.kind())
                && let Some(i) = tgt
                    .child_by_field_name("function")
                    .or_else(|| tgt.named_child(0))
            {
                tgt = i;
            }
            let (recv, mem) = match tgt.kind() {
                "field_expression" => ("value", "field"),
                "member_expression" => ("object", "property"),
                "attribute" => ("object", "attribute"),
                "selector_expression" => ("operand", "field"),
                "scoped_identifier" => ("path", "name"),
                _ => ("", ""),
            };
            let leaf = (mem.is_empty() && tgt.named_child_count() == 0).then(|| self.txt(tgt));
            let raw = self.f(tgt, mem).or(leaf).unwrap_or("");
            let is_js = matches!(self.lang, L::JavaScript | L::TypeScript | L::Tsx);
            if mem.is_empty() && raw == "require" && is_js {
                self.js_require(n, src, line);
                break 'edge;
            }
            let receiver = tgt.child_by_field_name(recv);
            let prefix = receiver.map_or("", |r| self.txt(r));
            let static_p = tgt.kind() == "scoped_identifier";
            let simple = receiver.is_some_and(|r| has_word(SIMPLE_R, r.kind()));
            let ds = (mem.is_empty() && is_js)
                .then(|| self.destructured(n, raw, owner))
                .flatten();
            let (raw, inferred) = match ds.as_ref() {
                Some((ty, key)) => (key.as_str(), Some((ty.as_str(), false))),
                None if (simple && (!static_p || prefix == "Self")) || prefix == "super()" => {
                    (raw, self.owner(n, prefix, owner))
                }
                None => (
                    raw,
                    receiver
                        .and_then(|r| self.expression_type(r))
                        .map(|t| (t, false)),
                ),
            };
            let fb = static_p
                || self.import_names.contains(prefix)
                || (simple && (prefix.starts_with(char::is_uppercase) || prefix == "console"));
            let (mut qual, fac) = match inferred {
                Some((s, false)) => (s, None),
                other => (if fb { prefix } else { "" }, other.map(|(s, _)| s)),
            };
            if static_p {
                if let Some(i) = qual.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
                    let (ty, tr) = i.split_once(" as ").unwrap_or((i, ""));
                    self.type_ref(src, tr, line);
                    qual = base_type(ty);
                }
                if tail_ident(qual).starts_with(char::is_uppercase) {
                    self.type_ref(src, qual, line);
                }
            }
            let mut scope = match fac {
                Some(s) => format!("@factory:{s}"),
                None if matches!(self.lang, L::Rust | L::Go) => qual.to_owned(),
                None if tgt.kind() == "member_expression" => receiver
                    .and_then(|r| self.js_chain(r, owner))
                    .unwrap_or_default(),
                None => String::new(),
            };
            if receiver.is_some() && !static_p && qual.is_empty() && scope.is_empty() {
                // A typed generic call (and its immediate continuation) carries
                // evidence beyond a common JavaScript method spelling.
                let generic = is_js
                    && (n.child_by_field_name("type_arguments").is_some()
                        || receiver
                            .is_some_and(|r| r.child_by_field_name("type_arguments").is_some()));
                scope = if generic {
                    "@method:generic"
                } else {
                    "@method"
                }
                .into();
            }
            if self.lang == L::Rust && inferred.is_some() {
                qual = qual.rsplit("::").next().unwrap_or(qual);
            }
            let colon = self.lang == L::Rust || (self.lang == L::Go && inferred.is_some());
            let q = join_qname(
                (!qual.is_empty()).then_some(qual),
                if colon { "::" } else { "." },
                raw,
            );
            match self.lang {
                L::Python if raw == "super" && prefix.is_empty() => return,
                L::Python if raw.starts_with(char::is_uppercase) && mem.is_empty() => {
                    self.type_ref(src, raw, line);
                }
                _ if !q.is_empty() => {
                    let key = format!("{scope}\0{q}");
                    self.push_scoped(src, E::Calls, (&q, qual, &scope), &key, (line, 0.85));
                }
                _ => {}
            }
        }
        self.walk_field(n, "arguments", owner, Some(src), depth);
    }

    pub(super) fn finish(&mut self) {
        const RS: &str = "ok some err box vec arc rc string matches println eprintln panic assert \
            assert_eq assert_ne debug_assert unwrap expect map_err ok_or ok_or_else is_some \
            is_none is_ok is_err is_some_and and_then unwrap_or unwrap_or_else unwrap_or_default \
            to_owned to_string into as_str as_ref iter into_iter collect push len is_empty \
            join get get_mut find contains contains_key as_bytes as_mut as_deref replace split \
            trim starts_with ends_with strip_prefix strip_suffix chars bytes lines clone default \
            drop insert remove extend retain filter map flat_map fold any all take skip \
            enumerate zip rev sort sort_by dedup truncate clear pop first last next count sum \
            min max clamp fmt write read flush exists is_file is_dir display file_name parent \
            extension with_extension to_path_buf to_str to_string_lossy from_utf8 from_str parse \
            try_from try_into borrow deref lock try_lock send recv spawn now elapsed as_millis \
            as_secs as_nanos kind";
        const JS: &str = "string number boolean object array symbol bigint promise map set error \
            json math date regexp console parseint parsefloat settimeout cleartimeout \
            push pop shift unshift slice splice concat join includes indexof find findindex \
            filter reduce foreach some every flat flatmap sort reverse keys values entries \
            assign has get delete clear add replace replaceall split trim startswith endswith \
            match test exec tostring valueof hasownproperty then catch finally resolve reject \
            all log warn info debug getelementbyid queryselector queryselectorall \
            addeventlistener removeeventlistener createelement appendchild stringify parse";
        if self.lang == L::Rust {
            for e in self
                .edges
                .iter_mut()
                .filter(|e| e.edge_kind == E::Implements)
            {
                let name = std::mem::take(&mut e.dst_scope_rel);
                let tail = name.rsplit("::").next().unwrap_or("");
                let mut cs = self.symbols.iter().filter(|s| {
                    s.name == tail && matches!(s.kind, K::Struct | K::Enum | K::TypeAlias)
                });
                let sym = cs.clone().find(|s| s.qualified_name == name);
                if let Some(s) = sym.or_else(|| cs.next().filter(|_| cs.next().is_none())) {
                    e.src_symbol_id.clone_from(&s.id);
                }
            }
        }
        let imp = self
            .edges
            .iter()
            .filter(|e| e.edge_kind == E::Imports && !e.dst_qualifier.is_empty())
            .map(|e| e.dst_qualifier.clone());
        let names: HashSet<_> = self
            .symbols
            .iter()
            .map(|s| s.name.clone())
            .chain(imp)
            .collect();
        self.edges.retain(|e| {
            let tail = tail_ident(&e.dst_name);
            let (tl, ql) = (
                tail.to_ascii_lowercase(),
                e.dst_qualifier.to_ascii_lowercase(),
            );
            let noise = match self.lang {
                L::Rust => {
                    (ql.is_empty() && has_word(RS, &tl)) || has_word("box vec arc rc string", &ql)
                }
                L::JavaScript | L::TypeScript | L::Tsx => {
                    e.dst_scope_rel != "@method:generic"
                        && has_word(JS, if ql.is_empty() { &tl } else { &ql })
                }
                _ => false,
            };
            e.edge_kind != E::Calls
                || !noise
                || names.contains(&tail)
                || names.contains(&e.dst_qualifier)
        });
    }
}
