use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::{mpsc, oneshot};
pub use zeroize::Zeroizing;

use mono_core::store::{Store, shares};
use mono_git::run::Git;

use crate::client::{Client, ClientError};
use crate::daemon::{self, Options};
use crate::keys::{self, KeyError, Source};
use crate::logkey::{self, Unlocked};
pub use crate::logsync::RemotePlace;
use crate::logsync::{self, Adopt, Here, LogError};
use crate::proto::{self, LeaseAsk};
use crate::queue::Queue;

pub const SOCKET: &str = "control.sock";
const WAIT: Duration = Duration::from_secs(120);
const ASK_MAX: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyView {
    pub name: String,
    pub fingerprint: String,
    pub algorithm: String,
    pub agent: bool,
    pub passphrase: bool,
    pub unlocked: bool,
    pub refused: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keys {
    pub keys: Vec<KeyView>,
    pub log: Option<String>,
}

impl Keys {
    pub fn ready(&self) -> bool {
        self.log.as_deref() == Some("ready")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum ControlError {
    #[error("the sync client is not running for this profile")]
    NotRunning,
    #[error("no SSH key {0} on this device")]
    NoKey(String),
    #[error("key {0} needs no passphrase")]
    NotLocked(String),
    #[error("key {name}: {why}")]
    Unusable { name: String, why: String },
    #[error("the passphrase does not open {0}")]
    WrongPassphrase(String),
    #[error("the session is live on device {device} until {until}; continue it there or wait")]
    Live { device: String, until: String },
    #[error("the session log is {0}")]
    Locked(String),
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Continued {
    pub session: String,
    pub conversation: String,
    pub cwd: PathBuf,
    pub repo: String,
    pub title: Option<String>,
    pub branch: Option<String>,
    pub model: String,
    pub transcript: PathBuf,
    pub lines: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Ask {
    Unlock {
        fingerprint: String,
        passphrase: String,
    },
    Lock,
    Keys,
    Continue {
        session: String,
    },
    Places,
}

pub type Places = Vec<(String, RemotePlace)>;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Keys(Keys),
    Continued(Continued),
    Places(Places),
    Error(ControlError),
}

type Answer<T> = oneshot::Sender<Result<T, ControlError>>;

pub enum Job {
    Unlock {
        fingerprint: String,
        passphrase: Zeroizing<String>,
        reply: Answer<Keys>,
    },
    Lock(Answer<Keys>),
    Keys(Answer<Keys>),
    Continue {
        session: String,
        reply: Answer<Continued>,
    },
    Places(Answer<Places>),
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unlock { fingerprint, .. } => write!(f, "Unlock({fingerprint})"),
            Self::Lock(_) => f.write_str("Lock"),
            Self::Keys(_) => f.write_str("Keys"),
            Self::Continue { session, .. } => write!(f, "Continue({session})"),
            Self::Places(_) => f.write_str("Places"),
        }
    }
}

pub fn socket(dir: &Path) -> PathBuf {
    dir.join(SOCKET)
}

#[derive(Debug)]
pub struct Listener {
    inner: tokio::net::UnixListener,
    uid: u32,
}

pub fn listen(dir: &Path) -> std::io::Result<Listener> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let path = socket(dir);
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let inner = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let uid = std::fs::metadata(&path)?.uid();
    Ok(Listener { inner, uid })
}

pub fn close(dir: &Path) {
    let _ = std::fs::remove_file(socket(dir));
}

pub async fn serve(listener: Listener, jobs: mpsc::Sender<Job>) {
    loop {
        let Ok((stream, _)) = listener.inner.accept().await else {
            continue;
        };
        if !stream.peer_cred().is_ok_and(|c| c.uid() == listener.uid) {
            continue;
        }
        let jobs = jobs.clone();
        tokio::spawn(async move {
            if let Err(e) = answer(stream, jobs).await {
                tracing::warn!("sync control: {e}");
            }
        });
    }
}

async fn answer(stream: tokio::net::UnixStream, jobs: mpsc::Sender<Job>) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut line = Zeroizing::new(Vec::new());
    read.take(ASK_MAX).read_to_end(&mut line).await?;
    let reply = match serde_json::from_slice::<Ask>(&line) {
        Ok(ask) => run(ask, &jobs).await,
        Err(_) => Reply::Error(ControlError::Failed(
            "a request the client does not know".into(),
        )),
    };
    let mut out = serde_json::to_vec(&reply).map_err(std::io::Error::other)?;
    out.push(b'\n');
    write.write_all(&out).await?;
    write.shutdown().await
}

