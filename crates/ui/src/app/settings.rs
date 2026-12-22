use iced::Task;
use mono_core::domain::RepoId;
use mono_core::settings::Scope;

use super::{App, Message, alerts, keyed, refreshers};
use crate::keymap::Action;
use crate::theme::Look;
use crate::views::repo::RepoView;
use crate::views::repo::model::{self as repo_model, Trigger};
use crate::views::settings::{Msg, model};

impl App {
    pub(super) fn show_repository_settings(&mut self, id: RepoId) -> Task<Message> {
        let open = self.perform(Action::OpenSettings);
        let show = self
            .settings
            .update(Msg::Model(model::Msg::ShowRepository(id)))
            .map(Message::Settings);
        Task::batch([open, show])
    }

    pub(super) fn settings_msg(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::PolicyChanged => Task::batch(self.projects.iter_mut().map(|(id, v)| {
                let id = *id;
                v.apply(repo_model::Msg::PolicyChanged)
                    .map(move |m| Message::Project(id, m))
            })),
            Msg::LintChanged(scope) => {
                Task::batch(self.projects.iter_mut().filter_map(|(id, v)| {
                    in_scope(&scope, *id)
                        .then(|| keyed(*id, v.apply(repo_model::Msg::Lint(Trigger::Settings))))
                }))
            }
            Msg::AgentsChanged(scope) => {
                Task::batch(self.projects.iter_mut().filter_map(|(id, v)| {
                    in_scope(&scope, *id).then(|| keyed(*id, v.agents_changed()))
                }))
            }
            Msg::RefreshChanged => match self.db.clone() {
                Some(db) => refreshers::refresh_period(&self.pool, db),
                None => Task::none(),
            },
            Msg::General(g) => self.general_changed(&g),
            Msg::GroupsChanged => self
                .rail
                .update(crate::views::projects::model::Msg::Reload.into())
                .map(Message::Rail),
            Msg::MonosChanged => self.page_msg(crate::pages::Msg::Monos(
                crate::views::monos::page::Msg::Opened,
            )),
            msg => {
                let asks = matches!(
                    &msg,
                    Msg::Model(model::Msg::Set(t, v))
                        if t.setting == mono_core::settings::Setting::Banners && v == "true"
                );
                let ask = if asks {
                    alerts::ask_permission(&self.pool, true)
                } else {
                    Task::none()
                };
                let saved = matches!(&msg, Msg::Model(model::Msg::Saved { .. }));
                let flags = if saved {
                    let open = self.projects.keys().copied().collect();
                    self.refresh_flags(open)
                } else {
                    Task::none()
                };
                Task::batch([self.settings.update(msg).map(Message::Settings), ask, flags])
            }
        }
    }

    fn general_changed(&mut self, g: &mono_core::settings::GeneralSettings) -> Task<Message> {
        self.set_look(Look::of(g));
        self.code_prefs.trailing = g.trailing_newline;
        let policy = g.trailing_newline;
        self.code_prefs.inline_blame = g.inline_blame;
        self.code_prefs.diff_layout = g.diff_layout;
        self.code_prefs.soft_wrap = g.soft_wrap.wraps();
        let mut blame = Vec::new();
        for (id, v) in &mut self.projects {
            let _ = v.apply(repo_model::Msg::Trailing(policy));
            let layout = repo_model::DiffMsg::Default(g.diff_layout);
            let _ = v.apply(repo_model::Msg::DiffView(layout));
            let _ = v.apply(repo_model::Msg::SoftWrap(g.soft_wrap.wraps()));
            let id = *id;
            let on = repo_model::Msg::InlineBlame(g.inline_blame);
            blame.push(v.apply(on).map(move |m| Message::Project(id, m)));
        }
        let blame = Task::batch(blame);
        let wrap = self.follow_wrap_setting(g.diff_wrap);
        let relayout = Task::batch(self.projects.values_mut().map(RepoView::relayout)).discard();
        Task::batch([relayout, blame, wrap])
    }
}

fn in_scope(scope: &Scope, id: RepoId) -> bool {
    match scope {
        Scope::Global => true,
        Scope::Repo(repo) => *repo == id,
    }
}
