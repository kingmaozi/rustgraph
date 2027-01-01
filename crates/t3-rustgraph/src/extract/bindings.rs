//! Language-specific import bindings and lexical receiver resolution.
use super::*;

pub(super) fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

// Split only top-level alternatives. Nested type arguments may contain
// both commas and unions, neither of which changes the outer receiver.
fn single_alternative(ty: &str, python: bool, union: bool) -> Option<&str> {
    let mut depth = 0usize;
    let mut start = 0;
    let mut found = None;
    for (i, c) in ty.char_indices().chain(std::iter::once((ty.len(), '|'))) {
        match c {
            '<' | '[' | '(' | '{' => depth += 1,
            '>' | ']' | ')' | '}' => depth = depth.checked_sub(1)?,
            _ if depth == 0 && (c == '|' || (union && c == ',')) => {
                let item = ty[start..i].trim();
                start = i + 1;
                if item.is_empty() {
                    return None;
                }
                let nullable = if python {
                    item == "None"
                } else {
                    matches!(item, "null" | "undefined")
                };
                if nullable {
                    continue;
                }
                if found.replace(item).is_some() {
                    return None;
                }
            }
            _ => {}
        }
    }
    if depth == 0 { found } else { None }
}

fn annotated_type(raw: &str, python: bool, result: bool) -> Option<&str> {
    let mut ty = raw.trim().trim_start_matches(':').trim();
    let mut union = false;
    for _ in 0..8 {
        ty = single_alternative(ty, python, union)?;
        union = false;
        if python && let Some((wrapper, inner)) = ty.split_once('[') {
            let inner = inner.strip_suffix(']')?;
            match wrapper {
                "Optional" => ty = inner,
                "Union" => {
                    union = true;
                    ty = inner;
                }
                "Awaitable" if result => ty = inner,
                "Coroutine" if result => ty = inner.rsplit_once(',')?.1,
                _ => return None,
            }
            continue;
        }
        if !python && let Some((base, arguments)) = ty.split_once('<') {
            let arguments = arguments.strip_suffix('>')?;
            let base = base.trim();
            if result && base == "Promise" {
                ty = arguments;
                continue;
            }
            ty = base;
        }
        return ty.split('.').all(is_ident).then_some(ty);
    }
    None
}

