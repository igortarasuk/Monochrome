use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mono_core::embed::{Embedder, Role, cosine};
use mono_core::store::vectors::{from_bytes, to_bytes};
use mono_core::syntax::chunk::{Chunk, chunks};
use mono_git::run::Git;
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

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

const VERSION: i64 = 3;
const DROP: &str = "
DROP TABLE IF EXISTS code_blob;
DROP TABLE IF EXISTS code_chunk;
DROP TABLE IF EXISTS code_fts;
DROP TABLE IF EXISTS code_call;
DROP TABLE IF EXISTS code_vec;
";
const NEIGHBOURS: usize = 5;
const HIT_CALLS: usize = 15;
const CALLERS_MAX: usize = 30;
const CALLEE_PLACES: usize = 3;
const FILE_MAX: u64 = 1 << 20;
const BATCH: usize = 32;
const EMBED_CHARS: usize = 4000;
const RANKED: usize = 60;
const RRF: f64 = 60.0;
const LIMIT_DEFAULT: usize = 8;
const LIMIT_MAX: usize = 30;
const SHOWN_LINES: usize = 40;
const NOTE_MAX: usize = 2000;
const NOTES_SHOWN: usize = 3;
const NOTE_WEIGHT: f64 = 3.0;
const NOTE_BAR: usize = 9;
const SYMBOLS_LISTED: usize = 25;

const EXTRA: &[&str] = &[
    "md", "txt", "j2", "tf", "tfvars", "hcl", "cfg", "ini", "conf", "sql", "proto", "js", "jsx",
    "mjs", "cjs", "java", "kt", "c", "h", "cc", "cpp", "hpp", "cs", "rb", "php", "lua", "swift",
    "scala", "ex", "exs", "html", "css", "scss", "vue", "svelte", "nix", "zig", "dart", "service",
];
const SKIP_NAMES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "go.sum",
    "poetry.lock",
];

const STOP: &[&str] = &[
    "the", "and", "for", "are", "was", "where", "what", "when", "which", "who", "how", "why",
    "this", "that", "with", "from", "into", "does", "did", "has", "have", "is", "in", "on", "of",
    "to", "it", "be", "by", "or", "an", "at", "as", "we", "our", "can", "do", "there", "its",
];

static BUSY: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

