//! Subproject-scoped file discovery, census filtering, and Git delta detection.

use crate::types::Language;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use t3_core::{SafePathGuard, T3Result};

/// Maximum individual source file size indexed (512 KiB).
pub const MAX_SOURCE_FILE_BYTES: u64 = 512 * 1024;

/// Maximum files indexed per project to protect against pathological vendor trees.
pub const MAX_INDEXED_FILES: usize = 8_000;

/// Maximum directory recursion depth when falling back to filesystem walk.
const MAX_WALK_DEPTH: usize = 16;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    ".venv",
    "venv",
    "__pycache__",
    "vendor",
    "generated",
    "__generated__",
    "coverage",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".idea",
    ".vscode",
];

const IGNORED_FILENAMES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lockb",
];

/// Validated candidate source file discovered inside a project root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredFile {
    pub rel_path: String,
    pub lang: Language,
    pub size_bytes: u64,
    pub mtime_ns: i64,
}

/// Returns `true` if a relative path should be skipped by the census filter.
#[must_use]
pub fn is_ignored_rel_path(rel_path: &str) -> bool {
    if rel_path.is_empty() || rel_path.contains('\0') || rel_path.starts_with('/') {
        return true;
    }
    let path = Path::new(rel_path);
    for comp in path.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return true,
            Component::CurDir => continue,
            Component::Normal(os) => {
                let name = os.to_string_lossy();
                if IGNORED_DIRS.contains(&name.as_ref()) {
                    return true;
                }
            }
        }
    }
    let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
        return true;
    };
    if IGNORED_FILENAMES.contains(&file_name) {
        return true;
    }
    [
        ".min.js",
        ".min.mjs",
        ".min.cjs",
        ".bundle.js",
        ".bundle.mjs",
        ".bundle.cjs",
        ".chunk.js",
        ".chunk.mjs",
        ".d.ts",
        ".generated.ts",
        ".generated.js",
        ".generated.mjs",
        ".generated.cjs",
        ".generated.rs",
        ".generated.py",
        ".generated.go",
        ".pb.go",
    ]
    .iter()
    .any(|suffix| file_name.ends_with(suffix))
}

/// Classifies a relative path into a supported [`Language`] if it passes census filters.
#[must_use]
pub fn classify_source_path(rel_path: &str) -> Option<Language> {
    if is_ignored_rel_path(rel_path) {
        return None;
    }
    let ext = Path::new(rel_path).extension()?.to_str()?;
    Language::from_extension(ext)
}

/// Reads current Git `HEAD` commit hash (or empty string if non-Git / unborn).
#[must_use]
pub fn read_git_head(project_root: &Path) -> String {
    git_text(project_root, &["rev-parse", "--short=12", "HEAD"])
}

pub(crate) fn git_output(root: &Path, args: &[&str]) -> Option<std::process::Output> {
    if !has_git_marker(root) {
        return None;
    }
    let out = git_command()
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    out.status.success().then_some(out)
}

fn git_text(root: &Path, args: &[&str]) -> String {
    git_output(root, args)
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_default()
}

/// Returns relative paths of modified, untracked, and deleted files strictly cropped
/// to `project_root` via `git status --porcelain -z -- .`.
///
/// Returns `None` if `project_root` is not inside a Git worktree or `git` fails.
#[must_use]
pub fn git_dirty_paths_scoped(project_root: &Path) -> Option<(BTreeSet<String>, BTreeSet<String>)> {
    git_status(project_root).map(|(_, changed, deleted)| (changed, deleted))
}

fn git_status(project_root: &Path) -> Option<(String, BTreeSet<String>, BTreeSet<String>)> {
    let out = git_output(
        project_root,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "-z",
            "--untracked-files=all",
            "--",
            ".",
        ],
    )?;
    let prefix = if project_root.join(".git").exists() {
        String::new()
    } else {
        // Porcelain paths are root-relative. Keep any whitespace in a
        // subdirectory name and remove only rev-parse's line terminator.
        let prefix = git_output(project_root, &["rev-parse", "--show-prefix"])?;
        String::from_utf8(prefix.stdout)
            .ok()?
            .strip_suffix('\n')?
            .to_owned()
    };
    let mut changed = BTreeSet::new();
    let mut deleted = BTreeSet::new();
    // Porcelain v2 supplies HEAD with the paths in a single process. Split
    // only the fixed fields, leaving spaces and newlines in the name intact.
    let mut head = String::new();
    let mut entries = std::str::from_utf8(&out.stdout)
        .ok()?
        .split_terminator('\0');
    while let Some(entry) = entries.next() {
        if let Some(oid) = entry.strip_prefix("# branch.oid ") {
            head = oid.get(..12).unwrap_or_default().to_owned();
            continue;
        }
        if entry.is_empty() {
            continue;
        }
        let fields = match entry.as_bytes().first()? {
            b'#' | b'!' => continue,
            b'1' => 9,
            b'2' => 10,
            b'u' => 11,
            b'?' => 2,
            _ => return None,
        };
        let raw = entry.splitn(fields, ' ').nth(fields - 1)?;
        if fields == 10
            && let Some(old) = strip_git_prefix(entries.next()?, &prefix)
        {
            deleted.insert(old);
        }
        if let Some(path) = strip_git_prefix(raw, &prefix) {
            if fields > 2 && entry.get(2..4)?.contains('D') {
                deleted.insert(path);
            } else {
                changed.insert(path);
            }
        }
    }
    Some((head, changed, deleted))
}

