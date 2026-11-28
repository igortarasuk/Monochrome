use std::path::Path;
use std::sync::Mutex;

use mono_agents::audit::AuditStore;
use mono_core::domain::RepoId;
use mono_core::redact::Rules;
use mono_core::store::Store;
use mono_git::run::Git;
use time::OffsetDateTime;

use super::{Item, Scope, ShareError, awaiting_team, publish, team_profiles};
use crate::local;

static PUBLISHING: Mutex<()> = Mutex::new(());

pub struct Team<'a> {
    pub store: &'a Store,
    pub git: &'a Git,
    pub data: &'a Path,
    pub audit: Option<&'a AuditStore>,
}

/// Publishes every team item that waits, one run at a time in the process. `rules_for` compiles the
/// redaction rules of a repository; a repository whose rules are not ready yet waits for the next run.
pub fn publish_team(
    team: &Team<'_>,
    rules_for: impl Fn(RepoId) -> Result<Rules, String>,
    now: OffsetDateTime,
) -> Result<usize, ShareError> {
    let _one = PUBLISHING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut sent = 0;
    for profile in team_profiles(team.store)? {
        let dir = local::dir(team.data, profile.as_deref());
        if !local::enrolled(&dir) {
            continue;
        }
        let mut by_repo: Vec<(RepoId, Vec<Item>)> = Vec::new();
        for (repo, item) in awaiting_team(team.store, profile.as_deref())? {
            match by_repo.iter_mut().find(|(r, _)| *r == repo) {
                Some((_, items)) => items.push(item),
                None => by_repo.push((repo, vec![item])),
            }
        }
        for (repo, items) in by_repo {
            let rules = match rules_for(repo) {
                Ok(r) => r,
                Err(e) => {
                    tracing::debug!("team publish waits: {e}");
                    continue;
                }
            };
            let scope = Scope {
                store: team.store,
                git: team.git,
                rules: &rules,
            };
            for item in items {
                match publish(&scope, &dir, &item, team.audit, now) {
                    Ok(Some(_)) => sent += 1,
                    Ok(None) => {}
                    Err(e) => tracing::warn!("team publish skipped one: {e}"),
                }
            }
        }
    }
    Ok(sent)
}