async fn wait<T>(
    jobs: &mpsc::Sender<Job>,
    job: impl FnOnce(Answer<T>) -> Job,
) -> Result<T, ControlError> {
    let (tx, rx) = oneshot::channel();
    jobs.send(job(tx))
        .await
        .map_err(|_| ControlError::NotRunning)?;
    rx.await.map_err(|_| ControlError::NotRunning)?
}

async fn run(ask: Ask, jobs: &mpsc::Sender<Job>) -> Reply {
    let keys = |r: Result<Keys, ControlError>| r.map_or_else(Reply::Error, Reply::Keys);
    match ask {
        Ask::Unlock {
            fingerprint,
            passphrase,
        } => {
            let passphrase = Zeroizing::new(passphrase);
            keys(
                wait(jobs, |reply| Job::Unlock {
                    fingerprint,
                    passphrase,
                    reply,
                })
                .await,
            )
        }
        Ask::Lock => keys(wait(jobs, Job::Lock).await),
        Ask::Keys => keys(wait(jobs, Job::Keys).await),
        Ask::Continue { session } => wait(jobs, |reply| Job::Continue { session, reply })
            .await
            .map_or_else(Reply::Error, Reply::Continued),
        Ask::Places => wait(jobs, Job::Places)
            .await
            .map_or_else(Reply::Error, Reply::Places),
    }
}

pub struct Place<'a> {
    pub client: &'a Client,
    pub q: &'a Queue,
    pub opts: &'a Options,
}

fn view(p: &Place<'_>, unlocked: &Unlocked) -> Keys {
    let found = keys::discover(p.opts.agent.as_deref(), p.opts.ssh_dir.as_deref());
    Keys {
        keys: found
            .into_iter()
            .map(|k| KeyView {
                unlocked: unlocked.has(&k.fingerprint),
                agent: matches!(k.source, Source::Agent(_)),
                passphrase: k.locked,
                name: k.name,
                fingerprint: k.fingerprint,
                algorithm: k.algorithm,
                refused: k.refused,
            })
            .collect(),
        log: p.q.status().ok().and_then(|s| s.log),
    }
}

fn unlock(
    p: &Place<'_>,
    unlocked: &mut Unlocked,
    fingerprint: &str,
    passphrase: &Zeroizing<String>,
) -> Result<(), ControlError> {
    let found = keys::discover(p.opts.agent.as_deref(), p.opts.ssh_dir.as_deref());
    let key = found
        .iter()
        .find(|k| k.fingerprint == fingerprint)
        .ok_or_else(|| ControlError::NoKey(fingerprint.to_owned()))?;
    if let Some(why) = &key.refused {
        return Err(ControlError::Unusable {
            name: key.name.clone(),
            why: why.clone(),
        });
    }
    if !key.locked {
        return Err(ControlError::NotLocked(key.name.clone()));
    }
    let (_, me) = daemon::load(p.q.dir()).map_err(|e| ControlError::Failed(e.to_string()))?;
    let psk = logkey::unlock(&me.user, key, passphrase).map_err(|e| match e {
        KeyError::Key { name, why } if why == keys::WRONG_PASSPHRASE => {
            ControlError::WrongPassphrase(name)
        }
        other => ControlError::Failed(other.to_string()),
    })?;
    unlocked.keep(fingerprint, psk);
    Ok(())
}

fn failed(e: impl std::fmt::Display) -> ControlError {
    ControlError::Failed(e.to_string())
}

