use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

use mono_agents::linear::client::Client;
use mono_agents::linear::{connect, sync};
use mono_core::domain::{RepoId, SkillId, Stage, Task, TaskId, TaskSource, WorkstreamId};
use mono_core::redact::Redacted;
use mono_core::store::{Store, repos, tasks, workstreams};
use mono_git::run::Git;
use mono_git::service::workstreams::create_branch_for_task;

use super::model::{BoardDoc, Layout, build, layout};
use crate::widgets::tree::Expanded;

pub(crate) const NO_STORE: &str = "no data directory: neither XDG_DATA_HOME nor HOME is set";

pub(crate) fn store_path(db: Option<&Path>) -> Result<&Path, String> {
    db.ok_or_else(|| NO_STORE.to_owned())
}

fn line(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(crate) fn open(db: Option<&Path>) -> Result<Store, String> {
    Store::open(store_path(db)?).map_err(|e| format!("{e:#}"))
}

pub(crate) fn load(
    db: Option<&Path>,
    expanded: &Expanded<TaskId>,
) -> Result<(Arc<BoardDoc>, Arc<Layout>), String> {
    let store = open(db)?;
    let c = store.conn();
    let all = tasks::list(c).map_err(line)?;
    let registered = repos::list(c).map_err(line)?;
    let mut ws = Vec::new();
    for r in &registered {
        ws.extend(workstreams::for_repo(c, r.id).map_err(line)?);
    }
    let doc = build(all, ws, registered);
    let laid = layout(&doc, expanded);
    Ok((Arc::new(doc), Arc::new(laid)))
}

fn task(store: &Store, id: TaskId) -> Result<Task, String> {
    tasks::get(store.conn(), id)
        .map_err(line)?
        .ok_or_else(|| "the task is gone".to_owned())
}

pub(crate) fn save_purpose(db: Option<&Path>, id: TaskId, text: &str) -> Result<(), String> {
    let store = open(db)?;
    if tasks::set_purpose(store.conn(), id, &Redacted::precise(text)).map_err(line)? {
        Ok(())
    } else {
        Err("the task is gone".into())
    }
}

pub(crate) fn write_stage(db: Option<&Path>, id: TaskId, stage: Stage) -> Result<Task, String> {
    let store = open(db)?;
    if !tasks::set_stage(store.conn(), id, stage).map_err(line)? {
        return Err("the task is gone".into());
    }
    task(&store, id)
}

pub(crate) fn create_task(
    db: Option<&Path>,
    parent: Option<TaskId>,
    title: &str,
) -> Result<TaskId, String> {
    let store = open(db)?;
    let t = Task {
        id: TaskId::new(),
        parent,
        source: TaskSource::Local,
        title: title.to_owned(),
        purpose: String::new(),
        stage: Stage::Todo,
        tags: Vec::new(),
        blocked_by: Vec::new(),
    };
    tasks::insert(store.conn(), &t).map_err(line)?;
    Ok(t.id)
}

pub(crate) fn git_for(db: Option<&Path>, path: &OsStr) -> Result<Git, String> {
    let settings = db.and_then(crate::views::repo::jobs::open_settings_at);
    crate::views::repo::jobs::git_from(settings.as_ref(), path)
        .map_err(|c| format!("{}: {}", c.title, c.detail))
}

pub(crate) fn create_workstream(
    db: Option<&Path>,
    git: &Git,
    id: TaskId,
    repo: RepoId,
    name: &str,
) -> Result<String, String> {
    let store = open(db)?;
    let t = task(&store, id)?;
    let r = repos::get(store.conn(), repo)
        .map_err(line)?
        .ok_or("the repository is not registered")?;
    let w =
        create_branch_for_task(&store, git, &t, &r, Some(name.to_owned()), None).map_err(line)?;
    Ok(w.branch)
}

pub(crate) fn make_skill(
    db: Option<&Path>,
    git_path: &OsStr,
    ws: WorkstreamId,
) -> Result<(RepoId, SkillId), String> {
    let store = open(db)?;
    let git = git_for(db, git_path)?;
    let dir = db.and_then(Path::parent);
    let id = mono_agents::skills::make_skill(&git, &store, dir, ws).map_err(line)?;
    let w = workstreams::get(store.conn(), ws)
        .map_err(line)?
        .ok_or("the workstream is gone")?;
    Ok((w.repo, id))
}

fn client(db: &Path) -> Result<Client, String> {
    connect::client_with(db).map(|(c, _)| c)
}

pub(crate) fn pull(db: Option<&Path>) -> Result<String, String> {
    let store = open(db)?;
    let c = client(store_path(db)?)?;
    let r = sync::pull(&store, &c).map_err(|e| format!("Linear pull failed: {e}"))?;
    Ok(format!(
        "Linear: {} new, {} updated, {} canceled, {} unchanged",
        r.inserted, r.updated, r.canceled, r.unchanged
    ))
}

pub(crate) fn push_stage(db: Option<&Path>, task: &Task, stage: Stage) -> Result<(), String> {
    let c = client(store_path(db)?)?;
    sync::push_stage(&c, task, stage).map_err(line)
}

#[cfg(test)]
pub(in crate::views) mod tests;
