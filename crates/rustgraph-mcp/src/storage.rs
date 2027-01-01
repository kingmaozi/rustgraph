use crate::Result;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};
use t3_core::{SafePathGuard, VerifiedProjectIdentity as Identity};
use t3_rustgraph::{
    RustGraph, census, context::ChangedRange, legacy_codegraph_dir_for, rustgraph_dir_for,
};

#[derive(PartialEq, Eq)]
pub struct Database {
    path: PathBuf,
    #[cfg(unix)]
    inode: (u64, u64),
    #[cfg(not(unix))]
    stamp: (u64, SystemTime),
}
pub fn probe(data: &Path, id: &Identity) -> Result<Option<Database>> {
    for dir in [rustgraph_dir_for, legacy_codegraph_dir_for] {
        let path = dir(data, id).join("graph.sqlite");
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => {
                return Ok(Some(Database {
                    path,
                    #[cfg(unix)]
                    inode: (m.dev(), m.ino()),
                    #[cfg(not(unix))]
                    stamp: (m.len(), m.modified()?),
                }));
            }
            Ok(_) => return Err("expected a regular graph database".into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(None)
}
pub fn readonly(data: &Path, id: &Identity) -> Result<(Option<RustGraph>, Option<Database>)> {
    let Some(db) = probe(data, id)? else {
        return Ok((None, None));
    };
    let graph = RustGraph::open_readonly_offline(data, id)?;
    if probe(data, id)?.as_ref() != Some(&db) {
        return Err("database replaced during open".into());
    }
    Ok((graph, Some(db)))
}

#[derive(Debug, PartialEq, Eq)]
struct FileStamp {
    mtime: SystemTime,
    len: u64,
    #[cfg(unix)]
    identity: (i64, i64, u64, u64),
}
type Stamp = Option<FileStamp>;
fn stamp(path: &Path) -> Stamp {
    let m = fs::symlink_metadata(path).ok()?;
    Some(FileStamp {
        mtime: m.modified().ok()?,
        len: m.len(),
        #[cfg(unix)]
        identity: (m.ctime(), m.ctime_nsec(), m.ino(), m.dev()),
    })
}
// Keep aligned with the private depth bound in t3_rustgraph::census.
const MAX_WALK_DEPTH: usize = 16;
pub(crate) const DEFAULT_STAT_LIMIT: usize = 2048;
const STATUS_THROTTLE_WINDOW: Duration = Duration::from_millis(1500);

#[derive(Debug, PartialEq, Eq)]
struct MetaEntry {
    path: PathBuf,
    state: Option<(SystemTime, u64)>,
}

struct CleanProbe {
    at: Instant,
    digest: String,
    fingerprint: Vec<MetaEntry>,
}

struct ProbeCache {
    last_clean: Option<CleanProbe>,
    count: usize,
}

pub struct WorkspaceStamp {
    paths: Vec<(PathBuf, Stamp)>,
    tree_paths: Vec<(PathBuf, Stamp)>,
    synced: SystemTime,
    status_digest: Option<String>,
    overflow: bool,
    throttle_enabled: bool,
    probe_cache: Mutex<ProbeCache>,
}

fn status(root: &Path) -> Option<Vec<u8>> {
    let out = crate::diff::bounded(
        crate::diff::git(root).args([
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "-z",
            "--untracked-files=all",
            "--",
            ".",
        ]),
        8 * 1024 * 1024,
    )
    .ok()?;
    out.status.success().then_some(out.stdout)
}

struct ResolvedGit {
    marker: PathBuf,
    gitdir: PathBuf,
    git_guard: SafePathGuard,
    commondir: PathBuf,
    is_linked: bool,
}

fn find_git_marker(root: &Path) -> Option<(PathBuf, PathBuf, fs::Metadata)> {
    let abs = std::path::absolute(root).ok()?;
    for ancestor in abs.ancestors() {
        let marker = ancestor.join(".git");
        if let Ok(meta) = fs::symlink_metadata(&marker) {
            return Some((ancestor.to_owned(), marker, meta));
        }
    }
    None
}

fn resolve_git_dirs(root: &Path) -> Option<ResolvedGit> {
    let (ancestor, _, meta) = find_git_marker(root)?;
    let ancestor_guard = SafePathGuard::open_existing_dir_no_follow(&ancestor).ok()?;
    let marker = ancestor_guard.anchor().join(".git");
    if meta.is_dir() {
        let git_guard = SafePathGuard::open_existing_dir_no_follow(&marker).ok()?;
        let gitdir = git_guard.anchor().to_owned();
        let commondir = gitdir.clone();
        Some(ResolvedGit {
            marker,
            gitdir,
            git_guard,
            commondir,
            is_linked: false,
        })
    } else if meta.is_file() {
        let bytes = ancestor_guard
            .read_regular_limited(Path::new(".git"), 8192)
            .ok()?;
        let dir = std::str::from_utf8(&bytes)
            .ok()?
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("gitdir:")?
            .trim_start_matches(' ');
        if dir.is_empty() || dir.contains(['\n', '\r', '\0']) {
            return None;
        }
        let git_guard =
            SafePathGuard::open_existing_dir_no_follow(&ancestor_guard.anchor().join(dir)).ok()?;
        let gitdir = git_guard.anchor().to_owned();
        let commondir = match git_guard.read_regular_limited(Path::new("commondir"), 8192) {
            Ok(cbytes) => {
                let rel = std::str::from_utf8(&cbytes)
                    .ok()?
                    .trim_end_matches(['\r', '\n']);
                if rel.is_empty() || rel.contains(['\n', '\r', '\0']) {
                    return None;
                }
                SafePathGuard::open_existing_dir_no_follow(&gitdir.join(rel))
                    .ok()?
                    .anchor()
                    .to_owned()
            }
            Err(t3_core::T3Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => gitdir.clone(),
            Err(_) => return None,
        };
        Some(ResolvedGit {
            marker,
            gitdir,
            git_guard,
            commondir,
            is_linked: true,
        })
    } else {
        None
    }
}

fn parse_head_ref(bytes: &[u8]) -> Option<&str> {
    let line = std::str::from_utf8(bytes)
        .ok()?
        .trim_end_matches(['\r', '\n']);
    let target = line.strip_prefix("ref:")?.trim_start_matches([' ', '\t']);
    if !target.starts_with("refs/")
        || target.contains("..")
        || target.contains('\\')
        || target.chars().any(char::is_control)
    {
        return None;
    }
    Path::new(target)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then_some(target)
}

fn push_unique(out: &mut Vec<PathBuf>, path: PathBuf) {
    if !out.contains(&path) {
        out.push(path);
    }
}

fn git_meta_paths(git: &ResolvedGit) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(11);
    push_unique(&mut out, git.marker.clone());
    push_unique(&mut out, git.gitdir.join("HEAD"));
    push_unique(&mut out, git.gitdir.join("index"));
    if git.is_linked {
        let commondir = git.gitdir.join("commondir");
        if fs::symlink_metadata(&commondir).is_ok() {
            push_unique(&mut out, commondir);
        }
    }
    push_unique(&mut out, git.commondir.join("HEAD"));
    push_unique(&mut out, git.commondir.join("index"));
    let packed = git.commondir.join("packed-refs");
    if fs::symlink_metadata(&packed).is_ok() {
        push_unique(&mut out, packed);
    }
    for base in [&git.gitdir, &git.commondir] {
        let exclude = base.join("info/exclude");
        if fs::symlink_metadata(&exclude).is_ok() {
            push_unique(&mut out, exclude);
        }
    }
    if let Ok(head) = git.git_guard.read_regular_limited(Path::new("HEAD"), 8192)
        && let Some(target) = parse_head_ref(&head)
    {
        push_unique(&mut out, git.commondir.join(target));
        push_unique(&mut out, git.gitdir.join(target));
    }
    out
}

fn meta_fingerprint(paths: Vec<PathBuf>) -> Option<Vec<MetaEntry>> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let state = match fs::symlink_metadata(&path) {
            Ok(m) => Some((m.modified().ok()?, m.len())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return None,
        };
        out.push(MetaEntry { path, state });
    }
    Some(out)
}

fn current_meta_fingerprint(root: &Path) -> Option<Vec<MetaEntry>> {
    let git = resolve_git_dirs(root)?;
    meta_fingerprint(git_meta_paths(&git))
}

impl WorkspaceStamp {
    #[cfg(test)]
    pub(crate) fn watch_count(&self) -> usize {
        self.paths.len() + self.tree_paths.len()
    }
    fn watch(&mut self, path: PathBuf) {
        let value = stamp(&path);
        self.paths.push((path, value));
    }
    fn watch_unique(&mut self, path: PathBuf) {
        if !self.paths.iter().any(|(p, _)| p == &path) {
            self.watch(path);
        }
    }
    fn watch_tree(&mut self, path: PathBuf) {
        let value = stamp(&path);
        self.tree_paths.push((path, value));
    }
    fn metadata(&mut self, root: &Path) -> (Option<Vec<MetaEntry>>, bool) {
        let (fp, has_git) = if let Some(git) = resolve_git_dirs(root) {
            let meta_paths = git_meta_paths(&git);
            for path in &meta_paths {
                self.watch_unique(path.clone());
            }
            (meta_fingerprint(meta_paths), true)
        } else if let Some((_, marker, _)) = find_git_marker(root) {
            self.watch_unique(marker);
            (None, true)
        } else {
            self.watch_unique(root.join(".git"));
            (None, false)
        };
        for name in [".gitignore", ".rustgraphignore"] {
            let path = root.join(name);
            if fs::symlink_metadata(&path).is_ok() {
                self.watch_unique(path);
            }
        }
        (fp, has_git)
    }
    pub fn capture_around(
        root: &Path,
        limit: usize,
        sync: impl FnOnce() -> Result<bool>,
    ) -> Result<Option<Self>> {
        let pre = Self::capture_with_limit(root, limit)?;
        if !sync()? || pre.overflow {
            return Ok(None);
        }
        let post = Self::capture_with_limit(root, limit)?;
        Ok(pre.matches(&post).then_some(pre))
    }
    fn matches(&self, post: &Self) -> bool {
        !self.overflow
            && !post.overflow
            && self.paths == post.paths
            && self.tree_paths == post.tree_paths
            && self.status_digest == post.status_digest
    }
    #[cfg(test)]
    pub fn capture(root: &Path) -> Result<Self> {
        Self::capture_with_limit(root, DEFAULT_STAT_LIMIT)
    }
    pub(crate) fn capture_with_limit(root: &Path, limit: usize) -> Result<Self> {
        let mut result = Self {
            paths: vec![],
            tree_paths: vec![],
            synced: SystemTime::now(),
            status_digest: None,
            overflow: false,
            throttle_enabled: false,
            probe_cache: Mutex::new(ProbeCache {
                last_clean: None,
                count: 0,
            }),
        };
        let (initial_fp, has_git) = result.metadata(root);
        let metadata_len = result.paths.len();
        let tree_budget = limit.saturating_mul(4).min(census::MAX_INDEXED_FILES);
        let mut dirs = vec![(root.to_owned(), 0)];
        let mut walked_dirs = Vec::new();
        let mut ignore_files = Vec::new();
        let mut sources = Vec::new();
        let mut others = Vec::new();
        let mut walk_overflow = false;
        let mut budget_exceeded = tree_budget == 0;
        while let Some((dir, depth)) = dirs.pop() {
            let entries = fs::read_dir(&dir);
            walked_dirs.push(dir);
            let Ok(entries) = entries else {
                walk_overflow = true;
                continue;
            };
            for entry in entries {
                let Ok((path, ty)) = entry.and_then(|e| Ok((e.path(), e.file_type()?))) else {
                    walk_overflow = true;
                    continue;
                };
                let rel = path.strip_prefix(root)?.to_string_lossy();
                if ty.is_dir() && !census::is_ignored_rel_path(&rel) {
                    if depth < MAX_WALK_DEPTH {
                        dirs.push((path, depth + 1));
                    } else {
                        walk_overflow = true;
                    }
                } else if ty.is_file() {
                    if matches!(
                        path.file_name().and_then(|s| s.to_str()),
                        Some(".gitignore" | ".rustgraphignore")
                    ) {
                        if depth > 0 {
                            ignore_files.push(path);
                        }
                    } else if census::classify_source_path(&rel).is_some() {
                        if sources.len() <= census::MAX_INDEXED_FILES {
                            sources.push(path);
                        }
                    } else if has_git && !budget_exceeded && !census::is_ignored_rel_path(&rel) {
                        others.push(path);
                    }
                } else if has_git
                    && !budget_exceeded
                    && ty.is_symlink()
                    && !census::is_ignored_rel_path(&rel)
                {
                    others.push(path);
                }
                let tree_count = walked_dirs
                    .len()
                    .saturating_add(dirs.len())
                    .saturating_add(ignore_files.len())
                    .saturating_add(sources.len())
                    .saturating_add(others.len());
                if tree_count > tree_budget {
                    budget_exceeded = true;
                }
                if has_git && sources.len() > limit && budget_exceeded {
                    break;
                }
            }
            if has_git && sources.len() > limit && budget_exceeded {
                break;
            }
        }
        if sources.len() > limit {
            if let Some(bytes) = status(root) {
                result.paths.truncate(metadata_len);
                let digest = t3_core::sha256_hex(&bytes);
                let status_ok = result.watch_status(root, metadata_len, &bytes).is_some();
                result.overflow = !status_ok;
                let last_clean = if status_ok
                    && !budget_exceeded
                    && !walk_overflow
                    && let Some(fp) = initial_fp
                {
                    for path in walked_dirs
                        .into_iter()
                        .chain(ignore_files)
                        .chain(sources)
                        .chain(others)
                    {
                        result.watch_tree(path);
                    }
                    result.throttle_enabled = true;
                    Some(CleanProbe {
                        at: Instant::now(),
                        digest: digest.clone(),
                        fingerprint: fp,
                    })
                } else {
                    None
                };
                result.status_digest = Some(digest);
                result.probe_cache = Mutex::new(ProbeCache {
                    last_clean,
                    count: 1,
                });
                return Ok(result);
            } else if has_git {
                result.overflow = true;
                result.probe_cache = Mutex::new(ProbeCache {
                    last_clean: None,
                    count: 1,
                });
                return Ok(result);
            }
        }
        result.overflow = walk_overflow || sources.len() > census::MAX_INDEXED_FILES;
        for path in walked_dirs.into_iter().chain(ignore_files) {
            result.watch(path);
        }
        for path in sources.into_iter().take(census::MAX_INDEXED_FILES) {
            result.watch(path);
        }
        Ok(result)
    }
    // Porcelain v2 reports repository-relative names, even for a scoped pathspec.
    fn watch_status(&mut self, root: &Path, metadata_len: usize, bytes: &[u8]) -> Option<()> {
        let prefix = if root.join(".git").exists() {
            String::new()
        } else {
            let out = crate::diff::bounded(
                crate::diff::git(root).args(["rev-parse", "--show-prefix"]),
                65536,
            )
            .ok()?;
            if !out.status.success() {
                return None;
            }
            String::from_utf8(out.stdout)
                .ok()?
                .trim_end_matches('\n')
                .to_owned()
        };
        let mut records = std::str::from_utf8(bytes).ok()?.split_terminator('\0');
        let mut count = 0;
        while let Some(record) = records.next() {
            let fields = match record.as_bytes().first()? {
                b'#' | b'!' => continue,
                b'1' => 9,
                b'2' => {
                    records.next()?;
                    10
                } // original path follows in a separate record
                b'u' => 11,
                b'?' => 2,
                _ => return None,
            };
            let rel = record
                .splitn(fields, ' ')
                .nth(fields - 1)?
                .strip_prefix(&prefix)?;
            count += 1;
            if count > census::MAX_INDEXED_FILES
                || rel.is_empty()
                || !Path::new(rel)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
            {
                return None;
            }
            let path = root.join(rel);
            if !self.paths[..metadata_len].iter().any(|(p, _)| p == &path) {
                self.watch(path);
            }
        }
        Some(())
    }
    pub fn dirty(&self, root: &Path, changes: &[ChangedRange]) -> bool {
        let paths_dirty = self.overflow
            || self.paths.iter().any(|(p, s)| stamp(p) != *s)
            || self.tree_paths.iter().any(|(p, s)| stamp(p) != *s)
            || changes.iter().any(|c| {
                if census::is_ignored_rel_path(&c.rel_path) {
                    return false;
                }
                let path = root.join(&c.rel_path);
                stamp(&path).is_none_or(|s| match self.synced.duration_since(s.mtime) {
                    Ok(age) => age < Duration::from_secs(2),
                    Err(_) => {
                        self.status_digest.is_none()
                            && !self
                                .paths
                                .iter()
                                .chain(&self.tree_paths)
                                .any(|(p, old)| p == &path && old.as_ref() == Some(&s))
                    }
                })
            });
        let Some(baseline) = self.status_digest.as_deref() else {
            return paths_dirty;
        };
        let Ok(mut cache) = self.probe_cache.lock() else {
            return true;
        };
        let current_fp = self
            .throttle_enabled
            .then(|| current_meta_fingerprint(root))
            .flatten();
        if self.throttle_enabled
            && let (Some(clean), Some(fp)) = (&cache.last_clean, &current_fp)
            && clean.digest == baseline
            && Instant::now()
                .checked_duration_since(clean.at)
                .is_some_and(|elapsed| elapsed < STATUS_THROTTLE_WINDOW)
            && clean.fingerprint == *fp
        {
            return paths_dirty;
        }
        cache.count = cache.count.saturating_add(1);
        let Some(bytes) = status(root) else {
            cache.last_clean = None;
            return true;
        };
        let fresh = t3_core::sha256_hex(&bytes);
        if fresh != baseline
            || cache
                .last_clean
                .as_ref()
                .is_some_and(|clean| fresh != clean.digest)
        {
            cache.last_clean = None;
            return true;
        }
        if self.throttle_enabled
            && let Some(fp) = current_fp
        {
            cache.last_clean = Some(CleanProbe {
                at: Instant::now(),
                digest: fresh,
                fingerprint: fp,
            });
        }
        paths_dirty
    }
}

#[test]
fn r22_future_stamp() -> Result<()> {
    let root = std::env::temp_dir().join(format!("rg22stamp-{}", std::process::id()));
    fs::create_dir_all(&root)?;
    let path = root.join("file.rs");
    let future = SystemTime::now() + Duration::from_secs(3600);
    let write = |bytes: &str| -> io::Result<()> {
        fs::write(&path, bytes)?;
        fs::File::open(&path)?.set_modified(future)
    };
    write("fn a(){}")?;
    let pre = WorkspaceStamp::capture(&root)?;
    let changes = [ChangedRange {
        rel_path: "file.rs".into(),
        kind: t3_rustgraph::context::DiffChangeKind::Modified,
        old_line_start: 1,
        old_line_end: 1,
        new_line_start: 1,
        new_line_end: 1,
    }];
    let dirty = pre.dirty(&root, &changes);
    fs::rename(&path, root.join("old"))?;
    write("fn b(){}")?;
    let post = WorkspaceStamp::capture(&root)?;
    fs::remove_dir_all(root)?;
    assert!(!pre.matches(&post));
    assert!(!dirty);
    #[cfg(unix)]
    assert_ne!(pre.paths.last(), post.paths.last());
    Ok(())
}

#[test]
fn r22_concurrent_edit_never_published() -> Result<()> {
    let root = std::env::temp_dir().join(format!("rg22sync-{}", std::process::id()));
    fs::create_dir_all(&root)?;
    let file = root.join("edit.rs");
    fs::write(&file, "fn old(){}")?;
    let raced = WorkspaceStamp::capture_around(&root, 10, || {
        fs::write(&file, "fn changed(){}")?;
        Ok(true)
    })?;
    let busy = WorkspaceStamp::capture_around(&root, 10, || Ok(false))?;
    let stable = WorkspaceStamp::capture_around(&root, 10, || Ok(true))?;
    fs::remove_dir_all(root)?;
    assert!(raced.is_none() && busy.is_none() && stable.is_some());
    Ok(())
}

impl WorkspaceStamp {
    #[cfg(test)]
    pub(crate) fn status_probe_count(&self) -> usize {
        self.probe_cache.lock().map_or(0, |c| c.count)
    }
}

#[cfg(test)]
fn r28_git(root: &Path, args: &[&str]) -> Result<()> {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-C",
        ])
        .arg(root)
        .args(args)
        .output()?;
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

