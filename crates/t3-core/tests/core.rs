use std::{
    fs,
    path::{Path, PathBuf},
};
use t3_core::{
    FlockGuard, SafePathGuard, T3Error, VerifiedProjectIdentity as Identity,
    ro_vfs::encode_sqlite_uri_with_query, sha256_hex,
};
type Result = std::result::Result<(), Box<dyn std::error::Error>>;
struct Temp(PathBuf);
impl Temp {
    fn new(label: &str) -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("rg-core-{label}-{}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn files_and_locks() -> Result {
    let temp = Temp::new("guard")?;
    let g = SafePathGuard::open_or_create_dir_no_follow(&temp.0.join("a/b"))?;
    for bad in ["", ".", "..", "../x", "a/b", "a\\b", "a\0b"] {
        assert!(g.atomic_write_0600(bad, b"x").is_err());
        assert!(FlockGuard::try_lock_exclusive_in_guard(&g, bad).is_err());
    }
    g.atomic_write_0600("file", b"abc")?;
    g.atomic_write_0600("file", b"xyz")?;
    assert_eq!(g.read_regular_limited(Path::new("file"), 3)?, b"xyz");
    assert!(matches!(
        g.read_regular_limited(Path::new("file"), 2),
        Err(T3Error::FileTooLarge { .. })
    ));
    assert!(g.open_regular_nofollow("../file").is_err());
    assert!(g.open_regular_nofollow(g.anchor().join("file")).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        assert_eq!(
            fs::metadata(g.anchor().join("file"))?.permissions().mode() & 0o777,
            0o600
        );
        symlink("file", g.anchor().join("link"))?;
        symlink(g.anchor(), temp.0.join("alias"))?;
        assert!(SafePathGuard::open_or_create_dir_no_follow(&temp.0.join("alias/new")).is_err());
        assert!(g.open_regular_nofollow("link").is_err());
        assert!(g.atomic_write_0600("link", b"bad").is_err());
        assert!(FlockGuard::try_lock_exclusive_in_guard(&g, "link").is_err());
    }
    let lock = FlockGuard::lock_exclusive_in_guard(&g, "lock")?;
    assert!(matches!(
        FlockGuard::try_lock_exclusive_in_guard(&g, "lock"),
        Err(T3Error::LockBusy { .. })
    ));
    drop(lock);
    drop(FlockGuard::try_lock_exclusive_in_guard(&g, "lock")?);
    Ok(())
}
#[test]
fn linked_project_and_replacement() -> Result {
    let t = Temp::new("identity")?;
    let base = t.0.join("My Project");
    let wt = t.0.join("linked");
    let git = base.join(".git/worktrees/linked");
    fs::create_dir_all(&git)?;
    fs::create_dir_all(base.join("src"))?;
    fs::create_dir_all(wt.join("src"))?;
    fs::write(
        wt.join(".git"),
        "gitdir: ../My Project/.git/worktrees/linked\n",
    )?;
    fs::write(git.join("commondir"), "../..\n")?;
    fs::write(
        git.join("gitdir"),
        wt.join(".git").to_string_lossy().as_bytes(),
    )?;
    for suffix in ["", "src"] {
        let a = Identity::bind(base.join(suffix))?;
        let b = Identity::bind(wt.join(suffix))?;
        assert_eq!(a.scope_hash(), b.scope_hash());
        assert_eq!(a.canonical_slug(), b.canonical_slug());
        assert!(!a.worktree().is_linked_worktree);
        assert!(b.worktree().is_linked_worktree);
        assert_eq!(b.worktree().worktree_id.len(), 65);
        assert_eq!(
            b.worktree().worktree_id,
            format!(
                "~{}",
                sha256_hex(b.canonical_root().as_os_str().as_encoded_bytes())
            )
        );
        b.verify_unchanged()?;
    }
    let id = Identity::bind(&wt)?;
    fs::rename(&wt, t.0.join("old"))?;
    assert!(id.verify_unchanged().is_err());
    fs::create_dir(&wt)?;
    assert!(id.verify_unchanged().is_err());
    #[cfg(unix)]
    {
        fs::remove_dir(&wt)?;
        std::os::unix::fs::symlink(t.0.join("old"), &wt)?;
        assert!(id.verify_unchanged().is_err());
    }
    Ok(())
}
#[test]
fn uri() {
    assert_eq!(
        encode_sqlite_uri_with_query(Path::new("a/b ?#%中"), "mode=ro"),
        "file:a/b%20%3F%23%25%E4%B8%AD?mode=ro"
    );
    assert_eq!(
        encode_sqlite_uri_with_query(Path::new("a-._~"), ""),
        "file:a-._~"
    );
}

#[test]
fn windows_uri() {
    assert_eq!(
        encode_sqlite_uri_with_query(Path::new(r"C:\dir name\graph.sqlite"), "mode=ro"),
        "file:///C:/dir%20name/graph.sqlite?mode=ro"
    );
}
fn layout(t: &Temp) -> Result {
    fs::create_dir_all(t.0.join("base/.git/worktrees/w"))?;
    fs::create_dir_all(t.0.join("wt/new-crate"))?;
    fs::write(t.0.join("wt/.git"), "gitdir: ../base/.git/worktrees/w")?;
    fs::write(t.0.join("base/.git/worktrees/w/commondir"), "../..")?;
    Ok(())
}
#[test]
fn forged_link() -> Result {
    let t = Temp::new("forge")?;
    layout(&t)?;
    assert!(matches!(
        Identity::bind(t.0.join("wt")),
        Err(T3Error::InvalidProjectScope(_))
    ));
    fs::write(
        t.0.join("base/.git/worktrees/w/gitdir"),
        "../../../../wt/other",
    )?;
    assert!(Identity::bind(t.0.join("wt")).is_err());
    Ok(())
}
#[test]
fn new_subproject() -> Result {
    let t = Temp::new("sub")?;
    layout(&t)?;
    fs::write(
        t.0.join("base/.git/worktrees/w/gitdir"),
        "../../../../wt/.git",
    )?;
    let id = Identity::bind(t.0.join("wt/new-crate"))?;
    assert!(!id.worktree().is_linked_worktree);
    assert_eq!(id.canonical_root(), id.canonical_project_path());
    id.verify_unchanged()?;
    Ok(())
}
#[cfg(unix)]
#[test]
fn replaced_main() -> Result {
    let t = Temp::new("main")?;
    layout(&t)?;
    fs::write(
        t.0.join("base/.git/worktrees/w/gitdir"),
        "../../../../wt/.git",
    )?;
    let id = Identity::bind(t.0.join("wt"))?;
    fs::rename(t.0.join("base"), t.0.join("real"))?;
    std::os::unix::fs::symlink("real", t.0.join("base"))?;
    assert!(id.verify_unchanged().is_err());
    assert!(Identity::bind(t.0.join("wt")).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlink_common_marker_and_standalone_gitdir() -> Result {
    let t = Temp::new("common")?;
    layout(&t)?;
    let git = t.0.join("base/.git/worktrees/w");
    fs::write(git.join("gitdir"), "../../../../wt/.git")?;
    fs::rename(git.join("commondir"), git.join("real"))?;
    std::os::unix::fs::symlink("real", git.join("commondir"))?;
    assert!(matches!(
        Identity::bind(t.0.join("wt")),
        Err(T3Error::InvalidProjectScope(_))
    ));
    fs::create_dir_all(t.0.join("base/.git/modules/sub"))?;
    fs::write(t.0.join("wt/.git"), "gitdir: ../base/.git/modules/sub")?;
    let id = Identity::bind(t.0.join("wt"))?;
    assert!(!id.worktree().is_linked_worktree);
    assert_eq!(id.canonical_root(), id.canonical_project_path());
    Ok(())
}

#[cfg(unix)]
#[test]
fn regular_metadata_checks_leaf_parents_and_anchor() -> Result {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = Temp::new("regular-meta")?;
    let dir = temp.0.join("root");
    fs::create_dir_all(dir.join("sub"))?;
    let g = SafePathGuard::open_existing_dir_no_follow(&dir)?;
    let path = dir.join("sub/data");
    fs::write(&path, b"abc")?;
    assert_eq!(g.metadata_regular_nofollow("sub/data")?.len(), 3);
    g.verify_regular_nofollow("sub/data")?;
    symlink("sub", dir.join("parent"))?;
    symlink("sub/data", dir.join("leaf"))?;
    for p in ["parent/data", "parent/missing", "leaf"] {
        assert!(matches!(
            g.metadata_regular_nofollow(p),
            Err(T3Error::SymlinkEscape { .. })
        ));
    }
    assert!(
        matches!(g.verify_regular_nofollow("missing"),Err(T3Error::Io(e)) if e.kind()==std::io::ErrorKind::NotFound)
    );
    assert!(
        std::process::Command::new("mkfifo")
            .arg(dir.join("fifo"))
            .status()?
            .success()
    );
    for p in ["sub", "fifo", "../data", "sub/data/child"] {
        assert!(matches!(
            g.verify_regular_nofollow(p),
            Err(T3Error::PathOutsideRoot { .. })
        ));
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000))?;
    if fs::File::open(&path).is_err() {
        assert!(
            matches!(g.verify_regular_nofollow("sub/data"),Err(T3Error::Io(e)) if e.kind()==std::io::ErrorKind::PermissionDenied)
        );
    }
    fs::rename(&dir, temp.0.join("old"))?;
    assert!(matches!(
        g.verify_regular_nofollow("missing"),
        Err(T3Error::PathOutsideRoot { .. })
    ));
    fs::create_dir(&dir)?;
    fs::write(dir.join("data"), b"replacement")?;
    for p in ["data", "missing", "leaf"] {
        assert!(matches!(
            g.open_regular_nofollow(p),
            Err(T3Error::PathOutsideRoot { .. })
        ));
    }
    Ok(())
}

#[cfg(unix)]
mod r9_guard {
    use super::*;
    use std::{
        os::unix::{
            fs::{OpenOptionsExt, PermissionsExt, symlink},
            net::UnixListener,
        },
        sync::mpsc,
        thread,
        time::Duration,
    };

    fn reject(g: &SafePathGuard, p: &str) {
        for result in [
            g.verify_regular_nofollow(p),
            g.open_regular_nofollow(p).map(drop),
            g.metadata_regular_nofollow(p).map(drop),
        ] {
            assert!(
                matches!(result, Err(T3Error::PathOutsideRoot { .. })),
                "{p}: {result:?}"
            );
        }
    }
    #[test]
    fn socket() -> Result {
        let t = Temp::new("sock")?;
        let _listener = UnixListener::bind(t.0.join("app.sock"))?;
        reject(
            &SafePathGuard::open_existing_dir_no_follow(&t.0)?,
            "app.sock",
        );
        Ok(())
    }
    #[test]
    fn search_only_directory() -> Result {
        let t = Temp::new("search-only")?;
        let dir = t.0.join("dir");
        fs::create_dir(&dir)?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o111))?;
        reject(&SafePathGuard::open_existing_dir_no_follow(&t.0)?, "dir");
        Ok(())
    }
    struct Writer {
        fifo: PathBuf,
        handle: Option<thread::JoinHandle<std::io::Result<fs::File>>>,
    }
    impl Writer {
        fn release(&mut self) -> Result {
            if let Some(handle) = self.handle.take() {
                let _reader = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&self.fifo)?;
                handle.join().map_err(|_| "writer panicked")??;
            }
            Ok(())
        }
    }
    impl Drop for Writer {
        fn drop(&mut self) {
            let _ = self.release();
        }
    }
    #[test]
    fn blocked_fifo_writer() -> Result {
        let t = Temp::new("active-fifo")?;
        let g = SafePathGuard::open_existing_dir_no_follow(&t.0)?;
        fs::create_dir(t.0.join("real"))?;
        fs::create_dir(t.0.join("real/sub"))?;
        symlink("real", t.0.join("parent_link"))?;
        let fifo = t.0.join("real/fifo");
        assert!(Command::new("mkfifo").arg(&fifo).status()?.success());
        let path = fifo.clone();
        let (tx, rx) = mpsc::channel();
        let mut writer = Writer {
            fifo,
            handle: Some(thread::spawn(move || {
                let _ = tx.send(false);
                let result = fs::OpenOptions::new().write(true).open(path);
                let _ = tx.send(true);
                result
            })),
        };
        assert!(!rx.recv_timeout(Duration::from_secs(2))?);
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(40)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        for p in ["parent_link/fifo", "parent_link/sub"] {
            assert!(matches!(
                g.verify_regular_nofollow(p),
                Err(T3Error::SymlinkEscape { .. })
            ));
        }
        reject(&g, "real/fifo");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(60)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "guard woke blocked FIFO writer"
        );
        writer.release()?;
        assert!(rx.recv_timeout(Duration::from_secs(1))?);
        Ok(())
    }
    use std::process::Command;
    #[test]
    fn directories_only() -> Result {
        let t = Temp::new("verify-dir")?;
        let g = SafePathGuard::open_existing_dir_no_follow(&t.0)?;
        fs::create_dir_all(t.0.join("real/sub"))?;
        fs::write(t.0.join("file"), "data")?;
        symlink("real", t.0.join("link"))?;
        assert!(
            Command::new("mkfifo")
                .arg(t.0.join("fifo"))
                .status()?
                .success()
        );
        g.verify_dir_nofollow("real/sub")?;
        for p in ["link", "link/sub"] {
            assert!(matches!(
                g.verify_dir_nofollow(p),
                Err(T3Error::SymlinkEscape { .. })
            ));
        }
        for p in ["file", "fifo"] {
            assert!(matches!(
                g.verify_dir_nofollow(p),
                Err(T3Error::PathOutsideRoot { .. })
            ));
        }
        fs::set_permissions(t.0.join("real/sub"), fs::Permissions::from_mode(0o111))?;
        g.verify_dir_nofollow("real/sub")?;
        Ok(())
    }
}
