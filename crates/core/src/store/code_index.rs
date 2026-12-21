use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension as _, params};

use crate::embed::{Embedder, Role, cosine};
use crate::store::vectors::{from_bytes, to_bytes};
use crate::syntax::chunk::Chunk;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS code_blob (blob TEXT PRIMARY KEY, chunks INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS code_chunk (
  id INTEGER PRIMARY KEY,
  blob TEXT NOT NULL,
  path TEXT NOT NULL,
  start INTEGER NOT NULL,
  end INTEGER NOT NULL,
  symbol TEXT,
  text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS code_chunk_blob ON code_chunk(blob);
CREATE VIRTUAL TABLE IF NOT EXISTS code_fts USING fts5(symbol, words);
CREATE TABLE IF NOT EXISTS code_call (chunk INTEGER NOT NULL, name TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS code_call_name ON code_call(name);
CREATE INDEX IF NOT EXISTS code_call_chunk ON code_call(chunk);
CREATE TABLE IF NOT EXISTS code_vec (
  chunk INTEGER NOT NULL,
  model TEXT NOT NULL,
  vec BLOB NOT NULL,
  PRIMARY KEY (chunk, model)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS code_note (
  id INTEGER PRIMARY KEY,
  repo TEXT NOT NULL,
  path TEXT NOT NULL,
  symbol TEXT,
  text TEXT NOT NULL,
  at TEXT NOT NULL,
  session TEXT
);
CREATE INDEX IF NOT EXISTS code_note_place ON code_note(repo, path);
CREATE TABLE IF NOT EXISTS code_note_vec (
  note INTEGER NOT NULL,
  model TEXT NOT NULL,
  code TEXT NOT NULL,
  vec BLOB NOT NULL,
  PRIMARY KEY (note, model)
) WITHOUT ROWID;
";

pub const VERSION: i64 = 3;
const DROP: &str = "
DROP TABLE IF EXISTS code_blob;
DROP TABLE IF EXISTS code_chunk;
DROP TABLE IF EXISTS code_fts;
DROP TABLE IF EXISTS code_call;
DROP TABLE IF EXISTS code_vec;
";
const BATCH: usize = 32;
const EMBED_CHARS: usize = 4000;
pub const RANKED: usize = 60;
const NOTE_BAR: usize = 9;
const SYMBOLS_LISTED: usize = 25;

const STOP: &[&str] = &[
    "the", "and", "for", "are", "was", "where", "what", "when", "which", "who", "how", "why",
    "this", "that", "with", "from", "into", "does", "did", "has", "have", "is", "in", "on", "of",
    "to", "it", "be", "by", "or", "an", "at", "as", "we", "our", "can", "do", "there", "its",
];

pub struct NoteRow {
    pub id: i64,
    pub path: String,
    pub symbol: Option<String>,
    pub text: String,
    pub at: String,
}

pub struct NewNote<'a> {
    pub repo: &'a str,
    pub path: &'a str,
    pub symbol: Option<&'a str>,
    pub text: &'a str,
    pub at: &'a str,
    pub session: Option<&'a str>,
}

pub type Row = (String, i64, i64, Option<String>, String);

fn words(text: &str) -> String {
    let mut out = String::new();
    for token in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if token.is_empty() {
            continue;
        }
        out.push_str(token);
        out.push(' ');
        let parts = camel(token);
        if parts.len() > 1 {
            for p in parts {
                out.push_str(&p);
                out.push(' ');
            }
        }
    }
    out
}

fn camel(token: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in token.chars() {
        if c == '_' {
            if !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

fn fts_query(query: &str) -> Option<String> {
    let mut seen = HashSet::new();
    let terms: Vec<String> = words(query)
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|t| t.chars().count() > 2 && !STOP.contains(&t.as_str()))
        .filter(|t| seen.insert(t.clone()))
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

#[must_use]
pub fn embed_text(path: &str, symbol: Option<&str>, text: &str) -> String {
    let full = format!("{path}\n{}\n{text}", symbol.unwrap_or(""));
    match full.char_indices().nth(EMBED_CHARS) {
        Some((at, _)) => full[..at].to_owned(),
        None => full,
    }
}

#[must_use]
pub fn short(symbol: &str) -> Option<&str> {
    let last = symbol.rsplit("::").next()?.rsplit('.').next()?.trim();
    let plain = !last.is_empty()
        && last
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    plain.then_some(last)
}

#[must_use]
pub fn same_symbol(a: &str, b: &str) -> bool {
    a == b || short(a).is_some_and(|x| short(b) == Some(x))
}

#[must_use]
pub fn beside(main: &Connection) -> Option<PathBuf> {
    let file = main.path().filter(|p| !p.is_empty())?;
    Some(PathBuf::from(file).with_file_name("code.db"))
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub struct CodeIndex {
    conn: Connection,
}

impl CodeIndex {
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(text)?;
        conn.busy_timeout(Duration::from_secs(10)).map_err(text)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(text)?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(text)?;
        if version != VERSION {
            conn.execute_batch(DROP).map_err(text)?;
        }
        conn.execute_batch(SCHEMA).map_err(text)?;
        conn.pragma_update(None, "user_version", VERSION)
            .map_err(text)?;
        conn.execute_batch("CREATE TEMP TABLE IF NOT EXISTS cur (blob TEXT PRIMARY KEY)")
            .map_err(text)?;
        Ok(Self { conn })
    }

    pub fn known(&self, blob: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT 1 FROM code_blob WHERE blob = ?1",
                params![blob],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
            .map_err(text)
    }

    pub fn add(&mut self, blob: &str, path: &str, found: &[Chunk]) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(text)?;
        for c in found {
            tx.execute(
                "INSERT INTO code_chunk (blob, path, start, end, symbol, text) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    blob,
                    path,
                    i64::try_from(c.start).unwrap_or(i64::MAX),
                    i64::try_from(c.end).unwrap_or(i64::MAX),
                    c.symbol,
                    c.text
                ],
            )
            .map_err(text)?;
            let id = tx.last_insert_rowid();
            let symbol = c.symbol.as_deref().unwrap_or("");
            tx.execute(
                "INSERT INTO code_fts (rowid, symbol, words) VALUES (?1, ?2, ?3)",
                params![id, words(symbol), words(&format!("{path} {}", c.text))],
            )
            .map_err(text)?;
            for name in &c.calls {
                tx.execute(
                    "INSERT INTO code_call (chunk, name) VALUES (?1, ?2)",
                    params![id, name],
                )
                .map_err(text)?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO code_blob (blob, chunks) VALUES (?1, ?2)",
            params![blob, i64::try_from(found.len()).unwrap_or(0)],
        )
        .map_err(text)?;
        tx.commit().map_err(text)
    }

    pub fn set_current<'a>(&self, blobs: impl Iterator<Item = &'a String>) -> Result<(), String> {
        self.conn.execute("DELETE FROM cur", []).map_err(text)?;
        let mut put = self
            .conn
            .prepare("INSERT OR IGNORE INTO cur (blob) VALUES (?1)")
            .map_err(text)?;
        for b in blobs {
            put.execute(params![b]).map_err(text)?;
        }
        Ok(())
    }

    fn unembedded(&self, model: &str, limit: usize) -> Result<Vec<(i64, String)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT c.id, c.path, c.symbol, c.text FROM cur JOIN code_chunk c ON c.blob = cur.blob \
                 WHERE NOT EXISTS (SELECT 1 FROM code_vec v WHERE v.chunk = c.id AND v.model = ?1) \
                 LIMIT ?2",
            )
            .map_err(text)?;
        let rows = stmt
            .query_map(
                params![model, i64::try_from(limit).unwrap_or(i64::MAX)],
                |r| {
                    let path: String = r.get(1)?;
                    let symbol: Option<String> = r.get(2)?;
                    let body: String = r.get(3)?;
                    Ok((r.get(0)?, embed_text(&path, symbol.as_deref(), &body)))
                },
            )
            .map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn counts(&self, model: &str) -> Result<(usize, usize), String> {
        let n = |sql: &str| -> Result<usize, String> {
            self.conn
                .query_row(sql, params![model], |r| r.get::<_, i64>(0))
                .map(|v| usize::try_from(v).unwrap_or(0))
                .map_err(text)
        };
        let total = n(
            "SELECT count(*) FROM cur JOIN code_chunk c ON c.blob = cur.blob WHERE ?1 IS NOT NULL",
        )?;
        let done = n(
            "SELECT count(*) FROM cur JOIN code_chunk c ON c.blob = cur.blob \
             JOIN code_vec v ON v.chunk = c.id AND v.model = ?1",
        )?;
        Ok((done, total))
    }

    pub fn embed_missing(&mut self, e: &dyn Embedder) -> Result<(), String> {
        let model = e.tag().to_owned();
        loop {
            let batch = self.unembedded(&model, BATCH)?;
            if batch.is_empty() {
                return Ok(());
            }
            let texts: Vec<&str> = batch.iter().map(|(_, t)| t.as_str()).collect();
            let got = e.embed(Role::Document, &texts).map_err(text)?;
            if got.len() != batch.len() {
                return Err(format!(
                    "{} vectors for {} fragments",
                    got.len(),
                    batch.len()
                ));
            }
            let tx = self.conn.transaction().map_err(text)?;
            for ((id, _), v) in batch.iter().zip(&got) {
                tx.execute(
                    "INSERT OR REPLACE INTO code_vec (chunk, model, vec) VALUES (?1, ?2, ?3)",
                    params![id, model, to_bytes(v)],
                )
                .map_err(text)?;
            }
            tx.commit().map_err(text)?;
        }
    }

    pub fn by_vector(&self, model: &str, q: &[f32]) -> Result<(Vec<i64>, f32), String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT c.id, v.vec FROM cur JOIN code_chunk c ON c.blob = cur.blob \
                 JOIN code_vec v ON v.chunk = c.id AND v.model = ?1",
            )
            .map_err(text)?;
        let rows = stmt
            .query_map(params![model], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(text)?;
        let mut scored = Vec::new();
        for row in rows {
            let (id, blob) = row.map_err(text)?;
            if let Some(v) = from_bytes(&blob) {
                scored.push((id, cosine(q, &v)));
            }
        }
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        let bar = scored
            .get(NOTE_BAR)
            .or(scored.last())
            .map_or(f32::MIN, |s| s.1);
        let ids = scored.into_iter().take(RANKED).map(|(id, _)| id).collect();
        Ok((ids, bar))
    }

    pub fn by_words(&self, query: &str) -> Result<Vec<i64>, String> {
        let Some(m) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self
            .conn
            .prepare(
                "SELECT f.rowid FROM code_fts f JOIN code_chunk c ON c.id = f.rowid \
                 JOIN cur ON cur.blob = c.blob WHERE code_fts MATCH ?1 \
                 ORDER BY bm25(code_fts, 4.0, 1.0) LIMIT ?2",
            )
            .map_err(text)?;
        let rows = stmt
            .query_map(params![m, i64::try_from(RANKED).unwrap_or(i64::MAX)], |r| {
                r.get(0)
            })
            .map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn by_symbol(&self, query: &str) -> Result<Vec<i64>, String> {
        let name = query.trim();
        if name.is_empty() || name.contains(char::is_whitespace) {
            return Ok(Vec::new());
        }
        let lower = name.to_lowercase();
        let mut stmt = self
            .conn
            .prepare(
                "SELECT c.id FROM cur JOIN code_chunk c ON c.blob = cur.blob \
                 WHERE lower(c.symbol) = ?1 OR lower(c.symbol) LIKE '%::' || ?1 LIMIT ?2",
            )
            .map_err(text)?;
        let rows = stmt
            .query_map(
                params![lower, i64::try_from(RANKED).unwrap_or(i64::MAX)],
                |r| r.get(0),
            )
            .map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    fn ids(&self, sql: &str, name: &str, limit: usize) -> Result<Vec<i64>, String> {
        let mut stmt = self.conn.prepare(sql).map_err(text)?;
        let rows = stmt
            .query_map(
                params![name, i64::try_from(limit).unwrap_or(i64::MAX)],
                |r| r.get(0),
            )
            .map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn defined(&self, name: &str, limit: usize) -> Result<Vec<i64>, String> {
        self.ids(
            "SELECT c.id FROM cur JOIN code_chunk c ON c.blob = cur.blob \
             WHERE c.symbol = ?1 OR substr(c.symbol, -length(?1) - 2) = '::' || ?1 \
             ORDER BY c.path, c.start LIMIT ?2",
            name,
            limit,
        )
    }

    pub fn callers(&self, name: &str, limit: usize) -> Result<(Vec<i64>, usize), String> {
        let found = self.ids(
            "SELECT DISTINCT c.id FROM cur JOIN code_chunk c ON c.blob = cur.blob \
             JOIN code_call k ON k.chunk = c.id WHERE k.name = ?1 LIMIT ?2",
            name,
            usize::MAX >> 1,
        )?;
        let total = found.len();
        Ok((found.into_iter().take(limit).collect(), total))
    }

    pub fn calls_of(&self, id: i64) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT name FROM code_call WHERE chunk = ?1 ORDER BY rowid")
            .map_err(text)?;
        let rows = stmt.query_map(params![id], |r| r.get(0)).map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn target(
        &self,
        blob: &str,
        symbol: Option<&str>,
    ) -> Result<Option<(i64, String)>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, symbol, text FROM code_chunk WHERE blob = ?1 ORDER BY start")
            .map_err(text)?;
        let rows = stmt
            .query_map(params![blob], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(text)?;
        for row in rows {
            let (id, sym, body) = row.map_err(text)?;
            let fits = match (symbol, sym.as_deref()) {
                (None, _) => true,
                (Some(want), Some(have)) => same_symbol(have, want),
                (Some(_), None) => false,
            };
            if fits {
                return Ok(Some((id, body)));
            }
        }
        Ok(None)
    }

    pub fn symbols_of(&self, blob: &str) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT symbol FROM code_chunk WHERE blob = ?1 AND symbol IS NOT NULL \
                 ORDER BY start LIMIT ?2",
            )
            .map_err(text)?;
        let rows = stmt
            .query_map(
                params![blob, i64::try_from(SYMBOLS_LISTED).unwrap_or(i64::MAX)],
                |r| r.get(0),
            )
            .map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn add_note(&self, n: &NewNote<'_>) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO code_note (repo, path, symbol, text, at, session) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![n.repo, n.path, n.symbol, n.text, n.at, n.session],
            )
            .map_err(text)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn notes(&self, repo: &str, path: Option<&str>) -> Result<Vec<NoteRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, path, symbol, text, at FROM code_note \
                 WHERE repo = ?1 AND (?2 IS NULL OR path = ?2) ORDER BY id DESC",
            )
            .map_err(text)?;
        let rows = stmt
            .query_map(params![repo, path], |r| {
                Ok(NoteRow {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    symbol: r.get(2)?,
                    text: r.get(3)?,
                    at: r.get(4)?,
                })
            })
            .map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn note_vec(&self, note: i64, model: &str) -> Result<Option<(String, Vec<u8>)>, String> {
        self.conn
            .query_row(
                "SELECT code, vec FROM code_note_vec WHERE note = ?1 AND model = ?2",
                params![note, model],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(text)
    }

    pub fn put_note_vec(
        &self,
        note: i64,
        model: &str,
        code: &str,
        v: &[f32],
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO code_note_vec (note, model, code, vec) VALUES (?1, ?2, ?3, ?4)",
                params![note, model, code, to_bytes(v)],
            )
            .map(drop)
            .map_err(text)
    }

    pub fn row(&self, id: i64) -> Result<Option<Row>, String> {
        self.conn
            .query_row(
                "SELECT blob, start, end, symbol, text FROM code_chunk WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(text)
    }
}

#[cfg(test)]
mod tests;
