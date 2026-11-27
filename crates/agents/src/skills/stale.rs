use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use mono_core::domain::{Repo, RepoId, Skill, SkillId};
use mono_core::events::{Bus, Event};
use mono_core::store::{Store, skills};
use mono_git::run::{Git, GitError, redact};

use super::Result;

const TIMEOUT: Duration = Duration::from_secs(30);
const OUTPUT_LIMIT: usize = 8 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Found { id: String, kind: String },
    Missing,
}

pub(crate) fn parse_batch_check(output: &str) -> Vec<Entry> {
    output
        .lines()
        .map(|line| {
            let mut w = line.split(' ');
            match (w.next(), w.next(), w.next(), w.next()) {
                (Some(id), Some(kind), Some(size), None)
                    if size.bytes().all(|b| b.is_ascii_digit()) && !size.is_empty() =>
                {
                    Entry::Found {
                        id: id.to_owned(),
                        kind: kind.to_owned(),
                    }
                }
                _ => Entry::Missing,
            }
        })
        .collect()
}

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

pub(crate) fn batch_check(
    git: &Git,
    cwd: &Path,
    paths: &[&str],
    timeout: Duration,
    limit: usize,
) -> Result<Vec<Entry>> {
    let sendable: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|p| !p.contains(['\n', '\r']))
        .collect();
    if sendable.is_empty() {
        return Ok(vec![Entry::Missing; paths.len()]);
    }
    let mut input = String::new();
    for p in &sendable {
        input.push_str("HEAD:");
        input.push_str(p);
        input.push('\n');
    }
    let argv = ["cat-file", "--batch-check"];
    let out = git.run_stdin(cwd, &argv, input.as_bytes(), timeout, Some(limit))?;
    if !out.status.success() {
        return Err(GitError::Failed {
            argv: argv.iter().map(|s| (*s).to_owned()).collect(),
            code: out.status.code(),
            stderr: redact(String::from_utf8_lossy(&out.stderr).trim()),
        }
        .into());
    }
    let mut parsed = parse_batch_check(&String::from_utf8_lossy(&out.stdout)).into_iter();
    Ok(paths
        .iter()
        .map(|p| {
            if p.contains(['\n', '\r']) {
                Entry::Missing
            } else {
                parsed.next().unwrap_or(Entry::Missing)
            }
        })
        .collect())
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
        batch_check(git, &repo.path, &paths, TIMEOUT, OUTPUT_LIMIT)?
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

    fn fixture() -> String {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/git/cat-file-batch-check.txt"
        );
        std::fs::read_to_string(p).unwrap()
    }

    fn found(id: &str, kind: &str) -> Entry {
        Entry::Found {
            id: id.into(),
            kind: kind.into(),
        }
    }

    #[test]
    fn parses_the_captured_batch_check_output() {
        let e = parse_batch_check(&fixture());
        assert_eq!(e.len(), 5);
        assert_eq!(
            e[0],
            found("dde9005121695441b4b584bedf2c87317e3128d7", "blob")
        );
        assert_eq!(e[3], Entry::Missing);
        assert_eq!(
            e[4],
            found("6e07f2bf3b9a40e1f2b7cd691a8ae33e37d9bb37", "tree")
        );
    }

    #[test]
    fn odd_and_empty_output_parse_safely() {
        assert!(parse_batch_check("").is_empty());
        let e = parse_batch_check("HEAD:x ambiguous\nnonsense\nabc blob 1x\n");
        assert_eq!(e, vec![Entry::Missing; 3]);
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
