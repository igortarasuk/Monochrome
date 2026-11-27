use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use mono_core::domain::RepoId;
use mono_core::events::Bus;
use mono_git::run::{Git, redact};
use serde::Deserialize;
use tokio::sync::watch;

use super::looper::{Handle, spawn_loop};
use super::refresh::{Health, health, should_run};
use super::{Error, Forge, QUERY, Runner, RunnerFor, detect};

const GAP: Duration = Duration::from_secs(5);

const LIVE: Duration = Duration::from_secs(10);

const EVENTS: [&str; 4] = ["push", "pull_request", "workflow_dispatch", "merge_group"];

const MAX_RUNS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Running,
    Success,
    Failed,
    Canceled,
    Skipped,
    Manual,
}

impl Status {
    pub fn active(self) -> bool {
        matches!(self, Self::Pending | Self::Running)
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Success => "passed",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
            Self::Skipped => "skipped",
            Self::Manual => "manual",
        }
    }

    pub fn mark(self) -> char {
        match self {
            Self::Pending => '·',
            Self::Running => '›',
            Self::Success => '✓',
            Self::Failed => '✗',
            Self::Canceled | Self::Skipped => '−',
            Self::Manual => '?',
        }
    }

    fn severity(self) -> u8 {
        match self {
            Self::Failed => 6,
            Self::Running => 5,
            Self::Pending => 4,
            Self::Manual => 3,
            Self::Canceled => 2,
            Self::Success => 1,
            Self::Skipped => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageStatus {
    pub name: String,
    pub status: Status,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: u64,
    pub name: String,
    pub stage: String,
    pub status: Status,
    pub url: String,
    pub allow_failure: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pipeline {
    pub number: u64,
    pub url: String,
    pub branch: String,
    pub status: Status,
    pub stages: Vec<StageStatus>,
    pub jobs: Vec<Job>,
}

impl Pipeline {
    pub fn active(&self) -> bool {
        self.status.active() || self.jobs.iter().any(|j| j.status.active())
    }
}

fn parse_err(tool: &'static str, message: impl Into<String>) -> Error {
    Error::Parse {
        tool,
        message: redact(&message.into()),
    }
}

pub(crate) fn gitlab_status(status: &str) -> Option<Status> {
    match status {
        "created" | "waiting_for_resource" | "preparing" | "pending" | "scheduled" => {
            Some(Status::Pending)
        }
        "running" => Some(Status::Running),
        "success" => Some(Status::Success),
        "failed" => Some(Status::Failed),
        "canceled" | "canceling" => Some(Status::Canceled),
        "skipped" => Some(Status::Skipped),
        "manual" => Some(Status::Manual),
        _ => None,
    }
}

pub(crate) fn github_status(status: &str, conclusion: &str) -> Option<Status> {
    match (status, conclusion) {
        ("queued" | "waiting" | "requested" | "pending", _) => Some(Status::Pending),
        ("in_progress", _) => Some(Status::Running),
        ("completed", "success" | "neutral") => Some(Status::Success),
        ("completed", "failure" | "timed_out" | "startup_failure") => Some(Status::Failed),
        ("completed", "cancelled" | "stale") => Some(Status::Canceled),
        ("completed", "skipped") => Some(Status::Skipped),
        ("completed", "action_required") => Some(Status::Manual),
        _ => None,
    }
}

fn effective(job: &Job) -> Status {
    let soft = matches!(
        job.status,
        Status::Failed | Status::Manual | Status::Canceled
    );
    if job.allow_failure && soft {
        Status::Success
    } else {
        job.status
    }
}

pub(crate) fn derive_stages(jobs: &[Job]) -> Vec<StageStatus> {
    let mut out: Vec<StageStatus> = Vec::new();
    for job in jobs {
        let status = effective(job);
        match out.iter_mut().find(|s| s.name == job.stage) {
            Some(stage) if status.severity() > stage.status.severity() => stage.status = status,
            Some(_) => {}
            None => out.push(StageStatus {
                name: job.stage.clone(),
                status,
            }),
        }
    }
    out
}

#[derive(Deserialize)]
struct GlPipeline {
    iid: u64,
    status: String,
    web_url: String,
    jobs: Option<Vec<GlJob>>,
}

#[derive(Deserialize)]
struct GlJob {
    id: u64,
    name: String,
    stage: String,
    status: String,
    web_url: String,
    #[serde(default)]
    allow_failure: bool,
}

pub(crate) fn parse_pipeline(json: &[u8], branch: &str) -> Result<Pipeline, Error> {
    let raw: GlPipeline =
        serde_json::from_slice(json).map_err(|e| parse_err("glab", e.to_string()))?;
    let status = gitlab_status(&raw.status)
        .ok_or_else(|| parse_err("glab", format!("unknown status {:?}", raw.status)))?;
    let mut jobs = Vec::new();
    for job in raw.jobs.unwrap_or_default() {
        let status = gitlab_status(&job.status).ok_or_else(|| {
            parse_err(
                "glab",
                format!("job {:?}: unknown status {:?}", job.name, job.status),
            )
        })?;
        jobs.push(Job {
            id: job.id,
            name: job.name,
            stage: job.stage,
            status,
            url: job.web_url,
            allow_failure: job.allow_failure,
        });
    }
    jobs.sort_by_key(|j| j.id);
    Ok(Pipeline {
        number: raw.iid,
        url: raw.web_url,
        branch: branch.to_owned(),
        status,
        stages: derive_stages(&jobs),
        jobs,
    })
}

pub(crate) fn gitlab_argv(branch: &str) -> Vec<String> {
    vec![
        "ci".into(),
        "get".into(),
        format!("--branch={branch}"),
        "--output=json".into(),
    ]
}

fn no_pipeline(e: &Error) -> bool {
    matches!(e, Error::Tool { message, .. } if message.to_ascii_lowercase().contains("no pipeline"))
}

fn scrub(e: Error) -> Error {
    match e {
        Error::Tool { tool, message } => Error::Tool {
            tool,
            message: redact(&message),
        },
        other => other,
    }
}

pub(crate) fn gitlab_pipeline_for_branch(
    runner: &dyn Runner,
    repo: &Path,
    branch: &str,
) -> Result<Option<Pipeline>, Error> {
    match runner.run(repo, &gitlab_argv(branch), QUERY) {
        Ok(out) => parse_pipeline(&out, branch).map(Some),
        Err(e) if no_pipeline(&e) => Ok(None),
        Err(e) => Err(scrub(e)),
    }
}

#[derive(Deserialize)]
struct GhListed {
    #[serde(rename = "databaseId")]
    id: u64,
    number: u64,
    #[serde(rename = "workflowName")]
    workflow: String,
    event: String,
}

#[derive(Deserialize)]
struct GhRun {
    status: String,
    conclusion: Option<String>,
    url: String,
    #[serde(rename = "workflowName")]
    workflow: String,
    jobs: Option<Vec<GhJob>>,
}

#[derive(Deserialize)]
struct GhJob {
    #[serde(default, rename = "databaseId")]
    id: u64,
    name: String,
    status: String,
    conclusion: Option<String>,
    url: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RunRef {
    pub(crate) id: u64,
    pub(crate) number: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RunView {
    pub(crate) url: String,
    pub(crate) workflow: String,
    pub(crate) status: Status,
    pub(crate) jobs: Vec<Job>,
}

pub(crate) fn github_list_argv(branch: &str, tip: &str) -> Vec<String> {
    vec![
        "run".into(),
        "list".into(),
        format!("--branch={branch}"),
        format!("--commit={tip}"),
        "--limit=20".into(),
        "--json=status,conclusion,headBranch,url,databaseId,number,workflowName,createdAt,event,headSha"
            .into(),
    ]
}

pub(crate) fn github_view_argv(id: u64) -> Vec<String> {
    vec![
        "run".into(),
        "view".into(),
        id.to_string(),
        "--json=databaseId,status,conclusion,url,headBranch,workflowName,jobs".into(),
    ]
}

pub(crate) fn select_runs(json: &[u8]) -> Result<Vec<RunRef>, Error> {
    let items: Vec<GhListed> =
        serde_json::from_slice(json).map_err(|e| parse_err("gh", e.to_string()))?;
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for item in &items {
        if !EVENTS.contains(&item.event.as_str()) || seen.contains(&item.workflow.as_str()) {
            continue;
        }
        seen.push(&item.workflow);
        out.push(RunRef {
            id: item.id,
            number: item.number,
        });
        if out.len() == MAX_RUNS {
            break;
        }
    }
    Ok(out)
}

fn gh_status(status: &str, conclusion: Option<&str>) -> Option<Status> {
    github_status(status, conclusion.unwrap_or(""))
}

pub(crate) fn parse_run_view(json: &[u8]) -> Result<RunView, Error> {
    let raw: GhRun = serde_json::from_slice(json).map_err(|e| parse_err("gh", e.to_string()))?;
    let status = gh_status(&raw.status, raw.conclusion.as_deref()).ok_or_else(|| {
        parse_err(
            "gh",
            format!("unknown status {:?} {:?}", raw.status, raw.conclusion),
        )
    })?;
    let mut jobs = Vec::new();
    for job in raw.jobs.unwrap_or_default() {
        let found = gh_status(&job.status, job.conclusion.as_deref()).ok_or_else(|| {
            parse_err(
                "gh",
                format!(
                    "job {:?}: unknown status {:?} {:?}",
                    job.name, job.status, job.conclusion
                ),
            )
        })?;
        jobs.push(Job {
            id: job.id,
            name: job.name,
            stage: raw.workflow.clone(),
            status: found,
            url: job.url,
            allow_failure: false,
        });
    }
    Ok(RunView {
        url: raw.url,
        workflow: raw.workflow,
        status,
        jobs,
    })
}

pub(crate) fn github_pipeline(branch: &str, runs: Vec<(u64, RunView)>) -> Option<Pipeline> {
    let (number, newest) = runs.first()?;
    let (number, url) = (*number, newest.url.clone());
    let status = runs
        .iter()
        .map(|(_, r)| r.status)
        .max_by_key(|s| s.severity())?;
    let stages = runs
        .iter()
        .map(|(_, r)| StageStatus {
            name: r.workflow.clone(),
            status: r.status,
        })
        .collect();
    let jobs = runs.into_iter().flat_map(|(_, r)| r.jobs).collect();
    Some(Pipeline {
        number,
        url,
        branch: branch.to_owned(),
        status,
        stages,
        jobs,
    })
}

pub(crate) fn github_pipeline_for_branch(
    runner: &dyn Runner,
    repo: &Path,
    branch: &str,
    tip: &str,
) -> Result<Option<Pipeline>, Error> {
    let list = runner
        .run(repo, &github_list_argv(branch, tip), QUERY)
        .map_err(scrub)?;
    let mut runs = Vec::new();
    for run in select_runs(&list)? {
        let view = runner
            .run(repo, &github_view_argv(run.id), QUERY)
            .map_err(scrub)?;
        runs.push((run.number, parse_run_view(&view)?));
    }
    Ok(github_pipeline(branch, runs))
}

pub(crate) fn refresh_pipeline(
    runner_for: &RunnerFor,
    repo_path: &Path,
    origin_url: &str,
    branch: &str,
    tip: Option<&str>,
) -> Result<Option<Pipeline>, Error> {
    let forge = detect(origin_url).ok_or_else(|| Error::UnknownForge(redact(origin_url)))?;
    let runner = runner_for(forge)?;
    match (forge, tip) {
        (Forge::GitLab, _) => gitlab_pipeline_for_branch(&*runner, repo_path, branch),
        (Forge::GitHub, Some(tip)) => github_pipeline_for_branch(&*runner, repo_path, branch, tip),
        (Forge::GitHub, None) => Ok(None),
    }
}

pub type Snapshot = HashMap<RepoId, (u64, Pipeline)>;

pub struct PipelineCache {
    tx: watch::Sender<Snapshot>,
    next: AtomicU64,
}

impl Default for PipelineCache {
    fn default() -> Self {
        Self {
            tx: watch::channel(HashMap::new()).0,
            next: AtomicU64::new(1),
        }
    }
}

impl PipelineCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn latest(&self, repo: RepoId) -> Option<(u64, Pipeline)> {
        self.tx.borrow().get(&repo).cloned()
    }

    pub fn subscribe(&self) -> watch::Receiver<Snapshot> {
        self.tx.subscribe()
    }

    pub(crate) fn set(&self, repo: RepoId, found: Option<Pipeline>, cancel: &AtomicBool) -> bool {
        self.tx.send_if_modified(|map| {
            if cancel.load(Ordering::SeqCst) {
                return false;
            }
            match found {
                Some(p) if map.get(&repo).is_some_and(|(_, old)| *old == p) => false,
                Some(p) => {
                    let generation = self.next.fetch_add(1, Ordering::SeqCst);
                    map.insert(repo, (generation, p));
                    true
                }
                None => map.remove(&repo).is_some(),
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    pub origin_url: String,
    pub branch: String,
}

type Lookup = Arc<dyn Fn(RepoId) -> Option<Target> + Send + Sync>;

struct Ctx {
    git: Git,
    runner_for: RunnerFor,
    cache: Arc<PipelineCache>,
    lookup: Lookup,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    tips: HashMap<RepoId, String>,
    failing: std::collections::HashSet<RepoId>,
    asked: HashMap<RepoId, std::time::Instant>,
}

fn wanted(
    state: &State,
    cache: &PipelineCache,
    id: RepoId,
    (interval, live): (Duration, Duration),
) -> bool {
    let moving = cache.latest(id).is_some_and(|(_, p)| p.active());
    let due = state
        .asked
        .get(&id)
        .is_none_or(|at| at.elapsed() + live / 2 >= interval);
    moving || due
}

fn branch_tip(git: &Git, path: &Path, branch: &str) -> Option<String> {
    let reference = format!("refs/heads/{branch}");
    let argv = ["rev-parse", "--verify", "--quiet", reference.as_str()];
    let out = git.run(path, &argv, Duration::from_secs(10)).ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(crate) fn tip_key(branch: &str, oid: &str) -> String {
    format!("{branch} {oid}")
}

pub(crate) fn warning(problem: &str) -> String {
    redact(problem)
}

fn report(state: &mut State, id: RepoId, problem: Option<&str>) {
    match health(&mut state.failing, id, problem.is_some()) {
        Health::Started => {
            let text = warning(problem.unwrap_or_default());
            tracing::warn!(repo = %id.0, error = %text, "pipeline refresh failing");
        }
        Health::Recovered => tracing::info!(repo = %id.0, "pipeline refresh recovered"),
        Health::Same => {}
    }
}

fn run_repo(state: &mut State, ctx: &Ctx, id: RepoId, forced: bool) {
    let Some(target) = (ctx.lookup)(id) else {
        state.tips.remove(&id);
        ctx.cache.set(id, None, &ctx.cancel);
        return;
    };
    let oid = branch_tip(&ctx.git, &target.path, &target.branch);
    let key = oid.as_deref().map(|o| tip_key(&target.branch, o));
    let known = state.tips.get(&id).map(String::as_str);
    if !forced && !should_run(known, key.as_deref()) {
        return;
    }
    if let Some(k) = key {
        state.tips.insert(id, k);
    }
    let found = refresh_pipeline(
        &ctx.runner_for,
        &target.path,
        &target.origin_url,
        &target.branch,
        oid.as_deref(),
    );
    match found {
        Ok(found) => {
            ctx.cache.set(id, found, &ctx.cancel);
            report(state, id, None);
        }
        Err(e) if e.absent() => {
            ctx.cache.set(id, None, &ctx.cancel);
            report(state, id, None);
        }
        Err(e) => {
            let other = ctx
                .cache
                .latest(id)
                .is_some_and(|(_, p)| p.branch != target.branch);
            if other {
                ctx.cache.set(id, None, &ctx.cancel);
            }
            report(state, id, Some(&e.to_string()));
        }
    }
}

pub fn spawn_pipeline_refresher(
    bus: &Bus,
    cache: Arc<PipelineCache>,
    git: Git,
    runner_for: RunnerFor,
    repos: Vec<RepoId>,
    lookup: impl Fn(RepoId) -> Option<Target> + Send + Sync + 'static,
    interval: Duration,
) -> Handle {
    spawn_with_gap(
        bus,
        cache,
        git,
        runner_for,
        repos,
        Arc::new(lookup),
        interval,
        GAP,
    )
}

fn spawn_with_gap(
    bus: &Bus,
    cache: Arc<PipelineCache>,
    git: Git,
    runner_for: RunnerFor,
    repos: Vec<RepoId>,
    lookup: Lookup,
    interval: Duration,
    gap: Duration,
) -> Handle {
    let cancel = Arc::new(AtomicBool::new(false));
    let ctx = Ctx {
        git,
        runner_for,
        cache,
        lookup,
        cancel: cancel.clone(),
    };
    let live = LIVE.min(interval);
    let run = move |s: &mut State, id: RepoId, forced: bool| {
        if forced && !wanted(s, &ctx.cache, id, (interval, live)) {
            return;
        }
        if forced {
            s.asked.insert(id, std::time::Instant::now());
        }
        run_repo(s, &ctx, id, forced);
    };
    spawn_loop(bus, repos, live, gap, cancel, State::default(), run)
}

#[cfg(test)]
mod loop_tests;
#[cfg(test)]
mod tests;