fn strip_git_prefix(raw: &str, prefix: &str) -> Option<String> {
    let normalized = raw.replace('\\', "/");
    let stripped = if prefix.is_empty() {
        normalized.as_str()
    } else {
        normalized.strip_prefix(prefix)?
    };
    let clean = stripped.strip_prefix("./").unwrap_or(stripped);
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_owned())
    }
}

/// Discovers all indexable source files inside `project_root`.
///
/// Uses `git ls-files -z --cached --others --exclude-standard -- .` when available
/// (respecting `.gitignore` and subproject scope), falling back to a bounded
/// symlink-safe filesystem traversal.
pub fn discover_source_files(project_root: &Path) -> T3Result<BTreeMap<String, DiscoveredFile>> {
    Ok(census(project_root)?.files)
}

#[derive(Default)]
pub(crate) struct IgnoreRules {
    pub(crate) fingerprint: String,
    patterns: Vec<String>,
}

impl IgnoreRules {
    pub(crate) fn load(guard: &SafePathGuard) -> Self {
        const LIMIT: u64 = 64 * 1024;
        let ignored = |reason: &str| Self {
            fingerprint: reason.to_owned(),
            patterns: Vec::new(),
        };
        let file = match guard.open_regular_nofollow(Path::new(".rustgraphignore")) {
            Ok(file) => file,
            Err(t3_core::T3Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                return ignored("absent");
            }
            Err(_) => return ignored("rejected"),
        };
        let mut bytes = Vec::new();
        if file.take(LIMIT + 1).read_to_end(&mut bytes).is_err() {
            return ignored("rejected");
        }
        if bytes.len() as u64 > LIMIT {
            return ignored("oversize");
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return ignored("rejected");
        };
        let mut patterns = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('#') || line.contains("..") || line.contains('\0') {
                continue;
            }
            let normalized = line.replace('\\', "/");
            let pattern = normalized
                .trim_start_matches('/')
                .trim_start_matches("./")
                .trim_start_matches('/');
            if !pattern.is_empty() {
                patterns.push(pattern.to_owned());
            }
        }
        Self {
            fingerprint: t3_core::sha256_hex(&bytes),
            patterns,
        }
    }

    fn excludes(&self, path: &str) -> bool {
        self.patterns.iter().any(|pattern| {
            if pattern.ends_with('/') {
                return path.starts_with(pattern);
            }
            if !pattern.contains('/') {
                return segment_matches(pattern, path.rsplit('/').next().unwrap_or(path));
            }
            let mut parts = path.split('/');
            pattern
                .split('/')
                .all(|pat| parts.next().is_some_and(|part| segment_matches(pat, part)))
                && parts.next().is_none()
        })
    }
}

// Anchor both ends and consume intermediate literals once, in order.
fn segment_matches(pattern: &str, value: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else {
        return pattern == value;
    };
    let Some(mut remaining) = value.strip_prefix(prefix) else {
        return false;
    };
    let mut pieces = rest.split('*');
    let suffix = pieces.next_back().unwrap_or_default();
    let Some(middle) = remaining.strip_suffix(suffix) else {
        return false;
    };
    remaining = middle;
    for piece in pieces {
        let Some((_, tail)) = remaining.split_once(piece) else {
            return false;
        };
        remaining = tail;
    }
    true
}

