use iced::Task;
use mono_core::domain::RepoId;

use super::{App, Message, keyed};
use crate::keymap::Action;
use crate::layout;
use crate::pages::Page;
use crate::views;
use crate::views::projects;
use crate::views::repo::model::{self as repo_model};
use crate::views::repo::{self, RepoView};

impl App {
    pub(super) fn open_project(&mut self, id: RepoId) -> Task<Message> {
        self.handoff.take_if(|h| h.repo != id);
        self.mono_handoff.take_if(|h| h.repo != id);
        for (other, v) in &mut self.projects {
            if *other != id {
                let _ = v.apply(repo_model::Msg::Pop(repo_model::PopMsg::Close));
            }
        }
        let task = if let Some(v) = self.projects.get_mut(&id) {
            v.relayout()
        } else {
            let Some(p) = self.rail.model.project(id) else {
                self.handoff = None;
                self.mono_handoff = None;
                return Task::none();
            };
            let mut v = RepoView::new(
                id,
                p.name.clone(),
                p.path.clone(),
                self.db.clone(),
                self.pool.clone(),
                self.bus.0.clone(),
            );
            v = v
                .with_runners(self.runners.clone())
                .with_lint(self.diag_cache.clone(), self.lint_cancel.clone())
                .with_offset(self.offset);
            v.follow(self.look);
            let _ = v.apply(repo_model::Msg::ShowIgnored(self.show_ignored));
            let _ = v.apply(repo_model::Msg::Trailing(self.trailing));
            let _ = v.apply(repo_model::Msg::InlineBlame(self.inline_blame));
            let _ = v.apply(repo_model::Msg::SoftWrap(self.soft_wrap));
            let layout = repo_model::DiffMsg::Default(self.diff_layout);
            let _ = v.apply(repo_model::Msg::DiffView(layout));
            let wrap = repo_model::DiffMsg::Wrap {
                on: self.diff_wrap,
                top: None,
            };
            let _ = v.apply(repo_model::Msg::DiffView(wrap));
            let mut boot = v.boot();
            if let Some((_, branch)) = self.reveal.take_if(|(r, _)| *r == id) {
                boot = Task::batch([boot, v.apply(repo_model::Msg::RevealBranch(branch))]);
            }
            if let Some(h) = self.handoff.take_if(|h| h.repo == id) {
                boot = Task::batch([boot, v.send_to_agent(h.title, h.prompt, h.checkout)]);
            }
            if let Some(h) = self.mono_handoff.take_if(|h| h.repo == id) {
                boot = Task::batch([boot, v.send_mono(h.title, *h.start)]);
            }
            let known = self.pipelines.get(&id).cloned().map(Box::new);
            boot = Task::batch([boot, v.apply(repo_model::Msg::Pipeline(known))]);
            let found = self.lints.get(&id).cloned().map(Box::new);
            boot = Task::batch([boot, v.apply(repo_model::Msg::Diagnostics(found))]);
            v.set_face(projects::model::project_face(p));
            self.projects.insert(id, v);
            boot
        };
        task.map(move |m| Message::Project(id, m))
    }

    pub(super) fn sync_names(&mut self) {
        for (id, view) in &mut self.projects {
            if let Some(p) = self.rail.model.project(*id) {
                if p.name != view.name() {
                    view.rename(p.name.clone());
                }
                view.set_face(projects::model::project_face(p));
            }
        }
    }

    pub(super) fn discard_late(&self, msg: repo::Msg) -> Task<Message> {
        match msg {
            repo::Msg::Started(Ok(repo::jobs::SessionRef(session))) => {
                self.pool.task(move || drop(session), |_| ()).discard()
            }
            _ => Task::none(),
        }
    }

    pub(super) fn stop_project(&mut self, id: RepoId) -> Task<Message> {
        match self.projects.remove(&id).and_then(RepoView::into_session) {
            Some(session) => self.pool.task(move || drop(session), |_| ()).discard(),
            None => Task::none(),
        }
    }

