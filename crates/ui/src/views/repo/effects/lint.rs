//! The lint effect: one scan of the repository on the pool, wired to the diagnostics cache and the
//! scan's cancel flag.

use std::sync::Arc;

use iced::Task;

use crate::views::repo::model;
use crate::views::repo::{Msg, RepoView, jobs};

/// What a scan shares with the rest of the application: where results land and how to stop it.
#[derive(Clone)]
pub(in crate::views::repo) struct LintWiring {
    pub(in crate::views::repo) cache: Arc<mono_core::diagnostics::DiagnosticsCache>,
    pub(in crate::views::repo) cancel: Arc<std::sync::atomic::AtomicBool>,
}

impl RepoView {
    pub(super) fn lint_scan(&self, ask: model::LintAsk) -> Task<Msg> {
        let ended = |end: Option<Box<model::LintEnd>>| -> Msg { model::Msg::LintDone(end).into() };
        let (Some(wiring), Some(session)) = (self.lint.clone(), self.session.clone()) else {
            return Task::done(ended(None));
        };
        let scan = jobs::LintJob {
            repo: self.id,
            vulns: ask.vulns,
            scope: ask.scope,
            seq: ask.seq,
            stamps: self.lint_stamps.clone(),
            bus: self.bus.clone(),
            cache: wiring.cache,
            cancel: wiring.cancel,
            runner: self.lint_runner.clone(),
            path: self.search_path.clone().unwrap_or_default(),
            home: self
                .launch_env
                .home
                .as_ref()
                .map(|h| h.to_string_lossy().into_owned()),
        };
        self.jobs().run(
            move || jobs::run_lint(&session, &scan),
            move |r| ended(r.map(Box::new)),
        )
    }
}
