use crate::{SafePathGuard, T3Error, T3Result, sha256_hex};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeContext {
    pub is_linked_worktree: bool,
    pub worktree_id: String,
}
#[derive(Debug, Clone)]
pub struct VerifiedProjectIdentity {
    requested_path: PathBuf,
    root: SafePathGuard,
    project: SafePathGuard,
    slug: String,
    scope: String,
    worktree: WorktreeContext,
}
fn hash(p: &Path) -> String {
    sha256_hex(p.as_os_str().as_encoded_bytes())
}
fn invalid() -> T3Error {
    T3Error::InvalidProjectScope("invalid Git worktree metadata".into())
}
fn read_marker(guard: &SafePathGuard, name: &str) -> T3Result<String> {
    let bytes = guard.read_regular_limited(Path::new(name), 65536)?;
    let s = std::str::from_utf8(&bytes)
        .map_err(|_| invalid())?
        .trim_end_matches(['\r', '\n']);
    if s.is_empty() {
        return Err(invalid());
    }
    Ok(s.into())
}
fn parse(top: &SafePathGuard) -> T3Result<(PathBuf, PathBuf)> {
    let text = read_marker(top, ".git")?;
    let Some(name) = text.strip_prefix("gitdir: ") else {
        return fallback(top.anchor());
    };
    let dir = SafePathGuard::open_existing_dir_no_follow(&top.anchor().join(name))?;
    let common = match read_marker(&dir, "commondir") {
        Ok(s) => dir.anchor().join(s),
        Err(T3Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => dir.anchor().to_owned(),
        Err(e) => return Err(e),
    };
    Ok((dir.anchor().to_owned(), common))
}
fn fallback(root: &Path) -> T3Result<(PathBuf, PathBuf)> {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.as_encoded_bytes().starts_with(b"GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .arg("-C")
        .arg(root)
        .args([
            "rev-parse",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ])
        .output()?;
    if !out.status.success() {
        return Err(invalid());
    }
    let s = std::str::from_utf8(&out.stdout).map_err(|_| invalid())?;
    let mut lines = s.lines();
    let mut next = || lines.next().map(|s| root.join(s)).ok_or_else(invalid);
    let (dir, common, top) = (next()?, next()?, next()?);
    if top != root {
        return Err(invalid());
    }
    Ok((dir, common))
}
fn validate_link(root: &Path, top: &Path) -> T3Result<Option<SafePathGuard>> {
    let checkout = SafePathGuard::open_existing_dir_no_follow(top)?;
    let marker = checkout.open_regular_nofollow(".git")?;
    let (dir, common) = parse(&checkout)?;
    let dir = SafePathGuard::open_existing_dir_no_follow(&dir)?;
    let common = SafePathGuard::open_existing_dir_no_follow(&common)?;
    if dir.anchor() == common.anchor() {
        return Ok(None);
    }
    if dir.anchor().file_name().is_none()
        || dir.anchor().parent() != Some(common.anchor().join("worktrees").as_path())
    {
        return Err(invalid());
    }
    let back = dir.anchor().join(read_marker(&dir, "gitdir")?);
    let parent = SafePathGuard::open_existing_dir_no_follow(back.parent().ok_or_else(invalid)?)?;
    if parent.anchor() != top
        || back.file_name() != Some(std::ffi::OsStr::new(".git"))
        || back.canonicalize()? != top.join(".git")
    {
        return Err(invalid());
    }
    let reverse = parent.open_regular_nofollow(".git")?;
    if !crate::guard::same(&marker.metadata()?, &reverse.metadata()?) {
        return Err(invalid());
    }
    let main = if common.anchor().file_name().is_some_and(|s| s == ".git") {
        common.anchor().parent().ok_or_else(invalid)?
    } else {
        common.anchor()
    };
    let main = SafePathGuard::open_existing_dir_no_follow(main)?;
    let rel = root.strip_prefix(top).map_err(|_| invalid())?;
    if rel.as_os_str().is_empty() {
        return Ok(Some(main));
    }
    match SafePathGuard::open_existing_dir_no_follow(&main.anchor().join(rel)) {
        Ok(g) => Ok(Some(g)),
        Err(T3Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn linked(root: &Path) -> T3Result<Option<SafePathGuard>> {
    for top in root.ancestors() {
        match fs::symlink_metadata(top.join(".git")) {
            Ok(m) if m.is_dir() => break,
            Ok(m) if m.is_file() => return validate_link(root, top).map_err(|_| invalid()),
            Ok(_) => return Err(invalid()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(None)
}
impl VerifiedProjectIdentity {
    pub fn bind(path: impl AsRef<Path>) -> T3Result<Self> {
        let requested_path = std::path::absolute(path)?;
        let root = SafePathGuard::open_existing_dir_no_follow(&requested_path)?;
        let base = linked(root.anchor())?;
        let worktree = WorktreeContext {
            is_linked_worktree: base.is_some(),
            worktree_id: if base.is_some() {
                format!("~{}", hash(root.anchor()))
            } else {
                String::new()
            },
        };
        let project = base.unwrap_or_else(|| root.clone());
        let slug: String = project
            .anchor()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .take(48)
            .collect();
        let slug = match slug.trim_matches('-') {
            "" => "project",
            s => s,
        }
        .to_owned();
        Ok(Self {
            requested_path,
            root,
            slug,
            scope: hash(project.anchor()),
            project,
            worktree,
        })
    }
    pub fn verify_unchanged(&self) -> T3Result<()> {
        self.root.verify()?;
        // The base project guard is a clone of root outside linked worktrees.
        if self.worktree.is_linked_worktree {
            self.project.verify()?;
        }
        if self.requested_path != self.canonical_root()
            && self.requested_path.canonicalize()? != self.canonical_root()
        {
            return Err(invalid());
        }
        Ok(())
    }
    pub fn canonical_root(&self) -> &Path {
        self.root.anchor()
    }
    pub fn canonical_project_path(&self) -> &Path {
        self.project.anchor()
    }
    pub fn canonical_slug(&self) -> &str {
        &self.slug
    }
    pub fn scope_hash(&self) -> &str {
        &self.scope
    }
    pub fn worktree(&self) -> &WorktreeContext {
        &self.worktree
    }
}