async fn continued(
    p: &Place<'_>,
    unlocked: &Unlocked,
    session: &str,
) -> Result<Continued, ControlError> {
    let db = p.opts.monochrome_db.as_deref().ok_or_else(|| {
        ControlError::Failed("the sync client runs without the app database".into())
    })?;
    let data = db
        .parent()
        .ok_or_else(|| ControlError::Failed("the app database has no folder".into()))?;
    let dir = p.q.dir();
    let (_, me) = daemon::load(dir).map_err(failed)?;
    let profile = daemon::profile_of(dir)
        .map_err(failed)?
        .ok_or_else(|| ControlError::Failed("this sync folder has no profile".into()))?;
    let tenant = crate::store::personal(&me.user);
    let ask = LeaseAsk {
        tenant: tenant.clone(),
        session: session.to_owned(),
        fencing: None,
        ttl_secs: 0,
    };
    match p.client.lease(proto::LEASE_STATE, &ask).await {
        Ok(l) if l.live => {
            return Err(ControlError::Live {
                device: l.device,
                until: l.expires_at,
            });
        }
        Ok(_) | Err(ClientError::Refused { status: 404, .. }) => {}
        Err(e) => return Err(failed(e)),
    }
    let store = Store::open(db).map_err(failed)?;
    let git = Git::locate().map_err(failed)?;
    let opened = daemon::ring(p.q, &store, p.opts, unlocked).map_err(failed)?;
    let (ring, why) = match &opened {
        Ok(r) => (Some(r), Vec::new()),
        Err(w) => (None, w.clone()),
    };
    let here = Here {
        store: &store,
        git: &git,
        client: p.client,
        tenant: &tenant,
        config: Path::new(&profile),
    };
    let restored = logsync::continue_here(&here, ring, &why, session)
        .await
        .map_err(|e| match e {
            LogError::Locked(w) => ControlError::Locked(logsync::locked_text(&w)),
            LogError::Refused(t) => ControlError::Refused(t),
            other => failed(other),
        })?;
    let place = match ring {
        Some(r) => logsync::place_of(&store, r, &tenant, session)
            .map_err(failed)?
            .unwrap_or_default(),
        None => RemotePlace::default(),
    };
    if p.q.lost(&tenant, session).map_err(failed)? {
        p.q.drop_session(&tenant, session).map_err(failed)?;
    }
    let adopt = Adopt {
        store: &store,
        data,
        profile: &profile,
    };
    let now = time::OffsetDateTime::now_utc();
    let id = logsync::adopt(&adopt, session, (&restored, &place), now).map_err(failed)?;
    let row = mono_core::store::sessions::get(store.conn(), id)
        .map_err(failed)?
        .ok_or_else(|| ControlError::Failed("the session row is gone".into()))?;
    let placed = mono_core::store::sessions::placed(store.conn(), id).map_err(failed)?;
    Ok(Continued {
        session: session.to_owned(),
        conversation: restored.conversation,
        cwd: restored.cwd,
        repo: restored.repo.0.to_string(),
        title: placed.as_ref().and_then(|p| p.title.clone()),
        branch: placed.and_then(|p| p.branch),
        model: row.model,
        transcript: restored.path,
        lines: restored.lines,
    })
}

fn places(p: &Place<'_>, unlocked: &Unlocked) -> Result<Places, ControlError> {
    let db = p.opts.monochrome_db.as_deref().ok_or_else(|| {
        ControlError::Failed("the sync client runs without the app database".into())
    })?;
    let store = Store::open(db).map_err(failed)?;
    let ring = match daemon::ring(p.q, &store, p.opts, unlocked).map_err(failed)? {
        Ok(r) => r,
        Err(w) => return Err(ControlError::Locked(logsync::locked_text(&w))),
    };
    let mut out = Vec::new();
    for r in shares::remote_sessions(store.conn()).map_err(failed)? {
        if let Some(place) =
            logsync::place_of(&store, &ring, &r.tenant, &r.session).map_err(failed)?
        {
            out.push((r.session, place));
        }
    }
    Ok(out)
}