#[derive(Default)]
pub(crate) struct Census {
    ignore: IgnoreRules,
    pub(crate) files: BTreeMap<String, DiscoveredFile>,
    pub(crate) truncated: bool,
    pub(crate) unreadable: std::collections::BTreeSet<String>,
}
impl Census {
    pub(crate) fn new(ignore: IgnoreRules) -> Self {
        Self {
            ignore,
            ..Self::default()
        }
    }
    pub(crate) fn inspect(&mut self, guard: &SafePathGuard, rel: &str) {
        if classify_source_path(rel).is_none() || self.ignore.excludes(rel) {
            return;
        }
        match guard.metadata_regular_nofollow(Path::new(rel)) {
            Ok(meta) => self.record(rel, &meta),
            Err(t3_core::T3Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            // A Git link or replacement directory can have a source suffix.
            Err(t3_core::T3Error::PathOutsideRoot { .. })
                if guard.verify_dir_nofollow(Path::new(rel)).is_ok() => {}
            Err(_) => {
                self.truncated = true;
                self.unreadable.insert(rel.into());
            }
        }
    }
    fn record(&mut self, rel: &str, meta: &fs::Metadata) {
        if let Some(item) = from_regular_metadata(rel, meta) {
            self.files.insert(rel.to_owned(), item);
        } else if meta.len() > MAX_SOURCE_FILE_BYTES && classify_source_path(rel).is_some() {
            self.unreadable.insert(rel.into());
        }
    }
}
pub(crate) fn census(project_root: &Path) -> T3Result<Census> {
    census_with_limit(project_root, MAX_INDEXED_FILES)
}
pub(crate) fn census_with_limit(project_root: &Path, limit: usize) -> T3Result<Census> {
    let guard = SafePathGuard::open_existing_dir_no_follow(project_root)?;
    Ok(scan(&guard, IgnoreRules::load(&guard), limit))
}

pub(crate) fn scan(guard: &SafePathGuard, ignore: IgnoreRules, limit: usize) -> Census {
    let mut out = Census::new(ignore);
    if let Some((paths, partial)) = git_ls_files_scoped(guard.anchor()) {
        out.truncated = partial;
        for rel in paths {
            out.inspect(guard, &rel);
            if out.files.len() > limit {
                break;
            }
        }
    } else {
        walk_dir_safe(guard, Path::new(""), 0, &mut out, limit);
    }
    if out.files.len() > limit {
        out.files.pop_last();
        out.truncated = true;
    }
    out
}

/// Validates a single relative path inside the guard.
#[must_use]
pub fn inspect_candidate(guard: &SafePathGuard, rel_path: &str) -> Option<DiscoveredFile> {
    let mut out = Census::new(IgnoreRules::load(guard));
    out.inspect(guard, rel_path);
    out.files.remove(rel_path)
}

fn from_regular_metadata(rel_path: &str, meta: &fs::Metadata) -> Option<DiscoveredFile> {
    let lang = classify_source_path(rel_path)?;
    let size_bytes = meta.len();
    if size_bytes == 0 || size_bytes > MAX_SOURCE_FILE_BYTES {
        return None;
    }
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(0));
    Some(DiscoveredFile {
        rel_path: rel_path.to_owned(),
        lang,
        size_bytes,
        mtime_ns,
    })
}

fn git_ls_files_scoped(project_root: &Path) -> Option<(Vec<String>, bool)> {
    let out = git_output(
        project_root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ],
    )?;
    Some(parse_git_paths(&out.stdout, !out.stderr.is_empty()))
}
fn parse_git_paths(bytes: &[u8], mut partial: bool) -> (Vec<String>, bool) {
    let mut paths = Vec::new();
    for raw in bytes.split(|&b| b == 0) {
        if raw.is_empty() {
            continue;
        }
        let Ok(path) = std::str::from_utf8(raw) else {
            partial = true;
            continue;
        };
        let s = path.replace('\\', "/");
        let clean = s.strip_prefix("./").unwrap_or(&s);
        if !clean.is_empty() && !is_ignored_rel_path(clean) {
            paths.push(clean.to_owned());
        }
    }
    paths.sort();
    paths.dedup();
    (paths, partial)
}

