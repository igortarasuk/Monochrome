use std::sync::atomic::Ordering;

use iced::Task;

use super::{App, Message};
use crate::views;
use crate::views::repo::RepoView;
use crate::views::repo::model::{self as repo_model};

impl App {
    pub(super) fn dirty_files(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .projects
            .values()
            .flat_map(|v| {
                let name = v.name().to_owned();
                v.model
                    .dirty_files()
                    .into_iter()
                    .map(move |rel| format!("{name}/{rel}"))
            })
            .collect();
        out.sort();
        out
    }

    pub(super) fn exit(&mut self) -> Task<Message> {
        let closed = self
            .settings
            .update(views::settings::Msg::Model(
                views::settings::model::Msg::Closed,
            ))
            .map(Message::Settings);
        closed.chain(self.end())
    }

    pub(super) fn end(&mut self) -> Task<Message> {
        self.pages.quit();
        self.refresher.stop();
        self.pipeline_refresher.stop();
        self.lint_cancel.store(true, Ordering::SeqCst);
        let ends: Vec<_> = self
            .projects
            .values()
            .flat_map(RepoView::end_all_shells)
            .collect();
        if ends.is_empty() {
            return iced::exit();
        }
        let wait = self.pool.run(move || {
            for e in ends {
                e.wait(views::session::term::END_LIMIT);
            }
        });
        Task::perform(wait, |_| ()).discard().chain(iced::exit())
    }

    /// Closing the window leaves the app in the tray when there is one; without a tray the
    /// window is all there is, and closing it quits.
    pub(super) fn close_requested(&mut self) -> Task<Message> {
        if self.tray.is_up() && self.quit.is_none() {
            return self.close_to_tray();
        }
        self.quit_requested()
    }

    /// Quits, after asking about unsaved files in the window.
    pub(super) fn quit_requested(&mut self) -> Task<Message> {
        if self.dirty_files().is_empty() {
            return self.exit();
        }
        if self.quit.is_none() {
            self.quit = Some(false);
        }
        self.ensure_main(Task::none())
    }

    pub(super) fn quit_answer(&mut self, a: repo_model::Answer) -> Task<Message> {
        match a {
            repo_model::Answer::Cancel => {
                self.quit = None;
                Task::none()
            }
            repo_model::Answer::Discard => self.exit(),
            repo_model::Answer::Save => {
                self.quit = Some(true);
                let saves = Task::batch(self.projects.iter_mut().map(|(id, v)| {
                    let id = *id;
                    v.apply(repo_model::Msg::SaveAll)
                        .map(move |m| Message::Project(id, m))
                }));
                Task::batch([saves, self.quit_progress()])
            }
        }
    }

    pub(super) fn quit_progress(&mut self) -> Task<Message> {
        if self.quit != Some(true) {
            return Task::none();
        }
        if self.dirty_files().is_empty() {
            return self.exit();
        }
        if !self.projects.values().any(|v| v.model.saving_any()) {
            self.quit = Some(false);
        }
        Task::none()
    }
}
