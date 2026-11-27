use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mono_core::domain::{MergeRequest, MergeRequestState, Repo, RepoId, TaskId, WorkstreamId};
use mono_core::events::{Bus, Event};
use mono_core::store::{Store, repo_mode, repos, workstreams};
use mono_git::run::{Git, redact};

use super::mode::{self, Mode, ModeSource};
use super::{Error, Forge, RunnerFor, detect, github, gitlab, looper, origin_url};

const DEBOUNCE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub workstream: WorkstreamId,
    pub task: TaskId,
    pub merge_request: Option<MergeRequest>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RefreshReport {
    pub changed: Vec<Change>,
    pub failed: Vec<String>,
}

type Lookup<'a> = &'a dyn Fn(&Path, &str) -> Result<Option<MergeRequest>, Error>;

pub(crate) fn refresh_with(
    store: &Store,
    repo: RepoId,
    lookup: Lookup,
    cancel: &AtomicBool,
) -> mono_core::store::Result<RefreshReport> {
    let conn = store.conn();
    let mut report = RefreshReport::default();
    let Some(row) = repos::get(conn, repo)? else {
        return Ok(report);
    };
    for ws in workstreams::for_repo(conn, repo)? {
        let merged = ws
            .merge_request
            .as_ref()
            .is_some_and(|m| m.state == MergeRequestState::Merged);
        if merged || ws.branch == row.default_branch {
            continue;
        }
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        match lookup(&row.path, &ws.branch) {
            Ok(_) if cancel.load(Ordering::SeqCst) => break,
            Ok(found) if found != ws.merge_request => {
                workstreams::set_merge_request(conn, ws.id, found.as_ref())?;
                report.changed.push(Change {
                    workstream: ws.id,
                    task: ws.task,
                    merge_request: found,
                });
            }
            Ok(_) => {}
            Err(e) => report.failed.push(format!("{}: {e}", ws.branch)),
        }
    }
    Ok(report)
}

fn refresh_cancellable(
    store: &Store,
    runner_for: &RunnerFor,
    repo: &Repo,
    origin_url: &str,
    cancel: &AtomicBool,
) -> mono_core::store::Result<RefreshReport> {
    let Some(forge) = detect(origin_url) else {
        let why = Error::UnknownForge(redact(origin_url));
        let failed = vec![format!("origin: {why}")];
        return Ok(RefreshReport {
            changed: Vec::new(),
            failed,
        });
    };
    let lookup = |path: &Path, branch: &str| {
        let runner = runner_for(forge)?;
        match forge {
            Forge::GitLab => gitlab::mr_for_branch(&*runner, path, branch),
            Forge::GitHub => github::mr_for_branch(&*runner, path, branch),
        }
    };
    refresh_with(store, repo.id, &lookup, cancel)
}

pub fn refresh_repo(
    store: &Store,
    runner_for: &RunnerFor,
    repo: &Repo,
    origin_url: &str,
) -> mono_core::store::Result<RefreshReport> {
    refresh_cancellable(store, runner_for, repo, origin_url, &AtomicBool::new(false))
}

pub(crate) fn due(last: Option<Instant>, now: Instant, gap: Duration) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= gap)
}

pub(crate) fn next_wait(
    dirty: &HashSet<RepoId>,
    last: &HashMap<RepoId, Instant>,
    now: Instant,
    gap: Duration,
) -> Option<Duration> {
    dirty
        .iter()
        .map(|id| match last.get(id) {
            Some(t) => (*t + gap).saturating_duration_since(now),
            None => Duration::ZERO,
        })
        .min()
}