fn unwrapped(mut v: Node<'_>) -> Option<Node<'_>> {
    while matches!(
        v.kind(),
        "parenthesized_expression" | "await_expression" | "await"
    ) {
        v = v.named_children(&mut v.walk()).find(|c| !c.is_extra())?;
    }
    Some(v)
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

fn first_type_argument(node: Node<'_>) -> Option<Node<'_>> {
    let args = node.child_by_field_name("type_arguments")?;
    args.named_children(&mut args.walk())
        .find(|n| !n.is_extra() && n.kind() != "lifetime")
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

fn ancestors<'t, T>(
    mut n: Node<'t>,
    mut f: impl FnMut(Node<'t>, Node<'t>) -> Option<T>,
) -> Option<T> {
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
            "object_assignment_pattern" => {
                let left = field(p, "left", s)?;
                Some((left, left))
            }
            _ => {
                let value = p.child_by_field_name("value")?;
                let local = if value.kind() == "assignment_pattern" {
                    field(value, "left", s)?
                } else {
                    node_text(value, s)
                };
                Some((field(p, "key", s)?, local))
            }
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
                let path: String = s.trim_start_matches("::").split_whitespace().collect();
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

    fn rust_type(
        &self,
        mut n: Node<'_>,
        owner: Option<&str>,
        tuple: bool,
        depth: usize,
    ) -> Option<String> {
        for level in depth..12 {
            if n.has_error() || n.is_missing() {
                return None;
            }
            match n.kind() {
                "generic_type" => {
                    let path = self.f(n, "type")?;
                    let ty = path.rsplit("::").next()?;
                    if !path.split("::").all(is_ident) {
                        return None;
                    }
                    if matches!(
                        ty,
                        "Vec"
                            | "HashMap"
                            | "HashSet"
                            | "BTreeMap"
                            | "BTreeSet"
                            | "VecDeque"
                            | "LinkedList"
                            | "BinaryHeap"
                            | "Cow"
                            | "PhantomData"
                            | "Cell"
                            | "RefCell"
                            | "Mutex"
                            | "RwLock"
                    ) {
                        return Some(path.to_owned());
                    }
                    let transparent = matches!(
                        path,
                        "Result"
                            | "Option"
                            | "core::result::Result"
                            | "std::result::Result"
                            | "std::option::Option"
                            | "core::option::Option"
                    ) || matches!(ty, "Arc" | "Rc" | "Box" | "Pin");
                    let inner = first_type_argument(n);
                    if transparent {
                        n = inner?;
                        continue;
                    }
                    // Keep the outer owner even for lifetime-only or opaque arguments.
                    return Some(
                        match inner.and_then(|c| self.rust_type(c, owner, tuple, level + 1)) {
                            Some(t) => format!("@wrap:{path}|{t}"),
                            None => path.to_owned(),
                        },
                    );
                }
                "reference_type" | "pointer_type" => n = n.child_by_field_name("type")?,
                "tuple_type" if tuple && n.named_child_count() <= 32 => {
                    let fields = n
                        .named_children(&mut n.walk())
                        .filter(|c| !c.is_extra())
                        .map(|c| self.rust_type(c, owner, false, level + 1))
                        .collect::<Option<Vec<_>>>()?;
                    return Some(format!("({})", fields.join(",")));
                }
                "type_identifier" | "scoped_type_identifier" | "primitive_type" => {
                    let name = self.txt(n);
                    let name = if name == "Self" { owner? } else { name };
                    return name.split("::").all(is_ident).then(|| name.to_owned());
                }
                _ => return None,
            }
        }
        None
    }

    // Keep slots positional, including anonymous '_' and mutable patterns.
    fn rust_pattern(&self, d: Node<'_>, name: &str) -> Option<Option<usize>> {
        let simple = |node: Node<'_>| {
            let mut id = Some(node);
            while let Some(inner) =
                id.filter(|n| matches!(n.kind(), "mut_pattern" | "reference_pattern"))
            {
                id = last_child(inner);
            }
            id.is_some_and(|x| x.kind() == "identifier" && self.txt(x) == name)
        };
        if d.kind() == "assignment_expression" {
            let left = d.child_by_field_name("left")?;
            return (left.kind() == "identifier" && self.txt(left) == name).then_some(None);
        }
        let mut pat = d.child_by_field_name("pattern")?;
        if pat.kind() == "tuple_struct_pattern" {
            if !matches!(
                self.f(pat, "type")?,
                "Some" | "Ok" | "Result::Ok" | "Option::Some"
            ) || pat.named_child_count() != 2
            {
                return None;
            }
            pat = pat.named_child(1)?;
        }
        if pat.kind() == "tuple_pattern" {
            let mut idx = 0;
            let mut slot = None;
            for child in pat.children(&mut pat.walk()) {
                if child.kind() == "remaining_field_pattern" {
                    return None;
                }
                if child.kind() == "," {
                    idx += 1;
                }
                if simple(child) {
                    slot = Some(Some(idx));
                }
            }
            return slot;
        }
        simple(pat).then_some(None)
    }

    fn rust_expr<'t>(&self, mut n: Node<'t>, slot: &mut Option<usize>) -> Option<Node<'t>> {
        for _ in 0..16 {
            match n.kind() {
                "parenthesized_expression"
                | "try_expression"
                | "await_expression"
                | "reference_expression" => {
                    n = n
                        .child_by_field_name("value")
                        .or_else(|| n.named_child(0))?
                }
                "field_expression" if slot.is_none() => {
                    let Ok(idx) = self.f(n, "field")?.parse() else {
                        return Some(n);
                    };
                    *slot = Some(idx);
                    n = n.child_by_field_name("value")?;
                }
                "call_expression" => {
                    let fun = n.child_by_field_name("function")?;
                    if !matches!(
                        self.f(fun, "field"),
                        Some(
                            "unwrap"
                                | "expect"
                                | "ok_or"
                                | "ok_or_else"
                                | "as_ref"
                                | "as_deref"
                                | "as_mut"
                                | "clone"
                                | "to_owned"
                        )
                    ) {
                        return Some(n);
                    }
                    n = fun.child_by_field_name("value")?;
                }
                _ => return Some(n),
            }
        }
        None
    }

    fn closure_factory(&self, d: Node<'_>, name: &str) -> Option<&'a str> {
        let decl = ancestors(d, |cur, parent| {
            if parent.kind() == "function_item"
                || parent.child_by_field_name("parameters").is_some_and(|ps| {
                    ps.named_children(&mut ps.walk())
                        .any(|p| self.binds(p, name) || self.txt(p) == name)
                })
            {
                return Some(None);
            }
            if parent.kind() != "block" {
                return None;
            }
            let mut found = None;
            scan_block_decls(parent, cur.start_byte(), true, |decl| {
                if self.binds(decl, name) {
                    found = Some(decl);
                }
            });
            found.map(Some)
        })??;
        let closure = decl.child_by_field_name("value")?;
        if closure.kind() != "closure_expression" || self.f(closure, "parameters")? != "||" {
            return None;
        }
        let body = self.rust_expr(closure.child_by_field_name("body")?, &mut None)?;
        self.f(body, "function")
            .filter(|s| s.split("::").all(is_ident))
    }

    fn pattern_shadows(&self, pat: Node<'_>, name: &str) -> bool {
        let mut cursor = pat.walk();
        loop {
            let node = cursor.node();
            if matches!(
                node.kind(),
                "identifier"
                    | "shorthand_field_identifier"
                    | "shorthand_property_identifier_pattern"
            ) && self.txt(node) == name
            {
                return true;
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return false;
                }
            }
        }
    }

    fn pair_slot(&self, d: Node<'_>, name: &str) -> Option<usize> {
        let pat = match self.lang {
            L::TypeScript | L::Tsx => d
                .child_by_field_name("name")
                .filter(|n| n.kind() == "array_pattern")?,
            L::Python => d
                .child_by_field_name("left")
                .filter(|n| n.kind() == "pattern_list")?,
            _ => return None,
        };
        let text = self.txt(pat);
        let text = if self.lang == L::Python {
            text
        } else {
            text.strip_prefix('[')?.strip_suffix(']')?
        };
        let (a, b) = text.split_once(',')?;
        let (a, b) = (a.trim(), b.trim());
        if !is_ident(a) || !is_ident(b) || a == b {
            return None;
        }
        [a, b].iter().position(|x| *x == name)
    }

    fn binds(&self, d: Node<'_>, raw: &str) -> bool {
        if self.lang == L::Rust {
            return self.rust_pattern(d, raw).is_some();
        }
        if self.pair_slot(d, raw).is_some() {
            return true;
        }
        if d.kind() == "typed_parameter" {
            return d.named_child(0).is_some_and(|x| self.txt(x) == raw);
        }
        if self.lang == L::Go && d.kind() == "parameter_declaration" {
            return d
                .children_by_field_name("name", &mut d.walk())
                .any(|x| self.txt(x) == raw);
        }
        ["pattern", "name", "left"]
            .iter()
            .find_map(|k| self.f(d, k))
            .is_some_and(|p| {
                p.trim_start_matches("mut ")
                    .split(',')
                    .any(|s| s.trim() == raw)
            })
    }

    fn js_block_has(&self, p: Node<'_>, name: &str) -> bool {
        if !matches!(self.lang, L::JavaScript | L::TypeScript | L::Tsx) {
            return true;
        }
        let id = p.id();
        let cached = self
            .js_block_names
            .borrow()
            .get(&id)
            .map(|set| set.contains(name));
        if let Some(hit) = cached {
            return hit;
        }
        let mut set: HashSet<&'a str> = HashSet::new();
        scan_block_decls(p, usize::MAX, true, |d| {
            for field_name in ["pattern", "name", "left", "parameter"] {
                if let Some(text) = self.f(d, field_name) {
                    for piece in text.trim_start_matches("mut ").split(',') {
                        let trimmed = piece.trim();
                        if !trimmed.is_empty() {
                            set.insert(trimmed);
                        }
                    }
                }
            }
            let pat = ["pattern", "name", "left", "parameter"]
                .iter()
                .find_map(|k| d.child_by_field_name(k))
                .unwrap_or(d);
            let mut cursor = pat.walk();
            'walk: loop {
                let node = cursor.node();
                if matches!(
                    node.kind(),
                    "identifier"
                        | "shorthand_field_identifier"
                        | "shorthand_property_identifier_pattern"
                ) {
                    set.insert(self.txt(node));
                }
                if cursor.goto_first_child() {
                    continue;
                }
                while !cursor.goto_next_sibling() {
                    if !cursor.goto_parent() {
                        break 'walk;
                    }
                }
            }
            if matches!(self.lang, L::TypeScript | L::Tsx)
                && let Some(arr) = d
                    .child_by_field_name("name")
                    .filter(|n| n.kind() == "array_pattern")
                && let Some((a, b)) = self
                    .txt(arr)
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .and_then(|s| s.split_once(','))
            {
                let (a, b) = (a.trim(), b.trim());
                if is_ident(a) && is_ident(b) && a != b {
                    set.insert(a);
                    set.insert(b);
                }
            }
            if let Some(obj_pat) = d
                .child_by_field_name("name")
                .filter(|n| n.kind() == "object_pattern")
            {
                for (key, local) in object_bindings(obj_pat, self.source) {
                    set.insert(key);
                    set.insert(local);
                }
            }
            if d.kind() == "typed_parameter"
                && let Some(ch) = d.named_child(0)
            {
                set.insert(self.txt(ch));
            }
        });
        let hit = set.contains(name);
        self.js_block_names.borrow_mut().insert(id, set);
        hit
    }

    fn expr_receiver(&self, val: Node<'_>, bind: bool) -> Option<(&'a str, bool)> {
        let val = unwrapped(val)?;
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
        // Generic TypeScript calls can wrap just the callee in await.
        let f = self.txt(unwrapped(
            v.unwrap_or(val).child_by_field_name("function")?,
        )?);
        (!bind
            || (f != "require"
                && (is_ident(f)
                    || match self.lang {
                        L::Rust => {
                            f.split("::").all(is_ident)
                                || f.split_once('.')
                                    .is_some_and(|(a, b)| is_ident(a) && is_ident(b))
                        }
                        L::JavaScript | L::TypeScript | L::Tsx | L::Go | L::Python => f
                            .split_once('.')
                            .is_some_and(|(a, b)| self.import_names.contains(a) && is_ident(b)),
                        _ => false,
                    })))
        .then_some((f, true))
    }

    fn go_result(&self, n: Node<'_>) -> Option<String> {
        let ty = |x| {
            let t = base_type(self.txt(x));
            t.split('.').all(is_ident).then_some(t)
        };
        if n.kind() != "parameter_list" {
            return ty(n).map(str::to_owned);
        }
        let mut slots = Vec::new();
        for arg in n.named_children(&mut n.walk()).filter(|c| !c.is_extra()) {
            let count = arg
                .children_by_field_name("name", &mut arg.walk())
                .count()
                .max(1);
            if slots.len() + count > 32 {
                return None;
            }
            slots.extend(std::iter::repeat_n(
                ty(arg.child_by_field_name("type")?).unwrap_or(""),
                count,
            ));
        }
        match slots.as_slice() {
            [] => None,
            [t] => Some((*t).to_owned()),
            _ => Some(format!("({})", slots.join(","))),
        }
    }

    pub(super) fn return_fact(&mut self, node: Node<'_>, id: &str, qualified: &str) {
        if self.lang == L::Go
            && let Some(result) = node.child_by_field_name("result")
        {
            if let Some(target) = self.go_result(result) {
                self.facts.push(TypeFact {
                    symbol_id: id.to_owned(),
                    target,
                    factory: false,
                });
            }
            return;
        }
        if matches!(self.lang, L::TypeScript | L::Tsx | L::Python)
            && let Some(raw) = self.f(node, "return_type")
            && !raw.trim_start_matches([':', ' ']).starts_with('{')
        {
            let annotation = raw.trim_start_matches([':', ' ']);
            let pair = if self.lang == L::Python {
                annotation
                    .strip_prefix("Optional[Tuple[")
                    .and_then(|s| s.strip_suffix("]]"))
            } else {
                annotation
                    .strip_prefix("Promise<[")
                    .and_then(|s| s.strip_suffix("]>"))
            };
            if let Some((a, b)) = pair.and_then(|s| s.split_once(','))
                && is_ident(a.trim())
                && is_ident(b.trim())
                && node.child_by_field_name("type_parameters").is_none()
            {
                self.facts.push(TypeFact {
                    symbol_id: id.to_owned(),
                    target: format!("({},{})", a.trim(), b.trim()),
                    factory: false,
                });
            } else if let Some(ty) = annotated_type(raw, self.lang == L::Python, true)
                && !node
                    .child_by_field_name("type_parameters")
                    .is_some_and(|params| {
                        params
                            .named_children(&mut params.walk())
                            .any(|p| self.f(p, "name") == Some(ty))
                    })
            {
                self.facts.push(TypeFact {
                    symbol_id: id.to_owned(),
                    target: ty.to_owned(),
                    factory: false,
                });
            }
            return;
        }
        if self.lang == L::Rust
            && let Some(ty) = node.child_by_field_name("return_type")
        {
            if let Some(target) =
                self.rust_type(ty, qualified.rsplit_once("::").map(|p| p.0), true, 0)
            {
                self.facts.push(TypeFact {
                    symbol_id: id.to_owned(),
                    target,
                    factory: false,
                });
            }
            return;
        }
        if matches!(self.lang, L::JavaScript | L::TypeScript | L::Tsx)
            && let Some(target) = self.js_object(node, qualified)
        {
            self.facts.push(TypeFact {
                symbol_id: id.to_owned(),
                target,
                factory: false,
            });
            return;
        }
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

    fn rust_annotation(&self, mut ty: Node<'_>, unwrap_result: bool) -> Option<&'a str> {
        for _ in 0..12 {
            match ty.kind() {
                "reference_type" => ty = ty.child_by_field_name("type")?,
                "generic_type" => {
                    let base = self.f(ty, "type")?.rsplit("::").next()?;
                    if !matches!(base, "Arc" | "Rc" | "Pin" | "Box")
                        && !(unwrap_result && matches!(base, "Option" | "Result"))
                    {
                        return Some(base);
                    }
                    ty = ty.child_by_field_name("type_arguments")?.named_child(0)?;
                }
                "type_identifier" | "scoped_type_identifier" | "primitive_type" => {
                    return Some(self.txt(ty));
                }
                _ => return None,
            }
        }
        None
    }

    fn alias_fact(&self, node: Node<'_>) -> Option<String> {
        let params = node.child_by_field_name("type_parameters")?;
        let param = params
            .named_children(&mut params.walk())
            .find(|p| p.kind() == "type_parameter")?;
        let ty = node.child_by_field_name("type")?;
        if ty.kind() != "generic_type" || ty.has_error() {
            return None;
        }
        let args = ty.child_by_field_name("type_arguments")?;
        if self.txt(first_type_argument(ty)?) != self.f(param, "name")? {
            return None;
        }
        let path = self.f(ty, "type")?;
        match path {
            "Result" | "std::result::Result" | "core::result::Result"
                if args.named_child_count() == 2 =>
            {
                Some("@unwrap_alias:Result".into())
            }
            "Option" | "std::option::Option" | "core::option::Option"
                if args.named_child_count() == 1 =>
            {
                Some("@unwrap_alias:Option".into())
            }
            _ if path.split("::").all(is_ident)
                && !matches!(
                    path.rsplit("::").next()?,
                    "Vec" | "Box" | "Rc" | "Arc" | "Pin" | "Result" | "Option"
                ) =>
            {
                Some(format!("@unwrap_alias_ref:{path}"))
            }
            _ => None,
        }
    }

    fn field_type(&self, item: Node<'_>, mut ty: Node<'_>) -> Option<String> {
        let mut layers = String::new();
        for _ in 0..12 {
            match ty.kind() {
                "reference_type" => ty = ty.child_by_field_name("type")?,
                "generic_type" => {
                    let path = self.f(ty, "type")?;
                    let name = path.rsplit("::").next()?;
                    if !matches!(
                        name,
                        "Arc"
                            | "Rc"
                            | "Box"
                            | "Pin"
                            | "RefCell"
                            | "Mutex"
                            | "RwLock"
                            | "Option"
                            | "Result"
                    ) || (path.contains("::")
                        && !path.starts_with("std::")
                        && !path.starts_with("core::")
                        && !path.starts_with("alloc::"))
                    {
                        if matches!(
                            name,
                            "Vec"
                                | "HashMap"
                                | "HashSet"
                                | "BTreeMap"
                                | "BTreeSet"
                                | "VecDeque"
                                | "LinkedList"
                                | "BinaryHeap"
                                | "Cow"
                                | "PhantomData"
                                | "Cell"
                        ) {
                            return None;
                        }
                        ty = ty.child_by_field_name("type")?;
                        continue;
                    }
                    layers.push_str(name);
                    layers.push('|');
                    ty = first_type_argument(ty)?;
                }
                "type_identifier" | "scoped_type_identifier" => {
                    let path = self.txt(ty);
                    if !path.split("::").all(is_ident)
                        || item
                            .child_by_field_name("type_parameters")
                            .is_some_and(|p| {
                                p.named_children(&mut p.walk())
                                    .any(|x| self.f(x, "name") == Some(path))
                            })
                    {
                        return None;
                    }
                    return Some(format!("{layers}{path}"));
                }
                _ => return None,
            }
        }
        None
    }

    pub(super) fn rust_decl_fact(&mut self, node: Node<'_>, id: &str) {
        let target = if node.kind() == "type_item" {
            self.alias_fact(node)
        } else if let Some(body) = node.child_by_field_name("body") {
            let fields = body
                .named_children(&mut body.walk())
                .filter_map(|d| {
                    let name = self.f(d, "name")?;
                    let ty = self.field_type(node, d.child_by_field_name("type")?)?;
                    Some(format!("{name}={ty}"))
                })
                .collect::<Vec<_>>();
            (!fields.is_empty()).then(|| format!("@fields:{}", fields.join(",")))
        } else {
            None
        };
        if let Some(target) = target {
            self.facts.push(TypeFact {
                symbol_id: id.to_owned(),
                target,
                factory: false,
            });
        }
    }

    // Keep operations in receiver order so a guard or Option cannot be
    // treated as its payload without the corresponding access operation.
    fn field_scope(&self, mut v: Node<'_>) -> Option<String> {
        let mut ops = Vec::new();
        for _ in 0..12 {
            match v.kind() {
                "try_expression" => {
                    ops.push("unwrap");
                    v = v.named_child(0)?;
                }
                "parenthesized_expression" | "reference_expression" => v = last_child(v)?,
                "call_expression" => {
                    let f = v.child_by_field_name("function")?;
                    let op = self.f(f, "field")?;
                    if !matches!(
                        op,
                        "borrow"
                            | "borrow_mut"
                            | "lock"
                            | "read"
                            | "write"
                            | "unwrap"
                            | "expect"
                            | "as_ref"
                            | "as_deref"
                            | "as_mut"
                    ) {
                        return None;
                    }
                    ops.push(op);
                    v = f.child_by_field_name("value")?;
                }
                "field_expression" if self.f(v, "value") == Some("self") => {
                    let owner = ancestors(v, |_, p| {
                        (p.kind() == "impl_item").then(|| self.f(p, "type"))
                    })
                    .flatten()?;
                    let owner = owner.split('<').next()?;
                    if !owner.split("::").all(is_ident) {
                        return None;
                    }
                    let field = self.f(v, "field")?;
                    ops.reverse();
                    return Some(format!("@field:{owner}::{field}|{}", ops.join("|")));
                }
                _ => return None,
            }
        }
        None
    }

    fn self_field(&self, val: Node<'_>, unpack: bool) -> Option<&'a str> {
        if val.kind() != "field_expression" || self.f(val, "value") != Some("self") {
            return None;
        }
        let owner = ancestors(val, |_, p| {
            (p.kind() == "impl_item").then(|| self.f(p, "type"))
        })
        .flatten()?;
        let field = self.f(val, "field")?;
        let mut root = val;
        while let Some(parent) = root.parent() {
            root = parent;
        }
        let item = root
            .named_children(&mut root.walk())
            .find(|x| x.kind() == "struct_item" && self.f(*x, "name") == Some(owner))?;
        let body = item.child_by_field_name("body")?;
        let decl = body
            .named_children(&mut body.walk())
            .find(|x| self.f(*x, "name") == Some(field))?;

        let ty = decl.child_by_field_name("type")?;
        // A generic container is not evidence for the type of its payload.
        if !unpack && ty.kind() == "generic_type" {
            return None;
        }
        self.rust_annotation(ty, unpack)
    }

    // Only a single, named payload has an unambiguous match binding.
    pub(super) fn variant_facts(&mut self, node: Node<'_>, id: &str) {
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        let variants = body
            .named_children(&mut body.walk())
            .filter_map(|v| {
                let fields = v.child_by_field_name("body")?;
                if fields.kind() != "ordered_field_declaration_list"
                    || fields.named_child_count() != 1
                {
                    return None;
                }
                let ty = self.rust_annotation(fields.named_child(0)?, false)?;
                if !ty.split("::").all(is_ident) {
                    return None;
                }
                Some(format!("{}={ty}", self.f(v, "name")?))
            })
            .collect::<Vec<_>>();
        if !variants.is_empty() {
            self.facts.push(TypeFact {
                symbol_id: id.to_owned(),
                target: format!("@variants:{}", variants.join(",")),
                factory: false,
            });
        }
    }

    fn match_variant(&self, n: Node<'_>, name: &str) -> Option<&'a str> {
        ancestors(n, |cur, p| {
            if p.kind() == "block" {
                let mut shadow = false;
                scan_block_decls(p, cur.start_byte(), true, |d| shadow |= self.binds(d, name));
                if shadow {
                    return Some(None);
                }
            }
            if matches!(p.kind(), "function_item" | "closure_expression") {
                return Some(None);
            }
            if p.kind() != "match_arm" {
                return None;
            }
            let pat = p.child_by_field_name("pattern")?.named_child(0)?;
            if !self.pattern_shadows(pat, name) {
                return None;
            }
            Some(
                (pat.kind() == "tuple_struct_pattern"
                    && pat.named_child_count() == 2
                    && self.txt(pat.named_child(1)?) == name)
                    .then(|| self.f(pat, "type"))
                    .flatten()
                    .filter(|s| {
                        !s.starts_with("Self::") && s.contains("::") && s.split("::").all(is_ident)
                    }),
            )
        })
        .flatten()
    }

    fn binding_type(
        &self,
        d: Node<'_>,
        name: &str,
        slot: &mut Option<usize>,
        depth: usize,
        unpack: bool,
    ) -> Option<(&'a str, bool)> {
        if self.lang == L::Rust
            && let Some(mut ty) = d.child_by_field_name("type")
        {
            if let Some(idx) = self.rust_pattern(d, name)? {
                if ty.kind() != "tuple_type" {
                    return None;
                }
                ty = ty
                    .named_children(&mut ty.walk())
                    .filter(|x| !x.is_extra())
                    .nth(idx)?;
            }
            return self.rust_annotation(ty, unpack).map(|t| (t, false));
        }
        if matches!(self.lang, L::TypeScript | L::Tsx | L::Python)
            && let Some(ty) = self.f(d, "type")
        {
            return Some((
                annotated_type(ty, self.lang == L::Python, false).unwrap_or("@pattern"),
                false,
            ));
        }
        if self.lang == L::Go && d.kind() == "short_var_declaration" {
            let left = d.child_by_field_name("left")?;
            let right = d.child_by_field_name("right")?;
            let vars = left
                .named_children(&mut left.walk())
                .filter(|v| !v.is_extra())
                .collect::<Vec<_>>();
            let idx = vars.iter().position(|x| self.txt(*x) == name)?;
            let values = right
                .named_children(&mut right.walk())
                .filter(|v| !v.is_extra())
                .collect::<Vec<_>>();
            let val = if vars.len() == values.len() {
                values[idx]
            } else if values.len() == 1 {
                *slot = Some(idx);
                values[0]
            } else {
                return None;
            };
            return self.expr_receiver(val, true);
        }
        if let Some(ty) = self.f(d, "type") {
            return Some((base_type(ty.trim_start_matches(':').trim()), false));
        }
        let v = d
            .child_by_field_name("value")
            .or_else(|| d.child_by_field_name("right"))?;
        if self.lang == L::Rust {
            *slot = self.rust_pattern(d, name).flatten();
            let val = self.rust_expr(v, slot)?;
            let unpack = unpack
                || v.kind() == "try_expression"
                || v.child_by_field_name("function")
                    .is_some_and(|fun| matches!(self.f(fun, "field"), Some("unwrap" | "expect")))
                || d.child_by_field_name("pattern")
                    .is_some_and(|p| p.kind() == "tuple_struct_pattern");
            if val.kind() == "identifier" && !self.txt(val).starts_with(char::is_uppercase) {
                // Resolve a cloned binding at its declaration, before any shadowing.
                return self.owner_at(d, self.txt(val), None, slot, depth + 1, unpack);
            }
            if let Some(ty) = self.self_field(val, unpack) {
                return Some((ty, false));
            }
            let (path, factory) = self.expr_receiver(val, true)?;
            if factory
                && is_ident(path)
                && self.f(val, "arguments") == Some("()")
                && let Some(inner) = self.closure_factory(d, path)
            {
                return Some((inner, true));
            }
            return Some((path, factory));
        }
        if let Some(idx) = self.pair_slot(d, name) {
            if self.lang != L::Python && v.kind() != "await_expression" {
                return Some(("@pattern", false));
            }
            *slot = Some(idx);
        }
        self.expr_receiver(v, true)
    }

    pub(super) fn expression_type(&self, mut v: Node<'_>) -> Option<&'a str> {
        const UNWRAP: &str = "expression_list parenthesized_expression unary_expression reference_expression await_expression await";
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

            _ => None,
        }
    }

    pub(super) fn type_ref(&mut self, src: &str, ty: &str, line: u32) {
        let ty = base_type(ty).trim_end_matches("::");
        let name = tail_ident(ty);
        if match self.lang {
            L::Rust => has_word(
                "bool u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 char str Self ! _",
                ty,
            ),
            L::TypeScript | L::JavaScript | L::Tsx => has_word(
                "string number boolean void any unknown never null undefined object bigint symbol",
                ty,
            ),
            _ => false,
        } {
            return;
        }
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
            self.owner(e, self.txt(e), o, &mut None)
                .filter(|(_, f)| !f)
                .map(|(t, _)| t)
        })?;
        ms.push(base);
        ms.reverse();
        Some(ms.join("."))
    }

    fn destructured(&self, n: Node<'_>, r: &str, o: Option<&str>) -> Option<(String, String)> {
        ancestors(n, |cur, p| {
            (matches!(p.kind(), "statement_block" | "program") && self.js_block_has(p, r))
                .then_some(())?;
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
                        .or_else(|| {
                            self.owner(it, t, o, &mut None)
                                .filter(|(_, f)| !f)
                                .map(|(x, _)| x)
                        })
                        .or_else(|| self.import_names.contains(t).then_some(t));
                    hit = ty.map(|ty| (ty.to_owned(), k.to_owned()));
                }
            });
            hit
        })
    }

    fn owner<'b>(
        &self,
        n: Node<'_>,
        r: &'b str,
        o: Option<&'b str>,
        slot: &mut Option<usize>,
    ) -> Option<(&'b str, bool)>
    where
        'a: 'b,
    {
        self.owner_at(n, r, o, slot, 0, false)
    }
    fn owner_at<'b>(
        &self,
        n: Node<'_>,
        r: &'b str,
        o: Option<&'b str>,
        slot: &mut Option<usize>,
        depth: usize,
        unpack: bool,
    ) -> Option<(&'b str, bool)>
    where
        'a: 'b,
    {
        const BLKS: &str = "block statement_block module program statement_list source_file";
        (!r.is_empty() && depth < 8).then_some(())?;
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
                return Some(self.binding_type(param, r, slot, depth, unpack));
            }
            if self.lang == L::Rust && p.kind() == "function_item" {
                return Some(None);
            }
            if has_word(BLKS, p.kind()) && self.js_block_has(p, r) {
                let mut hit = None;
                scan_block_decls(p, cur.start_byte(), true, |it| {
                    if self.binds(it, r) {
                        hit = Some(Some(it));
                    } else if self.lang == L::Rust
                        && let Some(pat) = it.child_by_field_name("pattern")
                        && pat.kind().ends_with("_pattern")
                        && self.pattern_shadows(pat, r)
                    {
                        // Unsupported destructuring can shadow an outer receiver.
                        // Block the unique same-file method heuristic as well.
                        hit = Some(None);
                    }
                });
                return hit.map(|decl| match decl {
                    Some(d) => self.binding_type(d, r, slot, depth, unpack),
                    None => Some(("@pattern", false)),
                });
            }
            None
        })
        .flatten()
    }

    fn js_properties(&self, obj: Node<'_>) -> Vec<(&'a str, &'a str, bool)> {
        obj.named_children(&mut obj.walk())
            .take(64)
            .filter_map(|p| {
                let (key, value, inline) = match p.kind() {
                    "shorthand_property_identifier" => (self.txt(p), self.txt(p), false),
                    "method_definition" => {
                        let key = self.f(p, "name")?;
                        (key, key, true)
                    }
                    "pair" => {
                        let key = self.f(p, "key")?;
                        let value = p.child_by_field_name("value")?;
                        match value.kind() {
                            "identifier" => (key, self.txt(value), false),
                            "arrow_function" | "function_expression" => (key, key, true),
                            _ => return None,
                        }
                    }
                    _ => return None,
                };
                (is_ident(key) && is_ident(value)).then_some((key, value, inline))
            })
            .collect()
    }

    fn js_object(&mut self, node: Node<'_>, qualified: &str) -> Option<String> {
        let body = node.child_by_field_name("body")?;
        let mut obj = if node.kind() == "arrow_function" && body.kind() != "statement_block" {
            body
        } else {
            let ret = last_child(body)?;
            if ret.kind() != "return_statement" {
                return None;
            }
            let value = ret.named_child(0)?;
            if value.kind() == "identifier" {
                let mut init = None;
                scan_block_decls(body, ret.start_byte(), false, |d| {
                    if self.f(d, "name") == Some(self.txt(value))
                        && d.parent()
                            .is_some_and(|p| self.txt(p).starts_with("const "))
                    {
                        init = d.child_by_field_name("value");
                    }
                });
                init?
            } else {
                value
            }
        };
        if obj.kind() == "parenthesized_expression" {
            obj = obj.named_child(0)?;
        }
        if obj.kind() != "object" {
            return None;
        }
        self.object_owners
            .insert(obj.start_byte(), qualified.to_owned());
        let entries = self
            .js_properties(obj)
            .into_iter()
            .map(|(key, value, inline)| {
                if inline {
                    format!("{key}={qualified}.{value}")
                } else {
                    format!("{key}={value}")
                }
            })
            .collect::<Vec<_>>();
        Some(format!("@obj:{}", entries.join(",")))
    }

    // Only direct members of an exported or returned literal own symbols.
    pub(super) fn object_members(
        &mut self,
        obj: Node<'_>,
        owner: Option<&str>,
        src: &str,
        depth: usize,
    ) {
        for child in obj.named_children(&mut obj.walk()) {
            let member = match child.kind() {
                "method_definition" => self.f(child, "name").map(|key| (key, child, K::Method)),
                "pair" => self
                    .f(child, "key")
                    .zip(child.child_by_field_name("value"))
                    .filter(|(_, v)| matches!(v.kind(), "function_expression" | "arrow_function"))
                    .map(|(key, v)| (key, v, K::Function)),
                _ => None,
            };
            if let Some((key, fun, kind)) = member.filter(|(key, _, _)| is_ident(key)) {
                let q = join_qname(owner, ".", key);
                let id = self.push_fn(
                    (child, fun),
                    (key, &q, kind, self.vis(child, key, owner.is_none())),
                );
                self.walk_field(fun, "body", None, Some(&id), depth + 1);
            } else {
                self.walk(child, None, Some(src), false, depth + 1);
            }
        }
    }

    pub(super) fn common_js(&mut self, n: Node<'_>, src: &str, depth: usize) -> Option<()> {
        let lhs = self.f(n, "left")?;
        let value = n.child_by_field_name("right")?;
        let line = Self::line(n);
        let key = if lhs == "module.exports" {
            if value.kind() == "object" {
                for (key, local, _) in self.js_properties(value) {
                    self.cjs_exports.push((key, local, line));
                }
                self.object_members(value, None, src, depth);
                return Some(());
            }
            "default"
        } else {
            lhs.strip_prefix("module.exports.")
                .or_else(|| lhs.strip_prefix("exports."))?
        };
        if !is_ident(key) {
            return None;
        }
        match value.kind() {
            "identifier" => self.cjs_exports.push((key, self.txt(value), line)),
            "function_expression" | "arrow_function" => {
                let id = self.push_fn((n, value), (key, key, K::Function, ("pub", true)));
                self.walk_field(value, "body", None, Some(&id), depth);
            }
            "call_expression" if self.f(value, "function") == Some("require") => {
                let arg = value.child_by_field_name("arguments")?.named_child(0)?;
                if arg.kind() != "string" {
                    return None;
                }
                let path = clean_ident(self.txt(arg));
                self.import(
                    src,
                    ("*", if key == "default" { "" } else { key }, &path),
                    line,
                    true,
                );
            }
            _ => return None,
        }
        Some(())
    }

    fn finish_exports(&mut self) {
        for (key, local, line) in std::mem::take(&mut self.cjs_exports) {
            if let Some(sym) = self.symbols.iter_mut().find(|s| s.qualified_name == local) {
                sym.is_exported = true;
                sym.visibility = "pub".to_owned();
                if key == "default" {
                    sym.signature = format!("export default {}", sym.signature);
                }
                if key != local {
                    self.import(self.file_sym_id, (local, key, "@local"), line, true);
                }
            } else if let Some(e) = self.edges.iter().find(|e| {
                e.edge_kind == E::Imports
                    && e.dst_qualifier == local
                    && !e.dst_name.starts_with("export:")
            }) {
                let (name, scope) = (e.dst_name.clone(), e.dst_scope_rel.clone());
                self.import(self.file_sym_id, (&name, key, &scope), line, true);
            }
        }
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

    fn shadows_import(&self, n: Node<'_>, name: &str) -> bool {
        ancestors(n, |cur, p| {
            if self.f(p, "parameter") == Some(name)
                || p.child_by_field_name("parameters").is_some_and(|ps| {
                    ps.named_children(&mut ps.walk())
                        .any(|d| self.txt(d) == name || self.binds(d, name))
                })
            {
                return Some(());
            }
            if matches!(p.kind(), "module" | "block" | "statement_block" | "program")
                && self.js_block_has(p, name)
            {
                let mut shadow = false;
                scan_block_decls(p, cur.start_byte(), true, |d| {
                    if self.binds(d, name)
                        && !d
                            .child_by_field_name("value")
                            .is_some_and(|v| self.f(v, "function") == Some("require"))
                    {
                        shadow = true;
                    }
                });
                return shadow.then_some(());
            }
            None
        })
        .is_some()
    }

    pub(super) fn call(&mut self, n: Node<'_>, owner: Option<&str>, src: &str, depth: usize) {
        const WRAP_T: &str =
            "generic_function parenthesized_expression instantiation_expression await_expression";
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
            if is_js && f.kind() == "import" {
                if let Some(arg) = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0))
                    .filter(|v| v.kind() == "string")
                {
                    let path = clean_ident(self.txt(arg));
                    self.import(src, (&path, "@dynamic", &path), line, false);
                }
                break 'edge;
            }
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
            let mut slot = None;
            let (raw, inferred) = match ds.as_ref() {
                Some((ty, key)) => (key.as_str(), Some((ty.as_str(), false))),
                None if (simple && (!static_p || prefix == "Self")) || prefix == "super()" => {
                    (raw, self.owner(n, prefix, owner, &mut slot))
                }
                None if self.lang == L::Rust && !static_p => (
                    raw,
                    receiver
                        .and_then(|v| self.rust_expr(v, &mut slot))
                        .and_then(|v| {
                            if let Some(ty) = self.self_field(v, false) {
                                return Some((ty, false));
                            }
                            let (path, factory) = self.expr_receiver(v, true)?;
                            if factory
                                && is_ident(path)
                                && self.f(v, "arguments") == Some("()")
                                && let Some(inner) = self.closure_factory(n, path)
                            {
                                return Some((inner, true));
                            }
                            Some((path, factory))
                        }),
                ),
                None if is_js || self.lang == L::Python => {
                    (raw, receiver.and_then(|r| self.expr_receiver(r, true)))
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
                if tail_ident(qual).starts_with(char::is_uppercase) && !self.bound_type(n, qual) {
                    self.type_ref(src, qual, line);
                }
            }
            // Keep the conventional constructor spelling for search. Resolution
            // still checks the factory's actual return fact before binding it.
            if self.lang == L::Rust
                && let Some(ty) = fac.and_then(|path| path.strip_suffix("::new"))
            {
                qual = ty;
            }
            let mut scope = match fac {
                Some(path) => {
                    let mut scope = format!("@factory:{path}");
                    if self.lang == L::Rust
                        && let Some((base, method)) = path.split_once('.')
                    {
                        let mut base_slot = None;
                        if let Some((ty, factory)) = self.owner(n, base, owner, &mut base_slot) {
                            if factory && !ty.contains('.') {
                                scope = format!("@factory:{ty}");
                                if let Some(i) = base_slot {
                                    scope.push_str(&format!("#{i}"));
                                }
                                scope.push_str(&format!(">{method}"));
                            } else if !factory {
                                scope = format!("@factory:{ty}::{method}");
                            }
                        }
                    }
                    if let Some(idx) = slot {
                        scope.push_str(&format!("#{idx}"));
                    }
                    scope
                }
                None if matches!(self.lang, L::Rust | L::Go) => qual.to_owned(),
                None if tgt.kind() == "member_expression" => receiver
                    .and_then(|r| self.js_chain(r, owner))
                    .unwrap_or_default(),
                None => String::new(),
            };
            if self.lang == L::Rust
                && simple
                && !static_p
                && inferred.is_none()
                && let Some(path) = self.match_variant(n, prefix)
            {
                scope = format!("@variant:{path}");
            }
            if self.lang == L::Rust
                && !static_p
                && inferred.is_none()
                && let Some(field) = receiver.and_then(|r| self.field_scope(r))
            {
                scope = field;
            }
            if qual == "@pattern" {
                scope = "@pattern".into();
                qual = "";
            }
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
                    let mut key = format!("{scope}\0{q}");
                    // Distinguish imported properties before @method deduplication.
                    let mut binding = None;
                    if (is_js || self.lang == L::Python) && scope != "@method:generic" {
                        let bound = if !qual.is_empty() {
                            qual
                        } else if receiver.is_none() {
                            raw
                        } else if scope == "@method" && prefix.split('.').all(is_ident) {
                            prefix
                        } else {
                            ""
                        };
                        let root = bound.split('.').next().unwrap_or_default();
                        if !root.is_empty()
                            && (self.import_names.contains(root)
                                || self.lang == L::Python
                                    && self
                                        .import_names
                                        .iter()
                                        .any(|i| i.split('.').next() == Some(root))
                                || receiver.is_none() && self.shadows_import(n, root))
                        {
                            let shadow = self.shadows_import(n, root);
                            key.push_str(&format!("\0{root}:{shadow}"));
                            binding = Some((root.to_owned(), shadow));
                        }
                    }
                    let idx = self.edges.len();
                    self.push_scoped(src, E::Calls, (&q, qual, &scope), &key, (line, 0.85));
                    if idx < self.edges.len()
                        && let Some(binding) = binding
                    {
                        self.call_bindings.insert(idx, binding);
                    }
                }
                _ => {}
            }
        }
        self.walk_field(n, "arguments", owner, Some(src), depth);
    }

    pub(super) fn finish(&mut self) {
        self.finish_exports();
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
            addeventlistener removeeventlistener createelement appendchild stringify parse \
            structuredclone tolowercase touppercase tolocalelowercase tolocaleuppercase trimstart \
            trimend padstart padend repeat charat charcodeat codepointat lastindexof isarray isnan \
            isfinite isinteger encodeuricomponent decodeuricomponent encodeuri decodeuri setinterval \
            clearinterval queuemicrotask atob btoa freeze fromentries";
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
        const RUST_METHODS: &str = "map_or map_or_else to_vec into_boxed_slice into_boxed_str with_capacity \
            reserve shrink_to_fit saturating_add saturating_sub checked_add checked_sub \
            wrapping_add to_ascii_lowercase to_ascii_uppercase eq_ignore_ascii_case \
            is_ascii_whitespace is_ascii_alphanumeric is_ascii_digit rsplit_once \
            split_once split_whitespace split_ascii_whitespace rsplit trim_start_matches \
            trim_end_matches trim_matches floor_char_boundary ceil_char_boundary push_str \
            extend_from_slice copy_from_slice sort_unstable sort_unstable_by_key \
            binary_search binary_search_by dedup_by entry or_default or_insert \
            or_insert_with and_modify into_values into_keys values keys cloned copied \
            peekable peek filter_map find_map position rposition step_by chain cycle \
            take_while skip_while flatten inspect for_each try_for_each try_fold \
            min_by_key max_by_key cmp total_cmp abs_diff";
        const PY_BUILTINS: &str = "len range enumerate zip map filter sorted reversed sum min max abs round pow \
            divmod any all isinstance issubclass hasattr getattr setattr delattr callable \
            type id hash repr str int float bool bytes bytearray list tuple dict set \
            frozenset object print input open iter next slice chr ord hex oct bin format \
            vars dir globals locals super";
        const PY_METHODS: &str = "append extend insert pop remove clear index count sort reverse copy keys \
            values items setdefault popitem add discard union intersection difference \
            strip lstrip rstrip split rsplit splitlines join replace find rfind startswith \
            endswith lower upper title capitalize casefold encode decode isdigit isalpha \
            isalnum isspace islower isupper removeprefix removesuffix zfill partition \
            rpartition";
        const GO_BUILTINS: &str = "make new len cap append copy delete close panic recover complex real imag \
            clear min max print println";
        const GO_PACKAGES: &str = "fmt strings strconv bytes errors sort slices maps math time context sync os io \
            bufio path/filepath log encoding/json path regexp unicode reflect net/url \
            sync/atomic io/fs";
        const NODE: &str = "fs fs/promises path path/posix path/win32 os crypto assert assert/strict \
            url http https http2 net stream stream/promises stream/web util util/types events buffer \
            child_process zlib readline readline/promises worker_threads perf_hooks dns dns/promises tls \
            vm timers timers/promises querystring string_decoder tty dgram cluster v8 inspector async_hooks \
            diagnostics_channel module process constants domain punycode sqlite wasi";
        const PY: &str = "os sys json re math time datetime pathlib tempfile unittest typing collections \
            itertools functools subprocess shutil hashlib logging asyncio io copy csv enum glob hmac http \
            inspect operator pickle platform pprint queue random secrets signal socket sqlite3 ssl statistics \
            string struct textwrap threading traceback types urllib uuid warnings weakref xml zipfile zlib \
            argparse base64 bisect codecs contextlib dataclasses decimal difflib errno fnmatch fractions gc \
            gzip heapq html importlib ipaddress locale mimetypes multiprocessing numbers shlex stat tarfile \
            tomllib unicodedata abc atexit builtins cmath concurrent ctypes email lzma mmap select selectors zoneinfo";
        let rust_std = |path: &str| {
            matches!(
                path.trim_start_matches("::").split("::").next(),
                Some("std" | "core" | "alloc")
            )
        };
        let mut names: HashSet<_> = self
            .symbols
            .iter()
            .filter(|s| s.kind != K::Field)
            .map(|s| s.name.clone())
            .collect();
        let mut rust_std_imports = HashSet::new();
        let mut wildcard = false;
        let mut node_std_imports = HashSet::new();
        let mut py_std_imports = HashSet::new();
        let mut go_std = HashSet::new();
        for e in self.edges.iter().filter(|e| e.edge_kind == E::Imports) {
            let path = e.dst_scope_rel.as_str();
            if e.dst_qualifier.is_empty() {
                wildcard |=
                    self.lang == L::Python && e.dst_name.trim_start_matches("export:") == "*";
                wildcard |= self.lang == L::Rust && !rust_std(&e.dst_scope_rel);
                continue;
            }
            match self.lang {
                L::JavaScript | L::TypeScript | L::Tsx
                    if !e.dst_name.starts_with("export:")
                        && (path.starts_with("node:") || has_word(NODE, path)) =>
                {
                    node_std_imports.insert(e.dst_qualifier.clone());
                }
                L::Python => {
                    let local = e
                        .dst_qualifier
                        .split('.')
                        .next()
                        .unwrap_or_default()
                        .to_owned();
                    if !path.starts_with('.')
                        && has_word(PY, path.split('.').next().unwrap_or_default())
                    {
                        py_std_imports.insert(local);
                    } else {
                        names.insert(local);
                    }
                }
                L::Rust if rust_std(&e.dst_scope_rel) => {
                    if e.dst_qualifier != "HashMap" {
                        rust_std_imports.insert(e.dst_qualifier.clone());
                    }
                }
                L::Go if has_word(GO_PACKAGES, &e.dst_scope_rel) => {
                    go_std.insert(e.dst_qualifier.clone());
                }
                _ => {
                    names.insert(e.dst_qualifier.clone());
                }
            }
        }
        let mut indices = 0..;
        self.edges.retain(|e| {
            let binding = indices.next().and_then(|i| self.call_bindings.get(&i));
            if self.lang == L::Rust && matches!(e.edge_kind, E::Calls | E::References) {
                let head = e.dst_name.split("::").next().unwrap_or("");
                let explicit_project =
                    e.dst_scope_rel
                        .strip_prefix("@factory:")
                        .is_some_and(|path| {
                            path.contains("::") && !path.starts_with(head) && !rust_std(path)
                        });
                let primitive = e.dst_name.contains("::")
                    && has_word(
                        "str usize isize u8 u16 u32 u64 u128 i8 i16 i32 i64 i128 char f32 f64 bool",
                        head,
                    );
                if !names.contains(head)
                    && !explicit_project
                    && (rust_std_imports.contains(head)
                        || rust_std(head)
                        || primitive
                        || (!wildcard && has_word("Vec String Default Option Result Box", head)))
                {
                    return false;
                }
            }
            if e.edge_kind == E::References
                && e.dst_qualifier == "@value"
                && e.dst_scope_rel.is_empty()
            {
                return wildcard || names.contains(&e.dst_name);
            }
            if e.edge_kind != E::Calls || (self.lang == L::Python && wildcard) {
                return true;
            }
            if let Some((root, shadow)) = binding {
                if *shadow || names.contains(root) {
                    return true;
                }
                if node_std_imports.contains(root) || py_std_imports.contains(root) {
                    return false;
                }
            }
            let tail = tail_ident(&e.dst_name);
            let (tl, ql) = (
                tail.to_ascii_lowercase(),
                e.dst_qualifier.to_ascii_lowercase(),
            );
            let qual = e.dst_qualifier.trim_start_matches("::");
            let head = qual.split("::").next().unwrap_or_default();
            let noise = match self.lang {
                L::Rust => {
                    let scope = e
                        .dst_scope_rel
                        .strip_prefix("@factory:")
                        .unwrap_or(&e.dst_scope_rel);
                    let project =
                        scope.contains("::") && !scope.starts_with('@') && !rust_std(scope);
                    (ql.is_empty()
                        && (has_word(RS, &tl)
                            || (e.dst_scope_rel == "@method" && has_word(RUST_METHODS, &tail))))
                        || (!ql.is_empty()
                            && !project
                            && tail_ident(qual) != "HashMap"
                            && (rust_std(qual)
                                || rust_std(scope)
                                || rust_std_imports.contains(head)
                                || matches!(
                                    qual,
                                    "Box" | "Vec" | "Arc" | "Rc" | "String" | "serde_json"
                                )
                                || (!wildcard
                                    && matches!(
                                        qual,
                                        "Option" | "Result" | "Default" | "str" | "slice" | "char"
                                    ))))
                }
                L::Python => {
                    ql.is_empty()
                        && if e.dst_scope_rel == "@method" {
                            has_word(PY_METHODS, &tail)
                        } else {
                            has_word(PY_BUILTINS, &tail)
                        }
                }
                L::Go => {
                    (ql.is_empty() && e.dst_scope_rel.is_empty() && has_word(GO_BUILTINS, &tail))
                        || go_std.contains(&e.dst_qualifier)
                }
                L::JavaScript | L::TypeScript | L::Tsx => {
                    e.dst_scope_rel != "@method:generic"
                        && has_word(JS, if ql.is_empty() { &tl } else { &ql })
                }
                _ => false,
            };
            !noise
                || names.contains(&tail)
                || names.contains(&e.dst_qualifier)
                || (self.lang == L::Rust && !head.is_empty() && names.contains(head))
        });
    }
}

