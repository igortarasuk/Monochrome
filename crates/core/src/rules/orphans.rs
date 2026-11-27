use std::collections::HashSet;

use time::OffsetDateTime;

use crate::domain::{RepoId, Workstream};
use crate::store::{Result, Store, workstreams};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchOnDisk {
    pub name: String,
    pub last_commit: OffsetDateTime,
    pub merged_into_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Orphan {
    pub branch: String,
    pub merged: bool,
    pub last_commit: OffsetDateTime,
}

pub fn orphans(
    repo: RepoId,
    branches: &[BranchOnDisk],
    default_branch: &str,
    workstreams: &[Workstream],
) -> Vec<Orphan> {
    let owned: HashSet<&str> = workstreams
        .iter()
        .filter(|w| w.repo == repo)
        .map(|w| w.branch.as_str())
        .collect();
    let candidates = branches
        .iter()
        .filter(|b| b.name != default_branch && !owned.contains(b.name.as_str()));
    newest_first(candidates)
}

pub fn in_repo(
    store: &Store,
    repo: RepoId,
    branches: &[BranchOnDisk],
    default_branch: &str,
) -> Result<Vec<Orphan>> {
    let owned = workstreams::for_repo(store.conn(), repo)?;
    Ok(orphans(repo, branches, default_branch, &owned))
}

fn newest_first<'a>(branches: impl Iterator<Item = &'a BranchOnDisk>) -> Vec<Orphan> {
    let mut seen = HashSet::new();
    let mut out: Vec<Orphan> = branches
        .filter(|b| seen.insert(b.name.as_str()))
        .map(|b| Orphan {
            branch: b.name.clone(),
            merged: b.merged_into_default,
            last_commit: b.last_commit,
        })
        .collect();
    out.sort_by(|a, b| {
        b.last_commit
            .cmp(&a.last_commit)
            .then_with(|| a.branch.cmp(&b.branch))
    });
    out
}

#[cfg(test)]
mod tests;
