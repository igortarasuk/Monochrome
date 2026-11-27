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

pub(crate) fn atomic<T>(conn: &rusqlite::Connection, f: impl FnOnce() -> Result<T>) -> Result<T> {
    conn.execute_batch("SAVEPOINT mono_atomic")?;
    match f() {
        Ok(v) => {
            conn.execute_batch("RELEASE mono_atomic")?;
            Ok(v)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO mono_atomic; RELEASE mono_atomic");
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
