use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::client::{Client, ClientError, Endpoint, Identity};
use crate::proto::{self, Fence, LeaseAsk, Pull, Row};
use crate::queue::{self, Live, Queue};

pub const IDENTITY: &str = "identity.json";
pub const LOCK: &str = "client.lock";
pub const LOG: &str = "client.log";
const PUSH_BATCH: usize = 500;
const PART_BYTES: usize = proto::BODY_MAX / 2;
pub const LAST_TICK: Duration = Duration::from_secs(5);

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    addr: String,
    name: String,
    ca_pem: String,
    device: String,
    user: String,
    #[serde(default)]
    actor: String,
    key_pem: String,
    cert_pem: String,
    tenants: Vec<String>,
    #[serde(default)]
    profile: Option<String>,
}

pub fn save(
    dir: &Path,
    ep: &Endpoint,
    id: &Identity,
    profile: Option<&str>,
) -> std::io::Result<()> {
    let saved = Saved {
        addr: ep.addr.clone(),
        name: ep.name.clone(),
        ca_pem: ep.ca_pem.clone(),
        device: id.device.clone(),
        user: id.user.clone(),
        actor: id.actor.clone(),
        key_pem: id.key_pem.clone(),
        cert_pem: id.cert_pem.clone(),
        tenants: id.tenants.clone(),
        profile: profile.map(str::to_owned),
    };
    write(dir, &saved)
}

