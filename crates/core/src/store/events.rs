use rusqlite::{Connection, OptionalExtension, Row, params};
use time::OffsetDateTime;

use super::codec::{Result, ts_col, ts_text, uuid_col, uuid_text};
use crate::domain::SessionId;
use crate::memory::{Hlc, RecordId};
use crate::redact::Redacted;

pub mod lines;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewEvent {
    pub session: SessionId,
    pub line: Option<u64>,
    pub parent: Option<RecordId>,
    pub kind: String,
    pub at: OffsetDateTime,
    pub body: Redacted,
    pub request_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: RecordId,
    pub parent: Option<RecordId>,
    pub session: SessionId,
    pub kind: String,
    pub at: OffsetDateTime,
    pub body: String,
    pub request_id: Option<String>,
}

const COLUMNS: &str =
    "actor, clock, parent_actor, parent_clock, session, kind, at, body, request_id";

fn clock_int(clock: u64) -> i64 {
    i64::try_from(clock).unwrap_or(i64::MAX)
}

fn wall_ms(at: OffsetDateTime) -> u64 {
    u64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

fn row(r: &Row) -> Result<Event> {
    let id = |a: usize, c: usize| -> rusqlite::Result<Option<RecordId>> {
        let actor: Option<String> = r.get(a)?;
        let clock: Option<i64> = r.get(c)?;
        Ok(actor.zip(clock).map(|(actor, clock)| RecordId {
            actor,
            clock: u64::try_from(clock).unwrap_or(0),
        }))
    };
    Ok(Event {
        id: id(0, 1)?.unwrap_or(RecordId {
            actor: String::new(),
            clock: 0,
        }),
        parent: id(2, 3)?,
        session: SessionId(uuid_col(r, 4, "event.session")?),
        kind: r.get(5)?,
        at: ts_col(r, 6, "event.at")?,
        body: r.get(7)?,
        request_id: r.get(8)?,
    })
}

pub fn append(conn: &Connection, e: &NewEvent) -> Result<Option<RecordId>> {
    let now = Hlc::new(wall_ms(e.at), 0).raw();
    let got = conn
        .query_row(
            &format!(
                "INSERT INTO event ({COLUMNS}, line, profile) \
                 SELECT a.actor, max(?1, coalesce((SELECT max(clock) FROM event \
                 WHERE actor = a.actor), -1) + 1), ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, \
                 (SELECT profile_dir FROM session WHERE id = ?4) \
                 FROM memory_actor a WHERE a.id = 1 \
                 ON CONFLICT (session, line) DO NOTHING RETURNING actor, clock"
            ),
            params![
                clock_int(now),
                e.parent.as_ref().map(|p| p.actor.clone()),
                e.parent.as_ref().map(|p| clock_int(p.clock)),
                uuid_text(e.session.0),
                e.kind,
                ts_text(e.at)?,
                e.body,
                e.request_id,
                e.line.map(clock_int),
            ],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?;
    Ok(got.map(|(actor, clock)| RecordId {
        actor,
        clock: u64::try_from(clock).unwrap_or(0),
    }))
}

pub fn last_line(conn: &Connection, session: SessionId) -> Result<Option<u64>> {
    let n: Option<i64> = conn.query_row(
        "SELECT max(line) FROM event WHERE session = ?1",
        params![uuid_text(session.0)],
        |r| r.get(0),
    )?;
    Ok(n.map(|n| u64::try_from(n).unwrap_or(0)))
}

pub fn logged_sessions(conn: &Connection) -> Result<Vec<SessionId>> {
    let mut stmt = conn.prepare("SELECT DISTINCT session FROM event ORDER BY session")?;
    let rows = stmt.query_and_then([], |r| uuid_col(r, 0, "event.session").map(SessionId))?;
    rows.collect()
}

pub fn tail(conn: &Connection, session: SessionId) -> Result<Option<u64>> {
    Ok(conn
        .query_row(
            "SELECT bytes FROM event_tail WHERE session = ?1",
            params![uuid_text(session.0)],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .map(|n| u64::try_from(n).unwrap_or(0)))
}

pub fn set_tail(conn: &Connection, session: SessionId, bytes: u64) -> Result<()> {
    conn.execute(
        "INSERT INTO event_tail (session, bytes) VALUES (?1, ?2) \
         ON CONFLICT (session) DO UPDATE SET bytes = excluded.bytes",
        params![uuid_text(session.0), clock_int(bytes)],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, id: &RecordId) -> Result<Option<Event>> {
    let sql = format!("SELECT {COLUMNS} FROM event WHERE actor = ?1 AND clock = ?2");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query_and_then(params![id.actor, clock_int(id.clock)], row)?;
    rows.next().transpose()
}

pub fn after(conn: &Connection, session: SessionId, upto: Option<&RecordId>) -> Result<Vec<Event>> {
    let (actor, clock) = upto.map_or((String::new(), -1), |u| {
        (u.actor.clone(), clock_int(u.clock))
    });
    let sql = format!(
        "SELECT {COLUMNS} FROM event WHERE session = ?1 \
         AND (clock > ?3 OR (clock = ?3 AND actor > ?2)) ORDER BY clock, actor"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_and_then(params![uuid_text(session.0), actor, clock], row)?;
    rows.collect()
}

pub fn latest(conn: &Connection, session: SessionId) -> Result<Option<RecordId>> {
    Ok(conn
        .query_row(
            "SELECT actor, clock FROM event WHERE session = ?1 \
             ORDER BY clock DESC, actor DESC LIMIT 1",
            params![uuid_text(session.0)],
            |r| {
                Ok(RecordId {
                    actor: r.get(0)?,
                    clock: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                })
            },
        )
        .optional()?)
}

pub fn upto(conn: &Connection, session: SessionId) -> Result<Option<RecordId>> {
    Ok(conn
        .query_row(
            "SELECT actor, clock FROM memory_gc_upto WHERE session = ?1",
            params![uuid_text(session.0)],
            |r| {
                Ok(RecordId {
                    actor: r.get(0)?,
                    clock: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                })
            },
        )
        .optional()?)
}

pub fn set_upto(conn: &Connection, session: SessionId, upto: &RecordId) -> Result<()> {
    conn.execute(
        "INSERT INTO memory_gc_upto (session, actor, clock) VALUES (?1, ?2, ?3) \
         ON CONFLICT (session) DO UPDATE SET actor = excluded.actor, clock = excluded.clock",
        params![uuid_text(session.0), upto.actor, clock_int(upto.clock)],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