impl WalkCtx<'_> {
    // A var declared inside a nested block shadows imports throughout the
    // enclosing function. Stop at child functions and cache one set per scope.
    fn hoisted(&mut self, scope: Node<'_>, name: &str) -> bool {
        if let Some(vars) = self.hoisted_vars.get(&scope.id()) {
            return vars.contains(name);
        }
        let mut vars = HashSet::new();
        let mut pending = vec![scope];
        while let Some(node) = pending.pop() {
            if node != scope
                && (node.child_by_field_name("parameters").is_some()
                    || node.kind() == "arrow_function")
            {
                continue;
            }
            if node.kind() == "variable_declaration" {
                for decl in node.named_children(&mut node.walk()) {
                    if let Some(pat) = decl.child_by_field_name("name") {
                        let mut patterns = vec![pat];
                        while let Some(p) = patterns.pop() {
                            match p.kind() {
                                "identifier" | "shorthand_property_identifier_pattern" => {
                                    vars.insert(self.txt(p).to_owned());
                                }
                                "pair_pattern" => patterns.extend(p.child_by_field_name("value")),
                                "assignment_pattern" | "object_assignment_pattern" => {
                                    patterns.extend(p.child_by_field_name("left"))
                                }
                                _ => patterns.extend(p.named_children(&mut p.walk())),
                            }
                        }
                    }
                }
            }
            pending.extend(node.named_children(&mut node.walk()));
        }
        let shadow = vars.contains(name);
        self.hoisted_vars.insert(scope.id(), vars);
        shadow
    }
    fn value_shadowed(&mut self, n: Node<'_>, name: &str) -> bool {
        if self.lang != L::Rust
            && ancestors(n, |_, p| {
                ((p.kind() == "arrow_function" || p.child_by_field_name("parameters").is_some())
                    && self.hoisted(p, name))
                .then_some(())
            })
            .is_some()
        {
            return true;
        }
        let binds = |d: Node<'_>| {
            let pat = ["pattern", "name", "left", "parameter"]
                .iter()
                .find_map(|k| d.child_by_field_name(k))
                .unwrap_or(d);
            self.pattern_shadows(pat, name)
        };
        ancestors(n, |cur, p| {
            let shadow = match p.kind() {
                "block" | "statement_block" if !self.js_block_has(p, name) => false,
                "block" | "statement_block" => {
                    let mut found = false;
                    let before = if self.lang == L::Rust {
                        cur.start_byte()
                    } else {
                        usize::MAX
                    };
                    scan_block_decls(p, before, true, |d| {
                        if matches!(d.kind(), "let_declaration" | "variable_declarator") && binds(d)
                        {
                            found = true;
                        }
                    });
                    found
                }
                "for_expression" | "for_in_statement" | "catch_clause" | "match_arm" => binds(p),
                "for_statement" => p
                    .child_by_field_name("initializer")
                    .is_some_and(|d| d.named_children(&mut d.walk()).any(binds)),
                "if_expression" | "while_expression" => p
                    .child_by_field_name("condition")
                    .is_some_and(|c| c.kind() == "let_condition" && binds(c)),
                _ => {
                    p.child_by_field_name("parameter").is_some_and(binds)
                        || p.child_by_field_name("parameters")
                            .is_some_and(|ps| ps.named_children(&mut ps.walk()).any(binds))
                }
            };
            shadow.then_some(())
        })
        .is_some()
    }

    pub(super) fn reference(&mut self, n: Node<'_>, owner: Option<&str>, src: &str) {
        let js = matches!(self.lang, L::TypeScript | L::Tsx | L::JavaScript);
        let (recv, key) = match n.kind() {
            "field_expression" => ("value", "field"),
            "member_expression" => ("object", "property"),
            "selector_expression" => ("operand", "field"),
            "attribute" => ("object", "attribute"),
            "identifier" | "scoped_identifier" if js || self.lang == L::Rust => {
                let Some(p) = n.parent() else { return };
                let value = match p.kind() {
                    "arguments" | "array" | "array_expression" => true,
                    "variable_declarator"
                    | "let_declaration"
                    | "const_item"
                    | "static_item"
                    | "field_initializer"
                    | "required_parameter"
                    | "optional_parameter"
                    | "pair" => p.child_by_field_name("value") == Some(n),
                    "assignment_pattern" => p.child_by_field_name("right") == Some(n),
                    "export_specifier" => p.child_by_field_name("name") == Some(n),
                    "ternary_expression" => p.child_by_field_name("condition") != Some(n),
                    "binary_expression" if js => {
                        matches!(self.f(p, "operator"), Some("||" | "??"))
                            && p.child_by_field_name("right") == Some(n)
                    }
                    _ => false,
                };
                if !value {
                    return;
                }
                let name = self.txt(n);
                let scope = self.f(n, "path").unwrap_or("");
                if (self.lang == L::Rust
                    && name
                        .rsplit("::")
                        .next()
                        .is_some_and(|leaf| leaf.starts_with(char::is_uppercase)))
                    || !name.split("::").all(is_ident)
                    || (scope.is_empty() && self.value_shadowed(n, name))
                {
                    return;
                }
                self.push_scoped(
                    src,
                    E::References,
                    (name, "@value", scope),
                    name,
                    (Self::line(n), 0.9),
                );
                return;
            }
            _ => return,
        };
        if ancestors(n, |cur, parent| {
            (!matches!(
                parent.kind(),
                "generic_function" | "parenthesized_expression" | "instantiation_expression"
            ))
            .then(|| parent.child_by_field_name("function") == Some(cur))
        }) == Some(true)
        {
            return;
        }
        let (Some(name), Some(r)) = (self.f(n, key), n.child_by_field_name(recv)) else {
            return;
        };
        if name.len() < 4
            || has_word("id name data type value len err ok ctx req res", name)
            || !is_ident(name)
        {
            return;
        }
        let raw = self.txt(r);
        let ty = self
            .expression_type(r)
            .or_else(|| {
                self.owner(n, raw, owner, &mut None)
                    .filter(|v| !v.1)
                    .map(|v| v.0)
            })
            .filter(|t| !t.starts_with('@'));
        // Without receiver evidence these generic names are frequent across unrelated types.
        if ty.is_none()
            && has_word(
                "root path file kind line text body args item size node list info",
                name,
            )
        {
            return;
        }
        let qual = ty.map_or_else(|| "@field".to_owned(), |t| format!("@field:{t}"));
        self.push_scoped(
            src,
            E::References,
            (name, &qual, ""),
            &format!("{qual}.{name}"),
            (Self::line(n), 0.85),
        );
    }
}

