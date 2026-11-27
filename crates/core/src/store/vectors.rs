use rusqlite::{Connection, OptionalExtension as _, params};
use time::OffsetDateTime;

use super::codec::{Error, Result, ts_text, uuid_text};
use crate::domain::RepoId;
use crate::embed::cosine;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Record,
    Note,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Record => "record",
            Self::Note => "note",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: i64,
    pub tag: String,
    pub dims: usize,
}

pub trait VectorIndex {
    fn model(&self, tag: &str, dims: usize, now: OffsetDateTime) -> Result<Model>;
    fn put(&self, model: &Model, kind: Kind, items: &[(i64, Vec<f32>)]) -> Result<usize>;
    fn nearest(
        &self,
        tag: &str,
        scope: (Kind, RepoId),
        query: &[f32],
        limit: usize,
    ) -> Result<Vec<(i64, f32)>>;
    fn keep_only(&self, tag: &str) -> Result<usize>;
}

#[derive(Clone, Copy, Debug)]
pub struct Sqlite<'a>(pub &'a Connection);

fn bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn floats(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn dims_col(n: i64) -> usize {
    usize::try_from(n).unwrap_or(0)
}

fn found(conn: &Connection, tag: &str) -> Result<Option<Model>> {
    Ok(conn
        .query_row(
            "SELECT id, tag, dims FROM vec_model WHERE tag = ?1",
            params![tag],
            |r| {
                Ok(Model {
                    id: r.get(0)?,
                    tag: r.get(1)?,
                    dims: dims_col(r.get(2)?),
                })
            },
        )
        .optional()?)
}

fn wrong(detail: String) -> Error {
    Error::Corrupt {
        column: "vector.vec",
        detail,
    }
}

impl VectorIndex for Sqlite<'_> {
    fn model(&self, tag: &str, dims: usize, now: OffsetDateTime) -> Result<Model> {
        if let Some(m) = found(self.0, tag)? {
            if m.dims != dims {
                return Err(wrong(format!(
                    "model {tag} gives {dims} numbers, it gave {} before",
                    m.dims
                )));
            }
            return Ok(m);
        }
        self.0.execute(
            "INSERT INTO vec_model (tag, dims, at) VALUES (?1, ?2, ?3)",
            params![tag, i64::try_from(dims).unwrap_or(0), ts_text(now)?],
        )?;
        found(self.0, tag)?.ok_or_else(|| wrong(format!("model {tag} was not kept")))
    }

    fn put(&self, model: &Model, kind: Kind, items: &[(i64, Vec<f32>)]) -> Result<usize> {
        if let Some((id, v)) = items.iter().find(|(_, v)| v.len() != model.dims) {
            return Err(wrong(format!(
                "{} {id} has {} numbers, model {} has {}",
                kind.as_str(),
                v.len(),
                model.tag,
                model.dims
            )));
        }
        let mut put = self.0.prepare(
            "INSERT INTO vector (kind, item, model, vec) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (kind, item, model) DO UPDATE SET vec = excluded.vec",
        )?;
        let mut n = 0;
        for (id, v) in items {
            n += put.execute(params![kind.as_str(), id, model.id, bytes(v)])?;
        }
        Ok(n)
    }

    fn nearest(
        &self,
        tag: &str,
        (kind, repo): (Kind, RepoId),
        query: &[f32],
        limit: usize,
    ) -> Result<Vec<(i64, f32)>> {
        let Some(m) = found(self.0, tag)? else {
            return Ok(Vec::new());
        };
        if query.len() != m.dims {
            return Err(wrong(format!(
                "the query has {} numbers, model {tag} has {}",
                query.len(),
                m.dims
            )));
        }
        let sql = match kind {
            Kind::Record => {
                "SELECT v.item, v.vec FROM vector v JOIN memory x ON x.seq = v.item \
                 WHERE v.model = ?1 AND v.kind = 'record' AND x.repo = ?2"
            }
            Kind::Note => {
                "SELECT v.item, v.vec FROM vector v JOIN note x ON x.id = v.item \
                 WHERE v.model = ?1 AND v.kind = 'note' AND x.repo = ?2"
            }
        };
        let mut stmt = self.0.prepare(sql)?;
        let rows = stmt.query_map(params![m.id, uuid_text(repo.0)], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        let mut scored = Vec::new();
        for row in rows {
            let (id, blob) = row?;
            scored.push((id, cosine(query, &floats(&blob))));
        }
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
        scored.truncate(limit);
        Ok(scored)
    }

    fn keep_only(&self, tag: &str) -> Result<usize> {
        Ok(self
            .0
            .execute("DELETE FROM vec_model WHERE tag <> ?1", params![tag])?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub kind: Kind,
    pub id: i64,
    pub text: String,
}

pub fn missing(conn: &Connection, tag: &str, limit: usize) -> Result<Vec<Pending>> {
    let model = found(conn, tag)?.map_or(-1, |m| m.id);
    let mut stmt = conn.prepare(
        "SELECT 'record', seq, text FROM memory WHERE NOT EXISTS \
           (SELECT 1 FROM vector v WHERE v.kind = 'record' AND v.item = memory.seq AND v.model = ?1) \
         UNION ALL \
         SELECT 'note', id, title || char(10) || body FROM note WHERE NOT EXISTS \
           (SELECT 1 FROM vector v WHERE v.kind = 'note' AND v.item = note.id AND v.model = ?1) \
         ORDER BY 1 DESC, 2 LIMIT ?2",
    )?;
    let rows = stmt.query_map(
        params![model, i64::try_from(limit).unwrap_or(i64::MAX)],
        |r| {
            let kind: String = r.get(0)?;
            Ok(Pending {
                kind: if kind == "note" {
                    Kind::Note
                } else {
                    Kind::Record
                },
                id: r.get(1)?,
                text: r.get(2)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn counts(conn: &Connection, tag: &str) -> Result<(usize, usize)> {
    let total: i64 = conn.query_row(
        "SELECT (SELECT count(*) FROM memory) + (SELECT count(*) FROM note)",
        [],
        |r| r.get(0),
    )?;
    let done: i64 = conn.query_row(
        "SELECT count(*) FROM vector v JOIN vec_model m ON m.id = v.model WHERE m.tag = ?1",
        params![tag],
        |r| r.get(0),
    )?;
    let n = |x: i64| usize::try_from(x).unwrap_or(0);
    Ok((n(done), n(total)))
}

pub fn others(conn: &Connection, tag: &str) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM vec_model WHERE tag <> ?1",
        params![tag],
        |r| r.get(0),
    )?;
    Ok(usize::try_from(n).unwrap_or(0))
}

pub fn to_bytes(v: &[f32]) -> Vec<u8> {
    bytes(v)
}

pub fn from_bytes(b: &[u8]) -> Option<Vec<f32>> {
    (b.len().is_multiple_of(4) && !b.is_empty()).then(|| floats(b))
}

pub fn model_of(conn: &Connection, tag: &str) -> Result<Option<Model>> {
    found(conn, tag)
}

pub fn latest_of(conn: &Connection, kind: Kind, item: i64) -> Result<Option<(Model, Vec<f32>)>> {
    Ok(conn
        .query_row(
            "SELECT m.id, m.tag, m.dims, v.vec FROM vector v JOIN vec_model m ON m.id = v.model \
             WHERE v.kind = ?1 AND v.item = ?2 ORDER BY m.id DESC LIMIT 1",
            params![kind.as_str(), item],
            |r| {
                Ok((
                    Model {
                        id: r.get(0)?,
                        tag: r.get(1)?,
                        dims: dims_col(r.get(2)?),
                    },
                    floats(&r.get::<_, Vec<u8>>(3)?),
                ))
            },
        )
        .optional()?)
}

pub fn take(conn: &Connection, kind: Kind, item: i64, (tag, v): (&str, &[f32])) -> Result<bool> {
    let Some(m) = found(conn, tag)? else {
        return Ok(false);
    };
    if m.dims != v.len() {
        return Ok(false);
    }
    Ok(Sqlite(conn).put(&m, kind, &[(item, v.to_vec())])? > 0)
}

pub fn record_item(conn: &Connection, actor: &str, clock: u64) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT seq FROM memory WHERE actor = ?1 AND clock = ?2",
            params![actor, i64::try_from(clock).unwrap_or(i64::MAX)],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn note_item(conn: &Connection, event: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM note WHERE event = ?1",
            params![event],
            |r| r.get(0),
        )
        .optional()?)
}

pub const HOST_KEY: &str = "memory.embed_host";
pub const MODEL_KEY: &str = "memory.embed_model";
const GLOBAL: &str = "global";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Embedding {
    pub host: Option<String>,
    pub model: Option<String>,
}

fn text_of(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(super::settings::get_text(conn, GLOBAL, key)?
        .and_then(|j| serde_json::from_str::<String>(&j).ok())
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty()))
}

pub fn embedding(conn: &Connection) -> Result<Embedding> {
    Ok(Embedding {
        host: text_of(conn, HOST_KEY)?,
        model: text_of(conn, MODEL_KEY)?,
    })
}

pub fn set_embedding(conn: &Connection, e: &Embedding) -> Result<()> {
    for (key, value) in [(HOST_KEY, &e.host), (MODEL_KEY, &e.model)] {
        match value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            Some(v) => super::settings::set_text(conn, GLOBAL, key, &serde_json::to_string(v)?)?,
            None => {
                super::settings::delete(conn, GLOBAL, key)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
