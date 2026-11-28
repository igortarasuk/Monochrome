use mono_core::domain::{Mono, MonoId, RepoId, SessionId};
use mono_core::redact::Redacted;
use mono_core::settings::{AgentSettings, LINEAR_PLANNER, LinearSettings, Scope, Settings};
use mono_core::store::{mono_runs, monos, repos, sessions::Listed};

use super::page::Handoff;
use super::start::{MonoStart, RunAsk};

pub(crate) const NAME_MAX: usize = 40;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Catalog {
    pub(crate) monos: Vec<Mono>,
    pub(crate) repos: Vec<(RepoId, String)>,
    pub(crate) profiles: Vec<String>,
    pub(crate) working: Vec<MonoId>,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(crate) fn catalog(s: &Settings) -> Result<Catalog, String> {
    let profiles = AgentSettings::profiles(s)
        .map_err(text)?
        .into_iter()
        .map(|p| p.name)
        .collect();
    s.with_store(|st| {
        let c = st.conn();
        let repos = repos::list(c)
            .map_err(text)?
            .into_iter()
            .filter(|r| !r.meta.archived)
            .map(|r| (r.id, r.name))
            .collect();
        Ok(Catalog {
            monos: monos::list(c).map_err(text)?,
            repos,
            profiles,
            working: monos::working(c).map_err(text)?,
        })
    })
}

pub(crate) fn valid_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("a mono needs a name".into());
    }
    if n.chars().count() > NAME_MAX {
        return Err(format!("a name is at most {NAME_MAX} characters"));
    }
    Ok(n.to_owned())
}

fn refused(e: &mono_core::store::Error, name: &str) -> String {
    if e.is_unique_violation() {
        format!("a mono named {name} exists")
    } else {
        e.to_string()
    }
}

pub(crate) fn create(
    s: &Settings,
    name: &str,
    now: time::OffsetDateTime,
) -> Result<MonoId, String> {
    let name = valid_name(name)?;
    let m = Mono {
        id: MonoId::new(),
        name: name.clone(),
        soul: String::new(),
        profile: None,
        model: None,
        effort: None,
        projects: Vec::new(),
        memory_dir: None,
        created_at: now,
        archived: false,
    };
    s.with_store(|st| monos::insert(st.conn(), &m))
        .map_err(|e| refused(&e, &name))?;
    Ok(m.id)
}

pub(crate) fn save(s: &Settings, m: &Mono) -> Result<(), String> {
    match s.with_store(|st| monos::update(st.conn(), m)) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("{} is gone", m.name)),
        Err(e) => Err(refused(&e, &m.name)),
    }
}

pub(crate) fn sessions(s: &Settings, id: MonoId) -> Result<Vec<Listed>, String> {
    s.with_store(|st| monos::sessions(st.conn(), id))
        .map_err(text)
}

pub(crate) const PLANNER_NAME: &str = "Sprint planner";

pub(crate) const PLANNER_SOUL: &str = "You are the sprint planner of the owner's Linear team. You plan the current sprint and track the status of its issues.
- Start every conversation with linear_sprint: the cycle, its issues, hours per day and the gap to the weekly target.
- 1 estimate point is 1 hour. A step takes 1 to 7 hours; a day holds at most 8 hours. Hours count on leaf issues only; a parent's own estimate is not added.
- Break real work into verifiable steps under its parent (read the parent with linear_issue), ordered by dependency and spread Monday to Friday. Each description states the result that proves the step done.
- Send the whole week with linear_plan. Fix every #row mistake it returns and send again. The owner reviews the plan in Calendar → Plan week and presses Create; you create no planned step yourself.
- During the week: linear_start when work begins, linear_comment for progress, linear_close with what was done and how it was checked, linear_update to move a step that slipped to a later day of the week.
- Check the closed issues with linear_hygiene (assignee me) and name what management will count as missing: estimate, label, closing comment, a pass through In Progress.
- Say what changed in the plan and why.";

