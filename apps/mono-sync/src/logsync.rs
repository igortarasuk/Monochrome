use std::path::{Path, PathBuf};

use mono_core::domain::SessionId;
use mono_core::redact::{Ctx, Rules};
use mono_core::store::logs::{self, Sealed, Sent};
use mono_core::store::shares::{self, Out};
use mono_core::store::{Store, events, repos};
use mono_git::run::Git;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::client::{Client, ClientError};
use crate::logkey::{Ring, Why};
use crate::proto::{self, LeaseAsk, Row};
use crate::queue::Queue;

pub const LOG_KIND: &str = "log";
pub const EVENTS: &str = "events";
pub const TRANSCRIPT: &str = "transcript";
pub const PLACE: &str = "place";
const CHUNK_LINES: usize = 200;
const CHUNK_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Chunk {
    session: String,
    part: String,
    seq: u64,
    project: String,
    cwd: String,
    #[serde(default)]
    cwd_masked: String,
    conversation: Option<String>,
    lines: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error("the session log is locked: {}", list(.0))]
    Locked(Vec<Why>),
    #[error("{0}")]
    Refused(String),
    #[error("store: {0}")]
    Store(#[from] mono_core::store::Error),
    #[error("queue: {0}")]
    Queue(#[from] crate::queue::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Client(#[from] ClientError),
}

fn list(why: &[Why]) -> String {
    why.iter()
        .map(|w| {
            if w.name.is_empty() {
                w.reason.clone()
            } else {
                format!("{}: {}", w.name, w.reason)
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn locked_text(why: &[Why]) -> String {
    format!("locked: {}", list(why))
}

pub fn encode_dir(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

pub fn conversation_id(text: &str) -> bool {
    (1..=128).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn claude_transcript(config: &Path, conversation: &str) -> Option<PathBuf> {
    if !conversation_id(conversation) {
        return None;
    }
    let file = format!("{conversation}.jsonl");
    let mut found: Vec<PathBuf> = std::fs::read_dir(config.join("projects"))
        .ok()?
        .flatten()
        .map(|e| e.path().join(&file))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop()
}

fn conversation_of(store: &Store, session: SessionId) -> Result<Option<String>, LogError> {
    let found = events::after(store.conn(), session, None)?
        .into_iter()
        .filter(|e| e.kind == "system/init")
        .find_map(|e| {
            let v: serde_json::Value = serde_json::from_str(&e.body).ok()?;
            v["session_id"].as_str().map(str::to_owned)
        })
        .filter(|c| conversation_id(c));
    Ok(found)
}

fn chunks(lines: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut size = 0;
    for l in lines {
        let full = out
            .last()
            .is_none_or(|c| c.len() >= CHUNK_LINES || size + l.len() > CHUNK_BYTES);
        if full {
            out.push(Vec::new());
            size = 0;
        }
        size += l.len();
        if let Some(c) = out.last_mut() {
            c.push(l.clone());
        }
    }
    out
}

pub fn aad(tenant: &str, session: &str, part: &str, seq: u64) -> String {
    format!("{tenant}|{session}|{part}|{seq}")
}

pub struct Source<'a> {
    pub store: &'a Store,
    pub git: &'a Git,
    pub dir: &'a Path,
    pub ring: &'a Ring,
    pub tenant: &'a str,
    pub profile: &'a str,
    pub rules: &'a Rules,
}

struct Place {
    project: String,
    cwd: String,
    cwd_masked: String,
    conversation: Option<String>,
}

fn fenced_by(q: &Queue, tenant: &str, session: &str) -> Result<bool, LogError> {
    Ok(q.lives()?
        .iter()
        .any(|l| l.tenant == tenant && l.session == session))
}

fn seal_chunk(
    s: &Source<'_>,
    (q, fenced): (&Queue, bool),
    c: &Chunk,
    now: OffsetDateTime,
) -> Result<(), LogError> {
    let plain = serde_json::to_vec(c).map_err(std::io::Error::other)?;
    let id = format!("{}/{}/{}", c.session, c.part, c.seq);
    let sealed = s
        .ring
        .seal(&aad(s.tenant, &c.session, &c.part, c.seq), &plain);
    let body = format!(
        "{}\nkind: {LOG_KIND}\nid: {id}\n---\n{sealed}",
        crate::share::MAGIC
    );
    let out = Out {
        tenant: s.tenant.to_owned(),
        item_kind: LOG_KIND.to_owned(),
        item_key: id,
        body: body.clone(),
    };
    let rid = shares::record_out(s.store.conn(), &out, now)?;
    q.enqueue(
        s.tenant,
        fenced.then_some(c.session.as_str()),
        &[Row {
            actor: rid.actor,
            clock: rid.clock,
            kind: LOG_KIND.to_owned(),
            body,
            origin: None,
        }],
    )?;
    Ok(())
}

fn send(
    s: &Source<'_>,
    session: &str,
    part: &str,
    place: &Place,
    lines: &[String],
    now: OffsetDateTime,
) -> Result<usize, LogError> {
    let conn = s.store.conn();
    let mut at = logs::sent(conn, session, part)?;
    let fresh = lines
        .get(usize::try_from(at.lines).unwrap_or(usize::MAX)..)
        .unwrap_or_default();
    let q = Queue::open(s.dir)?;
    let fenced = fenced_by(&q, s.tenant, session)?;
    let mut rows = 0;
    for chunk in chunks(fresh) {
        let c = Chunk {
            session: session.to_owned(),
            part: part.to_owned(),
            seq: at.seq,
            project: place.project.clone(),
            cwd: place.cwd.clone(),
            cwd_masked: place.cwd_masked.clone(),
            conversation: place.conversation.clone(),
            lines: chunk,
        };
        seal_chunk(s, (&q, fenced), &c, now)?;
        at = Sent {
            lines: at.lines + u64::try_from(c.lines.len()).unwrap_or(0),
            seq: at.seq + 1,
        };
        logs::set_sent(conn, session, part, at)?;
        rows += 1;
    }
    Ok(rows)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePlace {
    pub project: Option<String>,
    pub title: Option<String>,
    pub branch: Option<String>,
}

fn described(s: &Source<'_>, id: SessionId, project: &str) -> Result<RemotePlace, LogError> {
    let clean = |t: &str| {
        let masked = s.rules.apply(t, &Ctx::wire()).text;
        Some(
            s.rules
                .home()
                .mask(&masked)
                .replace(['\n', '\r'], " ")
                .trim()
                .to_owned(),
        )
        .filter(|v| !v.is_empty())
    };
    let placed = mono_core::store::sessions::placed(s.store.conn(), id)?;
    Ok(RemotePlace {
        project: clean(project),
        title: placed
            .as_ref()
            .and_then(|p| p.title.as_deref())
            .and_then(clean),
        branch: placed
            .as_ref()
            .and_then(|p| p.branch.as_deref())
            .and_then(clean),
    })
}

fn fingerprint(text: &str) -> u64 {
    use sha2::Digest as _;
    let d = sha2::Sha256::digest(text.as_bytes());
    let mut b = [0u8; 8];
    b[1..].copy_from_slice(&d[..7]);
    u64::from_be_bytes(b)
}

fn send_place(
    s: &Source<'_>,
    session: &str,
    place: &RemotePlace,
    now: OffsetDateTime,
) -> Result<usize, LogError> {
    let conn = s.store.conn();
    let text = serde_json::to_string(place).map_err(std::io::Error::other)?;
    let mark = fingerprint(&text);
    let at = logs::sent(conn, session, PLACE)?;
    if at.seq > 0 && at.lines == mark {
        return Ok(0);
    }
    let q = Queue::open(s.dir)?;
    let fenced = fenced_by(&q, s.tenant, session)?;
    let c = Chunk {
        session: session.to_owned(),
        part: PLACE.to_owned(),
        seq: at.seq,
        project: String::new(),
        cwd: String::new(),
        cwd_masked: String::new(),
        conversation: None,
        lines: vec![text],
    };
    seal_chunk(s, (&q, fenced), &c, now)?;
    logs::set_sent(
        conn,
        session,
        PLACE,
        Sent {
            lines: mark,
            seq: at.seq + 1,
        },
    )?;
    Ok(1)
}

pub fn place_of(
    store: &Store,
    ring: &Ring,
    tenant: &str,
    session: &str,
) -> Result<Option<RemotePlace>, LogError> {
    let Some(last) = logs::of_session(store.conn(), tenant, session, PLACE)?.pop() else {
        return Ok(None);
    };
    let Some(plain) = ring.open(&aad(tenant, session, PLACE, last.seq), &last.sealed) else {
        return Ok(None);
    };
    let c: Chunk = serde_json::from_slice(&plain).map_err(std::io::Error::other)?;
    Ok(c.lines.first().and_then(|l| serde_json::from_str(l).ok()))
}

pub fn seal_new(s: &Source<'_>, now: OffsetDateTime) -> Result<usize, LogError> {
    let mut rows = 0;
    for logged in logs::sessions_of(s.store.conn(), s.profile)? {
        let Ok(uuid) = logged.session.parse() else {
            continue;
        };
        let id = SessionId(uuid);
        let root = logged.root.clone().unwrap_or_default();
        let cwd = logged.cwd.clone().unwrap_or_default();
        let place = Place {
            project: crate::share::project_of(s.git, Path::new(&root)),
            cwd_masked: s.rules.home().mask(&cwd),
            cwd,
            conversation: conversation_of(s.store, id)?,
        };
        let bodies: Vec<String> = events::after(s.store.conn(), id, None)?
            .into_iter()
            .map(|e| e.body)
            .collect();
        rows += send(s, &logged.session, EVENTS, &place, &bodies, now)?;
        let remote = described(s, id, &place.project)?;
        rows += send_place(s, &logged.session, &remote, now)?;
        let Some(conv) = &place.conversation else {
            continue;
        };
        let Some(path) = claude_transcript(Path::new(s.profile), conv) else {
            continue;
        };
        let text = std::fs::read_to_string(path)?;
        let lines: Vec<String> = text
            .lines()
            .map(|l| s.rules.home().mask(&s.rules.apply(l, &Ctx::wire()).text))
            .collect();
        rows += send(s, &logged.session, TRANSCRIPT, &place, &lines, now)?;
    }
    Ok(rows)
}

pub fn take_in(
    store: &Store,
    tenant: &str,
    id: &str,
    sealed: &str,
    origin: Option<&str>,
) -> Result<bool, LogError> {
    let mut parts = id.splitn(3, '/');
    let (Some(session), Some(part), Some(seq)) = (parts.next(), parts.next(), parts.next()) else {
        return Ok(false);
    };
    let Ok(seq) = seq.parse::<u64>() else {
        return Ok(false);
    };
    Ok(logs::put_in(
        store.conn(),
        &Sealed {
            tenant: tenant.to_owned(),
            session: session.to_owned(),
            part: part.to_owned(),
            seq,
            sealed: sealed.to_owned(),
            origin: origin.map(str::to_owned),
            at: crate::queue::now_text(),
        },
    )?)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    pub conversation: String,
    pub path: PathBuf,
    pub cwd: PathBuf,
    pub repo: mono_core::domain::RepoId,
    pub lines: usize,
}

fn moved_past(here: &Here<'_>, session: &str, restored: u64) -> Result<(), LogError> {
    let conn = here.store.conn();
    for part in [EVENTS, TRANSCRIPT, PLACE] {
        let next = logs::of_session(conn, here.tenant, session, part)?
            .last()
            .map_or(0, |r| r.seq + 1);
        let mut at = logs::sent(conn, session, part)?;
        at.seq = at.seq.max(next);
        if part == TRANSCRIPT {
            at.lines = restored;
        }
        logs::set_sent(conn, session, part, at)?;
    }
    Ok(())
}

fn private_write(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())
}

pub struct Here<'a> {
    pub store: &'a Store,
    pub git: &'a Git,
    pub client: &'a Client,
    pub tenant: &'a str,
    pub config: &'a Path,
}

pub async fn continue_here(
    here: &Here<'_>,
    ring: Option<&Ring>,
    locked: &[Why],
    session: &str,
) -> Result<Restored, LogError> {
    let ask = LeaseAsk {
        tenant: here.tenant.to_owned(),
        session: session.to_owned(),
        fencing: None,
        ttl_secs: 0,
    };
    match here.client.lease(proto::LEASE_STATE, &ask).await {
        Ok(l) if l.live => {
            return Err(LogError::Refused(format!(
                "the session is live on device {} until {}; continue it there or wait",
                l.device, l.expires_at
            )));
        }
        Ok(_) | Err(ClientError::Refused { status: 404, .. }) => {}
        Err(e) => return Err(e.into()),
    }
    let Some(ring) = ring else {
        return Err(LogError::Locked(locked.to_vec()));
    };
    let mut chunks: Vec<Chunk> = Vec::new();
    for row in logs::of_session(here.store.conn(), here.tenant, session, TRANSCRIPT)? {
        let plain = ring
            .open(&aad(here.tenant, session, TRANSCRIPT, row.seq), &row.sealed)
            .ok_or_else(|| {
                LogError::Refused(format!(
                    "part {} of the transcript does not open with this log key",
                    row.seq
                ))
            })?;
        chunks.push(serde_json::from_slice(&plain).map_err(std::io::Error::other)?);
    }
    let first = chunks.first().ok_or_else(|| {
        LogError::Refused("no transcript of this session reached this device".into())
    })?;
    let conversation = chunks
        .iter()
        .rev()
        .find_map(|c| c.conversation.clone())
        .ok_or_else(|| LogError::Refused("the session has no Claude conversation".into()))?;
    if !conversation_id(&conversation) {
        return Err(LogError::Refused(
            "the session names a Claude conversation that is not an id".into(),
        ));
    }
    let local = repos::list(here.store.conn())?
        .into_iter()
        .find(|r| crate::share::project_of(here.git, &r.path) == first.project)
        .ok_or_else(|| {
            LogError::Refused(format!(
                "the project {} is not on this device; add its checkout to Projects first",
                first.project
            ))
        })?;
    let new = local.path.display().to_string();
    let mut text = String::new();
    let mut lines = 0;
    for c in &chunks {
        for l in &c.lines {
            let mut l = l.clone();
            for old in [&c.cwd, &c.cwd_masked] {
                if !old.is_empty() && *old != new {
                    l = l.replace(old.as_str(), &new);
                }
            }
            text.push_str(&l);
            text.push('\n');
            lines += 1;
        }
    }
    let path = here
        .config
        .join("projects")
        .join(encode_dir(&local.path))
        .join(format!("{conversation}.jsonl"));
    private_write(&path, &text)?;
    moved_past(here, session, u64::try_from(lines).unwrap_or(u64::MAX))?;
    Ok(Restored {
        conversation,
        path,
        cwd: local.path,
        repo: local.id,
        lines,
    })
}

fn model_of(text: &str) -> String {
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["type"] == "assistant")
        .and_then(|v| v["message"]["model"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub struct Adopt<'a> {
    pub store: &'a Store,
    pub data: &'a Path,
    pub profile: &'a str,
}

pub fn adopt(
    a: &Adopt<'_>,
    session: &str,
    (restored, place): (&Restored, &RemotePlace),
    now: OffsetDateTime,
) -> Result<SessionId, LogError> {
    let uuid = session
        .parse()
        .map_err(|_| LogError::Refused(format!("{session} is not a session id")))?;
    let id = SessionId(uuid);
    let conn = a.store.conn();
    if mono_core::store::sessions::get(conn, id)?.is_some() {
        return Ok(id);
    }
    let text = std::fs::read_to_string(&restored.path)?;
    let row = mono_core::domain::Session {
        id,
        workstream: None,
        harness: "claude".into(),
        model: model_of(&text),
        started_at: now,
        ended_at: Some(now),
        transcript_path: mono_agents::harness::transcript::transcript_path(a.data, id),
    };
    mono_core::store::sessions::insert(conn, &row)?;
    let origin = mono_core::store::sessions::Origin {
        repo: restored.repo,
        branch: place.branch.clone(),
        title: place.title.clone().unwrap_or_default(),
        profile: None,
    };
    mono_core::store::sessions::set_origin(conn, id, &origin)?;
    mono_core::store::profiles::set_session(conn, id, Some(a.profile))?;
    Ok(id)
}

#[cfg(test)]
mod tests;