    pub(super) fn guard_project(
        &mut self,
        id: RepoId,
        intent: projects::model::Intent,
    ) -> Task<Message> {
        let dirty = self
            .projects
            .get(&id)
            .map(|v| v.model.dirty_files())
            .unwrap_or_default();
        let msg = if dirty.is_empty() {
            projects::model::Msg::Proceed(id, intent)
        } else {
            projects::model::Msg::Refuse(format!("Save or close first: {}", dirty.join(", ")))
        };
        self.rail.update(msg.into()).map(Message::Rail)
    }

    pub(super) fn set_show_ignored(&mut self, show: bool) -> Task<Message> {
        self.show_ignored = show;
        Task::batch(
            self.projects
                .iter_mut()
                .map(|(id, v)| keyed(*id, v.apply(repo_model::Msg::ShowIgnored(show)))),
        )
    }

    pub(super) fn set_diff_wrap(
        &mut self,
        on: bool,
        pressed: Option<(RepoId, usize)>,
    ) -> Task<Message> {
        self.diff_wrap = on;
        Task::batch(self.projects.iter_mut().map(|(id, v)| {
            let top = pressed.filter(|(p, _)| p == id).map(|(_, top)| top);
            let wrap = repo_model::DiffMsg::Wrap { on, top };
            keyed(*id, v.apply(repo_model::Msg::DiffView(wrap)))
        }))
    }

    pub(super) fn follow_wrap_setting(&mut self, on: bool) -> Task<Message> {
        if self.diff_wrap == on {
            return Task::none();
        }
        let pressed = self.wrap_top.take();
        self.set_diff_wrap(on, pressed)
    }

    pub(super) fn project_msg(&mut self, id: RepoId, msg: repo::Msg) -> Task<Message> {
        match msg {
            repo::Msg::Session(views::session::Msg::OpenAudit(session)) => {
                let shown = self.perform(Action::OpenPage(Page::Audit));
                Task::batch([
                    shown,
                    self.audit_model(views::audit::model::Msg::Session(session)),
                ])
            }
            repo::Msg::OpenRepoSettings => self.show_repository_settings(id),
            repo::Msg::ShowPanel => {
                let close = self.projects.get_mut(&id).map_or_else(Task::none, |v| {
                    keyed(id, v.apply(repo_model::Msg::Pop(repo_model::PopMsg::Close)))
                });
                close.chain(self.update(Message::FocusPanel))
            }
            repo::Msg::Why(path) => self.audit_why(path),
            repo::Msg::Model(repo_model::Msg::DiffView(repo_model::DiffMsg::Wrap { on, top })) => {
                self.wrap_top = top.map(|t| (id, t));
                Task::done(Message::Settings(views::settings::Msg::StoreWrap(on)))
            }
            repo::Msg::Model(repo_model::Msg::ShowIgnored(show)) => self.store_show_ignored(show),
            repo::Msg::Model(repo_model::Msg::Bar {
                group,
                act: repo_model::BarAct::Submit,
            }) => {
                let step = repo_model::Msg::Bar {
                    group,
                    act: repo_model::BarAct::Step {
                        back: self.modifiers.shift(),
                    },
                };
                self.dispatch(Message::Project(id, step.into()))
            }
            repo::Msg::Model(repo_model::Msg::Preview(press))
                if self.modifiers.alt() && press.is_plain_toggle() =>
            {
                let split = repo_model::Msg::Preview(press.split());
                self.dispatch(Message::Project(id, split.into()))
            }
            msg => {
                let task = match self.projects.get_mut(&id) {
                    Some(v) => v.update(msg).map(move |m| Message::Project(id, m)),
                    None => self.discard_late(msg),
                };
                Task::batch([task, self.quit_progress()])
            }
        }
    }

    fn store_show_ignored(&mut self, show: bool) -> Task<Message> {
        let apply = self.set_show_ignored(show);
        let Some(db) = self.db.clone() else {
            return apply;
        };
        self.ignored_seq += 1;
        let (seq, gate) = (self.ignored_seq, self.ignored_gate.clone());
        Task::batch([
            apply,
            self.pool.task(
                move || layout::write_show_ignored(&db, show, seq, &gate),
                |r| Message::IgnoredSaved(r.unwrap_or(Err("show-ignored writer died".into()))),
            ),
        ])
    }
}