pub(crate) fn tip_key(for_each_ref: &str, branches: &[String]) -> String {
    for_each_ref
        .lines()
        .filter(|l| {
            l.split(' ')
                .next()
                .is_some_and(|b| branches.iter().any(|x| x == b))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn should_run(previous: Option<&str>, now: Option<&str>) -> bool {
    match (previous, now) {
        (Some(a), Some(b)) => a != b,
        _ => true,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Health {
    Started,
    Recovered,
    Same,
}

pub(crate) fn health(failing: &mut HashSet<RepoId>, id: RepoId, failed: bool) -> Health {
    match (failed, failing.contains(&id)) {
        (true, false) => {
            failing.insert(id);
            Health::Started
        }
        (false, true) => {
            failing.remove(&id);
            Health::Recovered
        }
        _ => Health::Same,
    }
}

pub(crate) struct Worker {
    pub(crate) store: Store,
    tips: HashMap<RepoId, String>,
    failing: HashSet<RepoId>,
}

impl Worker {
    pub(crate) fn new(store: Store) -> Self {
        Self {
            store,
            tips: HashMap::new(),
            failing: HashSet::new(),
        }
    }
}

fn branch_tips(git: &Git, row: &Repo, store: &Store) -> Option<String> {
    let rows = workstreams::for_repo(store.conn(), row.id).ok()?;
    let branches: Vec<String> = rows.into_iter().map(|w| w.branch).collect();
    let argv = [
        "for-each-ref",
        "--format=%(refname:short) %(objectname)",
        "refs/heads",
    ];
    let out = git.run(&row.path, &argv, Duration::from_secs(10)).ok()?;
    Some(tip_key(&String::from_utf8_lossy(&out.stdout), &branches))
}

fn report_health(worker: &mut Worker, row: &Repo, problems: &[String]) {
    match health(&mut worker.failing, row.id, !problems.is_empty()) {
        Health::Started => {
            let text = redact(&problems.join("; "));
            tracing::warn!(repo = %row.name, error = %text, "merge request refresh failing");
        }
        Health::Recovered => {
            tracing::info!(repo = %row.name, "merge request refresh recovered");
        }
        Health::Same => {}
    }
}

const MODE_TTL: Duration = Duration::from_secs(600);

pub fn restore_mode(store: &Store, id: RepoId) {
    let cache = mode::shared();
    if !cache.knows(id)
        && let Ok(Some(mr)) = repo_mode::get(store.conn(), id)
    {
        cache.restore(id, mr);
    }
}

pub(crate) fn read_mode(
    store: &Store,
    git: &Git,
    runner_for: &RunnerFor,
    row: &Repo,
    forge: Forge,
) {
    let cache = mode::shared();
    let now = Instant::now();
    if !cache.wants_read(row.id, now, MODE_TTL) {
        return;
    }
    let source: Box<dyn ModeSource> = match forge {
        Forge::GitHub => match runner_for(forge) {
            Ok(runner) => Box::new(github::GithubSource::new(Arc::from(runner), git.clone())),
            Err(_) => return,
        },
        Forge::GitLab => match runner_for(forge) {
            Ok(runner) => Box::new(gitlab::GitlabSource::new(Arc::from(runner), git.clone())),
            Err(_) => return,
        },
    };
    let now_mode = cache.read(row.id, &row.path, &row.default_branch, &*source, now);
    let mr = now_mode == Mode::Mr;
    let stored = repo_mode::get(store.conn(), row.id).ok().flatten();
    if stored.unwrap_or(false) != mr
        && let Err(e) = repo_mode::set(store.conn(), row.id, mr)
    {
        tracing::warn!(repo = %row.name, error = %redact(&e.to_string()), "mode not stored");
    }
}

pub(crate) fn run_repo(worker: &mut Worker, ctx: &Ctx, id: RepoId, forced: bool) {
    let row = match repos::get(worker.store.conn(), id) {
        Ok(Some(row)) => row,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(repo = %id.0, error = %redact(&e.to_string()), "repo read failed");
            return;
        }
    };
    restore_mode(&worker.store, id);
    let tips = branch_tips(&ctx.git, &row, &worker.store);
    let known = worker.tips.get(&id).map(String::as_str);
    if !forced && !should_run(known, tips.as_deref()) {
        return;
    }
    if let Some(t) = tips {
        worker.tips.insert(id, t);
    }
    let url = match origin_url(&ctx.git, &row.path, Some(&row.default_branch)) {
        Ok(url) => url,
        Err(e) if e.absent() => {
            report_health(worker, &row, &[]);
            return;
        }
        Err(e) => {
            report_health(worker, &row, &[e.to_string()]);
            return;
        }
    };
    let found = detect(&url);
    let tool = found.map(|forge| (ctx.runner_for)(forge).map(drop));
    if !matches!(tool, Some(Ok(()))) {
        report_health(worker, &row, &[]);
        return;
    }
    if let Some(forge) = found {
        read_mode(&worker.store, &ctx.git, &ctx.runner_for, &row, forge);
    }
    match refresh_cancellable(&worker.store, &ctx.runner_for, &row, &url, &ctx.cancel) {
        Ok(report) => {
            report_health(worker, &row, &report.failed);
            for change in report.changed {
                ctx.bus.publish(Event::TaskChanged(change.task));
            }
        }
        Err(e) => report_health(worker, &row, &[e.to_string()]),
    }
}

pub(crate) struct Ctx {
    bus: Bus,
    git: Git,
    runner_for: RunnerFor,
    cancel: Arc<AtomicBool>,
}

pub use super::looper::Handle;

pub fn spawn_refresher(
    bus: Bus,
    store: Store,
    git: Git,
    runner_for: RunnerFor,
    repos: Vec<RepoId>,
    interval: Duration,
) -> Handle {
    spawn_with_gap(bus, store, git, runner_for, repos, interval, DEBOUNCE)
}

pub(crate) fn spawn_with_gap(
    bus: Bus,
    store: Store,
    git: Git,
    runner_for: RunnerFor,
    repos: Vec<RepoId>,
    interval: Duration,
    gap: Duration,
) -> Handle {
    let cancel = Arc::new(AtomicBool::new(false));
    let ctx = Ctx {
        bus,
        git,
        runner_for,
        cancel: cancel.clone(),
    };
    let events = ctx.bus.clone();
    let run = move |w: &mut Worker, id: RepoId, forced: bool| run_repo(w, &ctx, id, forced);
    looper::spawn_loop(
        &events,
        repos,
        interval,
        gap,
        cancel,
        Worker::new(store),
        run,
    )
}

#[cfg(test)]
mod loop_tests;
#[cfg(test)]
mod tests;
