use rusqlite::Row;
use serde::{Serialize, de::DeserializeOwned};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json column: {0}")]
    Json(#[from] serde_json::Error),
    #[error("stored value in {column} is invalid: {detail}")]
    Corrupt {
        column: &'static str,
        detail: String,
    },
    #[error("task parent edge would create a cycle")]
    Cycle,
    #[error("task tree deeper than {MAX_DEPTH} levels")]
    DepthExceeded,
    #[error("secret source: {0}")]
    Source(String),
}

pub(crate) const MAX_DEPTH: usize = 1000;

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn is_unique_violation(&self) -> bool {
        matches!(self, Error::Sqlite(rusqlite::Error::SqliteFailure(e, _))
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                || e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY)
    }

    pub fn is_foreign_key_violation(&self) -> bool {
        matches!(self, Error::Sqlite(rusqlite::Error::SqliteFailure(e, _))
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY)
    }
}

fn corrupt(column: &'static str, detail: impl std::fmt::Display) -> Error {
    Error::Corrupt {
        column,
        detail: detail.to_string(),
    }
}

/// A masked text binds as its text; a plain string is not accepted where a column is declared
/// masked, see `store::remask`.
impl rusqlite::ToSql for crate::redact::Redacted {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        self.as_str().to_sql()
    }
}

pub(crate) fn opt<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows)) => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn uuid_text(id: Uuid) -> String {
    id.to_string()
}

pub(crate) fn uuid_col(row: &Row, idx: usize, column: &'static str) -> Result<Uuid> {
    let s: String = row.get(idx)?;
    Uuid::parse_str(&s).map_err(|e| corrupt(column, e))
}

pub(crate) fn opt_uuid_col(row: &Row, idx: usize, column: &'static str) -> Result<Option<Uuid>> {
    let s: Option<String> = row.get(idx)?;
    s.map(|s| Uuid::parse_str(&s).map_err(|e| corrupt(column, e)))
        .transpose()
}

pub(crate) fn enum_text<T: Serialize>(v: &T) -> Result<String> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(corrupt("enum", format!("not a string: {other}"))),
    }
}

pub(crate) fn enum_col<T: DeserializeOwned>(
    row: &Row,
    idx: usize,
    column: &'static str,
) -> Result<T> {
    let s: String = row.get(idx)?;
    serde_json::from_value(serde_json::Value::String(s)).map_err(|e| corrupt(column, e))
}

pub(crate) fn json_text<T: Serialize>(v: &T) -> Result<String> {
    Ok(serde_json::to_string(v)?)
}

pub(crate) fn json_col<T: DeserializeOwned>(
    row: &Row,
    idx: usize,
    column: &'static str,
) -> Result<T> {
    let s: String = row.get(idx)?;
    serde_json::from_str(&s).map_err(|e| corrupt(column, e))
}

pub(crate) fn opt_json_col<T: DeserializeOwned>(
    row: &Row,
    idx: usize,
    column: &'static str,
) -> Result<Option<T>> {
    let s: Option<String> = row.get(idx)?;
    s.map(|s| serde_json::from_str(&s).map_err(|e| corrupt(column, e)))
        .transpose()
}

pub(crate) fn ts_text(t: OffsetDateTime) -> Result<String> {
    t.format(&Rfc3339).map_err(|e| corrupt("timestamp", e))
}

pub(crate) fn now_text() -> Result<String> {
    ts_text(OffsetDateTime::now_utc())
}

pub(crate) fn ts_col(row: &Row, idx: usize, column: &'static str) -> Result<OffsetDateTime> {
    let s: String = row.get(idx)?;
    OffsetDateTime::parse(&s, &Rfc3339).map_err(|e| corrupt(column, e))
}

pub(crate) fn opt_ts_col(
    row: &Row,
    idx: usize,
    column: &'static str,
) -> Result<Option<OffsetDateTime>> {
    let s: Option<String> = row.get(idx)?;
    s.map(|s| OffsetDateTime::parse(&s, &Rfc3339).map_err(|e| corrupt(column, e)))
        .transpose()
}

pub(crate) fn path_col(row: &Row, idx: usize) -> Result<std::path::PathBuf> {
    let s: String = row.get(idx)?;
    Ok(s.into())
}

pub(crate) fn path_text(p: &std::path::Path) -> Result<String> {
    p.to_str()
        .map(str::to_owned)
        .ok_or_else(|| corrupt("path", "not valid UTF-8"))
}

