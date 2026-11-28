use rusqlite::{Connection, Row, params};

use super::codec::{
    Result, atomic, opt, opt_uuid_col, path_text, ts_col, ts_text, uuid_col, uuid_text,
};
use super::sessions::{LISTED_MAX, Listed, listed};
use crate::domain::{Mono, MonoId, RepoId, SessionId};
use crate::redact::Redacted;

const COLUMNS: &str = "id, name, soul, profile, model, effort, memory_dir, created_at, archived";

fn from_row(row: &Row) -> Result<Mono> {
    Ok(Mono {
        id: MonoId(uuid_col(row, 0, "mono.id")?),
        name: row.get(1)?,
        soul: row.get(2)?,
        profile: row.get(3)?,
        model: row.get(4)?,
        effort: row.get(5)?,
        memory_dir: row.get::<_, Option<String>>(6)?.map(Into::into),
        created_at: ts_col(row, 7, "mono.created_at")?,
        archived: row.get(8)?,
        projects: Vec::new(),
    })
}

fn projects(conn: &Connection, id: MonoId) -> Result<Vec<RepoId>> {
    let mut stmt = conn.prepare("SELECT repo FROM mono_project WHERE mono = ?1 ORDER BY ord")?;
    stmt.query_and_then(params![uuid_text(id.0)], |row| {
        uuid_col(row, 0, "mono_project.repo").map(RepoId)
    })?
    .collect()
}

fn put_projects(conn: &Connection, m: &Mono) -> Result<()> {
    let id = uuid_text(m.id.0);
    conn.execute("DELETE FROM mono_project WHERE mono = ?1", params![id])?;
    for (ord, repo) in (0_i64..).zip(&m.projects) {
        conn.execute(
            "INSERT INTO mono_project (mono, repo, ord) VALUES (?1, ?2, ?3)",
            params![id, uuid_text(repo.0), ord],
        )?;
    }
    Ok(())
}

fn with_projects(conn: &Connection, mut m: Mono) -> Result<Mono> {
    m.projects = projects(conn, m.id)?;
    Ok(m)
}

pub fn insert(conn: &Connection, m: &Mono) -> Result<()> {
    atomic(conn, || {
        conn.execute(
            &format!("INSERT INTO mono ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"),
            params![
                uuid_text(m.id.0),
                m.name,
                Redacted::precise(&m.soul),
                m.profile,
                m.model,
                m.effort,
                m.memory_dir.as_deref().map(path_text).transpose()?,
                ts_text(m.created_at)?,
                m.archived
            ],
        )?;
        put_projects(conn, m)
    })
}

pub fn get(conn: &Connection, id: MonoId) -> Result<Option<Mono>> {
    let row = opt(conn.query_row_and_then(
        &format!("SELECT {COLUMNS} FROM mono WHERE id = ?1"),
        params![uuid_text(id.0)],
        from_row,
    ))?;
    row.map(|m| with_projects(conn, m)).transpose()
}

pub fn list(conn: &Connection) -> Result<Vec<Mono>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM mono ORDER BY archived, name COLLATE NOCASE, id"
    ))?;
    let rows: Vec<Mono> = stmt.query_and_then([], from_row)?.collect::<Result<_>>()?;
    rows.into_iter().map(|m| with_projects(conn, m)).collect()
}

pub fn update(conn: &Connection, m: &Mono) -> Result<bool> {
    atomic(conn, || {
        let n = conn.execute(
            "UPDATE mono SET name = ?2, soul = ?3, profile = ?4, model = ?5, effort = ?6, \
             memory_dir = ?7, created_at = ?8, archived = ?9 WHERE id = ?1",
            params![
                uuid_text(m.id.0),
                m.name,
                Redacted::precise(&m.soul),
                m.profile,
                m.model,
                m.effort,
                m.memory_dir.as_deref().map(path_text).transpose()?,
                ts_text(m.created_at)?,
                m.archived
            ],
        )?;
        if n > 0 {
            put_projects(conn, m)?;
        }
        Ok(n > 0)
    })
}

pub fn delete(conn: &Connection, id: MonoId) -> Result<bool> {
    Ok(conn.execute("DELETE FROM mono WHERE id = ?1", params![uuid_text(id.0)])? > 0)
}

pub fn set_lineage(
    conn: &Connection,
    id: SessionId,
    mono: Option<MonoId>,
    parent: Option<SessionId>,
) -> Result<bool> {
    let n = conn.execute(
        "UPDATE session SET mono = ?2, parent = ?3 WHERE id = ?1",
        params![
            uuid_text(id.0),
            mono.map(|m| uuid_text(m.0)),
            parent.map(|p| uuid_text(p.0))
        ],
    )?;
    Ok(n > 0)
}

pub fn lineage(
    conn: &Connection,
    id: SessionId,
) -> Result<Option<(Option<MonoId>, Option<SessionId>)>> {
    opt(conn.query_row_and_then(
        "SELECT mono, parent FROM session WHERE id = ?1",
        params![uuid_text(id.0)],
        |row| {
            let mono = opt_uuid_col(row, 0, "session.mono")?.map(MonoId);
            Ok((mono, opt_uuid_col(row, 1, "session.parent")?.map(SessionId)))
        },
    ))
}

pub fn sessions(conn: &Connection, id: MonoId) -> Result<Vec<Listed>> {
    let mut stmt = conn.prepare(
        "SELECT id, model, title, base_branch, profile, started_at, ended_at, \
         CASE WHEN worktree_removed_at IS NULL THEN worktree END, synced_tip, synced_head, \
         CASE WHEN worktree_removed_at IS NOT NULL THEN worktree END, interrupted \
         FROM session WHERE mono = ?1 ORDER BY started_at DESC, id DESC LIMIT ?2",
    )?;
    let max = i64::try_from(LISTED_MAX).unwrap_or(i64::MAX);
    stmt.query_and_then(params![uuid_text(id.0), max], listed)?
        .collect()
}

pub fn working(conn: &Connection) -> Result<Vec<MonoId>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT mono FROM session WHERE mono IS NOT NULL AND ended_at IS NULL \
         ORDER BY mono",
    )?;
    stmt.query_and_then([], |row| uuid_col(row, 0, "session.mono").map(MonoId))?
        .collect()
}

#[cfg(test)]
mod tests;
