use rusqlite::{Connection, OptionalExtension as _, params};

use super::codec::Result;

fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn uint(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub lines: u64,
    pub seq: u64,
}

pub fn sent(conn: &Connection, session: &str, part: &str) -> Result<Sent> {
    Ok(conn
        .query_row(
            "SELECT sent, seq FROM log_out WHERE session = ?1 AND part = ?2",
            params![session, part],
            |r| {
                Ok(Sent {
                    lines: uint(r.get(0)?),
                    seq: uint(r.get(1)?),
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}

pub fn set_sent(conn: &Connection, session: &str, part: &str, s: Sent) -> Result<()> {
    conn.execute(
        "INSERT INTO log_out (session, part, sent, seq) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (session, part) DO UPDATE SET sent = excluded.sent, seq = excluded.seq",
        params![session, part, int(s.lines), int(s.seq)],
    )?;
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
pub struct Sealed {
    pub tenant: String,
    pub session: String,
    pub part: String,
    pub seq: u64,
    pub sealed: String,
    pub origin: Option<String>,
    pub at: String,
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sealed")
            .field("session", &self.session)
            .field("part", &self.part)
            .field("seq", &self.seq)
            .finish_non_exhaustive()
    }
}

pub fn put_in(conn: &Connection, s: &Sealed) -> Result<bool> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO log_in (tenant, session, part, seq, sealed, origin, at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            s.tenant,
            s.session,
            s.part,
            int(s.seq),
            s.sealed,
            s.origin,
            s.at
        ],
    )?;
    Ok(n > 0)
}

pub fn of_session(
    conn: &Connection,
    tenant: &str,
    session: &str,
    part: &str,
) -> Result<Vec<Sealed>> {
    let mut stmt = conn.prepare(
        "SELECT tenant, session, part, seq, sealed, origin, at FROM log_in \
         WHERE tenant = ?1 AND session = ?2 AND part = ?3 ORDER BY seq",
    )?;
    let rows = stmt.query_map(params![tenant, session, part], |r| {
        Ok(Sealed {
            tenant: r.get(0)?,
            session: r.get(1)?,
            part: r.get(2)?,
            seq: uint(r.get(3)?),
            sealed: r.get(4)?,
            origin: r.get(5)?,
            at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logged {
    pub session: String,
    pub cwd: Option<String>,
    pub root: Option<String>,
}

pub fn sessions_of(conn: &Connection, profile: &str) -> Result<Vec<Logged>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.worktree, r.path FROM session s LEFT JOIN repo r ON r.id = s.repo \
         WHERE s.profile_dir = ?1 AND EXISTS (SELECT 1 FROM event e WHERE e.session = s.id) \
         ORDER BY s.started_at",
    )?;
    let rows = stmt.query_map(params![profile], |r| {
        let root: Option<String> = r.get(2)?;
        let worktree: Option<String> = r.get(1)?;
        Ok(Logged {
            session: r.get(0)?,
            cwd: worktree.or_else(|| root.clone()),
            root,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
