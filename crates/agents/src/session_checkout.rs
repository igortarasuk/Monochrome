use std::fmt;
use std::path::{Path, PathBuf};

use mono_core::domain::{Repo, RepoId, SessionId, Stage, Task, TaskId, Workstream, WorkstreamId};
use mono_core::settings::State;
use mono_core::store::{Store, sessions, workstreams};
use mono_git::base::{Memo, Notice};
use mono_git::run::Git;
use mono_git::service::workstreams as workstreams_git;
use mono_git::state::HeadState;
use mono_git::worktree::{self, Branch, Worktree, WorktreeError};
use mono_git::{ops, read, sync};

use crate::policy::{Gatekeeper, Ran};

pub fn slot(project: &Path, session: SessionId) -> PathBuf {
    let hex = session.0.simple().to_string();
    let tail = &hex[hex.len() - 8..];
    project.join(worktree::DIR).join(tail)
}

pub(crate) const SESSION_BRANCH: &str = "mc/";

pub(crate) fn session_branch(session: SessionId) -> String {
    format!("{SESSION_BRANCH}{}", short(session))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskBranch {
    pub task: TaskId,
    pub branch: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Facts<'a> {
    pub project: &'a Path,
    pub session: SessionId,
    pub head: &'a HeadState,
    pub default_branch: &'a str,
    pub task: Option<&'a TaskBranch>,
    pub listed: &'a [Worktree],
    pub stored: &'a [sessions::OpenWorktree],
    pub live: &'a [SessionId],
    pub claimed: &'a [PathBuf],
    pub symlinked: bool,
    pub slot_taken: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    Reuse {
        session: SessionId,
        path: PathBuf,
        branch: Option<String>,
    },
    NewTaskBranch {
        path: PathBuf,
    },
    Existing {
        path: PathBuf,
        branch: String,
    },
    SessionBranch {
        path: PathBuf,
        name: String,
        at: String,
        base: Option<String>,
    },
    Detached {
        path: PathBuf,
        at: String,
        base: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Symlinked(PathBuf),
    InTheWay(PathBuf),
    Busy {
        session: SessionId,
        path: PathBuf,
    },
    CheckedOut {
        branch: String,
        at: PathBuf,
        main: bool,
    },
    Failed(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Symlinked(p) => write!(
                f,
                "{} is a symbolic link; no worktree is made through it",
                p.display()
            ),
            Refusal::InTheWay(p) => {
                write!(f, "{} exists and is not a worktree git knows", p.display())
            }
            Refusal::Busy { session, .. } => write!(
                f,
                "session {} still runs in this worktree; \
                 stop it or start in the current checkout",
                short(*session)
            ),
            Refusal::CheckedOut { branch, main, .. } if *main => write!(
                f,
                "branch {branch} is checked out in the main checkout; \
                 switch it there or start in the current checkout"
            ),
            Refusal::CheckedOut { branch, at, .. } => {
                write!(f, "branch {branch} is checked out at {}", at.display())
            }
            Refusal::Failed(why) => f.write_str(why),
        }
    }
}

impl Refusal {
    pub fn offers_current(&self) -> bool {
        matches!(
            self,
            Refusal::Busy { .. } | Refusal::CheckedOut { .. } | Refusal::InTheWay(_)
        )
    }
}

fn short(id: SessionId) -> String {
    let hex = id.0.simple().to_string();
    hex[hex.len() - 8..].to_owned()
}

fn in_dir(project: &Path, path: &Path) -> bool {
    path.parent() == Some(project.join(worktree::DIR).as_path())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub plan: Result<Plan, Refusal>,
    pub vanished: Vec<SessionId>,
}

fn live<'a>(listed: &'a [Worktree], path: &Path) -> Option<&'a Worktree> {
    listed
        .iter()
        .find(|w| w.path == path && w.prunable.is_none())
}

pub fn plan(f: &Facts<'_>) -> Planned {
    let vanished: Vec<SessionId> = f
        .stored
        .iter()
        .filter(|s| live(f.listed, &s.path).is_none())
        .map(|s| s.session)
        .collect();
    let plan = if f.symlinked {
        Err(Refusal::Symlinked(f.project.join(worktree::DIR)))
    } else {
        reuse(f, &vanished).unwrap_or_else(|| fresh(f))
    };
    Planned { plan, vanished }
}