#[cfg(test)]
mod r30_block_tests {
    use super::*;
    use crate::extract::extract_file;
    use std::fmt::Write as _;

    fn pad_decls(prefix: &str, count: usize) -> String {
        let mut out = String::new();
        for i in 0..count {
            let _ = writeln!(out, "    const {prefix}_{i} = {i};");
        }
        out
    }

    #[test]
    fn r30_block_long_block_bound_and_unbound_refs() -> T3Result<()> {
        let top_pad = pad_decls("top_pad", 110);
        let fn_pad = pad_decls("fn_pad", 120);
        let src = format!(
            "class OuterSvc {{ ping() {{}} }}\n\
             class WorkerSvc {{ work() {{}} }}\n\
             const outerSvc = new OuterSvc();\n\
             {top_pad}\
             function run() {{\n\
                 const svc = new WorkerSvc();\n\
             {fn_pad}\
                 svc.work();\n\
                 svc.work();\n\
                 outerSvc.ping();\n\
                 outerSvc.ping();\n\
                 unboundRecv.work();\n\
                 unboundRecv.work();\n\
                 unboundFn();\n\
                 unboundFn();\n\
             }}\n"
        );
        let ext = extract_file("", "r30_long.ts", L::TypeScript, &src)?;
        let calls: Vec<_> = ext
            .edges
            .iter()
            .filter(|e| e.edge_kind == E::Calls)
            .collect();

        let svc_calls = calls
            .iter()
            .filter(|e| e.dst_name == "WorkerSvc.work" && e.dst_qualifier == "WorkerSvc")
            .count();
        assert_eq!(svc_calls, 2);

        let outer_calls = calls
            .iter()
            .filter(|e| e.dst_name == "OuterSvc.ping" && e.dst_qualifier == "OuterSvc")
            .count();
        assert_eq!(outer_calls, 2);

        let unbound_member_calls = calls
            .iter()
            .filter(|e| {
                e.dst_name == "work" && e.dst_qualifier.is_empty() && e.dst_scope_rel == "@method"
            })
            .count();
        assert_eq!(unbound_member_calls, 2);

        let unbound_free_calls = calls
            .iter()
            .filter(|e| e.dst_name == "unboundFn" && e.dst_qualifier.is_empty())
            .count();
        assert_eq!(unbound_free_calls, 2);

        assert!(
            !calls
                .iter()
                .any(|e| e.dst_qualifier == "unboundRecv" || e.dst_name.contains("unboundRecv"))
        );
        Ok(())
    }