#[cfg(test)]
fn r28_repo(tag: &str, files: &[(&str, &str)]) -> Result<PathBuf> {
    let root = std::env::temp_dir().join(format!("rg28{tag}-{}", std::process::id()));
    fs::create_dir_all(&root)?;
    for (name, body) in files {
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, body)?;
    }
    r28_git(&root, &["init", "-q"])?;
    r28_git(&root, &["add", "."])?;
    r28_git(&root, &["commit", "-qm", "init"])?;
    Ok(root)
}

#[test]
fn r28_window_reuses_clean_probe_but_detects_plain_edits() -> Result<()> {
    let root = r28_repo(
        "win",
        &[
            ("a.rs", "pub fn a0() {}"),
            ("b.rs", "pub fn b0() {}"),
            ("c.rs", "pub fn c0() {}"),
            ("d.rs", "pub fn d0() {}"),
            ("e.rs", "pub fn e0() {}"),
            ("f.rs", "pub fn f0() {}"),
            ("notes.txt", "notes0"),
        ],
    )?;
    let result = (|| -> Result<()> {
        let stamp = WorkspaceStamp::capture_with_limit(&root, 2)?;
        assert!(
            stamp.status_digest.is_some(),
            "overflow capture must probe git status"
        );
        assert_eq!(stamp.status_probe_count(), 1, "capture probes exactly once");
        for _ in 0..3 {
            assert!(!stamp.dirty(&root, &[]), "clean stamp must stay clean");
        }
        assert_eq!(
            stamp.status_probe_count(),
            1,
            "window must reuse the clean probe"
        );
        // Ordinary unstaged edit of a tracked, originally-clean source file.
        fs::write(root.join("f.rs"), "pub fn f1_changed() {}")?;
        assert!(
            stamp.dirty(&root, &[]),
            "plain edit must be dirty inside the window"
        );
        // Edit of a tracked, originally-clean non-source file.
        let stamp = WorkspaceStamp::capture_with_limit(&root, 2)?;
        assert!(!stamp.dirty(&root, &[]));
        fs::write(root.join("notes.txt"), "notes1_changed")?;
        assert!(
            stamp.dirty(&root, &[]),
            "non-source tracked edit must be dirty"
        );
        // New file and deletion of a tracked clean file.
        let stamp = WorkspaceStamp::capture_with_limit(&root, 2)?;
        fs::write(root.join("new.rs"), "pub fn added() {}")?;
        assert!(stamp.dirty(&root, &[]), "new file must be dirty");
        let stamp = WorkspaceStamp::capture_with_limit(&root, 2)?;
        fs::remove_file(root.join("e.rs"))?;
        assert!(
            stamp.dirty(&root, &[]),
            "deleted tracked file must be dirty"
        );
        Ok(())
    })();
    fs::remove_dir_all(&root)?;
    result
}

