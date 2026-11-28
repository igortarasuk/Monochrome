use std::io::Write;
use std::path::Path;
use std::time::Duration;

use crate::limit::{self, TooLarge};
use crate::parse::ParseError;
use crate::parse::blame::{BlameLine, parse_blame};
use crate::parse::stash::{Stash, parse_stash_list, stash_ref};
use crate::run::{Git, GitError, HOOKS, LOCAL, NETWORK};
use crate::snapshot::{SnapshotError, head_state, snapshot};
use crate::state::{ChangeKind, Conflict, HeadState, Op, Snapshot};
use crate::sync::is_ancestor;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpRequest {
    Commit { message: String },
    Stage { paths: Vec<String> },
    Unstage { paths: Vec<String> },
    Discard { paths: Vec<String> },
    DiscardAll { paths: Vec<String> },
    Amend { message: String },
    StagePatch { patch: Vec<u8> },
    UnstagePatch { patch: Vec<u8> },
    DeleteMergedBranch { name: String, oid: String },
    Push { remote: String, confirmed: bool },
    Pull { remote: Option<String> },
    Fetch,
    CreateBranchForTask { name: String, from: Option<String> },
    SwitchBranch { name: String },
    Checkout { target: String },
    RebaseContinue,
    RebaseSkip,
    RebaseAbort,
    MergeContinue,
    MergeAbort,
    AmAbort,
    CherryPickContinue,
    CherryPickAbort,
    RevertContinue,
    RevertAbort,
    BisectReset,
    ResolveConflicts,
    FastForward { to: String },
    CherryPick { oids: Vec<String> },
}

