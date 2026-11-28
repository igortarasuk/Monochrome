use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

use mono_agents::skills;
use mono_core::domain::{Repo, RepoId, Skill, SkillId};
use mono_core::line_diff::{DiffLine, LineKind, line_diff};
use mono_core::store::profiles::Profiled;
use mono_core::store::skill_review::{self, Answer, Review};
use mono_core::store::{Store, repos, shares, skills as store_skills, tenancy, workstreams};
use mono_core::zone::LocalZone;
use mono_git::run::Git;
use time::OffsetDateTime;

use super::model::{Op, SkillRow, SkillsDoc, SourceRow, Status};
use crate::views::board::jobs::{git_for, open};
use crate::views::share::{self, Mark};
use crate::wiring::Trust;

const SHORT: usize = 8;

fn line(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn repo_of(store: &Store, id: RepoId) -> Result<Repo, String> {
    repos::get(store.conn(), id)
        .map_err(line)?
        .ok_or_else(|| "the project is gone".to_owned())
}

pub(crate) fn local_time(t: OffsetDateTime, zone: &LocalZone) -> String {
    let t = zone.to_local(t);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute()
    )
}

pub(crate) fn plain(body: &str) -> Vec<DiffLine> {
    body.lines()
        .map(|l| DiffLine {
            kind: LineKind::Same,
            text: l.to_owned(),
        })
        .collect()
}

pub(crate) fn row(
    k: &Skill,
    review: &Review,
    head: &HashMap<String, Option<String>>,
    branches: &dyn Fn(&mono_core::domain::WorkstreamId) -> Option<String>,
    materialised: bool,
    zone: &LocalZone,
) -> SkillRow {
    let status = Status::of(k.stale, review.proposed);
    let lines = match (&review.proposal, status) {
        (Some(p), _) => line_diff(&k.body, &p.body),
        (None, Status::Proposed) => line_diff("", &k.body),
        (None, _) => plain(&k.body),
    };
    let sources = k
        .sources
        .iter()
        .map(|s| SourceRow {
            path: s.path.clone(),
            blob: s.blob.chars().take(SHORT).collect(),
            changed: head
                .get(&s.path)
                .is_some_and(|now| now.as_deref() != Some(s.blob.as_str())),
        })
        .collect();
    SkillRow {
        id: k.id,
        name: k.name.clone(),
        status,
        proposal: review.proposal.is_some(),
        workstreams: review.workstreams.iter().filter_map(branches).collect(),
        materialised,
        regenerated: review
            .regenerated_at
            .map(|t| local_time(t, zone))
            .unwrap_or_default(),
        sources,
        lines,
        seen: review
            .proposal
            .as_ref()
            .map_or_else(|| k.body.clone(), |p| p.body.clone()),
        mark: Mark::default(),
    }
}

fn marks(store: &Store) -> Result<HashMap<String, Mark>, String> {
    let incoming = tenancy::skills(store.conn())
        .map_err(line)?
        .into_iter()
        .map(|(id, m)| (id.0.to_string(), m))
        .collect();
    share::marks(store, "skill", incoming)
}

