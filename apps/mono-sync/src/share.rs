use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use base64::Engine as _;

use mono_agents::audit::{AuditStore, Entry, Kind as AuditKind};
use mono_core::domain::{Repo, RepoId, SessionId, Skill, SkillId};
use mono_core::memory::{Audience, Kind, RecordId};
use mono_core::redact::{Ctx, Rules};
use mono_core::store::shares::{self, InRecord, Incoming, Out, RemoteSession};
use mono_core::store::teams::{self, Of};
use mono_core::store::{Store, memory, notes, repos, sessions, skill_review, skills, vectors};
use mono_git::run::Git;
use time::OffsetDateTime;

use crate::daemon;
use crate::proto::Row;
use crate::queue::Queue;
use crate::store::personal;

pub const MAGIC: &str = "monochrome-share/v1";
pub const SHARE: &str = "share";
pub const RETRACT: &str = "retract";
pub const SESSION: &str = "session";
pub const TEAM_LINK: &str = "team-link";
pub const VECTOR_MODEL: &str = "vector-model";
pub const VECTOR: &str = "vector";
pub const NO_TEAM: &str = "this project has no team";
pub const NOTE_MINE: &str = "a note goes to your own devices only";
const GIT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Record(RecordId),
    Skill(SkillId),
    Journal(i64),
    Note(i64),
}

