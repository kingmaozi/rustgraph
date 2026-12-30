//! Static project manifest index for cross-ecosystem import resolution.

pub use crate::types::LangFamily;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::{cmp::Reverse, fmt::Write as _, mem, path::Path};
use t3_core::{SafePathGuard, sha256_hex};

const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_MANIFEST_READS: usize = 64;
const TS_EXTENSIONS: &[&str] = &[".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"];

/// Static index of project manifests for resolving module and package imports.
#[derive(Debug, Clone, Default)]
pub struct ManifestIndex {
    crates: HashMap<String, String>,
    ts_base: Option<String>,
    ts_paths: Vec<(String, Vec<String>)>,
    go_mod: Option<String>,
    go_reps: Vec<(String, String)>,
    py_pkg: Option<(String, bool)>,
}

impl ManifestIndex {
    pub(crate) fn rust_crates(&self) -> &HashMap<String, String> {
        &self.crates
    }

    /// Loads manifests from `root` using symlink-safe bounded reads; never panics or errors.
    #[must_use]
    pub fn load(root: &Path) -> Self {
        let abs = root.is_absolute().then(|| root.to_path_buf());
        abs.or_else(|| std::env::current_dir().ok().map(|d| d.join(root)))
            .and_then(|p| SafePathGuard::open_existing_dir_no_follow(&p).ok())
            .map_or_else(Self::default, |g| Self::load_with_fingerprint(&g).0)
    }

    pub(crate) fn load_with_fingerprint(guard: &SafePathGuard) -> (Self, String) {
        let (mut idx, mut r) = (Self::default(), (0usize, String::new()));
        for f in "Cargo.toml tsconfig.json jsconfig.json go.mod pyproject.toml".split(' ') {
            let Some(b) = read_m(guard, f, &mut r) else {
                continue;
            };
            match f {
                "Cargo.toml" => idx.load_rust(&b, guard, &mut r),
                "go.mod" => idx.load_go(&b),
                "pyproject.toml" => {
                    let mut pkg = None;
                    walk_toml(&b, |s, k, _, v| {
                        if (s, k) == ("project", "name")
                            && let Some(x) = v.filter(|x| !x.is_empty())
                        {
                            pkg = Some(x.to_ascii_lowercase().replace(['-', '.'], "_"));
                        }
                    });
                    let d = guard.list_subdirs_limited(Path::new("src"), 512, 64);
                    let t = d.map_or('0', |v| if v.is_empty() { '1' } else { '2' });
                    r.1.push(t);
                    idx.py_pkg = pkg.map(|p| (p, t == '2'));
                }
                _ => {
                    let Ok(v) = serde_json::from_str::<Value>(&strip_unquoted(&b, 1)) else {
                        continue;
                    };
                    let c = &v["compilerOptions"];
                    let b = c["baseUrl"].as_str().and_then(|s| join_norm("", s));
                    idx.ts_base = b.or(idx.ts_base);
                    for (pat, v) in c["paths"].as_object().into_iter().flatten() {
                        let it = v.as_array().into_iter().flatten();
                        let ts: Vec<_> = it.filter_map(Value::as_str).map(str::to_owned).collect();
                        if !ts.is_empty() {
                            idx.ts_paths.retain(|(p, _)| p != pat);
                            idx.ts_paths.push((pat.clone(), ts));
                        }
                    }
                }
            }
        }
        (idx, sha256_hex(r.1.as_bytes()))
    }

