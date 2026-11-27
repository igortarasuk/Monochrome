use std::path::Path;
use std::time::Duration;

use mono_core::domain::{MergeRequest, MergeRequestState, Repo};
use mono_git::ops::{OpRequest, Policy, apply};
use mono_git::read::remotes;
use mono_git::run::{Git, redact};
use mono_git::snapshot::snapshot;
use mono_git::state::{HeadState, Op, Snapshot};

use super::{Forge, RunnerFor, detect, github, gitlab, mr_for_branch};

const CREATE: Duration = Duration::from_secs(120);
const LOCAL: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum CreateMrError {
    #[error("nothing to commit and no commits ahead of {0}")]
    NothingToCommit(String),
    #[error("no origin remote to push to")]
    NoRemote,
    #[error("direct commits to {0} are not allowed in this repository")]
    DefaultBranch(String),
    #[error("the push needs the engineer's confirmation")]
    ConfirmRequired,
    #[error("create MR is not offered while HEAD is {0:?}")]
    NotOffered(HeadState),
    #[error("invalid {what}: {reason}")]
    Invalid { what: &'static str, reason: String },
    #[error("the merge request was created but cannot be found")]
    NotFound,
    #[error("the push failed and the commit stays local: {0}")]
    Push(mono_git::ops::Error),
    #[error(transparent)]
    Op(#[from] mono_git::ops::Error),
    #[error(transparent)]
    Snapshot(#[from] mono_git::snapshot::SnapshotError),
    #[error(transparent)]
    Read(#[from] mono_git::read::ReadError),
    #[error(transparent)]
    Git(#[from] mono_git::run::GitError),
    #[error(transparent)]
    Forge(#[from] super::Error),
}

type Error = CreateMrError;

fn invalid<T>(what: &'static str, reason: &str) -> Result<T, Error> {
    Err(Error::Invalid {
        what,
        reason: reason.to_owned(),
    })
}

pub(crate) fn is_issue_id(s: &str) -> bool {
    let Some((team, number)) = s.split_once('-') else {
        return false;
    };
    team.starts_with(|c: char| c.is_ascii_uppercase())
        && team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn title_with_ids(issues: &[String], summary: &str) -> String {
    if issues.is_empty() {
        summary.trim().to_owned()
    } else {
        let prefix = issues.join("][");
        format!("[{prefix}] {}", summary.trim())
    }
}

pub(crate) fn body_with_refs(body: &str, issues: &[String]) -> String {
    let body = body.trim();
    if issues.is_empty() {
        return body.to_owned();
    }
    let refs = format!("Refs: {}", issues.join(", "));
    if body.is_empty() {
        refs
    } else {
        format!("{body}\n\n{refs}")
    }
}

pub(crate) fn check_name(what: &'static str, name: &str) -> Result<(), Error> {
    let bad = name.is_empty()
        || name.starts_with('-')
        || name.chars().any(|c| c.is_whitespace() || c.is_control());
    if bad {
        return invalid(what, "empty, starts with '-', or has whitespace");
    }
    Ok(())
}

pub(crate) fn parse_count(out: &[u8]) -> Option<u32> {
    String::from_utf8_lossy(out).trim().parse().ok()
}

pub(crate) fn refusal(snapshot: &Snapshot, policy: &Policy) -> Option<Error> {
    if policy.allowed(snapshot).contains(&Op::CreateMr) {
        return None;
    }
    Some(match &snapshot.head {
        HeadState::OnBranch { name } if *name == policy.default_branch => {
            Error::DefaultBranch(name.clone())
        }
        head => Error::NotOffered(head.clone()),
    })
}

fn commits_ahead(git: &Git, repo: &Path, remote: &str, base: &str) -> Result<u32, Error> {
    let remote_ref = format!("refs/remotes/{remote}/{base}");
    let known = git
        .run(
            repo,
            &["rev-parse", "--verify", "--quiet", &remote_ref],
            LOCAL,
        )
        .is_ok();
    let from = if known {
        format!("{remote}/{base}")
    } else {
        base.to_owned()
    };
    let range = format!("{from}..HEAD");
    let out = git.run(repo, &["rev-list", "--count", &range], LOCAL)?;
    parse_count(&out.stdout).map_or_else(|| invalid("commit count", "not a number"), Ok)
}

fn current(git: &Git, repo: &Path) -> Result<Snapshot, Error> {
    Ok(snapshot(git, repo, 0)?)
}

#[derive(Clone, Copy, Debug)]
pub struct PushGate {
    pub confirmed: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct MrRequest<'a> {
    pub base: &'a str,
    pub title: &'a str,
    pub linear_ids: &'a [String],
    pub composer_text: &'a str,
}

fn is_live(m: &MergeRequest) -> bool {
    matches!(
        m.state,
        MergeRequestState::Open | MergeRequestState::Approved
    )
}

pub fn push_and_open(
    git: &Git,
    runner_for: &RunnerFor,
    repo: &Repo,
    gate: PushGate,
    req: MrRequest<'_>,
) -> Result<MergeRequest, CreateMrError> {
    let MrRequest {
        base,
        title,
        linear_ids,
        composer_text,
    } = req;
    check_name("base branch", base)?;
    if title.trim().is_empty() {
        return invalid("title", "empty");
    }
    if let Some(bad) = linear_ids.iter().find(|i| !is_issue_id(i)) {
        return invalid("issue id", &redact(bad));
    }
    let policy = Policy {
        default_branch: repo.default_branch.clone(),
        direct_commits_allowed: repo.allow_direct_commits,
        remote: None,
    };
    let path = repo.path.as_path();
    let snap = current(git, path)?;
    if let Some(no) = refusal(&snap, &policy) {
        return Err(no);
    }
    let HeadState::OnBranch { name: branch } = snap.head.clone() else {
        return Err(Error::NotOffered(snap.head));
    };
    if branch == base {
        return invalid("base branch", "it is the branch being merged");
    }
    if policy.push_needs_confirm(&snap.head) && !gate.confirmed {
        return Err(Error::ConfirmRequired);
    }
    let remote = super::forge_remote(git, path, &policy.default_branch);
    if !remotes(git, path)?.contains(&remote) {
        return Err(Error::NoRemote);
    }
    let url_of = git.run(path, &["remote", "get-url", &remote], LOCAL)?;
    let url = String::from_utf8_lossy(&url_of.stdout).trim().to_owned();
    let forge = detect(&url).ok_or_else(|| super::Error::UnknownForge(redact(&url)))?;
    let runner = runner_for(forge)?;

    if commits_ahead(git, path, &remote, base)? == 0 {
        return Err(Error::NothingToCommit(base.to_owned()));
    }

    let fresh = current(git, path)?;
    let push = OpRequest::Push {
        remote,
        confirmed: gate.confirmed,
    };
    apply(git, path, &fresh, &policy, push).map_err(Error::Push)?;

    if let Some(mr) = mr_for_branch(git, runner_for, path, &branch)?.filter(is_live) {
        return Ok(mr);
    }
    let title = title_with_ids(linear_ids, title);
    let body = body_with_refs(composer_text, linear_ids);
    let argv = match forge {
        Forge::GitLab => gitlab::create_argv(&branch, base, &title, &body),
        Forge::GitHub => github::create_argv(&branch, base, &title, &body),
    };
    runner.run(path, &argv, CREATE)?;
    mr_for_branch(git, runner_for, path, &branch)?
        .filter(is_live)
        .ok_or(Error::NotFound)
}

#[cfg(test)]
mod tests;
