use std::path::Path;

use mono_core::store::migration::{self, Ladder, Step};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::proto::Row;

pub const FILE: &str = "queue.db";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS outbox (
  seq INTEGER PRIMARY KEY,
  tenant TEXT NOT NULL,
  session TEXT,
  actor TEXT NOT NULL,
  clock INTEGER NOT NULL CHECK (clock >= 0),
  kind TEXT NOT NULL,
  body TEXT NOT NULL,
  UNIQUE (tenant, actor, clock)
);
CREATE TABLE IF NOT EXISTS inbox (
  seq INTEGER PRIMARY KEY,
  tenant TEXT NOT NULL,
  actor TEXT NOT NULL,
  clock INTEGER NOT NULL,
  kind TEXT NOT NULL,
  body TEXT NOT NULL,
  origin TEXT,
  UNIQUE (tenant, actor, clock)
);
CREATE TABLE IF NOT EXISTS mark (
  tenant TEXT NOT NULL,
  actor TEXT NOT NULL,
  clock INTEGER NOT NULL,
  PRIMARY KEY (tenant, actor)
);
CREATE TABLE IF NOT EXISTS live (
  tenant TEXT NOT NULL,
  session TEXT NOT NULL,
  owner_pid INTEGER NOT NULL,
  fencing INTEGER,
  expires_at TEXT,
  ended INTEGER NOT NULL DEFAULT 0 CHECK (ended IN (0, 1)),
  problem TEXT,
  PRIMARY KEY (tenant, session)
);
CREATE TABLE IF NOT EXISTS lost (
  tenant TEXT NOT NULL,
  session TEXT NOT NULL,
  PRIMARY KEY (tenant, session)
);
CREATE TABLE IF NOT EXISTS status (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
";

const LADDER: Ladder = Ladder {
    name: "the sync queue",
    base: 1,
    steps: &[Step::Sql(SCHEMA)],
};

/// A failure of the profile's sync queue database; the driver's error type stays in this module.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct Error(#[from] rusqlite::Error);

pub type Result<T> = std::result::Result<T, Error>;

fn refused(e: migration::Error) -> Error {
    Error(match e {
        migration::Error::Step { sql, .. } | migration::Error::Sql { sql, .. } => sql,
        refusal => rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
            Some(refusal.to_string()),
        ),
    })
}

pub(crate) fn stamp(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn uint(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Live {
    pub tenant: String,
    pub session: String,
    pub owner_pid: i64,
    pub fencing: Option<u64>,
    pub expires_at: Option<String>,
    pub ended: bool,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Queued {
    pub seq: i64,
    pub tenant: String,
    pub session: Option<String>,
    pub row: Row,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Status {
    pub running: bool,
    pub pid: Option<i32>,
    pub heartbeat_at: Option<String>,
    pub queued: usize,
    pub last_push_at: Option<String>,
    pub last_error: Option<String>,
    pub log: Option<String>,
    pub leases: Vec<Live>,
}

pub struct Queue {
    conn: Connection,
    dir: std::path::PathBuf,
}

impl std::fmt::Debug for Queue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Queue")
    }
}

pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

pub(crate) fn private_db(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)?;
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        match std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

pub fn alive(pid: i64) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    !matches!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
        Err(nix::errno::Errno::ESRCH)
    )
}

