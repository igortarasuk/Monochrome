use mono_agents::audit::{AuditStore, Entry, Kind, Source};
use mono_agents::context::mono::{self as brief, Brief};
use mono_agents::context::ops;
use mono_agents::harness::Profile;
use mono_core::domain::{Mono, RepoId, SessionId};
use mono_core::store::{Store, mono_runs, monos};

use crate::views::session::Launch;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MonoStart {
    pub(crate) mono: Mono,
    pub(crate) repo: RepoId,
    pub(crate) profile: Option<Profile>,
    pub(crate) files: Vec<String>,
    pub(crate) parent: Option<SessionId>,
    pub(crate) run: Option<RunAsk>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunAsk {
    pub(crate) id: i64,
    pub(crate) prompt: String,
}

pub(crate) fn adopt(
    start: Option<&MonoStart>,
    model: &mut Option<String>,
    effort: &mut Option<String>,
    profile: &mut Option<Profile>,
) {
    let Some(s) = start else {
        return;
    };
    if s.mono.model.is_some() {
        model.clone_from(&s.mono.model);
    }
    if s.mono.effort.is_some() {
        effort.clone_from(&s.mono.effort);
    }
    profile.clone_from(&s.profile);
}

pub(crate) fn launch(l: &Launch, start: Option<&MonoStart>) -> Launch {
    let mut out = l.clone();
    if start.is_some() {
        adopt(start, &mut out.model, &mut out.effort, &mut out.profile);
    }
    out
}

pub(crate) fn bind(
    store: &Store,
    start: Option<&MonoStart>,
    id: Option<SessionId>,
    base: Option<String>,
) -> Option<String> {
    let audit = crate::wiring::current().audit;
    bind_with(store, audit.as_deref(), start, id, base)
}

fn bind_with(
    store: &Store,
    audit: Option<&AuditStore>,
    start: Option<&MonoStart>,
    id: Option<SessionId>,
    base: Option<String>,
) -> Option<String> {
    let Some(s) = start else {
        return base;
    };
    if let Some(id) = id {
        if let Err(e) = monos::set_lineage(store.conn(), id, Some(s.mono.id), s.parent) {
            tracing::warn!("session mono not written: {e}");
        }
        if let Some(a) = audit {
            let _ = a.append(started(&s.mono, s.repo, id));
        }
        if let Some(r) = &s.run
            && let Err(e) = mono_runs::attach(store.conn(), r.id, id)
        {
            tracing::warn!("mono run not attached: {e}");
        }
    }
    let b = Brief {
        name: s.mono.name.clone(),
        soul: s.mono.soul.clone(),
        memory_dir: s.mono.memory_dir.clone(),
        files: s.files.clone(),
    };
    let who = match id {
        Some(id) => mono_core::store::profiles::Profiled::of_session(store.conn(), id)
            .unwrap_or(mono_core::store::profiles::Profiled::Only(None)),
        None => mono_core::store::profiles::Profiled::Only(None),
    };
    let facts = match ops::gather_as(store, &s.mono.projects, &who) {
        Ok(o) => Some(ops::block(&o)),
        Err(e) => {
            tracing::warn!("mono ops context not read: {e}");
            None
        }
    };
    let rest: Vec<String> = [facts, base].into_iter().flatten().collect();
    let rest = (!rest.is_empty()).then(|| rest.join("\n\n"));
    Some(brief::prepend(&b, rest))
}

pub(crate) fn run_prompt(start: Option<&MonoStart>) -> Option<String> {
    start?.run.as_ref().map(|r| r.prompt.clone())
}

fn started(m: &Mono, repo: RepoId, id: SessionId) -> Entry {
    let actor = format!("mono:{}", m.name);
    let mut e =
        Entry::new(Kind::Audit, &actor, "session start", "allowed").with_source(Source::App);
    e.session = Some(id.0.to_string());
    e.repo = Some(repo.0.to_string());
    e
}

#[cfg(test)]
mod tests;
