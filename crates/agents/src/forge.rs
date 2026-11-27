use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mono_core::domain::{MergeRequest, MergeRequestState};
use mono_git::run::{Git, GitError, redact};

pub mod create_mr;
mod github;
mod gitlab;
mod looper;
pub mod mode;
mod pipeline;
pub mod refresh;

pub use github::GithubSource;
pub use gitlab::GitlabSource;
pub use pipeline::{
    Job, Pipeline, PipelineCache, Snapshot, StageStatus, Status, Target, spawn_pipeline_refresher,
};

const QUERY: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forge {
    GitLab,
    GitHub,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("origin {0:?} is not a known forge")]
    UnknownForge(String),
    #[error("{0} is not installed")]
    MissingTool(&'static str),
    #[error("{tool} failed: {message}")]
    Tool { tool: &'static str, message: String },
    #[error("cannot read {tool} output: {message}")]
    Parse { tool: &'static str, message: String },
    #[error(transparent)]
    Git(#[from] GitError),
}

impl Error {
    pub fn absent(&self) -> bool {
        match self {
            Self::UnknownForge(_) | Self::MissingTool(_) => true,
            Self::Git(GitError::Failed { stderr, .. }) => stderr.contains("No such remote"),
            _ => false,
        }
    }
}

impl Forge {
    pub fn tool(self) -> &'static str {
        match self {
            Self::GitLab => "glab",
            Self::GitHub => "gh",
        }
    }
}

pub trait Runner: Send + Sync {
    fn run(&self, cwd: &Path, argv: &[String], timeout: Duration) -> Result<Vec<u8>, Error>;
}

impl<F> Runner for F
where
    F: Fn(&Path, &[String], Duration) -> Result<Vec<u8>, Error> + Send + Sync,
{
    fn run(&self, cwd: &Path, argv: &[String], timeout: Duration) -> Result<Vec<u8>, Error> {
        self(cwd, argv, timeout)
    }
}

pub type RunnerFor = Arc<dyn Fn(Forge) -> Result<Box<dyn Runner>, Error> + Send + Sync>;

#[derive(Clone, Debug)]
pub struct ToolRunner {
    tool: &'static str,
    runner: Git,
}

impl ToolRunner {
    pub fn new(tool: &'static str, binary: PathBuf) -> Self {
        let runner = Git::new(binary)
            .with_env("GH_PROMPT_DISABLED", "1")
            .with_env("NO_PROMPT", "1")
            .with_env("NO_COLOR", "1");
        Self { tool, runner }
    }

    pub fn locate(forge: Forge, path: &OsStr) -> Result<Self, Error> {
        let tool = forge.tool();
        let binary = find_in(path, tool).ok_or(Error::MissingTool(tool))?;
        Ok(Self::new(tool, binary))
    }
}

impl Runner for ToolRunner {
    fn run(&self, cwd: &Path, argv: &[String], timeout: Duration) -> Result<Vec<u8>, Error> {
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        let out = self
            .runner
            .run(cwd, &argv, timeout)
            .map_err(|e| Error::Tool {
                tool: self.tool,
                message: describe(&e),
            })?;
        Ok(out.stdout)
    }
}

#[allow(clippy::disallowed_methods, reason = "boot-time read")]
pub fn path_runners() -> RunnerFor {
    let path = std::env::var_os("PATH").unwrap_or_default();
    Arc::new(move |forge| Ok(Box::new(ToolRunner::locate(forge, &path)?) as Box<dyn Runner>))
}

pub(crate) fn find_in(path: &OsStr, name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

pub(crate) fn host_of(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = if let Some((_, rest)) = url.split_once("://") {
        rest.split('/').next()?
    } else {
        let (head, _) = url.split_once(':')?;
        if head.contains('/') {
            return None;
        }
        head
    };
    let host = rest.rsplit('@').next()?;
    let host = match host.rsplit_once(':') {
        Some((h, port)) if port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

pub fn detect(url: &str) -> Option<Forge> {
    let host = host_of(url)?;
    if host == "github.com" {
        Some(Forge::GitHub)
    } else {
        Some(Forge::GitLab)
    }
}

pub(crate) fn describe(e: &GitError) -> String {
    let text = match e {
        GitError::Timeout { after, .. } => format!("timed out after {after:?}"),
        GitError::Failed { code, stderr, .. } => {
            let said = json_error(stderr).unwrap_or_else(|| {
                let lines: Vec<&str> = stderr
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect();
                lines.join(" ")
            });
            let said: String = said.chars().take(300).collect();
            let code = code.map_or_else(|| "a signal".to_owned(), |c| c.to_string());
            format!("exited with {code}: {said}")
        }
        GitError::Io { source, .. } => format!("cannot run: {source}"),
        GitError::OutputLimit { limit, .. } => format!("printed more than {limit} bytes"),
        other => other.to_string(),
    };
    redact(&text)
}

pub(crate) fn json_error(stderr: &str) -> Option<String> {
    let message = |text: &str| {
        let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
        v.pointer("/error/message")?.as_str().map(str::to_owned)
    };
    message(stderr).or_else(|| stderr.lines().find_map(message))
}

pub fn forge_remote(git: &Git, repo: &Path, default: &str) -> String {
    let configured = |branch: &str| {
        let key = format!("branch.{branch}.remote");
        let out = git.run(repo, &["config", "--get", &key], QUERY).ok()?;
        let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (!name.is_empty() && name != ".").then_some(name)
    };
    let branch = git
        .run(repo, &["symbolic-ref", "--short", "-q", "HEAD"], QUERY)
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|b| !b.is_empty());
    let own = branch.and_then(|b| configured(&b));
    let followed = mono_git::base::remote_for(git, repo, default);
    mono_git::base::choose_remote(own.as_deref(), followed.as_deref())
}

pub fn origin_url(git: &Git, repo: &Path, default: Option<&str>) -> Result<String, Error> {
    let guessed = default.map_or_else(|| mono_git::base::guess_default(git, repo), str::to_owned);
    let default = guessed.as_str();
    let remote = forge_remote(git, repo, default);
    let out = git.run(repo, &["remote", "get-url", &remote], QUERY)?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(crate) fn pick(mut found: Vec<MergeRequest>) -> Option<MergeRequest> {
    let live = |m: &MergeRequest| {
        matches!(
            m.state,
            MergeRequestState::Open | MergeRequestState::Approved
        )
    };
    found.sort_by_key(|m| (live(m), m.number));
    found.pop()
}

pub fn reachable(git: &Git, repo: &Path, runner_for: &RunnerFor) -> bool {
    origin_url(git, repo, None)
        .ok()
        .as_deref()
        .and_then(detect)
        .is_some_and(|forge| runner_for(forge).is_ok())
}

pub fn mr_for_branch(
    git: &Git,
    runner_for: &RunnerFor,
    repo_path: &Path,
    branch: &str,
) -> Result<Option<MergeRequest>, Error> {
    let url = origin_url(git, repo_path, None)?;
    let forge = detect(&url).ok_or_else(|| Error::UnknownForge(redact(&url)))?;
    let runner = runner_for(forge)?;
    match forge {
        Forge::GitLab => gitlab::mr_for_branch(&*runner, repo_path, branch),
        Forge::GitHub => github::mr_for_branch(&*runner, repo_path, branch),
    }
}

#[cfg(test)]
mod tests;