#[test]
fn r28_index_change_and_window_expiry_reprobe() -> Result<()> {
    let root = r28_repo(
        "exp",
        &[
            ("a.rs", "pub fn a0() {}"),
            ("b.rs", "pub fn b0() {}"),
            ("c.rs", "pub fn c0() {}"),
        ],
    )?;
    let result = (|| -> Result<()> {
        let stamp = WorkspaceStamp::capture_with_limit(&root, 1)?;
        assert!(!stamp.dirty(&root, &[]));
        assert_eq!(stamp.status_probe_count(), 1);
        let index = root.join(".git/index");
        fs::File::open(&index)?.set_modified(SystemTime::now() + Duration::from_secs(3600))?;
        assert!(
            stamp.dirty(&root, &[]),
            "index change must not be clean-reused"
        );
        assert!(stamp.status_probe_count() > 1, "index change must re-probe");
        let stamp = WorkspaceStamp::capture_with_limit(&root, 1)?;
        assert!(!stamp.dirty(&root, &[]));
        let after_capture = stamp.status_probe_count();
        std::thread::sleep(Duration::from_millis(1600));
        assert!(
            !stamp.dirty(&root, &[]),
            "expired window re-probes and stays clean"
        );
        assert_eq!(
            stamp.status_probe_count(),
            after_capture + 1,
            "expiry must re-probe once"
        );
        assert!(!stamp.dirty(&root, &[]));
        assert_eq!(
            stamp.status_probe_count(),
            after_capture + 1,
            "fresh clean probe reopens the window"
        );
        Ok(())
    })();
    fs::remove_dir_all(&root)?;
    result
}

