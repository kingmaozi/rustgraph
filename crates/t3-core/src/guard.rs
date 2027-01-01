use crate::{T3Error, T3Result};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::{
    fs::{self, File, Metadata, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(target_os = "macos")]
fn resolve_system_alias(abs: PathBuf) -> PathBuf {
    let mut resolved = abs;
    for alias in ["/var", "/tmp", "/etc"] {
        let link = Path::new(alias);
        if let Ok(rest) = resolved.strip_prefix(link)
            && !rest.as_os_str().is_empty()
            && let Ok(target) = link.read_link()
            && Path::new("/").join(target) == Path::new("/private").join(&alias[1..])
        {
            resolved = Path::new("/private").join(&alias[1..]).join(rest);
            break;
        }
    }
    resolved
}

// Record each prefix in lookup order, including components before "..".
fn parent_chain<'a>(path: &'a Path, anchor: Option<&Path>) -> T3Result<Vec<(&'a Path, Metadata)>> {
    let mut parents = Vec::new();
    let ancestors = path
        .ancestors()
        .skip(1)
        .take_while(|p| Some(*p) != anchor && !p.as_os_str().is_empty());
    for p in ancestors {
        parents.push(p);
    }
    let mut chain = Vec::with_capacity(parents.len());
    for p in parents.into_iter().rev() {
        let m = metadata(p)?;
        if !m.is_dir() {
            if anchor.is_some() {
                return Err(outside(p));
            }
            return Err(io::Error::from(io::ErrorKind::NotADirectory).into());
        }
        chain.push((p, m));
    }
    Ok(chain)
}
fn verify_open(
    path: &Path,
    before: &Metadata,
    file: &File,
    parents: &[(&Path, Metadata)],
) -> T3Result<Metadata> {
    let meta = file.metadata()?;
    if !meta.is_file() || !same(before, &meta) {
        return Err(outside(path));
    }
    for (p, original) in parents {
        let current = metadata(p)?;
        if !current.is_dir() || !same(original, &current) {
            return Err(outside(p));
        }
    }
    let after = metadata(path)?;
    if !after.is_file() || !same(&after, &meta) {
        return Err(outside(path));
    }
    Ok(meta)
}

