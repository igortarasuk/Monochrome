use rusqlite::{Connection, params};

use super::codec::{Result, now_text, opt};

pub(crate) fn get_text(conn: &Connection, scope: &str, key: &str) -> Result<Option<String>> {
    opt(conn
        .query_row(
            "SELECT value FROM setting WHERE scope = ?1 AND key = ?2",
            params![scope, key],
            |r| r.get(0),
        )
        .map_err(Into::into))
}

pub(crate) fn set_text(conn: &Connection, scope: &str, key: &str, json: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO setting (scope, key, value, updated_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (scope, key) DO UPDATE SET value = excluded.value, \
         updated_at = excluded.updated_at",
        params![scope, key, json, now_text()?],
    )?;
    Ok(())
}

pub(crate) fn delete(conn: &Connection, scope: &str, key: &str) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM setting WHERE scope = ?1 AND key = ?2",
        params![scope, key],
    )? > 0)
}

pub(crate) fn list_key(conn: &Connection, key: &str) -> Result<Vec<(String, String)>> {
    let mut stmt =
        conn.prepare("SELECT scope, value FROM setting WHERE key = ?1 ORDER BY scope")?;
    let rows = stmt.query_map(params![key], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub(crate) fn delete_scope(conn: &Connection, scope: &str) -> Result<usize> {
    Ok(conn.execute("DELETE FROM setting WHERE scope = ?1", params![scope])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn rows_round_trip_and_replace() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        assert_eq!(get_text(c, "global", "a").unwrap(), None);
        set_text(c, "global", "a", "1").unwrap();
        set_text(c, "global", "a", "2").unwrap();
        set_text(c, "r1", "a", "3").unwrap();
        assert_eq!(get_text(c, "global", "a").unwrap().as_deref(), Some("2"));
        assert_eq!(get_text(c, "r1", "a").unwrap().as_deref(), Some("3"));
        assert!(delete(c, "global", "a").unwrap());
        assert!(!delete(c, "global", "a").unwrap());
        assert_eq!(get_text(c, "global", "a").unwrap(), None);
        assert_eq!(get_text(c, "r1", "a").unwrap().as_deref(), Some("3"));
    }

    #[test]
    fn the_rows_of_one_key_are_listed_by_scope() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        set_text(c, "r2", "k", "\"b\"").unwrap();
        set_text(c, "r1", "k", "\"a\"").unwrap();
        set_text(c, "r1", "other", "1").unwrap();
        assert_eq!(
            list_key(c, "k").unwrap(),
            [
                ("r1".to_owned(), "\"a\"".to_owned()),
                ("r2".to_owned(), "\"b\"".to_owned())
            ]
        );
        assert!(list_key(c, "none").unwrap().is_empty());
    }

    #[test]
    fn a_scope_is_deleted_with_all_its_rows_and_no_others() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        set_text(c, "r1", "a", "1").unwrap();
        set_text(c, "r1", "b", "2").unwrap();
        set_text(c, "global", "a", "3").unwrap();
        assert_eq!(delete_scope(c, "r1").unwrap(), 2);
        assert_eq!(delete_scope(c, "r1").unwrap(), 0);
        assert_eq!(get_text(c, "global", "a").unwrap().as_deref(), Some("3"));
    }
}
