use std::path::Path;

use mono_core::domain::{MonoId, RepoId};
use mono_core::store::{mono_runs, monos};

use crate::views::board::jobs::open;

fn line(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(crate) fn monos(db: Option<&Path>) -> Result<Vec<(MonoId, String)>, String> {
    let store = open(db)?;
    let mut all: Vec<(MonoId, String)> = monos::list(store.conn())
        .map_err(line)?
        .into_iter()
        .filter(|m| !m.archived)
        .map(|m| (m.id, m.name))
        .collect();
    all.sort_by_key(|m| m.1.to_lowercase());
    Ok(all)
}

pub(crate) fn request(
    db: Option<&Path>,
    mono: MonoId,
    repo: Option<RepoId>,
    prompt: &str,
) -> Result<i64, String> {
    let store = open(db)?;
    let c = store.conn();
    let m = monos::get(c, mono)
        .map_err(line)?
        .filter(|m| !m.archived)
        .ok_or("the mono is gone or archived")?;
    let repo = repo.filter(|r| m.projects.contains(r));
    let run = mono_runs::Run {
        id: 0,
        mono,
        repo,
        prompt: prompt.to_owned(),
        parent: None,
        schedule: None,
        session: None,
        requested_at: time::OffsetDateTime::now_utc(),
        error: None,
    };
    mono_runs::request(c, &run).map_err(line)
}
