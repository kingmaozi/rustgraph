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
