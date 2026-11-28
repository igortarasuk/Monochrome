use rusqlite::{Connection, OptionalExtension as _, params};
use time::OffsetDateTime;

use super::codec::{Result, atomic, ts_text, uuid_text};
use crate::domain::SkillId;
use crate::memory::RecordId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub project: String,
    pub profile: Option<String>,
    pub tenant: Option<String>,
    pub id: RecordId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of<'a> {
    Record(&'a RecordId),
    Skill(SkillId),
    Note(i64),
    Journal(i64),
}

fn key(profile: Option<&str>) -> &str {
    profile.unwrap_or_default()
}

fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Profiles that hold team-audience records or skills of their own (not received ones).
pub fn team_profiles(conn: &Connection) -> Result<Vec<Option<String>>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT profile FROM memory WHERE audience = 'team' AND origin IS NULL \
         UNION SELECT DISTINCT profile FROM skill WHERE audience = 'team' AND origin IS NULL",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn set(conn: &Connection, link: &Link, at: OffsetDateTime) -> Result<bool> {
    atomic(conn, || {
        let held: Option<(i64, String)> = conn
            .query_row(
                "SELECT clock, actor FROM project_team WHERE project = ?1 AND profile = ?2",
                params![link.project, key(link.profile.as_deref())],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let newer = held.is_none_or(|(clock, actor)| {
            (int(link.id.clock), link.id.actor.as_str()) > (clock, actor.as_str())
        });
        if !newer {
            return Ok(false);
        }
        conn.execute(
            "INSERT INTO project_team (project, profile, tenant, actor, clock, at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (project, profile) DO UPDATE SET \
             tenant = excluded.tenant, actor = excluded.actor, clock = excluded.clock, \
             at = excluded.at",
            params![
                link.project,
                key(link.profile.as_deref()),
                link.tenant,
                link.id.actor,
                int(link.id.clock),
                ts_text(at)?
            ],
        )?;
        Ok(true)
    })
}

pub fn team(conn: &Connection, project: &str, profile: Option<&str>) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT tenant FROM project_team WHERE project = ?1 AND profile = ?2",
            params![project, key(profile)],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

pub fn tenant_profiles(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut stmt =
        conn.prepare("SELECT DISTINCT tenant, profile FROM project_team WHERE tenant IS NOT NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn of_profile(conn: &Connection, profile: Option<&str>) -> Result<Vec<Link>> {
    let mut stmt = conn.prepare(
        "SELECT project, tenant, actor, clock FROM project_team \
         WHERE profile = ?1 AND tenant IS NOT NULL ORDER BY project",
    )?;
    let rows = stmt.query_map(params![key(profile)], |r| {
        let clock: i64 = r.get(3)?;
        Ok(Link {
            project: r.get(0)?,
            profile: profile.map(str::to_owned),
            tenant: r.get(1)?,
            id: RecordId {
                actor: r.get(2)?,
                clock: u64::try_from(clock).unwrap_or(0),
            },
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn profile_of(conn: &Connection, of: Of<'_>) -> Result<Option<String>> {
    let found: Option<Option<String>> = match of {
        Of::Record(id) => conn
            .query_row(
                "SELECT profile FROM memory WHERE actor = ?1 AND clock = ?2",
                params![id.actor, int(id.clock)],
                |r| r.get(0),
            )
            .optional()?,
        Of::Skill(id) => conn
            .query_row(
                "SELECT profile FROM skill WHERE id = ?1",
                params![uuid_text(id.0)],
                |r| r.get(0),
            )
            .optional()?,
        Of::Note(id) => conn
            .query_row("SELECT profile FROM note WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?,
        Of::Journal(id) => conn
            .query_row(
                "SELECT profile FROM memory_gc WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?,
    };
    Ok(found.flatten())
}

#[cfg(test)]
mod tests;