#[test]
fn r28_linked_worktree_commit_and_edit_detected() -> Result<()> {
    let main = r28_repo(
        "linkmain",
        &[
            ("a.rs", "pub fn a0() {}"),
            ("b.rs", "pub fn b0() {}"),
            ("c.rs", "pub fn c0() {}"),
        ],
    )?;
    let linked = main
        .parent()
        .ok_or("parent")?
        .join(format!("rg28linked-{}", std::process::id()));
    let result = (|| -> Result<()> {
        r28_git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                linked.to_str().ok_or("utf8")?,
                "HEAD",
            ],
        )?;
        let stamp = WorkspaceStamp::capture_with_limit(&linked, 1)?;
        assert!(
            stamp.status_digest.is_some(),
            "linked overflow capture must probe"
        );
        assert_eq!(stamp.status_probe_count(), 1);
        assert!(!stamp.dirty(&linked, &[]));
        assert_eq!(
            stamp.status_probe_count(),
            1,
            "linked clean probe must be reused in window"
        );
        fs::write(linked.join("c.rs"), "pub fn c1_changed() {}")?;
        assert!(
            stamp.dirty(&linked, &[]),
            "linked plain edit must be dirty in window"
        );
        let stamp = WorkspaceStamp::capture_with_limit(&linked, 1)?;
        assert!(!stamp.dirty(&linked, &[]));
        r28_git(&linked, &["add", "."])?;
        r28_git(&linked, &["commit", "-qm", "next"])?;
        assert!(
            stamp.dirty(&linked, &[]),
            "linked commit (HEAD/ref/index) must be dirty"
        );
        assert!(
            stamp.status_probe_count() > 1,
            "linked HEAD/ref/index change must re-probe"
        );
        Ok(())
    })();
    let _ = fs::remove_dir_all(&linked);
    let _ = fs::remove_dir_all(&main);
    result
}