impl OpRequest {
    pub fn op(&self) -> Op {
        match self {
            Self::Commit { .. } => Op::Commit,
            Self::Stage { .. } | Self::StagePatch { .. } => Op::Stage,
            Self::Unstage { .. } | Self::UnstagePatch { .. } => Op::Unstage,
            Self::Discard { .. } | Self::DiscardAll { .. } => Op::Discard,
            Self::Amend { .. } => Op::Amend,
            Self::DeleteMergedBranch { .. } => Op::DeleteBranch,
            Self::Push { .. } => Op::Push,
            Self::Pull { .. } => Op::Pull,
            Self::Fetch => Op::Fetch,
            Self::CreateBranchForTask { .. } => Op::CreateBranchForTask,
            Self::SwitchBranch { .. } => Op::SwitchBranch,
            Self::Checkout { .. } => Op::Checkout,
            Self::RebaseContinue => Op::RebaseContinue,
            Self::RebaseSkip => Op::RebaseSkip,
            Self::RebaseAbort => Op::RebaseAbort,
            Self::MergeContinue => Op::MergeContinue,
            Self::MergeAbort => Op::MergeAbort,
            Self::AmAbort => Op::AmAbort,
            Self::CherryPickContinue => Op::CherryPickContinue,
            Self::CherryPickAbort => Op::CherryPickAbort,
            Self::RevertContinue => Op::RevertContinue,
            Self::RevertAbort => Op::RevertAbort,
            Self::BisectReset => Op::BisectReset,
            Self::ResolveConflicts => Op::ResolveConflicts,
            Self::FastForward { .. } | Self::CherryPick { .. } => Op::Sync,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub default_branch: String,
    pub direct_commits_allowed: bool,
    pub remote: Option<String>,
}

impl Policy {
    fn on_default(&self, head: &HeadState) -> bool {
        matches!(head, HeadState::OnBranch { name } if *name == self.default_branch)
    }

    pub fn allowed(&self, snapshot: &Snapshot) -> Vec<Op> {
        snapshot.allowed(self.on_default(&snapshot.head), self.direct_commits_allowed)
    }

    pub fn lands_on_default(&self, head: &HeadState) -> bool {
        match head {
            HeadState::Rebasing {
                head_name: Some(h), ..
            } => *h == self.default_branch,
            HeadState::Merging { into } => *into == self.default_branch,
            _ => false,
        }
    }

    pub fn push_needs_confirm(&self, head: &HeadState) -> bool {
        self.on_default(head)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpOutcome {
    Done,
    Conflicted(Vec<Conflict>),
    Skipped(Vec<String>),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{op:?} is not allowed while HEAD is {head:?}")]
    NotAllowed { op: Op, head: HeadState },
    #[error("invalid {what}: {reason}")]
    Invalid { what: &'static str, reason: String },
    #[error("stash@{{{index}}} is no longer {expected}")]
    StaleStash { index: u32, expected: String },
    #[error("push needs the engineer's confirmation")]
    ConfirmRequired,
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    TooLarge(#[from] TooLarge),
    #[error(transparent)]
    State(#[from] SnapshotError),
    #[error(transparent)]
    Head(#[from] ParseError),
    #[error("temp file: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn apply(
    git: &Git,
    repo: &Path,
    snapshot: &Snapshot,
    policy: &Policy,
    req: &OpRequest,
) -> Result<OpOutcome> {
    let op = req.op();
    let live = head_state(git, repo)?;
    if live != snapshot.head {
        return Err(Error::NotAllowed { op, head: live });
    }
    if !policy.allowed(snapshot).contains(&op) {
        return Err(Error::NotAllowed {
            op,
            head: snapshot.head.clone(),
        });
    }
    let git = &git.clone().with_env("GIT_EDITOR", "true");
    let run = |argv: &[&str], t| -> Result<OpOutcome> {
        git.run(repo, argv, t)?;
        Ok(OpOutcome::Done)
    };
    match req {
        OpRequest::Commit { message } => commit(git, repo, message, false),
        OpRequest::Amend { message } => {
            if !policy.on_default(&snapshot.head)
                && let Some(why) = amend_refusal(git, repo, policy)
            {
                return invalid("amend", &why);
            }
            commit(git, repo, message, true)
        }
        OpRequest::Discard { paths } => discard(git, repo, snapshot, paths, false),
        OpRequest::DiscardAll { paths } => discard(git, repo, snapshot, paths, true),
        OpRequest::Stage { paths } => {
            check_paths(paths)?;
            let paths = with_origins(snapshot, paths);
            let mut argv = vec!["--literal-pathspecs", "add", "-A", "--"];
            argv.extend(paths.iter().map(String::as_str));
            run(&argv, LOCAL)
        }
        OpRequest::Unstage { paths } => {
            check_paths(paths)?;
            let paths = with_origins(snapshot, paths);
            let mut argv = vec!["--literal-pathspecs", "reset", "-q", "--"];
            argv.extend(paths.iter().map(String::as_str));
            run(&argv, LOCAL)
        }
        OpRequest::StagePatch { patch } => apply_patch(git, repo, patch, false),
        OpRequest::UnstagePatch { patch } => apply_patch(git, repo, patch, true),
        OpRequest::DeleteMergedBranch { name, oid } => {
            check_branch(git, repo, name)?;
            check_oid(oid)?;
            if matches!(&snapshot.head, HeadState::OnBranch { name: cur } if cur == name) {
                return invalid("branch", "it is checked out");
            }
            if let Some(at) = held_by_worktree(git, repo, name)? {
                return Err(Error::Invalid {
                    what: "branch",
                    reason: format!("it is checked out at {}", at.display()),
                });
            }
            if *name == policy.default_branch {
                return invalid("branch", "it is the default branch");
            }
            let merged =
                crate::read::merged_into(git, repo, &policy.default_branch).map_err(|e| {
                    Error::Invalid {
                        what: "branch",
                        reason: format!("cannot tell whether it is merged: {e}"),
                    }
                })?;
            if !merged.contains(name) {
                return Err(Error::Invalid {
                    what: "branch",
                    reason: format!("{name:?} is not merged into {:?}", policy.default_branch),
                });
            }
            delete_branch(git, repo, name, oid)?;
            Ok(OpOutcome::Done)
        }
        OpRequest::Push { remote, confirmed } => {
            check_remote(remote)?;
            if policy.push_needs_confirm(&snapshot.head) && !confirmed {
                return Err(Error::ConfirmRequired);
            }
            run(&["push", "--set-upstream", remote, "HEAD"], NETWORK)
        }
        OpRequest::Pull { remote } => match remote {
            Some(r) => {
                check_remote(r)?;
                run(&["pull", "--ff-only", r], NETWORK)
            }
            None => run(&["pull", "--ff-only"], NETWORK),
        },
        OpRequest::Fetch => run(&["fetch", "--all", "--prune"], NETWORK),
        OpRequest::CreateBranchForTask { name, from } => {
            check_branch(git, repo, name)?;
            match from {
                Some(f) => {
                    check_rev(f)?;
                    run(&["switch", "-c", name, f], LOCAL)
                }
                None => run(&["switch", "-c", name], LOCAL),
            }
        }
        OpRequest::SwitchBranch { name } => {
            check_branch(git, repo, name)?;
            run(&["switch", "--no-guess", name], LOCAL)
        }
        OpRequest::Checkout { target } => {
            check_rev(target)?;
            run(&["checkout", target, "--"], LOCAL)
        }
        OpRequest::RebaseContinue => stepping(
            git,
            repo,
            &["-c", "core.editor=true", "rebase", "--continue"],
        ),
        OpRequest::RebaseSkip => {
            stepping(git, repo, &["-c", "core.editor=true", "rebase", "--skip"])
        }
        OpRequest::RebaseAbort => run(&["rebase", "--abort"], LOCAL),
        OpRequest::MergeContinue => stepping(
            git,
            repo,
            &["-c", "core.editor=true", "merge", "--continue"],
        ),
        OpRequest::MergeAbort => run(&["merge", "--abort"], LOCAL),
        OpRequest::AmAbort => run(&["am", "--abort"], LOCAL),
        OpRequest::CherryPickContinue => stepping(
            git,
            repo,
            &["-c", "core.editor=true", "cherry-pick", "--continue"],
        ),
        OpRequest::RevertContinue => stepping(
            git,
            repo,
            &["-c", "core.editor=true", "revert", "--continue"],
        ),
        OpRequest::CherryPickAbort => run(&["cherry-pick", "--abort"], LOCAL),
        OpRequest::RevertAbort => run(&["revert", "--abort"], LOCAL),
        OpRequest::BisectReset => run(&["bisect", "reset"], LOCAL),
        OpRequest::ResolveConflicts => Ok(OpOutcome::Conflicted(snapshot.conflicted.clone())),
        OpRequest::FastForward { to } => {
            check_oid(to)?;
            run(&ff_argv(to), HOOKS)
        }
        OpRequest::CherryPick { oids } => {
            if oids.is_empty() {
                return invalid("commits", "none given");
            }
            oids.iter().try_for_each(|o| check_oid(o))?;
            pick(git, repo, &pick_argv(oids), oids.len())
        }
    }
}

fn commit(git: &Git, repo: &Path, message: &str, amend: bool) -> Result<OpOutcome> {
    if message.trim().is_empty() {
        return invalid("commit message", "empty");
    }
    let mut f = tempfile::NamedTempFile::new()?;
    f.write_all(message.as_bytes())?;
    f.flush()?;
    let path = f.path().to_str().ok_or_else(|| Error::Invalid {
        what: "commit message file",
        reason: "temp path is not UTF-8".into(),
    })?;
    let mut argv = vec!["commit"];
    if amend {
        argv.push("--amend");
    }
    argv.extend(["-F", path]);
    git.run(repo, &argv, HOOKS)?;
    Ok(OpOutcome::Done)
}

pub fn fetch(
    git: &Git,
    repo: &Path,
    remote: &str,
    timeout: Duration,
) -> std::result::Result<(), GitError> {
    git.run(repo, &["fetch", "--quiet", "--no-tags", remote], timeout)
        .map(drop)
}

/// Creates `name` and switches to it: from `from` without tracking it, or from HEAD.
pub fn switch_new(
    git: &Git,
    repo: &Path,
    name: &str,
    from: Option<&str>,
) -> std::result::Result<(), GitError> {
    let mut argv = vec!["switch"];
    if from.is_some() {
        argv.push("--no-track");
    }
    argv.extend(["-c", name]);
    argv.extend(from);
    git.run(repo, &argv, LOCAL).map(drop)
}

pub fn force_branch(
    git: &Git,
    repo: &Path,
    name: &str,
    to: &str,
) -> std::result::Result<(), GitError> {
    git.run(repo, &["branch", "-f", name, to], LOCAL).map(drop)
}

pub fn delete_branch(
    git: &Git,
    repo: &Path,
    name: &str,
    oid: &str,
) -> std::result::Result<(), GitError> {
    let full = format!("refs/heads/{name}");
    git.run(repo, &["update-ref", "-d", &full, oid], LOCAL)?;
    let section = format!("branch.{name}");
    match git.run(repo, &["config", "--remove-section", &section], LOCAL) {
        Ok(_) | Err(GitError::Failed { .. }) => {}
        Err(e) => tracing::warn!(
            branch = name,
            "branch deleted, its config section stays: {e}"
        ),
    }
    Ok(())
}

fn has_commit(git: &Git, repo: &Path, rev: &str) -> std::result::Result<bool, String> {
    let target = format!("{rev}^{{commit}}");
    let argv = ["rev-parse", "--verify", "--quiet", target.as_str()];
    let out = git
        .run_any(repo, &argv, LOCAL, None)
        .map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
    }
}

fn published_on(git: &Git, repo: &Path) -> std::result::Result<Option<String>, String> {
    let read = |argv: &[&str]| {
        let out = git
            .run_any(repo, argv, LOCAL, None)
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        match out.status.code() {
            Some(0) => Ok(Some(text)),
            Some(1) => Ok(None),
            _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
        }
    };
    let Some(branch) = read(&["symbolic-ref", "--short", "-q", "HEAD"])? else {
        return Err("HEAD is not on a branch".to_owned());
    };
    let key = format!("branch.{branch}.merge");
    if read(&["config", "--get", &key])?.is_none() {
        return Ok(None);
    }
    if !is_ancestor(git, repo, "HEAD", "@{u}").map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let name = read(&["rev-parse", "--abbrev-ref", "@{u}"])?;
    Ok(Some(name.unwrap_or_else(|| "its upstream".to_owned())))
}

fn amend_refusal(git: &Git, repo: &Path, policy: &Policy) -> Option<String> {
    let cannot = |why: String| format!("cannot tell whether the commit is published: {why}");
    match published_on(git, repo) {
        Err(why) => return Some(cannot(why)),
        Ok(Some(up)) => {
            return Some(format!(
                "HEAD is already pushed to {up}; amending rewrites published history"
            ));
        }
        Ok(None) => {}
    }
    let default = &policy.default_branch;
    let mut bases = vec![default.clone()];
    if let Some(remote) = crate::base::remote_for(git, repo, default) {
        bases.push(format!("{remote}/{default}"));
    }
    for base in bases {
        match has_commit(git, repo, &base) {
            Err(why) => return Some(cannot(why)),
            Ok(false) => continue,
            Ok(true) => {}
        }
        match is_ancestor(git, repo, "HEAD", &base) {
            Err(why) => return Some(cannot(why.to_string())),
            Ok(true) => {
                return Some(format!(
                    "the branch has no commit of its own: HEAD is already on {base}"
                ));
            }
            Ok(false) => {}
        }
    }
    None
}

pub fn push_refused_by_server(stderr: &str, branch: &str) -> bool {
    const GITLAB_PROTECTED: &str =
        "remote: GitLab: You are not allowed to push code to protected branches";
    let lines: Vec<&str> = stderr.lines().map(str::trim).collect();
    let has = |f: &dyn Fn(&str) -> bool| lines.iter().any(|l| f(l));
    let rejects_branch = |line: &str| {
        line.starts_with("! [remote rejected]")
            && line
                .split_once("-> ")
                .map(|(_, t)| t.split_whitespace().next().unwrap_or(""))
                .map(|t| t.strip_prefix("refs/heads/").unwrap_or(t))
                == Some(branch)
    };
    let gitlab = has(&|l| l.starts_with(GITLAB_PROTECTED))
        && has(&|l| rejects_branch(l) && l.contains("hook declined"));
    let github_protected =
        has(&|l| rejects_branch(l) && l.to_ascii_lowercase().contains("protected branch"));
    let denied = has(&|l| l.starts_with("remote: Permission to") && l.contains(" denied to "))
        && has(&|l| l.contains("The requested URL returned error: 403"));
    gitlab || github_protected || denied
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Throw {
    Restore,
    Delete,
    Unadd,
}

fn throw_of(s: &Snapshot, path: &str) -> std::result::Result<Throw, String> {
    if s.conflicted.iter().any(|c| c.path == path) {
        return Err(format!("{path} is conflicted: resolve it first"));
    }
    if path.ends_with('/') {
        return Err(format!(
            "{path} is a repository of its own: discard it by hand"
        ));
    }
    if s.untracked.iter().any(|p| p == path) {
        return Ok(Throw::Delete);
    }
    if let Some(c) = s.unstaged.iter().find(|c| c.path == path) {
        return Ok(if c.kind == ChangeKind::Added {
            Throw::Unadd
        } else {
            Throw::Restore
        });
    }
    if s.staged.iter().any(|c| c.path == path) {
        return Err(format!("{path} has only staged changes: unstage it first"));
    }
    Err(format!("{path} has no change to discard"))
}

fn discard(
    git: &Git,
    repo: &Path,
    snapshot: &Snapshot,
    paths: &[String],
    skip: bool,
) -> Result<OpOutcome> {
    check_paths(paths)?;
    let live = crate::snapshot::snapshot(git, repo, 0)?;
    let (mut restore, mut delete, mut unadd) = (Vec::new(), Vec::new(), Vec::new());
    let mut skipped: Vec<String> = Vec::new();
    for p in paths {
        let why = match throw_of(snapshot, p) {
            Ok(was)
                if throw_of(&live, p) == Ok(was)
                    && live.stamps.get(p) == snapshot.stamps.get(p) =>
            {
                match was {
                    Throw::Restore => restore.push(p.as_str()),
                    Throw::Delete => delete.push(p.as_str()),
                    Throw::Unadd => unadd.push(p.as_str()),
                }
                continue;
            }
            Ok(_) => format!("{p} changed since it was read: look again"),
            Err(reason) => reason,
        };
        if !skip {
            return invalid("discard", &why);
        }
        skipped.push(p.clone());
    }
    let subs = submodules_among(git, repo, &restore)?;
    if let Some(p) = subs.first().filter(|_| !skip) {
        return invalid(
            "discard",
            &format!("{p} is a submodule: discard it by hand"),
        );
    }
    restore.retain(|p| !subs.contains(p));
    skipped.extend(subs.iter().map(|p| (*p).to_owned()));
    if !restore.is_empty() {
        let mut argv = vec!["--literal-pathspecs", "checkout", "-q", "--"];
        argv.extend(&restore);
        git.run(repo, &argv, LOCAL)?;
    }
    if !unadd.is_empty() {
        let mut argv = vec!["--literal-pathspecs", "rm", "-f", "-q", "--"];
        argv.extend(&unadd);
        git.run(repo, &argv, LOCAL)?;
    }
    if !delete.is_empty() {
        let mut argv = vec!["--literal-pathspecs", "clean", "-f", "-q", "--"];
        argv.extend(&delete);
        git.run(repo, &argv, LOCAL)?;
    }
    Ok(if skipped.is_empty() {
        OpOutcome::Done
    } else {
        OpOutcome::Skipped(skipped)
    })
}

fn submodules_among<'a>(git: &Git, repo: &Path, paths: &[&'a str]) -> Result<Vec<&'a str>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let mut argv = vec!["--literal-pathspecs", "ls-files", "-s", "-z", "--"];
    argv.extend(paths);
    let out = git.run(repo, &argv, LOCAL)?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(submodules_in(&text, paths))
}

fn submodules_in<'a>(listing: &str, paths: &[&'a str]) -> Vec<&'a str> {
    listing
        .split('\0')
        .filter_map(|rec| rec.strip_prefix("160000 ")?.split_once('\t'))
        .filter_map(|(_, name)| paths.iter().copied().find(|p| *p == name))
        .collect()
}

fn ff_argv(to: &str) -> Vec<&str> {
    vec!["merge", "--ff-only", "--no-edit", to]
}

fn pick_argv(oids: &[String]) -> Vec<&str> {
    let mut argv = vec!["-c", "core.editor=true", "cherry-pick", "--empty=drop"];
    argv.extend(oids.iter().map(String::as_str));
    argv
}

pub fn sync_argv(req: &OpRequest) -> Option<Vec<String>> {
    let argv = match req {
        OpRequest::FastForward { to } => ff_argv(to),
        OpRequest::CherryPick { oids } => pick_argv(oids),
        _ => return None,
    };
    Some(argv.into_iter().map(str::to_owned).collect())
}

fn pick_head(git: &Git, repo: &Path) -> bool {
    let argv = ["rev-parse", "-q", "--verify", "CHERRY_PICK_HEAD"];
    git.run_any(repo, &argv, LOCAL, None)
        .is_ok_and(|o| o.status.success())
}

fn pick(git: &Git, repo: &Path, argv: &[&str], picks: usize) -> Result<OpOutcome> {
    let skip = ["-c", "core.editor=true", "cherry-pick", "--skip"];
    let mut ran = git.run(repo, argv, HOOKS);
    for _ in 0..=picks {
        let e = match ran {
            Ok(_) => return Ok(OpOutcome::Done),
            Err(e @ GitError::Failed { .. }) => e,
            Err(e) => return Err(e.into()),
        };
        let Ok(s) = snapshot(git, repo, 0) else {
            return Err(e.into());
        };
        if !s.conflicted.is_empty() {
            return Ok(OpOutcome::Conflicted(s.conflicted));
        }
        let clean = s.staged.is_empty() && s.unstaged.is_empty();
        if !clean || !pick_head(git, repo) {
            return Err(e.into());
        }
        ran = git.run(repo, &skip, HOOKS);
    }
    invalid("cherry-pick", "kept stopping on empty picks")
}

fn check_oid(oid: &str) -> Result<()> {
    if !crate::read::is_full_oid(oid) {
        return invalid("commit id", "not a full object id");
    }
    Ok(())
}

fn stepping(git: &Git, repo: &Path, argv: &[&str]) -> Result<OpOutcome> {
    match git.run(repo, argv, HOOKS) {
        Ok(_) => Ok(OpOutcome::Done),
        Err(e @ GitError::Failed { .. }) => match snapshot(git, repo, 0) {
            Ok(s) if !s.conflicted.is_empty() => Ok(OpOutcome::Conflicted(s.conflicted)),
            _ => Err(e.into()),
        },
        Err(e) => Err(e.into()),
    }
}

fn apply_patch(git: &Git, repo: &Path, patch: &[u8], reverse: bool) -> Result<OpOutcome> {
    let has_hunk = patch.windows(4).any(|w| w == b"\n@@ ");
    if !patch.starts_with(b"diff --git ") || !has_hunk || patch.contains(&0) {
        return invalid("patch", "not a git diff with a hunk");
    }
    let mut f = tempfile::NamedTempFile::new()?;
    f.write_all(patch)?;
    if !patch.ends_with(b"\n") {
        f.write_all(b"\n")?;
    }
    f.flush()?;
    let file = f.path().to_str().ok_or_else(|| Error::Invalid {
        what: "patch file",
        reason: "temp path is not UTF-8".into(),
    })?;
    let mut argv = vec!["apply", "--cached", "--whitespace=nowarn"];
    if reverse {
        argv.push("--reverse");
    }
    argv.extend(["--", file]);
    git.run(repo, &argv, LOCAL)?;
    Ok(OpOutcome::Done)
}

fn with_origins(snapshot: &Snapshot, paths: &[String]) -> Vec<String> {
    let mut out = paths.to_vec();
    for c in snapshot.staged.iter().chain(&snapshot.unstaged) {
        if let Some(from) = &c.from
            && paths.contains(&c.path)
            && !out.contains(from)
        {
            out.push(from.clone());
        }
    }
    out
}

fn invalid<T>(what: &'static str, reason: &str) -> Result<T> {
    Err(Error::Invalid {
        what,
        reason: reason.into(),
    })
}

fn check_paths(paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return invalid("paths", "none given");
    }
    if paths.iter().any(|p| p.is_empty() || p.contains('\0')) {
        return invalid("paths", "empty path or NUL byte");
    }
    Ok(())
}

fn check_remote(r: &str) -> Result<()> {
    if r.is_empty() || r.starts_with('-') || r.contains(char::is_whitespace) || r.contains('\0') {
        return invalid("remote", "empty, starts with '-', or contains whitespace");
    }
    Ok(())
}

pub(crate) fn check_rev(r: &str) -> Result<()> {
    if !crate::read::is_rev(r) {
        return invalid("revision", "empty or starts with '-'");
    }
    Ok(())
}

fn held_by_worktree(git: &Git, repo: &Path, name: &str) -> Result<Option<std::path::PathBuf>> {
    let listed = crate::worktree::list(git, repo).map_err(|e| Error::Invalid {
        what: "branch",
        reason: format!("cannot list the worktrees: {e}"),
    })?;
    Ok(listed
        .into_iter()
        .find(|w| w.branch.as_deref() == Some(name) && w.prunable.is_none())
        .map(|w| w.path))
}

pub(crate) fn check_branch(git: &Git, repo: &Path, name: &str) -> Result<()> {
    if name.is_empty() || name.starts_with('-') || name.contains("@{") || name.contains('\0') {
        return invalid("branch name", "empty, starts with '-', or uses @{}");
    }
    git.run(repo, &["check-ref-format", "--branch", name], LOCAL)
        .map(|_| ())
        .map_err(|e| match e {
            GitError::Failed { .. } => Error::Invalid {
                what: "branch name",
                reason: format!("rejected by git check-ref-format: {name:?}"),
            },
            other => other.into(),
        })
}

pub fn blame(git: &Git, repo: &Path, rel_path: &str, timeout: Duration) -> Result<Vec<BlameLine>> {
    if rel_path.is_empty() || rel_path.contains('\0') {
        return invalid("path", "empty or contains a NUL byte");
    }
    let argv = [
        "--no-optional-locks",
        "blame",
        "--line-porcelain",
        "--",
        rel_path,
    ];
    let out = limit::run::<Error>(git, repo, &argv, timeout, ("the blame", limit::BLAME))?;
    Ok(parse_blame(&out.stdout)?)
}

pub fn stash_list(git: &Git, repo: &Path) -> Result<Vec<Stash>> {
    let argv = ["stash", "list", "--format=%gd%x00%H%x00%ct%x00%s"];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(parse_stash_list(&out.stdout)?)
}

pub fn stash_push(
    git: &Git,
    repo: &Path,
    message: Option<&str>,
    include_untracked: bool,
) -> Result<bool> {
    let message = message.map(str::trim).filter(|m| !m.is_empty());
    if message.is_some_and(|m| m.contains('\0')) {
        return invalid("stash message", "contains a NUL byte");
    }
    let git = &git.clone().with_env("GIT_EDITOR", "true");
    let mut argv = vec!["stash", "push"];
    if include_untracked {
        argv.push("--include-untracked");
    }
    if let Some(m) = message {
        argv.extend(["-m", m]);
    }
    let out = git.run(repo, &argv, LOCAL)?;
    let nothing = String::from_utf8_lossy(&out.stdout).contains("No local changes to save");
    Ok(!nothing)
}

pub fn stash_apply(git: &Git, repo: &Path, index: u32, oid: &str) -> Result<OpOutcome> {
    stash_step(git, repo, "apply", index, oid)
}

pub fn stash_pop(git: &Git, repo: &Path, index: u32, oid: &str) -> Result<OpOutcome> {
    stash_step(git, repo, "pop", index, oid)
}

pub fn stash_drop(git: &Git, repo: &Path, index: u32, oid: &str) -> Result<()> {
    check_stash(git, repo, index, oid)?;
    git.run(repo, &["stash", "drop", &stash_ref(index)], LOCAL)?;
    Ok(())
}

fn check_stash(git: &Git, repo: &Path, index: u32, oid: &str) -> Result<()> {
    let argv = ["rev-parse", "-q", "--verify", &stash_ref(index)];
    let out = git.run_any(repo, &argv, LOCAL, None)?;
    let found = String::from_utf8_lossy(&out.stdout);
    if out.status.success() && !oid.is_empty() && found.trim() == oid {
        return Ok(());
    }
    Err(Error::StaleStash {
        index,
        expected: oid.to_owned(),
    })
}

pub fn stash_show_stat(git: &Git, repo: &Path, index: u32) -> Result<String> {
    let name = stash_ref(index);
    let argv = [
        "stash",
        "show",
        "--stat",
        "--include-untracked",
        "--no-color",
        &name,
    ];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(stat_text(&out.stdout))
}

fn stat_text(raw: &[u8]) -> String {
    crate::run::redact(&String::from_utf8_lossy(raw))
}

fn stash_step(git: &Git, repo: &Path, verb: &str, index: u32, oid: &str) -> Result<OpOutcome> {
    if let HeadState::Rebasing { .. } | HeadState::Merging { .. } = head_state(git, repo)? {
        return invalid("stash", "HEAD is rebasing or merging");
    }
    check_stash(git, repo, index, oid)?;
    let git = &git.clone().with_env("GIT_EDITOR", "true");
    stepping(git, repo, &["stash", verb, &stash_ref(index)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Change, ChangeKind};

    fn snap(head: HeadState) -> Snapshot {
        Snapshot {
            generation: 1,
            head,
            staged: vec![Change {
                path: "a".into(),
                kind: ChangeKind::Modified,
                from: None,
            }],
            unstaged: vec![],
            untracked: vec![],
            conflicted: vec![],
            ahead: 0,
            behind: 0,
            upstream_gone: false,
            upstream: Some("origin/feat".into()),
            stamps: std::collections::BTreeMap::default(),
        }
    }

    fn policy(direct: bool) -> Policy {
        Policy {
            default_branch: "main".into(),
            direct_commits_allowed: direct,
            remote: None,
        }
    }

    fn on(name: &str) -> HeadState {
        HeadState::OnBranch { name: name.into() }
    }

    #[test]
    fn throw_of_refuses_directories_and_sorts_intent_to_add() {
        let mut s = snap(on("feat"));
        s.staged.clear();
        s.untracked = vec!["nested/".into(), "n.txt".into()];
        s.unstaged = vec![
            Change {
                path: "new.txt".into(),
                kind: ChangeKind::Added,
                from: None,
            },
            Change {
                path: "m.txt".into(),
                kind: ChangeKind::Modified,
                from: None,
            },
        ];
        assert!(throw_of(&s, "nested/").unwrap_err().contains("repository"));
        assert_eq!(throw_of(&s, "n.txt"), Ok(Throw::Delete));
        assert_eq!(throw_of(&s, "new.txt"), Ok(Throw::Unadd));
        assert_eq!(throw_of(&s, "m.txt"), Ok(Throw::Restore));
    }

    #[test]
    fn submodules_in_finds_the_gitlinks_among_the_paths() {
        let listing = "100644 aaa 0\ta.rs\x00160000 bbb 0\tvendor\x00160000 ccc 0\tlib\x00";
        assert_eq!(
            submodules_in(listing, &["a.rs", "vendor", "lib"]),
            ["vendor", "lib"]
        );
        assert!(submodules_in(listing, &["a.rs"]).is_empty());
        assert!(submodules_in("", &["vendor"]).is_empty());
    }

    #[test]
    fn push_is_offered_by_the_default_branch_rule_alone() {
        let table = [
            ("feat", false, true),
            ("feat", true, true),
            ("main", false, false),
            ("main", true, true),
        ];
        for (branch, direct, offered) in table {
            let ops = policy(direct).allowed(&snap(on(branch)));
            assert_eq!(ops.contains(&Op::Push), offered, "{branch} {direct}");
            assert_eq!(ops.contains(&Op::CreateMr), offered, "{branch} {direct}");
        }
    }

    #[test]
    fn only_a_push_from_the_default_branch_asks_for_confirmation() {
        let p = policy(true);
        assert!(p.push_needs_confirm(&on("main")));
        assert!(!p.push_needs_confirm(&on("feat")));
        assert!(!p.push_needs_confirm(&HeadState::Detached {
            commit: "c0ffee".into()
        }));
    }

    #[test]
    fn a_rebase_or_merge_of_the_default_branch_lands_on_it() {
        let p = policy(false);
        let rebasing = |h: Option<&str>| HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: h.map(Into::into),
            step: None,
            total: None,
        };
        assert!(p.lands_on_default(&rebasing(Some("main"))));
        assert!(!p.lands_on_default(&rebasing(Some("feat"))));
        assert!(!p.lands_on_default(&rebasing(None)));
        let merging = |into: &str| HeadState::Merging { into: into.into() };
        assert!(p.lands_on_default(&merging("main")));
        assert!(!p.lands_on_default(&merging("feat")));
        assert!(!p.lands_on_default(&on("main")), "on it, not landing on it");
    }

    #[test]
    fn a_stash_stat_is_kept_but_credentials_are_masked() {
        let raw = crate::parse::fixture("stash-show-stat.txt");
        assert_eq!(stat_text(&raw), String::from_utf8(raw).unwrap());
        let leaky = b" https://user:secret@example.com/x | 1 +\n";
        let shown = stat_text(leaky);
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("https://***@example.com/x"), "{shown}");
    }

