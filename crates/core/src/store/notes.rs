use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::codec::{
    Result, atomic, enum_col, enum_text, opt_uuid_col, ts_col, ts_text, uuid_col, uuid_text,
};
use crate::domain::{RepoId, SessionId};
use crate::memory::fts_query;
use crate::redact::{Ctx, Rules, redact_text};

pub const KINDS: [&str; 7] = [
    "done", "todo", "list", "data", "analysis", "audit", "report",
];
pub const DEFAULT_KIND: &str = "note";
const KIND_MAX: usize = 40;
const TITLE_MAX: usize = 80;
const LIST_MAX: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Engineer,
    Session,
    Agent,
}

impl Source {
    pub fn word(self) -> &'static str {
        match self {
            Self::Engineer => "engineer",
            Self::Session => "session",
            Self::Agent => "agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    pub repo: RepoId,
    pub title: String,
    pub body: String,
    pub kind: String,
    pub source: Source,
    pub session: Option<SessionId>,
    pub event: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewNote {
    pub title: String,
    pub body: String,
    pub kind: String,
    pub source: Source,
    pub session: Option<SessionId>,
    pub event: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub text: String,
    pub kind: Option<String>,
}

pub fn kind_word(kind: &str) -> String {
    let k: String = kind.trim().to_lowercase().chars().take(KIND_MAX).collect();
    let k = k.trim().to_owned();
    if k.is_empty() {
        DEFAULT_KIND.to_owned()
    } else {
        k
    }
}

pub fn title_of(body: &str) -> String {
    let line = body
        .lines()
        .map(|l| {
            l.trim()
                .trim_start_matches(['#', '-', '*', '>', ' '])
                .trim()
        })
        .find(|l| !l.is_empty())
        .unwrap_or("Untitled");
    let mut t: String = line.chars().take(TITLE_MAX).collect();
    if line.chars().count() > TITLE_MAX {
        t.push('…');
    }
    t
}

const COLUMNS: &str = "id, repo, title, body, kind, source, session, event, \
                       created_at, updated_at, pinned";

fn note_of(r: &Row) -> Result<Note> {
    Ok(Note {
        id: r.get(0)?,
        repo: RepoId(uuid_col(r, 1, "note.repo")?),
        title: r.get(2)?,
        body: r.get(3)?,
        kind: r.get(4)?,
        source: enum_col(r, 5, "note.source")?,
        session: opt_uuid_col(r, 6, "note.session")?.map(SessionId),
        event: r.get(7)?,
        created_at: ts_col(r, 8, "note.created_at")?,
        updated_at: ts_col(r, 9, "note.updated_at")?,
        pinned: r.get::<_, i64>(10)? != 0,
    })
}

pub fn insert(conn: &Connection, repo: RepoId, at: OffsetDateTime, n: &NewNote) -> Result<i64> {
    let at = ts_text(at)?;
    let title = match n.title.trim() {
        "" => title_of(&n.body),
        t => t.to_owned(),
    };
    conn.execute(
        "INSERT INTO note (repo, title, body, kind, source, session, event, \
         created_at, updated_at, profile) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, \
         coalesce((SELECT profile_dir FROM session WHERE id = ?6), \
         (SELECT min(profile) FROM repo_profile WHERE repo = ?1 HAVING count(*) = 1)))",
        params![
            uuid_text(repo.0),
            redact_text(&title),
            redact_text(&n.body),
            kind_word(&redact_text(&n.kind)),
            enum_text(&n.source)?,
            n.session.map(|s| uuid_text(s.0)),
            n.event,
            at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn append(
    conn: &Connection,
    repo: RepoId,
    session: Option<SessionId>,
    kind: &str,
    text: &str,
    at: OffsetDateTime,
) -> Result<i64> {
    let n = NewNote {
        title: String::new(),
        body: text.to_owned(),
        kind: kind.to_owned(),
        source: Source::Agent,
        session,
        event: None,
    };
    insert(conn, repo, at, &n)
}

pub fn set_profile(conn: &Connection, id: i64, profile: Option<&str>) -> Result<bool> {
    let n = conn.execute(
        "UPDATE note SET profile = ?2 WHERE id = ?1",
        params![id, profile],
    )?;
    Ok(n > 0)
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Note>> {
    let found = conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM note WHERE id = ?1"),
            params![id],
            |r| Ok(note_of(r)),
        )
        .optional()?;
    found.transpose()
}

pub fn list(conn: &Connection, repo: RepoId, f: &Filter) -> Result<Vec<Note>> {
    list_as(conn, repo, &super::profiles::Profiled::Any, f)
}

pub fn list_as(
    conn: &Connection,
    repo: RepoId,
    who: &super::profiles::Profiled,
    f: &Filter,
) -> Result<Vec<Note>> {
    let rid = uuid_text(repo.0);
    let (any, profile) = (who.any(), who.profile());
    let kind = f.kind.as_deref().map(kind_word);
    let limit = i64::try_from(LIST_MAX).unwrap_or(i64::MAX);
    let mut out = match fts_query(&f.text) {
        Some(q) => {
            let mut stmt = conn.prepare(&format!(
                "SELECT {} FROM note_fts f JOIN note n ON n.id = f.rowid \
                 WHERE note_fts MATCH ?1 AND n.repo = ?2 AND (?3 IS NULL OR n.kind = ?3) \
                 AND (?5 OR n.profile IS ?6) ORDER BY f.rank, n.id DESC LIMIT ?4",
                prefixed("n.")
            ))?;
            let p = params![q, rid, kind, limit, any, profile];
            let rows = stmt.query_map(p, |r| Ok(note_of(r)))?;
            rows.map(|r| r?).collect::<Result<Vec<_>>>()?
        }
        None if !f.text.trim().is_empty() => Vec::new(),
        None => {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM note WHERE repo = ?1 AND (?2 IS NULL OR kind = ?2) \
                 AND (?4 OR profile IS ?5) ORDER BY updated_at DESC, id DESC LIMIT ?3"
            ))?;
            let p = params![rid, kind, limit, any, profile];
            let rows = stmt.query_map(p, |r| Ok(note_of(r)))?;
            rows.map(|r| r?).collect::<Result<Vec<_>>>()?
        }
    };
    out.sort_by_key(|n| !n.pinned);
    Ok(out)
}

fn prefixed(p: &str) -> String {
    COLUMNS
        .split(',')
        .map(|c| format!("{p}{}", c.trim()))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn kinds(conn: &Connection, repo: RepoId) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT DISTINCT kind FROM note WHERE repo = ?1 ORDER BY kind")?;
    let used = stmt
        .query_map(params![uuid_text(repo.0)], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out: Vec<String> = KINDS.iter().map(|k| (*k).to_owned()).collect();
    out.extend(used.into_iter().filter(|k| !KINDS.contains(&k.as_str())));
    Ok(out)
}

pub fn edit(
    conn: &Connection,
    id: i64,
    title: &str,
    body: &str,
    kind: &str,
    at: OffsetDateTime,
) -> Result<bool> {
    let title = match title.trim() {
        "" => title_of(body),
        t => t.to_owned(),
    };
    let n = conn.execute(
        "UPDATE note SET title = ?2, body = ?3, kind = ?4, updated_at = ?5 WHERE id = ?1",
        params![
            id,
            redact_text(&title),
            redact_text(body),
            kind_word(&redact_text(kind)),
            ts_text(at)?
        ],
    )?;
    Ok(n > 0)
}

pub fn set_pinned(conn: &Connection, id: i64, pinned: bool) -> Result<bool> {
    let n = conn.execute(
        "UPDATE note SET pinned = ?2 WHERE id = ?1",
        params![id, i64::from(pinned)],
    )?;
    Ok(n > 0)
}

pub(crate) fn masked(rules: &Rules, text: &str) -> String {
    rules.apply(text, &Ctx::archive()).text
}

pub fn remask(conn: &Connection, rules: &Rules) -> Result<usize> {
    let changed = atomic(conn, || -> Result<_> {
        let mut read = conn.prepare("SELECT id, title, body FROM note")?;
        let rows = read
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut write = conn.prepare("UPDATE note SET title = ?2, body = ?3 WHERE id = ?1")?;
        let mut changed = 0;
        for (id, title, body) in rows {
            let (t, b) = (masked(rules, &title), masked(rules, &body));
            if t != title || b != body {
                changed += write.execute(params![id, t, b])?;
            }
        }
        Ok(changed)
    })?;
    if changed > 0 {
        rebuild_index(conn, "note_fts")?;
    }
    Ok(changed)
}

pub fn remask_all(conn: &Connection, rules: &Rules) -> Result<(usize, usize)> {
    let before: bool = conn.query_row("PRAGMA secure_delete", [], |r| r.get(0))?;
    conn.pragma_update(None, "secure_delete", true)?;
    let done = (|| -> Result<(usize, usize)> {
        let n = remask(conn, rules)?;
        let m = super::memory::remask(conn, rules)?;
        if n + m > 0 {
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        }
        Ok((n, m))
    })();
    let restored = conn.pragma_update(None, "secure_delete", before);
    let counts = done?;
    restored?;
    Ok(counts)
}

pub(crate) fn rebuild_index(conn: &Connection, fts: &str) -> Result<()> {
    conn.execute_batch(&format!(
        "INSERT INTO {fts}({fts}) VALUES ('rebuild'); INSERT INTO {fts}({fts}) VALUES ('optimize');"
    ))?;
    Ok(())
}

pub fn delete(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM note WHERE id = ?1", params![id])? > 0)
}

#[cfg(test)]
pub(crate) mod tests;