#[test]
fn r28_branch_ref_ancestor_and_matches_semantics() -> Result<()> {
    let main = r28_repo(
        "edge",
        &[
            ("sub/a.rs", "pub fn a0() {}"),
            ("sub/b.rs", "pub fn b0() {}"),
            ("sub/c.rs", "pub fn c0() {}"),
        ],
    )?;
    let linked = main
        .parent()
        .ok_or("parent")?
        .join(format!("rg28edgelink-{}", std::process::id()));
    let result = (|| -> Result<()> {
        let sub = main.join("sub");
        let pre = WorkspaceStamp::capture_with_limit(&sub, 2)?;
        let post = WorkspaceStamp::capture_with_limit(&sub, 2)?;
        assert!(!pre.dirty(&sub, &[]));
        assert_eq!(pre.status_probe_count(), 1);
        assert!(pre.matches(&post), "cache read must not affect matches()");

        r28_git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat",
                linked.to_str().ok_or("utf8")?,
            ],
        )?;
        r28_git(&main, &["pack-refs", "--all"])?;
        let stamp = WorkspaceStamp::capture_with_limit(&linked, 2)?;
        assert!(!stamp.dirty(&linked, &[]));
        assert_eq!(stamp.status_probe_count(), 1);
        r28_git(&linked, &["commit", "--allow-empty", "-qm", "empty"])?;
        assert!(stamp.dirty(&linked, &[]));
        assert!(stamp.status_probe_count() > 1);
        Ok(())
    })();
    let _ = fs::remove_dir_all(&linked);
    let _ = fs::remove_dir_all(&main);
    result
}

