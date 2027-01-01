//! R30: `cg_symbols` plain-INSERT fast path with conflict-only REPLACE retry.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn test_conn(label: &str) -> T3Result<(Connection, PathBuf)> {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "t3-rustgraph-r30-{label}-{}-{id}.sqlite",
        std::process::id()
    ));
    let _ = fs::remove_file(&path);
    // Production pragmas (incl. foreign_keys=ON) plus the full schema.
    Ok((crate::schema::open_rw(&path)?, path))
}

fn cleanup(conn: Connection, path: PathBuf) {
    drop(conn);
    let _ = fs::remove_file(&path);
    let _ = fs::remove_file(path.with_extension("sqlite-journal"));
}

fn insert(
    conn: &Connection,
    plain: &mut rusqlite::Statement<'_>,
    id: &str,
    name: &str,
) -> T3Result<()> {
    let row = params![
        id, "wt", "a.rs", name, name, "function", "", 1_i64, 2_i64, 1_i64, 0_i64, "hash",
        "private", 0_i64
    ];
    insert_symbol_row(conn, plain, row)
}

fn rowid_of(conn: &Connection, id: &str) -> T3Result<i64> {
    conn.query_row("SELECT rowid FROM cg_symbols WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .map_err(sqlite_err)
}

#[test]
fn cg_symbol_insert_fast_path_and_pk_conflict_replace() -> T3Result<()> {
    let (conn, path) = test_conn("replace")?;
    let mut plain = conn.prepare(CG_SYMBOL_INSERT_SQL).map_err(sqlite_err)?;

    // Non-conflict: plain INSERT succeeds as-is.
    insert(&conn, &mut plain, "s1", "old")?;
    let old_rowid = rowid_of(&conn, "s1")?;
    conn.execute(
        "INSERT INTO cg_symbol_docs(symbol_id, comment) VALUES (?1, ?2)",
        params!["s1", "old doc"],
    )
    .map_err(sqlite_err)?;

    // Real primary-key conflict: same id must retry as INSERT OR REPLACE,
    // cascade-deleting the old doc row and allocating a fresh rowid.
    insert(&conn, &mut plain, "s1", "new")?;
    assert_ne!(rowid_of(&conn, "s1")?, old_rowid);
    let name: String = conn
        .query_row("SELECT name FROM cg_symbols WHERE id = ?1", ["s1"], |r| {
            r.get(0)
        })
        .map_err(sqlite_err)?;
    assert_eq!(name, "new");
    let docs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM cg_symbol_docs WHERE symbol_id = ?1",
            ["s1"],
            |r| r.get(0),
        )
        .map_err(sqlite_err)?;
    assert_eq!(docs, 0, "REPLACE must cascade-delete the old doc row");

    // A distinct id still takes the plain path without error.
    insert(&conn, &mut plain, "s2", "other")?;
    drop(plain);
    cleanup(conn, path);
    Ok(())
}

#[test]
fn cg_symbol_insert_propagates_non_unique_errors() -> T3Result<()> {
    let (conn, path) = test_conn("notnull")?;
    let mut plain = conn.prepare(CG_SYMBOL_INSERT_SQL).map_err(sqlite_err)?;
    insert(&conn, &mut plain, "keep", "keep")?;

    // NOT NULL is not a PK/UNIQUE conflict: it must propagate untouched and
    // must not disturb the existing row via a REPLACE retry.
    let row = params![
        "keep",
        "wt",
        "a.rs",
        None::<&str>,
        "q",
        "function",
        "",
        1_i64,
        2_i64,
        1_i64,
        0_i64,
        "hash",
        "private",
        0_i64
    ];
    let err =
        insert_symbol_row(&conn, &mut plain, row).expect_err("NOT NULL violation must propagate");
    assert!(
        matches!(err, T3Error::Sqlite(_)),
        "unexpected error: {err:?}"
    );
    let name: String = conn
        .query_row("SELECT name FROM cg_symbols WHERE id = ?1", ["keep"], |r| {
            r.get(0)
        })
        .map_err(sqlite_err)?;
    assert_eq!(name, "keep");
    drop(plain);
    cleanup(conn, path);
    Ok(())
}
