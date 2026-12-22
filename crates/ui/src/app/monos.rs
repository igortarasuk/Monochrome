use iced::Task;
use mono_core::domain::MonoId;

use super::{App, Message, keyed};
use crate::keymap::Action;
use crate::pages::{Msg as PageMsg, Page};
use crate::views::calendar;
use crate::views::monos::jobs;
use crate::views::monos::page::{Handoff, Msg};

impl App {
    pub(super) fn mono_run(&mut self, id: i64) -> Task<Message> {
        self.pages
            .monos
            .run(id)
            .map(|m| Message::Page(PageMsg::Monos(m)))
    }

    pub(super) fn open_mono(&mut self, id: MonoId) -> Task<Message> {
        let shown = self.perform(Action::OpenPage(Page::Monos));
        let select = self
            .pages
            .monos
            .select(id)
            .map(|m| Message::Page(PageMsg::Monos(m)));
        Task::batch([shown, select])
    }

    pub(super) fn open_planner(&mut self) -> Task<Message> {
        let db = self.db.clone();
        let repo = self.rail.model.selected();
        self.pool.task(
            move || {
                let s = db
                    .as_deref()
                    .and_then(|p| mono_core::settings::Settings::open_at(p).ok())
                    .ok_or("the settings are not open")?;
                jobs::prepare_planner(&s, repo, time::OffsetDateTime::now_utc())
            },
            |r| Message::PlannerReady(r.unwrap_or_else(|| Err("the planner did not start".into()))),
        )
    }

    pub(super) fn planner_ready(&mut self, r: Result<Handoff, String>) -> Task<Message> {
        match r {
            Ok(h) => self.mono_session(h),
            Err(why) => {
                let sent = calendar::model::Msg::Sent(Err(why));
                self.page_msg(PageMsg::Calendar(calendar::Msg::Model(sent)))
            }
        }
    }

    pub(super) fn mono_session(&mut self, h: Handoff) -> Task<Message> {
        let refused = match self.rail.model.project(h.repo) {
            None => Some(format!("{} is not a registered project", h.project)),
            Some(p) if p.meta.archived => Some(format!("{} is archived", p.name)),
            Some(_) => None,
        };
        if let Some(why) = refused {
            return self.page_msg(PageMsg::Monos(Msg::Prepared(Err(why))));
        }
        self.carried.mono_handoff = None;
        let select = self.perform(Action::SelectProject(h.repo));
        let start = if let Some(v) = self.projects.get_mut(&h.repo) {
            keyed(h.repo, v.send_mono(h.title, *h.start))
        } else {
            self.carried.mono_handoff = Some(h);
            Task::none()
        };
        Task::batch([select, start])
    }
}
