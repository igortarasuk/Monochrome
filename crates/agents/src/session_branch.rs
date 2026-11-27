use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mono_git::run::Git;

const LOCAL: Duration = Duration::from_secs(30);
const NETWORK: Duration = Duration::from_secs(60);

pub const FETCH_EVERY: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct FetchMemo {
    at: Mutex<HashMap<PathBuf, Instant>>,
    failed: Mutex<HashMap<PathBuf, Instant>>,
}

impl FetchMemo {
    pub fn new() -> Self {
        Self::default()
    }

    fn due(&self, project: &Path, now: Instant) -> bool {
        let since = |m: &Mutex<HashMap<PathBuf, Instant>>, pause: Duration| {
            m.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(project)
                .is_none_or(|t| now.saturating_duration_since(*t) >= pause)
        };
        since(&self.at, FETCH_EVERY) && since(&self.failed, mono_git::base::BACKOFF)
    }

    fn done(&self, project: &Path, now: Instant) {
        self.failed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(project);
        self.at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(project.to_owned(), now);
    }

    fn fail(&self, project: &Path, now: Instant) {
        self.failed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(project.to_owned(), now);
    }
}

pub fn memo() -> &'static FetchMemo {
    static MEMO: std::sync::OnceLock<FetchMemo> = std::sync::OnceLock::new();
    MEMO.get_or_init(FetchMemo::new)
}

pub fn fetch(
    git: &Git,
    project: &Path,
    remote: &str,
    memo: &FetchMemo,
    now: Instant,
) -> Result<(), String> {
    if !memo.due(project, now) {
        return Ok(());
    }
    if let Err(e) = git.run(project, &["fetch", "--quiet", "--no-tags", remote], NETWORK) {
        memo.fail(project, now);
        return Err(e.to_string());
    }
    memo.done(project, now);
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Merged {
    No,
    Yes,
    Unknown(String),
}

pub fn has_own_commits(git: &Git, cwd: &Path, branch: &str) -> bool {
    let tip = git.run(cwd, &["rev-parse", "--verify", "--quiet", branch], LOCAL);
    let log = git.run(cwd, &["reflog", "show", "--format=%H", branch], LOCAL);
    let (Ok(tip), Ok(log)) = (tip, log) else {
        return false;
    };
    let tip = String::from_utf8_lossy(&tip.stdout).trim().to_owned();
    let log = String::from_utf8_lossy(&log.stdout);
    let created = log.lines().map(str::trim).rfind(|l| !l.is_empty());
    created.is_some_and(|c| c != tip)
}

pub fn merged(git: &Git, cwd: &Path, branch: &str, remote: &str, default: &str) -> Merged {
    if !has_own_commits(git, cwd, branch) {
        return Merged::No;
    }
    let tip = format!("{remote}/{default}");
    let argv = ["merge-base", "--is-ancestor", branch, &tip];
    match git.run_any(cwd, &argv, LOCAL, None) {
        Ok(out) => match out.status.code() {
            Some(0) => Merged::Yes,
            Some(1) => Merged::No,
            _ => Merged::Unknown(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
        },
        Err(e) => Merged::Unknown(e.to_string()),
    }
}

pub fn tree_clean(git: &Git, cwd: &Path) -> bool {
    git.run(cwd, &["status", "--porcelain"], LOCAL)
        .is_ok_and(|o| o.stdout.iter().all(u8::is_ascii_whitespace))
}

pub fn told(branch: &str) -> String {
    format!("now on branch {branch}")
}

pub const DIRTY_WARNING: &str = "branch merged, working tree dirty, no new branch created";

pub fn name_prompt(task: &str) -> String {
    format!(
        "Name the git branch for the next piece of work on this task: {task}\n\
         Answer with the branch name only: lowercase words joined by hyphens, \
         at most 40 characters, no spaces, no quotes. If the task has a Linear \
         id, start with it (for example ENG-123-fix-login)."
    )
}

pub fn fork_name(spec: &crate::memory::gc::PassSpec<'_>, task: &str) -> Option<String> {
    crate::memory::gc::ask_fork(spec, &name_prompt(task))
        .ok()
        .and_then(|said| parse_name(&said))
}

pub fn parse_name(answer: &str) -> Option<String> {
    let line = answer.lines().map(str::trim).find(|l| !l.is_empty())?;
    let name = line.trim_matches(|c| matches!(c, '`' | '"' | '\'' | '.'));
    let ok = !name.is_empty()
        && name.len() <= 60
        && !name.starts_with(['-', '/'])
        && !name.ends_with('/')
        && !name.contains("..")
        && !name.contains("//")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
    ok.then(|| name.to_owned())
}

pub fn unique_name(git: &Git, cwd: &Path, base: &str) -> String {
    let taken = |n: &str| {
        let r = format!("refs/heads/{n}");
        git.run(cwd, &["rev-parse", "--verify", "--quiet", &r], LOCAL)
            .is_ok()
    };
    if !taken(base) {
        return base.to_owned();
    }
    (2..10_000)
        .map(|i| format!("{base}-{i}"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| base.to_owned())
}

pub fn switch_new(
    git: &Git,
    cwd: &Path,
    name: &str,
    remote: &str,
    default: &str,
) -> Result<(), String> {
    let from = format!("{remote}/{default}");
    git.run(cwd, &["switch", "--no-track", "-c", name, &from], LOCAL)
        .map(drop)
        .map_err(|e| e.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Keep,
    Switched(String),
    Dirty,
}

pub struct Request<'a> {
    pub cwd: &'a Path,
    pub project: &'a Path,
    pub branch: Option<&'a str>,
    pub default: &'a str,
    pub remote: &'a str,
    pub in_main: bool,
}

pub fn check(
    git: &Git,
    memo: &FetchMemo,
    r: &Request<'_>,
    name: &dyn Fn() -> Option<String>,
    fallback: &str,
) -> Result<Outcome, String> {
    let Some(branch) = r.branch else {
        return Ok(Outcome::Keep);
    };
    if branch == r.default {
        return Ok(Outcome::Keep);
    }
    let _ = fetch(git, r.project, r.remote, memo, Instant::now());
    if merged(git, r.cwd, branch, r.remote, r.default) != Merged::Yes {
        return Ok(Outcome::Keep);
    }
    if r.in_main && !tree_clean(git, r.cwd) {
        return Ok(Outcome::Dirty);
    }
    let wanted = name().unwrap_or_else(|| fallback.to_owned());
    let name = unique_name(git, r.cwd, &wanted);
    switch_new(git, r.cwd, &name, r.remote, r.default)?;
    Ok(Outcome::Switched(name))
}

pub fn rescue(
    git: &Git,
    cwd: &Path,
    project: &Path,
    name: &str,
    remote: &str,
    default: &str,
    confirmed: bool,
) -> Result<String, String> {
    let map = |e: mono_git::run::GitError| e.to_string();
    let _ = git.run(project, &["fetch", "--quiet", "--no-tags", remote], NETWORK);
    let name = unique_name(git, cwd, name);
    git.run(cwd, &["switch", "-c", &name], LOCAL).map_err(map)?;
    if confirmed {
        let from = format!("{remote}/{default}");
        git.run(cwd, &["branch", "-f", default, &from], LOCAL)
            .map_err(map)?;
    }
    Ok(name)
}

#[cfg(test)]
mod tests;
