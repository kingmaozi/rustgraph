use crate::Result;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs,
    io::{self, Read},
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
    let guard =
        SafePathGuard::open_existing_dir_no_follow(db.path.parent().ok_or("missing parent")?)?;
    let mut header = [0; 20];
    guard
        .open_regular_nofollow("graph.sqlite")?
        .read_exact(&mut header)?;
    if header.starts_with(b"SQLite format 3\0") && header[18..20].contains(&2) {
        return Err("WAL database refused: read-only access requires DELETE journal mode".into());
    }
    let graph = RustGraph::open_readonly_offline(data, id)?;
    if probe(data, id)?.as_ref() != Some(&db) {
        return Err("database replaced during open".into());
    }
    Ok((graph, Some(db)))
}

type Stamp = Option<(SystemTime, u64)>;
fn stamp(path: &Path) -> Stamp {
    let m = fs::symlink_metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}
pub struct WorkspaceStamp {
    paths: Vec<(PathBuf, Stamp)>,
    synced: SystemTime,
}
impl WorkspaceStamp {
    pub fn capture(root: &Path) -> Result<Self> {
        let synced = SystemTime::now();
        let files = census::discover_source_files(root)?;
        let mut paths = vec![];
        let mut watch = |p: PathBuf| {
            let s = stamp(&p);
            paths.push((p, s));
        };
        if files.len() <= 2048 {
            for file in files.keys() {
                watch(root.join(file));
            }
        }
        for name in [".git/HEAD", ".git/index", ".rustgraphignore", ".gitignore"] {
            watch(root.join(name));
        }
        // Include empty directories, so a first source file also invalidates the snapshot.
        let mut dirs = vec![root.to_owned()];
        while let Some(dir) = dirs.pop() {
            watch(dir.clone());
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir())
                    && !census::is_ignored_rel_path(&entry.file_name().to_string_lossy())
                {
                    dirs.push(entry.path());
                }
            }
        }
        Ok(Self { paths, synced })
    }
    pub fn dirty(&self, root: &Path, changes: &[ChangedRange]) -> bool {
        self.paths.iter().any(|(p, s)| stamp(p) != *s)
            || changes.iter().any(|c| {
                if census::is_ignored_rel_path(&c.rel_path) {
                    return false;
                }
                stamp(&root.join(&c.rel_path)).is_none_or(|(mtime, _)| {
                    self.synced.duration_since(mtime).unwrap_or_default() < Duration::from_secs(2)
                })
            })
    }
}
