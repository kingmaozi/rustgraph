#![forbid(unsafe_code)]
mod guard;
mod identity;
pub mod ro_vfs;
pub use guard::{FlockGuard, SafePathGuard, open_regular_file_nofollow_fast};
pub use identity::{VerifiedProjectIdentity, WorktreeContext};
use sha2::{Digest, Sha256};
use std::{fmt, io, path::PathBuf};

pub fn sha256_hex(bytes: &[u8]) -> String {
    use fmt::Write;
    let mut out = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        let _ = write!(out, "{b:02x}");
    }
    out
}
pub type T3Result<T> = Result<T, T3Error>;
#[derive(Debug)]
pub enum T3Error {
    Io(io::Error),
    SymlinkEscape { path: PathBuf },
    PathOutsideRoot { path: PathBuf },
    FileTooLarge { path: PathBuf, size: u64, max: u64 },
    SecretDetected(String),
    InvalidProjectScope(String),
    LockBusy { path: PathBuf },
    Protocol(String),
    Sqlite(String),
    Other(String),
}
impl From<io::Error> for T3Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl std::error::Error for T3Error {}
impl fmt::Display for T3Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::SymlinkEscape { path } => write!(f, "symlink rejected: {}", path.display()),
            Self::PathOutsideRoot { path } => write!(f, "path outside root: {}", path.display()),
            Self::FileTooLarge { path, size, max } => {
                write!(f, "{}: {size} bytes exceeds {max}", path.display())
            }
            Self::LockBusy { path } => write!(f, "lock busy: {}", path.display()),
            Self::SecretDetected(s)
            | Self::InvalidProjectScope(s)
            | Self::Protocol(s)
            | Self::Sqlite(s)
            | Self::Other(s) => f.write_str(s),
        }
    }
}