fn reuse(f: &Facts<'_>, vanished: &[SessionId]) -> Option<Result<Plan, Refusal>> {
    let t = f.task?;
    f.stored
        .iter()
        .filter(|s| s.task == Some(t.task) && !vanished.contains(&s.session))
        .filter(|s| in_dir(f.project, &s.path))
        .find_map(|s| {
            let w = live(f.listed, &s.path)?;
            if f.live.contains(&s.session) || f.claimed.contains(&s.path) {
                return Some(Err(Refusal::Busy {
                    session: s.session,
                    path: s.path.clone(),
                }));
            }
            Some(Ok(Plan::Reuse {
                session: s.session,
                path: s.path.clone(),
                branch: w.branch.clone(),
            }))
        })
}

fn fresh(f: &Facts<'_>) -> Result<Plan, Refusal> {
    let path = slot(f.project, f.session);
    if f.slot_taken && live(f.listed, &path).is_none() {
        return Err(Refusal::InTheWay(path));
    }
    let main_head = f
        .listed
        .iter()
        .find(|w| w.path == f.project)
        .and_then(|w| w.head.clone());
    let Some(task) = f.task else {
        let base = match f.head {
            HeadState::OnBranch { name } => Some(name.clone()),
            _ => None,
        };
        let at = main_head.unwrap_or_else(|| "HEAD".to_owned());
        let name = session_branch(f.session);
        return Ok(Plan::SessionBranch {
            path,
            name,
            at,
            base,
        });
    };
    let Some(branch) = task.branch.clone() else {
        return Ok(Plan::NewTaskBranch { path });
    };
    if branch == f.default_branch {
        let at = branch.clone();
        return Ok(Plan::Detached {
            path,
            at,
            base: Some(branch),
        });
    }
    let mut using = f.listed.iter().filter(|w| w.prunable.is_none());
    match using.find(|w| w.branch.as_deref() == Some(&branch)) {
        Some(w) => Err(Refusal::CheckedOut {
            branch,
            at: w.path.clone(),
            main: w.path == f.project,
        }),
        None => Ok(Plan::Existing { path, branch }),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub exit: Option<i32>,
    pub outcome: String,
}

impl Step {
    fn new(argv: &[&str], cwd: &Path, ok: bool, outcome: impl Into<String>) -> Self {
        Self {
            argv: argv.iter().map(|s| (*s).to_owned()).collect(),
            cwd: cwd.to_owned(),
            exit: ok.then_some(0),
            outcome: outcome.into(),
        }
    }
}

pub fn audit(gate: &Gatekeeper, session: SessionId, steps: &[Step]) {
    for s in steps {
        gate.record_command(&Ran {
            session: Some(session.0.to_string()),
            argv: s.argv.clone(),
            cwd: Some(s.cwd.display().to_string()),
            exit_code: s.exit,
            stderr: mono_core::redact::redact_text(&s.outcome),
            ..Ran::default()
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub repo: &'a Repo,
    pub session: SessionId,
    pub head: &'a HeadState,
    pub task: Option<&'a Task>,
    pub workstream: Option<&'a Workstream>,
    pub live: &'a [SessionId],
    pub main_busy: Option<&'a str>,
    pub now: time::OffsetDateTime,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub base: Option<String>,
    pub reused: Option<SessionId>,
    pub workstream: Option<Workstream>,
    pub notice: Option<Notice>,
}

pub trait Access {
    fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> Option<T>;
    fn claim(&self, path: &Path) -> bool;
    fn release(&self, path: &Path);
    fn claims(&self) -> Vec<PathBuf>;
}

#[derive(Debug, Default)]
pub struct Claims(std::sync::Mutex<Vec<PathBuf>>);

impl Claims {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<PathBuf>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn claim(&self, path: &Path) -> bool {
        let mut all = self.lock();
        let free = !all.iter().any(|p| p == path);
        if free {
            all.push(path.to_owned());
        }
        free
    }

    pub fn release(&self, path: &Path) {
        self.lock().retain(|p| p != path);
    }

    pub fn all(&self) -> Vec<PathBuf> {
        self.lock().clone()
    }
}

const CHANGED: &str =
    "the worktree is gone; the session's row changed meanwhile and was left as it was";

const NOT_REUSED: &str =
    "worktree not reused: its session's row changed meanwhile or it is being removed";

const NO_STORE: &str = "the store is not open";

struct Read {
    stored: Vec<sessions::OpenWorktree>,
    memo: Memo,
    new_branch: Option<Result<String, String>>,
}

fn read_start(store: &Store, req: &Request<'_>) -> Result<Read, Refusal> {
    let stored = sessions::open_worktrees(store.conn(), req.repo.id).map_err(failed)?;
    let new_branch = req.task.map(|t| {
        workstreams_git::check_new_task_branch(store, t, req.repo).map_err(mono_core::err::text)
    });
    let memo = load_memo(store, req.repo.id);
    Ok(Read {
        stored,
        memo,
        new_branch,
    })
}

fn load_memo(store: &Store, repo: RepoId) -> Memo {
    let scope = mono_core::settings::Scope::Repo(repo).text();
    State::BaseRefreshMemo
        .read(store.conn(), &scope)
        .ok()
        .flatten()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_memo(store: &Store, repo: RepoId, memo: &Memo) {
    let scope = mono_core::settings::Scope::Repo(repo).text();
    let saved = serde_json::to_string(memo)
        .map_err(mono_core::err::text)
        .and_then(|json| {
            State::BaseRefreshMemo
                .write(store.conn(), &scope, &json)
                .map_err(mono_core::err::text)
        });
    if let Err(e) = saved {
        tracing::warn!(error = %e, "base refresh memo not stored");
    }
}

struct Pending {
    prepared: Prepared,
    oid: Option<String>,
}

struct Undo {
    name: String,
    oid: String,
    path: PathBuf,
    row: mono_core::store::Error,
}

pub fn prepare<A: Access>(
    git: &Git,
    store: &A,
    req: &Request<'_>,
) -> (Result<Prepared, Refusal>, Vec<Step>) {
    let mut steps = Vec::new();
    let r = start(git, store, req, &mut steps);
    if let Err(why) = &r {
        let cwd = &req.repo.path;
        steps.push(Step::new(
            &["worktree", "add"],
            cwd,
            false,
            format!("refused: {why}"),
        ));
    }
    (r, steps)
}

fn start<A: Access>(
    git: &Git,
    store: &A,
    req: &Request<'_>,
    steps: &mut Vec<Step>,
) -> Result<Prepared, Refusal> {
    let read = store
        .with(|s| read_start(s, req))
        .ok_or_else(|| failed(NO_STORE))??;
    let mut vanished = Vec::new();
    let claimed = store.claims();
    let mut memo = read.memo.clone();
    let made = prepare_in(
        git,
        req,
        (&read, &claimed),
        (&mut vanished, &mut memo),
        steps,
    );
    if memo != read.memo {
        let _ = store.with(|s| save_memo(s, req.repo.id, &memo));
    }
    let settle = |s: &Store| settle_start(s, req, (&read, &store.claims()), &vanished, made);
    let (r, undo) = store.with(settle).ok_or_else(|| failed(NO_STORE))?;
    match undo {
        Some(u) => {
            let at = (u.path.as_path(), u.name.as_str(), u.oid.as_str());
            Err(failed(workstreams_git::refuse_task_row(
                git, req.repo, at, u.row,
            )))
        }
        None => r,
    }
}

fn failed(e: impl fmt::Display) -> Refusal {
    Refusal::Failed(format!("worktree not made: {e}"))
}

fn prepare_in(
    git: &Git,
    req: &Request<'_>,
    (read, claimed): (&Read, &[PathBuf]),
    (vanished, memo): (&mut Vec<sessions::OpenWorktree>, &mut Memo),
    steps: &mut Vec<Step>,
) -> Result<Pending, Refusal> {
    let project = req.repo.path.canonicalize().map_err(failed)?;
    let dir = project.join(worktree::DIR);
    let symlinked = std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink());
    let at = slot(&project, req.session);
    let listed = worktree::list(git, &project).map_err(failed)?;
    let task = req.task.map(|t| TaskBranch {
        task: t.id,
        branch: req.workstream.map(|w| w.branch.clone()),
    });
    let planned = plan(&Facts {
        project: &project,
        session: req.session,
        head: req.head,
        default_branch: &req.repo.default_branch,
        task: task.as_ref(),
        listed: &listed,
        stored: &read.stored,
        live: req.live,
        claimed,
        symlinked,
        slot_taken: std::fs::symlink_metadata(&at).is_ok(),
    });
    vanished.extend(
        (read.stored.iter())
            .filter(|s| planned.vanished.contains(&s.session))
            .cloned(),
    );
    forget(git, &project, vanished, &listed, steps);
    let plan = planned.plan?;
    if !matches!(plan, Plan::Reuse { .. }) {
        std::fs::create_dir_all(&dir).map_err(failed)?;
    }
    crate::skills::ensure_excluded(git, &project, worktree::EXCLUDE_LINE)
        .map_err(|e| failed(format!("cannot hide the worktrees dir from git: {e}")))?;
    if let Plan::Reuse {
        session,
        path,
        branch,
    } = plan
    {
        steps.push(Step::new(&["worktree", "list"], &path, true, "reused"));
        let prepared = Prepared {
            path,
            branch,
            base: None,
            reused: Some(session),
            workstream: None,
            notice: None,
        };
        return Ok(Pending {
            prepared,
            oid: None,
        });
    }
    let at = (project.as_path(), listed.as_slice());
    let (from, notice) = refresh_base(git, at, (req, memo), &plan, steps);
    let mut made = create(git, req, read, (plan, from), steps)?;
    made.prepared.notice = notice;
    Ok(made)
}

fn refresh_base(
    git: &Git,
    (project, listed): (&Path, &[Worktree]),
    (req, memo): (&Request<'_>, &mut Memo),
    plan: &Plan,
    steps: &mut Vec<Step>,
) -> (Option<String>, Option<Notice>) {
    let base = &req.repo.default_branch;
    let wanted = match plan {
        Plan::NewTaskBranch { .. } => true,
        Plan::Detached { base: Some(b), .. } | Plan::SessionBranch { base: Some(b), .. } => {
            b == base
        }
        _ => false,
    };
    if !wanted {
        return (None, None);
    }
    let busy = req.main_busy;
    let r = mono_git::base::refresh_with(git, project, base, listed, busy, memo, req.now);
    steps.extend(r.steps.into_iter().map(|s| Step {
        argv: s.argv,
        cwd: s.cwd,
        exit: s.ok.then_some(0),
        outcome: s.outcome,
    }));
    (Some(r.from), r.notice)
}

fn settle_start(
    store: &Store,
    req: &Request<'_>,
    (read, claimed): (&Read, &[PathBuf]),
    vanished: &[sessions::OpenWorktree],
    made: Result<Pending, Refusal>,
) -> (Result<Prepared, Refusal>, Option<Undo>) {
    let open = sessions::open_worktrees(store.conn(), req.repo.id).unwrap_or_default();
    for row in vanished.iter().filter(|r| holds(&open, r)) {
        mark_removed(store, row.session);
    }
    let p = match made {
        Ok(p) => p,
        Err(e) => return (Err(e), None),
    };
    if let Some(old) = p.prepared.reused {
        let path = &p.prepared.path;
        if claimed.contains(path) {
            let busy = Refusal::Busy {
                session: old,
                path: path.clone(),
            };
            return (Err(busy), None);
        }
        let row = read.stored.iter().find(|w| w.session == old);
        if !row.is_some_and(|w| holds(&open, w)) {
            return (Err(Refusal::Failed(NOT_REUSED.to_owned())), None);
        }
    }
    if let (Some(w), Some(oid)) = (&p.prepared.workstream, &p.oid)
        && let Err(row) = workstreams::insert(store.conn(), w)
    {
        let undo = Undo {
            name: w.branch.clone(),
            oid: oid.clone(),
            path: p.prepared.path.clone(),
            row,
        };
        return (Err(failed("workstream row refused")), Some(undo));
    }
    if let Some(w) = &p.prepared.workstream {
        link(store, req.session, w);
    }
    record(store, req.session, &p.prepared);
    (Ok(p.prepared), None)
}

fn holds(open: &[sessions::OpenWorktree], row: &sessions::OpenWorktree) -> bool {
    open.iter()
        .any(|w| w.session == row.session && w.path == row.path)
}

fn record(store: &Store, session: SessionId, p: &Prepared) {
    let conn = store.conn();
    let set = sessions::set_worktree(conn, session, &p.path, p.branch.as_deref());
    if let Err(e) = set {
        tracing::warn!("session worktree not recorded: {e}");
    }
    if let Some(old) = p.reused {
        mark_removed(store, old);
    }
}

fn forget(
    git: &Git,
    project: &Path,
    gone: &[sessions::OpenWorktree],
    listed: &[Worktree],
    steps: &mut Vec<Step>,
) {
    for row in gone {
        let known = listed.iter().any(|w| w.path == row.path);
        if !known || !in_dir(project, &row.path) {
            continue;
        }
        let r = worktree::remove(git, project, &row.path, true);
        let outcome = r.as_ref().map_or_else(
            |e| format!("vanished, not forgotten: {e}"),
            |()| "vanished, forgotten".into(),
        );
        let argv = ["worktree", "remove", "--force"];
        steps.push(Step::new(&argv, &row.path, r.is_ok(), outcome));
    }
}

fn create(
    git: &Git,
    req: &Request<'_>,
    read: &Read,
    (plan, from): (Plan, Option<String>),
    steps: &mut Vec<Step>,
) -> Result<Pending, Refusal> {
    let project = &req.repo.path;
    let (path, what, base) = match plan {
        Plan::NewTaskBranch { path } => {
            let from = from.unwrap_or_else(|| req.repo.default_branch.clone());
            return new_branch(git, req, read, (path, &from), steps);
        }
        Plan::Existing { path, branch } => (path, Branch::Existing(branch), None),
        Plan::Detached { path, at, base } => (path, Branch::Detached(from.unwrap_or(at)), base),
        Plan::SessionBranch {
            path,
            name,
            at,
            base,
        } => {
            let from = from.unwrap_or(at);
            (path, Branch::New { name, from }, base)
        }
        Plan::Reuse { .. } => return Err(failed("a reuse is not created")),
    };
    let what = name_free(git, project, what, &path, steps);
    let r = add_step(git, project, &path, &what, steps);
    r.map_err(|e| match e {
        WorktreeError::CheckedOut { branch, at } => {
            let main = at == *project || project.canonicalize().is_ok_and(|p| p == at);
            Refusal::CheckedOut { branch, at, main }
        }
        other => failed(other),
    })?;
    let branch = match what {
        Branch::Existing(b) | Branch::New { name: b, .. } => Some(b),
        Branch::Detached(_) => None,
    };
    let prepared = Prepared {
        path,
        branch,
        base,
        reused: None,
        workstream: None,
        notice: None,
    };
    Ok(Pending {
        prepared,
        oid: None,
    })
}

fn name_free(
    git: &Git,
    project: &Path,
    what: Branch,
    path: &Path,
    steps: &mut Vec<Step>,
) -> Branch {
    let Branch::New { name, from } = what else {
        return what;
    };
    let prefix = SESSION_BRANCH.trim_end_matches('/');
    let taken = [name.as_str(), prefix]
        .iter()
        .any(|b| sync::branch_tip(git, project, b).is_some());
    if !taken {
        return Branch::New { name, from };
    }
    let note = format!("{name} is taken or blocked by a branch {prefix}; detached");
    steps.push(Step::new(
        &["rev-parse", "--verify", &name],
        path,
        false,
        note,
    ));
    Branch::Detached(from)
}

fn add_step(
    git: &Git,
    project: &Path,
    path: &Path,
    what: &Branch,
    steps: &mut Vec<Step>,
) -> Result<(), WorktreeError> {
    let r = worktree::add(git, project, path, what);
    let (argv, outcome) = match what {
        Branch::Existing(b) => (vec!["worktree", "add", b.as_str()], "added on the branch"),
        Branch::Detached(at) => (
            vec!["worktree", "add", "--detach", at.as_str()],
            "added detached",
        ),
        Branch::New { name, from } => (
            vec!["worktree", "add", "--no-track", "-b", name.as_str(), from],
            "added on a session branch",
        ),
    };
    let outcome = r
        .as_ref()
        .map_or_else(|e| format!("failed: {e}"), |()| outcome.to_owned());
    steps.push(Step::new(&argv, path, r.is_ok(), outcome));
    r
}

fn new_branch(
    git: &Git,
    req: &Request<'_>,
    read: &Read,
    (path, from): (PathBuf, &str),
    steps: &mut Vec<Step>,
) -> Result<Pending, Refusal> {
    let repo = req.repo;
    let task = req.task.ok_or_else(|| failed("no task"))?;
    let name = match &read.new_branch {
        Some(Ok(name)) => name.clone(),
        Some(Err(why)) => return Err(failed(why)),
        None => return Err(failed("no task")),
    };
    let r = workstreams_git::make_task_branch(git, task, repo, &path, from);
    let outcome = r
        .as_ref()
        .map_or_else(|e| format!("failed: {e}"), |_| "added".into());
    let argv = ["worktree", "add", "--no-track", "-b", name.as_str(), from];
    steps.push(Step::new(&argv, &path, r.is_ok(), outcome));
    let oid = r.map_err(failed)?;
    let w = Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: repo.id,
        branch: name.clone(),
        merge_request: None,
        stage: Stage::Doing,
    };
    let prepared = Prepared {
        path,
        branch: Some(name),
        base: None,
        reused: None,
        workstream: Some(w),
        notice: None,
    };
    Ok(Pending {
        prepared,
        oid: Some(oid),
    })
}

fn link(store: &Store, id: SessionId, w: &Workstream) {
    let row = sessions::get(store.conn(), id);
    let Ok(Some(mut s)) = row else {
        return;
    };
    s.workstream = Some(w.id);
    if let Err(e) = sessions::update(store.conn(), &s) {
        tracing::warn!("session not linked to its new workstream: {e}");
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    Dirty(usize),
    Unmerged { branch: String, into: String },
    Unreachable,
    Locked(String),
    NotOurs,
    Gone,
}

impl Kept {
    pub fn loses_work(&self) -> bool {
        matches!(self, Kept::Dirty(_) | Kept::Unreachable)
    }
}

impl fmt::Display for Kept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Kept::Dirty(1) => f.write_str("1 file changed"),
            Kept::Dirty(n) => write!(f, "{n} files changed"),
            Kept::Unmerged { branch, into } => write!(f, "{branch} is not merged into {into}"),
            Kept::Unreachable => f.write_str("its commits are on no branch"),
            Kept::Locked(why) if why.is_empty() => f.write_str("locked"),
            Kept::Locked(why) => write!(f, "locked: {why}"),
            Kept::NotOurs => f.write_str("not a session worktree"),
            Kept::Gone => f.write_str("no longer listed by git"),
        }
    }
}

fn ours(project: &Path, path: &Path) -> bool {
    let dir = project.join(worktree::DIR);
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) {
        return false;
    }
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let (dir, at) = (real(&dir), real(path));
    at.parent() == Some(dir.as_path())
}

pub fn inspect(
    git: &Git,
    project: &Path,
    path: &Path,
    default_branch: &str,
    synced: Option<&str>,
) -> Result<Option<Kept>, WorktreeError> {
    if !ours(project, path) {
        return Ok(Some(Kept::NotOurs));
    }
    let listed = worktree::list(git, project)?;
    let Some(w) = live(&listed, path) else {
        return Ok(Some(Kept::Gone));
    };
    if let Some(why) = &w.locked {
        return Ok(Some(Kept::Locked(why.clone())));
    }
    let n = worktree::changes(git, path)?;
    if n > 0 {
        return Ok(Some(Kept::Dirty(n)));
    }
    if synced.is_some() && w.head.as_deref() == synced {
        return Ok(None);
    }
    if let Some(b) = &w.branch {
        let merged = worktree::merged(git, project, b, default_branch)?;
        return Ok((!merged).then(|| Kept::Unmerged {
            branch: b.clone(),
            into: default_branch.to_owned(),
        }));
    }
    let head = w.head.clone().unwrap_or_default();
    Ok((!worktree::on_a_branch(git, project, &head)?).then_some(Kept::Unreachable))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Retired {
    Removed,
    Kept(Kept),
}

#[derive(Clone, Copy, Debug)]
pub struct Owned<'a> {
    pub repo: RepoId,
    pub project: &'a Path,
    pub session: SessionId,
    pub path: &'a Path,
    pub default_branch: &'a str,
}

fn take<A: Access>(store: &A, o: &Owned<'_>) -> Result<Option<sessions::OpenWorktree>, String> {
    let read = |s: &Store| {
        let all = sessions::open_worktrees(s.conn(), o.repo).ok()?;
        let row = all
            .into_iter()
            .find(|w| w.session == o.session && w.path == o.path)?;
        Some(if store.claim(o.path) {
            Ok(row)
        } else {
            Err("the worktree is being removed already".to_owned())
        })
    };
    store
        .with(read)
        .ok_or_else(|| NO_STORE.to_owned())?
        .transpose()
}

pub fn retire<A: Access>(
    git: &Git,
    store: &A,
    o: &Owned<'_>,
) -> (Result<Retired, String>, Vec<Step>) {
    let mut steps = Vec::new();
    let row = match take(store, o) {
        Ok(Some(row)) => row,
        Ok(None) => return (Ok(Retired::Kept(Kept::NotOurs)), steps),
        Err(e) => return (Err(e), steps),
    };
    let r = match inspect(
        git,
        o.project,
        o.path,
        o.default_branch,
        row.synced_tip.as_deref(),
    ) {
        Ok(Some(k)) => {
            let note = format!("kept: {k}");
            steps.push(Step::new(&["worktree", "remove"], o.path, false, note));
            match k {
                Kept::Gone => settle(store, o, &row).map(|()| Retired::Kept(k)),
                k => Ok(Retired::Kept(k)),
            }
        }
        Ok(None) => remove(git, store, (o, &row), false, &mut steps).map(|()| Retired::Removed),
        Err(e) => Err(format!("cannot inspect the worktree: {e}")),
    };
    store.release(o.path);
    (r, steps)
}

pub fn drop_worktree<A: Access>(
    git: &Git,
    store: &A,
    o: &Owned<'_>,
    confirmed: Option<&Kept>,
) -> (Result<Retired, String>, Vec<Step>) {
    let mut steps = Vec::new();
    let row = match take(store, o) {
        Ok(Some(row)) => row,
        Ok(None) => return (Ok(Retired::Kept(Kept::NotOurs)), steps),
        Err(e) => return (Err(e), steps),
    };
    let at = (o, &row);
    let r = match inspect(
        git,
        o.project,
        o.path,
        o.default_branch,
        row.synced_tip.as_deref(),
    ) {
        Ok(None | Some(Kept::Unmerged { .. })) => {
            remove(git, store, at, false, &mut steps).map(|()| Retired::Removed)
        }
        Ok(Some(k)) if k.loses_work() && confirmed == Some(&k) => {
            remove(git, store, at, true, &mut steps).map(|()| Retired::Removed)
        }
        Ok(Some(Kept::Gone)) => {
            let note = "dropped: no longer listed";
            steps.push(Step::new(&["worktree", "remove"], o.path, true, note));
            settle(store, o, &row).map(|()| Retired::Removed)
        }
        Ok(Some(k)) => {
            let note = format!("refused: {k}");
            steps.push(Step::new(&["worktree", "remove"], o.path, false, note));
            Ok(Retired::Kept(k))
        }
        Err(e) => Err(format!("cannot inspect the worktree: {e}")),
    };
    store.release(o.path);
    (r, steps)
}

pub struct Solo<'a> {
    pub store: &'a Store,
    pub claims: Claims,
}