impl Item {
    fn kind(&self) -> &'static str {
        match self {
            Item::Record(_) => "record",
            Item::Skill(_) => "skill",
            Item::Journal(_) => "journal",
            Item::Note(_) => "note",
        }
    }

    fn key(&self) -> String {
        match self {
            Item::Record(id) => id.to_string(),
            Item::Skill(id) => id.0.to_string(),
            Item::Journal(id) | Item::Note(id) => id.to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dest {
    MyDevices,
    Team(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    MyDevices,
    Team,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Masked {
    pub start: usize,
    pub len: usize,
    pub rule: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub item: Item,
    pub bytes: String,
    pub masked: Vec<Masked>,
    pub denied: Option<String>,
    pub team_allowed: bool,
    pub team: Option<String>,
    pub team_denied: Option<String>,
    pub preselected: Choice,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorLine {
    pub model: String,
    pub dims: usize,
    pub start: usize,
    pub len: usize,
}

impl Preview {
    pub fn vector(&self) -> Option<VectorLine> {
        let head = self.bytes.split_once("\n---\n")?.0;
        let mut model = None;
        let mut line = None;
        let mut at = 0;
        for l in head.split('\n') {
            if let Some(m) = l.strip_prefix(&format!("{VECTOR_MODEL}: ")) {
                model = Some(m.to_owned());
            } else if let Some(b) = l.strip_prefix(&format!("{VECTOR}: ")) {
                let dims = base64::engine::general_purpose::STANDARD
                    .decode(b)
                    .ok()
                    .and_then(|x| vectors::from_bytes(&x))
                    .map_or(0, |v| v.len());
                line = Some((at, l.len(), dims));
            }
            at += l.len() + 1;
        }
        let (start, len, dims) = line?;
        Some(VectorLine {
            model: model?,
            dims,
            start,
            len,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error("{0}")]
    Refused(String),
    #[error("store: {0}")]
    Store(#[from] mono_core::store::Error),
    #[error("queue: {0}")]
    Queue(#[from] rusqlite::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

fn refused(why: impl Into<String>) -> ShareError {
    ShareError::Refused(why.into())
}

pub struct Scope<'a> {
    pub store: &'a Store,
    pub git: &'a Git,
    pub rules: &'a Rules,
}

struct Parts {
    header: Vec<(&'static str, String)>,
    content: String,
    repo: Option<Repo>,
    session: Option<SessionId>,
    paths: Vec<String>,
    decision: bool,
    mine_only: bool,
    profile: Option<String>,
}

fn project(s: &Scope<'_>, repo: Option<&Repo>) -> String {
    repo.map(|r| project_of(s.git, &r.path)).unwrap_or_default()
}

pub fn project_of(git: &Git, path: &Path) -> String {
    if path.as_os_str().is_empty() {
        return String::new();
    }
    mono_agents::shadow::identity(git, path)
}

fn parts(s: &Scope<'_>, item: &Item) -> Result<Parts, ShareError> {
    let conn = s.store.conn();
    let gone = || refused(format!("the {} is gone", item.kind()));
    Ok(match item {
        Item::Record(id) => {
            let r = memory::get(conn, id)?.ok_or_else(gone)?;
            let repo = repos::get(conn, r.repo)?;
            let paths: Vec<String> = r.links.iter().map(|l| l.path.clone()).collect();
            Parts {
                header: vec![
                    ("record-kind", r.kind.as_str().to_owned()),
                    ("project", project(s, repo.as_ref())),
                    ("files", paths.join(", ")),
                ],
                content: r.text,
                repo,
                session: r.session,
                decision: r.kind == Kind::Decision,
                mine_only: r.kind == Kind::Note
                    && memory::audience(conn, id)? != Some(Audience::Team),
                paths,
                profile: teams::profile_of(conn, Of::Record(id))?,
            }
        }
        Item::Skill(id) => {
            let k = skills::get(conn, *id)?.ok_or_else(gone)?;
            let repo = k.repo.map(|r| repos::get(conn, r)).transpose()?.flatten();
            Parts {
                header: vec![("name", k.name), ("project", project(s, repo.as_ref()))],
                content: k.body,
                repo,
                session: None,
                paths: Vec::new(),
                decision: false,
                mine_only: false,
                profile: teams::profile_of(conn, Of::Skill(*id))?,
            }
        }
        Item::Journal(id) => {
            let (repo_id, pass) = memory::pass(conn, *id)?.ok_or_else(gone)?;
            let repo = repos::get(conn, repo_id)?;
            let mut content = String::new();
            let mut paths = Vec::new();
            for added in &pass.added {
                if let Some(r) = memory::get(conn, added)? {
                    let _ = writeln!(content, "+ {}: {}", r.kind.as_str(), one_line(&r.text));
                    paths.extend(r.links.iter().map(|l| l.path.clone()));
                }
            }
            for g in mono_agents::memory::gc::gone(&pass) {
                let _ = writeln!(content, "- {}: {}", g.kind.as_str(), one_line(&g.text));
            }
            Parts {
                header: vec![("project", project(s, repo.as_ref()))],
                content,
                repo,
                session: pass.session,
                paths,
                decision: false,
                mine_only: false,
                profile: teams::profile_of(conn, Of::Journal(*id))?,
            }
        }
        Item::Note(id) => {
            let n = notes::get(conn, *id)?.ok_or_else(gone)?;
            let repo = repos::get(conn, n.repo)?;
            Parts {
                header: vec![
                    ("title", one_line(&n.title)),
                    ("note-kind", n.kind),
                    ("project", project(s, repo.as_ref())),
                ],
                content: n.body,
                repo,
                session: n.session,
                paths: Vec::new(),
                decision: false,
                mine_only: true,
                profile: teams::profile_of(conn, Of::Note(*id))?,
            }
        }
    })
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn committed(s: &Scope<'_>, repo: &Repo, session: SessionId) -> Vec<(String, Vec<String>)> {
    let Ok(Some(row)) = sessions::get(s.store.conn(), session) else {
        return Vec::new();
    };
    let fmt = &time::format_description::well_known::Rfc3339;
    let since = row.started_at.format(fmt).unwrap_or_default();
    let until = row
        .ended_at
        .unwrap_or_else(OffsetDateTime::now_utc)
        .format(fmt)
        .unwrap_or_default();
    let argv = [
        "log",
        "--branches",
        "--format=@%H",
        "--name-only",
        &format!("--since={since}"),
        &format!("--until={until}"),
    ];
    let Ok(out) = s.git.run(&repo.path, &argv, GIT_WAIT) else {
        return Vec::new();
    };
    let mut commits: Vec<(String, Vec<String>)> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(sha) = line.strip_prefix('@') {
            commits.push((sha.to_owned(), Vec::new()));
        } else if let Some(last) = commits.last_mut()
            && !line.trim().is_empty()
        {
            last.1.push(line.trim().to_owned());
        }
    }
    commits
}

fn team_of(s: &Scope<'_>, p: &Parts) -> Result<Result<String, &'static str>, ShareError> {
    if p.mine_only {
        return Ok(Err(NOTE_MINE));
    }
    let Some(repo) = &p.repo else {
        return Ok(Err(NO_TEAM));
    };
    let project = project_of(s.git, &repo.path);
    if project.is_empty() {
        return Ok(Err(NO_TEAM));
    }
    Ok(teams::team(s.store.conn(), &project, p.profile.as_deref())?.ok_or(NO_TEAM))
}

fn preselect(
    s: &Scope<'_>,
    item: &Item,
    p: &Parts,
    team: &Result<String, &str>,
) -> (Choice, String) {
    let mine = |why: &str| (Choice::MyDevices, why.to_owned());
    if let Err(why) = team {
        return mine(why);
    }
    if let Item::Skill(_) = item {
        return match &p.repo {
            Some(r) => (Choice::Team, format!("a skill of the project {}", r.name)),
            None => mine("a personal skill, not tied to a project"),
        };
    }
    let (Some(repo), Some(session)) = (&p.repo, p.session) else {
        return mine("it has no session that could have committed it");
    };
    let commits = committed(s, repo, session);
    let short = |sha: &str| sha.chars().take(7).collect::<String>();
    for (sha, files) in &commits {
        if let Some(f) = p.paths.iter().find(|f| files.contains(f)) {
            return (
                Choice::Team,
                format!("its session committed {f} in {}", short(sha)),
            );
        }
    }
    match commits.first() {
        Some((sha, _)) if p.decision => (
            Choice::Team,
            format!("a decision of a session that committed {}", short(sha)),
        ),
        _ => mine("its session committed none of its files"),
    }
}

fn vector_of(s: &Scope<'_>, item: &Item) -> Result<Option<(String, String)>, ShareError> {
    let conn = s.store.conn();
    let key = match item {
        Item::Record(id) => {
            vectors::record_item(conn, &id.actor, id.clock)?.map(|i| (vectors::Kind::Record, i))
        }
        Item::Note(id) => Some((vectors::Kind::Note, *id)),
        Item::Skill(_) | Item::Journal(_) => None,
    };
    let Some((kind, id)) = key else {
        return Ok(None);
    };
    Ok(vectors::latest_of(conn, kind, id)?.map(|(m, v)| {
        (
            m.tag,
            base64::engine::general_purpose::STANDARD.encode(vectors::to_bytes(&v)),
        )
    }))
}

pub fn preview(s: &Scope<'_>, item: &Item) -> Result<Preview, ShareError> {
    let p = parts(s, item)?;
    let out = s.rules.apply(&p.content, &Ctx::default());
    let masked_text = s.rules.home().mask(&out.text);
    let mut bytes = format!("{MAGIC}\nkind: {}\nid: {}\n", item.kind(), item.key());
    for (k, v) in &p.header {
        let _ = writeln!(bytes, "{k}: {}", one_line(v));
    }
    if masked_text == p.content
        && let Some((tag, b64)) = vector_of(s, item)?
    {
        let _ = writeln!(bytes, "{VECTOR_MODEL}: {tag}");
        let _ = writeln!(bytes, "{VECTOR}: {b64}");
    }
    bytes.push_str("---\n");
    let head = bytes.len();
    let mut masked: Vec<Masked> = out
        .hits
        .iter()
        .filter(|h| h.class > 0)
        .map(|h| Masked {
            start: head + h.start,
            len: h.len,
            rule: h.rule.clone(),
        })
        .collect();
    if masked_text != out.text {
        masked.push(Masked {
            start: head,
            len: 0,
            rule: mono_core::redact::HOME_RULE.to_owned(),
        });
    }
    bytes.push_str(&masked_text);
    let team = team_of(s, &p)?;
    let (preselected, reason) = preselect(s, item, &p, &team);
    Ok(Preview {
        team_allowed: team.is_ok(),
        team_denied: team.as_ref().err().map(|w| (*w).to_owned()),
        team: team.ok(),
        item: item.clone(),
        bytes,
        masked,
        denied: out.denied,
        preselected,
        reason,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shared {
    pub id: RecordId,
    pub tenant: String,
}

fn tenant_for(dir: &Path, dest: &Dest) -> Result<(String, crate::client::Identity), ShareError> {
    let (_, id) =
        daemon::load(dir).map_err(|_| refused("this profile has not joined a sync server"))?;
    let tenant = match dest {
        Dest::MyDevices => personal(&id.user),
        Dest::Team(t) if !t.starts_with("personal:") && id.tenants.contains(t) => t.clone(),
        Dest::Team(t) => return Err(refused(format!("this device is not in the team {t}"))),
    };
    Ok((tenant, id))
}

fn audit(log: Option<&AuditStore>, subject: &str, outcome: &str) {
    if let Some(a) = log
        && let Err(e) = a.append(Entry::new(AuditKind::Audit, "engineer", subject, outcome))
    {
        tracing::warn!("share not audited: {e}");
    }
}

fn send(
    s: &Scope<'_>,
    dir: &Path,
    out: &Out,
    kind: &str,
    now: OffsetDateTime,
) -> Result<RecordId, ShareError> {
    let id = shares::record_out(s.store.conn(), out, now)?;
    let row = Row {
        actor: id.actor.clone(),
        clock: id.clock,
        kind: kind.to_owned(),
        body: out.body.clone(),
        origin: None,
    };
    Queue::open(dir)?.enqueue(&out.tenant, None, &[row])?;
    Ok(id)
}

pub fn share(
    s: &Scope<'_>,
    dir: &Path,
    (item, dest, seen): (&Item, &Dest, &str),
    log: Option<&AuditStore>,
    now: OffsetDateTime,
) -> Result<Shared, ShareError> {
    let (tenant, me) = tenant_for(dir, dest)?;
    if shares::actor(s.store.conn())? != me.actor {
        return Err(refused("this device joined the server under another actor"));
    }
    let p = preview(s, item)?;
    if let Dest::Team(t) = dest {
        match (&p.team, &p.team_denied) {
            (_, Some(why)) => return Err(refused(why.clone())),
            (Some(bound), _) if bound != t => {
                return Err(refused(format!("this project's team is {bound}")));
            }
            _ => {}
        }
    }
    if let Some(rule) = &p.denied {
        return Err(refused(format!("rule {rule} denies this text")));
    }
    if p.bytes != seen {
        return Err(refused("the text changed since the preview; look again"));
    }
    let out = Out {
        tenant: tenant.clone(),
        item_kind: item.kind().to_owned(),
        item_key: item.key(),
        body: p.bytes,
    };
    let id = send(s, dir, &out, SHARE, now)?;
    audit(
        log,
        &format!("share {} {} to {tenant}", item.kind(), item.key()),
        "shared",
    );
    Ok(Shared { id, tenant })
}

pub fn team_profiles(store: &Store) -> Result<Vec<Option<String>>, ShareError> {
    let mut stmt = store.conn().prepare(
        "SELECT DISTINCT profile FROM memory WHERE audience = 'team' AND origin IS NULL \
         UNION SELECT DISTINCT profile FROM skill WHERE audience = 'team' AND origin IS NULL",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn awaiting_team(
    store: &Store,
    profile: Option<&str>,
) -> Result<Vec<(RepoId, Item)>, ShareError> {
    let conn = store.conn();
    let live = |item: &Item| -> Result<bool, ShareError> {
        Ok(!shares::live_out(conn, item.kind(), &item.key())?.is_empty())
    };
    let mut out = Vec::new();
    for id in memory::for_team(conn, profile)? {
        let Some(r) = memory::get(conn, &id)? else {
            continue;
        };
        let item = Item::Record(id);
        if !live(&item)? {
            out.push((r.repo, item));
        }
    }
    let held = skill_review::proposed(conn)?;
    for id in skills::for_team(conn, profile)? {
        let Some(repo) = skills::get(conn, id)?.and_then(|k| k.repo) else {
            continue;
        };
        let item = Item::Skill(id);
        if !held.contains(&id) && !live(&item)? {
            out.push((repo, item));
        }
    }
    Ok(out)
}

pub fn publish(
    s: &Scope<'_>,
    dir: &Path,
    item: &Item,
    log: Option<&AuditStore>,
    now: OffsetDateTime,
) -> Result<Option<Shared>, ShareError> {
    let p = preview(s, item)?;
    if p.denied.is_some() {
        return Ok(None);
    }
    let joined = |t: &str| daemon::load(dir).is_ok_and(|(_, id)| id.tenants.iter().any(|x| x == t));
    let dest = match (p.team, p.team_denied) {
        (Some(t), None) if joined(&t) => Dest::Team(t),
        _ => Dest::MyDevices,
    };
    share(s, dir, (item, &dest, &p.bytes), log, now).map(Some)
}

pub fn retract(
    s: &Scope<'_>,
    dir: &Path,
    share: &RecordId,
    log: Option<&AuditStore>,
    now: OffsetDateTime,
) -> Result<(), ShareError> {
    let tenant = shares::retract_out(s.store.conn(), share, now)?
        .ok_or_else(|| refused("nothing live was shared under that id"))?;
    let out = Out {
        tenant: tenant.clone(),
        item_kind: RETRACT.to_owned(),
        item_key: share.to_string(),
        body: format!("{MAGIC}\nkind: {RETRACT}\nid: {share}\n---\n"),
    };
    send(s, dir, &out, RETRACT, now)?;
    audit(log, &format!("retract {share} from {tenant}"), "retracted");
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillShared {
    pub tenant: String,
    pub share: RecordId,
    pub current: bool,
}

fn team_shares(store: &Store, id: SkillId) -> Result<Vec<shares::Shared>, ShareError> {
    Ok(
        shares::live_out(store.conn(), Item::Skill(id).kind(), &Item::Skill(id).key())?
            .into_iter()
            .filter(|s| !s.tenant.starts_with("personal:"))
            .collect(),
    )
}

pub fn skill_shared(s: &Scope<'_>, id: SkillId) -> Result<Option<SkillShared>, ShareError> {
    let Some(last) = team_shares(s.store, id)?.pop() else {
        return Ok(None);
    };
    let bytes = preview(s, &Item::Skill(id))?.bytes;
    Ok(Some(SkillShared {
        current: last.body == bytes,
        tenant: last.tenant,
        share: last.id,
    }))
}

pub fn set_skill_shared(
    s: &Scope<'_>,
    dir: &Path,
    (id, seen): (SkillId, Option<&str>),
    log: Option<&AuditStore>,
    now: OffsetDateTime,
) -> Result<Option<Shared>, ShareError> {
    let Some(seen) = seen else {
        for old in team_shares(s.store, id)? {
            retract(s, dir, &old.id, log, now)?;
        }
        return Ok(None);
    };
    let p = preview(s, &Item::Skill(id))?;
    let team = match (p.team, p.team_denied) {
        (Some(t), None) => t,
        (_, why) => return Err(refused(why.unwrap_or_else(|| NO_TEAM.to_owned()))),
    };
    if let Some(cur) = skill_shared(s, id)?
        && cur.current
        && cur.tenant == team
    {
        return Ok(Some(Shared {
            id: cur.share,
            tenant: cur.tenant,
        }));
    }
    let dest = Dest::Team(team);
    share(s, dir, (&Item::Skill(id), &dest, seen), log, now).map(Some)
}

pub fn session_state(
    store: &Store,
    dir: &Path,
    session: &str,
    state: &str,
    now: OffsetDateTime,
) -> Result<bool, ShareError> {
    let Ok((_, me)) = daemon::load(dir) else {
        return Ok(false);
    };
    let out = Out {
        tenant: personal(&me.user),
        item_kind: SESSION.to_owned(),
        item_key: session.to_owned(),
        body: format!("{MAGIC}\nkind: {SESSION}\nid: {session}\nstate: {state}\n---\n"),
    };
    let id = shares::record_out(store.conn(), &out, now)?;
    let row = Row {
        actor: id.actor,
        clock: id.clock,
        kind: SESSION.to_owned(),
        body: out.body,
        origin: None,
    };
    Queue::open(dir)?.enqueue(&out.tenant, None, &[row])?;
    Ok(true)
}

struct Parsed<'a> {
    fields: BTreeMap<&'a str, &'a str>,
    content: &'a str,
}

fn parse(body: &str) -> Option<Parsed<'_>> {
    let rest = body.strip_prefix(MAGIC)?.strip_prefix('\n')?;
    let (head, content) = rest.split_once("---\n")?;
    let fields = head
        .lines()
        .filter_map(|l| {
            l.split_once(": ")
                .or_else(|| l.strip_suffix(':').map(|k| (k, "")))
        })
        .collect();
    Some(Parsed { fields, content })
}

fn take_vector(
    conn: &rusqlite::Connection,
    p: &Parsed<'_>,
    (kind, item): (vectors::Kind, i64),
) -> Result<bool, ShareError> {
    let (Some(tag), Some(b64)) = (p.fields.get(VECTOR_MODEL), p.fields.get(VECTOR)) else {
        return Ok(false);
    };
    let Some(v) = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .ok()
        .and_then(|b| vectors::from_bytes(&b))
    else {
        return Ok(false);
    };
    Ok(vectors::take(conn, kind, item, (tag, &v))?)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub records: usize,
    pub skills: usize,
    pub notes: usize,
    pub retracted: usize,
    pub sessions: usize,
    pub links: usize,
    pub skipped: usize,
}

fn projects(store: &Store, git: &Git) -> Result<BTreeMap<String, RepoId>, ShareError> {
    Ok(repos::list(store.conn())?
        .into_iter()
        .map(|r| (mono_agents::shadow::identity(git, &r.path), r.id))
        .collect())
}

fn personal_tenant(tenant: &str) -> bool {
    tenant.starts_with("personal:")
}

fn admitted(
    conn: &rusqlite::Connection,
    tenant: &str,
    (kind, project): (&str, &str),
    profile: Option<&str>,
) -> Result<bool, ShareError> {
    if personal_tenant(tenant) || !matches!(kind, "record" | "skill" | "note" | "journal") {
        return Ok(true);
    }
    if kind == "note" || project.is_empty() {
        return Ok(false);
    }
    Ok(teams::team(conn, project, profile)?.is_none_or(|t| t == tenant))
}

pub fn import(
    store: &Store,
    git: &Git,
    dir: &Path,
    profile: Option<&str>,
    now: OffsetDateTime,
) -> Result<Imported, ShareError> {
    let (_, me) = daemon::load(dir)?;
    let place = dir.display().to_string();
    let q = Queue::open(dir)?;
    let mut cursor = shares::cursor(store.conn(), &place)?;
    let mut done = Imported::default();
    let mut known: Option<BTreeMap<String, RepoId>> = None;
    loop {
        let batch = q.inbox(cursor, 200)?;
        if batch.is_empty() {
            break;
        }
        for (seq, tenant, row) in batch {
            cursor = seq;
            let own = row.actor == me.actor;
            if own && row.kind != crate::logsync::LOG_KIND {
                continue;
            }
            let Some(p) = parse(&row.body) else {
                done.skipped += 1;
                continue;
            };
            let inc = Incoming {
                share: RecordId {
                    actor: row.actor.clone(),
                    clock: row.clock,
                },
                tenant: tenant.clone(),
                origin: row.origin.clone(),
                profile: profile.map(str::to_owned),
                at: now,
            };
            let field = |k: &str| p.fields.get(k).copied().unwrap_or_default();
            let repos = match &known {
                Some(k) => k,
                None => known.insert(projects(store, git)?),
            };
            let repo = repos.get(field("project")).copied();
            let conn = store.conn();
            if !admitted(conn, &tenant, (field("kind"), field("project")), profile)? {
                done.skipped += 1;
                continue;
            }
            let applied = match (field("kind"), repo) {
                (RETRACT, _) => {
                    let gone = RecordId::parse(field("id"))
                        .map(|id| shares::retract_in(conn, &inc, &id))
                        .transpose()?
                        .unwrap_or(false);
                    done.retracted += usize::from(gone);
                    true
                }
                (crate::logsync::LOG_KIND, _) => {
                    crate::logsync::take_in(
                        store,
                        &tenant,
                        field("id"),
                        p.content,
                        row.origin.as_deref(),
                    )
                    .map_err(|e| refused(e.to_string()))?;
                    true
                }
                (crate::logkey::WRAP_KIND, _) => {
                    let at = crate::queue::now_text();
                    crate::logkey::take_wrap(store, &tenant, &p.fields, &at)
                        .map_err(|e| refused(e.to_string()))?;
                    true
                }
                (TEAM_LINK, _) if personal_tenant(&tenant) => {
                    let team = Some(field("team")).filter(|t| !t.is_empty());
                    let link = teams::Link {
                        project: field("project").to_owned(),
                        profile: profile.map(str::to_owned),
                        tenant: team.map(str::to_owned),
                        id: inc.share,
                    };
                    done.links += usize::from(teams::set(conn, &link, now)?);
                    true
                }
                (SESSION, _) => {
                    shares::remote_session(
                        conn,
                        &RemoteSession {
                            tenant,
                            session: field("id").to_owned(),
                            origin: row.origin.clone(),
                            state: field("state").to_owned(),
                            at: crate::queue::now_text(),
                        },
                    )?;
                    done.sessions += 1;
                    true
                }
                ("record", Some(repo)) => {
                    let Some((id, kind)) = RecordId::parse(field("id"))
                        .filter(|id| personal_tenant(&tenant) || id.actor == row.actor)
                        .zip(Kind::parse(field("record-kind")))
                    else {
                        done.skipped += 1;
                        continue;
                    };
                    let paths = field("files")
                        .split(", ")
                        .filter(|f| !f.is_empty())
                        .map(str::to_owned)
                        .collect();
                    let r = InRecord {
                        id,
                        kind,
                        text: p.content.to_owned(),
                        paths,
                    };
                    let new = shares::import_record(conn, &inc, repo, &r)?;
                    if new && let Some(item) = vectors::record_item(conn, &r.id.actor, r.id.clock)?
                    {
                        take_vector(conn, &p, (vectors::Kind::Record, item))?;
                    }
                    done.records += usize::from(new);
                    true
                }
                ("skill", repo) => {
                    let Ok(uuid) = field("id").parse() else {
                        done.skipped += 1;
                        continue;
                    };
                    let k = Skill {
                        id: SkillId(uuid),
                        repo,
                        name: field("name").to_owned(),
                        body: p.content.to_owned(),
                        sources: Vec::new(),
                        stale: false,
                    };
                    done.skills += usize::from(shares::import_skill(conn, &inc, &k)?);
                    true
                }
                (kind @ ("note" | "journal"), Some(repo)) => {
                    let note_kind = if kind == "journal" {
                        "journal"
                    } else {
                        field("note-kind")
                    };
                    let title = if kind == "journal" {
                        "memory pass"
                    } else {
                        field("title")
                    };
                    let n = (note_kind, title, p.content);
                    let new = shares::import_note(conn, &inc, repo, n)?;
                    if new
                        && kind == "note"
                        && let Some(item) =
                            vectors::note_item(conn, &format!("share:{}", inc.share))?
                    {
                        take_vector(conn, &p, (vectors::Kind::Note, item))?;
                    }
                    done.notes += usize::from(new);
                    true
                }
                _ => false,
            };
            done.skipped += usize::from(!applied);
        }
        shares::set_cursor(store.conn(), &place, cursor)?;
    }
    Ok(done)
}

#[cfg(test)]
pub(crate) mod tests;