/// The one transaction helper: `BEGIN IMMEDIATE` at the outermost level, a savepoint inside an
/// open transaction; rolls back when `f` fails.
pub fn atomic<T, E: From<Error>>(
    conn: &rusqlite::Connection,
    f: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<T, E> {
    let (begin, commit, rollback) = if conn.is_autocommit() {
        ("BEGIN IMMEDIATE", "COMMIT", "ROLLBACK")
    } else {
        (
            "SAVEPOINT mono_atomic",
            "RELEASE mono_atomic",
            "ROLLBACK TO mono_atomic; RELEASE mono_atomic",
        )
    };
    let fail = |e: rusqlite::Error| E::from(Error::from(e));
    conn.execute_batch(begin).map_err(fail)?;
    match f().and_then(|v| conn.execute_batch(commit).map(|()| v).map_err(fail)) {
        Ok(v) => Ok(v),
        Err(e) => {
            if let Err(undo) = conn.execute_batch(rollback) {
                tracing::warn!("rollback failed, the connection may hold a transaction: {undo}");
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{InfraKind, TaskSource};
    use std::os::unix::ffi::OsStrExt;

    fn on_row<T>(value: &str, f: impl FnOnce(&Row) -> Result<T>) -> Result<T> {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {value}")).unwrap();
        let mut rows = stmt.query([]).unwrap();
        f(rows.next().unwrap().unwrap())
    }

    fn corrupt_in(r: Result<impl std::fmt::Debug>, want: &str) {
        match r {
            Err(Error::Corrupt { column, .. }) => assert_eq!(column, want),
            other => panic!("expected corrupt {want}: {other:?}"),
        }
    }

    fn two_connections() -> (
        tempfile::TempDir,
        rusqlite::Connection,
        rusqlite::Connection,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let open = || {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.pragma_update(None, "journal_mode", "WAL").unwrap();
            c
        };
        let (a, b) = (open(), open());
        b.busy_timeout(std::time::Duration::ZERO).unwrap();
        a.execute_batch("CREATE TABLE t (x INTEGER)").unwrap();
        (dir, a, b)
    }

    #[test]
    fn the_outermost_atomic_holds_the_write_lock_from_its_first_read() {
        let (_dir, a, b) = two_connections();
        let r = atomic(&a, || -> Result<_> {
            let n: i64 = a.query_row("SELECT count(*) FROM t", [], |r| r.get(0))?;
            let other = b.execute("INSERT INTO t VALUES (1)", []);
            assert!(other.is_err(), "another writer must not slip in");
            a.execute("INSERT INTO t VALUES (?1)", [n])?;
            Ok(n)
        });
        assert_eq!(r.unwrap(), 0);
        b.execute("INSERT INTO t VALUES (2)", []).unwrap();
    }

    #[test]
    fn atomic_nests_inside_itself_and_inside_a_transaction_and_rolls_back() {
        let (_dir, a, _b) = two_connections();
        let count = || -> i64 {
            a.query_row("SELECT count(*) FROM t", [], |r| r.get(0))
                .unwrap()
        };
        let nested: Result<()> = atomic(&a, || {
            a.execute("INSERT INTO t VALUES (1)", [])?;
            let inner: Result<()> = atomic(&a, || {
                a.execute("INSERT INTO t VALUES (2)", [])?;
                Err(Error::Cycle)
            });
            assert!(inner.is_err());
            Ok(())
        });
        nested.unwrap();
        assert_eq!(count(), 1, "only the inner work rolled back");
        a.execute_batch("BEGIN").unwrap();
        let failed: Result<()> = atomic(&a, || {
            a.execute("INSERT INTO t VALUES (3)", [])?;
            Err(Error::Cycle)
        });
        assert!(failed.is_err());
        a.execute_batch("COMMIT").unwrap();
        assert_eq!(count(), 1);
        let failed: Result<()> = atomic(&a, || {
            a.execute("INSERT INTO t VALUES (4)", [])?;
            Err(Error::Cycle)
        });
        assert!(failed.is_err());
        assert!(a.is_autocommit());
        assert_eq!(count(), 1);
    }

    #[test]
    fn stored_values_that_no_longer_parse_are_corrupt_not_defaults() {
        corrupt_in(on_row("'nope'", |r| uuid_col(r, 0, "id")), "id");
        corrupt_in(
            on_row("'nope'", |r| enum_col::<InfraKind>(r, 0, "kind")),
            "kind",
        );
        corrupt_in(
            on_row("'{'", |r| json_col::<TaskSource>(r, 0, "source")),
            "source",
        );
        corrupt_in(on_row("'yesterday'", |r| ts_col(r, 0, "at")), "at");
        let odd = time::UtcOffset::from_hms(1, 0, 30).unwrap();
        corrupt_in(
            ts_text(OffsetDateTime::UNIX_EPOCH.to_offset(odd)),
            "timestamp",
        );
        let bad = std::path::Path::new(std::ffi::OsStr::from_bytes(b"/x/\xff"));
        corrupt_in(path_text(bad), "path");
        assert_eq!(path_text(std::path::Path::new("/x")).unwrap(), "/x");
    }

    #[test]
    fn optional_columns_that_no_longer_parse_are_corrupt_and_null_is_none() {
        corrupt_in(on_row("'nope'", |r| opt_uuid_col(r, 0, "id")), "id");
        corrupt_in(
            on_row("'{'", |r| opt_json_col::<TaskSource>(r, 0, "source")),
            "source",
        );
        corrupt_in(on_row("'yesterday'", |r| opt_ts_col(r, 0, "at")), "at");
        assert_eq!(on_row("NULL", |r| opt_uuid_col(r, 0, "id")).unwrap(), None);
        assert_eq!(on_row("NULL", |r| opt_ts_col(r, 0, "at")).unwrap(), None);
        let none = on_row("NULL", |r| opt_json_col::<TaskSource>(r, 0, "source"));
        assert!(none.unwrap().is_none());
    }
}
