use crate::Result;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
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
pub struct WorkspaceStamp {
    paths: Vec<(PathBuf, Stamp)>,
    synced: SystemTime,
    status_digest: Option<String>,
    overflow: bool,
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

fn linked_git_dir(root: &Path) -> Option<PathBuf> {
    let bytes = SafePathGuard::open_existing_dir_no_follow(root)
        .ok()?
        .read_regular_limited(Path::new(".git"), 8192)
        .ok()?;
    let dir = std::str::from_utf8(&bytes)
        .ok()?
        .trim_end()
        .strip_prefix("gitdir: ")?;
    if dir.is_empty() || dir.contains(['\n', '\r', '\0']) {
        return None;
    }
    Some(
        SafePathGuard::open_existing_dir_no_follow(&root.join(dir))
            .ok()?
            .anchor()
            .to_owned(),
    )
}

impl WorkspaceStamp {
    #[cfg(test)]
    pub(crate) fn watch_count(&self) -> usize {
        self.paths.len()
    }
    fn watch(&mut self, path: PathBuf) {
        let value = stamp(&path);
        self.paths.push((path, value));
    }
    fn metadata(&mut self, root: &Path) {
        for name in [".git", ".gitignore", ".rustgraphignore"] {
            self.watch(root.join(name));
        }
        let git = root.join(".git");
        if let Ok(m) = git.symlink_metadata() {
            if m.is_dir() {
                for name in ["HEAD", "index", "info/exclude"] {
                    self.watch(git.join(name));
                }
            } else if m.is_file()
                && let Some(dir) = linked_git_dir(root)
            {
                self.watch(dir.join("HEAD"));
                self.watch(dir.join("index"));
            }
        }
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
            && self.status_digest == post.status_digest
    }
    #[cfg(test)]
    pub fn capture(root: &Path) -> Result<Self> {
        Self::capture_with_limit(root, DEFAULT_STAT_LIMIT)
    }
    pub(crate) fn capture_with_limit(root: &Path, limit: usize) -> Result<Self> {
        let mut result = Self {
            paths: vec![],
            synced: SystemTime::now(),
            status_digest: None,
            overflow: false,
        };
        result.metadata(root);
        let metadata_len = result.paths.len();
        let mut dirs = vec![(root.to_owned(), 0)];
        let mut sources = Vec::new();
        while let Some((dir, depth)) = dirs.pop() {
            result.watch(dir.clone());
            let Ok(entries) = fs::read_dir(&dir) else {
                result.overflow = true;
                continue;
            };
            for entry in entries {
                let Ok((path, ty)) = entry.and_then(|e| Ok((e.path(), e.file_type()?))) else {
                    result.overflow = true;
                    continue;
                };
                let rel = path.strip_prefix(root)?.to_string_lossy();
                if ty.is_dir() && !census::is_ignored_rel_path(&rel) {
                    if depth < MAX_WALK_DEPTH {
                        dirs.push((path, depth + 1));
                    } else {
                        result.overflow = true;
                    }
                } else if ty.is_file() {
                    if matches!(
                        path.file_name().and_then(|s| s.to_str()),
                        Some(".gitignore" | ".rustgraphignore")
                    ) {
                        if depth > 0 {
                            result.watch(path);
                        }
                    } else if census::classify_source_path(&rel).is_some()
                        && sources.len() <= census::MAX_INDEXED_FILES
                    {
                        sources.push(path);
                        // The first file beyond the limit triggers the only Git probe.
                        if sources.len() == limit.saturating_add(1)
                            && let Some(bytes) = status(root)
                        {
                            result.paths.truncate(metadata_len);
                            result.overflow = false;
                            result.status_digest = Some(t3_core::sha256_hex(&bytes));
                            if result.watch_status(root, &bytes).is_none() {
                                result.overflow = true;
                            }
                            return Ok(result);
                        }
                    }
                }
            }
        }
        result.overflow |= sources.len() > census::MAX_INDEXED_FILES;
        for path in sources.into_iter().take(census::MAX_INDEXED_FILES) {
            result.watch(path);
        }
        Ok(result)
    }
    // Porcelain v2 reports repository-relative names, even for a scoped pathspec.
    fn watch_status(&mut self, root: &Path, bytes: &[u8]) -> Option<()> {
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
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return None;
            }
            self.watch(root.join(rel));
        }
        Some(())
    }
    pub fn dirty(&self, root: &Path, changes: &[ChangedRange]) -> bool {
        self.overflow
            || self.paths.iter().any(|(p, s)| stamp(p) != *s)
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
                                .any(|(p, old)| p == &path && old.as_ref() == Some(&s))
                    }
                })
            })
            || self.status_digest.as_ref().is_some_and(|digest| {
                status(root).is_none_or(|bytes| t3_core::sha256_hex(&bytes) != *digest)
            })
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