    #[test]
    fn r30_block_same_name_shadowing_order() -> T3Result<()> {
        let pad = pad_decls("pad", 40);
        let src = format!(
            "class OuterSvc {{ act() {{}} }}\n\
             class InnerSvc {{ act() {{}} }}\n\
             class FirstSvc {{ act() {{}} }}\n\
             class SecondSvc {{ act() {{}} }}\n\
             class ThirdSvc {{ act() {{}} }}\n\
             function nestedOrder() {{\n\
                 const svc = new OuterSvc();\n\
                 {{\n\
             {pad}\
                     svc.act();\n\
                     const svc = new InnerSvc();\n\
                     svc.act();\n\
                 }}\n\
             }}\n\
             function sameBlockOrder() {{\n\
                 var cur = new FirstSvc();\n\
             {pad}\
                 cur.act();\n\
                 var cur = new SecondSvc();\n\
                 cur.act();\n\
                 var cur = new ThirdSvc();\n\
                 cur.act();\n\
             }}\n"
        );
        let ext = extract_file("", "r30_shadow.ts", L::TypeScript, &src)?;
        let mut act_calls: Vec<_> = ext
            .edges
            .iter()
            .filter(|e| e.edge_kind == E::Calls && e.dst_name.ends_with(".act"))
            .collect();
        act_calls.sort_by_key(|e| e.line);
        let quals: Vec<&str> = act_calls.iter().map(|e| e.dst_qualifier.as_str()).collect();
        assert_eq!(
            quals,
            vec!["OuterSvc", "InnerSvc", "FirstSvc", "SecondSvc", "ThirdSvc"]
        );
        Ok(())
    }

