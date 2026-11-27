use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use mono_core::domain::Repo;
use mono_core::store::{Store, memory, sessions};
use mono_git::run::Git;

use super::Error;
use super::reduce::pairs;
use crate::harness::Replayed;
use crate::harness::transcript::replay;

const TIMEOUT: Duration = Duration::from_secs(30);
const TRANSCRIPT_CAP: u64 = 64 << 20;
const OUTPUT_LIMIT: usize = 8 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub sessions: usize,
    pub pairs: usize,
    pub restaled: usize,
}

pub fn worktree_blobs(
    git: &Git,
    cwd: &Path,
    paths: &[String],
) -> Result<BTreeMap<String, Option<String>>, Error> {
    let mut out = BTreeMap::new();
    let mut sent = Vec::new();
    for p in paths {
        if p.contains(['\n', '\r']) {
            continue;
        }
        let file = std::fs::symlink_metadata(cwd.join(p)).is_ok_and(|m| m.is_file());
        if file {
            sent.push(p.as_str());
        } else {
            out.insert(p.clone(), None);
        }
    }
    if sent.is_empty() {
        return Ok(out);
    }
    let input = sent.iter().fold(String::new(), |mut s, p| {
        s.push_str(&cwd.join(p).to_string_lossy());
        s.push('\n');
        s
    });
    let argv = ["hash-object", "--stdin-paths"];
    let ran = git.run_stdin(cwd, &argv, input.as_bytes(), TIMEOUT, Some(OUTPUT_LIMIT))?;
    let text = String::from_utf8_lossy(&ran.stdout);
    let ids: Vec<&str> = text.lines().collect();
    if !ran.status.success() || ids.len() != sent.len() {
        return Err(Error::Hash(sent.len(), ids.len()));
    }
    for (p, id) in sent.iter().zip(ids) {
        out.insert((*p).to_owned(), Some(id.to_owned()));
    }
    Ok(out)
}

pub fn refresh_stale(git: &Git, store: &Store, repo: &Repo) -> Result<usize, Error> {
    let paths = memory::linked_paths(store.conn(), repo.id)?;
    let now = worktree_blobs(git, &repo.path, &paths)?;
    Ok(memory::mark_stale(store.conn(), repo.id, &now)?)
}

pub fn restructure(
    git: &Git,
    store: &Store,
    store_dir: &Path,
    repo: &Repo,
) -> Result<Summary, Error> {
    let conn = store.conn();
    let mut sum = Summary::default();
    let mut listed = sessions::for_repo(conn, repo.id)?;
    listed.reverse();
    for s in listed {
        let Some(row) = sessions::get(conn, s.id)? else {
            continue;
        };
        let Ok(replayed) = replay(store_dir, &row.transcript_path, TRANSCRIPT_CAP) else {
            continue;
        };
        let events: Vec<_> = replayed
            .into_iter()
            .filter_map(|r| match r {
                Replayed::Event(e) => Some(e),
                _ => None,
            })
            .collect();
        let root = s
            .worktree
            .or(s.removed_worktree)
            .unwrap_or(repo.path.clone());
        let found = pairs(&root.to_string_lossy(), &events);
        memory::replace_cochange(conn, repo.id, s.id, &found)?;
        sum.sessions += 1;
        sum.pairs += found.len();
    }
    sum.restaled = refresh_stale(git, store, repo)?;
    Ok(sum)
}

#[cfg(test)]
mod tests;
