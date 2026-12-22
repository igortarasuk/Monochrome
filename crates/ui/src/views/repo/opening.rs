use std::sync::Arc;

use iced::Task;

use super::{Msg, RepoView, Session, job, jobs, model};

impl RepoView {
    pub(super) fn started(&mut self, s: Arc<Session>) -> Task<Msg> {
        let snapshot = s.handle.latest();
        let policy = Some(s.policy.clone());
        let watch_error = s.watch_error.clone();
        self.session = Some(s);
        let opened = self.apply(model::Msg::Opened {
            snapshot,
            policy,
            watch_error,
        });
        let layout = match &self.db {
            Some(db) => {
                let (db, id) = (db.clone(), self.id);
                job(
                    &self.pool,
                    move || jobs::read_layout(&db, id).map(Box::new),
                    |r| model::Msg::LayoutLoaded(r.flatten()).into(),
                )
            }
            _ => Task::none(),
        };
        let who = match self.session.as_ref() {
            Some(s) => {
                let (git, root) = (s.git.clone(), s.root.clone());
                job(
                    &self.pool,
                    move || mono_git::read::user_name(&git, &root),
                    |r| Msg::Initials(r.flatten()),
                )
            }
            None => Task::none(),
        };
        let lint = self.apply(model::Msg::Lint(model::Trigger::Open));
        let agents = self.start_opened();
        let row = match self.pending_row.take() {
            Some(key) => self.open_row(key),
            None => Task::none(),
        };
        Task::batch([opened, layout, who, lint, agents, row])
    }
}
