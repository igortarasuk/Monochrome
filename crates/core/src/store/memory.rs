use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Row, params};
use time::OffsetDateTime;

use super::codec::{
    Result, atomic, enum_col, enum_text, opt_uuid_col, ts_col, ts_text, uuid_col, uuid_text,
};
use super::profiles::Profiled;
use crate::domain::{RepoId, SessionId, TaskId};
use crate::memory::{
    Audience, Clock, CoChange, Draft, Evidence, Kind, Link, Record, RecordId, Signals, Source,
    fts_query, fuse,
};

pub fn clock(conn: &Connection) -> Result<Clock> {
    let (actor, next): (String, i64) = conn.query_row(
        "SELECT actor, clock FROM memory_actor WHERE id = 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(Clock::seeded(actor, u64::try_from(next).unwrap_or(0)))
}

fn clock_int(id: &RecordId) -> i64 {
    i64::try_from(id.clock).unwrap_or(i64::MAX)
}

fn reserve(conn: &Connection, n: usize) -> Result<Clock> {
    let n = i64::try_from(n).unwrap_or(i64::MAX);
    let (actor, end): (String, i64) = conn.query_row(
        "UPDATE memory_actor SET clock = clock + ?1 WHERE id = 1 RETURNING actor, clock",
        params![n],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(Clock::seeded(actor, u64::try_from(end - n).unwrap_or(0)))
}

pub fn insert(
    conn: &Connection,
    repo: RepoId,
    at: OffsetDateTime,
    drafts: &[Draft],
) -> Result<Vec<RecordId>> {
    let at = ts_text(at)?;
    atomic(conn, || {
        insert_all(conn, repo, &at, drafts, &mut BTreeMap::new())
    })
}

fn insert_all(
    conn: &Connection,
    repo: RepoId,
    at: &str,
    drafts: &[Draft],
    names: &mut BTreeMap<RecordId, RecordId>,
) -> Result<Vec<RecordId>> {
    let mut rec = conn.prepare(
        "INSERT INTO memory (actor, clock, parent_actor, parent_clock, repo, session, \
         kind, source, text, created_at, profile, audience) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, \
         coalesce((SELECT profile_dir FROM session WHERE id = ?6), \
         (SELECT min(profile) FROM repo_profile WHERE repo = ?5 HAVING count(*) = 1)), \
         (SELECT audience FROM memory WHERE actor = ?3 AND clock = ?4))",
    )?;
    let mut link = conn
        .prepare("INSERT OR REPLACE INTO memory_link (memory, path, blob) VALUES (?1, ?2, ?3)")?;
    let mut ev = conn.prepare(
        "INSERT INTO memory_evidence (memory, ord, event, excerpt, actor, clock) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    let mut clock = reserve(conn, drafts.len())?;
    let mut ids = Vec::with_capacity(drafts.len());
    for d in drafts {
        let id = clock.tick();
        names.insert(d.id.clone(), id.clone());
        let parent = d
            .parent
            .as_ref()
            .map(|p| names.get(p).cloned().unwrap_or_else(|| p.clone()));
        rec.execute(params![
            id.actor,
            clock_int(&id),
            parent.as_ref().map(|p| p.actor.clone()),
            parent.as_ref().map(clock_int),
            uuid_text(repo.0),
            d.session.map(|s| uuid_text(s.0)),
            enum_text(&d.kind)?,
            enum_text(&d.source)?,
            d.text,
            at,
        ])?;
        let seq = conn.last_insert_rowid();
        for l in &d.links {
            link.execute(params![seq, l.path, l.blob])?;
        }
        for (i, e) in d.evidence.iter().enumerate() {
            let cause = RecordId::parse(&e.event);
            ev.execute(params![
                seq,
                i64::try_from(i).unwrap_or(i64::MAX),
                e.event,
                e.excerpt,
                cause.as_ref().map(|c| c.actor.clone()),
                cause.as_ref().map(clock_int),
            ])?;
        }
        ids.push(id);
    }
    Ok(ids)
}

pub fn replace_cochange(
    conn: &Connection,
    repo: RepoId,
    session: SessionId,
    pairs: &BTreeMap<CoChange, u32>,
) -> Result<()> {
    let (rid, sid) = (uuid_text(repo.0), uuid_text(session.0));
    atomic(conn, || {
        conn.execute(
            "DELETE FROM memory_cochange WHERE repo = ?1 AND session = ?2",
            params![rid, sid],
        )?;
        let mut put = conn.prepare(
            "INSERT INTO memory_cochange (repo, session, a, b, turns) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (p, n) in pairs {
            put.execute(params![rid, sid, p.a, p.b, n])?;
        }
        Ok(())
    })
}

pub fn insert_for_task(
    conn: &Connection,
    repo: RepoId,
    task: TaskId,
    at: OffsetDateTime,
    draft: &Draft,
) -> Result<RecordId> {
    let at = ts_text(at)?;
    atomic(conn, || {
        let ids = insert_all(
            conn,
            repo,
            &at,
            std::slice::from_ref(draft),
            &mut BTreeMap::new(),
        )?;
        let id = ids
            .into_iter()
            .next()
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        link_task(conn, &id, task)?;
        Ok(id)
    })
}

pub fn link_task(conn: &Connection, id: &RecordId, task: TaskId) -> Result<bool> {
    let n = conn.execute(
        "UPDATE memory SET task = ?3 WHERE actor = ?1 AND clock = ?2",
        params![id.actor, clock_int(id), uuid_text(task.0)],
    )?;
    Ok(n > 0)
}

pub fn for_task(conn: &Connection, task: TaskId) -> Result<Vec<Record>> {
    let sql = format!("SELECT {COLUMNS} FROM memory WHERE task = ?1 ORDER BY clock, seq");
    Ok(records(conn, &sql, params![uuid_text(task.0)])?
        .into_iter()
        .map(|(_, r)| r)
        .collect())
}

const COLUMNS: &str = "seq, actor, clock, parent_actor, parent_clock, repo, session, kind, \
                       source, text, created_at, pinned, uses, stale";

fn id_of(row: &Row, actor: usize, clock: usize) -> Result<Option<RecordId>> {
    let a: Option<String> = row.get(actor)?;
    let c: Option<i64> = row.get(clock)?;
    Ok(a.zip(c).map(|(actor, c)| RecordId {
        actor,
        clock: u64::try_from(c).unwrap_or(0),
    }))
}

fn from_row(row: &Row) -> Result<(i64, Record)> {
    let id = id_of(row, 1, 2)?.unwrap_or_else(|| RecordId {
        actor: String::new(),
        clock: 0,
    });
    Ok((
        row.get(0)?,
        Record {
            id,
            parent: id_of(row, 3, 4)?,
            repo: RepoId(uuid_col(row, 5, "memory.repo")?),
            session: opt_uuid_col(row, 6, "memory.session")?.map(SessionId),
            kind: enum_col(row, 7, "memory.kind")?,
            source: enum_col(row, 8, "memory.source")?,
            text: row.get(9)?,
            created_at: ts_col(row, 10, "memory.created_at")?,
            pinned: row.get(11)?,
            uses: row.get(12)?,
            stale: row.get(13)?,
            links: Vec::new(),
        },
    ))
}

fn links_of(conn: &Connection, seq: i64) -> Result<Vec<Link>> {
    let mut stmt =
        conn.prepare("SELECT path, blob FROM memory_link WHERE memory = ?1 ORDER BY path")?;
    let rows = stmt.query_map(params![seq], |r| {
        Ok(Link {
            path: r.get(0)?,
            blob: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn records(conn: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<Vec<(i64, Record)>> {
    let mut stmt = conn.prepare(sql)?;
    let rows: Vec<(i64, Record)> = stmt.query_and_then(p, from_row)?.collect::<Result<_>>()?;
    rows.into_iter()
        .map(|(seq, mut r)| {
            r.links = links_of(conn, seq)?;
            Ok((seq, r))
        })
        .collect()
}

pub fn list(conn: &Connection, repo: RepoId) -> Result<Vec<Record>> {
    list_as(conn, repo, &Profiled::Any)
}

pub fn list_as(conn: &Connection, repo: RepoId, who: &Profiled) -> Result<Vec<Record>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM memory WHERE repo = ?1 AND (?2 OR profile IS ?3) \
         ORDER BY pinned DESC, clock DESC, seq DESC"
    );
    Ok(records(
        conn,
        &sql,
        params![uuid_text(repo.0), who.any(), who.profile()],
    )?
    .into_iter()
    .map(|(_, r)| r)
    .collect())
}

fn seq_of(conn: &Connection, id: &RecordId) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT seq FROM memory WHERE actor = ?1 AND clock = ?2",
            params![id.actor, clock_int(id)],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn get(conn: &Connection, id: &RecordId) -> Result<Option<Record>> {
    let sql = format!("SELECT {COLUMNS} FROM memory WHERE actor = ?1 AND clock = ?2");
    Ok(records(conn, &sql, params![id.actor, clock_int(id)])?
        .pop()
        .map(|(_, r)| r))
}

pub fn evidence(conn: &Connection, id: &RecordId) -> Result<Vec<Evidence>> {
    let Some(seq) = seq_of(conn, id)? else {
        return Ok(Vec::new());
    };
    let mut stmt =
        conn.prepare("SELECT event, excerpt FROM memory_evidence WHERE memory = ?1 ORDER BY ord")?;
    let rows = stmt.query_map(params![seq], |r| {
        Ok(Evidence {
            event: r.get(0)?,
            excerpt: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn evidenced_by(conn: &Connection, event: &RecordId) -> Result<Vec<RecordId>> {
    let mut stmt = conn.prepare(
        "SELECT m.actor, m.clock FROM memory_evidence e JOIN memory m ON m.seq = e.memory \
         WHERE e.actor = ?1 AND e.clock = ?2 ORDER BY m.clock, m.actor",
    )?;
    let rows = stmt.query_map(params![event.actor, clock_int(event)], |r| {
        Ok(RecordId {
            actor: r.get(0)?,
            clock: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn set_pinned(conn: &Connection, id: &RecordId, pinned: bool) -> Result<bool> {
    let n = conn.execute(
        "UPDATE memory SET pinned = ?3 WHERE actor = ?1 AND clock = ?2",
        params![id.actor, clock_int(id), pinned],
    )?;
    Ok(n > 0)
}

pub fn set_audience(conn: &Connection, id: &RecordId, to: Audience) -> Result<bool> {
    let n = conn.execute(
        "UPDATE memory SET audience = ?3 WHERE actor = ?1 AND clock = ?2",
        params![id.actor, clock_int(id), to.as_str()],
    )?;
    Ok(n > 0)
}

pub fn audience(conn: &Connection, id: &RecordId) -> Result<Option<Audience>> {
    let word: Option<Option<String>> = conn
        .query_row(
            "SELECT audience FROM memory WHERE actor = ?1 AND clock = ?2",
            params![id.actor, clock_int(id)],
            |r| r.get(0),
        )
        .optional()?;
    Ok(word.flatten().as_deref().and_then(Audience::parse))
}

pub fn for_team(conn: &Connection, profile: Option<&str>) -> Result<Vec<RecordId>> {
    let mut stmt = conn.prepare(
        "SELECT actor, clock FROM memory WHERE audience = 'team' AND origin IS NULL \
         AND profile IS ?1 ORDER BY seq",
    )?;
    let rows = stmt.query_map(params![profile], |r| {
        Ok(RecordId {
            actor: r.get(0)?,
            clock: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn delete(conn: &Connection, id: &RecordId) -> Result<bool> {
    let n = conn.execute(
        "DELETE FROM memory WHERE actor = ?1 AND clock = ?2",
        params![id.actor, clock_int(id)],
    )?;
    Ok(n > 0)
}

pub fn apply_pass(
    conn: &Connection,
    repo: RepoId,
    session: SessionId,
    at: OffsetDateTime,
    (drafts, gone): (&[Draft], &[RecordId]),
    removed: &str,
) -> Result<Vec<RecordId>> {
    let at = ts_text(at)?;
    atomic(conn, || {
        let mut carried = Vec::new();
        for (ix, d) in drafts.iter().enumerate() {
            let Some(old) = d.parent.as_ref().filter(|p| gone.contains(p)) else {
                continue;
            };
            let kept: Option<(bool, i64, Option<String>)> = conn
                .query_row(
                    "SELECT pinned, uses, audience FROM memory WHERE actor = ?1 AND clock = ?2",
                    params![old.actor, clock_int(old)],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            carried.extend(kept.map(|(p, u, a)| (ix, p, u, a)));
        }
        for id in gone {
            delete(conn, id)?;
        }
        let ids = insert_all(conn, repo, &at, drafts, &mut BTreeMap::new())?;
        for (ix, pinned, uses, audience) in carried {
            conn.execute(
                "UPDATE memory SET pinned = ?3, uses = ?4, audience = ?5 \
                 WHERE actor = ?1 AND clock = ?2",
                params![ids[ix].actor, clock_int(&ids[ix]), pinned, uses, audience],
            )?;
        }
        let added: Vec<String> = ids.iter().map(ToString::to_string).collect();
        conn.execute(
            "INSERT INTO memory_gc (repo, session, at, added, removed, profile) \
             VALUES (?1, ?2, ?3, ?4, ?5, (SELECT profile_dir FROM session WHERE id = ?2))",
            params![
                uuid_text(repo.0),
                uuid_text(session.0),
                at,
                serde_json::to_string(&added).unwrap_or_default(),
                removed
            ],
        )?;
        Ok(ids)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pass {
    pub id: i64,
    pub session: Option<SessionId>,
    pub at: OffsetDateTime,
    pub added: Vec<RecordId>,
    pub removed: String,
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
pub struct Gone {
    #[serde(default)]
    pub id: String,
    pub kind: Kind,
    pub text: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    pub source: Source,
}

impl Pass {
    pub fn gone(&self) -> Vec<Gone> {
        serde_json::from_str(&self.removed).unwrap_or_default()
    }
}

pub fn passes(conn: &Connection, repo: RepoId, limit: usize) -> Result<Vec<Pass>> {
    passes_as(conn, repo, &Profiled::Any, limit)
}

pub fn passes_as(
    conn: &Connection,
    repo: RepoId,
    who: &Profiled,
    limit: usize,
) -> Result<Vec<Pass>> {
    let mut stmt = conn.prepare(
        "SELECT id, session, at, added, removed FROM memory_gc \
         WHERE repo = ?1 AND (?3 OR profile IS ?4) ORDER BY id DESC LIMIT ?2",
    )?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let p = params![uuid_text(repo.0), limit, who.any(), who.profile()];
    let rows = stmt.query_and_then(p, |r| {
        let added: String = r.get(3)?;
        let added: Vec<String> = serde_json::from_str(&added).unwrap_or_default();
        Ok(Pass {
            id: r.get(0)?,
            session: opt_uuid_col(r, 1, "memory_gc.session")?.map(SessionId),
            at: ts_col(r, 2, "memory_gc.at")?,
            added: added.iter().filter_map(|a| RecordId::parse(a)).collect(),
            removed: r.get(4)?,
        })
    })?;
    rows.collect()
}

pub fn pass(conn: &Connection, id: i64) -> Result<Option<(RepoId, Pass)>> {
    let mut stmt =
        conn.prepare("SELECT repo, session, at, added, removed FROM memory_gc WHERE id = ?1")?;
    let mut rows = stmt.query_and_then(params![id], |r| {
        let added: String = r.get(3)?;
        let added: Vec<String> = serde_json::from_str(&added).unwrap_or_default();
        Ok((
            RepoId(uuid_col(r, 0, "memory_gc.repo")?),
            Pass {
                id,
                session: opt_uuid_col(r, 1, "memory_gc.session")?.map(SessionId),
                at: ts_col(r, 2, "memory_gc.at")?,
                added: added.iter().filter_map(|a| RecordId::parse(a)).collect(),
                removed: r.get(4)?,
            },
        ))
    })?;
    rows.next().transpose()
}

pub fn undo_pass(
    conn: &Connection,
    repo: RepoId,
    pass: &Pass,
    at: OffsetDateTime,
    (restore, pins): (&[Draft], &[bool]),
) -> Result<bool> {
    let at = ts_text(at)?;
    atomic(conn, || {
        let n = conn.execute(
            "DELETE FROM memory_gc WHERE id = ?1 AND repo = ?2",
            params![pass.id, uuid_text(repo.0)],
        )?;
        if n == 0 {
            return Ok(false);
        }
        for id in &pass.added {
            delete(conn, id)?;
        }
        let ids = insert_all(conn, repo, &at, restore, &mut BTreeMap::new())?;
        for (id, pinned) in ids.iter().zip(pins) {
            if *pinned {
                set_pinned(conn, id, true)?;
            }
        }
        Ok(true)
    })
}

pub fn remask(conn: &Connection, rules: &crate::redact::Rules) -> Result<usize> {
    use super::notes::{masked, rebuild_index};
    let (changed, evidence) = atomic(conn, || -> Result<_> {
        let mut read = conn.prepare("SELECT seq, text FROM memory")?;
        let rows = read
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut write = conn.prepare("UPDATE memory SET text = ?2 WHERE seq = ?1")?;
        let mut changed = 0;
        for (seq, text) in rows {
            let t = masked(rules, &text);
            if t != text {
                changed += write.execute(params![seq, t])?;
            }
        }
        let mut read = conn.prepare("SELECT memory, ord, excerpt FROM memory_evidence")?;
        let rows = read
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut write =
            conn.prepare("UPDATE memory_evidence SET excerpt = ?3 WHERE memory = ?1 AND ord = ?2")?;
        let mut evidence = 0;
        for (memory, ord, excerpt) in rows {
            let e = masked(rules, &excerpt);
            if e != excerpt {
                evidence += write.execute(params![memory, ord, e])?;
            }
        }
        Ok((changed, evidence))
    })?;
    if changed > 0 {
        rebuild_index(conn, "memory_fts")?;
    }
    Ok(changed + evidence)
}
pub fn bump_uses(conn: &Connection, ids: &[RecordId]) -> Result<()> {
    let mut stmt =
        conn.prepare("UPDATE memory SET uses = uses + 1 WHERE actor = ?1 AND clock = ?2")?;
    for id in ids {
        stmt.execute(params![id.actor, clock_int(id)])?;
    }
    Ok(())
}

pub fn linked_paths(conn: &Connection, repo: RepoId) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT l.path FROM memory_link l JOIN memory m ON m.seq = l.memory \
         WHERE m.repo = ?1 ORDER BY l.path",
    )?;
    let rows = stmt.query_map(params![uuid_text(repo.0)], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn mark_stale(
    conn: &Connection,
    repo: RepoId,
    current: &BTreeMap<String, Option<String>>,
) -> Result<usize> {
    let mut stmt = conn.prepare(
        "SELECT m.seq, m.stale, l.path, l.blob FROM memory m \
         JOIN memory_link l ON l.memory = m.seq WHERE m.repo = ?1",
    )?;
    let mut seen: BTreeMap<i64, (bool, Option<bool>)> = BTreeMap::new();
    let rows = stmt.query_map(params![uuid_text(repo.0)], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, bool>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    for row in rows {
        let (seq, was, path, blob) = row?;
        let entry = seen.entry(seq).or_insert((was, None));
        if let Some(now) = current.get(&path) {
            entry.1 = Some(entry.1.unwrap_or(false) || *now != blob);
        }
    }
    let mut set = conn.prepare("UPDATE memory SET stale = ?2 WHERE seq = ?1")?;
    let mut changed = 0;
    for (seq, (was, known)) in seen {
        let now = known.unwrap_or(was);
        if was != now {
            set.execute(params![seq, now])?;
            changed += 1;
        }
    }
    Ok(changed)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub paths: Vec<String>,
    pub limit: usize,
    pub fresh_only: bool,
}

const PARTNERS_PER_PATH: usize = 2;
const PARTNERS_MAX: usize = 6;

pub fn recall(conn: &Connection, repo: RepoId, q: &Query) -> Result<Vec<Record>> {
    recall_as(conn, repo, &Profiled::Any, q)
}

pub fn recall_as(
    conn: &Connection,
    repo: RepoId,
    who: &Profiled,
    q: &Query,
) -> Result<Vec<Record>> {
    recall_near(conn, repo, (who, q), None)
}

pub const NEAR_TOP: usize = 50;

#[derive(Clone, Copy, Debug)]
pub struct Near<'a> {
    pub tag: &'a str,
    pub query: &'a [f32],
}

fn near_hits(conn: &Connection, repo: RepoId, near: Option<Near<'_>>) -> Result<Vec<i64>> {
    use super::vectors::{Kind as VecKind, Sqlite, VectorIndex as _};
    let Some(n) = near else {
        return Ok(Vec::new());
    };
    Ok(Sqlite(conn)
        .nearest(n.tag, (VecKind::Record, repo), n.query, NEAR_TOP)?
        .into_iter()
        .filter(|(_, score)| *score > 0.0)
        .map(|(id, _)| id)
        .collect())
}

pub fn recall_near(
    conn: &Connection,
    repo: RepoId,
    (who, q): (&Profiled, &Query),
    near: Option<Near<'_>>,
) -> Result<Vec<Record>> {
    let rid = uuid_text(repo.0);
    let all = records(
        conn,
        &format!("SELECT {COLUMNS} FROM memory WHERE repo = ?1 AND (?2 OR profile IS ?3)"),
        params![rid, who.any(), who.profile()],
    )?;
    let usable: BTreeMap<i64, Record> = all
        .into_iter()
        .filter(|(_, r)| !(q.fresh_only && r.stale))
        .collect();
    let mut s = Signals {
        fts: fts_hits(conn, &rid, &q.text)?,
        vector: near_hits(conn, repo, near)?,
        paths: by_paths(conn, &rid, &q.paths)?,
        cochange: by_paths(conn, &rid, &partners(conn, &rid, &q.paths)?)?,
        ..Signals::default()
    };
    let browse = q.text.trim().is_empty() && q.paths.is_empty();
    let mut newest: Vec<(&i64, &Record)> = usable.iter().collect();
    newest.sort_by(|x, y| y.1.id.clock.cmp(&x.1.id.clock).then(y.0.cmp(x.0)));
    s.recency = newest.iter().map(|(k, _)| **k).collect();
    s.pinned = newest
        .iter()
        .filter(|(_, r)| r.pinned)
        .map(|(k, _)| **k)
        .collect();
    if browse {
        s.fts.clone_from(&s.recency);
    }
    let mut used = newest.clone();
    used.sort_by(|x, y| y.1.uses.cmp(&x.1.uses).then(y.0.cmp(x.0)));
    s.uses = used.iter().map(|(k, _)| **k).collect();
    for list in [&mut s.fts, &mut s.vector, &mut s.paths, &mut s.cochange] {
        list.retain(|k| usable.contains_key(k));
    }
    Ok(fuse(&s, q.limit)
        .into_iter()
        .filter_map(|k| usable.get(&k).cloned())
        .collect())
}

fn fts_hits(conn: &Connection, repo: &str, text: &str) -> Result<Vec<i64>> {
    let Some(query) = fts_query(text) else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(
        "SELECT m.seq FROM memory_fts f JOIN memory m ON m.seq = f.rowid \
         WHERE memory_fts MATCH ?1 AND m.repo = ?2 ORDER BY f.rank, m.seq DESC LIMIT 200",
    )?;
    let rows = stmt.query_map(params![query, repo], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn by_paths(conn: &Connection, repo: &str, paths: &[String]) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT m.seq FROM memory m JOIN memory_link l ON l.memory = m.seq \
         WHERE m.repo = ?1 AND l.path = ?2 ORDER BY m.seq DESC",
    )?;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for p in paths {
        for seq in stmt.query_map(params![repo, p], |r| r.get::<_, i64>(0))? {
            let seq = seq?;
            if seen.insert(seq) {
                out.push(seq);
            }
        }
    }
    Ok(out)
}

fn partners(conn: &Connection, repo: &str, paths: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for p in paths {
        let mut taken = 0;
        for (other, _) in partners_of(conn, repo, p)? {
            if taken == PARTNERS_PER_PATH || out.len() == PARTNERS_MAX {
                break;
            }
            if !paths.contains(&other) && !out.contains(&other) {
                out.push(other);
                taken += 1;
            }
        }
    }
    Ok(out)
}

pub fn cochanges(conn: &Connection, repo: RepoId, path: &str) -> Result<Vec<(String, u32)>> {
    partners_of(conn, &uuid_text(repo.0), path)
}

fn partners_of(conn: &Connection, repo: &str, path: &str) -> Result<Vec<(String, u32)>> {
    let mut stmt = conn.prepare(
        "SELECT CASE WHEN a = ?2 THEN b ELSE a END AS other, sum(turns) AS n \
         FROM memory_cochange WHERE repo = ?1 AND (a = ?2 OR b = ?2) \
         GROUP BY other ORDER BY n DESC, other",
    )?;
    let rows = stmt.query_map(params![repo, path], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests;