#[derive(Debug, Serialize)]
pub struct Hit {
    pub path: String,
    pub lines: String,
    pub symbol: Option<String>,
    pub score: f64,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub called_by: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

pub struct NoteAsk {
    pub repo: String,
    pub session: Option<String>,
    pub path: String,
    pub symbol: Option<String>,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct Noted {
    pub saved: i64,
    pub path: String,
    pub symbol: Option<String>,
    pub lines: Option<String>,
    pub embedded: bool,
}

struct NoteRow {
    id: i64,
    path: String,
    symbol: Option<String>,
    text: String,
    at: String,
}

#[derive(Debug, Serialize)]
pub struct Place {
    pub path: String,
    pub lines: String,
    pub symbol: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Callee {
    pub name: String,
    pub defined: Vec<Place>,
}

#[derive(Debug, Serialize)]
pub struct CallsAnswer {
    pub name: String,
    pub defined: Vec<Place>,
    pub callers: Vec<Place>,
    pub callers_total: usize,
    pub calls: Vec<Callee>,
    pub external: Vec<String>,
    pub note: String,
}

pub struct CallsAsk {
    pub name: String,
    pub path: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Answer {
    pub results: Vec<Hit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub struct Ask {
    pub query: String,
    pub path: Option<String>,
    pub limit: Option<i64>,
    pub repo: Option<String>,
}

fn digest(text: &str) -> String {
    use std::fmt::Write as _;
    Sha256::digest(text.as_bytes())
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

fn note_text(path: &str, symbol: Option<&str>, note: &str, code: &str) -> String {
    embed_text(path, symbol, &format!("{note}\n{code}"))
}

fn same_symbol(a: &str, b: &str) -> bool {
    a == b || short(a).is_some_and(|x| short(b) == Some(x))
}

fn indexable(path: &str) -> bool {
    let p = Path::new(path);
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if SKIP_NAMES.contains(&name)
        || path
            .split('/')
            .any(|c| c == "vendor" || c == "node_modules")
    {
        return false;
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext == "json" {
        return false;
    }
    mono_core::syntax::detect(path, None).is_some() || EXTRA.contains(&ext)
}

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

fn embed_text(path: &str, symbol: Option<&str>, text: &str) -> String {
    let full = format!("{path}\n{}\n{text}", symbol.unwrap_or(""));
    match full.char_indices().nth(EMBED_CHARS) {
        Some((at, _)) => full[..at].to_owned(),
        None => full,
    }
}

type Row = (String, i64, i64, Option<String>, String);

pub struct CodeIndex {
    conn: Connection,
}

impl CodeIndex {
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.busy_timeout(Duration::from_secs(10))
            .map_err(|e| e.to_string())?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if version != VERSION {
            conn.execute_batch(DROP).map_err(|e| e.to_string())?;
        }
        conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        conn.pragma_update(None, "user_version", VERSION)
            .map_err(|e| e.to_string())?;
        conn.execute_batch("CREATE TEMP TABLE IF NOT EXISTS cur (blob TEXT PRIMARY KEY)")
            .map_err(|e| e.to_string())?;
        Ok(Self { conn })
    }

    fn known(&self, blob: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT 1 FROM code_blob WHERE blob = ?1",
                params![blob],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
            .map_err(|e| e.to_string())
    }

    fn add(&mut self, blob: &str, path: &str, found: &[Chunk]) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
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
            .map_err(|e| e.to_string())?;
            let id = tx.last_insert_rowid();
            let symbol = c.symbol.as_deref().unwrap_or("");
            tx.execute(
                "INSERT INTO code_fts (rowid, symbol, words) VALUES (?1, ?2, ?3)",
                params![id, words(symbol), words(&format!("{path} {}", c.text))],
            )
            .map_err(|e| e.to_string())?;
            for name in &c.calls {
                tx.execute(
                    "INSERT INTO code_call (chunk, name) VALUES (?1, ?2)",
                    params![id, name],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO code_blob (blob, chunks) VALUES (?1, ?2)",
            params![blob, i64::try_from(found.len()).unwrap_or(0)],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    fn chunk_missing(
        &mut self,
        dir: &Path,
        files: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        for (path, blob) in files {
            if self.known(blob)? {
                continue;
            }
            let full = dir.join(path);
            let small = std::fs::metadata(&full).is_ok_and(|m| m.len() <= FILE_MAX);
            let text = if small {
                std::fs::read(&full)
                    .ok()
                    .filter(|b| !b.contains(&0))
                    .and_then(|b| String::from_utf8(b).ok())
            } else {
                None
            };
            let found = text.map(|t| chunks(path, &t)).unwrap_or_default();
            self.add(blob, path, &found)?;
        }
        Ok(())
    }

    fn set_current<'a>(&self, blobs: impl Iterator<Item = &'a String>) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM cur", [])
            .map_err(|e| e.to_string())?;
        let mut put = self
            .conn
            .prepare("INSERT OR IGNORE INTO cur (blob) VALUES (?1)")
            .map_err(|e| e.to_string())?;
        for b in blobs {
            put.execute(params![b]).map_err(|e| e.to_string())?;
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
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                params![model, i64::try_from(limit).unwrap_or(i64::MAX)],
                |r| {
                    let path: String = r.get(1)?;
                    let symbol: Option<String> = r.get(2)?;
                    let text: String = r.get(3)?;
                    Ok((r.get(0)?, embed_text(&path, symbol.as_deref(), &text)))
                },
            )
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    fn counts(&self, model: &str) -> Result<(usize, usize), String> {
        let n = |sql: &str| -> Result<usize, String> {
            self.conn
                .query_row(sql, params![model], |r| r.get::<_, i64>(0))
                .map(|v| usize::try_from(v).unwrap_or(0))
                .map_err(|e| e.to_string())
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

    fn embed_missing(&mut self, e: &dyn Embedder) -> Result<(), String> {
        let model = e.tag().to_owned();
        loop {
            let batch = self.unembedded(&model, BATCH)?;
            if batch.is_empty() {
                return Ok(());
            }
            let texts: Vec<&str> = batch.iter().map(|(_, t)| t.as_str()).collect();
            let got = e.embed(Role::Document, &texts).map_err(|e| e.to_string())?;
            if got.len() != batch.len() {
                return Err(format!(
                    "{} vectors for {} fragments",
                    got.len(),
                    batch.len()
                ));
            }
            let tx = self.conn.transaction().map_err(|e| e.to_string())?;
            for ((id, _), v) in batch.iter().zip(&got) {
                tx.execute(
                    "INSERT OR REPLACE INTO code_vec (chunk, model, vec) VALUES (?1, ?2, ?3)",
                    params![id, model, to_bytes(v)],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
    }

    fn by_vector(&self, model: &str, q: &[f32]) -> Result<(Vec<i64>, f32), String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT c.id, v.vec FROM cur JOIN code_chunk c ON c.blob = cur.blob \
                 JOIN code_vec v ON v.chunk = c.id AND v.model = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![model], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|e| e.to_string())?;
        let mut scored = Vec::new();
        for row in rows {
            let (id, blob) = row.map_err(|e| e.to_string())?;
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

    fn by_words(&self, query: &str) -> Result<Vec<i64>, String> {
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
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![m, i64::try_from(RANKED).unwrap_or(i64::MAX)], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    fn by_symbol(&self, query: &str) -> Result<Vec<i64>, String> {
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
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                params![lower, i64::try_from(RANKED).unwrap_or(i64::MAX)],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    fn ids(&self, sql: &str, name: &str, limit: usize) -> Result<Vec<i64>, String> {
        let mut stmt = self.conn.prepare(sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                params![name, i64::try_from(limit).unwrap_or(i64::MAX)],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    fn defined(&self, name: &str, limit: usize) -> Result<Vec<i64>, String> {
        self.ids(
            "SELECT c.id FROM cur JOIN code_chunk c ON c.blob = cur.blob \
             WHERE c.symbol = ?1 OR substr(c.symbol, -length(?1) - 2) = '::' || ?1 \
             ORDER BY c.path, c.start LIMIT ?2",
            name,
            limit,
        )
    }

    fn callers(&self, name: &str, limit: usize) -> Result<(Vec<i64>, usize), String> {
        let found = self.ids(
            "SELECT DISTINCT c.id FROM cur JOIN code_chunk c ON c.blob = cur.blob \
             JOIN code_call k ON k.chunk = c.id WHERE k.name = ?1 LIMIT ?2",
            name,
            usize::MAX >> 1,
        )?;
        let total = found.len();
        Ok((found.into_iter().take(limit).collect(), total))
    }

    fn calls_of(&self, id: i64) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT name FROM code_call WHERE chunk = ?1 ORDER BY rowid")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    fn place(&self, id: i64, paths: &HashMap<&str, &str>) -> Result<Option<Place>, String> {
        let Some((blob, start, end, symbol, _)) = self.row(id)? else {
            return Ok(None);
        };
        Ok(paths.get(blob.as_str()).map(|p| Place {
            path: (*p).to_owned(),
            lines: format!("{start}-{end}"),
            symbol,
        }))
    }

    fn places(&self, ids: &[i64], paths: &HashMap<&str, &str>) -> Result<Vec<Place>, String> {
        let mut out = Vec::new();
        for id in ids {
            if let Some(p) = self.place(*id, paths)? {
                out.push(p);
            }
        }
        Ok(out)
    }

    fn target(&self, blob: &str, symbol: Option<&str>) -> Result<Option<(i64, String)>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, symbol, text FROM code_chunk WHERE blob = ?1 ORDER BY start")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![blob], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (id, sym, text) = row.map_err(|e| e.to_string())?;
            let fits = match (symbol, sym.as_deref()) {
                (None, _) => true,
                (Some(want), Some(have)) => same_symbol(have, want),
                (Some(_), None) => false,
            };
            if fits {
                return Ok(Some((id, text)));
            }
        }
        Ok(None)
    }

    fn symbols_of(&self, blob: &str) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT symbol FROM code_chunk WHERE blob = ?1 AND symbol IS NOT NULL \
                 ORDER BY start LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                params![blob, i64::try_from(SYMBOLS_LISTED).unwrap_or(i64::MAX)],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    fn notes(&self, repo: &str, path: Option<&str>) -> Result<Vec<NoteRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, path, symbol, text, at FROM code_note \
                 WHERE repo = ?1 AND (?2 IS NULL OR path = ?2) ORDER BY id DESC",
            )
            .map_err(|e| e.to_string())?;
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
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    fn note_vec(&self, note: i64, model: &str) -> Result<Option<(String, Vec<u8>)>, String> {
        self.conn
            .query_row(
                "SELECT code, vec FROM code_note_vec WHERE note = ?1 AND model = ?2",
                params![note, model],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    fn put_note_vec(&self, note: i64, model: &str, code: &str, v: &[f32]) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO code_note_vec (note, model, code, vec) VALUES (?1, ?2, ?3, ?4)",
                params![note, model, code, to_bytes(v)],
            )
            .map(drop)
            .map_err(|e| e.to_string())
    }

    fn row(&self, id: i64) -> Result<Option<Row>, String> {
        self.conn
            .query_row(
                "SELECT blob, start, end, symbol, text FROM code_chunk WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
    }
}

fn fuse(lists: &[(&[i64], f64)]) -> Vec<(i64, f64)> {
    let mut score: HashMap<i64, f64> = HashMap::new();
    for (list, weight) in lists {
        for (rank, id) in list.iter().enumerate() {
            let r = f64::from(u32::try_from(rank).unwrap_or(u32::MAX));
            *score.entry(*id).or_default() += weight / (RRF + r + 1.0);
        }
    }
    let mut out: Vec<(i64, f64)> = score.into_iter().collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

fn shown(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= SHOWN_LINES {
        return text.to_owned();
    }
    format!(
        "{}\n… {} more lines",
        lines[..SHOWN_LINES].join("\n"),
        lines.len() - SHOWN_LINES
    )
}

fn claim(dir: &Path) -> bool {
    let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
    busy.get_or_insert_with(HashSet::new).insert(dir.to_owned())
}

fn release(dir: &Path) {
    let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(set) = busy.as_mut() {
        set.remove(dir);
    }
}

fn finish_later(db: PathBuf, dir: &Path, blobs: Vec<String>, e: Arc<dyn Embedder>) {
    if !claim(dir) {
        return;
    }
    let held = dir.to_owned();
    let spawned = std::thread::Builder::new()
        .name("mono-code-index".into())
        .spawn(move || {
            let run = || -> Result<(), String> {
                let mut ix = CodeIndex::open(&db)?;
                ix.set_current(blobs.iter())?;
                ix.embed_missing(e.as_ref())
            };
            if let Err(err) = run() {
                tracing::debug!("code index stopped: {err}");
            }
            release(&held);
        });
    if spawned.is_err() {
        release(dir);
    }
}

fn prepare(
    db: &Path,
    git: &Git,
    dir: &Path,
) -> Result<(CodeIndex, BTreeMap<String, String>), String> {
    let files: BTreeMap<String, String> = mono_git::blobs::working(git, dir)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|(p, _)| indexable(p))
        .collect();
    let mut ix = CodeIndex::open(db)?;
    ix.chunk_missing(dir, &files)?;
    Ok((ix, files))
}

fn scope<'a>(files: &'a BTreeMap<String, String>, path: Option<&str>) -> HashMap<&'a str, &'a str> {
    let under = path
        .map(|p| p.trim().trim_start_matches("./").trim_end_matches('/'))
        .filter(|p| !p.is_empty() && *p != ".");
    let mut paths: HashMap<&str, &str> = HashMap::new();
    for (path, blob) in files {
        let inside = under.is_none_or(|u| path == u || path.starts_with(&format!("{u}/")));
        if inside {
            paths.entry(blob.as_str()).or_insert(path.as_str());
        }
    }
    paths
}

const TEST_WEIGHT: f64 = 0.4;

fn is_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.split('/')
        .any(|c| matches!(c, "tests" | "test" | "testdata" | "__tests__" | "spec"))
        || name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.ends_with("_test.go")
        || name.ends_with("_test.py")
        || name.starts_with("test_")
        || name.contains(".test.")
        || name.contains(".spec.")
}

fn short(symbol: &str) -> Option<&str> {
    let last = symbol.rsplit("::").next()?.rsplit('.').next()?.trim();
    let plain = !last.is_empty()
        && last
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    plain.then_some(last)
}

fn label(p: &Place) -> String {
    let at = p.lines.split('-').next().unwrap_or("");
    match &p.symbol {
        Some(s) => format!("{s} ({}:{at})", p.path),
        None => format!("{}:{at}", p.path),
    }
}

struct Ranked {
    chunks: Vec<i64>,
    note: Option<String>,
}

fn by_notes(
    ix: &CodeIndex,
    files: &BTreeMap<String, String>,
    paths: &HashMap<&str, &str>,
    repo: &str,
    (e, q, bar): (&dyn Embedder, &[f32], f32),
) -> Result<Ranked, String> {
    let model = e.tag();
    let mut scored = Vec::new();
    let mut failed = None;
    for n in ix.notes(repo, None)? {
        let Some(blob) = files.get(&n.path) else {
            continue;
        };
        if !paths.contains_key(blob.as_str()) {
            continue;
        }
        let Some((chunk, code)) = ix.target(blob, n.symbol.as_deref())? else {
            continue;
        };
        let hash = digest(&code);
        let kept = ix
            .note_vec(n.id, model)?
            .filter(|(h, _)| *h == hash)
            .and_then(|(_, b)| from_bytes(&b));
        let fresh = || {
            let text = note_text(&n.path, n.symbol.as_deref(), &n.text, &code);
            e.embed(Role::Document, &[text.as_str()])
                .map(|mut got| got.pop())
        };
        let v = if let Some(v) = kept {
            v
        } else {
            match fresh() {
                Ok(Some(v)) => {
                    ix.put_note_vec(n.id, model, &hash, &v)?;
                    v
                }
                Ok(None) => continue,
                Err(err) => {
                    failed = Some(format!("a note was not embedded: {err}"));
                    continue;
                }
            }
        };
        let near = cosine(q, &v);
        if near >= bar {
            scored.push((chunk, near));
        }
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut seen = HashSet::new();
    let chunks = scored
        .into_iter()
        .map(|(c, _)| c)
        .filter(|c| seen.insert(*c))
        .take(RANKED)
        .collect();
    Ok(Ranked {
        chunks,
        note: failed,
    })
}

fn notes_for(
    ix: &CodeIndex,
    repo: Option<&str>,
    path: &str,
    symbol: Option<&str>,
) -> Result<Vec<String>, String> {
    let Some(repo) = repo else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for n in ix.notes(repo, Some(path))? {
        let fits = match (n.symbol.as_deref(), symbol) {
            (None, _) => true,
            (Some(a), Some(b)) => same_symbol(a, b),
            (Some(_), None) => false,
        };
        if fits {
            let day = n.at.get(..10).unwrap_or(&n.at);
            out.push(format!("{day}: {}", n.text));
            if out.len() == NOTES_SHOWN {
                break;
            }
        }
    }
    Ok(out)
}

fn relative(dir: &Path, path: &str) -> String {
    let p = path.trim();
    let p = Path::new(p)
        .strip_prefix(dir)
        .map_or_else(|_| p.to_owned(), |r| r.to_string_lossy().into_owned());
    p.trim_start_matches("./").to_owned()
}

pub fn note(
    db: &Path,
    git: &Git,
    dir: &Path,
    embedder: Option<&Arc<dyn Embedder>>,
    ask: &NoteAsk,
) -> Result<Noted, String> {
    let text = ask.text.trim();
    if text.is_empty() {
        return Err("the note is empty".into());
    }
    if text.chars().count() > NOTE_MAX {
        return Err(format!("the note is longer than {NOTE_MAX} characters"));
    }
    let (ix, files) = prepare(db, git, dir)?;
    let path = relative(dir, &ask.path);
    let Some(blob) = files.get(&path) else {
        return Err(format!(
            "{path} is not a code file of this project (tracked or new, not ignored)"
        ));
    };
    let symbol = ask
        .symbol
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target = ix.target(blob, symbol)?;
    if symbol.is_some() && target.is_none() {
        let known = ix.symbols_of(blob)?;
        return Err(format!(
            "{path} has no block named {}; its blocks: {}",
            symbol.unwrap_or_default(),
            known.join(", ")
        ));
    }
    let at = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| e.to_string())?;
    ix.conn
        .execute(
            "INSERT INTO code_note (repo, path, symbol, text, at, session) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![ask.repo, path, symbol, text, at, ask.session],
        )
        .map_err(|e| e.to_string())?;
    let id = ix.conn.last_insert_rowid();
    let mut vectored = false;
    let mut lines = None;
    if let Some(chunk) = target.as_ref().map(|t| t.0)
        && let Some((_, start, end, _, _)) = ix.row(chunk)?
    {
        lines = Some(format!("{start}-{end}"));
    }
    if let (Some(e), Some((_, code))) = (embedder, target.as_ref()) {
        let full = note_text(&path, symbol, text, code);
        if let Ok(Some(v)) = e
            .embed(Role::Document, &[full.as_str()])
            .map(|mut v| v.pop())
        {
            ix.put_note_vec(id, e.tag(), &digest(code), &v)?;
            vectored = true;
        }
    }
    Ok(Noted {
        saved: id,
        path,
        symbol: symbol.map(str::to_owned),
        lines,
        embedded: vectored,
    })
}

pub fn calls(db: &Path, git: &Git, dir: &Path, ask: &CallsAsk) -> Result<CallsAnswer, String> {
    let (ix, files) = prepare(db, git, dir)?;
    let all = scope(&files, None);
    let narrowed = scope(&files, ask.path.as_deref());
    ix.set_current(files.values())?;
    let name = short(ask.name.trim()).unwrap_or(ask.name.trim()).to_owned();
    let mut def_ids = Vec::new();
    for id in ix.defined(&name, CALLERS_MAX)? {
        if ix
            .row(id)?
            .is_some_and(|r| narrowed.contains_key(r.0.as_str()))
        {
            def_ids.push(id);
        }
    }
    let defined = ix.places(&def_ids, &narrowed)?;
    let (caller_ids, callers_total) = ix.callers(&name, CALLERS_MAX)?;
    let callers = ix.places(&caller_ids, &all)?;
    let mut seen = HashSet::new();
    let mut calls = Vec::new();
    let mut external = Vec::new();
    for id in &def_ids {
        let home = ix.place(*id, &all)?.map(|p| p.path).unwrap_or_default();
        for callee in ix.calls_of(*id)? {
            if !seen.insert(callee.clone()) {
                continue;
            }
            let mut places = ix.places(&ix.defined(&callee, CALLERS_MAX)?, &all)?;
            places.sort_by_key(|p| (p.path != home, is_test(&p.path)));
            places.truncate(CALLEE_PLACES);
            if places.is_empty() {
                external.push(callee);
            } else {
                calls.push(Callee {
                    name: callee,
                    defined: places,
                });
            }
        }
    }
    let mut note = String::from(
        "matched by name: methods with the same name on different types are merged; calls through traits, closures or reflection are not seen",
    );
    if defined.is_empty() {
        note = format!(
            "no definition named {name} in this project's files; it may come from a dependency or be named differently. {note}"
        );
    }
    Ok(CallsAnswer {
        name,
        defined,
        callers,
        callers_total,
        calls,
        external,
        note,
    })
}

pub fn search(
    db: &Path,
    git: &Git,
    dir: &Path,
    embedder: Option<&Arc<dyn Embedder>>,
    ask: &Ask,
) -> Result<Answer, String> {
    let (ix, files) = prepare(db, git, dir)?;
    let paths = scope(&files, ask.path.as_deref());
    let all = scope(&files, None);
    let mut note = None;
    let mut by_vector = Vec::new();
    let mut by_note = Vec::new();
    if let Some(e) = embedder {
        ix.set_current(files.values())?;
        let (done, total) = ix.counts(e.tag())?;
        if done < total {
            note = Some(format!(
                "vectors cover {done} of {total} fragments; indexing continues in the background, words cover all"
            ));
            finish_later(
                db.to_owned(),
                dir,
                files.values().cloned().collect(),
                e.clone(),
            );
        }
        let scoped: Vec<String> = paths.keys().map(|b| (*b).to_owned()).collect();
        ix.set_current(scoped.iter())?;
        if done > 0 || ask.repo.is_some() {
            match e.embed(Role::Query, &[ask.query.as_str()]) {
                Ok(mut v) => {
                    if let Some(q) = v.pop() {
                        let (ids, bar) = ix.by_vector(e.tag(), &q)?;
                        by_vector = ids;
                        if let Some(repo) = ask.repo.as_deref() {
                            let ranked =
                                by_notes(&ix, &files, &paths, repo, (e.as_ref(), &q, bar))?;
                            by_note = ranked.chunks;
                            if ranked.note.is_some() {
                                note = ranked.note;
                            }
                        }
                    }
                }
                Err(err) => note = Some(format!("the query was not embedded ({err}); words only")),
            }
        }
    } else {
        let scoped: Vec<String> = paths.keys().map(|b| (*b).to_owned()).collect();
        ix.set_current(scoped.iter())?;
        note = Some("no embedding model is set in Settings, so this matched words only".into());
    }
    let by_symbol = ix.by_symbol(&ask.query)?;
    let by_words = ix.by_words(&ask.query)?;
    let ranked = fuse(&[
        (&by_note, NOTE_WEIGHT),
        (&by_symbol, 3.0),
        (&by_words, 1.0),
        (&by_vector, 1.0),
    ]);
    let limit = ask
        .limit
        .and_then(|l| usize::try_from(l).ok())
        .unwrap_or(LIMIT_DEFAULT)
        .clamp(1, LIMIT_MAX);
    let about_tests = ask.query.to_lowercase().contains("test");
    let mut picked = Vec::new();
    for (id, score) in ranked.into_iter().take(RANKED) {
        let Some((blob, start, end, symbol, text)) = ix.row(id)? else {
            continue;
        };
        let Some(path) = paths.get(blob.as_str()) else {
            continue;
        };
        let score = if !about_tests && is_test(path) {
            score * TEST_WEIGHT
        } else {
            score
        };
        picked.push((id, score, (*path).to_owned(), start, end, symbol, text));
    }
    picked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    picked.truncate(limit);
    ix.set_current(files.values())?;
    let mut results = Vec::new();
    for (id, score, path, start, end, symbol, text) in picked {
        let mut calls = ix.calls_of(id)?;
        calls.truncate(HIT_CALLS);
        let called_by = match symbol.as_deref().and_then(short) {
            Some(name) => {
                let (ids, _) = ix.callers(name, NEIGHBOURS)?;
                ix.places(&ids, &all)?.iter().map(label).collect()
            }
            None => Vec::new(),
        };
        let notes = notes_for(&ix, ask.repo.as_deref(), &path, symbol.as_deref())?;
        results.push(Hit {
            path,
            lines: format!("{start}-{end}"),
            symbol,
            score: (score * 1000.0).round() / 1000.0,
            text: shown(&text),
            calls,
            called_by,
            notes,
        });
    }
    if results.is_empty() && note.is_none() {
        note = Some(
            "nothing matched; an empty answer is not proof of absence, try other words or grep"
                .into(),
        );
    }
    Ok(Answer { results, note })
}

#[cfg(test)]
mod tests;
