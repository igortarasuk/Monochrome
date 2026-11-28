//! The repository view as host of the session page and the shell: session messages routed with
//! the repository context, agents started or handed work, the resolve-with-agent flow, zoom and
//! close of the session tab, and text generated through a session's fork.

use std::sync::Arc;

use iced::widget::column;
use iced::{Element, Length, Task};
use mono_core::settings::Checkout;

use super::jobs::Session;
use super::model::{self, RepoModel};
use super::{Msg, RepoView, job, panel};
use crate::pool::Pool;
use crate::tabs::Tab;
use crate::theme::{self, Look};
use crate::views::session::{self, SessionView};

const NO_SESSION: &str = "No session to ask: open the session whose changes these are";

fn generate_with(
    job: &session::agent::ForkJob,
    kind: model::Generate,
    default: &str,
) -> Result<model::Generated, String> {
    use mono_agents::git_text;
    match kind {
        model::Generate::Commit => {
            session::agent::with_fork(job, "commit", git_text::fork_commit_message)?
                .map(model::Generated::Commit)
        }
        model::Generate::Mr => {
            session::agent::with_fork(job, "mr", |spec| git_text::fork_mr_text(spec, default))?
                .map(|(title, body)| model::Generated::Mr { title, body })
        }
    }
}

fn page_ctx<'a>(
    pool: &'a Pool,
    path: &'a std::path::Path,
    repo: Option<&'a Arc<Session>>,
    db: Option<&std::path::Path>,
    wiring: &crate::wiring::AgentWiring,
    m: &RepoModel,
    snapshot: Option<Arc<mono_git::state::Snapshot>>,
) -> session::Ctx<'a> {
    session::Ctx {
        pool,
        root: repo.map_or(path, |s| s.root.as_path()),
        repo: repo.cloned(),
        snapshot: snapshot.or_else(|| m.snapshot.clone()),
        store_dir: db
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_owned),
        db: db.map(std::path::Path::to_owned),
        gate: wiring.gate.clone(),
        dirty_buffers: m.editors.any_dirty(),
    }
}

impl RepoView {
    pub(super) fn session_msg(&mut self, m: session::Msg) -> Task<Msg> {
        let done = self.with_session_ctx(None, |page, ctx| page.update(m, ctx));
        Task::batch([done, self.follow_sync()])
    }

    pub(super) fn with_session_ctx(
        &mut self,
        snapshot: Option<Arc<mono_git::state::Snapshot>>,
        f: impl FnOnce(&mut SessionView, &session::Ctx<'_>) -> Task<session::Msg>,
    ) -> Task<Msg> {
        let ctx = page_ctx(
            &self.pool,
            &self.path,
            self.session.as_ref(),
            self.db.as_deref(),
            &self.wiring,
            &self.model,
            snapshot,
        );
        f(&mut self.session_page, &ctx).map(Msg::Session)
    }

    pub(super) fn generate_task(
        &self,
        tab: Option<session::model::TabId>,
        kind: model::Generate,
        back: impl FnOnce(model::Msg) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        let ctx = page_ctx(
            &self.pool,
            &self.path,
            self.session.as_ref(),
            self.db.as_deref(),
            &self.wiring,
            &self.model,
            None,
        );
        let fork = tab
            .or(self.session_page.model.active)
            .and_then(|t| self.session_page.fork_job(t, &ctx));
        let Some(fork) = fork else {
            let why = Err(NO_SESSION.to_owned());
            return Task::done(back(model::Msg::Generated(kind, why)));
        };
        let default = self.model.policy().default_branch;
        job(
            &self.pool,
            move || generate_with(&fork, kind, &default),
            move |r: Option<Result<model::Generated, String>>| {
                let r = r.unwrap_or_else(|| Err("the job died".into()));
                back(model::Msg::Generated(kind, r))
            },
        )
    }

    pub(super) fn resolve(&mut self, snapshot: Arc<mono_git::state::Snapshot>) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        if let Some(live) = self.session_page.model.resolve_live() {
            return Task::batch([shown, self.session_msg(session::Msg::Select(live))]);
        }
        let started = self.with_session_ctx(Some(snapshot), SessionView::resolve);
        Task::batch([shown, started])
    }