/// Reject symlinks in every component, except verified macOS system
/// aliases for /var, /tmp and /etc. Preserve parent traversals so that
/// a symlink followed by ".." cannot disappear before validation.
pub fn open_regular_file_nofollow_fast(path: &Path) -> T3Result<File> {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    #[cfg(target_os = "macos")]
    let full = resolve_system_alias(full);
    let parents = parent_chain(&full, None)?;
    let before = metadata(&full)?;
    if !before.is_file() {
        return Err(outside(path));
    }
    #[cfg(target_os = "macos")]
    let nofollow = libc::O_NOFOLLOW_ANY;
    #[cfg(all(unix, not(target_os = "macos")))]
    let nofollow = libc::O_NOFOLLOW;
    #[cfg(unix)]
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nofollow | libc::O_NONBLOCK)
        .open(&full)
        .map_err(|err| {
            if err.raw_os_error() == Some(libc::ELOOP) {
                T3Error::SymlinkEscape { path: path.into() }
            } else {
                T3Error::Io(err)
            }
        })?;
    #[cfg(not(unix))]
    let file = File::open(&full)?;
    verify_open(&full, &before, &file, &parents)?;
    Ok(file)
}
fn outside(path: &Path) -> T3Error {
    T3Error::PathOutsideRoot { path: path.into() }
}
fn metadata(path: &Path) -> T3Result<Metadata> {
    let m = fs::symlink_metadata(path)?;
    if m.is_symlink() {
        return Err(T3Error::SymlinkEscape { path: path.into() });
    }
    Ok(m)
}
fn directory(path: &Path, create: bool) -> T3Result<(PathBuf, Metadata)> {
    let abs = std::path::absolute(path)?;
    #[cfg(target_os = "macos")]
    let abs = {
        let resolved = resolve_system_alias(abs);
        if !create
            && let Ok(original) = nofollow_directory(&resolved)
            && let Ok(anchor) = resolved.canonicalize()
            && anchor == resolved
        {
            return Ok((anchor, original));
        }
        resolved
    };
    let mut current = PathBuf::new();
    let mut last = None;
    for part in abs.components() {
        current.push(part);
        if matches!(part, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        let m = match metadata(&current) {
            Err(T3Error::Io(e)) if create && e.kind() == io::ErrorKind::NotFound => {
                if let Err(err) = fs::create_dir(&current)
                    && err.kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(err.into());
                }
                metadata(&current)?
            }
            other => other?,
        };
        if !m.is_dir() {
            return Err(io::Error::from(io::ErrorKind::NotADirectory).into());
        }
        last = Some(m);
    }
    let anchor = current.canonicalize()?;
    let original = match last {
        Some(m) if anchor == current => m,
        _ => metadata(&anchor)?,
    };
    Ok((anchor, original))
}
pub(crate) fn same(a: &Metadata, b: &Metadata) -> bool {
    #[cfg(unix)]
    {
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    #[cfg(not(unix))]
    {
        a.file_type() == b.file_type()
            && a.len() == b.len()
            && a.modified().ok() == b.modified().ok()
            && a.created().ok() == b.created().ok()
            && a.permissions().readonly() == b.permissions().readonly()
    }
}
fn single(name: &Path) -> T3Result<()> {
    if name.file_name() != Some(name.as_os_str())
        || name
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .any(|b| matches!(b, 0 | b'/' | b'\\'))
    {
        return Err(outside(name));
    }
    Ok(())
}
fn writable(path: &Path) -> T3Result<()> {
    match metadata(path) {
        Ok(m) if m.is_file() => Ok(()),
        Ok(_) => Err(outside(path)),
        Err(T3Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
fn options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    #[cfg(unix)]
    opts.mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    opts
}

#[cfg(target_os = "macos")]
fn nofollow_directory(path: &Path) -> io::Result<Metadata> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY)
        .open(path)?
        .metadata()
}

#[derive(Debug, Clone)]
pub struct SafePathGuard {
    anchor: PathBuf,
    original: Metadata,
}
impl SafePathGuard {
    fn open(path: &Path, create: bool) -> T3Result<Self> {
        let (anchor, original) = directory(path, create)?;
        Ok(Self { anchor, original })
    }
    pub fn open_existing_dir_no_follow(path: &Path) -> T3Result<Self> {
        Self::open(path, false)
    }
    pub fn open_or_create_dir_no_follow(path: &Path) -> T3Result<Self> {
        Self::open(path, true)
    }
    pub fn anchor(&self) -> &Path {
        &self.anchor
    }
    pub(crate) fn verify(&self) -> T3Result<()> {
        // macOS can reject symlinks in every component during a single lookup.
        // Fall back to the component walk for precise errors and search-only dirs.
        #[cfg(target_os = "macos")]
        if let Ok(current) = nofollow_directory(&self.anchor) {
            return if same(&self.original, &current) {
                Ok(())
            } else {
                Err(outside(&self.anchor))
            };
        }
        for p in self.anchor.ancestors() {
            let m = metadata(p)?;
            #[cfg(unix)]
            let replaced = p == self.anchor && !same(&self.original, &m);
            #[cfg(not(unix))]
            let replaced = p == self.anchor && self.original.created().ok() != m.created().ok();
            if !m.is_dir() || replaced {
                return Err(outside(p));
            }
        }
        Ok(())
    }
    fn check_relative_syntax(rel: &Path) -> T3Result<()> {
        if rel.file_name().is_none()
            || rel
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(outside(rel));
        }
        Ok(())
    }
    fn check_relative(&self, rel: &Path) -> T3Result<()> {
        Self::check_relative_syntax(rel)?;
        if let Some(parent) = rel.parent().filter(|p| !p.as_os_str().is_empty()) {
            let mut dir = self.anchor.clone();
            for part in parent.components() {
                dir.push(part);
                if !metadata(&dir)?.is_dir() {
                    return Err(outside(&dir));
                }
            }
        }
        Ok(())
    }
    fn check_file(&self, path: &Path, file: &File) -> T3Result<Metadata> {
        let rel = path.strip_prefix(&self.anchor).map_err(|_| outside(path))?;
        self.check_relative(rel)?;
        let m = file.metadata()?;
        if !m.is_file() || !same(&m, &metadata(path)?) {
            return Err(outside(path));
        }
        self.verify()?;
        Ok(m)
    }
    fn open_regular_nofollow_with_meta(&self, rel: &Path) -> T3Result<(File, Metadata)> {
        self.open_checked(rel, || Ok(()))
    }
    fn open_checked(
        &self,
        rel: &Path,
        after_open: impl FnOnce() -> T3Result<()>,
    ) -> T3Result<(File, Metadata)> {
        let open = || {
            Self::check_relative_syntax(rel)?;
            #[cfg(not(target_os = "macos"))]
            self.verify()?;
            let path = self.anchor.join(rel);
            let parents = parent_chain(&path, Some(&self.anchor))?;
            // Even a nonblocking read-open can wake a FIFO writer.
            let before = metadata(&path)?;
            if !before.is_file() {
                return Err(outside(&path));
            }
            #[cfg(unix)]
            let file = {
                #[cfg(target_os = "macos")]
                let mut opts = OpenOptions::new();
                #[cfg(target_os = "macos")]
                opts.custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK);
                #[cfg(not(target_os = "macos"))]
                let mut opts = options();
                opts.read(true).open(&path).map_err(|e| {
                    if e.raw_os_error() == Some(libc::ELOOP) {
                        T3Error::SymlinkEscape { path: path.clone() }
                    } else {
                        T3Error::Io(e)
                    }
                })?
            };
            #[cfg(not(unix))]
            let file = File::open(&path)?;
            after_open()?;
            let meta = verify_open(&path, &before, &file, &parents)?;
            self.verify()?;
            Ok((file, meta))
        };
        open().or_else(|err| {
            // A vanished anchor is not a missing leaf (important to Git census).
            self.verify().map_err(|e| match e {
                T3Error::Io(ref source) if source.kind() == io::ErrorKind::NotFound => {
                    outside(&self.anchor)
                }
                other => other,
            })?;
            // A failed leaf stat can mask a symlink or non-directory parent.
            #[cfg(target_os = "macos")]
            if !matches!(err, T3Error::SymlinkEscape { .. })
                && Self::check_relative_syntax(rel).is_ok()
            {
                self.check_relative(rel)?;
            }
            Err(err)
        })
    }
    /// Validate a directory beneath this anchor without following symlinks.
    pub fn verify_dir_nofollow(&self, rel: impl AsRef<Path>) -> T3Result<()> {
        let rel = rel.as_ref();
        self.verify()?;
        self.check_relative(rel)?;
        let path = self.anchor.join(rel);
        if !metadata(&path)?.is_dir() {
            return Err(outside(&path));
        }
        Ok(())
    }
    pub fn open_regular_nofollow(&self, rel: impl AsRef<Path>) -> T3Result<File> {
        self.open_regular_nofollow_with_meta(rel.as_ref())
            .map(|(file, _)| file)
    }
    pub fn verify_regular_nofollow(&self, rel: impl AsRef<Path>) -> T3Result<()> {
        self.open_regular_nofollow_with_meta(rel.as_ref()).map(drop)
    }
    pub fn metadata_regular_nofollow(&self, rel: impl AsRef<Path>) -> T3Result<Metadata> {
        self.open_regular_nofollow_with_meta(rel.as_ref())
            .map(|(_, meta)| meta)
    }
    pub fn read_regular_limited(&self, rel: &Path, max: u64) -> T3Result<Vec<u8>> {
        let (file, meta) = self.open_regular_nofollow_with_meta(rel)?;
        let check = |size| {
            if size > max {
                Err(T3Error::FileTooLarge {
                    path: rel.into(),
                    size,
                    max,
                })
            } else {
                Ok(())
            }
        };
        check(meta.len())?;
        let mut out = Vec::with_capacity(meta.len().min(1024 * 1024) as usize);
        file.take(max.saturating_add(1)).read_to_end(&mut out)?;
        check(out.len() as u64)?;
        Ok(out)
    }
    pub fn atomic_write_0600(&self, file_name: &str, bytes: &[u8]) -> T3Result<()> {
        self.replace_0600(file_name, bytes, true)
    }
    /// Publish a disposable cache by atomic rename. A crash may lose the file.
    pub fn atomic_cache_0600(&self, file_name: &str, bytes: &[u8]) -> T3Result<()> {
        self.replace_0600(file_name, bytes, false)
    }
    fn replace_0600(&self, file_name: &str, bytes: &[u8], durable: bool) -> T3Result<()> {
        single(Path::new(file_name))?;
        self.verify()?;
        let dest = self.anchor.join(file_name);
        writable(&dest)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (tmp, mut f) = loop {
            let path = self.anchor.join(format!(
                ".tmp-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            if path == dest {
                continue;
            }
            match options().write(true).create_new(true).open(&path) {
                Ok(file) => break (path, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        };
        let result = (|| {
            f.write_all(bytes)?;
            if durable {
                f.sync_all()?;
            }
            self.check_file(&tmp, &f)?;
            writable(&dest)?;
            fs::rename(&tmp, dest)?;
            if durable {
                let _ = File::open(&self.anchor).and_then(|dir| dir.sync_all());
            }
            Ok(())
        })();
        if result.is_err() && self.check_file(&tmp, &f).is_ok() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

/// Explicitly unlock on drop even when a child still holds a duplicate descriptor.
#[derive(Debug)]
pub struct FlockGuard {
    file: File,
}
impl Drop for FlockGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
impl FlockGuard {
    fn acquire(guard: &SafePathGuard, name: &Path, blocking: bool) -> T3Result<Self> {
        single(name)?;
        guard.verify()?;
        let path = guard.anchor.join(name);
        writable(&path)?;
        let file = options().read(true).write(true).create(true).open(&path)?;
        guard.check_file(&path, &file)?;
        if blocking {
            file.lock()?
        } else {
            match file.try_lock() {
                Ok(()) => (),
                Err(TryLockError::WouldBlock) => return Err(T3Error::LockBusy { path }),
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        let lock = Self { file };
        guard.check_file(&path, &lock.file)?;
        Ok(lock)
    }
    pub fn lock_exclusive_in_guard(
        guard: &SafePathGuard,
        name: impl AsRef<Path>,
    ) -> T3Result<Self> {
        Self::acquire(guard, name.as_ref(), true)
    }
    pub fn try_lock_exclusive_in_guard(
        guard: &SafePathGuard,
        name: impl AsRef<Path>,
    ) -> T3Result<Self> {
        Self::acquire(guard, name.as_ref(), false)
    }
}
impl SafePathGuard {
    pub fn list_subdirs_limited(
        &self,
        rel: &Path,
        entries: usize,
        limit: usize,
    ) -> T3Result<Vec<std::ffi::OsString>> {
        self.verify()?;
        if rel
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(outside(rel));
        }
        let dir = Self::open_existing_dir_no_follow(&self.anchor.join(rel))?;
        let mut dirs = Vec::new();
        for e in fs::read_dir(dir.anchor())?.take(entries) {
            let e = e?;
            if e.file_type()?.is_dir() {
                dirs.push(e.file_name());
            }
        }
        dirs.sort();
        dirs.truncate(limit);
        Ok(dirs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_guard(name: &str, run: impl FnOnce(&SafePathGuard) -> T3Result<()>) -> T3Result<()> {
        let dir = std::env::temp_dir()
            .canonicalize()?
            .join(format!("{name}-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let result = SafePathGuard::open_existing_dir_no_follow(&dir).and_then(|g| run(&g));
        fs::remove_dir_all(dir)?;
        result
    }

    #[cfg(unix)]
    #[test]
    fn reject_replaced_parent_even_if_file_inode_is_the_same() -> T3Result<()> {
        with_guard("replaced-parent", |g| {
            let dir = g.anchor().join("nested");
            fs::create_dir(&dir)?;
            fs::write(dir.join("data"), b"data")?;
            let file = g.open_regular_nofollow("nested/data")?;
            let nested = SafePathGuard::open_existing_dir_no_follow(&dir)?;
            fs::rename(&dir, g.anchor().join("old"))?;
            std::os::unix::fs::symlink("old", &dir)?;
            assert!(matches!(
                g.check_file(&dir.join("data"), &file),
                Err(T3Error::SymlinkEscape { .. })
            ));
            assert!(matches!(
                nested.open_regular_nofollow("missing"),
                Err(T3Error::SymlinkEscape { .. })
            ));
            assert!(SafePathGuard::open_existing_dir_no_follow(&dir).is_err());
            assert!(nested.open_regular_nofollow("data").is_err());
            Ok(())
        })
    }

    #[cfg(unix)]
    #[test]
    fn r22_parent_swap_same_inode() -> T3Result<()> {
        with_guard("r22-parent", |g| {
            let dir = g.anchor().join("dir");
            let old = g.anchor().join("old");
            fs::create_dir(&dir)?;
            fs::write(dir.join("data"), b"same")?;
            let result = g.open_checked(Path::new("dir/data"), || {
                fs::rename(&dir, &old)?;
                fs::create_dir(&dir)?;
                fs::hard_link(old.join("data"), dir.join("data"))?;
                Ok(())
            });
            assert!(result.is_err());
            Ok(())
        })
    }
    #[cfg(unix)]
    #[test]
    fn non_dir_parent_is_outside_only_when_anchored() -> T3Result<()> {
        with_guard("parent-chain-nondir", |g| {
            let sub = g.anchor().join("sub");
            fs::create_dir(&sub)?;
            fs::write(sub.join("data"), b"abc")?;
            let path = sub.join("data").join("child");
            // Anchored (SafePathGuard): stable PathOutsideRoot on every platform.
            assert!(matches!(
                parent_chain(&path, Some(g.anchor())),
                Err(T3Error::PathOutsideRoot { .. })
            ));
            // Unanchored (open_regular_file_nofollow_fast): keep NotADirectory.
            assert!(matches!(
                parent_chain(&path, None),
                Err(T3Error::Io(e)) if e.kind() == io::ErrorKind::NotADirectory
            ));
            std::os::unix::fs::symlink("sub", g.anchor().join("link"))?;
            assert!(matches!(
                parent_chain(&g.anchor().join("link").join("child"), Some(g.anchor())),
                Err(T3Error::SymlinkEscape { .. })
            ));
            Ok(())
        })
    }

    #[test]
    fn drop_unlocks_even_with_cloned_descriptor() -> T3Result<()> {
        with_guard("cloned-fd", |g| {
            let lock = FlockGuard::try_lock_exclusive_in_guard(g, "rustgraph.lock")?;
            let dup = lock.file.try_clone()?;
            drop(lock);
            let _next = FlockGuard::try_lock_exclusive_in_guard(g, "rustgraph.lock")?;
            drop(dup);
            Ok(())
        })
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_subprocess_spawn_does_not_leak_flock() -> T3Result<()> {
        use std::{
            process::Command,
            sync::{
                Barrier,
                atomic::{AtomicBool, Ordering},
            },
            thread,
        };
        with_guard("spawn-fd", |g| {
            let stop = AtomicBool::new(false);
            let ready = Barrier::new(3);
            thread::scope(|scope| {
                for _ in 0..2 {
                    scope.spawn(|| {
                        ready.wait();
                        loop {
                            assert!(
                                Command::new("sh")
                                    .args(["-c", ":"])
                                    .status()
                                    .is_ok_and(|s| s.success())
                            );
                            if stop.load(Ordering::Acquire) {
                                break;
                            }
                        }
                    });
                }
                ready.wait();
                let result = (0..100).try_for_each(|_| {
                    FlockGuard::try_lock_exclusive_in_guard(g, "rustgraph.lock").map(drop)
                });
                stop.store(true, Ordering::Release);
                result
            })
        })
    }
}
