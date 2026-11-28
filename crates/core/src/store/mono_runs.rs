use rusqlite::{Connection, Row, params};
use time::OffsetDateTime;

use super::codec::{Result, opt, opt_uuid_col, ts_col, ts_text, uuid_col, uuid_text};
use crate::domain::{MonoId, RepoId, SessionId};
use crate::redact::Redacted;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Run {
    pub id: i64,
    pub mono: MonoId,
    pub repo: Option<RepoId>,
    pub prompt: String,
    pub parent: Option<SessionId>,
    pub schedule: Option<i64>,
    pub session: Option<SessionId>,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub error: Option<String>,
}

fn run_row(row: &Row) -> Result<Run> {
    Ok(Run {
        id: row.get(0)?,
        mono: MonoId(uuid_col(row, 1, "mono_run.mono")?),
        repo: opt_uuid_col(row, 2, "mono_run.repo")?.map(RepoId),
        prompt: row.get(3)?,
        parent: opt_uuid_col(row, 4, "mono_run.parent")?.map(SessionId),
        schedule: row.get(5)?,
        session: opt_uuid_col(row, 6, "mono_run.session")?.map(SessionId),
        requested_at: ts_col(row, 7, "mono_run.requested_at")?,
        error: row.get(8)?,
    })
}

pub fn request(conn: &Connection, r: &Run) -> Result<i64> {
    super::codec::atomic(conn, || {
        conn.execute(
            "INSERT INTO mono_run (mono, repo, prompt, parent, schedule, requested_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                uuid_text(r.mono.0),
                r.repo.map(|x| uuid_text(x.0)),
                Redacted::precise(&r.prompt),
                r.parent.map(|x| uuid_text(x.0)),
                r.schedule,
                ts_text(r.requested_at)?
            ],
        )?;
        let id = conn.last_insert_rowid();
        if let Some(s) = r.schedule {
            conn.execute(
                "UPDATE mono_schedule SET last_run = ?2 WHERE id = ?1",
                params![s, ts_text(r.requested_at)?],
            )?;
        }
        Ok(id)
    })
}

pub fn run(conn: &Connection, id: i64) -> Result<Option<Run>> {
    opt(conn.query_row_and_then(
        "SELECT id, mono, repo, prompt, parent, schedule, session, requested_at, error \
         FROM mono_run WHERE id = ?1",
        params![id],
        run_row,
    ))
}

pub fn attach(conn: &Connection, id: i64, session: SessionId) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE mono_run SET session = ?2 WHERE id = ?1",
        params![id, uuid_text(session.0)],
    )? > 0)
}

pub fn fail(conn: &Connection, id: i64, why: &Redacted, at: OffsetDateTime) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE mono_run SET error = ?2, failed_at = ?3 \
         WHERE id = ?1 AND session IS NULL AND error IS NULL",
        params![id, why, ts_text(at)?],
    )? > 0)
}

pub fn expire(conn: &Connection, before: OffsetDateTime, at: OffsetDateTime) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "UPDATE mono_run SET error = 'not started in time', failed_at = ?2 \
         WHERE session IS NULL AND error IS NULL AND requested_at < ?1 RETURNING id",
    )?;
    let ids = stmt.query_map(params![ts_text(before)?, ts_text(at)?], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<Vec<i64>>>()?)
}

pub const OPEN_RUNS_MAX: usize = 4;

pub fn open_count(conn: &Connection, mono: MonoId) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM mono_run r LEFT JOIN session s ON s.id = r.session \
         WHERE r.mono = ?1 AND r.error IS NULL \
           AND (r.session IS NULL OR s.ended_at IS NULL)",
        params![uuid_text(mono.0)],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(n).unwrap_or(0))
}

#[cfg(test)]
mod tests;
