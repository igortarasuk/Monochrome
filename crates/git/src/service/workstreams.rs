use std::time::Duration;

use mono_core::domain::{Repo, Stage, Task, Workstream, WorkstreamId};
use mono_core::rules::branch_name;
use mono_core::store::{self, Store, workstreams};

use crate::ops::{self, OpRequest, Policy};
use crate::run::{Git, GitError};
use crate::snapshot::{SnapshotError, snapshot};
use crate::state::HeadState;
use crate::worktree::{self, WorktreeError};

const LOCAL: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("branch {0:?} already exists")]
    BranchExists(String),
    #[error("branch {0:?} belongs to a workstream already")]
    BranchOwned(String),
    #[error("the repository has no commit yet")]
    UnbornHead,
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
    #[error(transparent)]
    Op(#[from] ops::Error),
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Store(#[from] store::Error),
    #[error("workstream row refused, branch removed: {0}")]
    Row(store::Error),
    #[error(transparent)]
    Worktree(#[from] WorktreeError),
    #[error("workstream row refused ({row}); branch {branch:?} left behind: {cleanup}")]
    RowAndCleanup {
        row: store::Error,
        branch: String,
        cleanup: String,
    },
}

pub fn create_branch_for_task(
    store: &Store,
    git: &Git,
    task: &Task,
    repo: &Repo,
    name: Option<String>,
    from: Option<&str>,
) -> Result<Workstream, Error> {
    let name = name.unwrap_or_else(|| branch_name::for_task(task));
    if workstreams::by_repo_branch(store.conn(), repo.id, &name)?.is_some() {
        return Err(Error::BranchOwned(name));
    }
    let started = start(git, repo, name, from.unwrap_or(&repo.default_branch))?;
    record(store, git, repo, task, started)
}

pub fn check_new_task_branch(store: &Store, task: &Task, repo: &Repo) -> Result<String, Error> {
    let name = branch_name::for_task(task);
    match workstreams::by_repo_branch(store.conn(), repo.id, &name)? {
        Some(_) => Err(Error::BranchOwned(name)),
        None => Ok(name),
    }
}

pub fn make_task_branch(
    git: &Git,
    task: &Task,
    repo: &Repo,
    path: &std::path::Path,
    from: &str,
) -> Result<String, Error> {
    let name = branch_name::for_task(task);
    if !has_commit(git, repo)? {
        return Err(Error::UnbornHead);
    }
    if branch_exists(git, repo, &name)? {
        return Err(Error::BranchExists(name));
    }
    let what = worktree::Branch::New {
        name: name.clone(),
        from: from.to_owned(),
    };
    worktree::add(git, &repo.path, path, &what)?;
    let full = format!("refs/heads/{name}");
    let out = git.run(&repo.path, &["rev-parse", "--verify", &full], LOCAL)?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub fn undo_task_branch(
    git: &Git,
    repo: &Repo,
    path: &std::path::Path,
    name: &str,
    oid: &str,
) -> Result<(), Error> {
    worktree::remove(git, &repo.path, path, false)?;
    let full = format!("refs/heads/{name}");
    git.run(&repo.path, &["update-ref", "-d", &full, oid], LOCAL)?;
    let section = format!("branch.{name}");
    match git.run(&repo.path, &["config", "--remove-section", &section], LOCAL) {
        Ok(_) | Err(GitError::Failed { .. }) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn refuse_task_row(
    git: &Git,
    repo: &Repo,
    (path, name, oid): (&std::path::Path, &str, &str),
    row: store::Error,
) -> Error {
    match undo_task_branch(git, repo, path, name, oid) {
        Ok(()) => Error::Row(row),
        Err(cleanup) => Error::RowAndCleanup {
            row,
            branch: name.to_owned(),
            cleanup: cleanup.to_string(),
        },
    }
}

struct Started {
    name: String,
    oid: String,
    head: HeadState,
}

fn start(git: &Git, repo: &Repo, name: String, from: &str) -> Result<Started, Error> {
    if !has_commit(git, repo)? {
        return Err(Error::UnbornHead);
    }
    if branch_exists(git, repo, &name)? {
        return Err(Error::BranchExists(name));
    }
    let before = snapshot(git, &repo.path, 0)?;
    let policy = Policy {
        default_branch: repo.default_branch.clone(),
        direct_commits_allowed: repo.allow_direct_commits,
        remote: None,
    };
    let req = OpRequest::CreateBranchForTask {
        name: name.clone(),
        from: Some(from.to_owned()),
    };
    ops::apply(git, &repo.path, &before, &policy, req)?;
    let full = format!("refs/heads/{name}");
    let out = git.run(&repo.path, &["rev-parse", "--verify", &full], LOCAL)?;
    let oid = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    Ok(Started {
        name,
        oid,
        head: before.head,
    })
}

fn record(
    store: &Store,
    git: &Git,
    repo: &Repo,
    task: &Task,
    started: Started,
) -> Result<Workstream, Error> {
    let w = Workstream {
        id: WorkstreamId::new(),
        task: task.id,
        repo: repo.id,
        branch: started.name.clone(),
        merge_request: None,
        stage: Stage::Doing,
    };
    match workstreams::insert(store.conn(), &w) {
        Ok(()) => Ok(w),
        Err(row) => match undo(git, repo, &started.name, &started.oid, &started.head) {
            Ok(()) => Err(Error::Row(row)),
            Err(cleanup) => Err(Error::RowAndCleanup {
                row,
                branch: started.name,
                cleanup: cleanup.to_string(),
            }),
        },
    }
}

fn has_commit(git: &Git, repo: &Repo) -> Result<bool, GitError> {
    match git.run(
        &repo.path,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        LOCAL,
    ) {
        Ok(_) => Ok(true),
        Err(GitError::Failed { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

fn branch_exists(git: &Git, repo: &Repo, name: &str) -> Result<bool, GitError> {
    let full = format!("refs/heads/{name}");
    match git.run(
        &repo.path,
        &["show-ref", "--verify", "--quiet", &full],
        LOCAL,
    ) {
        Ok(_) => Ok(true),
        Err(GitError::Failed { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

fn undo(git: &Git, repo: &Repo, name: &str, oid: &str, head: &HeadState) -> Result<(), GitError> {
    let back: Vec<&str> = match head {
        HeadState::OnBranch { name } => vec!["switch", "--no-guess", name],
        HeadState::Detached { commit } => vec!["switch", "--detach", commit],
        _ => vec![],
    };
    if !back.is_empty() {
        git.run(&repo.path, &back, LOCAL)?;
    }
    let full = format!("refs/heads/{name}");
    git.run(&repo.path, &["update-ref", "-d", &full, oid], LOCAL)?;
    let section = format!("branch.{name}");
    match git.run(&repo.path, &["config", "--remove-section", &section], LOCAL) {
        Ok(_) | Err(GitError::Failed { .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests;