fn walk_dir_safe(
    guard: &SafePathGuard,
    rel_dir: &Path,
    depth: usize,
    out: &mut Census,
    limit: usize,
) {
    if depth > MAX_WALK_DEPTH || out.files.len() > limit {
        out.truncated = true;
        return;
    }
    let abs_dir = guard.anchor().join(rel_dir);
    let Ok(entries) = fs::read_dir(&abs_dir) else {
        out.truncated = true;
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .filter_map(|e| match e {
            Ok(e) => Some(e.path()),
            Err(_) => {
                out.truncated = true;
                None
            }
        })
        .collect();
    children.sort();
    for child in children {
        if out.files.len() > limit {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&child) else {
            out.truncated = true;
            continue;
        };
        let Some(name) = child_name(&child, out) else {
            continue;
        };
        let next_rel = rel_dir.join(name);
        if meta.file_type().is_dir() {
            if IGNORED_DIRS.contains(&name)
                || out.ignore.excludes(&format!("{}/", next_rel.display()))
            {
                continue;
            }
            walk_dir_safe(guard, &next_rel, depth + 1, out, limit);
        } else if meta.is_file() {
            let rel = next_rel.to_string_lossy().replace('\\', "/");
            if !out.ignore.excludes(&rel) {
                out.record(&rel, &meta);
            }
        }
    }
}

/// Workspace member identity for cross-crate evidence, independent of module depth.
#[must_use]
pub fn crate_bucket_for_path(rel_path: &str) -> String {
    let mut parts = rel_path
        .split('/')
        .filter(|p| !p.is_empty())
        .skip_while(|p| *p == ".");
    match (parts.next(), parts.next(), parts.next()) {
        (Some("rust"), Some("crates"), Some(name)) => format!("rust/crates/{name}"),
        (Some(group @ ("crates" | "packages" | "apps")), Some(name), _) => {
            format!("{group}/{name}")
        }
        (Some(member), Some("src" | "tests" | "benches" | "examples" | "build.rs"), _)
            if !matches!(
                member,
                "src" | "tests" | "benches" | "examples" | "rust" | "apps" | "packages" | "crates"
            ) =>
        {
            member.into()
        }
        _ => "root".into(),
    }
}

/// Computes the coarse architectural module bucket for a relative file path.
///
/// Examples:
/// - `rust/crates/t3-memory/src/vault/search.rs` -> `rust/crates/t3-memory`
/// - `hud-ui/src/wiki-viz/Graph.tsx` -> `hud-ui/src/wiki-viz`
/// - `src/embed-server.py` -> `src`
#[must_use]
pub fn module_bucket_for_path(rel_path: &str) -> String {
    let parts: Vec<&str> = rel_path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 1 {
        return "root".to_owned();
    }
    if parts.len() >= 3 && parts[0] == "rust" && parts[1] == "crates" {
        return format!("{}/{}/{}", parts[0], parts[1], parts[2]);
    }
    if parts.len() >= 3 && parts[0] == "crates" {
        return format!("{}/{}", parts[0], parts[1]);
    }
    if parts.len() >= 4 && (parts[1] == "src" || parts[0] == "packages" || parts[0] == "apps") {
        return format!("{}/{}/{}", parts[0], parts[1], parts[2]);
    }
    if parts.len() >= 3 && parts[0] == "src" {
        return format!("{}/{}", parts[0], parts[1]);
    }
    parts[0].to_owned()
}

pub(crate) fn has_git_marker(root: &Path) -> bool {
    root.ancestors().any(|p| p.join(".git").exists())
}

// Restrict the shortcut to ordinary repository roots. Subprojects and linked
// checkouts may inherit ignore rules outside the bound directory.
pub(crate) fn git_snapshot(
    root: &Path,
    ignore: &IgnoreRules,
) -> Option<(String, (String, BTreeSet<String>))> {
    let (head, mut paths, deleted) = git_status(root)?;
    paths.extend(deleted);
    // An empty fingerprint disables partial census without losing dirty paths.
    let fingerprint = exclude_stamp(root)
        .map(|stamp| format!("{stamp}:{}", ignore.fingerprint))
        .unwrap_or_default();
    Some((head, (fingerprint, paths)))
}

fn exclude_stamp(root: &Path) -> Option<String> {
    let git = root.join(".git");
    if !git.is_dir() {
        return None;
    }
    match std::fs::metadata(git.join("info/exclude")) {
        Ok(m) => Some(format!(
            "{}:{}",
            m.modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_nanos(),
            m.len()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some("absent".to_owned()),
        Err(_) => None,
    }
}

pub(crate) fn git_command() -> Command {
    let mut command = Command::new("git");
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_SUPER_PREFIX",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_TRACE",
        "GIT_TRACE_SETUP",
        "GIT_TRACE_PERFORMANCE",
        "GIT_TRACE_PACKET",
        "GIT_TRACE2",
        "GIT_TRACE2_EVENT",
        "GIT_TRACE2_PERF",
    ] {
        command.env_remove(variable);
    }
    command
}

fn child_name<'a>(path: &'a Path, out: &mut Census) -> Option<&'a str> {
    let name = path.file_name()?.to_str();
    out.truncated |= name.is_none();
    name
}
#[cfg(unix)]
#[test]
fn regression_non_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let bytes = b"\xff.rs";
    let mut out = Census::default();
    assert!(child_name(Path::new(std::ffi::OsStr::from_bytes(bytes)), &mut out).is_none());
    assert!(out.truncated);
    assert_eq!(
        parse_git_paths(b"good.rs\0\xff.rs\0", false),
        (vec!["good.rs".to_owned()], true)
    );
}
