use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

use mono_agents::memory::{gc, ingest};
use mono_agents::policy::Gatekeeper;
use mono_core::domain::{Repo, RepoId};
use mono_core::memory::{Audience, Record, RecordId};
use mono_core::redact::{Match, Named, Rule, Rules};
use mono_core::settings::{Scope, SessionAudit};
use mono_core::store::profiles::Profiled;
use mono_core::store::{Store, memory, repos, shares, tenancy};
use mono_core::zone::LocalZone;

use super::model::{MemoryDoc, MemoryRow, Op, PassRow, PassShare};
use crate::views::board::jobs::{git_for, open};
use crate::views::secrets::model::stamp;
use crate::views::share::{self, Mark};
use crate::wiring::Trust;

const READ_MAX: usize = 1_000;

fn line(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn repo_of(store: &Store, id: RepoId) -> Result<Repo, String> {
    repos::get(store.conn(), id)
        .map_err(line)?
        .ok_or_else(|| "the project is gone".to_owned())
}

pub(crate) fn row(r: &Record, zone: &LocalZone) -> MemoryRow {
    MemoryRow {
        id: r.id.clone(),
        kind: r.kind,
        text: r.text.clone(),
        paths: r.links.iter().map(|l| l.path.clone()).collect(),
        stale: r.stale,
        pinned: r.pinned,
        source: r.source,
        created: stamp(r.created_at, zone),
        mark: Mark::default(),
        audience: None,
    }
}

fn marks(store: &Store, repo: RepoId) -> Result<HashMap<String, Mark>, String> {
    let incoming = tenancy::records(store.conn(), repo)
        .map_err(line)?
        .into_iter()
        .map(|(id, m)| (id.to_string(), m))
        .collect();
    share::marks(store, "record", incoming)
}

pub(crate) fn load(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    query: &str,
    zone: &LocalZone,
) -> Result<Arc<MemoryDoc>, String> {
    let store = open(db)?;
    repo_of(&store, repo)?;
    let q = memory::Query {
        text: query.to_owned(),
        paths: Vec::new(),
        limit: READ_MAX,
        fresh_only: false,
    };
    let found = memory::recall_as(store.conn(), repo, who, &q).map_err(line)?;
    let passes = memory::passes_as(store.conn(), repo, who, PASSES_SHOWN).map_err(line)?;
    Ok(Arc::new(MemoryDoc {
        repo,
        query: query.to_owned(),
        rows: {
            let mut marks = marks(&store, repo)?;
            found
                .iter()
                .map(|r| MemoryRow {
                    mark: marks.remove(&r.id.to_string()).unwrap_or_default(),
                    audience: memory::audience(store.conn(), &r.id).ok().flatten(),
                    ..row(r, zone)
                })
                .collect()
        },
        passes: passes.iter().map(|p| pass_row(&store, p, zone)).collect(),
    }))
}

const PASSES_SHOWN: usize = 5;

pub(crate) fn session_pass(
    store: &Store,
    repo: RepoId,
    session: mono_core::domain::SessionId,
) -> Option<PassRow> {
    let all = memory::passes(store.conn(), repo, PASSES_SHOWN).ok()?;
    let p = all.iter().find(|p| p.session == Some(session))?;
    let mut row = pass_row(store, p, &LocalZone::utc());
    row.when.clear();
    Some(row)
}

fn pass_row(store: &Store, p: &memory::Pass, zone: &LocalZone) -> PassRow {
    let marks = share::marks(store, "record", Vec::new()).unwrap_or_default();
    let added = p
        .added
        .iter()
        .filter_map(|id| memory::get(store.conn(), id).ok().flatten())
        .map(|r| {
            let badge = marks.get(&r.id.to_string()).and_then(|m| m.badge);
            let share = PassShare {
                id: r.id.clone(),
                badge,
            };
            (
                Some(share),
                (r.kind, r.text, r.parent.map(|p| p.to_string())),
            )
        })
        .collect();
    let gone = p
        .gone()
        .into_iter()
        .map(|g| (g.id, g.kind, g.text))
        .collect();
    PassRow::with_ids(p.id, stamp(p.at, zone), added, gone)
}

pub(crate) fn undo(db: Option<&Path>, repo: RepoId, pass: i64) -> Result<String, String> {
    let store = open(db)?;
    repo_of(&store, repo)?;
    let all = memory::passes(store.conn(), repo, usize::MAX).map_err(line)?;
    let p = all
        .iter()
        .find(|p| p.id == pass)
        .ok_or_else(|| "the pass was undone already".to_owned())?;
    let now = time::OffsetDateTime::now_utc();
    if !gc::undo(&store, repo, p, now).map_err(line)? {
        return Err("the pass was undone already".into());
    }
    Ok(format!(
        "undone: {} removed, {} restored",
        p.added.len(),
        p.gone().len()
    ))
}

pub(crate) fn run(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    id: &RecordId,
    op: Op,
    trust: &Trust,
) -> Result<String, String> {
    let store = open(db)?;
    repo_of(&store, repo)?;
    let c = store.conn();
    let done = |ok: bool, text: &str| {
        if ok {
            Ok(text.to_owned())
        } else {
            Err("the record is gone".to_owned())
        }
    };
    match op {
        Op::Pin => done(memory::set_pinned(c, id, true).map_err(line)?, "pinned"),
        Op::Unpin => done(memory::set_pinned(c, id, false).map_err(line)?, "unpinned"),
        Op::KeepPersonal => {
            let live = live_shares(&store, id)?;
            let kept = memory::set_audience(c, id, Audience::Personal).map_err(line)?;
            if kept && share::retract(db, (repo, who), &live, trust)? > 0 {
                return Ok("kept personal and taken back from the tenant".into());
            }
            done(kept, "kept personal")
        }
        Op::PublishTeam => {
            let set = memory::set_audience(c, id, Audience::Team).map_err(line)?;
            if !set {
                return done(false, "");
            }
            match share::publish_team(db, trust)? {
                0 => Ok("marked for the team; it goes when sync can mask it".into()),
                _ => Ok("published to the team".into()),
            }
        }
        Op::Delete => {
            let live = live_shares(&store, id)?;
            let gone = memory::delete(c, id).map_err(line)?;
            if gone && share::retract(db, (repo, who), &live, trust)? > 0 {
                return Ok("deleted here and in the tenant".into());
            }
            done(gone, "deleted")
        }
        Op::ShareTo => Err("share opens its card first".into()),
    }
}

fn live_shares(store: &Store, id: &RecordId) -> Result<Vec<RecordId>, String> {
    Ok(shares::live_out(store.conn(), "record", &id.to_string())
        .map_err(line)?
        .into_iter()
        .map(|s| s.id)
        .collect())
}

pub(crate) fn share_rules(
    db: Option<&Path>,
    repo: RepoId,
    gate: Option<&Gatekeeper>,
) -> Result<Rules, String> {
    let settings = db
        .and_then(crate::views::repo::jobs::open_settings_at)
        .ok_or_else(|| "share refused: the settings are not open".to_owned())?;
    let audit = SessionAudit::load(&settings, &Scope::Repo(repo))
        .map_err(|e| format!("share refused: the redaction rules are refused: {e}"))?;
    let vault = gate.and_then(Gatekeeper::vault);
    let values = match vault {
        Some(v) => Some(
            v.values_for_remask()
                .map_err(|e| format!("share refused: {e}"))?,
        ),
        None => None,
    };
    compile_share(&audit.rules, values.as_deref())
}

pub(crate) fn compile_share(rules: &[Rule], values: Option<&[Named]>) -> Result<Rules, String> {
    let named = rules
        .iter()
        .any(|r| r.enabled && matches!(r.matcher, Match::Secret(_)));
    if values.is_none() && named {
        return Err("share refused: the vault is locked and a rule masks a vault entry".into());
    }
    Rules::compile(rules, values.unwrap_or(&[]))
        .map_err(|e| format!("share refused: a redaction rule does not compile: {e}"))
}

pub(crate) fn exports(
    data: Option<&Path>,
    git: &mono_git::run::Git,
    (store, who): (&Store, &Profiled),
    r: &Repo,
) -> Result<std::path::PathBuf, String> {
    let data = data.ok_or("no Monochrome data folder to export into")?;
    match who {
        Profiled::Only(Some(p)) => Ok(mono_agents::shadow::export_dir(data, Some(p), git, &r.path)),
        _ => mono_agents::shadow::export_root(store, data, git, r).map_err(line),
    }
}

pub(crate) fn restructure(
    db: Option<&Path>,
    git_path: &OsStr,
    repo: RepoId,
) -> Result<String, String> {
    let store = open(db)?;
    let r = repo_of(&store, repo)?;
    let git = git_for(db, git_path)?;
    let dir = db
        .and_then(Path::parent)
        .ok_or_else(|| "no data directory".to_owned())?;
    let sum = ingest::restructure(&git, &store, dir, &r).map_err(line)?;
    Ok(format!(
        "restructured: {} sessions, {} file pairs, {} stale changed",
        sum.sessions, sum.pairs, sum.restaled
    ))
}

#[cfg(test)]
mod tests;
