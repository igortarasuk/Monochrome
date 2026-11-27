use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::ops::{self, HOOKS, LOCAL};
use crate::parse::ParseError;
use crate::run::{Git, GitError};

pub const DIR: &str = ".monochrome-worktrees";

pub const EXCLUDE_LINE: &str = "/.monochrome-worktrees/";

pub fn is_worktree_path(rel: &Path) -> bool {
    rel.components().next() == Some(std::path::Component::Normal(OsStr::new(DIR)))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: Option<String>,
    pub prunable: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Branch {
    New { name: String, from: String },
    Existing(String),
    Detached(String),
}

#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    #[error("branch {branch:?} is checked out at {}", at.display())]
    CheckedOut { branch: String, at: PathBuf },
    #[error("branch {0:?} already exists")]
    BranchExists(String),
    #[error("{} already exists", .0.display())]
    PathExists(PathBuf),
    #[error("{} is a missing registered worktree", .0.display())]
    Missing(PathBuf),
    #[error("{} has changed or untracked files", .0.display())]
    Dirty(PathBuf),
    #[error("{} is locked: {reason}", path.display())]
    Locked { path: PathBuf, reason: String },
    #[error("{} is not a worktree", .0.display())]
    NotAWorktree(PathBuf),
    #[error("{} is the main checkout", .0.display())]
    Main(PathBuf),
    #[error("unknown revision {0:?}")]
    BadRevision(String),
    #[error("invalid {what}: {reason}")]
    Invalid { what: &'static str, reason: String },
    #[error("{0}; worktree removed again")]
    Undone(Box<WorktreeError>),
    #[error("{cause}; left at {}: {why}", path.display())]
    LeftBehind {
        cause: Box<WorktreeError>,
        path: PathBuf,
        why: String,
    },
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error(transparent)]
    Git(GitError),
}

impl From<GitError> for WorktreeError {
    fn from(e: GitError) -> Self {
        Self::Git(e)
    }
}

type Result<T> = std::result::Result<T, WorktreeError>;

pub fn parse_list(raw: &[u8]) -> std::result::Result<Vec<Worktree>, ParseError> {
    let mut out = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in raw.split(|b| *b == 0) {
        if line.is_empty() {
            out.extend(cur.take());
            continue;
        }
        let (key, value) = match line.iter().position(|b| *b == b' ') {
            Some(i) => (&line[..i], Some(&line[i + 1..])),
            None => (line, None),
        };
        if key == b"worktree" {
            out.extend(cur.take());
            let path = value.ok_or(ParseError::Truncated {
                what: "worktree path",
            })?;
            cur = Some(Worktree {
                path: PathBuf::from(OsStr::from_bytes(path)),
                ..Worktree::default()
            });
            continue;
        }
        let w = cur.as_mut().ok_or_else(|| ParseError::Unknown {
            what: "worktree line before its path",
            value: crate::parse::text(line),
        })?;
        let text = || value.map(crate::parse::text).unwrap_or_default();
        match key {
            b"HEAD" => w.head = Some(text()),
            b"branch" => {
                let full = text();
                let short = full.strip_prefix("refs/heads/").unwrap_or(&full);
                w.branch = Some(short.to_owned());
            }
            b"detached" => w.detached = true,
            b"bare" => w.bare = true,
            b"locked" => w.locked = Some(text()),
            b"prunable" => w.prunable = Some(text()),
            _ => {}
        }
    }
    out.extend(cur);
    Ok(out)
}

pub fn list(git: &Git, repo: &Path) -> Result<Vec<Worktree>> {
    let argv = ["worktree", "list", "--porcelain", "-z"];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(parse_list(&out.stdout)?)
}

fn path_arg(path: &Path) -> Result<&str> {
    let bad = |reason: &str| WorktreeError::Invalid {
        what: "worktree path",
        reason: reason.to_owned(),
    };
    if !path.is_absolute() {
        return Err(bad("not absolute"));
    }
    path.to_str().ok_or_else(|| bad("not UTF-8"))
}

fn checked(r: ops::Result<()>) -> Result<()> {
    r.map_err(|e| match e {
        ops::Error::Git(g) => WorktreeError::Git(g),
        other => WorktreeError::Invalid {
            what: "worktree argument",
            reason: other.to_string(),
        },
    })
}

pub fn add(git: &Git, repo: &Path, path: &Path, what: &Branch) -> Result<()> {
    let at = path_arg(path)?;
    let argv: Vec<&str> = match what {
        Branch::New { name, from } => {
            checked(ops::check_branch(git, repo, name))?;
            checked(ops::check_rev(from))?;
            vec!["worktree", "add", "--no-track", "-b", name, at, from]
        }
        Branch::Existing(name) => {
            checked(ops::check_branch(git, repo, name))?;
            vec!["worktree", "add", "--no-guess-remote", at, name]
        }
        Branch::Detached(rev) => {
            checked(ops::check_rev(rev))?;
            vec!["worktree", "add", "--detach", at, rev]
        }
    };
    let fresh = match what {
        Branch::New { name, .. } => !has_branch(git, repo, name)?,
        _ => false,
    };
    let known = list(git, repo)?.iter().any(|w| w.path == path);
    let Err(e) = git.run(repo, &argv, HOOKS) else {
        return Ok(());
    };
    let cause = classify(e, path, what);
    Err(
        match undo_add(git, repo, path, what, fresh && !known, !known) {
            Ok(false) => cause,
            Ok(true) => WorktreeError::Undone(Box::new(cause)),
            Err(why) => WorktreeError::LeftBehind {
                cause: Box::new(cause),
                path: path.to_owned(),
                why: why.to_string(),
            },
        },
    )
}

