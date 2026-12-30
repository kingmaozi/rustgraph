//! Safe Rust uses SQLite's built-in locking VFS for local DELETE-journal databases.
//! Standalone readers reject WAL headers before opening the database.
use std::{fmt::Write, path::Path};
#[cfg(not(windows))]
pub const STRICT_RO_VFS_NAME: &str = "unix";
#[cfg(windows)]
pub const STRICT_RO_VFS_NAME: &str = "win32";
pub fn ensure_strict_ro_vfs_registered() -> crate::T3Result<()> {
    Ok(())
}
pub fn encode_sqlite_uri_with_query(db_path: &Path, query: &str) -> String {
    let mut uri = String::from("file:");
    let bytes = db_path.as_os_str().as_encoded_bytes();
    let bytes = bytes.strip_prefix(br"\\?\").unwrap_or(bytes);
    let drive = matches!(bytes,[letter,b':',b'/'|b'\\',..] if letter.is_ascii_alphabetic());
    let rest = if drive {
        uri.push_str("///");
        uri.push(char::from(bytes[0]));
        uri.push(':');
        &bytes[2..]
    } else {
        bytes
    };
    for &byte in rest {
        let b = if (drive || cfg!(windows)) && byte == b'\\' {
            b'/'
        } else {
            byte
        };
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(char::from(b))
        } else {
            let _ = write!(uri, "%{b:02X}");
        }
    }
    if !query.is_empty() {
        uri.push('?');
        uri.push_str(query)
    }
    uri
}
