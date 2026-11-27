use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mono_core::events::{Bus, Event};
use mono_core::redact::redact_text;
use rusqlite::{Connection, Transaction, params};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{Detail, Entry, Filters, Hit, Kind, Source, TraceRow};

const QUEUE: usize = 4096;
const BATCH: usize = 512;
const SEND_WAIT: Duration = Duration::from_secs(2);
pub const PAYLOAD_MAX: usize = 16 * 1024 * 1024;
pub const FTS_MAX: usize = 64 * 1024;
pub const HITS_MAX: u32 = 200;
pub const DETAIL_MAX: usize = 256 * 1024;
const CALL_SOURCES: [Source; 2] = [Source::PreHook, Source::Shim];
const EXCERPT: usize = 400;
const LEVEL: i32 = 3;
pub const CLOSE_WAIT: Duration = Duration::from_secs(5);
const BUSY: Duration = Duration::from_secs(5);
const TOOL_KINDS: [Kind; 5] = [
    Kind::ToolCall,
    Kind::Command,
    Kind::FileRead,
    Kind::FileWrite,
    Kind::Net,
];

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS audit_payload (
  id INTEGER PRIMARY KEY,
  bytes BLOB NOT NULL,
  size INTEGER NOT NULL,
  sha256 TEXT NOT NULL,
  truncated INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS audit_event (
  id INTEGER PRIMARY KEY,
  at TEXT NOT NULL,
  session TEXT NOT NULL,
  repo TEXT,
  kind TEXT NOT NULL,
  actor TEXT NOT NULL,
  subject TEXT NOT NULL,
  cwd TEXT,
  outcome TEXT NOT NULL,
  payload_ref INTEGER REFERENCES audit_payload(id),
  policy_rule TEXT,
  parent INTEGER REFERENCES audit_event(id)
);
CREATE INDEX IF NOT EXISTS audit_event_session ON audit_event(session, at);
CREATE INDEX IF NOT EXISTS audit_event_repo ON audit_event(repo, kind, at);
CREATE INDEX IF NOT EXISTS audit_event_subject ON audit_event(subject);
CREATE VIRTUAL TABLE IF NOT EXISTS audit_fts
  USING fts5(subject, body, content='', contentless_delete=1);
";

const ADD_SOURCE: &str =
    "ALTER TABLE audit_event ADD COLUMN source TEXT NOT NULL DEFAULT 'unknown'";

const ADD_LINKS: &str = "
ALTER TABLE audit_event ADD COLUMN tool_use_id TEXT;
ALTER TABLE audit_event ADD COLUMN request_id TEXT;
ALTER TABLE audit_event ADD COLUMN wire_bytes INTEGER;
ALTER TABLE audit_event ADD COLUMN hits INTEGER;
CREATE INDEX IF NOT EXISTS audit_event_tool_use ON audit_event(tool_use_id);
CREATE TABLE IF NOT EXISTS audit_tool_use (
  tool_use_id TEXT PRIMARY KEY,
  response_event INTEGER NOT NULL,
  request_event INTEGER,
  tool TEXT NOT NULL,
  input TEXT NOT NULL,
  input_size INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS audit_tool_use_response ON audit_tool_use(response_event);
";

const ADD_MARKS: &str = "CREATE TABLE IF NOT EXISTS audit_mark (name TEXT PRIMARY KEY)";

const REPO_BACKFILL: &str = "repo_backfill";

const ADD_USAGE: &str = "
ALTER TABLE audit_event ADD COLUMN model TEXT;
ALTER TABLE audit_event ADD COLUMN tokens INTEGER;
";

const MIGRATIONS: [&str; 5] = [SCHEMA, ADD_SOURCE, ADD_LINKS, ADD_MARKS, ADD_USAGE];

pub const TRACE_MAX: u32 = 20_000;

pub const TRAFFIC_MAX: usize = 4 * 1024 * 1024;

const HIT_COLUMNS: &str = "e.id, e.at, e.session, e.repo, e.kind, e.actor, e.subject, e.cwd,
    e.outcome, e.policy_rule, e.parent, p.bytes, p.truncated, e.source,
    e.tool_use_id, t.tool, e.wire_bytes, e.hits";
const HIT_FROM: &str = "audit_event e LEFT JOIN audit_payload p ON p.id = e.payload_ref
    LEFT JOIN audit_tool_use t ON t.tool_use_id = e.tool_use_id";

#[derive(Debug, thiserror::Error)]
pub enum AuditError {
    #[error("audit store: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("audit store is closed")]
    Closed,
    #[error("audit queue full; event dropped and counted")]
    Dropped,
    #[error("audit store: {0}")]
    Io(String),
}

impl AuditError {
    fn io(e: impl std::fmt::Display) -> Self {
        Self::Io(e.to_string())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Expired {
    pub payloads: usize,
    pub rows: usize,
}

enum Msg {
    Append(i64, Box<Entry>),
    Expire {
        repo: Option<String>,
        cutoff: String,
        rows: bool,
        reply: SyncSender<Result<Expired, String>>,
    },
    Flush(SyncSender<()>),
    Backfill {
        pairs: Vec<(String, String)>,
        reply: SyncSender<Result<usize, String>>,
    },
    Remask {
        values: Vec<mono_core::redact::Named>,
        reply: SyncSender<Result<Remasked, String>>,
    },
}

pub struct AuditStore {
    tx: Mutex<Option<SyncSender<Msg>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    next: AtomicI64,
    dropped: AtomicU64,
    read: Mutex<Connection>,
}

impl std::fmt::Debug for AuditStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditStore")
            .field("next", &self.next.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

pub(crate) fn stamp(at: OffsetDateTime) -> String {
    let at = at.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        at.millisecond()
    )
}

fn bound(text: Option<&str>) -> Result<Option<String>, AuditError> {
    text.map(|t| {
        OffsetDateTime::parse(t, &Rfc3339)
            .map(stamp)
            .map_err(|_| AuditError::Io("a time filter is not RFC 3339".into()))
    })
    .transpose()
}

pub(crate) fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    for (i, sql) in MIGRATIONS.iter().enumerate() {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let step = i64::try_from(i).unwrap_or(i64::MAX);
        if version > step {
            continue;
        }
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", step + 1)?;
        tx.commit()?;
    }
    Ok(())
}

fn connect(path: &Path) -> Result<Connection, AuditError> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY)?;
    conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(conn)
}

fn send_within(tx: &SyncSender<Msg>, mut msg: Msg, wait: Duration) -> Result<(), AuditError> {
    let start = Instant::now();
    let mut nap = Duration::from_micros(200);
    loop {
        match tx.try_send(msg) {
            Ok(()) => return Ok(()),
            Err(TrySendError::Disconnected(_)) => return Err(AuditError::Closed),
            Err(TrySendError::Full(back)) if start.elapsed() < wait => {
                msg = back;
                std::thread::sleep(nap);
                nap = (nap * 2).min(Duration::from_millis(20));
            }
            Err(TrySendError::Full(_)) => return Err(AuditError::Dropped),
        }
    }
}

impl AuditStore {
    pub fn open(path: &Path, bus: Option<Bus>) -> Result<Self, AuditError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(AuditError::io)?;
        }
        let mut write = connect(path)?;
        migrate(&mut write)?;
        let last: i64 =
            write.query_row("SELECT COALESCE(MAX(id), 0) FROM audit_event", [], |r| {
                r.get(0)
            })?;
        let read = connect(path)?;
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        let worker = std::thread::Builder::new()
            .name("mono-audit".into())
            .spawn(move || writer(write, &rx, bus.as_ref()))
            .map_err(AuditError::io)?;
        Ok(Self {
            tx: Mutex::new(Some(tx)),
            worker: Mutex::new(Some(worker)),
            next: AtomicI64::new(last),
            dropped: AtomicU64::new(0),
            read: Mutex::new(read),
        })
    }

    fn sender(&self) -> Result<SyncSender<Msg>, AuditError> {
        let tx = self.tx.lock().unwrap_or_else(PoisonError::into_inner);
        tx.clone().ok_or(AuditError::Closed)
    }

    pub fn append(&self, entry: Entry) -> Result<i64, AuditError> {
        let tx = self.sender()?;
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        if let Err(e) = send_within(&tx, Msg::Append(id, Box::new(entry)), SEND_WAIT) {
            if matches!(e, AuditError::Dropped) {
                self.dropped.fetch_add(1, Ordering::SeqCst);
            }
            return Err(e);
        }
        let lost = self.dropped.swap(0, Ordering::SeqCst);
        if lost > 0 {
            let mut notice =
                Entry::new(Kind::Audit, "app", "dropped", "error").with_source(Source::App);
            notice.payload = Some(format!(
                "{lost} audit events were dropped: the queue was full"
            ));
            let nid = self.next.fetch_add(1, Ordering::SeqCst) + 1;
            if send_within(&tx, Msg::Append(nid, Box::new(notice)), SEND_WAIT).is_err() {
                self.dropped.fetch_add(lost, Ordering::SeqCst);
            }
        }
        Ok(id)
    }

    pub fn flush(&self) -> Result<(), AuditError> {
        let (reply, done) = mpsc::sync_channel(1);
        self.sender()?
            .send(Msg::Flush(reply))
            .map_err(|_| AuditError::Closed)?;
        done.recv().map_err(|_| AuditError::Closed)
    }

    pub fn remask(&self, values: Vec<mono_core::redact::Named>) -> Result<Remasked, AuditError> {
        let (reply, done) = mpsc::sync_channel(1);
        self.sender()?
            .send(Msg::Remask { values, reply })
            .map_err(|_| AuditError::Closed)?;
        done.recv()
            .map_err(|_| AuditError::Closed)?
            .map_err(AuditError::Io)
    }

    pub fn backfill_repos(&self, pairs: Vec<(String, String)>) -> Result<usize, AuditError> {
        let (reply, done) = mpsc::sync_channel(1);
        self.sender()?
            .send(Msg::Backfill { pairs, reply })
            .map_err(|_| AuditError::Closed)?;
        done.recv()
            .map_err(|_| AuditError::Closed)?
            .map_err(AuditError::Io)
    }

    fn expire(
        &self,
        repo: Option<&str>,
        cutoff: String,
        rows: bool,
    ) -> Result<Expired, AuditError> {
        let (reply, done) = mpsc::sync_channel(1);
        let msg = Msg::Expire {
            repo: repo.map(str::to_owned),
            cutoff,
            rows,
            reply,
        };
        self.sender()?.send(msg).map_err(|_| AuditError::Closed)?;
        done.recv()
            .map_err(|_| AuditError::Closed)?
            .map_err(AuditError::Io)
    }

    pub fn retain(
        &self,
        repo: &str,
        days: u32,
        now: OffsetDateTime,
    ) -> Result<Expired, AuditError> {
        self.retain_in(Some(repo), days, now)
    }

    pub fn retain_all(&self, days: u32, now: OffsetDateTime) -> Result<Expired, AuditError> {
        let repos: Vec<String> = {
            let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
            let mut stmt =
                conn.prepare("SELECT DISTINCT repo FROM audit_event WHERE repo IS NOT NULL")?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        let mut all = self.retain_in(None, days, now)?;
        for repo in &repos {
            let done = self.retain_in(Some(repo), days, now)?;
            all.payloads += done.payloads;
            all.rows += done.rows;
        }
        Ok(all)
    }

    fn retain_in(
        &self,
        repo: Option<&str>,
        days: u32,
        now: OffsetDateTime,
    ) -> Result<Expired, AuditError> {
        let cutoff = stamp(now - time::Duration::days(i64::from(days)));
        let first = self.expire(repo, cutoff.clone(), false)?;
        let second = self.expire(repo, cutoff, true)?;
        Ok(Expired {
            payloads: first.payloads + second.payloads,
            rows: second.rows,
        })
    }

    #[cfg(test)]
    pub(crate) fn expire_payloads(
        &self,
        repo: &str,
        days: u32,
        now: OffsetDateTime,
    ) -> Result<Expired, AuditError> {
        let cutoff = stamp(now - time::Duration::days(i64::from(days)));
        self.expire(Some(repo), cutoff, false)
    }

    pub fn search(&self, query: &str, filters: &Filters) -> Result<Vec<Hit>, AuditError> {
        let fts = fts_query(query);
        self.select(&Select {
            fts,
            exact_subject: None,
            filters,
        })
    }

    pub fn explain(&self, path: &str, filters: &Filters) -> Result<Vec<Hit>, AuditError> {
        let phrase = format!("\"{}\"", path.replace('"', "\"\""));
        self.select(&Select {
            fts: (!path.trim().is_empty()).then_some(phrase),
            exact_subject: Some(path),
            filters,
        })
    }

    pub fn tool_events(
        &self,
        sessions: &[String],
    ) -> Result<std::collections::HashMap<String, u64>, AuditError> {
        let kinds = TOOL_KINDS.map(Kind::as_str);
        let sources = CALL_SOURCES.map(Source::as_str);
        let ids = serde_json::to_string(sessions).map_err(AuditError::io)?;
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn.prepare(
            "SELECT session, COUNT(*) FROM audit_event
             WHERE session IN (SELECT value FROM json_each(?1))
               AND kind IN (?2, ?3, ?4, ?5, ?6)
               AND source IN (?7, ?8)
             GROUP BY session",
        )?;
        let rows = stmt.query_map(
            params![
                ids, kinds[0], kinds[1], kinds[2], kinds[3], kinds[4], sources[0], sources[1]
            ],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (id, n) = row?;
            out.insert(id, u64::try_from(n).unwrap_or(0));
        }
        Ok(out)
    }

    fn select(&self, s: &Select<'_>) -> Result<Vec<Hit>, AuditError> {
        let f = s.filters;
        let kind = match f.kind.as_deref() {
            Some(k) => Some(
                Kind::parse(k)
                    .ok_or_else(|| AuditError::Io(format!("unknown kind `{}`", clip(k))))?
                    .as_str(),
            ),
            None => None,
        };
        let since = bound(f.since.as_deref())?;
        let until = bound(f.until.as_deref())?;
        let limit = f.limit.unwrap_or(50).clamp(1, HITS_MAX);
        let kinds = kinds_json(&f.kinds)?;
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn.prepare(&format!(
            "SELECT {HIT_COLUMNS}
             FROM {HIT_FROM}
             WHERE ((?1 IS NULL AND ?2 IS NULL)
                    OR e.subject = ?2
                    OR e.id IN (SELECT rowid FROM audit_fts WHERE audit_fts MATCH ?1))
               AND (?3 IS NULL OR e.session = ?3)
               AND (?4 IS NULL OR e.repo = ?4)
               AND (?5 IS NULL OR e.kind = ?5)
               AND (?6 IS NULL OR e.at >= ?6)
               AND (?7 IS NULL OR e.at <= ?7)
               AND (?9 IS NULL OR e.actor = ?9)
               AND (?10 IS NULL OR e.outcome = ?10
                    OR (?10 = 'exit' AND e.outcome LIKE 'exit:%'))
               AND (?11 IS NULL OR e.id > ?11)
               AND (?13 IS NULL OR e.kind IN (SELECT value FROM json_each(?13)))
               AND (?14 IS NULL OR e.parent = ?14)
               AND (?15 = 0 OR e.hits > 0 OR e.kind = 'redaction')
               AND (?16 IS NULL OR e.tool_use_id = ?16)
             ORDER BY CASE WHEN ?12 THEN e.id END ASC, e.id DESC LIMIT ?8"
        ))?;
        let rows = stmt.query_map(
            params![
                s.fts,
                s.exact_subject,
                f.session,
                f.repo,
                kind,
                since,
                until,
                limit,
                f.actor,
                f.outcome,
                f.after,
                f.ascending,
                kinds,
                f.parent,
                f.has_hits,
                f.tool_use_id
            ],
            hit,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn recent_sessions(&self, limit: usize) -> Result<Vec<(String, String)>, AuditError> {
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn.prepare(
            "SELECT session, MAX(at) FROM audit_event WHERE session <> 'engineer'
             GROUP BY session ORDER BY MAX(id) DESC LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = stmt.query_map(params![limit], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn latest_session(&self) -> Result<Option<String>, AuditError> {
        use rusqlite::OptionalExtension as _;
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let found = conn
            .query_row(
                "SELECT session FROM audit_event WHERE session <> 'engineer'
                 ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found)
    }

    pub fn trace(&self, session: &str) -> Result<Vec<TraceRow>, AuditError> {
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn.prepare(
            "SELECT e.id, e.at, e.kind, e.actor, e.subject, e.outcome, e.parent,
                    e.tool_use_id, e.hits, e.model, e.tokens, t.response_event
             FROM audit_event e
             LEFT JOIN audit_tool_use t
               ON e.kind = 'tool_call' AND t.tool_use_id = e.tool_use_id
             WHERE e.session = ?1
             ORDER BY e.id LIMIT ?2",
        )?;
        let count = |n: Option<i64>| n.map(|n| u64::try_from(n).unwrap_or(0));
        let rows = stmt.query_map(params![session, TRACE_MAX], |r| {
            Ok(TraceRow {
                id: r.get(0)?,
                at: r.get(1)?,
                kind: r.get(2)?,
                actor: r.get(3)?,
                subject: r.get(4)?,
                outcome: r.get(5)?,
                parent: r.get(6)?,
                tool_use_id: r.get(7)?,
                hits: count(r.get(8)?).map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
                model: r.get(9)?,
                tokens: count(r.get(10)?),
                asked_by: r.get(11)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn detail(&self, id: i64) -> Result<Option<Detail>, AuditError> {
        use rusqlite::OptionalExtension as _;
        let conn = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn.prepare(&format!(
            "SELECT {HIT_COLUMNS}
             FROM {HIT_FROM}
             WHERE e.id = ?1"
        ))?;
        let mut full: Option<Option<(String, bool)>> = None;
        let found = stmt
            .query_row(params![id], |r| {
                let h = hit(r)?;
                if h.kind != Kind::SecretUse.as_str() {
                    full = r.get::<_, Option<Vec<u8>>>(11)?.map(|b| whole(&b));
                }
                Ok(h)
            })
            .optional()?;
        Ok(found.map(|hit| {
            let (payload, cut, unreadable) = match full {
                Some(Some((text, more))) => (Some(text), more, false),
                Some(None) => (None, false, true),
                None => (None, false, false),
            };
            Detail {
                hit,
                payload,
                cut,
                unreadable,
            }
        }))
    }

    pub fn close(&self) -> bool {
        let tx = self
            .tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(tx) = tx else {
            return true;
        };
        let deadline = Instant::now() + CLOSE_WAIT;
        let (reply, done) = mpsc::sync_channel(1);
        let mut drained = send_within(&tx, Msg::Flush(reply), CLOSE_WAIT).is_ok()
            && done.recv_timeout(CLOSE_WAIT).is_ok();
        drop(tx);
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(w) = worker {
            while !w.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if !w.is_finished() {
                tracing::warn!("the audit writer did not stop in time; left running");
                drained = false;
            } else if w.join().is_err() {
                tracing::warn!("the audit writer panicked");
                drained = false;
            }
        }
        drained
    }
}

impl Drop for AuditStore {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

struct Select<'a> {
    fts: Option<String>,
    exact_subject: Option<&'a str>,
    filters: &'a Filters,
}

fn clip(text: &str) -> String {
    text.chars().take(64).collect()
}

pub(crate) fn fts_query(query: &str) -> Option<String> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

fn hit(r: &rusqlite::Row<'_>) -> rusqlite::Result<Hit> {
    let kind: String = r.get(4)?;
    let bytes: Option<Vec<u8>> = r.get(11)?;
    let secret = kind == Kind::SecretUse.as_str();
    Ok(Hit {
        id: r.get(0)?,
        at: r.get(1)?,
        session: r.get(2)?,
        repo: r.get(3)?,
        actor: r.get(5)?,
        subject: r.get(6)?,
        cwd: r.get(7)?,
        outcome: r.get(8)?,
        policy_rule: r.get(9)?,
        parent: r.get(10)?,
        excerpt: bytes.filter(|_| !secret).map(|b: Vec<u8>| excerpt(&b)),
        truncated: r.get::<_, Option<bool>>(12)?.unwrap_or(false),
        source: r.get(13)?,
        tool_use_id: r.get(14)?,
        tool: r.get(15)?,
        wire_bytes: r
            .get::<_, Option<i64>>(16)?
            .map(|n| u64::try_from(n).unwrap_or(0)),
        hits: r
            .get::<_, Option<i64>>(17)?
            .map(|n| u32::try_from(n).unwrap_or(0)),
        kind,
    })
}

fn kinds_json(kinds: &[String]) -> Result<Option<String>, AuditError> {
    if kinds.is_empty() {
        return Ok(None);
    }
    for k in kinds {
        if Kind::parse(k).is_none() {
            return Err(AuditError::Io(format!("unknown kind `{}`", clip(k))));
        }
    }
    serde_json::to_string(kinds)
        .map(Some)
        .map_err(AuditError::io)
}

pub(crate) fn whole(bytes: &[u8]) -> Option<(String, bool)> {
    use std::io::Read as _;
    let mut plain = Vec::new();
    zstd::stream::read::Decoder::new(bytes)
        .ok()?
        .take(DETAIL_MAX as u64 + 4)
        .read_to_end(&mut plain)
        .ok()?;
    let more = plain.len() > DETAIL_MAX;
    plain.truncate(DETAIL_MAX);
    let end = match std::str::from_utf8(&plain) {
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => plain.len(),
    };
    plain.truncate(end);
    Some((String::from_utf8_lossy(&plain).into_owned(), more))
}

fn excerpt(bytes: &[u8]) -> String {
    use std::io::Read as _;
    let mut plain = Vec::new();
    if let Ok(d) = zstd::stream::read::Decoder::new(bytes) {
        let _ = d.take(EXCERPT as u64 * 4).read_to_end(&mut plain);
    }
    String::from_utf8_lossy(&plain)
        .chars()
        .take(EXCERPT)
        .collect()
}

pub(crate) fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn writer(mut conn: Connection, rx: &Receiver<Msg>, bus: Option<&Bus>) {
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while batch.len() < BATCH {
            match rx.try_recv() {
                Ok(m) => batch.push(m),
                Err(_) => break,
            }
        }
        let mut appended = Vec::new();
        let mut after = Vec::new();
        for msg in batch {
            match msg {
                Msg::Append(id, entry) => appended.push((id, entry)),
                other => after.push(other),
            }
        }
        if !appended.is_empty() {
            let written = write_batch(&mut conn, &appended);
            if let Some(bus) = bus {
                for id in written {
                    bus.publish(Event::Audit(id));
                }
            }
        }
        for msg in after {
            match msg {
                Msg::Flush(reply) => {
                    let _ = reply.send(());
                }
                Msg::Expire {
                    repo,
                    cutoff,
                    rows,
                    reply,
                } => {
                    let done = expire(&mut conn, repo.as_deref(), &cutoff, rows)
                        .map_err(mono_core::err::text);
                    let _ = reply.send(done);
                }
                Msg::Backfill { pairs, reply } => {
                    let done = backfill(&mut conn, &pairs).map_err(mono_core::err::text);
                    let _ = reply.send(done);
                }
                Msg::Remask { values, reply } => {
                    let done = remask::remask(&mut conn, &values).map_err(mono_core::err::text);
                    let _ = reply.send(done);
                }
                Msg::Append(..) => {}
            }
        }
    }
}

fn backfill(conn: &mut Connection, pairs: &[(String, String)]) -> rusqlite::Result<usize> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let done: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM audit_mark WHERE name = ?1)",
        [REPO_BACKFILL],
        |r| r.get(0),
    )?;
    if done {
        return Ok(0);
    }
    let mut filled = 0;
    {
        let mut set =
            tx.prepare("UPDATE audit_event SET repo = ?2 WHERE session = ?1 AND repo IS NULL")?;
        for (session, repo) in pairs {
            filled += set.execute([session, repo])?;
        }
    }
    tx.execute("INSERT INTO audit_mark (name) VALUES (?1)", [REPO_BACKFILL])?;
    tx.commit()?;
    Ok(filled)
}

fn write_batch(conn: &mut Connection, batch: &[(i64, Box<Entry>)]) -> Vec<i64> {
    let all = |conn: &mut Connection| -> rusqlite::Result<()> {
        let tx = conn.transaction()?;
        for (id, entry) in batch {
            insert(&tx, *id, entry)?;
        }
        tx.commit()
    };
    if all(conn).is_ok() {
        return batch.iter().map(|(id, _)| *id).collect();
    }
    let mut written = Vec::new();
    for (id, entry) in batch {
        let one = conn.transaction().and_then(|tx| {
            insert(&tx, *id, entry)?;
            tx.commit()
        });
        match one {
            Ok(()) => written.push(*id),
            Err(e) => tracing::warn!(id, "audit event not written: {e}"),
        }
    }
    written
}

pub(crate) fn digest_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

fn pack(bytes: &[u8]) -> rusqlite::Result<Vec<u8>> {
    zstd::bulk::compress(bytes, LEVEL)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

fn insert_payload(
    tx: &Transaction<'_>,
    clean: &str,
    cap: usize,
    full: usize,
) -> rusqlite::Result<(i64, String)> {
    let kept = cut(clean, cap);
    let full = full.max(clean.len());
    let bytes = pack(kept.as_bytes())?;
    tx.prepare(
        "INSERT INTO audit_payload (bytes, size, sha256, truncated) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![
        bytes,
        i64::try_from(full).unwrap_or(i64::MAX),
        digest_hex(kept.as_bytes()),
        kept.len() < full
    ])?;
    Ok((tx.last_insert_rowid(), cut(kept, FTS_MAX).to_owned()))
}

const DECISION_OF: &str = "(SELECT id FROM audit_event
    WHERE ?14 IS NOT NULL AND ?17 AND tool_use_id = ?14
      AND source IN ('pre_hook', 'shim') ORDER BY id LIMIT 1)";

fn insert(tx: &Transaction<'_>, id: i64, e: &Entry) -> rusqlite::Result<()> {
    let payload = match (&e.redacted, &e.payload, e.kind) {
        (_, _, Kind::SecretUse) | (None, None, _) => None,
        (Some(r), _, _) => Some(insert_payload(tx, r.text(), TRAFFIC_MAX, r.full())?),
        (None, Some(text), _) => {
            let clean = redact_text(text);
            Some(insert_payload(tx, &clean, PAYLOAD_MAX, clean.len())?)
        }
    };
    let subject = redact_text(&e.subject);
    tx.prepare(&format!(
        "INSERT INTO audit_event (id, at, session, repo, kind, actor, subject, cwd,
           outcome, payload_ref, policy_rule, parent, source,
           tool_use_id, request_id, wire_bytes, hits, model, tokens)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
           COALESCE((SELECT id FROM audit_event WHERE id = ?12), {DECISION_OF}),
           ?13, ?14, ?15, ?16, ?18, ?19, ?20)"
    ))?
    .execute(params![
        id,
        stamp(e.at),
        e.session.as_deref().unwrap_or("engineer"),
        e.repo,
        e.kind.as_str(),
        e.actor,
        subject,
        e.cwd.as_deref().map(redact_text),
        e.outcome,
        payload.as_ref().map(|p| p.0),
        e.policy_rule,
        e.parent,
        e.source.as_str(),
        e.tool_use_id,
        e.request_id,
        e.wire_bytes.map(|b| i64::try_from(b).unwrap_or(i64::MAX)),
        e.kind == Kind::Output,
        e.hits,
        e.model,
        e.tokens.map(|t| i64::try_from(t).unwrap_or(i64::MAX))
    ])?;
    for t in &e.tool_uses {
        tx.prepare(
            "INSERT OR REPLACE INTO audit_tool_use
               (tool_use_id, response_event, request_event, tool, input, input_size)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            t.id,
            id,
            e.parent,
            t.name,
            t.input,
            i64::try_from(t.size.max(t.input.len())).unwrap_or(i64::MAX)
        ])?;
    }
    let body = payload.map(|p| p.1).unwrap_or_default();
    tx.prepare("INSERT INTO audit_fts (rowid, subject, body) VALUES (?1, ?2, ?3)")?
        .execute(params![id, subject, body])?;
    Ok(())
}

fn expire(
    conn: &mut Connection,
    repo: Option<&str>,
    cutoff: &str,
    rows: bool,
) -> rusqlite::Result<Expired> {
    let tx = conn.transaction()?;
    let old = "SELECT id FROM audit_event WHERE repo IS ?1 AND at < ?2";
    let refs: Vec<i64> = tx
        .prepare("SELECT payload_ref FROM audit_event WHERE repo IS ?1 AND at < ?2 AND payload_ref IS NOT NULL")?
        .query_map(params![repo, cutoff], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    tx.execute(
        "UPDATE audit_event SET payload_ref = NULL WHERE repo IS ?1 AND at < ?2",
        params![repo, cutoff],
    )?;
    tx.execute(
        &format!(
            "DELETE FROM audit_tool_use WHERE response_event IN ({old})
               OR request_event IN ({old})"
        ),
        params![repo, cutoff],
    )?;
    let mut payloads = 0;
    for id in refs {
        payloads += tx.execute("DELETE FROM audit_payload WHERE id = ?1", params![id])?;
    }
    let mut removed = 0;
    if rows {
        tx.execute(
            &format!("DELETE FROM audit_fts WHERE rowid IN ({old})"),
            params![repo, cutoff],
        )?;
        tx.execute(
            &format!("UPDATE audit_event SET parent = NULL WHERE parent IN ({old})"),
            params![repo, cutoff],
        )?;
        removed = tx.execute(
            "DELETE FROM audit_event WHERE repo IS ?1 AND at < ?2",
            params![repo, cutoff],
        )?;
    } else {
        reindex_subjects(&tx, old, repo, cutoff)?;
    }
    tx.commit()?;
    Ok(Expired {
        payloads,
        rows: removed,
    })
}

fn reindex_subjects(
    tx: &Transaction<'_>,
    old: &str,
    repo: Option<&str>,
    cutoff: &str,
) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare(&format!(
        "SELECT e.id, e.subject FROM audit_event e WHERE e.id IN ({old})"
    ))?;
    let pairs: Vec<(i64, String)> = stmt
        .query_map(params![repo, cutoff], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, subject) in pairs {
        tx.execute("DELETE FROM audit_fts WHERE rowid = ?1", params![id])?;
        tx.execute(
            "INSERT INTO audit_fts (rowid, subject, body) VALUES (?1, ?2, '')",
            params![id, subject],
        )?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn payload_text(conn: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    use rusqlite::OptionalExtension as _;
    let bytes: Option<Option<Vec<u8>>> = conn
        .query_row(
            "SELECT p.bytes FROM audit_event e LEFT JOIN audit_payload p ON p.id = e.payload_ref
             WHERE e.id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(bytes.flatten().map(|b| {
        let plain = zstd::stream::decode_all(&b[..]).unwrap_or_default();
        String::from_utf8_lossy(&plain).into_owned()
    }))
}

mod cache;
mod link;
mod remask;

pub use cache::{CacheState, Ttl, ttl_of};
pub use remask::Remasked;

#[cfg(test)]
mod tests;