impl Access for Solo<'_> {
    fn with<T>(&self, f: impl FnOnce(&Store) -> T) -> Option<T> {
        Some(f(self.store))
    }

    fn claim(&self, path: &Path) -> bool {
        self.claims.claim(path)
    }

    fn release(&self, path: &Path) {
        self.claims.release(path);
    }

    fn claims(&self) -> Vec<PathBuf> {
        self.claims.all()
    }
}

pub fn purge_repo<A: Access>(
    git: &Git,
    store: &A,
    repo: &Repo,
    store_dir: &Path,
) -> Result<usize, String> {
    let text = mono_core::err::text;
    let read = |s: &Store| -> mono_core::store::Result<_> {
        let ids = sessions::ids_of_repo(s.conn(), repo.id)?;
        Ok((ids, sessions::open_worktrees(s.conn(), repo.id)?))
    };
    let (ids, open) = store.with(read).ok_or(NO_STORE)?.map_err(text)?;
    let synced = |w: &sessions::OpenWorktree| w.synced_tip.clone();
    let lost: Vec<String> = open
        .iter()
        .filter_map(|w| {
            let seen = inspect(
                git,
                &repo.path,
                &w.path,
                &repo.default_branch,
                synced(w).as_deref(),
            );
            let k = seen.ok().flatten().filter(Kept::loses_work)?;
            Some(format!("{} ({k})", w.path.display()))
        })
        .collect();
    if !lost.is_empty() {
        return Err(format!("{PURGE_REFUSED}: {}", lost.join(", ")));
    }
    for w in &open {
        let o = Owned {
            repo: repo.id,
            project: &repo.path,
            session: w.session,
            path: &w.path,
            default_branch: &repo.default_branch,
        };
        match drop_worktree(git, store, &o, None).0? {
            Retired::Removed | Retired::Kept(Kept::NotOurs) => {}
            Retired::Kept(k) => return Err(format!("{} kept: {k}", w.path.display())),
        }
    }
    let mut gone = 0;
    for id in ids {
        let forget = |s: &Store| sessions::forget(s.conn(), store_dir, id);
        gone += usize::from(store.with(forget).ok_or(NO_STORE)?.map_err(text)?);
    }
    Ok(gone)
}