pub async fn handle(job: Job, p: &Place<'_>, unlocked: &mut Unlocked) {
    match job {
        Job::Unlock {
            fingerprint,
            passphrase,
            reply,
        } => {
            let done = unlock(p, unlocked, &fingerprint, &passphrase);
            drop(passphrase);
            if done.is_ok() {
                daemon::seal_now(p.q, p.opts, unlocked);
            }
            let _ = reply.send(done.map(|()| view(p, unlocked)));
        }
        Job::Lock(reply) => {
            unlocked.clear();
            daemon::seal_now(p.q, p.opts, unlocked);
            let _ = reply.send(Ok(view(p, unlocked)));
        }
        Job::Keys(reply) => {
            let _ = reply.send(Ok(view(p, unlocked)));
        }
        Job::Continue { session, reply } => {
            let _ = reply.send(continued(p, unlocked, &session).await);
        }
        Job::Places(reply) => {
            let _ = reply.send(places(p, unlocked));
        }
    }
}

fn call(dir: &Path, ask: &Ask) -> Result<Reply, ControlError> {
    let fail = |e: std::io::Error| failed(e);
    let mut s = match std::os::unix::net::UnixStream::connect(socket(dir)) {
        Ok(s) => s,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Err(ControlError::NotRunning);
        }
        Err(e) => return Err(fail(e)),
    };
    s.set_read_timeout(Some(WAIT)).map_err(fail)?;
    s.set_write_timeout(Some(WAIT)).map_err(fail)?;
    let mut text = Zeroizing::new(
        serde_json::to_string(ask).map_err(|e| ControlError::Failed(e.to_string()))?,
    );
    text.push('\n');
    s.write_all(text.as_bytes()).map_err(fail)?;
    drop(text);
    s.shutdown(std::net::Shutdown::Write).map_err(fail)?;
    let mut back = String::new();
    s.read_to_string(&mut back).map_err(fail)?;
    if back.is_empty() {
        return Err(ControlError::NotRunning);
    }
    serde_json::from_str(&back).map_err(failed)
}

fn keys_of(r: Result<Reply, ControlError>) -> Result<Keys, ControlError> {
    match r? {
        Reply::Keys(k) => Ok(k),
        Reply::Error(e) => Err(e),
        Reply::Continued(_) | Reply::Places(_) => Err(failed("an answer to another request")),
    }
}

pub fn unlock_key(
    dir: &Path,
    fingerprint: &str,
    mut passphrase: Zeroizing<String>,
) -> Result<Keys, ControlError> {
    let ask = Ask::Unlock {
        fingerprint: fingerprint.to_owned(),
        passphrase: std::mem::take(&mut *passphrase),
    };
    let got = call(dir, &ask);
    if let Ask::Unlock { passphrase, .. } = ask {
        drop(Zeroizing::new(passphrase));
    }
    keys_of(got)
}

pub fn lock(dir: &Path) -> Result<Keys, ControlError> {
    keys_of(call(dir, &Ask::Lock))
}

pub fn keys(dir: &Path) -> Result<Keys, ControlError> {
    keys_of(call(dir, &Ask::Keys))
}

pub fn continue_here(dir: &Path, session: &str) -> Result<Continued, ControlError> {
    let ask = Ask::Continue {
        session: session.to_owned(),
    };
    match call(dir, &ask)? {
        Reply::Continued(c) => Ok(c),
        Reply::Error(e) => Err(e),
        Reply::Keys(_) | Reply::Places(_) => Err(failed("an answer to another request")),
    }
}

pub fn places_here(dir: &Path) -> Result<Places, ControlError> {
    match call(dir, &Ask::Places)? {
        Reply::Places(p) => Ok(p),
        Reply::Error(e) => Err(e),
        Reply::Keys(_) | Reply::Continued(_) => Err(failed("an answer to another request")),
    }
}

#[cfg(test)]
pub(crate) mod tests;