    /// Resolves `spec` from `from_rel` within `family` against `indexed_files`.
    #[must_use]
    pub fn resolve(
        &self,
        from_rel: &str,
        spec: &str,
        family: LangFamily,
        indexed_files: &HashSet<String>,
    ) -> Option<String> {
        let f = indexed_files;
        match family {
            LangFamily::Rust => {
                let k = spec.split("::").next().filter(|s| !s.is_empty())?;
                probe(self.crates.get(&k.replace('-', "_"))?, &[""], f, true)
            }
            LangFamily::JsTs if !spec.is_empty() && !f.is_empty() => {
                let ts = |b: &str, r: &str| {
                    let base = join_norm(b, r).filter(|s| !s.is_empty())?;
                    probe(&base, &[""], f, false)
                        .or_else(|| probe(&base, TS_EXTENSIONS, f, false))
                        .or_else(|| probe(&format!("{base}/index"), TS_EXTENSIONS, f, false))
                };
                if spec.starts_with("./") || spec.starts_with("../") {
                    return ts(from_rel.rsplit_once('/').map_or("", |(d, _)| d), spec);
                }
                let base = self.ts_base.as_deref().unwrap_or("");
                let mut cs: Vec<_> = self
                    .ts_paths
                    .iter()
                    .filter_map(|(p, l)| prefix_match(spec, p, false).map(|(n, c)| (n, c, l)))
                    .collect();
                cs.sort_by_key(|m| Reverse(m.0));
                let hit = cs.into_iter().find_map(|(_, k, l)| {
                    let sub = |t: &String| k.map_or_else(|| t.clone(), |c| t.replacen('*', c, 1));
                    l.iter().find_map(|t| ts(base, &sub(t)))
                });
                hit.or_else(|| self.ts_base.as_deref().and_then(|b| ts(b, spec)))
            }
            LangFamily::Go => {
                let m = self.go_mod.as_deref().map(|m| (m, ""));
                let reps = self.go_reps.iter().map(|(o, n)| (o.as_str(), n.as_str()));
                let (_, r, d) = m
                    .into_iter()
                    .chain(reps)
                    .filter_map(|(p, d)| prefix_match(spec, p, true).map(|(n, r)| (n, r, d)))
                    .min_by_key(|x| Reverse(x.0))?;
                let base = join_norm(d, r.unwrap_or("").trim_start_matches('/'))?;
                let p = (!base.is_empty()).then(|| format!("{base}/"));
                let ok = |x: &&String| {
                    x.strip_prefix(p.as_deref().unwrap_or(""))
                        .is_some_and(|r| r.ends_with(".go") && !r.contains('/'))
                };
                let hit = f.get(&base).filter(|s| !s.is_empty());
                hit.or_else(|| f.iter().filter(ok).min()).cloned()
            }
            LangFamily::Python => {
                let (pkg, src) = self.py_pkg.as_ref()?;
                let mut ps = spec.split('.');
                (ps.next()?.to_ascii_lowercase().replace('-', "_") == *pkg).then_some(())?;
                let base = format!("{}{pkg}", if *src { "src/" } else { "" });
                let sub = ps.filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/");
                let p = (!sub.is_empty()).then(|| format!("{base}/{sub}"));
                p.and_then(|p| probe(&p, &[".py", "/__init__.py"], f, true))
                    .or_else(|| probe(&base, &["/__init__.py"], f, true))
            }
            _ => None,
        }
    }

    fn load_rust(&mut self, root: &str, g: &SafePathGuard, r: &mut (usize, String)) {
        let (mut seen, mut globs) = (HashSet::new(), HashSet::new());
        for m in self.parse_rust("", root) {
            if r.0 >= MAX_MANIFEST_READS {
                break;
            }
            let c = m.replace('\\', "/");
            let t = c.trim().trim_start_matches("./").trim_end_matches('/');
            if t.is_empty() || !seen.insert(t.to_owned()) {
                continue;
            }
            let dirs: Vec<_> = match t.strip_suffix("/*").or_else(|| (t == "*").then_some("")) {
                Some(s) => match join_norm("", s) {
                    Some(p) if !globs.insert(p.clone()) => continue,
                    Some(_) if globs.len() > 16 => break,
                    Some(p) => {
                        let d = Path::new(if p.is_empty() { "." } else { &p });
                        let v = g.list_subdirs_limited(d, 512, 64).unwrap_or_default();
                        v.iter()
                            .filter_map(|n| join_norm(&p, n.to_str()?))
                            .collect()
                    }
                    None => continue,
                },
                None => join_norm("", t).into_iter().collect(),
            };
            for d in dirs {
                if let Some(b) = join_norm(&d, "Cargo.toml").and_then(|p| read_m(g, &p, r)) {
                    self.parse_rust(&d, &b);
                }
            }
        }
    }

    fn parse_rust(&mut self, dir: &str, content: &str) -> Vec<String> {
        let (mut pkg, mut lib, mut members) = (None, None, Vec::new());
        walk_toml(content, |sec, k, v, val| match (sec, k) {
            ("package", "name") => pkg = val.map(str::to_owned).or_else(|| pkg.take()),
            ("lib", "path") => lib = val.map(str::to_owned).or_else(|| lib.take()),
            ("workspace", "members") => {
                let s = v.split_once('[').map_or("", |(_, a)| a);
                let mut it = s.split_once(']').map_or(s, |(b, _)| b).split('"').skip(1);
                while let (Some(x), Some(_)) = (it.next(), it.next()) {
                    members.extend((!x.is_empty()).then(|| x.to_owned()));
                }
            }
            _ => {}
        });
        let rel = join_norm(dir, lib.as_deref().unwrap_or("src/lib.rs"));
        if let (Some(name), Some(rel)) = (pkg, rel.filter(|s| !s.is_empty())) {
            self.crates
                .extend([(name.replace('-', "_"), rel.clone()), (name, rel)]);
        }
        members
    }

