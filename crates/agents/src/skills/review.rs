use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use mono_core::domain::{Repo, Skill, SkillId};
use mono_core::store::skill_review::{self, Answer};
use mono_core::store::{Store, skills};
use mono_git::run::Git;

use super::Result;
use super::materialise::{DIR, render, valid_name};
use super::stale::{Entry, batch_check};

const TIMEOUT: Duration = Duration::from_secs(30);
const LIMIT: usize = 8 << 20;

pub fn head_blobs(
    git: &Git,
    repo: &Repo,
    all: &[Skill],
) -> Result<HashMap<String, Option<String>>> {
    let mut paths: Vec<&str> = all
        .iter()
        .flat_map(|k| &k.sources)
        .filter(|s| s.repo == repo.id)
        .map(|s| s.path.as_str())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.is_empty() {
        return Ok(HashMap::new());
    }
    let entries = batch_check(git, &repo.path, &paths, TIMEOUT, LIMIT)?;
    Ok(paths
        .into_iter()
        .zip(entries)
        .map(|(p, e)| {
            let blob = match e {
                Entry::Found { id, kind } if kind == "blob" => Some(id),
                _ => None,
            };
            (p.to_owned(), blob)
        })
        .collect())
}

pub(crate) fn pin(git: &Git, repo: &Repo, skill: &Skill) -> Result<Skill> {
    let at = head_blobs(git, repo, std::slice::from_ref(skill))?;
    let mut out = skill.clone();
    out.sources.retain_mut(|s| {
        if s.repo != repo.id {
            return true;
        }
        match at.get(&s.path) {
            Some(Some(id)) => {
                s.blob.clone_from(id);
                true
            }
            _ => false,
        }
    });
    Ok(out)
}

pub fn mark_reviewed(
    git: &Git,
    store: &Store,
    repo: &Repo,
    id: SkillId,
    seen: &str,
) -> Result<Answer> {
    let Some(skill) = skills::get(store.conn(), id)? else {
        return Ok(Answer::Gone);
    };
    let pinned = pin(git, repo, &skill)?;
    Ok(skill_review::mark_reviewed(store.conn(), &pinned, seen)?)
}

pub fn delete(store: &Store, id: SkillId) -> Result<bool> {
    Ok(skills::delete(store.conn(), id)?)
}

pub fn is_materialised(repo_root: &Path, skill: &Skill) -> bool {
    if !valid_name(&skill.name) {
        return false;
    }
    let path = repo_root.join(DIR).join(format!("{}.md", skill.name));
    std::fs::read(path).is_ok_and(|b| b == render(skill))
}

#[cfg(test)]
mod tests;
