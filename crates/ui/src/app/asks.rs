use iced::Task;
use mono_core::domain::RepoId;

use super::{App, Message, keyed};
use crate::keymap::Action;
use crate::layout::Pane;
use crate::pages::{Ask, Msg as PageMsg, Page, Roster, Step};
use crate::views::repo::model::{self as repo_model, WorkspaceTab};
use crate::views::repo::{self, start};
use crate::views::{audit, board, calendar, settings, skills};

impl App {
    pub(super) fn page_msg(&mut self, msg: PageMsg) -> Task<Message> {
        let at = Roster::new(&self.rail.model, &self.projects);
        let step = self.pages.handle(msg, at);
        self.run_step(step)
    }

    pub(super) fn run_step(&mut self, step: Step<PageMsg>) -> Task<Message> {
        let asks: Vec<Task<Message>> = step.asks.into_iter().map(|a| self.ask(a)).collect();
        Task::batch([step.task.map(Message::Page), Task::batch(asks)])
    }

    pub(super) fn ask(&mut self, ask: Ask) -> Task<Message> {
        match ask {
            Ask::Jump { repo, branch } => self.jump(repo, branch),
            Ask::SkillMade { repo, skill } => {
                let shown = self.perform(Action::OpenPage(Page::Skills));
                let show = skills::model::Msg::Show { repo, skill };
                let show = self.page_msg(PageMsg::Skills(skills::Msg::Model(show)));
                Task::batch([shown, show])
            }
            Ask::SendToAgent(handoff) => self.send_to_agent(handoff),
            Ask::Planner => self.open_planner(),
            Ask::StartMono(handoff) => self.mono_session(handoff),
            Ask::MonoRows(rows) => {
                self.rail.model.monos = rows;
                Task::none()
            }
            Ask::Session { repo, id } => {
                let shown = self.show_project(repo);
                let tab = self.perform(Action::Workspace(WorkspaceTab::Sessions));
                let row = self.session_row(repo, start::RowKey::Stored(id));
                Task::batch([shown, tab, row])
            }
            Ask::Sessions { repo } => {
                let shown = self.show_project(repo);
                let tab = self.perform(Action::Workspace(WorkspaceTab::Sessions));
                Task::batch([shown, tab])
            }
            Ask::ShowProject { repo, close } => {
                let shown = self.show_project(repo);
                let closed = close.map_or_else(Task::none, |p| self.close_page(p));
                Task::batch([shown, closed])
            }
            Ask::ShowFile { repo, path } => {
                let shown = self.show_project(repo);
                let file = self.projects.get_mut(&repo).map_or_else(Task::none, |v| {
                    keyed(repo, v.apply(repo_model::Msg::ShowFound(path)))
                });
                Task::batch([shown, file])
            }
            Ask::Copy(text) => iced::clipboard::write(text),
            Ask::Settings(query) => self.open_settings_at(query),
        }
    }

    pub(super) fn open_settings_at(&mut self, query: &str) -> Task<Message> {
        let open = self.perform(Action::OpenSettings);
        let query = settings::model::Msg::Query(query.into());
        let show = self.settings.update(settings::Msg::Model(query));
        Task::batch([open, show.map(Message::Settings)])
    }

    pub(super) fn session_row(&mut self, repo: RepoId, key: start::RowKey) -> Task<Message> {
        self.projects.get_mut(&repo).map_or_else(Task::none, |v| {
            v.update(repo::Msg::Start(start::Msg::Row(key)))
                .map(move |m| Message::Project(repo, m))
        })
    }

    pub(super) fn audit_model(&mut self, msg: audit::model::Msg) -> Task<Message> {
        self.page_msg(PageMsg::Audit(audit::Msg::Model(msg)))
    }

    pub(super) fn audit_why(&mut self, path: String) -> Task<Message> {
        let shown = self.perform(Action::OpenPage(Page::Audit));
        Task::batch([shown, self.audit_model(audit::model::Msg::Why(path))])
    }

    pub(super) fn search_stamp(&self) -> Option<(usize, u64)> {
        (self.front_page() == Some(Page::Search) && self.pages.search.model.has_query()).then(
            || {
                let sum = self.projects.values().map(|v| v.model.latest()).sum();
                (self.projects.len(), sum)
            },
        )
    }

    pub(super) fn show_project(&mut self, id: RepoId) -> Task<Message> {
        let select = self.perform(Action::SelectProject(id));
        let open = self.open_project(id);
        Task::batch([select, open])
    }

    fn jump(&mut self, repo: RepoId, branch: String) -> Task<Message> {
        let shown = self
            .rail
            .model
            .project(repo)
            .is_some_and(|p| !p.meta.archived);
        if !shown {
            let why = format!("{branch}: its project is not registered or is archived");
            let refused = board::model::Msg::JumpRefused(why);
            return self.page_msg(PageMsg::Board(board::Msg::Model(refused)));
        }
        let select = self.perform(Action::SelectProject(repo));
        let panes = self.show_pane(Pane::Workspace);
        let reveal = if let Some(v) = self.projects.get_mut(&repo) {
            keyed(repo, v.apply(repo_model::Msg::RevealBranch(branch)))
        } else {
            self.carried.reveal = Some((repo, branch));
            Task::none()
        };
        Task::batch([select, panes, reveal])
    }

    fn send_to_agent(&mut self, h: calendar::model::detail::Handoff) -> Task<Message> {
        let repo = h.repo;
        let refused = match self.rail.model.project(repo) {
            None => Some(format!("{} is not a registered project", h.project)),
            Some(p) if p.meta.archived => Some(format!("{} is archived", p.name)),
            Some(_) => None,
        };
        let sent = calendar::model::Msg::Sent(refused.clone().map_or(Ok(()), Err));
        let told = self.page_msg(PageMsg::Calendar(calendar::Msg::Model(sent)));
        if refused.is_some() {
            return told;
        }
        self.carried.handoff = None;
        let select = self.perform(Action::SelectProject(repo));
        let start = if let Some(v) = self.projects.get_mut(&repo) {
            keyed(repo, v.send_to_agent(h.title, h.prompt, h.checkout))
        } else {
            self.carried.handoff = Some(h);
            Task::none()
        };
        Task::batch([told, select, start])
    }
}
