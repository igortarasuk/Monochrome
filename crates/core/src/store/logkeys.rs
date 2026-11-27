use rusqlite::{Connection, params};
use time::OffsetDateTime;

use super::codec::{Result, ts_text};

#[derive(Clone, PartialEq, Eq)]
pub struct Wrap {
    pub tenant: String,
    pub key_id: String,
    pub fingerprint: String,
    pub algorithm: String,
    pub wrapped: Vec<u8>,
    pub at: String,
    pub retired: bool,
}

impl std::fmt::Debug for Wrap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wrap")
            .field("key_id", &self.key_id)
            .field("fingerprint", &self.fingerprint)
            .field("retired", &self.retired)
            .finish_non_exhaustive()
    }
}

pub fn wraps(conn: &Connection, tenant: &str) -> Result<Vec<Wrap>> {
    let mut stmt = conn.prepare(
        "SELECT tenant, key_id, fingerprint, algorithm, wrapped, at, retired_at IS NOT NULL \
         FROM log_wrap WHERE tenant = ?1 ORDER BY at, key_id, fingerprint",
    )?;
    let rows = stmt.query_map(params![tenant], |r| {
        Ok(Wrap {
            tenant: r.get(0)?,
            key_id: r.get(1)?,
            fingerprint: r.get(2)?,
            algorithm: r.get(3)?,
            wrapped: r.get(4)?,
            at: r.get(5)?,
            retired: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn put(conn: &Connection, w: &Wrap) -> Result<bool> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO log_wrap (tenant, key_id, fingerprint, algorithm, wrapped, at, \
         retired_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, CASE WHEN ?7 THEN ?6 END)",
        params![
            w.tenant,
            w.key_id,
            w.fingerprint,
            w.algorithm,
            w.wrapped,
            w.at,
            w.retired
        ],
    )?;
    Ok(n > 0)
}

pub fn retire(conn: &Connection, tenant: &str, key_id: &str, at: OffsetDateTime) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE log_wrap SET retired_at = ?3 WHERE tenant = ?1 AND key_id = ?2 \
         AND retired_at IS NULL",
        params![tenant, key_id, ts_text(at)?],
    )?)
}
