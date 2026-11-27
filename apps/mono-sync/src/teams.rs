use std::path::Path;

use mono_agents::audit::{AuditStore, Entry, Kind as AuditKind};
use mono_core::domain::Repo;
use mono_core::store::Store;
use mono_core::store::shares::{self, Out};
use mono_core::store::teams::{self, Link};
use mono_git::run::Git;
use time::OffsetDateTime;

use crate::daemon;
use crate::proto::Row;
use crate::queue::Queue;
use crate::share::{MAGIC, ShareError, TEAM_LINK, project_of};
use crate::store::personal;

fn refused(why: impl Into<String>) -> ShareError {
    ShareError::Refused(why.into())
}

pub fn tenants(dir: &Path) -> std::io::Result<Vec<String>> {
    let (_, id) = daemon::load(dir)?;
    Ok(id
        .tenants
        .into_iter()
        .filter(|t| !t.starts_with("personal:"))
        .collect())
}

pub fn bound(
    store: &Store,
    git: &Git,
    repo: &Repo,
    profile: Option<&str>,
) -> Result<Option<String>, ShareError> {
    let project = project_of(git, &repo.path);
    if project.is_empty() {
        return Ok(None);
    }
    Ok(teams::team(store.conn(), &project, profile)?)
}

pub fn bind(
    (store, git): (&Store, &Git),
    dir: &Path,
    (repo, team): (&Repo, Option<&str>),
    log: Option<&AuditStore>,
    now: OffsetDateTime,
) -> Result<Option<String>, ShareError> {
    let (_, me) =
        daemon::load(dir).map_err(|_| refused("this profile has not joined a sync server"))?;
    let profile = daemon::profile_of(dir)?;
    if let Some(t) = team
        && (t.starts_with("personal:") || !me.tenants.iter().any(|m| m == t))
    {
        return Err(refused(format!("this profile is not in the team {t}")));
    }
    let project = project_of(git, &repo.path);
    if project.is_empty() {
        return Err(refused("the project has no identity to bind"));
    }
    if teams::team(store.conn(), &project, profile.as_deref())?.as_deref() == team {
        return Ok(team.map(str::to_owned));
    }
    let out = Out {
        tenant: personal(&me.user),
        item_kind: TEAM_LINK.to_owned(),
        item_key: project.clone(),
        body: format!(
            "{MAGIC}\nkind: {TEAM_LINK}\nid: {project}\nproject: {project}\nteam: {}\n---\n",
            team.unwrap_or_default()
        ),
    };
    let id = shares::record_out(store.conn(), &out, now)?;
    let link = Link {
        project: project.clone(),
        profile,
        tenant: team.map(str::to_owned),
        id: id.clone(),
    };
    teams::set(store.conn(), &link, now)?;
    let row = Row {
        actor: id.actor,
        clock: id.clock,
        kind: TEAM_LINK.to_owned(),
        body: out.body,
        origin: None,
    };
    Queue::open(dir)?.enqueue(&out.tenant, None, &[row])?;
    if let Some(a) = log {
        let what = team.map_or_else(|| "unbound".to_owned(), |t| format!("bound to {t}"));
        if let Err(e) = a.append(Entry::new(
            AuditKind::Audit,
            "engineer",
            &format!("team of {project}"),
            &what,
        )) {
            tracing::warn!("team link not audited: {e}");
        }
    }
    Ok(team.map(str::to_owned))
}

#[cfg(test)]
mod tests;