    #[test]
    fn r30_block_destructured_and_require() -> T3Result<()> {
        let pad = pad_decls("pad", 50);
        let src = format!(
            "const assert = require('node:assert');\n\
             const {{ load: readCfg }} = require('./cfg');\n\
             class Runner {{ run() {{}} }}\n\
             function destructuredAndCjs() {{\n\
                 const c = new Runner();\n\
             {pad}\
                 const {{ run }} = c;\n\
                 run();\n\
                 readCfg();\n\
                 assert();\n\
             }}\n\
             function sameScopeReset() {{\n\
                 const c = new Runner();\n\
                 var {{ run }} = c;\n\
                 run();\n\
                 var run = customRun;\n\
                 run();\n\
             }}\n\
             function innerShadowRequire() {{\n\
             {pad}\
                 const assert = customAssert;\n\
                 assert();\n\
             }}\n"
        );
        let ext = extract_file("", "r30_cjs.js", L::JavaScript, &src)?;

        assert!(ext.edges.iter().any(|e| {
            e.edge_kind == E::Imports && e.dst_name == "load" && e.dst_qualifier == "readCfg"
        }));
        assert!(ext.edges.iter().any(|e| {
            e.edge_kind == E::Imports && e.dst_name == "*" && e.dst_qualifier == "assert"
        }));

        let calls: Vec<_> = ext
            .edges
            .iter()
            .filter(|e| e.edge_kind == E::Calls)
            .collect();

        let runner_runs = calls
            .iter()
            .filter(|e| e.dst_name == "Runner.run" && e.dst_qualifier == "Runner")
            .count();
        assert_eq!(runner_runs, 2);

        let plain_runs = calls
            .iter()
            .filter(|e| e.dst_name == "run" && e.dst_qualifier.is_empty())
            .count();
        assert_eq!(plain_runs, 1);

        let read_cfg_calls = calls
            .iter()
            .filter(|e| e.dst_name == "readCfg" && e.dst_qualifier.is_empty())
            .count();
        assert_eq!(read_cfg_calls, 1);

        // Unshadowed `require('node:assert')` call is dropped as stdlib, while locally
        // shadowed `const assert = customAssert; assert();` is retained.
        let assert_calls = calls
            .iter()
            .filter(|e| e.dst_name == "assert" && e.dst_qualifier.is_empty())
            .count();
        assert_eq!(assert_calls, 1);
        Ok(())
    }

