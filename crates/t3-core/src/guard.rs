use crate::{T3Error, T3Result};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::{
    fs::{self, File, Metadata, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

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
fn directory(path: &Path, create: bool) -> T3Result<PathBuf> {
    let abs = std::path::absolute(path)?;
    let mut current = PathBuf::new();
    for part in abs.components() {
        current.push(part);
        if matches!(part, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        #[cfg(target_os = "macos")]
        if current != abs
            && ["/var", "/tmp", "/etc"]
                .iter()
                .any(|p| current == Path::new(p))
        {
            let real = Path::new("/private").join(part);
            if current
                .read_link()
                .is_ok_and(|p| Path::new("/").join(p) == real)
            {
                metadata(Path::new("/private"))?;
                current = real;
            }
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
    }
    Ok(current.canonicalize()?)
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

#[derive(Debug, Clone)]
pub struct SafePathGuard {
    anchor: PathBuf,
    original: Metadata,
}
impl SafePathGuard {
    fn open(path: &Path, create: bool) -> T3Result<Self> {
        let anchor = directory(path, create)?;
        let original = metadata(&anchor)?;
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
    fn check_file(&self, path: &Path, file: &File) -> T3Result<()> {
        let m = file.metadata()?;
        if !m.is_file()
            || !same(&m, &metadata(path)?)
            || !path.canonicalize()?.starts_with(&self.anchor)
        {
            return Err(outside(path));
        }
        self.verify()
    }
    pub fn open_regular_nofollow(&self, rel: impl AsRef<Path>) -> T3Result<File> {
        let rel = rel.as_ref();
        self.verify()?;
        if rel.file_name().is_none()
            || rel
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(outside(rel));
        }
        let mut path = self.anchor.clone();
        let mut parts = rel.components().peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if parts.peek().is_some() {
                metadata(&path)?;
            }
        }
        if !metadata(&path)?.is_file() {
            return Err(outside(&path));
        }
        let file = options().read(true).open(&path)?;
        self.check_file(&path, &file)?;
        Ok(file)
    }
    pub fn read_regular_limited(&self, rel: &Path, max: u64) -> T3Result<Vec<u8>> {
        let file = self.open_regular_nofollow(rel)?;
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
        check(file.metadata()?.len())?;
        let mut out = Vec::new();
        file.take(max.saturating_add(1)).read_to_end(&mut out)?;
        check(out.len() as u64)?;
        Ok(out)
    }
    pub fn atomic_write_0600(&self, file_name: &str, bytes: &[u8]) -> T3Result<()> {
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
            f.sync_all()?;
            self.check_file(&tmp, &f)?;
            writable(&dest)?;
            fs::rename(&tmp, dest)?;
            let _ = File::open(&self.anchor).and_then(|dir| dir.sync_all());
            Ok(())
        })();
        if result.is_err() && self.check_file(&tmp, &f).is_ok() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

/// Closing the last handle releases the kernel lock.
#[derive(Debug)]
pub struct FlockGuard {
    _file: File,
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
        guard.check_file(&path, &file)?;
        Ok(Self { _file: file })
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