impl Queue {
    pub fn open(dir: &Path) -> Result<Self> {
        for hardened in [private_dir(dir), private_db(&dir.join(FILE))] {
            if let Err(e) = hardened {
                tracing::warn!(dir = %dir.display(), "queue not made private: {e}");
            }
        }
        let mut conn = Connection::open(dir.join(FILE))?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        conn.execute_batch("PRAGMA journal_mode = WAL;")?;
        LADDER.apply(&mut conn).map_err(refused)?;
        Ok(Self {
            conn,
            dir: dir.to_owned(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn enqueue(&self, tenant: &str, session: Option<&str>, rows: &[Row]) -> Result<usize> {
        let mut put = self.conn.prepare(
            "INSERT OR IGNORE INTO outbox (tenant, session, actor, clock, kind, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        let mut n = 0;
        for r in rows {
            n += put.execute(params![
                tenant,
                session,
                r.actor,
                int(r.clock),
                r.kind,
                r.body
            ])?;
        }
        Ok(n)
    }

    pub fn live(&self, tenant: &str, session: &str, owner_pid: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM lost WHERE tenant = ?1 AND session = ?2",
            params![tenant, session],
        )?;
        self.conn.execute(
            "INSERT INTO live (tenant, session, owner_pid) VALUES (?1, ?2, ?3) \
             ON CONFLICT (tenant, session) DO UPDATE SET owner_pid = excluded.owner_pid, ended = 0",
            params![tenant, session, owner_pid],
        )?;
        Ok(())
    }

    pub fn end(&self, tenant: &str, session: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE live SET ended = 1 WHERE tenant = ?1 AND session = ?2",
            params![tenant, session],
        )?;
        Ok(n > 0)
    }

    pub fn status(&self) -> Result<Status> {
        let get = |k: &str| -> Result<Option<String>> {
            self.conn
                .query_row("SELECT value FROM status WHERE key = ?1", params![k], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(Error::from)
        };
        let pid = get("pid")?.and_then(|p| p.parse::<i32>().ok());
        let stopped = get("stopped")?.is_some();
        let queued: i64 = self
            .conn
            .query_row("SELECT count(*) FROM outbox", [], |r| r.get(0))?;
        Ok(Status {
            running: !stopped && pid.is_some_and(|p| alive(i64::from(p))),
            pid,
            heartbeat_at: get("heartbeat_at")?,
            queued: usize::try_from(queued).unwrap_or(0),
            last_push_at: get("last_push_at")?,
            last_error: get("last_error")?,
            log: get("log")?,
            leases: self.lives()?,
        })
    }

    pub fn inbox(&self, after: i64, limit: usize) -> Result<Vec<(i64, String, Row)>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, tenant, actor, clock, kind, body, origin FROM inbox WHERE seq > ?1 \
             ORDER BY seq LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![after, i64::try_from(limit).unwrap_or(i64::MAX)],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    Row {
                        actor: r.get(2)?,
                        clock: uint(r.get(3)?),
                        kind: r.get(4)?,
                        body: r.get(5)?,
                        origin: r.get(6)?,
                    },
                ))
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn lives(&self) -> Result<Vec<Live>> {
        let mut stmt = self.conn.prepare(
            "SELECT tenant, session, owner_pid, fencing, expires_at, ended, problem FROM live \
             ORDER BY tenant, session",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Live {
                tenant: r.get(0)?,
                session: r.get(1)?,
                owner_pid: r.get(2)?,
                fencing: r.get::<_, Option<i64>>(3)?.map(uint),
                expires_at: r.get(4)?,
                ended: r.get(5)?,
                problem: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn set_status(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(v) => self.conn.execute(
                "INSERT INTO status (key, value) VALUES (?1, ?2) \
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key, v],
            )?,
            None => self
                .conn
                .execute("DELETE FROM status WHERE key = ?1", params![key])?,
        };
        Ok(())
    }

    pub(crate) fn pending(&self, limit: usize) -> Result<Vec<Queued>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, tenant, session, actor, clock, kind, body FROM outbox \
             ORDER BY actor, clock, seq LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
            Ok(Queued {
                seq: r.get(0)?,
                tenant: r.get(1)?,
                session: r.get(2)?,
                row: Row {
                    actor: r.get(3)?,
                    clock: uint(r.get(4)?),
                    kind: r.get(5)?,
                    body: r.get(6)?,
                    origin: None,
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn done(&self, seqs: &[i64]) -> Result<()> {
        let mut del = self.conn.prepare("DELETE FROM outbox WHERE seq = ?1")?;
        for s in seqs {
            del.execute(params![s])?;
        }
        Ok(())
    }

    pub(crate) fn waiting(&self, tenant: &str, session: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM outbox WHERE tenant = ?1 AND session = ?2 LIMIT 1",
                params![tenant, session],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub(crate) fn orphan_sessions(&self) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO live (tenant, session, owner_pid, ended) \
             SELECT DISTINCT tenant, session, 0, 1 FROM outbox WHERE session IS NOT NULL",
            [],
        )?;
        Ok(())
    }

    pub(crate) fn set_lease(&self, l: &Live) -> Result<()> {
        self.conn.execute(
            "UPDATE live SET fencing = ?3, expires_at = ?4, problem = ?5, ended = ?6 \
             WHERE tenant = ?1 AND session = ?2",
            params![
                l.tenant,
                l.session,
                l.fencing.map(int),
                l.expires_at,
                l.problem,
                l.ended
            ],
        )?;
        Ok(())
    }

    pub(crate) fn lose(&self, tenant: &str, session: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO lost (tenant, session) VALUES (?1, ?2)",
            params![tenant, session],
        )?;
        Ok(())
    }

    pub(crate) fn lost(&self, tenant: &str, session: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM lost WHERE tenant = ?1 AND session = ?2",
                params![tenant, session],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub(crate) fn drop_session(&self, tenant: &str, session: &str) -> Result<usize> {
        self.conn.execute(
            "DELETE FROM lost WHERE tenant = ?1 AND session = ?2",
            params![tenant, session],
        )?;
        self.conn
            .execute(
                "DELETE FROM outbox WHERE tenant = ?1 AND session = ?2",
                params![tenant, session],
            )
            .map_err(Error::from)
    }

    pub(crate) fn forget(&self, tenant: &str, session: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM live WHERE tenant = ?1 AND session = ?2",
            params![tenant, session],
        )?;
        Ok(())
    }

    pub(crate) fn mark(&self, tenant: &str) -> Result<std::collections::BTreeMap<String, u64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT actor, clock FROM mark WHERE tenant = ?1")?;
        let rows = stmt.query_map(params![tenant], |r| Ok((r.get(0)?, uint(r.get(1)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn take_in(&self, tenant: &str, rows: &[Row]) -> Result<usize> {
        let mut n = 0;
        for r in rows {
            n += self.conn.execute(
                "INSERT OR IGNORE INTO inbox (tenant, actor, clock, kind, body, origin) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![tenant, r.actor, int(r.clock), r.kind, r.body, r.origin],
            )?;
            self.conn.execute(
                "INSERT INTO mark (tenant, actor, clock) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (tenant, actor) DO UPDATE SET clock = max(clock, excluded.clock)",
                params![tenant, r.actor, int(r.clock)],
            )?;
        }
        Ok(n)
    }
}

pub(crate) fn now_text() -> String {
    stamp(OffsetDateTime::now_utc())
}

#[cfg(test)]
mod tests;