pub const PURGE_REFUSED: &str = "not deleted: these worktrees hold uncommitted work";

fn mark_removed(store: &Store, session: SessionId) {
    let now = time::OffsetDateTime::now_utc();
    if let Err(e) = sessions::worktree_removed(store.conn(), session, now) {
        tracing::warn!("worktree row not marked removed: {e}");
    }
}

fn settle<A: Access>(store: &A, o: &Owned<'_>, row: &sessions::OpenWorktree) -> Result<(), String> {
    let write = |s: &Store| {
        let open = sessions::open_worktrees(s.conn(), o.repo).unwrap_or_default();
        if !holds(&open, row) {
            return Err(CHANGED.to_owned());
        }
        mark_removed(s, o.session);
        Ok(())
    };
    store
        .with(write)
        .unwrap_or_else(|| Err(NO_STORE.to_owned()))
}

fn remove<A: Access>(
    git: &Git,
    store: &A,
    (o, row): (&Owned<'_>, &sessions::OpenWorktree),
    force: bool,
    steps: &mut Vec<Step>,
) -> Result<(), String> {
    let r = worktree::remove(git, o.project, o.path, force);
    let argv: &[&str] = if force {
        &["worktree", "remove", "--force"]
    } else {
        &["worktree", "remove"]
    };
    let outcome = r
        .as_ref()
        .map_or_else(|e| format!("failed: {e}"), |()| "removed".into());
    steps.push(Step::new(argv, o.path, r.is_ok(), outcome));
    r.map_err(|e| format!("worktree not removed: {e}"))?;
    if !force && row.branch.as_deref() == Some(session_branch(o.session).as_str()) {
        drop_session_branch(git, o, steps);
    }
    settle(store, o, row)
}

fn drop_session_branch(git: &Git, o: &Owned<'_>, steps: &mut Vec<Step>) {
    let name = session_branch(o.session);
    let refname = format!("refs/heads/{name}");
    let Some(tip) = sync::branch_tip(git, o.project, &name) else {
        return;
    };
    let log = read::reflog(git, o.project, &refname).unwrap_or_default();
    let argv = ["update-ref", "-d", refname.as_str(), tip.as_str()];
    let held = worktree::list(git, o.project).map_or(true, |l| {
        l.iter()
            .any(|w| w.prunable.is_none() && w.branch.as_deref() == Some(name.as_str()))
    });
    let why = if held {
        Some("branch kept: a worktree has it checked out")
    } else if log != [tip.as_str()] {
        Some("branch kept: it moved since it was made")
    } else {
        None
    };
    if let Some(note) = why {
        steps.push(Step::new(&argv, o.project, false, note));
        return;
    }
    let r = ops::delete_branch(git, o.project, &name, &tip);
    let outcome = r.as_ref().map_or_else(
        |e| format!("branch not deleted: {e}"),
        |()| UNUSED_DELETED.to_owned(),
    );
    steps.push(Step::new(&argv, o.project, r.is_ok(), outcome));
}

const UNUSED_DELETED: &str = "unused session branch deleted";

#[cfg(test)]
mod tests;
