use rusqlite::{Connection, OptionalExtension, params};

use super::codec::{Result, atomic, uuid_text};
use crate::domain::{RepoId, SessionId};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Profiled {
    #[default]
    Any,
    Only(Option<String>),
}

impl Profiled {
    pub fn of_session(conn: &Connection, session: SessionId) -> Result<Self> {
        Ok(Self::Only(of_session(conn, session)?))
    }

    pub(crate) fn any(&self) -> bool {
        matches!(self, Self::Any)
    }

    pub(crate) fn profile(&self) -> Option<&str> {
        match self {
            Self::Any => None,
            Self::Only(p) => p.as_deref(),
        }
    }
}

pub fn of_session(conn: &Connection, session: SessionId) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT profile_dir FROM session WHERE id = ?1",
            params![uuid_text(session.0)],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

pub fn set_session(conn: &Connection, session: SessionId, dir: Option<&str>) -> Result<bool> {
    atomic(conn, || {
        let sid = uuid_text(session.0);
        let n = conn.execute(
            "UPDATE session SET profile_dir = ?2 WHERE id = ?1",
            params![sid, dir],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO repo_profile (repo, profile) \
             SELECT repo, profile_dir FROM session \
             WHERE id = ?1 AND repo IS NOT NULL AND profile_dir IS NOT NULL",
            params![sid],
        )?;
        Ok(n > 0)
    })
}

pub fn of_repo(conn: &Connection, repo: RepoId) -> Result<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT profile FROM repo_profile WHERE repo = ?1 ORDER BY profile")?;
    let rows = stmt.query_map(params![uuid_text(repo.0)], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn retired(conn: &Connection, key: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM shadow_retired WHERE key = ?1",
            params![key],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn mark_retired(conn: &Connection, key: &str, at: time::OffsetDateTime) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO shadow_retired (key, at) VALUES (?1, ?2)",
        params![key, super::codec::ts_text(at)?],
    )?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Backfilled {
    pub sessions: usize,
    pub rows: usize,
}

pub fn backfill(
    conn: &Connection,
    named: &[(String, String)],
    default: Option<&str>,
) -> Result<Backfilled> {
    atomic(conn, || {
        let mut out = Backfilled::default();
        let unset: Vec<(String, Option<String>)> = conn
            .prepare("SELECT id, profile FROM session WHERE profile_dir IS NULL")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, name) in unset {
            let dir = name
                .as_deref()
                .and_then(|n| named.iter().find(|(k, _)| k == n))
                .map(|(_, d)| d.as_str())
                .or(default);
            if let Some(dir) = dir {
                out.sessions += conn.execute(
                    "UPDATE session SET profile_dir = ?2 WHERE id = ?1",
                    params![id, dir],
                )?;
            }
        }
        conn.execute(
            "INSERT OR IGNORE INTO repo_profile (repo, profile) \
             SELECT DISTINCT repo, profile_dir FROM session \
             WHERE repo IS NOT NULL AND profile_dir IS NOT NULL",
            [],
        )?;
        for table in ["event", "memory", "note", "memory_gc"] {
            let taken = format!(
                "coalesce((SELECT profile_dir FROM session s WHERE s.id = {table}.session), ?1)"
            );
            out.rows += conn.execute(
                &format!(
                    "UPDATE {table} SET profile = {taken} \
                     WHERE profile IS NULL AND {taken} IS NOT NULL"
                ),
                params![default],
            )?;
        }
        out.rows += conn.execute(
            "UPDATE skill SET profile = ?1 WHERE profile IS NULL AND ?1 IS NOT NULL",
            params![default],
        )?;
        Ok(out)
    })
}

#[cfg(test)]
mod tests;