fn write(dir: &Path, saved: &Saved) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    queue::private_dir(dir)?;
    let text = serde_json::to_vec_pretty(saved).map_err(std::io::Error::other)?;
    let tmp = dir.join(format!(".{IDENTITY}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(&text)?;
    f.sync_all()?;
    std::fs::rename(tmp, dir.join(IDENTITY))
}

pub fn remember_tenants(dir: &Path, tenants: &[String]) -> std::io::Result<bool> {
    let text = std::fs::read(dir.join(IDENTITY))?;
    let mut s: Saved = serde_json::from_slice(&text).map_err(std::io::Error::other)?;
    if s.tenants == tenants {
        return Ok(false);
    }
    s.tenants = tenants.to_vec();
    write(dir, &s)?;
    Ok(true)
}

pub fn profile_of(dir: &Path) -> std::io::Result<Option<String>> {
    let text = std::fs::read(dir.join(IDENTITY))?;
    let s: Saved = serde_json::from_slice(&text).map_err(std::io::Error::other)?;
    Ok(s.profile)
}

pub fn load(dir: &Path) -> std::io::Result<(Endpoint, Identity)> {
    let text = std::fs::read(dir.join(IDENTITY))?;
    let s: Saved = serde_json::from_slice(&text).map_err(std::io::Error::other)?;
    Ok((
        Endpoint {
            addr: s.addr,
            name: s.name,
            ca_pem: s.ca_pem,
        },
        Identity {
            device: s.device,
            user: s.user,
            actor: s.actor,
            key_pem: s.key_pem,
            cert_pem: s.cert_pem,
            tenants: s.tenants,
        },
    ))
}

#[derive(Debug)]
pub struct Held {
    _lock: nix::fcntl::Flock<File>,
}

pub fn hold(dir: &Path) -> std::io::Result<Option<Held>> {
    queue::private_dir(dir)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK))?;
    match nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock) {
        Ok(lock) => Ok(Some(Held { _lock: lock })),
        Err((_, nix::errno::Errno::EWOULDBLOCK)) => Ok(None),
        Err((_, e)) => Err(std::io::Error::from(e)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub tick: Duration,
    pub ttl_secs: u64,
    pub monochrome_db: Option<PathBuf>,
    pub home: Option<String>,
    pub agent: Option<PathBuf>,
    pub ssh_dir: Option<PathBuf>,
    /// The search path git is found on: the binary's boot `PATH`.
    pub path: Option<std::ffi::OsString>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(5),
            ttl_secs: proto::TTL_DEFAULT,
            monochrome_db: None,
            home: None,
            agent: None,
            ssh_dir: None,
            path: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    #[error("another sync client runs for this profile")]
    Running,
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("queue: {0}")]
    Queue(#[from] crate::queue::Error),
    #[error("{0}")]
    Client(#[from] ClientError),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub pushed: usize,
    pub pulled: usize,
    pub released: usize,
    pub ended: usize,
}

fn note(q: &Queue, e: &impl std::fmt::Display) {
    tracing::warn!("sync: {e}");
    let _ = q.set_status("last_error", Some(&e.to_string()));
}

pub fn backfill(opts: &Options) {
    let Some(db) = &opts.monochrome_db else {
        return;
    };
    let home = mono_core::redact::Home::new(opts.home.as_deref().unwrap_or_default());
    let now = time::OffsetDateTime::now_utc();
    let done = mono_core::store::Store::open(db)
        .map_err(|e| e.to_string())
        .and_then(|s| {
            mono_core::store::events::lines::backfill(&s, &home, now).map_err(|e| e.to_string())
        });
    match done {
        Ok(d) => tracing::info!(events = d.events, "sync client back-filled events"),
        Err(e) => tracing::warn!("sync client back-fill skipped: {e}"),
    }
}

pub fn reap(q: &Queue) -> crate::queue::Result<usize> {
    let mut ended = 0;
    for mut l in q.lives()? {
        if !l.ended && !queue::alive(l.owner_pid) {
            l.ended = true;
            q.set_lease(&l)?;
            ended += 1;
        }
    }
    Ok(ended)
}

fn ask(l: &Live, ttl: u64, fencing: Option<u64>) -> LeaseAsk {
    LeaseAsk {
        tenant: l.tenant.clone(),
        session: l.session.clone(),
        fencing,
        ttl_secs: ttl,
    }
}

async fn leases(c: &Client, q: &Queue, ttl: u64) -> Result<(), DaemonError> {
    q.orphan_sessions()?;
    for mut l in q.lives()? {
        if q.lost(&l.tenant, &l.session)? {
            continue;
        }
        let held = l.fencing.is_some();
        let path = if held {
            proto::LEASE_RENEW
        } else {
            proto::LEASE_ACQUIRE
        };
        let mut got = c.lease(path, &ask(&l, ttl, l.fencing)).await;
        if let (Some(old), Err(ClientError::Refused { status: 409, .. })) = (l.fencing, &got)
            && let Some(taken) = retake(c, &l, ttl, old).await?
        {
            got = Ok(taken);
        }
        match got {
            Ok(got) => {
                l.fencing = Some(got.fencing);
                l.expires_at = Some(got.expires_at);
                l.problem = None;
            }
            Err(ClientError::Refused {
                status: 409, why, ..
            }) => {
                if held {
                    q.lose(&l.tenant, &l.session)?;
                }
                l.fencing = None;
                l.expires_at = None;
                l.problem = Some(why);
            }
            Err(e) => return Err(e.into()),
        }
        q.set_lease(&l)?;
    }
    Ok(())
}

async fn retake(
    c: &Client,
    l: &Live,
    ttl: u64,
    old: u64,
) -> Result<Option<proto::Leased>, ClientError> {
    let got = match c.lease(proto::LEASE_ACQUIRE, &ask(l, ttl, None)).await {
        Ok(got) => got,
        Err(ClientError::Refused { status: 409, .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    if got.fencing == old + 1 {
        return Ok(Some(got));
    }
    match c
        .lease(proto::LEASE_RELEASE, &ask(l, ttl, Some(got.fencing)))
        .await
    {
        Ok(_) | Err(ClientError::Refused { status: 409, .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

type Part = (Option<String>, Vec<i64>, Vec<Row>);

fn runs(rows: Vec<queue::Queued>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for item in rows {
        match out.last_mut() {
            Some((session, seqs, part)) if *session == item.session => {
                seqs.push(item.seq);
                part.push(item.row);
            }
            _ => out.push((item.session, vec![item.seq], vec![item.row])),
        }
    }
    out
}

fn parts(seqs: Vec<i64>, rows: Vec<Row>) -> Vec<(Vec<i64>, Vec<Row>)> {
    let mut out = Vec::new();
    let mut rest = seqs.into_iter().zip(rows).peekable();
    while rest.peek().is_some() {
        let (mut size, mut part_seqs, mut part) = (0, Vec::new(), Vec::new());
        while let Some((_, row)) = rest.peek() {
            let bytes = serde_json::to_vec(row).map_or(0, |v| v.len());
            if !part.is_empty() && size + bytes > PART_BYTES {
                break;
            }
            let Some((seq, row)) = rest.next() else {
                break;
            };
            size += bytes;
            part_seqs.push(seq);
            part.push(row);
        }
        out.push((part_seqs, part));
    }
    out
}

enum Gate {
    Open(Option<Fence>),
    Skip,
    Wait,
}

fn gate(
    q: &Queue,
    lives: &BTreeMap<(String, String), Live>,
    tenant: &str,
    session: Option<&str>,
) -> crate::queue::Result<Gate> {
    let Some(s) = session else {
        return Ok(Gate::Open(None));
    };
    if q.lost(tenant, s)? {
        return Ok(Gate::Skip);
    }
    Ok(
        match lives
            .get(&(tenant.to_owned(), s.to_owned()))
            .and_then(|l| l.fencing)
        {
            Some(fencing) => Gate::Open(Some(Fence {
                session: s.to_owned(),
                fencing,
            })),
            None => Gate::Wait,
        },
    )
}

async fn push(c: &Client, q: &Queue) -> Result<usize, DaemonError> {
    let lives: BTreeMap<(String, String), Live> = q
        .lives()?
        .into_iter()
        .map(|l| ((l.tenant.clone(), l.session.clone()), l))
        .collect();
    let mut tenants: BTreeMap<String, Vec<queue::Queued>> = BTreeMap::new();
    for item in q.pending(PUSH_BATCH)? {
        tenants.entry(item.tenant.clone()).or_default().push(item);
    }
    let mut pushed = 0;
    'tenant: for (tenant, rows) in tenants {
        for (session, seqs, rows) in runs(rows) {
            let fence = match gate(q, &lives, &tenant, session.as_deref())? {
                Gate::Open(f) => f,
                Gate::Skip => continue,
                Gate::Wait => continue 'tenant,
            };
            for (part_seqs, part) in parts(seqs, rows) {
                match c.push_fenced(&tenant, part, fence.clone()).await {
                    Ok(_) => {
                        q.done(&part_seqs)?;
                        pushed += part_seqs.len();
                        q.set_status("last_push_at", Some(&queue::now_text()))?;
                    }
                    Err(ClientError::Refused {
                        status: 409, why, ..
                    }) => {
                        let live = session
                            .clone()
                            .and_then(|s| lives.get(&(tenant.clone(), s)).cloned());
                        if let Some(mut l) = live {
                            l.expires_at = None;
                            l.problem = Some(why);
                            q.set_lease(&l)?;
                        }
                        continue 'tenant;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }
    Ok(pushed)
}

async fn release(c: &Client, q: &Queue, ttl: u64) -> Result<usize, DaemonError> {
    let mut released = 0;
    for l in q.lives()? {
        if l.ended && q.lost(&l.tenant, &l.session)? {
            q.drop_session(&l.tenant, &l.session)?;
        }
        if !l.ended || q.waiting(&l.tenant, &l.session)? {
            continue;
        }
        if l.fencing.is_some() {
            match c
                .lease(proto::LEASE_RELEASE, &ask(&l, ttl, l.fencing))
                .await
            {
                Ok(_) | Err(ClientError::Refused { status: 409, .. }) => {}
                Err(e) => return Err(e.into()),
            }
        }
        q.forget(&l.tenant, &l.session)?;
        released += 1;
    }
    Ok(released)
}

async fn pull(c: &Client, q: &Queue) -> Result<usize, DaemonError> {
    let me = c.whoami().await?;
    remember_tenants(q.dir(), &me.tenants)?;
    let mut taken = 0;
    for tenant in me.tenants {
        loop {
            let got = c
                .pull(&Pull {
                    tenant: tenant.clone(),
                    after: q.mark(&tenant)?,
                    limit: None,
                })
                .await?;
            taken += q.take_in(&tenant, &got.rows)?;
            if !got.more || got.rows.is_empty() {
                break;
            }
        }
    }
    Ok(taken)
}

pub(crate) fn seal_now(q: &Queue, opts: &Options, unlocked: &crate::logkey::Unlocked) {
    if let Some(db) = &opts.monochrome_db
        && let Err(e) = seal(q, db, opts, unlocked)
    {
        note(q, &e);
    }
}

pub(crate) type Opened = Result<crate::logkey::Ring, Vec<crate::logkey::Why>>;

pub(crate) fn ring(
    q: &Queue,
    store: &mono_core::store::Store,
    opts: &Options,
    unlocked: &crate::logkey::Unlocked,
) -> Result<Opened, DaemonError> {
    let (_, me) = load(q.dir())?;
    let tenant = crate::proto::personal(&me.user);
    let who = crate::logkey::Who {
        tenant: &tenant,
        user: &me.user,
    };
    let found = crate::keys::discover(opts.agent.as_deref(), opts.ssh_dir.as_deref());
    let none = |_: &crate::keys::Found| None;
    let now = time::OffsetDateTime::now_utc();
    let opened = crate::logkey::open_unlocked(store, &who, (&found, unlocked), &none, now)
        .map_err(std::io::Error::other)?;
    match opened.state {
        crate::logkey::State::Ready(r) => {
            crate::logkey::publish(store, q.dir(), &opened.new_wraps, now)
                .map_err(std::io::Error::other)?;
            q.set_status("log", Some("ready"))?;
            Ok(Ok(r))
        }
        crate::logkey::State::Locked(why) => {
            q.set_status("log", Some(&crate::logsync::locked_text(&why)))?;
            Ok(Err(why))
        }
    }
}

pub(crate) fn git_of(opts: &Options) -> std::io::Result<mono_git::run::Git> {
    let path = opts.path.as_deref().unwrap_or_default();
    mono_git::run::Git::locate_in(path).map_err(std::io::Error::other)
}

fn seal(
    q: &Queue,
    db: &Path,
    opts: &Options,
    unlocked: &crate::logkey::Unlocked,
) -> Result<(), DaemonError> {
    let dir = q.dir().to_owned();
    let (_, me) = load(&dir)?;
    let Some(profile) = profile_of(&dir)? else {
        return Ok(());
    };
    let store = mono_core::store::Store::open(db).map_err(std::io::Error::other)?;
    let git = git_of(opts)?;
    let tenant = crate::proto::personal(&me.user);
    let Ok(ring) = ring(q, &store, opts, unlocked)? else {
        return Ok(());
    };
    let now = time::OffsetDateTime::now_utc();
    let home = mono_core::redact::Home::new(opts.home.as_deref().unwrap_or_default());
    let rules =
        mono_core::redact::Rules::builtin_with_home(&home).map_err(std::io::Error::other)?;
    let source = crate::logsync::Source {
        store: &store,
        git: &git,
        dir: &dir,
        ring: &ring,
        tenant: &tenant,
        profile: &profile,
        rules: &rules,
    };
    crate::logsync::seal_new(&source, now).map_err(std::io::Error::other)?;
    Ok(())
}

async fn land(c: &Client, q: &Queue, db: &Path, opts: &Options) -> Result<(), DaemonError> {
    let dir = q.dir().to_owned();
    let store = mono_core::store::Store::open(db).map_err(std::io::Error::other)?;
    let git = git_of(opts)?;
    let profile = profile_of(&dir)?;
    let now = time::OffsetDateTime::now_utc();
    crate::share::import(&store, &git, &dir, profile.as_deref(), now)
        .map_err(std::io::Error::other)?;
    for r in
        mono_core::store::shares::remote_sessions(store.conn()).map_err(std::io::Error::other)?
    {
        if r.state == "ended" {
            continue;
        }
        let ask = LeaseAsk {
            tenant: r.tenant.clone(),
            session: r.session.clone(),
            fencing: None,
            ttl_secs: 0,
        };
        let state = match c.lease(proto::LEASE_STATE, &ask).await {
            Ok(l) if l.live => "live",
            Ok(_) | Err(ClientError::Refused { status: 404, .. }) => "ended",
            Err(e) => return Err(e.into()),
        };
        let updated = mono_core::store::shares::RemoteSession {
            state: state.to_owned(),
            at: queue::now_text(),
            ..r
        };
        mono_core::store::shares::remote_session(store.conn(), &updated)
            .map_err(std::io::Error::other)?;
    }
    Ok(())
}

pub async fn tick(c: &Client, q: &Queue, opts: &Options) -> Result<Tick, DaemonError> {
    tick_unlocked(c, q, opts, &crate::logkey::Unlocked::default()).await
}

pub async fn tick_unlocked(
    c: &Client,
    q: &Queue,
    opts: &Options,
    unlocked: &crate::logkey::Unlocked,
) -> Result<Tick, DaemonError> {
    let ended = reap(q)?;
    leases(c, q, opts.ttl_secs).await?;
    let pushed = push(c, q).await?;
    let released = release(c, q, opts.ttl_secs).await?;
    let pulled = pull(c, q).await?;
    if let Some(db) = &opts.monochrome_db {
        land(c, q, db, opts).await?;
        seal(q, db, opts, unlocked)?;
    }
    q.set_status("heartbeat_at", Some(&queue::now_text()))?;
    q.set_status("last_error", None)?;
    Ok(Tick {
        pushed,
        pulled,
        released,
        ended,
    })
}

pub async fn run(
    dir: &Path,
    opts: &Options,
    stop: impl std::future::Future<Output = ()>,
) -> Result<(), DaemonError> {
    let _held = hold(dir)?.ok_or(DaemonError::Running)?;
    let (ep, id) = load(dir)?;
    let client = Client::new(ep, &id)?;
    let q = Queue::open(dir)?;
    q.set_status("pid", Some(&std::process::id().to_string()))?;
    q.set_status("stopped", None)?;
    backfill(opts);
    let listener = crate::control::listen(dir)?;
    let (tx, mut jobs) = tokio::sync::mpsc::channel(8);
    let server = tokio::spawn(crate::control::serve(listener, tx));
    let mut unlocked = crate::logkey::Unlocked::default();
    let mut next = tokio::time::Instant::now();
    tokio::pin!(stop);
    loop {
        if tokio::time::Instant::now() >= next {
            tokio::select! {
                () = &mut stop => break,
                done = tick_unlocked(&client, &q, opts, &unlocked) => {
                    if let Err(e) = done {
                        note(&q, &e);
                    }
                }
            }
            next = tokio::time::Instant::now() + opts.tick;
        }
        tokio::select! {
            () = &mut stop => break,
            () = tokio::time::sleep_until(next) => {}
            Some(job) = jobs.recv() => {
                let place = crate::control::Place { client: &client, q: &q, opts };
                crate::control::handle(job, &place, &mut unlocked).await;
            }
        }
    }
    server.abort();
    crate::control::close(dir);
    match tokio::time::timeout(LAST_TICK, tick_unlocked(&client, &q, opts, &unlocked)).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => note(&q, &e),
        Err(_) => note(&q, &"the last sync before stopping ran out of time"),
    }
    unlocked.clear();
    q.set_status("stopped", Some(&queue::now_text()))?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Started {
    Already,
    Spawned(u32),
}

pub fn ensure_running(binary: &Path, dir: &Path, db: Option<&Path>) -> std::io::Result<Started> {
    use std::os::unix::process::CommandExt as _;
    if hold(dir)?.is_none() {
        return Ok(Started::Already);
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG))?;
    let mut cmd = std::process::Command::new(binary);
    cmd.arg("client").arg("--dir").arg(dir);
    if let Some(db) = db {
        cmd.arg("--db").arg(db);
    }
    let child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()?;
    Ok(Started::Spawned(child.id()))
}

pub fn stop(dir: &Path) -> std::io::Result<bool> {
    let q = Queue::open(dir).map_err(std::io::Error::other)?;
    let st = q.status().map_err(std::io::Error::other)?;
    let Some(pid) = st.pid.filter(|_| st.running) else {
        return Ok(false);
    };
    if hold(dir)?.is_some() {
        return Ok(false);
    }
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid),
        nix::sys::signal::Signal::SIGTERM,
    )
    .map_err(std::io::Error::from)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
