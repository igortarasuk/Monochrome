use rusqlite::{Connection, params};

use super::codec::{Result, uuid_col, uuid_text};
use crate::domain::{RepoId, SkillId};
use crate::memory::RecordId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub tenant: String,
    pub origin: Option<String>,
}

fn mark(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Mark> {
    Ok(Mark {
        tenant: r.get(at)?,
        origin: r.get(at + 1)?,
    })
}

pub fn records(conn: &Connection, repo: RepoId) -> Result<Vec<(RecordId, Mark)>> {
    let mut stmt = conn.prepare(
        "SELECT actor, clock, tenant, origin FROM memory \
         WHERE repo = ?1 AND tenant IS NOT NULL ORDER BY seq",
    )?;
    let rows = stmt.query_map(params![uuid_text(repo.0)], |r| {
        let clock: i64 = r.get(1)?;
        Ok((
            RecordId {
                actor: r.get(0)?,
                clock: u64::try_from(clock).unwrap_or(0),
            },
            mark(r, 2)?,
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn notes(conn: &Connection, repo: RepoId) -> Result<Vec<(i64, Mark)>> {
    let mut stmt = conn.prepare(
        "SELECT id, tenant, origin FROM note WHERE repo = ?1 AND tenant IS NOT NULL ORDER BY id",
    )?;
    let rows = stmt.query_map(params![uuid_text(repo.0)], |r| Ok((r.get(0)?, mark(r, 1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn skills(conn: &Connection) -> Result<Vec<(SkillId, Mark)>> {
    let mut stmt =
        conn.prepare("SELECT id, tenant, origin FROM skill WHERE tenant IS NOT NULL ORDER BY id")?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push((SkillId(uuid_col(r, 0, "skill.id")?), mark(r, 1)?));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
