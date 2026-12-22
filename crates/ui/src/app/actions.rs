use iced::Task;
use mono_core::layout::splits::Axis;

use super::{App, Message, Overlay};
use crate::keymap::{Action, GroupAction};
use crate::layout::Pane;
use crate::pages::{Msg as PageMsg, Page, Roster};
use crate::palette;
use crate::tabs::{SplitAct, Tab};
use crate::views::projects;
use crate::views::repo::RepoView;
use crate::views::repo::model::{self as repo_model, WorkspaceTab};

impl App {
    pub(super) fn show_pane(&mut self, pane: Pane) -> Task<Message> {
        if self.sides.panes.is_open(pane) {
            Task::none()
        } else {
            self.perform(Action::TogglePane(pane))
        }
    }

    pub(super) fn close_popover(&mut self) -> Task<Message> {
        self.on_selected(|v| v.apply(repo_model::Msg::Pop(repo_model::PopMsg::Close)))
    }

    pub(super) fn perform(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::OpenPalette => {
                let closed = self.close_popover();
                let repo = self
                    .rail
                    .model
                    .selected()
                    .and_then(|id| self.projects.get(&id));
                self.palette.open(|a| match a {
                    Action::Repo(r) => repo.is_some_and(|v| v.available(r)),
                    Action::Board(b) => self.pages.board.available(b),
                    Action::Calendar(c) => self.pages.calendar.available(c),
                    Action::Workspace(_)
                    | Action::Primary(_)
                    | Action::Group(_)
                    | Action::FocusExplorer
                    | Action::History
                    | Action::HistoryHead
                    | Action::Branches
                    | Action::OpenFile
                    | Action::FindFile
                    | Action::SearchProject
                    | Action::CloseTab => repo.is_some(),
                    _ => true,
                });
                self.overlay = Some(Overlay::Palette);
                closed.chain(iced::widget::operation::focus(palette::INPUT_ID))
            }
            Action::OpenProjects => {
                let closed = self.close_popover();
                self.palette.open_projects(self.rail.model.projects());
                self.overlay = Some(Overlay::Palette);
                closed.chain(iced::widget::operation::focus(palette::INPUT_ID))
            }
            Action::SelectProject(id) => self
                .rail
                .update(projects::model::Msg::Select(id).into())
                .map(Message::Rail),
            Action::OpenSettings => {
                let closed = self.close_popover();
                self.overlay = Some(Overlay::Settings);
                closed.chain(self.settings.open().map(Message::Settings))
            }
            Action::CloseOverlay => {
                if self.window_state.quit.is_some_and(|saving| !saving) {
                    self.window_state.quit = None;
                    return Task::none();
                }
                if self.tab_strip.strip_menu.take().is_some() {
                    return Task::none();
                }
                let escape = self.overlay.is_none();
                self.overlay = None;
                if let Some(msg) = self.pages.escape(self.front_page()) {
                    return if escape {
                        self.page_msg(msg)
                    } else {
                        Task::none()
                    };
                }
                if escape {
                    self.on_selected(|v| v.apply(repo_model::Msg::Escape))
                } else {
                    Task::none()
                }
            }
            Action::Workspace(tab) => {
                let open = self.show_pane(Pane::Workspace);
                let shown = self.on_selected(|v| v.apply(repo_model::Msg::Workspace(tab)));
                Task::batch([open, shown])
            }
            Action::FocusExplorer => self.perform(Action::Workspace(WorkspaceTab::Explorer)),
            Action::History | Action::HistoryHead => {
                let head = action == Action::HistoryHead;
                let open = repo_model::HistoryMsg::Open { head };
                self.on_selected(|v| v.apply(repo_model::Msg::History(open)))
            }
            Action::CloseTab if self.selected().is_some_and(RepoView::bottom_keys) => {
                self.on_selected(RepoView::bottom_close)
            }
            Action::CloseTab => match self.active_tab().cloned() {
                Some(Tab::Page(p)) => self.close_page(p),
                Some(Tab::Session)
                    if self
                        .selected()
                        .is_some_and(|v| !v.session_page.model.tabs.is_empty()) =>
                {
                    self.on_selected(|v| v.session_close().unwrap_or_else(Task::none))
                }
                Some(tab) => self.on_selected(|v| v.apply(repo_model::Msg::CloseTab(tab))),
                None => Task::none(),
            },
            Action::OpenPage(p) => {
                self.overlay = None;
                if !self.open.contains(&p) {
                    self.open.push(p);
                }
                let who = self.window_who();
                let at = Roster::new(&self.rail.model, &self.projects);
                let step = self.pages.opened(p, at, &who);
                let read = self.run_step(step);
                Task::batch([self.focus_tab(Tab::Page(p)), read])
            }
            Action::Board(a) => {
                let shown = self.perform(Action::OpenPage(Page::Board));
                let done = self.pages.board.perform(a).map(PageMsg::Board);
                Task::batch([shown, done.map(Message::Page)])
            }
            Action::Calendar(a) => {
                let shown = self.perform(Action::OpenPage(Page::Calendar));
                let done = self.pages.calendar.perform(a).map(PageMsg::Calendar);
                Task::batch([shown, done.map(Message::Page)])
            }
            Action::TogglePane(pane) => {
                self.sides.panes.toggle(pane);
                self.relayout_selected()
            }
            Action::ToggleHud => {
                self.hud.toggle();
                Task::none()
            }
            Action::Repo(a) => self.on_selected(|v| v.perform(a)),
            Action::Primary(p) => self.on_selected(|v| v.primary(p)),
            Action::NewFile => {
                let shown = self.show_pane(Pane::Workspace);
                let prompt = self.on_selected(|v| v.apply(repo_model::Msg::NewFile));
                shown.chain(prompt)
            }
            Action::OpenFile | Action::FindFile => {
                self.on_selected(|v| v.apply(repo_model::Msg::Finder(repo_model::FinderMsg::Open)))
            }
            Action::SearchProject => {
                self.on_selected(|v| v.apply(repo_model::Msg::Search(repo_model::SearchMsg::Open)))
            }
            Action::Branches => {
                self.on_selected(|v| v.apply(repo_model::Msg::Pop(repo_model::PopMsg::Toggle)))
            }
            Action::Group(GroupAction::Zoom)
                if self.selected().is_some_and(RepoView::session_zoomable) =>
            {
                self.on_selected(|v| v.session_zoom().unwrap_or_else(Task::none))
            }
            Action::Group(g) => {
                let act = match g {
                    GroupAction::SplitRight => SplitAct::Split(Axis::Row),
                    GroupAction::SplitDown => SplitAct::Split(Axis::Column),
                    GroupAction::SplitLeft => SplitAct::SplitBefore(Axis::Row),
                    GroupAction::SplitUp => SplitAct::SplitBefore(Axis::Column),
                    GroupAction::Zoom => SplitAct::Zoom,
                    GroupAction::Focus(d) => SplitAct::Focus(d),
                    GroupAction::MoveTab(d) => SplitAct::MoveTab(d),
                    GroupAction::Close => SplitAct::CloseGroup,
                };
                self.on_selected(|v| v.split(act))
            }
        }
    }
}