    #[test]
    fn r30_block_non_ascii_and_negative() -> T3Result<()> {
        let mut pad = String::new();
        for i in 0..110 {
            let _ = writeln!(pad, "    const naïve_{i} = {i};");
        }
        let src = format!(
            "class CaféSvc {{ brew() {{}} }}\n\
             function serve() {{\n\
                 const café = new CaféSvc();\n\
             {pad}\
                 café.brew();\n\
                 unboundΩ.brew();\n\
                 unboundAscii.brew();\n\
             }}\n"
        );
        let ext = extract_file("", "r30_utf8.ts", L::TypeScript, &src)?;
        let calls: Vec<_> = ext
            .edges
            .iter()
            .filter(|e| e.edge_kind == E::Calls)
            .collect();

        assert_eq!(
            calls
                .iter()
                .filter(|e| e.dst_name == "CaféSvc.brew" && e.dst_qualifier == "CaféSvc")
                .count(),
            1
        );
        assert_eq!(
            calls
                .iter()
                .filter(|e| {
                    e.dst_name == "brew"
                        && e.dst_qualifier.is_empty()
                        && e.dst_scope_rel == "@method"
                })
                .count(),
            2
        );
        Ok(())
    }

    #[test]
    fn r30_block_import_not_shadowed_by_unrelated() -> T3Result<()> {
        let pad = pad_decls("unrelated", 115);
        let src = format!(
            "import {{ helperSvc }} from './helper';\n\
             import {{ readFileSync }} from 'node:fs';\n\
             class LocalHelper {{ invoke() {{}} }}\n\
             function sink(v: unknown) {{ return v; }}\n\
             function unshadowed() {{\n\
             {pad}\
                 helperSvc();\n\
                 helperSvc.invoke();\n\
                 sink(helperSvc);\n\
                 readFileSync();\n\
             }}\n\
             function locallyBound() {{\n\
             {pad}\
                 const helperSvc = new LocalHelper();\n\
                 const readFileSync = localReader;\n\
                 helperSvc.invoke();\n\
                 sink(helperSvc);\n\
                 readFileSync();\n\
             }}\n"
        );
        let ext = extract_file("", "r30_import.ts", L::TypeScript, &src)?;
        let calls: Vec<_> = ext
            .edges
            .iter()
            .filter(|e| e.edge_kind == E::Calls)
            .collect();

        assert_eq!(
            calls
                .iter()
                .filter(|e| e.dst_name == "helperSvc" && e.dst_qualifier.is_empty())
                .count(),
            1
        );
        assert_eq!(
            calls
                .iter()
                .filter(|e| e.dst_name == "helperSvc.invoke" && e.dst_qualifier == "helperSvc")
                .count(),
            1
        );
        assert_eq!(
            calls
                .iter()
                .filter(|e| e.dst_name == "LocalHelper.invoke" && e.dst_qualifier == "LocalHelper")
                .count(),
            1
        );
        assert_eq!(
            calls
                .iter()
                .filter(|e| e.dst_name == "readFileSync" && e.dst_qualifier.is_empty())
                .count(),
            1
        );

        let val_refs = ext
            .edges
            .iter()
            .filter(|e| {
                e.edge_kind == E::References
                    && e.dst_name == "helperSvc"
                    && e.dst_qualifier == "@value"
            })
            .count();
        assert_eq!(val_refs, 1);
        Ok(())
    }
}