fn planner_id(
    s: &Settings,
    repo: Option<RepoId>,
    now: time::OffsetDateTime,
) -> Result<MonoId, String> {
    let kept = LinearSettings::load(s).map_err(text)?.planner;
    let all = s.with_store(|st| monos::list(st.conn())).map_err(text)?;
    let live = |id: MonoId| all.iter().any(|m| m.id == id && !m.archived);
    if let Some(id) = kept.filter(|id| live(*id)) {
        return Ok(id);
    }
    let named = all.iter().find(|m| m.name == PLANNER_NAME && !m.archived);
    let id = if let Some(m) = named {
        m.id
    } else {
        let repo = repo.ok_or("select a project on the left first: the planner works in it")?;
        let m = Mono {
            id: MonoId::new(),
            name: PLANNER_NAME.to_owned(),
            soul: PLANNER_SOUL.to_owned(),
            profile: None,
            model: None,
            effort: None,
            projects: vec![repo],
            memory_dir: None,
            created_at: now,
            archived: false,
        };
        s.with_store(|st| monos::insert(st.conn(), &m))
            .map_err(|e| refused(&e, PLANNER_NAME))?;
        m.id
    };
    s.set(&Scope::Global, &LINEAR_PLANNER, &id.0.to_string())
        .map_err(text)?;
    Ok(id)
}

pub(crate) fn prepare_planner(
    s: &Settings,
    repo: Option<RepoId>,
    now: time::OffsetDateTime,
) -> Result<Handoff, String> {
    let id = planner_id(s, repo, now)?;
    prepare(s, id)
}

pub(crate) fn prepare(s: &Settings, id: MonoId) -> Result<Handoff, String> {
    prepare_in(s, id, None, None, None)
}

pub(crate) fn prepare_run(
    s: &Settings,
    run: i64,
    bus: &mono_core::events::Bus,
) -> Result<Option<Handoff>, String> {
    let r = s
        .with_store(|st| mono_runs::run(st.conn(), run))
        .map_err(text)?
        .ok_or("the run is gone")?;
    if r.session.is_some() {
        return Err("the run has started already".into());
    }
    if r.error.is_some() {
        return Ok(None);
    }
    let ask = RunAsk {
        id: r.id,
        prompt: r.prompt,
    };
    let made = prepare_in(s, r.mono, r.repo, Some(ask), r.parent);
    if let Err(why) = &made {
        let now = time::OffsetDateTime::now_utc();
        s.with_store(|st| mono_runs::fail(st.conn(), run, &Redacted::precise(why), now))
            .map_err(text)?;
        bus.publish(mono_core::events::Event::MonoRun(run));
    }
    made.map(Some)
}

fn prepare_in(
    s: &Settings,
    id: MonoId,
    want: Option<RepoId>,
    run: Option<RunAsk>,
    parent: Option<SessionId>,
) -> Result<Handoff, String> {
    let (mono, repos) = s
        .with_store(|st| {
            Ok::<_, mono_core::store::Error>((monos::get(st.conn(), id)?, repos::list(st.conn())?))
        })
        .map_err(text)?;
    let mono = mono
        .filter(|m| !m.archived)
        .ok_or("the mono is gone or archived")?;
    let repo = mono
        .projects
        .iter()
        .filter(|id| want.is_none_or(|w| w == **id))
        .find_map(|id| repos.iter().find(|r| r.id == *id && !r.meta.archived))
        .ok_or_else(|| format!("{} has no project; pick one in Settings → Monos", mono.name))?;
    let lines = AgentSettings::profiles(s).map_err(text)?;
    let all = mono_agents::harness::profiles::from_lines(&lines);
    let profile = match &mono.profile {
        None => all.into_iter().next(),
        Some(name) => {
            let found = all.into_iter().find(|p| p.name == *name);
            Some(found.ok_or_else(|| format!("profile {name} was removed; pick another"))?)
        }
    };
    let files = mono
        .memory_dir
        .as_deref()
        .and_then(|d| mono_agents::context::mono::memory_files(d).ok())
        .unwrap_or_default();
    Ok(Handoff {
        repo: repo.id,
        project: repo.name.clone(),
        title: format!("{} · {}", mono.name, repo.name),
        start: Box::new(MonoStart {
            mono,
            repo: repo.id,
            profile,
            files,
            parent,
            run,
        }),
    })
}

#[cfg(test)]
mod tests;
