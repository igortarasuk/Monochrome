use iced::Task;
use mono_core::domain::MonoId;

use super::{App, Message, keyed, off_ui};
use crate::keymap::Action;
use crate::pages::Page;
use crate::views::monos::jobs;
use crate::views::monos::page::{Handoff, Msg};
use crate::views::settings;

impl App {
    pub(super) fn monos_apply(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Start(h) => self.mono_session(h),
            Msg::OpenSettings => {
                let open = self.perform(Action::OpenSettings);
                let query = settings::model::Msg::Query("Monos".into());
                let show = self.settings.update(settings::Msg::Model(query));
                Task::batch([open, show.map(Message::Settings)])
            }
            m => {
                let done = self.monos.update(m).map(Message::Monos);
                self.rail.model.monos = self.monos.rows();
                done
            }
        }
    }

    pub(super) fn mono_run(&mut self, id: i64) -> Task<Message> {
        self.monos.run(id).map(Message::Monos)
    }

    pub(super) fn open_mono(&mut self, id: MonoId) -> Task<Message> {
        let shown = self.perform(Action::OpenPage(Page::Monos));
        Task::batch([shown, self.monos.select(id).map(Message::Monos)])
    }

    pub(super) fn open_planner(&mut self) -> Task<Message> {
        let db = self.db.clone();
        let repo = self.rail.model.selected();
        Task::perform(
            off_ui(move || {
                let s = db
                    .as_deref()
                    .and_then(|p| mono_core::settings::Settings::open_at(p).ok())
                    .ok_or("the settings are not open")?;
                jobs::prepare_planner(&s, repo, time::OffsetDateTime::now_utc())
            }),
            |r| Message::PlannerReady(r.unwrap_or_else(|| Err("the planner did not start".into()))),
        )
    }

    pub(super) fn planner_ready(&mut self, r: Result<Handoff, String>) -> Task<Message> {
        match r {
            Ok(h) => self.mono_session(h),
            Err(why) => self
                .calendar
                .apply(crate::views::calendar::model::Msg::Sent(Err(why)))
                .map(Message::Calendar),
        }
    }

    fn mono_session(&mut self, h: Handoff) -> Task<Message> {
        let refused = match self.rail.model.project(h.repo) {
            None => Some(format!("{} is not a registered project", h.project)),
            Some(p) if p.meta.archived => Some(format!("{} is archived", p.name)),
            Some(_) => None,
        };
        if let Some(why) = refused {
            return self.monos_apply(Msg::Prepared(Err(why)));
        }
        self.mono_handoff = None;
        let select = self.perform(Action::SelectProject(h.repo));
        let start = if let Some(v) = self.projects.get_mut(&h.repo) {
            keyed(h.repo, v.send_mono(h.title, *h.start))
        } else {
            self.mono_handoff = Some(h);
            Task::none()
        };
        Task::batch([select, start])
    }
}
