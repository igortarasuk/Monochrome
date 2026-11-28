use rusqlite::{Connection, OptionalExtension as _, params};
use time::OffsetDateTime;

use super::codec::{Result, atomic, ts_text, uuid_text};
use crate::domain::{RepoId, Skill};
use crate::memory::{Hlc, Kind, RecordId};
use crate::redact::Redacted;

fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn uint(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

fn wall_ms(at: OffsetDateTime) -> u64 {
    u64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Out {
    pub tenant: String,
    pub item_kind: String,
    pub item_key: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shared {
    pub id: RecordId,
    pub tenant: String,
    pub item_kind: String,
    pub item_key: String,
    pub body: String,
    pub at: String,
    pub retracted: bool,
}

pub fn actor(conn: &Connection) -> Result<String> {
    Ok(
        conn.query_row("SELECT actor FROM memory_actor WHERE id = 1", [], |r| {
            r.get(0)
        })?,
    )
}

pub fn record_out(conn: &Connection, out: &Out, at: OffsetDateTime) -> Result<RecordId> {
    atomic(conn, || {
        let me = actor(conn)?;
        let last: Option<i64> = conn.query_row(
            "SELECT max(c) FROM (SELECT max(clock) AS c FROM event WHERE actor = ?1 \
             UNION ALL SELECT max(clock) FROM share WHERE actor = ?1 \
             UNION ALL SELECT max(clock) FROM project_team)",
            params![me],
            |r| r.get(0),
        )?;
        let clock = Hlc::tick(last.map(|c| Hlc::from_raw(uint(c))), wall_ms(at)).raw();
        conn.execute(
            "INSERT INTO share (tenant, item_kind, item_key, actor, clock, body, at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                out.tenant,
                out.item_kind,
                out.item_key,
                me,
                int(clock),
                out.body,
                ts_text(at)?
            ],
        )?;
        Ok(RecordId { actor: me, clock })
    })
}

pub fn shared(conn: &Connection) -> Result<Vec<Shared>> {
    rows_of(conn, "1 = 1", &[])
}

pub fn live_out(conn: &Connection, item_kind: &str, item_key: &str) -> Result<Vec<Shared>> {
    rows_of(
        conn,
        "item_kind = ?1 AND item_key = ?2 AND retracted_at IS NULL",
        &[&item_kind, &item_key],
    )
}

fn rows_of(conn: &Connection, filter: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Shared>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT actor, clock, tenant, item_kind, item_key, body, at, retracted_at IS NOT NULL \
         FROM share WHERE {filter} ORDER BY id"
    ))?;
    let rows = stmt.query_map(args, |r| {
        Ok(Shared {
            id: RecordId {
                actor: r.get(0)?,
                clock: uint(r.get(1)?),
            },
            tenant: r.get(2)?,
            item_kind: r.get(3)?,
            item_key: r.get(4)?,
            body: r.get(5)?,
            at: r.get(6)?,
            retracted: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn retract_out(conn: &Connection, id: &RecordId, at: OffsetDateTime) -> Result<Option<String>> {
    let tenant: Option<String> = conn
        .query_row(
            "UPDATE share SET retracted_at = ?3 WHERE actor = ?1 AND clock = ?2 \
             AND retracted_at IS NULL RETURNING tenant",
            params![id.actor, int(id.clock), ts_text(at)?],
            |r| r.get(0),
        )
        .optional()?;
    Ok(tenant)
}

pub fn cursor(conn: &Connection, place: &str) -> Result<i64> {
    Ok(conn
        .query_row(
            "SELECT seq FROM share_cursor WHERE place = ?1",
            params![place],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

pub fn set_cursor(conn: &Connection, place: &str, seq: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO share_cursor (place, seq) VALUES (?1, ?2) \
         ON CONFLICT (place) DO UPDATE SET seq = excluded.seq",
        params![place, seq],
    )?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incoming {
    pub share: RecordId,
    pub tenant: String,
    pub origin: Option<String>,
    pub profile: Option<String>,
    pub at: OffsetDateTime,
}

fn seen(conn: &Connection, share: &RecordId) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM share_in WHERE actor = ?1 AND clock = ?2",
            params![share.actor, int(share.clock)],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn note_in(conn: &Connection, inc: &Incoming, kind: &str, key: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO share_in (actor, clock, tenant, item_kind, item_key, origin, at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            inc.share.actor,
            int(inc.share.clock),
            inc.tenant,
            kind,
            key,
            inc.origin,
            ts_text(inc.at)?
        ],
    )?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InRecord {
    pub id: RecordId,
    pub kind: Kind,
    pub text: Redacted,
    pub paths: Vec<String>,
}

pub fn import_record(
    conn: &Connection,
    inc: &Incoming,
    repo: RepoId,
    r: &InRecord,
) -> Result<bool> {
    atomic(conn, || {
        if seen(conn, &inc.share)? {
            return Ok(false);
        }
        let n = conn.execute(
            "INSERT OR IGNORE INTO memory (actor, clock, repo, kind, source, text, created_at, \
             profile, tenant, origin) VALUES (?1, ?2, ?3, ?4, 'agent', ?5, ?6, ?7, ?8, ?9)",
            params![
                r.id.actor,
                int(r.id.clock),
                uuid_text(repo.0),
                r.kind.as_str(),
                r.text,
                ts_text(inc.at)?,
                inc.profile,
                inc.tenant,
                inc.origin
            ],
        )?;
        if n > 0 {
            let seq = conn.last_insert_rowid();
            for p in &r.paths {
                conn.execute(
                    "INSERT OR IGNORE INTO memory_link (memory, path, blob) VALUES (?1, ?2, NULL)",
                    params![seq, p],
                )?;
            }
        }
        note_in(conn, inc, "record", &r.id.to_string())?;
        Ok(n > 0)
    })
}

fn skill_owner(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT actor FROM share_in WHERE item_kind = 'skill' AND item_key = ?1 \
             ORDER BY rowid LIMIT 1",
            params![key],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn import_skill(conn: &Connection, inc: &Incoming, k: &Skill) -> Result<bool> {
    atomic(conn, || {
        if seen(conn, &inc.share)? {
            return Ok(false);
        }
        if skill_owner(conn, &uuid_text(k.id.0))?.is_some_and(|o| o != inc.share.actor) {
            return Ok(false);
        }
        let n = conn.execute(
            "INSERT OR IGNORE INTO skill (id, repo, name, body, sources, stale, updated_at, \
             profile, tenant, origin) VALUES (?1, ?2, ?3, ?4, '[]', 0, ?5, ?6, ?7, ?8) \
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, body = excluded.body, \
             updated_at = excluded.updated_at, tenant = excluded.tenant, \
             origin = excluded.origin WHERE skill.origin IS NOT NULL",
            params![
                uuid_text(k.id.0),
                k.repo.map(|r| uuid_text(r.0)),
                k.name,
                Redacted::precise(&k.body),
                ts_text(inc.at)?,
                inc.profile,
                inc.tenant,
                inc.origin
            ],
        )?;
        note_in(conn, inc, "skill", &uuid_text(k.id.0))?;
        Ok(n > 0)
    })
}

pub fn import_note(
    conn: &Connection,
    inc: &Incoming,
    repo: RepoId,
    (kind, title, body): (&Redacted, &Redacted, &Redacted),
) -> Result<bool> {
    atomic(conn, || {
        if seen(conn, &inc.share)? {
            return Ok(false);
        }
        let at = ts_text(inc.at)?;
        conn.execute(
            "INSERT INTO note (repo, title, body, kind, source, event, created_at, updated_at, \
             profile, tenant, origin) VALUES (?1, ?2, ?3, ?4, 'agent', ?5, ?6, ?6, ?7, ?8, ?9)",
            params![
                uuid_text(repo.0),
                title,
                body,
                kind,
                format!("share:{}", inc.share),
                at,
                inc.profile,
                inc.tenant,
                inc.origin
            ],
        )?;
        let id = conn.last_insert_rowid();
        note_in(conn, inc, "note", &id.to_string())?;
        Ok(true)
    })
}

pub fn retract_in(conn: &Connection, by: &Incoming, share: &RecordId) -> Result<bool> {
    if by.share.actor != share.actor {
        return Ok(false);
    }
    atomic(conn, || {
        let found: Option<(String, String)> = conn
            .query_row(
                "UPDATE share_in SET retracted_at = ?4 WHERE actor = ?1 AND clock = ?2 \
                 AND tenant = ?3 AND retracted_at IS NULL RETURNING item_kind, item_key",
                params![share.actor, int(share.clock), by.tenant, ts_text(by.at)?],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((kind, key)) = found else {
            return Ok(false);
        };
        match kind.as_str() {
            "record" => {
                if let Some(id) = RecordId::parse(&key) {
                    conn.execute(
                        "DELETE FROM memory WHERE actor = ?1 AND clock = ?2 AND origin IS NOT NULL",
                        params![id.actor, int(id.clock)],
                    )?;
                }
            }
            "skill" => {
                conn.execute(
                    "DELETE FROM skill WHERE id = ?1 AND origin IS NOT NULL AND NOT EXISTS \
                     (SELECT 1 FROM share_in WHERE item_kind = 'skill' AND item_key = ?1 \
                     AND retracted_at IS NULL)",
                    params![key],
                )?;
            }
            _ => {
                conn.execute(
                    "DELETE FROM note WHERE id = ?1 AND origin IS NOT NULL",
                    params![key.parse::<i64>().unwrap_or(-1)],
                )?;
            }
        }
        Ok(true)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSession {
    pub tenant: String,
    pub session: String,
    pub origin: Option<String>,
    pub state: String,
    pub at: String,
}

pub fn remote_session(conn: &Connection, s: &RemoteSession) -> Result<()> {
    conn.execute(
        "INSERT INTO remote_session (tenant, session, origin, state, at) VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT (tenant, session) DO UPDATE SET origin = excluded.origin, \
         state = excluded.state, at = excluded.at",
        params![s.tenant, s.session, s.origin, s.state, s.at],
    )?;
    Ok(())
}

pub fn remote_sessions(conn: &Connection) -> Result<Vec<RemoteSession>> {
    let mut stmt = conn.prepare(
        "SELECT tenant, session, origin, state, at FROM remote_session ORDER BY at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(RemoteSession {
            tenant: r.get(0)?,
            session: r.get(1)?,
            origin: r.get(2)?,
            state: r.get(3)?,
            at: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests;
