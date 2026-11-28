use std::collections::HashMap;

use mono_core::domain::{Repo, RepoId, Skill, SkillId};
use mono_core::events::{Bus, Event};
use mono_core::store::{Store, skills};
use mono_git::parse::cat_file::Entry;
use mono_git::read;
use mono_git::run::Git;

use super::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleReport {
    pub repo: RepoId,
    pub generation: u64,
    pub stale: Vec<SkillId>,
}

pub(crate) fn skill_is_stale(
    skill: &Skill,
    repo: RepoId,
    current: &HashMap<&str, &Entry>,
) -> Option<bool> {
    let mut seen = false;
    let mut stale = false;
    for s in skill.sources.iter().filter(|s| s.repo == repo) {
        seen = true;
        let fresh = matches!(
            current.get(s.path.as_str()),
            Some(Entry::Found { id, kind }) if kind == "blob" && *id == s.blob
        );
        stale |= !fresh;
    }
    seen.then_some(stale)
}

pub fn check(
    git: &Git,
    store: &Store,
    bus: &Bus,
    repo: &Repo,
    generation: u64,
) -> Result<StaleReport> {
    let conn = store.conn();
    let all = skills::for_repo(conn, repo.id)?;
    let mut paths: Vec<&str> = all
        .iter()
        .flat_map(|k| &k.sources)
        .filter(|s| s.repo == repo.id)
        .map(|s| s.path.as_str())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    let entries = if paths.is_empty() {
        Vec::new()
    } else {
        read::blobs_at_head(git, &repo.path, &paths)?
    };
    let current: HashMap<&str, &Entry> = paths.iter().copied().zip(&entries).collect();
    let mut stale = Vec::new();
    let mut changed = false;
    for k in &all {
        let now = skill_is_stale(k, repo.id, &current).unwrap_or(k.stale);
        if now != k.stale {
            skills::set_stale(conn, k.id, now)?;
            changed = true;
        }
        if now {
            stale.push(k.id);
        }
    }
    if changed {
        bus.publish(Event::SkillsStale {
            repo: repo.id,
            generation,
            count: stale.len(),
        });
    }
    Ok(StaleReport {
        repo: repo.id,
        generation,
        stale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_core::domain::SkillSource;

    fn found(id: &str, kind: &str) -> Entry {
        Entry::Found {
            id: id.into(),
            kind: kind.into(),
        }
    }

    fn skill(repo: RepoId, sources: &[(RepoId, &str, &str)]) -> Skill {
        Skill {
            id: SkillId::new(),
            repo: Some(repo),
            name: "s".into(),
            body: String::new(),
            sources: sources
                .iter()
                .map(|(r, p, b)| SkillSource {
                    repo: *r,
                    path: (*p).into(),
                    blob: (*b).into(),
                })
                .collect(),
            stale: false,
        }
    }

    #[test]
    fn staleness_compares_blob_kind_and_presence() {
        let r = RepoId::new();
        let (same, other, gone, tree) = (
            found("aaa", "blob"),
            found("bbb", "blob"),
            Entry::Missing,
            found("aaa", "tree"),
        );
        let cur: HashMap<&str, &Entry> = [("a", &same), ("b", &other), ("c", &gone), ("d", &tree)]
            .into_iter()
            .collect();
        let check = |p: &str| skill_is_stale(&skill(r, &[(r, p, "aaa")]), r, &cur);
        assert_eq!(check("a"), Some(false));
        assert_eq!(check("b"), Some(true));
        assert_eq!(check("c"), Some(true));
        assert_eq!(check("d"), Some(true));
        assert_eq!(check("unlisted"), Some(true));
    }

    #[test]
    fn one_changed_source_makes_the_skill_stale_and_foreign_ones_are_skipped() {
        let (r, other_repo) = (RepoId::new(), RepoId::new());
        let (same, diff) = (found("aaa", "blob"), found("bbb", "blob"));
        let cur: HashMap<&str, &Entry> = [("a", &same), ("b", &diff)].into_iter().collect();
        let two = skill(r, &[(r, "a", "aaa"), (r, "b", "aaa")]);
        assert_eq!(skill_is_stale(&two, r, &cur), Some(true));
        let foreign = skill(r, &[(other_repo, "b", "aaa")]);
        assert_eq!(skill_is_stale(&foreign, r, &cur), None);
        assert_eq!(skill_is_stale(&skill(r, &[]), r, &cur), None);
    }
}