#[test]
fn r28_budget_overflow_disables_tree_watch_and_always_probes() -> Result<()> {
    let root = r28_repo(
        "fallback",
        &[
            ("f0.rs", "pub fn f0() {}"),
            ("f1.rs", "pub fn f1() {}"),
            ("f2.rs", "pub fn f2() {}"),
            ("f3.rs", "pub fn f3() {}"),
            ("f4.rs", "pub fn f4() {}"),
            ("f5.rs", "pub fn f5() {}"),
            ("f6.rs", "pub fn f6() {}"),
            ("f7.rs", "pub fn f7() {}"),
            ("f8.rs", "pub fn f8() {}"),
            ("f9.rs", "pub fn f9() {}"),
        ],
    )?;
    let result = (|| -> Result<()> {
        let stamp = WorkspaceStamp::capture_with_limit(&root, 1)?;
        assert!(stamp.status_digest.is_some());
        assert!(
            stamp.tree_paths.is_empty(),
            "tree watching must be disabled above tree_budget"
        );
        assert_eq!(stamp.watch_count(), stamp.paths.len());
        assert!(
            stamp.watch_count() <= 6,
            "watch_count must equal metadata + dirty paths only"
        );
        assert_eq!(stamp.status_probe_count(), 1);
        assert!(!stamp.dirty(&root, &[]));
        assert_eq!(
            stamp.status_probe_count(),
            2,
            "fallback must probe on every dirty() call"
        );
        assert!(!stamp.dirty(&root, &[]));
        assert_eq!(stamp.status_probe_count(), 3);
        fs::write(root.join("f9.rs"), "pub fn f9_changed() {}")?;
        assert!(
            stamp.dirty(&root, &[]),
            "plain edit must be detected immediately by probe"
        );
        assert_eq!(stamp.status_probe_count(), 4);
        Ok(())
    })();
    fs::remove_dir_all(&root)?;
    result
}