    fn load_go(&mut self, content: &str) {
        let mut in_rep = false;
        let sp = |r: &&str| r.is_empty() || r.starts_with(|c: char| c.is_whitespace() || c == '(');
        for raw in content.lines() {
            let l = raw.split("//").next().unwrap_or("").trim();
            let r = l.strip_prefix("replace").filter(sp);
            if let Some(t) = in_rep.then_some(l).or_else(|| r.map(str::trim)) {
                let end = t.starts_with(')');
                in_rep = ((in_rep && !end) || t.starts_with('(')) && !t.ends_with(')');
                let s = (!end).then_some(t.strip_prefix('(').unwrap_or(t).trim_end_matches(')'));
                if let Some((a, b)) = s.and_then(|s| s.split_once("=>")) {
                    let (o, n) = (go_tok(a), go_tok(b));
                    let p = (!o.is_empty() && n.starts_with('.')).then(|| join_norm("", n));
                    self.go_reps.extend(p.flatten().map(|p| (o.to_owned(), p)));
                }
            } else if let Some(("module", m)) = l.split_once(char::is_whitespace) {
                let m = go_tok(m);
                if !m.is_empty() {
                    self.go_mod = Some(m.to_owned());
                }
            }
        }
    }
}

fn go_tok(x: &str) -> &str {
    x.split_whitespace()
        .next()
        .map_or("", |w| w.trim_matches('"'))
}

fn read_m(g: &SafePathGuard, rel: &str, r: &mut (usize, String)) -> Option<String> {
    (r.0 < MAX_MANIFEST_READS).then_some(())?;
    r.0 += 1;
    let b = g.read_regular_limited(Path::new(rel), MAX_MANIFEST_BYTES);
    let h = b.as_deref().map(sha256_hex).unwrap_or_default();
    let _ = write!(r.1, "{rel}\0{h}\0");
    Some(String::from_utf8_lossy(&b.ok()?).into_owned())
}

fn probe(base: &str, exts: &[&str], files: &HashSet<String>, any: bool) -> Option<String> {
    let ok = |p: &String| !p.is_empty() && ((any && files.is_empty()) || files.contains(p));
    exts.iter()
        .find_map(|e| join_norm("", &format!("{base}{e}")).filter(ok))
}

fn prefix_match<'a>(spec: &'a str, pat: &str, slash: bool) -> Option<(usize, Option<&'a str>)> {
    if slash {
        let r = spec.strip_prefix(pat)?;
        let s = r.strip_prefix('/').or_else(|| r.is_empty().then_some(""))?;
        return Some((pat.len(), Some(s)));
    }
    let Some((pre, suf)) = pat.split_once('*') else {
        return (spec == pat).then_some((usize::MAX, None));
    };
    let cap = spec.strip_prefix(pre)?.strip_suffix(suf)?;
    (!suf.contains('*')).then_some((pre.len(), Some(cap)))
}

fn join_norm(base: &str, rel: &str) -> Option<String> {
    for p in [base, rel] {
        let win = matches!(p.as_bytes(), [c, b':', ..] if c.is_ascii_alphabetic());
        (!p.starts_with(['/', '\\']) && !win).then_some(())?;
    }
    let mut out = Vec::new();
    for s in base.split(['/', '\\']).chain(rel.split(['/', '\\'])) {
        if s == ".." {
            out.pop()?;
        } else if !s.is_empty() && s != "." {
            out.push(s);
        }
    }
    Some(out.join("/"))
}

fn strip_unquoted(s: &str, mode: u8) -> String {
    let (mut o, mut q, mut e) = (String::new(), false, false);
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let w = q && !(mode == 0 && c == '\n');
        let esc = w && !e && c == '\\';
        (e, q) = (esc, (w && (e || c != '"')) || (!w && c == '"'));
        match (w || q, mode, c, it.peek().map(|p| p.1)) {
            (false, 0, '#', _) | (false, 1, '/', Some('/')) => {
                o.extend(it.by_ref().find(|&(_, x)| x == '\n').map(|p| p.1));
            }
            (false, 1, '/', Some('*')) => {
                let (mut p, _) = ('\0', it.next());
                let _ = it.find(|&(_, x)| mem::replace(&mut p, x) == '*' && x == '/');
            }
            (false, 2, ',', _) if s[i + 1..].trim_start().starts_with(['}', ']']) => {}
            _ => o.push(c),
        }
    }
    if mode == 1 { strip_unquoted(&o, 2) } else { o }
}

fn walk_toml(content: &str, mut f: impl FnMut(&str, &str, &str, Option<&str>)) {
    let (s, mut sec, mut key, mut buf) = (strip_unquoted(content, 0), "", "", String::new());
    for line in s.lines().map(str::trim).chain(["]"]) {
        if !key.is_empty() {
            buf.push_str(line);
        } else if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            sec = s;
        } else if let Some((k, v)) = line.split_once('=') {
            (key, buf) = (k.trim(), v.trim().to_owned());
        }
        if !key.is_empty() && (!buf.starts_with('[') || buf.contains(']')) {
            let t = buf.trim();
            let q = t.find('"').zip(t.rfind('"')).filter(|(a, b)| b > a);
            let val = q.map_or_else(|| t.split_whitespace().next(), |(a, b)| Some(&t[a + 1..b]));
            f(sec, mem::take(&mut key), &buf, val);
        }
    }
}
