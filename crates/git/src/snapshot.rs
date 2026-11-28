use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::parse::{
    self,
    head::{read_head_state, resume_candidate},
    status::{Status, parse_status_v2},
};
use crate::run::{Git, GitError};
use crate::state::{HeadState, SequenceKind, Snapshot};

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Parse(#[from] parse::ParseError),
    #[error("cannot resolve git dir of {path}: {source}")]
    GitDir {
        path: PathBuf,
        source: std::io::Error,
    },
}

pub fn git_dir(repo: &Path) -> Result<PathBuf, SnapshotError> {
    let dot = repo.join(".git");
    let err = |source| SnapshotError::GitDir {
        path: repo.to_owned(),
        source,
    };
    if dot.is_dir() {
        return Ok(dot);
    }
    let text = std::fs::read_to_string(&dot).map_err(err)?;
    let target = text.trim().strip_prefix("gitdir:").map(str::trim);
    let target = target.ok_or_else(|| {
        err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "no gitdir: line",
        ))
    })?;
    Ok(repo.join(target))
}

pub fn common_dir(git_dir: &Path) -> PathBuf {
    match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(t) => git_dir.join(t.trim()),
        Err(_) => git_dir.to_owned(),
    }
}

pub fn snapshot(git: &Git, repo: &Path, generation: u64) -> Result<Snapshot, SnapshotError> {
    let out = git.run(
        repo,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
        ],
        TIMEOUT,
    )?;
    let mut status = parse_status_v2(&out.stdout)?;
    status
        .untracked
        .retain(|p| !crate::worktree::is_worktree_path(Path::new(p)));
    let head = head_state(git, repo)?;
    let mut s = compose(generation, head, status);
    s.stamps = stamps(repo, &s);
    Ok(s)
}

pub(crate) fn stamp(repo: &Path, path: &str) -> String {
    let Ok(meta) = std::fs::symlink_metadata(repo.join(path)) else {
        return "gone".into();
    };
    let nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{}:{nanos}", meta.len())
}

fn stamps(repo: &Path, s: &Snapshot) -> std::collections::BTreeMap<String, String> {
    let paths = s.unstaged.iter().map(|c| &c.path).chain(&s.untracked);
    paths.map(|p| (p.clone(), stamp(repo, p))).collect()
}

pub fn head_state(git: &Git, repo: &Path) -> Result<HeadState, SnapshotError> {
    let dir = git_dir(repo)?;
    let head = read_head_state(&dir)?;
    let HeadState::Sequencing { kind, .. } = head else {
        return Ok(head);
    };
    let resumable = match resume_candidate(&dir)? {
        Some(c) if kind != SequenceKind::Unknown => {
            closed_by_hand(git, repo, kind, &c.safety, &c.pick)
        }
        _ => false,
    };
    Ok(HeadState::Sequencing { kind, resumable })
}

fn closed_by_hand(git: &Git, repo: &Path, kind: SequenceKind, safety: &str, pick: &str) -> bool {
    let format = "--format=%H%x00%P%x00%an%x00%ae%x00%ad%x00%B%x1e";
    let Ok(out) = git.run(
        repo,
        &["show", "-s", "--date=raw", format, "HEAD", pick],
        TIMEOUT,
    ) else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut records = text.split('\x1e').map(|r| r.trim_start_matches('\n'));
    let (Some(head), Some(todo)) = (records.next(), records.next()) else {
        return false;
    };
    let head: Vec<&str> = head.split('\0').collect();
    let todo: Vec<&str> = todo.split('\0').collect();
    if head.len() < 6 || todo.len() < 6 {
        return false;
    }
    if head[1].split_whitespace().next() != Some(safety) {
        return false;
    }
    match kind {
        SequenceKind::CherryPick => head[2..5] == todo[2..5],
        SequenceKind::Revert => head[5].contains(&format!("This reverts commit {}", todo[0])),
        SequenceKind::Unknown => false,
    }
}

fn compose(generation: u64, head: HeadState, status: Status) -> Snapshot {
    let gone = status.branch.upstream_gone;
    let upstream = status.branch.upstream.clone();
    Snapshot {
        generation,
        head,
        staged: status.staged,
        unstaged: status.unstaged,
        untracked: status.untracked,
        conflicted: status.conflicted,
        ahead: if gone { 0 } else { status.branch.ahead },
        behind: if gone { 0 } else { status.branch.behind },
        upstream_gone: gone,
        upstream,
        stamps: std::collections::BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_follows_size_and_gone_files() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("f");
        assert_eq!(stamp(d.path(), "f"), "gone");
        std::fs::write(&f, "ab").unwrap();
        let first = stamp(d.path(), "f");
        assert!(first.starts_with("2:"), "{first}");
        std::fs::write(&f, "abc").unwrap();
        assert_ne!(stamp(d.path(), "f"), first);
    }

    #[test]
    fn a_dot_git_file_without_a_gitdir_line_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(".git"), "nonsense\n").unwrap();
        assert!(git_dir(d.path()).is_err());
    }

    fn composed(fixture: &str) -> Snapshot {
        let status = parse_status_v2(&crate::parse::fixture(fixture)).unwrap();
        compose(
            1,
            HeadState::OnBranch {
                name: "main".into(),
            },
            status,
        )
    }

    #[test]
    fn conflict_kinds_come_from_the_status_fixture() {
        use crate::state::ConflictKind::*;
        let s = composed("status-v2.txt");
        let got: Vec<_> = s
            .conflicted
            .iter()
            .map(|c| (c.path.as_str(), c.kind))
            .collect();
        assert_eq!(
            got,
            [
                ("both-added.txt", AddedByBoth),
                ("f1.txt", BothModified),
                ("f2.txt", DeletedByThem)
            ]
        );
        assert!(!s.upstream_gone);
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
    }

    #[test]
    fn gone_upstream_sets_flag_and_zeroes_counts() {
        let s = composed("status-v2-gone-upstream.txt");
        assert!(s.upstream_gone);
        assert!(s.upstream.is_some(), "the configured upstream is kept");
        assert_eq!((s.ahead, s.behind), (0, 0));
    }

    #[test]
    fn git_dir_follows_pointer_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(".git"), "gitdir: ../elsewhere/wt\n").unwrap();
        assert_eq!(git_dir(d.path()).unwrap(), d.path().join("../elsewhere/wt"));
    }

    #[test]
    fn git_dir_plain() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join(".git")).unwrap();
        assert_eq!(git_dir(d.path()).unwrap(), d.path().join(".git"));
    }

    #[test]
    fn common_dir_follows_commondir_file() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(common_dir(d.path()), d.path());
        std::fs::write(d.path().join("commondir"), "../..\n").unwrap();
        assert_eq!(common_dir(d.path()), d.path().join("../.."));
    }

    #[test]
    fn git_dir_missing_is_error() {
        let d = tempfile::tempdir().unwrap();
        assert!(git_dir(d.path()).is_err());
    }
}
