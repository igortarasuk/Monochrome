use std::path::Path;
use std::time::Duration;

use crate::base::{guess_default, remote_for};
use crate::run::{Git, GitError, LOCAL};
use crate::state::{Change, ChangeKind, HeadState, Snapshot};

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Committed {
    pub base: String,
    pub label: String,
    pub upstream: bool,
    pub commits: u32,
    pub changes: Vec<Change>,
}

pub fn committed(git: &Git, repo: &Path, snap: &Snapshot) -> Result<Option<Committed>, GitError> {
    if !matches!(snap.head, HeadState::OnBranch { .. }) {
        return Ok(None);
    }
    let tracked = snap.upstream.as_deref().filter(|_| !snap.upstream_gone);
    let (label, upstream) = match tracked {
        Some(_) if snap.ahead == 0 => return Ok(None),
        Some(up) => (up.to_owned(), true),
        None => {
            let default = guess_default(git, repo);
            let Some(remote) = remote_for(git, repo, &default) else {
                return Ok(None);
            };
            (format!("{remote}/{default}"), false)
        }
    };
    let against = if upstream {
        "@{upstream}".to_owned()
    } else {
        format!("refs/remotes/{label}")
    };
    let Some(base) = read(git, repo, &["merge-base", "HEAD", &against])? else {
        return Ok(None);
    };
    let range = format!("{base}..HEAD");
    let count = read(git, repo, &["rev-list", "--count", &range])?.unwrap_or_default();
    let commits: u32 = count.parse().unwrap_or(0);
    if commits == 0 {
        return Ok(None);
    }
    let changes = changes_since(git, repo, &base)?;
    Ok(Some(Committed {
        base,
        label,
        upstream,
        commits,
        changes,
    }))
}

/// Commits on any local branch between two RFC 3339 instants, newest first, with the files each
/// touched.
pub fn between(
    git: &Git,
    repo: &Path,
    since: &str,
    until: &str,
) -> Result<Vec<(String, Vec<String>)>, GitError> {
    let argv = [
        "log",
        "--branches",
        "--format=@%H",
        "--name-only",
        &format!("--since={since}"),
        &format!("--until={until}"),
    ];
    let out = git.run(repo, &argv, LOCAL)?;
    Ok(parse_between(&String::from_utf8_lossy(&out.stdout)))
}

pub fn parse_between(out: &str) -> Vec<(String, Vec<String>)> {
    let mut commits: Vec<(String, Vec<String>)> = Vec::new();
    for line in out.lines() {
        if let Some(sha) = line.strip_prefix('@') {
            commits.push((sha.to_owned(), Vec::new()));
        } else if let Some(last) = commits.last_mut()
            && !line.trim().is_empty()
        {
            last.1.push(line.trim().to_owned());
        }
    }
    commits
}

pub fn against(git: &Git, repo: &Path, rev: &str) -> Result<Vec<Change>, GitError> {
    let argv = ["merge-base", "--end-of-options", "HEAD", rev];
    let base = String::from_utf8_lossy(&git.run(repo, &argv, TIMEOUT)?.stdout)
        .trim()
        .to_owned();
    changes_since(git, repo, &base)
}

fn changes_since(git: &Git, repo: &Path, base: &str) -> Result<Vec<Change>, GitError> {
    let argv = [
        "-c",
        "core.quotePath=false",
        "--no-optional-locks",
        "diff",
        "--name-status",
        "-z",
        "-M",
        "--end-of-options",
        base,
        "HEAD",
        "--",
    ];
    let out = git.run(repo, &argv, TIMEOUT)?;
    Ok(parse_name_status(&out.stdout))
}

fn read(git: &Git, repo: &Path, argv: &[&str]) -> Result<Option<String>, GitError> {
    match git.run(repo, argv, TIMEOUT) {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            Ok((!text.is_empty()).then_some(text))
        }
        Err(GitError::Failed { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn parse_name_status(input: &[u8]) -> Vec<Change> {
    let mut words = input
        .split(|b| *b == 0)
        .map(|w| String::from_utf8_lossy(w).into_owned());
    let mut out = Vec::new();
    while let Some(status) = words.next() {
        let kind = match status.as_bytes().first() {
            Some(b'M') => ChangeKind::Modified,
            Some(b'A' | b'C') => ChangeKind::Added,
            Some(b'D') => ChangeKind::Deleted,
            Some(b'R') => ChangeKind::Renamed,
            Some(b'T') => ChangeKind::TypeChanged,
            _ => continue,
        };
        let first = words.next().unwrap_or_default();
        let (path, from) = if matches!(status.as_bytes().first(), Some(b'R' | b'C')) {
            (words.next().unwrap_or_default(), Some(first))
        } else {
            (first, None)
        };
        let from = from.filter(|_| kind == ChangeKind::Renamed);
        out.push(Change { path, kind, from });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_groups_files_under_their_commit() {
        let got = parse_between("@aaa\na.rs\nb.rs\n\n@bbb\n\n@ccc\n c.rs \n");
        assert_eq!(
            got,
            [
                ("aaa".to_owned(), vec!["a.rs".to_owned(), "b.rs".to_owned()]),
                ("bbb".to_owned(), vec![]),
                ("ccc".to_owned(), vec!["c.rs".to_owned()]),
            ]
        );
        assert!(parse_between("").is_empty());
    }

    #[test]
    fn name_status_reads_kinds_and_renames() {
        let raw = b"M\0a.txt\0A\0d.txt\0D\0gone.txt\0R100\0old.rs\0new.rs\0";
        let got: Vec<(String, ChangeKind, Option<String>)> = parse_name_status(raw)
            .into_iter()
            .map(|c| (c.path, c.kind, c.from))
            .collect();
        assert_eq!(
            got,
            [
                ("a.txt".into(), ChangeKind::Modified, None),
                ("d.txt".into(), ChangeKind::Added, None),
                ("gone.txt".into(), ChangeKind::Deleted, None),
                ("new.rs".into(), ChangeKind::Renamed, Some("old.rs".into())),
            ]
        );
        assert!(parse_name_status(b"").is_empty());
    }
}