fn has_branch(git: &Git, repo: &Path, name: &str) -> Result<bool> {
    let full = format!("refs/heads/{name}");
    let argv = ["show-ref", "--verify", "--quiet", &full];
    Ok(git.run_any(repo, &argv, LOCAL, None)?.status.success())
}

fn undo_add(
    git: &Git,
    repo: &Path,
    path: &Path,
    what: &Branch,
    fresh: bool,
    new_slot: bool,
) -> Result<bool> {
    let mut undone = false;
    if new_slot && list(git, repo)?.iter().any(|w| w.path == path) {
        remove(git, repo, path, true)?;
        undone = true;
    }
    if let (Branch::New { name, .. }, true) = (what, fresh)
        && has_branch(git, repo, name)?
        && !list(git, repo)?
            .iter()
            .any(|w| w.branch.as_deref() == Some(name))
    {
        let full = format!("refs/heads/{name}");
        git.run(repo, &["update-ref", "-d", &full], LOCAL)?;
        undone = true;
    }
    Ok(undone)
}

pub fn remove(git: &Git, repo: &Path, path: &Path, force: bool) -> Result<()> {
    let at = path_arg(path)?;
    let mut argv = vec!["worktree", "remove"];
    if force {
        argv.push("--force");
    }
    argv.push(at);
    git.run(repo, &argv, LOCAL)
        .map(drop)
        .map_err(|e| classify(e, path, &Branch::Detached(String::new())))
}

pub fn changes(git: &Git, path: &Path) -> Result<usize> {
    let s = crate::snapshot::snapshot(git, path, 0).map_err(|e| match e {
        crate::snapshot::SnapshotError::Git(g) => WorktreeError::Git(g),
        crate::snapshot::SnapshotError::Parse(p) => WorktreeError::Parse(p),
        other @ crate::snapshot::SnapshotError::GitDir { .. } => WorktreeError::Invalid {
            what: "worktree",
            reason: other.to_string(),
        },
    })?;
    Ok(s.staged.len() + s.unstaged.len() + s.untracked.len() + s.conflicted.len())
}

pub fn merged(git: &Git, repo: &Path, rev: &str, onto: &str) -> Result<bool> {
    checked(ops::check_rev(rev))?;
    checked(ops::check_rev(onto))?;
    let argv = ["merge-base", "--is-ancestor", rev, onto];
    let out = git.run_any(repo, &argv, LOCAL, None)?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        code => Err(WorktreeError::Git(GitError::Failed {
            argv: argv.iter().map(|s| (*s).to_owned()).collect(),
            code,
            stderr: crate::run::redact(String::from_utf8_lossy(&out.stderr).trim()),
        })),
    }
}

pub fn on_a_branch(git: &Git, repo: &Path, rev: &str) -> Result<bool> {
    checked(ops::check_rev(rev))?;
    let argv = [
        "for-each-ref",
        "--count=1",
        "--format=%(refname)",
        "--contains",
        rev,
        "refs/heads/",
    ];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(!out.stdout.trim_ascii().is_empty())
}

fn quoted_after<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let rest = &text[text.find(marker)? + marker.len()..];
    let start = rest.find('\'')? + 1;
    let len = rest[start..].find('\'')?;
    Some(&rest[start..start + len])
}

pub(crate) fn classify(e: GitError, path: &Path, what: &Branch) -> WorktreeError {
    let GitError::Failed { stderr, .. } = &e else {
        return WorktreeError::Git(e);
    };
    let owned = || path.to_owned();
    let branch = match what {
        Branch::New { name, .. } | Branch::Existing(name) => name.clone(),
        Branch::Detached(rev) => rev.clone(),
    };
    if let Some(at) = quoted_after(stderr, "is already used by worktree at")
        .or_else(|| quoted_after(stderr, "is already checked out at"))
    {
        return WorktreeError::CheckedOut {
            branch,
            at: PathBuf::from(at),
        };
    }
    if stderr.contains("a branch named") && stderr.contains("already exists") {
        return WorktreeError::BranchExists(branch);
    }
    if stderr.contains("is a missing but already registered worktree") {
        return WorktreeError::Missing(owned());
    }
    if stderr.contains("' already exists") {
        return WorktreeError::PathExists(owned());
    }
    if stderr.contains("contains modified or untracked files") {
        return WorktreeError::Dirty(owned());
    }
    if let Some(i) = stderr.find("cannot remove a locked working tree") {
        let reason = stderr[i..]
            .split_once("lock reason: ")
            .map(|(_, r)| r.lines().next().unwrap_or_default().to_owned())
            .unwrap_or_default();
        return WorktreeError::Locked {
            path: owned(),
            reason,
        };
    }
    if stderr.contains("is a main working tree") {
        return WorktreeError::Main(owned());
    }
    if stderr.contains("is not a working tree") {
        return WorktreeError::NotAWorktree(owned());
    }
    if stderr.contains("invalid reference") {
        let rev = match what {
            Branch::New { from, .. } => from.clone(),
            _ => branch,
        };
        return WorktreeError::BadRevision(rev);
    }
    WorktreeError::Git(e)
}

#[cfg(test)]
pub(crate) mod tests;
