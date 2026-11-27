use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mono_agents::forge::{PipelineCache, RunnerFor, Target, origin_url, spawn_pipeline_refresher};
use mono_core::domain::RepoId;
use mono_core::events::Bus;
use mono_core::store::{Store, repos};
use mono_git::run::Git;

use super::{Key, Started};
use crate::views::repo::jobs;

const QUERY: Duration = Duration::from_secs(10);

pub(crate) fn current_branch(git: &Git, path: &Path) -> Option<String> {
    let out = git
        .run(path, &["symbolic-ref", "--short", "-q", "HEAD"], QUERY)
        .ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let tip = format!("refs/heads/{name}");
    let argv = ["rev-parse", "--verify", "--quiet", tip.as_str()];
    git.run(path, &argv, QUERY).ok()?;
    (!name.is_empty()).then_some(name)
}

pub(crate) fn lookup(store: &Store, git: &Git, id: RepoId) -> Option<Target> {
    let row = repos::get(store.conn(), id).ok()??;
    let branch = current_branch(git, &row.path)?;
    let origin_url = origin_url(git, &row.path, Some(&row.default_branch)).ok()?;
    Some(Target {
        path: row.path,
        origin_url,
        branch,
    })
}

pub(crate) fn start(
    db: &Path,
    bus: &Bus,
    runners: RunnerFor,
    cache: Arc<PipelineCache>,
    key: &Key,
    pool: &tokio::runtime::Handle,
) -> Result<Started, String> {
    let settings = jobs::open_settings_at(db);
    let git =
        jobs::git_from(settings.as_ref()).map_err(|c| format!("{}: {}", c.title, c.detail))?;
    let store = Mutex::new(Store::open(db).map_err(|e| format!("{e:#}"))?);
    let finder = git.clone();
    let find = move |id: RepoId| {
        let store = store.lock().ok()?;
        lookup(&store, &finder, id)
    };
    let _entered = pool.enter();
    let handle = spawn_pipeline_refresher(
        bus,
        cache,
        git,
        runners,
        key.repos.clone(),
        find,
        Duration::from_secs(key.secs),
    );
    Ok(Started(Arc::new(handle)))
}

#[cfg(test)]
mod tests;