    #[test]
    fn amend_refuses_when_git_cannot_tell_and_when_head_is_pushed() {
        let git = Git::locate().unwrap();
        let wait = std::time::Duration::from_secs(30);
        let dir = tempfile::tempdir().unwrap();
        let p = policy(false);
        let why = amend_refusal(&git, dir.path(), &p).unwrap();
        assert!(why.starts_with("cannot tell"), "{why}");
        let run = |cwd: &Path, argv: &[&str]| {
            git.run(cwd, argv, wait).unwrap();
        };
        let bare = dir.path().join("remote.git");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        run(
            dir.path(),
            &["init", "-q", "--bare", "-b", "main", "remote.git"],
        );
        run(&work, &["init", "-q", "-b", "main"]);
        for (k, v) in [("user.name", "t"), ("user.email", "t@example.com")] {
            run(&work, &["config", k, v]);
        }
        run(&work, &["commit", "-q", "--allow-empty", "-m", "base"]);
        run(&work, &["switch", "-q", "-c", "feat"]);
        run(&work, &["commit", "-q", "--allow-empty", "-m", "own"]);
        assert_eq!(amend_refusal(&git, &work, &p), None, "unpublished");
        run(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        run(&work, &["push", "-q", "-u", "origin", "feat"]);
        let why = amend_refusal(&git, &work, &p).unwrap();
        assert!(why.contains("already pushed to origin/feat"), "{why}");
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::push_refused_by_server;

    fn capture(name: &str) -> String {
        let path = format!(
            "{}/../../tests/fixtures/forge/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    #[test]
    fn the_captured_refusals_are_refusals_of_the_default_branch() {
        let gitlab = capture("push-refused-gitlab.txt");
        assert!(push_refused_by_server(&gitlab, "main"));
        assert!(
            !push_refused_by_server(&gitlab, "release"),
            "the rejected ref is not the one pushed"
        );
        let github = capture("push-refused-github-403.txt");
        assert!(push_refused_by_server(&github, "main"));
    }

    #[test]
    fn noise_and_other_failures_are_not_refusals() {
        let warning =
            "Warning: Permanently added 'git.example.org' (ED25519) to the list of known hosts.\n";
        assert!(!push_refused_by_server(warning, "main"));
        let ahead = " ! [rejected]        main -> main (non-fast-forward)\nerror: failed to push some refs\n";
        assert!(!push_refused_by_server(ahead, "main"));
        let route = "ssh: Could not resolve hostname git.example.org\nfatal: Could not read from remote repository.\n";
        assert!(!push_refused_by_server(route, "main"));
        assert!(!push_refused_by_server("", "main"));
    }

    #[test]
    fn a_hook_without_the_protection_line_and_a_bare_403_are_not_mode_refusals() {
        let rule = "remote: GitLab: Commit message does not match the required pattern\n\
                    To git.example.org:acme/widget.git\n\
                    ! [remote rejected] HEAD -> main (pre-receive hook declined)\n\
                    error: failed to push some refs to 'git.example.org:acme/widget.git'\n";
        assert!(!push_refused_by_server(rule, "main"));
        let gitlab = capture("push-refused-gitlab.txt");
        let without = gitlab
            .lines()
            .filter(|l| !l.starts_with("remote: GitLab:"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !push_refused_by_server(&without, "main"),
            "protection line gone"
        );
        let github = capture("push-refused-github-403.txt");
        let bare_403 = github
            .lines()
            .filter(|l| !l.starts_with("remote: Permission"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!push_refused_by_server(&bare_403, "main"), "403 alone");
        let bare_permission = github
            .lines()
            .filter(|l| !l.starts_with("fatal:"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!push_refused_by_server(&bare_permission, "main"), "no 403");
    }
}
