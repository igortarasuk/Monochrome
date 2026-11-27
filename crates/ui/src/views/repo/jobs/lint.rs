use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use mono_agents::lint::{self, Diagnostic, Outcome, Report, Stamps, Target, Tool, ToolRun};
use mono_core::diagnostics::DiagnosticsCache;
use mono_core::domain::RepoId;
use mono_core::events::Bus;
use mono_core::settings::{Scope, Settings};

use super::Session;
use crate::views::repo::model::{LintEnd, LintScope, ToolStatus};

#[derive(Clone)]
pub(crate) struct LintJob {
    pub repo: RepoId,
    pub vulns: bool,
    pub scope: LintScope,
    pub seq: u64,
    pub stamps: Arc<Mutex<Option<Stamps>>>,
    pub bus: Bus,
    pub cache: Arc<DiagnosticsCache>,
    pub cancel: Arc<AtomicBool>,
    pub runner: Arc<dyn ToolRun>,
    pub path: OsString,
    pub home: Option<String>,
}

pub(crate) fn enabled_tools(settings: Option<&Settings>, scope: &Scope) -> Vec<Tool> {
    let Some(settings) = settings else {
        return Tool::ALL.to_vec();
    };
    lint::enabled(settings, scope).unwrap_or_else(|e| {
        tracing::warn!("lint settings: {e}");
        Tool::ALL.to_vec()
    })
}

pub(crate) fn run(s: &Session, job: &LintJob) -> LintEnd {
    let scope = s
        .repo_row
        .as_ref()
        .map_or(Scope::Global, |r| Scope::Repo(r.id));
    let enabled = enabled_tools(s.settings.as_ref(), &scope);
    scan_repo(job, &s.root, enabled)
}

fn resolve(job: &LintJob, root: &Path) -> Option<(Target, Option<Vec<String>>)> {
    let mut held = job
        .stamps
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let files = |list: &[PathBuf]| {
        let names = list.iter().map(|p| p.to_string_lossy().into_owned());
        Some(names.collect())
    };
    match &job.scope {
        LintScope::Files(list) => {
            let list: Vec<PathBuf> = list.iter().map(PathBuf::from).collect();
            if let Some(h) = held.as_mut() {
                h.refresh(root, &list);
            }
            let names = files(&list);
            Some((Target::Files(list), names))
        }
        LintScope::Changed if held.is_some() => {
            let now = Stamps::take(root);
            let changed = held
                .as_ref()
                .map(|old| old.changed(&now))
                .unwrap_or_default();
            *held = Some(now);
            (!changed.is_empty()).then_some((Target::Files(changed), None))
        }
        LintScope::All | LintScope::Changed => {
            *held = Some(Stamps::take(root));
            Some((Target::All, None))
        }
    }
}

pub(crate) fn scan_repo(job: &LintJob, root: &Path, enabled: Vec<Tool>) -> LintEnd {
    let ticket = job.cache.begin();
    let resolved = resolve(job, root);
    let files = resolved.as_ref().and_then(|(_, f)| f.clone());
    let linters: Vec<Tool> = enabled
        .iter()
        .copied()
        .filter(|t| *t != Tool::Govulncheck)
        .collect();
    let vulns: Vec<Tool> = enabled
        .iter()
        .copied()
        .filter(|t| *t == Tool::Govulncheck && job.vulns)
        .collect();
    let run = |tools: &[Tool], target: &Target| {
        let (path, home) = (&job.path, job.home.as_deref());
        lint::scan_target(root, tools, target, &*job.runner, path, home)
    };
    let mut report = Report {
        by_tool: Vec::new(),
        diagnostics: Vec::new(),
        covers: Vec::new(),
    };
    let mut cleared = vulns.clone();
    if let Some((target, _)) = &resolved {
        if *target == Target::All {
            cleared.extend(&linters);
        }
        report = run(&linters, target);
    }
    if !vulns.is_empty() {
        let more = run(&vulns, &Target::All);
        report.by_tool.extend(more.by_tool);
        report.covers.extend(more.covers);
    }
    if resolved.is_some() || !vulns.is_empty() {
        let old = job.cache.latest(job.repo).map(|(_, found)| found);
        let kept = old.as_ref().map_or(&[][..], |found| found.as_slice());
        let found = merge(kept, &report, &cleared, &enabled);
        job.cache
            .update(&job.bus, job.repo, ticket, found, &job.cancel);
    }
    LintEnd {
        ticket,
        seq: job.seq,
        files,
        asked: cleared,
        enabled,
        statuses: statuses(&report),
    }
}

fn statuses(report: &Report) -> Vec<(Tool, ToolStatus)> {
    report
        .by_tool
        .iter()
        .map(|(tool, outcome)| {
            let status = match outcome {
                Outcome::Skipped(_) => ToolStatus::Skipped,
                Outcome::Unsupported(_) => ToolStatus::Unsupported,
                Outcome::Ran(_) => ToolStatus::Ran,
                Outcome::Failed(why) => ToolStatus::Failed(why.clone()),
            };
            (*tool, status)
        })
        .collect()
}

pub(crate) fn merge(
    old: &[Diagnostic],
    report: &Report,
    cleared: &[Tool],
    enabled: &[Tool],
) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = Vec::new();
    for tool in Tool::ALL.into_iter().filter(|t| enabled.contains(t)) {
        let outcome = report.by_tool.iter().find(|(t, _)| *t == tool);
        let kept = || old.iter().filter(move |d| d.tool == tool).cloned();
        match outcome {
            Some((_, Outcome::Ran(list))) => {
                let cover = report.cover(tool);
                out.extend(kept().filter(|d| !cover.covers(&d.path)));
                out.extend(list.iter().filter(|d| cover.covers(&d.path)).cloned());
            }
            None if cleared.contains(&tool) => {}
            _ => out.extend(kept()),
        }
    }
    out.sort_by(|a, b| {
        let key = |d: &Diagnostic| {
            (
                d.path.clone(),
                d.line,
                d.col,
                d.severity,
                d.tool,
                d.code.clone(),
                d.message.clone(),
            )
        };
        key(a).cmp(&key(b))
    });
    out
}

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