    pub(crate) fn show_ci(&mut self) -> Task<Msg> {
        if self.model.ci_open() {
            return Task::none();
        }
        self.apply(model::Msg::ToggleCi)
    }

    pub(crate) fn show_session(&mut self, tab: session::model::TabId) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        Task::batch([shown, self.session_msg(session::Msg::Select(tab))])
    }

    pub(crate) fn send_to_agent(
        &mut self,
        title: String,
        prompt: String,
        checkout: Checkout,
    ) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        let handed = Some(checkout);
        if self.model.snapshot.is_none() {
            let parked = self
                .session_page
                .park(title, &prompt, (None, handed))
                .map(Msg::Session);
            return Task::batch([shown, parked]);
        }
        let started = self.with_session_ctx(None, move |s, ctx| {
            s.start_handed(ctx, title, &prompt, checkout)
        });
        Task::batch([shown, started])
    }

    pub(super) fn unpark(&mut self) -> Task<Msg> {
        if self.model.snapshot.is_none() {
            return Task::none();
        }
        self.with_session_ctx(None, SessionView::unpark)
    }

    pub(crate) fn send_mono(
        &mut self,
        title: String,
        mono: crate::views::monos::start::MonoStart,
    ) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        if self.model.snapshot.is_none() {
            let parked = self
                .session_page
                .park(title, "", (Some(mono), None))
                .map(Msg::Session);
            return Task::batch([shown, parked]);
        }
        let started = self.with_session_ctx(None, move |s, ctx| s.start_mono(ctx, title, mono));
        Task::batch([shown, started])
    }

    pub(crate) fn new_terminal(&mut self) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        Task::batch([shown, self.session_msg(session::Msg::NewShell)])
    }

    pub(crate) fn session_shown(&self) -> bool {
        self.model.tabs.active() == Some(&Tab::Session)
    }

    pub(crate) fn session_zoomed(&self) -> bool {
        (self.term.open && self.term_page.zoomed())
            || (self.session_shown() && self.session_page.zoomed())
    }

    pub(crate) fn terminal_keys(&self) -> bool {
        self.bottom_keys() || (self.session_shown() && self.session_page.terminal_focused())
    }

    pub(crate) fn session_close(&mut self) -> Option<Task<Msg>> {
        if !self.session_shown() {
            return None;
        }
        let tab = self.session_page.model.active?;
        Some(self.session_msg(session::Msg::Close(tab)))
    }

    pub(crate) fn session_zoomable(&self) -> bool {
        self.bottom_keys() || (self.session_shown() && !self.session_page.model.tabs.is_empty())
    }

    pub(crate) fn session_zoom(&mut self) -> Option<Task<Msg>> {
        if self.bottom_keys() || (self.term.open && self.term_page.zoomed()) {
            return Some(self.term_msg(session::Msg::Zoom, None));
        }
        if !self.session_shown() || self.session_page.model.tabs.is_empty() {
            return None;
        }
        Some(self.session_msg(session::Msg::Zoom))
    }

    pub(crate) fn session_tab(&self, l: Look) -> Element<'_, Msg> {
        use model::PanelKind;
        if self.term.open && self.term_page.zoomed() {
            return self.terminal_pane(l);
        }
        let page = self.session_page.view(l).map(Msg::Session);
        if !self.session_page.model.resolving() {
            return page;
        }
        let Some(state) = self.model.panel().filter(|p| {
            matches!(
                p.kind,
                PanelKind::Rebase | PanelKind::Merge | PanelKind::Pick
            )
        }) else {
            return page;
        };
        let ctx = panel::Ctx {
            state: &state,
            notice: self.model.notice(),
            conflicts: &self.conflict_list,
            resolving: self.session_page.model.resolve_live().is_some(),
        };
        let mut col = column![panel::header(l, &ctx)].spacing(theme::MAX_PAD / 2.0);
        if let Some(b) = panel::buttons(l, &ctx) {
            col = col.push(b);
        }
        column![col, page]
            .spacing(theme::MAX_PAD)
            .height(Length::Fill)
            .into()
    }
}

#[cfg(test)]
mod tests;
