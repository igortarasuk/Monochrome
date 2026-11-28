use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use iced::futures::{Stream, stream};
use mono_agents::context;
use mono_agents::harness::{
    Attachment, Change, Harness, Permission, Picks, Profile, Recorder, Session, SessionEvent,
    SpawnError, SpawnSpec, transcript,
};
use mono_agents::policy::Gatekeeper;
use mono_agents::session_checkout::{self as checkout, Prepared, Step};
use mono_agents::session_env::{self, Ask};
use mono_core::domain::{RepoId, SessionId, Task, TaskSource, Workstream};
use mono_core::settings::{Checkout, EnvOp, EnvSettings, EnvVar, SessionAudit};
use mono_core::store::{Store, sessions, tasks, workstreams};
use mono_git::base::Notice;
use mono_git::state::{HeadState, Snapshot};
use tokio::sync::mpsc;

use super::resolve;
use crate::pool::Pool;
use crate::views::repo::jobs;
use crate::wiring::Ties;

#[derive(Clone)]
pub(crate) struct AgentSpec {
    pub(crate) harness: Arc<dyn Harness>,
    pub(crate) repo: Arc<jobs::Session>,
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) resolve: bool,
    pub(crate) send_opening: bool,
    pub(crate) title: String,
    pub(crate) model: Option<String>,
    pub(crate) mode: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) profile: Option<Profile>,
    pub(crate) store_dir: Option<PathBuf>,
    pub(crate) path_env: OsString,
    pub(crate) mcp_command: Option<PathBuf>,
    pub(crate) now: time::OffsetDateTime,
    pub(crate) checkout: Checkout,
    pub(crate) from_default: bool,
    pub(crate) gate: Option<Arc<Gatekeeper>>,
    pub(crate) ties: Ties,
    pub(crate) main_busy: Option<String>,
    pub(crate) live: Vec<SessionId>,
    pub(crate) resume: Option<Continue>,
    pub(crate) images: Vec<Attachment>,
    pub(crate) mono: Option<crate::views::monos::start::MonoStart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Continue {
    pub(crate) conversation: String,
    pub(crate) session: Option<SessionId>,
    pub(crate) cwd: PathBuf,
    pub(crate) text: String,
    pub(crate) fork: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failed {
    pub(crate) text: String,
    pub(crate) current_helps: bool,
    pub(crate) cause: Cause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cause {
    Plain,
    Refused,
    WorktreeDeleted,
}

impl From<String> for Failed {
    fn from(text: String) -> Self {
        Self {
            text,
            current_helps: false,
            cause: Cause::Plain,
        }
    }
}

impl From<&str> for Failed {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl std::ops::Deref for Failed {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnWorktree {
    pub(crate) repo: mono_core::domain::RepoId,
    pub(crate) session: SessionId,
    pub(crate) path: PathBuf,
    pub(crate) project: PathBuf,
    pub(crate) default_branch: String,
    pub(crate) branch: Option<String>,
}

pub(crate) struct Opened {
    pub(crate) session: Session,
    pub(crate) recorder: Option<Recorder>,
    pub(crate) task: Option<String>,
    pub(crate) workstream: Option<String>,
    pub(crate) opening: Option<String>,
    pub(crate) worktree: Option<OwnWorktree>,
    pub(crate) notices: Vec<String>,
    pub(crate) notes: Vec<String>,
    pub(crate) cwd: PathBuf,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("task", &self.task)
            .finish_non_exhaustive()
    }
}

fn task_line(t: &mono_core::domain::Task) -> String {
    match &t.source {
        TaskSource::Linear { identifier, .. } => format!("{identifier} {}", t.title),
        TaskSource::Local => t.title.clone(),
    }
}

fn bound(store: &Store, spec: &AgentSpec) -> (Option<Workstream>, Option<Task>) {
    if spec.from_default {
        return (None, None);
    }
    let (Some(repo), Some(branch)) = (
        spec.repo.repo_row.as_ref(),
        resolve::branch_of(&spec.snapshot.head),
    ) else {
        return (None, None);
    };
    let Ok(Some(ws)) = workstreams::by_repo_branch(store.conn(), repo.id, &branch) else {
        return (None, None);
    };
    let task = tasks::get(store.conn(), ws.task).ok().flatten();
    (Some(ws), task)
}

fn place(
    spec: &AgentSpec,
    session: SessionId,
    bound: (Option<&Workstream>, Option<&Task>),
    steps: &mut Vec<Step>,
) -> Result<Option<Prepared>, Failed> {
    let Some(repo) = spec.repo.repo_row.as_ref() else {
        return Ok(None);
    };
    if spec.checkout == Checkout::Current {
        return Ok(None);
    }
    let default = HeadState::OnBranch {
        name: repo.default_branch.clone(),
    };
    let head = if spec.from_default {
        &default
    } else {
        &spec.snapshot.head
    };
    let req = checkout::Request {
        repo,
        session,
        head,
        task: bound.1,
        workstream: bound.0,
        live: &spec.live,
        main_busy: spec.main_busy.as_deref(),
        now: spec.now,
    };
    let (r, done) = checkout::prepare(&spec.repo.git, &*spec.repo, &req);
    steps.extend(done);
    r.map(Some).map_err(|why| Failed {
        text: why.to_string(),
        current_helps: why.offers_current(),
        cause: Cause::Plain,
    })
}

fn other_profile(store: &Store, spec: &AgentSpec, id: SessionId) -> Option<String> {
    let kept = mono_core::store::profiles::of_session(store.conn(), id).ok()??;
    let wanted = profile_identity(spec);
    if wanted.as_deref() == Some(kept.as_str()) {
        return None;
    }
    let asked = spec.profile.as_ref().map_or("", |p| p.name.as_str());
    Some(format!(
        "this session belongs to the profile at {kept}; a session cannot change profile, \
         start a new session under {asked}"
    ))
}

fn native_skills(spec: &AgentSpec) -> bool {
    spec.store_dir.is_some() && spec.repo.repo_row.is_some()
}

fn skill_plugin(spec: &AgentSpec) -> Vec<PathBuf> {
    let (Some(data), Some(repo)) = (spec.store_dir.as_deref(), spec.repo.repo_row.as_ref()) else {
        return Vec::new();
    };
    let profile = profile_identity(spec);
    let git = &spec.repo.git;
    let made = jobs::with_store(&spec.repo, |s| {
        mono_agents::skills::plugin::render(s, data, git, repo, profile.as_deref())
    });
    match made {
        Some(Ok(r)) => vec![r.dir],
        Some(Err(e)) => {
            tracing::warn!("skills plugin not written: {e}");
            Vec::new()
        }
        None => Vec::new(),
    }
}

fn profile_identity(spec: &AgentSpec) -> Option<String> {
    mono_agents::harness::profiles::identity(spec.profile.as_ref(), &spec.ties.wiring.home)
}

fn context_of(
    store: &Store,
    spec: &AgentSpec,
    (ws, repo): (Option<&Workstream>, Option<RepoId>),
    at: Option<&Prepared>,
) -> Option<String> {
    let note = at.map(|p| context::Checkout {
        worktree: p.path.clone(),
        branch: p.branch.clone(),
        base: p.base.clone(),
        main: spec.repo.root.clone(),
    });
    let who = mono_core::store::profiles::Profiled::Only(profile_identity(spec));
    let skills = if native_skills(spec) {
        context::Skills::Native
    } else {
        context::Skills::Listed
    };
    let blocks = match ws {
        Some(w) => vec![
            context::build_in_as(store, w.id, &spec.snapshot, note.as_ref(), (&who, skills)).ok(),
            repo.and_then(|r| context::memory_rules_as(store, r, &who).ok())
                .filter(|t| !t.is_empty()),
            Some(context::MEMORY_HINT.to_owned()),
        ],
        None => vec![
            note.as_ref()
                .map(|n| context::checkout_block(n, &spec.snapshot.head)),
            repo.and_then(|r| {
                context::project_blocks_as(store, r, (&who, skills))
                    .inspect_err(|e| tracing::warn!("project memory not delivered: {e}"))
                    .ok()
            }),
        ],
    };
    let text: Vec<String> = blocks.into_iter().flatten().collect();
    (!text.is_empty()).then(|| text.join("\n\n"))
}

pub(crate) fn opening(base: Option<String>, snapshot: &Snapshot, resolve: bool) -> String {
    let extra = if resolve {
        resolve::block(snapshot)
    } else {
        None
    };
    [base, extra]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(crate) fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn shadow_up(spec: &AgentSpec) {
    let Some(data) = spec.store_dir.as_deref() else {
        return;
    };
    let Some(repo) = spec.repo.repo_row.as_ref().map(|r| r.id) else {
        return;
    };
    let profile = profile_identity(spec);
    let r = mono_agents::shadow::Retire {
        data,
        git: &spec.repo.git,
        project: &spec.repo.root,
        repo,
        profile: profile.as_deref(),
    };
    let now = time::OffsetDateTime::now_utc();
    match jobs::with_store(&spec.repo, |s| mono_agents::shadow::retire(s, &r, now)) {
        Some(Ok(done)) if done.removed + done.links > 0 => tracing::info!(
            links = done.links,
            files = done.removed,
            skills = done.skills.len(),
            notes = done.notes.len(),
            "old .monochrome imported and removed"
        ),
        Some(Err(e)) => tracing::warn!("old .monochrome not imported: {e}"),
        _ => {}
    }
}

pub(crate) struct LearnJob {
    pub(crate) harness: Arc<dyn Harness>,
    pub(crate) repo: Arc<jobs::Session>,
    pub(crate) store_dir: PathBuf,
    pub(crate) path_env: OsString,
    pub(crate) gate: Option<Arc<Gatekeeper>>,
    pub(crate) learn: super::model::Learn,
}

struct JobStore<'a>(&'a jobs::Session);

struct SessionStore(Arc<jobs::Session>);

impl mono_agents::memory::gc::StoreAccess for SessionStore {
    fn with(&self, f: &mut dyn FnMut(&Store)) -> bool {
        jobs::with_store(&self.0, |s| f(s)).is_some()
    }
}

fn logged(spec: &AgentSpec, r: Recorder) -> Recorder {
    let home = spec
        .gate
        .as_ref()
        .map(|g| g.home().clone())
        .unwrap_or_default();
    let store = Arc::new(SessionStore(spec.repo.clone()));
    r.with_events(mono_agents::harness::delta::EventLog::new(store, home))
}

impl mono_agents::memory::gc::StoreAccess for JobStore<'_> {
    fn with(&self, f: &mut dyn FnMut(&Store)) -> bool {
        jobs::with_store(self.0, |s| f(s)).is_some()
    }
}

pub(crate) fn learn(j: &LearnJob) -> Result<Option<crate::views::memory::model::PassRow>, String> {
    use mono_agents::memory::gc;
    let l = &j.learn;
    let cwd = l.cwd.clone().unwrap_or_else(|| j.repo.root.clone());
    if !cwd.is_dir() {
        return Err(format!("{} is gone", cwd.display()));
    }
    let body = mono_agents::ops::mcp_config(None, None, &[]);
    let config = write_config(&j.store_dir, &format!("{}.gc", l.session.0), &body)
        .map_err(|e| format!("cannot write the MCP config: {:?}", e.kind()))?;
    let key = l.session.0.to_string();
    let rules = j.gate.as_ref().map(|g| g.rules_for(Some(&key)));
    let rules = rules
        .as_deref()
        .unwrap_or(mono_core::redact::Rules::builtin());
    let pass = gc::pass(
        &gc::PassSpec {
            harness: j.harness.as_ref(),
            git: &j.repo.git,
            cwd: &cwd,
            project: &j.repo.root,
            session: l.session,
            conversation: l.conversation.clone(),
            model: l.model.clone(),
            profile: l.profile.clone(),
            mcp_config: config.clone(),
            path_env: &j.path_env,
            rules,
        },
        &JobStore(&j.repo),
    );
    let _ = std::fs::remove_file(&config);
    let pass = pass?;
    tracing::info!(
        "memory learned {}, removed {}, skipped {}",
        pass.added.len(),
        pass.removed,
        pass.skipped
    );
    let Some(repo) = j.repo.repo_row.as_ref().map(|r| r.id) else {
        return Ok(None);
    };
    let row = jobs::with_store(&j.repo, |s| {
        crate::views::memory::jobs::session_pass(s, repo, l.session)
    });
    Ok(row.flatten())
}

pub(crate) struct ForkJob {
    pub(crate) harness: Arc<dyn Harness>,
    pub(crate) repo: Arc<jobs::Session>,
    pub(crate) store_dir: PathBuf,
    pub(crate) path_env: OsString,
    pub(crate) gate: Option<Arc<Gatekeeper>>,
    pub(crate) session: SessionId,
    pub(crate) conversation: String,
    pub(crate) cwd: PathBuf,
    pub(crate) model: Option<String>,
    pub(crate) profile: Option<Profile>,
}

pub(crate) struct NameJob {
    pub(crate) fork: ForkJob,
    pub(crate) task: String,
}

pub(crate) fn with_fork<T>(
    j: &ForkJob,
    tag: &str,
    ask: impl FnOnce(&mono_agents::memory::gc::PassSpec<'_>) -> T,
) -> Result<T, String> {
    use mono_agents::memory::gc;
    let body = mono_agents::ops::mcp_config(None, None, &[]);
    let config = write_config(&j.store_dir, &format!("{}.{tag}", j.session.0), &body)
        .map_err(mono_core::err::text)?;
    let key = j.session.0.to_string();
    let rules = j.gate.as_ref().map(|g| g.rules_for(Some(&key)));
    let rules = rules
        .as_deref()
        .unwrap_or(mono_core::redact::Rules::builtin());
    let out = ask(&gc::PassSpec {
        harness: j.harness.as_ref(),
        git: &j.repo.git,
        cwd: &j.cwd,
        project: &j.repo.root,
        session: j.session,
        conversation: j.conversation.clone(),
        model: j.model.clone(),
        profile: j.profile.clone(),
        mcp_config: config.clone(),
        path_env: &j.path_env,
        rules,
    });
    let _ = std::fs::remove_file(&config);
    Ok(out)
}

pub(crate) fn fork_name(j: &NameJob) -> Option<String> {
    with_fork(&j.fork, "name", |spec| {
        mono_agents::session_branch::fork_name(spec, &j.task)
    })
    .ok()
    .flatten()
}

fn write_config(dir: &Path, name: &str, body: &str) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = dir.join("sessions");
    std::fs::DirBuilder::new().recursive(true).create(&dir)?;
    let path = dir.join(format!("{name}.mcp.json"));
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&path)?;
    f.write_all(body.as_bytes())?;
    Ok(path)
}

struct Begun {
    ws: Option<Workstream>,
    task: Option<String>,
    base: Option<String>,
    recorder: Option<Recorder>,
    at: Option<Prepared>,
}

struct First {
    ws: Option<Workstream>,
    task: Option<Task>,
    line: Option<String>,
    recorder: Option<Recorder>,
    id: SessionId,
}

fn first(
    store: &Store,
    spec: &AgentSpec,
    session: &mut Option<SessionId>,
) -> Result<First, Failed> {
    let (ws, task) = bound(store, spec);
    let model = spec.model.as_deref().unwrap_or_default();
    let name = spec.harness.name();
    let recorder = spec
        .store_dir
        .as_deref()
        .map(|dir| Recorder::begin(store, dir, ws.as_ref().map(|w| w.id), name, model, spec.now))
        .transpose()
        .map_err(|e| format!("session row not written: {e}"))?
        .map(|r| logged(spec, r));
    let id = recorder.as_ref().map_or_else(SessionId::new, Recorder::id);
    *session = Some(id);
    let line = task.as_ref().map(task_line);
    if let Some(r) = &recorder {
        mark_origin(store, spec, r, line.as_deref(), None);
    }
    Ok(First {
        ws,
        task,
        line,
        recorder,
        id,
    })
}

fn last(
    store: &Store,
    spec: &AgentSpec,
    f: First,
    at: Result<Option<Prepared>, Failed>,
) -> Result<Begun, Failed> {
    let First {
        ws, line, recorder, ..
    } = f;
    let at = match at {
        Ok(at) => at,
        Err(why) => {
            if let Some(r) = &recorder {
                let _ = end_row(store, r, None, &format!("start failed: {why}"), &spec.ties);
            }
            return Err(why);
        }
    };
    let ws = at.as_ref().and_then(|p| p.workstream.clone()).or(ws);
    if let (Some(r), Some(_)) = (&recorder, &at) {
        mark_origin(store, spec, r, line.as_deref(), at.as_ref());
    }
    if let Some(r) = &recorder {
        record_picks(r, spec);
    }
    let repo = recorder
        .as_ref()
        .and_then(|r| sessions::repo_of(store.conn(), r.id()).ok().flatten());
    let base = context_of(store, spec, (ws.as_ref(), repo), at.as_ref());
    let row = recorder.as_ref().map(Recorder::id);
    let base = crate::views::monos::start::bind(
        store,
        spec.ties.wiring.audit.as_deref(),
        spec.mono.as_ref(),
        row,
        base,
    );
    Ok(Begun {
        ws,
        task: line,
        base,
        recorder,
        at,
    })
}

fn record_picks(r: &Recorder, spec: &AgentSpec) {
    let picks = Picks {
        model: spec.model.clone(),
        mode: spec.mode.clone(),
        effort: spec.effort.clone(),
    };
    if let Err(e) = r.append_picks(&picks) {
        tracing::warn!("session picks not stored: {:?}", e.kind());
    }
}

fn begin(
    spec: &AgentSpec,
    session: &mut Option<SessionId>,
    steps: &mut Vec<Step>,
) -> Result<Option<Begun>, Failed> {
    let Some(f) = jobs::with_store(&spec.repo, |store| first(store, spec, session)).transpose()?
    else {
        return Ok(None);
    };
    let bound = (f.ws.as_ref(), f.task.as_ref());
    let at = place(spec, f.id, bound, steps);
    jobs::with_store(&spec.repo, |store| last(store, spec, f, at))
        .unwrap_or_else(|| Err(Failed::from("the store is not open")))
        .map(Some)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Allow,
    Always,
    Skip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EnvAsk {
    pub(crate) branch: Option<String>,
    pub(crate) vars: Vec<Ask>,
}

pub(crate) struct Paused {
    spec: AgentSpec,
    cwd: PathBuf,
    recorder: Option<Recorder>,
    task: Option<String>,
    workstream: Option<String>,
    message: String,
    system: Option<String>,
    worktree: Option<OwnWorktree>,
    checkout: Option<Notice>,
    allow: Vec<String>,
    skip: Vec<String>,
    pub(crate) ask: EnvAsk,
}

impl Paused {
    pub(crate) fn session(&self) -> Option<SessionId> {
        self.recorder.as_ref().map(Recorder::id)
    }
}

impl std::fmt::Debug for Paused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Paused")
            .field("ask", &self.ask)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub(crate) enum Started {
    Opened(Box<Opened>),
    Asked(Box<Paused>),
}

pub(crate) fn open(mut spec: AgentSpec) -> Result<Started, Failed> {
    if let Some(c) = spec.resume.clone() {
        return reopen(spec, c);
    }
    let (m, e, p) = (&mut spec.model, &mut spec.effort, &mut spec.profile);
    crate::views::monos::start::adopt(spec.mono.as_ref(), m, e, p);
    let mut session = None;
    let mut steps = Vec::new();
    let found = begin(&spec, &mut session, &mut steps);
    if let (Some(gate), Some(id)) = (&spec.gate, session) {
        checkout::audit(gate, id, &steps);
    }
    let b = found?.unwrap_or(Begun {
        ws: None,
        task: None,
        base: None,
        recorder: None,
        at: None,
    });
    let Begun {
        ws,
        task,
        base,
        recorder,
        at,
    } = b;
    let workstream = ws.map(|w| w.branch);
    let system = base.map(|b| mono_agents::harness::claude::system_text(&b));
    if let (Some(r), Some(text)) = (&recorder, &system)
        && let Err(e) = r.append_context(text)
    {
        tracing::warn!("launch context not stored: {:?}", e.kind());
    }
    let prompt = crate::views::monos::start::run_prompt(spec.mono.as_ref());
    let message = opening(prompt, &spec.snapshot, spec.resolve);
    let cwd = at
        .as_ref()
        .map_or(spec.repo.root.clone(), |p| p.path.clone());
    shadow_up(&spec);
    let worktree = own(&spec, session, at.as_ref());
    let checkout = at.as_ref().and_then(|p| p.notice.clone());
    let branch = match &at {
        Some(p) => p.branch.clone(),
        None => crate::refresher::pipeline::current_branch(&spec.repo.git, &cwd),
    };
    let paused = Paused {
        spec,
        cwd,
        recorder,
        task,
        workstream,
        message,
        system,
        worktree,
        checkout,
        allow: Vec::new(),
        skip: Vec::new(),
        ask: EnvAsk {
            branch: branch.clone(),
            vars: Vec::new(),
        },
    };
    proceed(paused, branch)
}

fn reopen(mut spec: AgentSpec, c: Continue) -> Result<Started, Failed> {
    let cwd = continue_place(&c.cwd, &spec.repo.root)?;
    spec.send_opening = true;
    let recorder = match (&spec.store_dir, c.session) {
        (Some(dir), _) if c.fork => {
            let model = spec.model.clone().unwrap_or_default();
            let name = spec.harness.name();
            jobs::with_store(&spec.repo, |s| {
                Recorder::begin(s, dir, None, name, &model, spec.now)
            })
            .ok_or_else(|| Failed::from("the store is not open"))?
            .map(Some)
            .map_err(|e| Failed::from(format!("session row not written: {e}")))?
        }
        (Some(dir), Some(id)) => jobs::with_store(&spec.repo, |s| {
            if let Some(why) = other_profile(s, &spec, id) {
                return Err(why);
            }
            Recorder::reopen(s, dir, id).map_err(|e| format!("session row not reopened: {e}"))
        })
        .ok_or_else(|| Failed::from("the store is not open"))?
        .map(Some)
        .map_err(Failed::from)?,
        _ => None,
    };
    let recorder = recorder.map(|r| logged(&spec, r));
    if let Some(r) = &recorder {
        record_picks(r, &spec);
    }
    let branch = crate::refresher::pipeline::current_branch(&spec.repo.git, &cwd);
    let system = stored_context(&spec, recorder.as_ref());
    let paused = Paused {
        spec,
        cwd,
        recorder,
        task: None,
        workstream: None,
        message: c.text,
        system,
        worktree: None,
        checkout: None,
        allow: Vec::new(),
        skip: Vec::new(),
        ask: EnvAsk {
            branch: branch.clone(),
            vars: Vec::new(),
        },
    };
    proceed(paused, branch)
}

pub(crate) const WORKTREE_DELETED: &str = "Worktree deleted. Session is read-only.";

pub(crate) fn continue_place(cwd: &Path, root: &Path) -> Result<PathBuf, Failed> {
    match vanished(cwd, root) {
        None => Ok(cwd.to_owned()),
        Some(why) if cwd == root => Err(why.into()),
        Some(_) => Err(Failed {
            cause: Cause::WorktreeDeleted,
            ..WORKTREE_DELETED.into()
        }),
    }
}

fn stored_context(spec: &AgentSpec, recorder: Option<&Recorder>) -> Option<String> {
    let (dir, r) = (spec.store_dir.as_deref()?, recorder?);
    let cap = sessions::MAX_TRANSCRIPT;
    transcript::launch_context(dir, r.path(), cap)
        .ok()
        .flatten()
}

fn vanished(cwd: &Path, root: &Path) -> Option<String> {
    if cwd.is_dir() {
        return None;
    }
    Some(if cwd == root {
        format!("the project root {} is not a directory", cwd.display())
    } else {
        format!(
            "the worktree {} is gone from disk; the conversation cannot \
             resume from the project root",
            cwd.display()
        )
    })
}

pub(crate) fn resume(mut p: Box<Paused>, answer: Answer) -> Result<Started, Failed> {
    let branch = crate::refresher::pipeline::current_branch(&p.spec.repo.git, &p.cwd);
    if branch != p.ask.branch {
        p.allow.clear();
        p.skip.clear();
        return proceed(*p, branch);
    }
    let names: Vec<String> = p.ask.vars.iter().map(|a| a.name.clone()).collect();
    match (answer, &branch) {
        (Answer::Allow, _) => p.allow.extend(names),
        (Answer::Skip, _) => p.skip.extend(names),
        (Answer::Always, Some(b)) => {
            if let Err(why) = always(&p.spec, &names, b) {
                return Err(abandon(&p, &format!("start failed: {why}"), why));
            }
        }
        (Answer::Always, None) => {}
    }
    proceed(*p, branch)
}

pub(crate) fn abandon(p: &Paused, outcome: &str, why: String) -> Failed {
    end_start(&p.spec, p.recorder.as_ref(), p.worktree.as_ref(), outcome);
    why.into()
}

fn end_start(
    spec: &AgentSpec,
    recorder: Option<&Recorder>,
    worktree: Option<&OwnWorktree>,
    outcome: &str,
) {
    if let Some(r) = recorder {
        jobs::with_store(&spec.repo, |s| end_row(s, r, None, outcome, &spec.ties));
    }
    if let Some(w) = worktree
        && let Err(why) = retire(&spec.repo, spec.gate.as_deref(), w)
    {
        tracing::warn!("worktree of a failed start kept: {why}");
    }
}

fn variables(
    spec: &AgentSpec,
) -> Option<(
    mono_core::settings::EnvLoad,
    Option<mono_core::domain::RepoId>,
    Option<String>,
)> {
    let settings = spec.repo.settings()?;
    let (id, audit) = SessionAudit::for_project(settings, &spec.repo.root).ok()?;
    Some((audit.env.ok()?, id, audit.default_branch))
}

fn always(spec: &AgentSpec, names: &[String], branch: &str) -> Result<(), String> {
    let settings = spec.repo.settings().ok_or("the settings are not open")?;
    let (load, id, _) = variables(spec).ok_or("the session variables do not read")?;
    for name in names {
        let op = EnvOp::AllowBranch {
            name: name.clone(),
            branch: branch.to_owned(),
        };
        let scope = load.scope_of(name, id);
        let check = |v: &EnvVar| session_env::check_masked(spec.gate.as_deref(), v);
        EnvSettings::edit(settings, &scope, op, &check).map_err(mono_core::err::text)?;
    }
    Ok(())
}

fn proceed(mut p: Paused, branch: Option<String>) -> Result<Started, Failed> {
    let asks = variables(&p.spec).map_or_else(Vec::new, |(load, _, default)| {
        session_env::asks(
            &load.vars,
            branch.as_deref(),
            default.as_deref(),
            &p.allow,
            &p.skip,
        )
    });
    if !asks.is_empty() {
        p.ask = EnvAsk { branch, vars: asks };
        return Ok(Started::Asked(Box::new(p)));
    }
    let place = branch.as_deref().unwrap_or("a detached checkout");
    let skipped = p
        .skip
        .iter()
        .map(|n| format!("session variable {n} skipped: not allowed on {place}"));
    let (notes, warned): (Vec<_>, Vec<_>) = p.checkout.iter().partition(|n| n.muted);
    let notes = notes.into_iter().map(|n| n.text.clone()).collect();
    let warned = warned.into_iter().map(|n| n.text.clone());
    let notices = warned.chain(skipped).collect();
    let sent = if p.spec.send_opening {
        &p.message[..]
    } else {
        ""
    };
    let launch = (p.recorder.as_ref(), p.system.as_deref());
    match run(&p.spec, &p.cwd, (branch, &p.allow), launch, sent) {
        Ok(session) => Ok(Started::Opened(Box::new(Opened {
            session,
            recorder: p.recorder,
            task: p.task,
            workstream: p.workstream,
            opening: (!p.spec.send_opening && !p.message.is_empty()).then_some(p.message),
            worktree: p.worktree,
            notices,
            notes,
            cwd: p.cwd,
        }))),
        Err(f) if f.cause == Cause::Refused => {
            end_start(
                &p.spec,
                p.recorder.as_ref(),
                p.worktree.as_ref(),
                &format!("refused: {}", f.text),
            );
            Err(f)
        }
        Err(f) => Err(abandon(&p, &format!("start failed: {}", f.text), f.text)),
    }
}

pub(crate) fn retire(
    repo: &jobs::Session,
    gate: Option<&Gatekeeper>,
    w: &OwnWorktree,
) -> Result<checkout::Retired, String> {
    let owned = checkout::Owned {
        repo: w.repo,
        project: &w.project,
        session: w.session,
        path: &w.path,
        default_branch: &w.default_branch,
    };
    let (r, steps) = checkout::retire(&repo.git, repo, &owned);
    if let Some(g) = gate {
        checkout::audit(g, w.session, &steps);
    }
    r
}

fn own(spec: &AgentSpec, session: Option<SessionId>, at: Option<&Prepared>) -> Option<OwnWorktree> {
    let repo = spec.repo.repo_row.as_ref()?;
    Some(OwnWorktree {
        repo: repo.id,
        session: session?,
        path: at?.path.clone(),
        project: repo.path.clone(),
        default_branch: repo.default_branch.clone(),
        branch: at?.branch.clone(),
    })
}

fn mark_origin(
    store: &Store,
    spec: &AgentSpec,
    r: &Recorder,
    task: Option<&str>,
    at: Option<&Prepared>,
) {
    let Some(repo) = spec.repo.repo_row.as_ref() else {
        return;
    };
    let branch = match at {
        Some(p) => p.branch.clone().or_else(|| p.base.clone()),
        None => resolve::branch_of(&spec.snapshot.head),
    };
    let origin = sessions::Origin {
        repo: repo.id,
        branch,
        title: task.unwrap_or(&spec.title).to_owned(),
        profile: spec.profile.as_ref().map(|p| p.name.clone()),
    };
    if let Err(e) = sessions::set_origin(store.conn(), r.id(), &origin) {
        tracing::warn!("session origin not written: {e}");
    }
    let dir = profile_identity(spec);
    if let Err(e) = mono_core::store::profiles::set_session(store.conn(), r.id(), dir.as_deref()) {
        tracing::warn!("session profile not written: {e}");
    }
    if let Some(data) = spec.store_dir.as_deref() {
        let session = r.id().0.to_string();
        let place = (data, dir.as_deref());
        if let Err(e) = mono_sync::local::live(store, place, &session, std::process::id()) {
            tracing::warn!("session not handed to sync: {e}");
        }
    }
}

fn run(
    spec: &AgentSpec,
    cwd: &Path,
    (branch, allow): (Option<String>, &[String]),
    (recorder, system): (Option<&Recorder>, Option<&str>),
    message: &str,
) -> Result<Session, Failed> {
    let config_name = recorder.map_or_else(|| "unrecorded".to_owned(), |r| r.id().0.to_string());
    let row = recorder.map(|r| r.id().0.to_string());
    let body = crate::views::infra::harness::config(spec, row.as_deref());
    let mcp_config = match &spec.store_dir {
        Some(dir) => write_config(dir, &config_name, &body)
            .map_err(|e| format!("cannot write the MCP config: {:?}", e.kind()))?,
        None => PathBuf::new(),
    };
    let mut session = spec
        .harness
        .spawn(SpawnSpec {
            resume: spec.resume.as_ref().map(|c| c.conversation.clone()),
            fork: spec.resume.as_ref().is_some_and(|c| c.fork),
            throwaway: false,
            mode: spec.mode.clone(),
            effort: spec.effort.clone(),
            cwd,
            project: &spec.repo.root,
            model: spec.model.clone(),
            profile: spec.profile.clone(),
            mcp_config,
            path_env: &spec.path_env,
            recorder: recorder.cloned(),
            branch,
            allow: allow.to_vec(),
            system: system.map(str::to_owned),
            plugins: skill_plugin(spec),
        })
        .map_err(|e| match e {
            SpawnError::Refused(why) => Failed {
                text: why,
                current_helps: false,
                cause: Cause::Refused,
            },
            e => Failed::from(mono_core::err::text(e)),
        })?;
    if !message.is_empty() {
        session
            .send_images(message, &spec.images)
            .map_err(|e| format!("cannot send the opening message: {:?}", e.kind()))?;
    }
    Ok(session)
}

pub(crate) fn outcome_line(outcome: &str) -> String {
    format!(
        r#"{{"type":"monochrome","outcome":{}}}"#,
        json_string(outcome)
    )
}

fn sync_ended(store: &Store, id: SessionId) {
    let Some(data) = store.conn().path().map(Path::new).and_then(Path::parent) else {
        return;
    };
    let profile = mono_core::store::profiles::of_session(store.conn(), id)
        .ok()
        .flatten();
    if let Err(e) = mono_sync::local::ended(store, (data, profile.as_deref()), &id.0.to_string()) {
        tracing::warn!("session end not handed to sync: {e}");
    }
}

pub(crate) fn end_row(
    store: &Store,
    recorder: &Recorder,
    model: Option<&str>,
    outcome: &str,
    ties: &Ties,
) -> Result<bool, String> {
    if let Err(e) = recorder.append(&outcome_line(outcome)) {
        tracing::warn!("session outcome not recorded: {e}");
    }
    crate::views::infra::harness::forget(recorder.path());
    let now = time::OffsetDateTime::now_utc();
    let ended = recorder.finish(store, model, now);
    sync_ended(store, recorder.id());
    ties.ended(recorder.id());
    ended.map_err(mono_core::err::text)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Cmd {
    Send(String, Vec<Attachment>),
    Control(Change),
    Answer(String, Permission),
    Interrupt,
    Kill,
}

#[derive(Debug)]
pub(crate) struct AgentLink {
    tx: mpsc::UnboundedSender<Cmd>,
}

impl AgentLink {
    pub(crate) fn new() -> (Self, mpsc::UnboundedReceiver<Cmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub(crate) fn send(&self, text: String, images: Vec<Attachment>) {
        let _ = self.tx.send(Cmd::Send(text, images));
    }

    pub(crate) fn control(&self, change: Change) {
        let _ = self.tx.send(Cmd::Control(change));
    }

    pub(crate) fn answer(&self, request_id: String, answer: Permission) {
        let _ = self.tx.send(Cmd::Answer(request_id, answer));
    }

    pub(crate) fn interrupt(&self) {
        let _ = self.tx.send(Cmd::Interrupt);
    }

    pub(crate) fn kill(&self) {
        let _ = self.tx.send(Cmd::Kill);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Out {
    Event(SessionEvent),
    Sent(Result<(), String>),
    Asked(Result<(), String>),
    Answered(Result<(), String>),
    Interrupted(Result<(), String>),
    Ended,
}

struct Drive {
    session: Option<Session>,
    rx: mpsc::UnboundedReceiver<Cmd>,
    pool: Pool,
    seq: u64,
}

enum Got {
    Event(Option<SessionEvent>),
    Cmd(Option<Cmd>),
}

pub(crate) fn drive(
    session: Session,
    rx: mpsc::UnboundedReceiver<Cmd>,
    pool: Pool,
) -> impl Stream<Item = (u64, Instant, Out)> + Send + 'static {
    let start = Drive {
        session: Some(session),
        rx,
        pool,
        seq: 0,
    };
    stream::unfold(start, |mut d| async move {
        let mut session = d.session.take()?;
        let got = tokio::select! {
            biased;
            c = d.rx.recv() => Got::Cmd(c),
            e = session.events().recv() => Got::Event(e),
        };
        let out = match got {
            Got::Event(Some(e)) => Out::Event(e),
            Got::Event(None) => Out::Ended,
            Got::Cmd(Some(Cmd::Send(text, images))) => {
                let job = d.pool.run(move || {
                    let r = session
                        .send_images(&text, &images)
                        .map_err(|e| format!("{:?}", e.kind()));
                    (session, r)
                });
                let Some((back, r)) = job.await else {
                    d.seq += 1;
                    return Some(((d.seq, Instant::now(), Out::Ended), d));
                };
                session = back;
                Out::Sent(r)
            }
            Got::Cmd(Some(Cmd::Control(change))) => {
                let job = d.pool.run(move || {
                    let r = session
                        .control(&change)
                        .map_err(|e| format!("{:?}", e.kind()));
                    (session, r)
                });
                let Some((back, r)) = job.await else {
                    d.seq += 1;
                    return Some(((d.seq, Instant::now(), Out::Ended), d));
                };
                session = back;
                Out::Asked(r)
            }
            Got::Cmd(Some(Cmd::Answer(request_id, answer))) => {
                let job = d.pool.run(move || {
                    let r = session
                        .answer_permission(&request_id, &answer)
                        .map_err(|e| format!("{:?}", e.kind()));
                    (session, r)
                });
                let Some((back, r)) = job.await else {
                    d.seq += 1;
                    return Some(((d.seq, Instant::now(), Out::Ended), d));
                };
                session = back;
                Out::Answered(r)
            }
            Got::Cmd(Some(Cmd::Interrupt)) => {
                let job = d.pool.run(move || {
                    let r = session.interrupt().map_err(|e| format!("{:?}", e.kind()));
                    (session, r)
                });
                let Some((back, r)) = job.await else {
                    d.seq += 1;
                    return Some(((d.seq, Instant::now(), Out::Ended), d));
                };
                session = back;
                Out::Interrupted(r)
            }
            Got::Cmd(Some(Cmd::Kill) | None) => {
                session.kill();
                Out::Ended
            }
        };
        if out != Out::Ended {
            d.session = Some(session);
        }
        d.seq += 1;
        Some(((d.seq, Instant::now(), out), d))
    })
}

#[cfg(test)]
mod tests;
