use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use mono_core::store::migration::{self, Ladder, Step};
use rusqlite::{Connection, OptionalExtension as _, params};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::proto::Row;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("store: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Refused(&'static str),
    #[error("{0}")]
    Schema(#[from] migration::Error),
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub const NO_PROFILE: &str = "a sync user names its profile: person/profile";
pub const OTHER_PROFILE: &str = "the join code is for another profile";

pub fn profile_part(user: &str) -> Option<&str> {
    user.rsplit_once('/')
        .map(|(person, profile)| (person.trim(), profile.trim()))
        .filter(|(person, profile)| !person.is_empty() && !profile.is_empty())
        .map(|(_, profile)| profile)
}

const DIRECTORY: &str = "
CREATE TABLE IF NOT EXISTS device (
  id TEXT PRIMARY KEY,
  user TEXT NOT NULL,
  actor TEXT NOT NULL,
  enrolled_at TEXT NOT NULL,
  revoked_at TEXT
);
CREATE TABLE IF NOT EXISTS tenant (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('personal', 'team')),
  name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS member (
  tenant TEXT NOT NULL REFERENCES tenant(id),
  user TEXT NOT NULL,
  admin INTEGER NOT NULL DEFAULT 0 CHECK (admin IN (0, 1)),
  PRIMARY KEY (tenant, user)
);
CREATE TABLE IF NOT EXISTS lease (
  tenant TEXT NOT NULL,
  session TEXT NOT NULL,
  device TEXT NOT NULL,
  fencing INTEGER NOT NULL CHECK (fencing > 0),
  expires_at TEXT NOT NULL,
  released INTEGER NOT NULL DEFAULT 0 CHECK (released IN (0, 1)),
  PRIMARY KEY (tenant, session)
);
CREATE TABLE IF NOT EXISTS invite (
  code_hash TEXT PRIMARY KEY,
  user TEXT NOT NULL,
  tenant TEXT REFERENCES tenant(id),
  expires_at TEXT NOT NULL,
  used_at TEXT
);
CREATE TABLE IF NOT EXISTS allow (
  net TEXT PRIMARY KEY,
  at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tenant_ban (
  tenant TEXT NOT NULL REFERENCES tenant(id),
  device TEXT NOT NULL REFERENCES device(id),
  at TEXT NOT NULL,
  PRIMARY KEY (tenant, device)
);
";

const LOG: &str = "
CREATE TABLE IF NOT EXISTS row (
  seq INTEGER PRIMARY KEY,
  actor TEXT NOT NULL,
  clock INTEGER NOT NULL CHECK (clock >= 0),
  kind TEXT NOT NULL,
  body TEXT NOT NULL,
  by_device TEXT NOT NULL,
  at TEXT NOT NULL,
  UNIQUE (actor, clock)
);
";

fn stamp(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

fn hash(code: &str) -> String {
    Sha256::digest(code.trim().as_bytes())
        .iter()
        .fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        })
}

const DIRECTORY_LADDER: Ladder = Ladder {
    name: "the sync server database",
    base: 1,
    steps: &[Step::Run(directory)],
};

const LOG_LADDER: Ladder = Ladder {
    name: "a sync tenant log",
    base: 1,
    steps: &[Step::Sql(LOG)],
};

fn directory(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(DIRECTORY)?;
    let has: bool = conn.query_row(
        "SELECT count(*) > 0 FROM pragma_table_info('invite') WHERE name = 'by_user'",
        [],
        |r| r.get(0),
    )?;
    if !has {
        conn.execute_batch("ALTER TABLE invite ADD COLUMN by_user TEXT;")?;
    }
    Ok(())
}

fn open(path: &Path, ladder: &Ladder) -> Result<Connection> {
    crate::queue::private_db(path)?;
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
    ladder.apply(&mut conn)?;
    Ok(conn)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub user: String,
    pub actor: String,
    pub revoked: bool,
}

pub struct Directory {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for Directory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Directory")
    }
}

struct Invite {
    user: String,
    tenant: Option<String>,
    by: Option<String>,
}

fn spendable(c: &Connection, code: &str, now: OffsetDateTime) -> Result<Invite> {
    let found = c
        .query_row(
            "SELECT user, tenant, expires_at, used_at, by_user FROM invite WHERE code_hash = ?1",
            params![hash(code)],
            |r| {
                let spent: Option<String> = r.get(3)?;
                let expires: String = r.get(2)?;
                let invite = Invite {
                    user: r.get(0)?,
                    tenant: r.get(1)?,
                    by: r.get(4)?,
                };
                Ok((invite, expires, spent))
            },
        )
        .optional()?;
    let Some((invite, expires, spent)) = found else {
        return Err(StoreError::Refused("the join code is not known"));
    };
    if spent.is_some() {
        return Err(StoreError::Refused("the join code was used already"));
    }
    let expires = OffsetDateTime::parse(&expires, &Rfc3339)
        .map_err(|_| StoreError::Refused("the join code is damaged"))?;
    if now >= expires {
        return Err(StoreError::Refused("the join code expired"));
    }
    Ok(invite)
}

pub const BAD_ACTOR: &str = "the actor is not a valid name";
pub const OTHER_ACTOR: &str = "this actor belongs to another user";

fn actor_name(actor: &str) -> bool {
    (1..=128).contains(&actor.len())
        && actor
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn person(user: &str) -> &str {
    user.rsplit_once('/').map_or(user, |(p, _)| p.trim())
}

fn actor_free(c: &Connection, actor: &str, user: &str, foreign: bool) -> Result<bool> {
    let mut stmt = c.prepare("SELECT DISTINCT user FROM device WHERE actor = ?1")?;
    let holders = stmt
        .query_map(params![actor], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(holders
        .iter()
        .all(|h| h == user || (!foreign && person(h) == person(user))))
}

fn has_devices(c: &Connection, user: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM device WHERE user = ?1 LIMIT 1",
        params![user],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

pub fn personal(user: &str) -> String {
    format!("personal:{user}")
}

impl Directory {
    pub fn allow_list(&self) -> Result<Vec<crate::allow::Net>> {
        let c = self.conn();
        let mut stmt = c.prepare("SELECT net FROM allow ORDER BY net")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            if let Ok(n) = crate::allow::Net::parse(&r?) {
                out.push(n);
            }
        }
        Ok(out)
    }

    pub fn allow_add(&self, net: &crate::allow::Net, now: OffsetDateTime) -> Result<bool> {
        Ok(self.conn().execute(
            "INSERT OR IGNORE INTO allow (net, at) VALUES (?1, ?2)",
            params![net.to_string(), stamp(now)],
        )? > 0)
    }

    pub fn allow_remove(&self, net: &crate::allow::Net) -> Result<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM allow WHERE net = ?1", params![net.to_string()])?
            > 0)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let conn = open(path, &DIRECTORY_LADDER)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn create_team(&self, id: &str, name: &str, admin: &str) -> Result<()> {
        let c = self.conn();
        c.execute(
            "INSERT INTO tenant (id, kind, name) VALUES (?1, 'team', ?2)",
            params![id, name],
        )?;
        c.execute(
            "INSERT OR REPLACE INTO member (tenant, user, admin) VALUES (?1, ?2, 1)",
            params![id, admin],
        )?;
        Ok(())
    }

    pub fn invite(
        &self,
        code: &str,
        user: &str,
        tenant: Option<&str>,
        expires: OffsetDateTime,
    ) -> Result<()> {
        self.invite_by(code, (user, tenant), None, expires)
    }

    pub fn invite_by(
        &self,
        code: &str,
        (user, tenant): (&str, Option<&str>),
        by: Option<&str>,
        expires: OffsetDateTime,
    ) -> Result<()> {
        if profile_part(user).is_none() {
            return Err(StoreError::Refused(NO_PROFILE));
        }
        let c = self.conn();
        if let Some(t) = tenant {
            let known: Option<String> = c
                .query_row("SELECT id FROM tenant WHERE id = ?1", params![t], |r| {
                    r.get(0)
                })
                .optional()?;
            known.ok_or(StoreError::Refused("no such tenant"))?;
        }
        c.execute(
            "INSERT INTO invite (code_hash, user, tenant, expires_at, by_user) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![hash(code), user, tenant, stamp(expires), by],
        )?;
        Ok(())
    }

    pub fn enroll(
        &self,
        code: &str,
        (actor, profile): (&str, &str),
        now: OffsetDateTime,
    ) -> Result<Device> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let Invite { user, tenant, by } = spendable(&tx, code, now)?;
        if profile_part(&user) != Some(profile) {
            return Err(StoreError::Refused(OTHER_PROFILE));
        }
        if !actor_name(actor) {
            return Err(StoreError::Refused(BAD_ACTOR));
        }
        let foreign = by.as_deref().is_some_and(|b| b != user);
        if !actor_free(&tx, actor, &user, foreign)? {
            return Err(StoreError::Refused(OTHER_ACTOR));
        }
        if foreign && has_devices(&tx, &user)? {
            return Err(StoreError::Refused(
                "this code adds an existing user to a team: join with it from that user's device",
            ));
        }
        let id = uuid::Uuid::new_v4().to_string();
        tx.execute(
            "UPDATE invite SET used_at = ?2 WHERE code_hash = ?1",
            params![hash(code), stamp(now)],
        )?;
        tx.execute(
            "INSERT INTO device (id, user, actor, enrolled_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, user, actor, stamp(now)],
        )?;
        let mine = personal(&user);
        tx.execute(
            "INSERT OR IGNORE INTO tenant (id, kind, name) VALUES (?1, 'personal', ?2)",
            params![mine, user],
        )?;
        for t in std::iter::once(mine.as_str()).chain(tenant.as_deref()) {
            tx.execute(
                "INSERT OR IGNORE INTO member (tenant, user) VALUES (?1, ?2)",
                params![t, user],
            )?;
        }
        tx.commit()?;
        Ok(Device {
            id,
            user,
            actor: actor.to_owned(),
            revoked: false,
        })
    }

    pub fn device(&self, id: &str) -> Result<Option<Device>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT id, user, actor, revoked_at IS NOT NULL FROM device WHERE id = ?1",
                params![id],
                |r| {
                    Ok(Device {
                        id: r.get(0)?,
                        user: r.get(1)?,
                        actor: r.get(2)?,
                        revoked: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT id, user, actor, revoked_at IS NOT NULL FROM device ORDER BY enrolled_at, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Device {
                id: r.get(0)?,
                user: r.get(1)?,
                actor: r.get(2)?,
                revoked: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn revoke(&self, id: &str, now: OffsetDateTime) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE device SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
            params![id, stamp(now)],
        )?;
        Ok(n > 0)
    }

    pub fn tenants_of(&self, user: &str) -> Result<Vec<String>> {
        let c = self.conn();
        let mut stmt = c.prepare("SELECT tenant FROM member WHERE user = ?1 ORDER BY tenant")?;
        let rows = stmt.query_map(params![user], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn member(&self, tenant: &str, user: &str) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT 1 FROM member WHERE tenant = ?1 AND user = ?2",
                params![tenant, user],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub device: String,
    pub fencing: u64,
    pub expires_at: OffsetDateTime,
    pub released: bool,
}

impl Lease {
    pub fn live(&self, now: OffsetDateTime) -> bool {
        !self.released && now < self.expires_at
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LeaseError {
    #[error("the session is live on device {device} until {until}")]
    Held { device: String, until: String },
    #[error("the lease is stale: another device took the session or it expired")]
    Stale,
}

fn lease_in(c: &Connection, tenant: &str, session: &str) -> Result<Option<Lease>> {
    Ok(c.query_row(
        "SELECT device, fencing, expires_at, released FROM lease \
         WHERE tenant = ?1 AND session = ?2",
        params![tenant, session],
        |r| {
            let at: String = r.get(2)?;
            Ok(Lease {
                device: r.get(0)?,
                fencing: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                expires_at: OffsetDateTime::parse(&at, &Rfc3339)
                    .unwrap_or(OffsetDateTime::UNIX_EPOCH),
                released: r.get(3)?,
            })
        },
    )
    .optional()?)
}

fn checked(
    c: &Connection,
    (tenant, session): (&str, &str),
    device: &str,
    fencing: u64,
    now: OffsetDateTime,
) -> Result<std::result::Result<Lease, LeaseError>> {
    Ok(match lease_in(c, tenant, session)? {
        Some(l) if l.live(now) && l.device == device && l.fencing == fencing => Ok(l),
        _ => Err(LeaseError::Stale),
    })
}

impl Directory {
    pub fn lease(&self, tenant: &str, session: &str) -> Result<Option<Lease>> {
        lease_in(&self.conn(), tenant, session)
    }

    pub fn acquire(
        &self,
        (tenant, session): (&str, &str),
        device: &str,
        now: OffsetDateTime,
        ttl: time::Duration,
    ) -> Result<std::result::Result<Lease, LeaseError>> {
        let c = self.conn();
        let fencing = match lease_in(&c, tenant, session)? {
            Some(l) if l.live(now) && l.device != device => {
                return Ok(Err(LeaseError::Held {
                    device: l.device,
                    until: stamp(l.expires_at),
                }));
            }
            Some(l) if l.live(now) => l.fencing,
            Some(l) => l.fencing + 1,
            None => 1,
        };
        let lease = Lease {
            device: device.to_owned(),
            fencing,
            expires_at: now + ttl,
            released: false,
        };
        c.execute(
            "INSERT INTO lease (tenant, session, device, fencing, expires_at, released) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0) ON CONFLICT (tenant, session) DO UPDATE SET \
             device = excluded.device, fencing = excluded.fencing, \
             expires_at = excluded.expires_at, released = 0",
            params![
                tenant,
                session,
                device,
                clock_int(fencing),
                stamp(lease.expires_at)
            ],
        )?;
        Ok(Ok(lease))
    }

    pub fn check(
        &self,
        key: (&str, &str),
        device: &str,
        fencing: u64,
        now: OffsetDateTime,
    ) -> Result<std::result::Result<Lease, LeaseError>> {
        checked(&self.conn(), key, device, fencing, now)
    }

    pub fn renew(
        &self,
        key: (&str, &str),
        device: &str,
        fencing: u64,
        (now, ttl): (OffsetDateTime, time::Duration),
    ) -> Result<std::result::Result<Lease, LeaseError>> {
        let c = self.conn();
        let mut lease = match lease_in(&c, key.0, key.1)? {
            Some(l) if !l.released && l.device == device && l.fencing == fencing => l,
            _ => return Ok(Err(LeaseError::Stale)),
        };
        lease.expires_at = now + ttl;
        c.execute(
            "UPDATE lease SET expires_at = ?3 WHERE tenant = ?1 AND session = ?2",
            params![key.0, key.1, stamp(lease.expires_at)],
        )?;
        Ok(Ok(lease))
    }

    pub fn release(
        &self,
        key: (&str, &str),
        device: &str,
        fencing: u64,
        now: OffsetDateTime,
    ) -> Result<std::result::Result<(), LeaseError>> {
        let c = self.conn();
        if let Err(e) = checked(&c, key, device, fencing, now)? {
            return Ok(Err(e));
        }
        c.execute(
            "UPDATE lease SET released = 1 WHERE tenant = ?1 AND session = ?2",
            params![key.0, key.1],
        )?;
        Ok(Ok(()))
    }
}

pub trait TenantLog: Send + Sync {
    fn append(&self, tenant: &str, device: &str, rows: &[Row], at: OffsetDateTime)
    -> Result<usize>;
    fn since(
        &self,
        tenant: &str,
        after: &BTreeMap<String, u64>,
        limit: usize,
    ) -> Result<(Vec<Row>, bool)>;
}

pub struct SqliteLogs {
    dir: PathBuf,
    open: Mutex<BTreeMap<String, Connection>>,
}

impl std::fmt::Debug for SqliteLogs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SqliteLogs")
    }
}

impl SqliteLogs {
    pub fn new(dir: &Path) -> Result<Self> {
        crate::queue::private_dir(dir)?;
        Ok(Self {
            dir: dir.to_owned(),
            open: Mutex::new(BTreeMap::new()),
        })
    }

    fn with<T>(&self, tenant: &str, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut all = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if !all.contains_key(tenant) {
            let path = self.dir.join(format!("{}.db", hash(tenant)));
            all.insert(tenant.to_owned(), open(&path, &LOG_LADDER)?);
        }
        let conn = all
            .get_mut(tenant)
            .ok_or(StoreError::Refused("the tenant log did not open"))?;
        f(conn)
    }
}

fn clock_int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl TenantLog for SqliteLogs {
    fn append(
        &self,
        tenant: &str,
        device: &str,
        rows: &[Row],
        at: OffsetDateTime,
    ) -> Result<usize> {
        self.with(tenant, |c| {
            let tx = c.transaction()?;
            let mut stored = 0;
            {
                let mut put = tx.prepare(
                    "INSERT OR IGNORE INTO row (actor, clock, kind, body, by_device, at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for r in rows {
                    stored += put.execute(params![
                        r.actor,
                        clock_int(r.clock),
                        r.kind,
                        r.body,
                        device,
                        stamp(at)
                    ])?;
                }
            }
            tx.commit()?;
            Ok(stored)
        })
    }

    fn since(
        &self,
        tenant: &str,
        after: &BTreeMap<String, u64>,
        limit: usize,
    ) -> Result<(Vec<Row>, bool)> {
        self.with(tenant, |c| {
            let mut stmt =
                c.prepare("SELECT actor, clock, kind, body, by_device FROM row ORDER BY seq")?;
            let mut rows = stmt.query(params![])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let actor: String = r.get(0)?;
                let clock = u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0);
                if after.get(&actor).is_some_and(|w| clock <= *w) {
                    continue;
                }
                if out.len() == limit {
                    return Ok((out, true));
                }
                out.push(Row {
                    actor,
                    clock,
                    kind: r.get(2)?,
                    body: r.get(3)?,
                    origin: r.get(4)?,
                });
            }
            Ok((out, false))
        })
    }
}

mod members;
pub use members::{Member, MemberDevice, Target};

#[cfg(test)]
mod tests;