pub(crate) fn load(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    (zone, git_path): (&LocalZone, &OsStr),
) -> Result<Arc<SkillsDoc>, String> {
    let store = open(db)?;
    let r = repo_of(&store, repo)?;
    let c = store.conn();
    let mut all = store_skills::for_repo(c, repo).map_err(line)?;
    if !matches!(who, Profiled::Any) {
        let mine: std::collections::HashSet<SkillId> = store_skills::list_as(c, who)
            .map_err(line)?
            .into_iter()
            .map(|s| s.id)
            .collect();
        all.retain(|s| mine.contains(&s.id));
    }
    let reviews: HashMap<SkillId, Review> = skill_review::for_repo(c, repo)
        .map_err(line)?
        .into_iter()
        .map(|v| (v.skill, v))
        .collect();
    let git = git_for(db, git_path).ok();
    let head = git
        .as_ref()
        .and_then(|g| skills::head_blobs(g, &r, &all).ok())
        .unwrap_or_default();
    let root = git.as_ref().and_then(|g| {
        crate::views::memory::jobs::exports(db.and_then(Path::parent), g, (&store, who), &r).ok()
    });
    let branches = |id: &mono_core::domain::WorkstreamId| {
        workstreams::get(c, *id).ok().flatten().map(|w| w.branch)
    };
    let mut marks = marks(&store)?;
    let rows = all
        .iter()
        .map(|k| {
            let review = reviews
                .get(&k.id)
                .cloned()
                .unwrap_or_else(|| Review::empty(k.id));
            let file = root
                .as_deref()
                .is_some_and(|d| skills::is_materialised(d, k));
            SkillRow {
                mark: marks.remove(&k.id.0.to_string()).unwrap_or_default(),
                ..row(k, &review, &head, &branches, file, zone)
            }
        })
        .collect();
    Ok(Arc::new(SkillsDoc { repo, rows }))
}

pub(crate) fn run(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    id: SkillId,
    op: Op,
    seen: &str,
    trust: &Trust,
) -> Result<String, String> {
    let store = open(db)?;
    let r = repo_of(&store, repo)?;
    let git = git_for(db, &trust.git_path)?;
    let live: Vec<_> = if op == Op::Delete {
        shares::live_out(store.conn(), "skill", &id.0.to_string())
            .map_err(line)?
            .into_iter()
            .map(|s| s.id)
            .collect()
    } else {
        Vec::new()
    };
    let done = apply(
        &git,
        (&store, who),
        db.and_then(Path::parent),
        &r,
        (id, op, seen),
    )?;
    if share::retract(db, (repo, who), &live, trust)? > 0 {
        return Ok(format!("{done} here and in the tenant"));
    }
    Ok(done)
}

fn told(a: Answer, done: &str) -> Result<String, String> {
    match a {
        Answer::Done => Ok(done.to_owned()),
        Answer::Gone => Err("the skill is gone".into()),
        Answer::Changed => Err(super::model::STALE.into()),
    }
}

pub(crate) fn apply(
    git: &Git,
    (store, who): (&Store, &Profiled),
    dir: Option<&Path>,
    r: &Repo,
    (id, op, seen): (SkillId, Op, &str),
) -> Result<String, String> {
    let c = store.conn();
    let waits = skill_review::get(c, id).map_err(line)?.proposal.is_some();
    let review = |done| {
        let a = skills::mark_reviewed(git, store, r, id, seen).map_err(line)?;
        told(a, done)
    };
    match op {
        Op::Materialise => {
            let root = crate::views::memory::jobs::exports(dir, git, (store, who), r)?;
            let rep = skills::materialise(git, store, &root, r.id).map_err(line)?;
            Ok(format!(
                "materialised: {} written, {} unchanged",
                rep.written.len(),
                rep.unchanged.len()
            ))
        }
        Op::Review => review("marked reviewed"),
        Op::Accept if waits => told(skill_review::accept(c, id, seen).map_err(line)?, "accepted"),
        Op::Accept => review("accepted"),
        Op::Reject if waits => told(
            skill_review::reject(c, id, seen).map_err(line)?,
            "proposal rejected",
        ),
        Op::Reject | Op::Delete => {
            let now = store_skills::get(c, id).map_err(line)?;
            if now.as_ref().is_some_and(|k| k.body != seen) {
                return told(Answer::Changed, "");
            }
            let gone = !skills::delete(store, id).map_err(line)?;
            let done = if op == Op::Reject {
                "draft rejected"
            } else {
                "deleted"
            };
            told(if gone { Answer::Gone } else { Answer::Done }, done)
        }
        Op::Regenerate => {
            skills::regenerate(git, store, dir, id).map_err(line)?;
            Ok("regenerated: review the proposal".into())
        }
        Op::Share => Err("share opens its card first".into()),
    }
}
