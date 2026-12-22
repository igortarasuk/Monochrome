use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use iced::{Subscription, Task, keyboard};
use mono_agents::forge::{PipelineCache, RunnerFor, Snapshot as Pipelines};
use mono_core::diagnostics::{DiagnosticsCache, Snapshot as Lints};
use mono_core::domain::RepoId;
use mono_core::events::Event;

use crate::hud::Hud;
use crate::keymap::{Action, Chord};
use crate::layout::{self, Panes, Splitter};
use crate::pages::{Msg as PageMsg, Page, Pages};
use crate::palette::Palette;
use crate::pool::Pool;
use crate::refresher::{self, Refresher};
use crate::tabs::{Tab, Tabs};
use crate::theme::Look;
use crate::views;
use crate::views::projects::{self, ProjectsView};
use crate::views::repo::model::{self as repo_model};
use crate::views::repo::{self, RepoView};
use crate::views::settings::SettingsView;
use crate::wiring::AgentWiring;
use background::Background;
use bus::BusHandle;
use carried::Carried;
use code_prefs::CodePrefs;
use profile_state::ProfileState;
use sides::Sides;
use strip::StripState;
use tab_strip::TabStrip;
use window_state::WindowState;

mod actions;
mod alerts;
mod asks;
mod background;
mod boot;
mod bus;
mod carried;
mod chords;
mod code_prefs;
mod dispatch;
mod frame;
mod monos;
mod profile;
mod profile_state;
mod quick;
mod quit;
mod rail;
mod refreshers;
mod repos;
mod settings;
mod sides;
mod strip;
mod tab_strip;
mod titlebar;
mod tray;
mod view;
mod window;
mod window_state;

pub use boot::run;

#[derive(Clone, Debug)]
enum Message {
    Chord(Chord, iced::event::Status),
    Pressed,
    Run(Action),
    Bus(Event),
    BusLagged(u64),
    Approval(crate::views::session::Shared<mono_agents::approver::Note>),
    Backend(String),
    Frame(std::time::Instant),
    DictationReleased,
    PaletteInput(String),
    PaletteScrolled(crate::widgets::virtual_list::Port),
    Shade,
    Rail(projects::Msg),
    Project(RepoId, repo::Msg),
    Settings(views::settings::Msg),
    Page(PageMsg),
    PlannerReady(Result<crate::views::monos::page::Handoff, String>),
    Quick(views::quick::Msg),
    FocusPage(Page),
    ClosePage(Page),
    FocusPanel,
    SplitterPressed,
    RailSplitterPressed,
    SplitterMoved(f32),
    SplitterReleased,
    Focus(iced::window::Id, bool),
    WidthLoaded(Option<f32>),
    WidthSaved(Result<(), String>),
    RailWidthLoaded(Option<f32>),
    RailWidthSaved(Result<(), String>),
    IgnoredLoaded(Option<bool>),
    IgnoredSaved(Result<(), String>),
    WindowProfileLoaded(Option<String>),
    WindowProfileSaved(Result<(), String>),
    AlertPermission(Option<crate::notify::Permission>),
    Alert(alerts::AlertMsg),
    Modifiers(keyboard::Modifiers),
    CloseRequested,
    Closing(iced::window::Id),
    Tray(crate::tray::Event),
    Placed(iced::window::Id, tray::Placement),
    WindowDrag,
    WindowMaximize,
    WindowMinimize,
    WindowResize(iced::window::Direction),
    QuitAnswer(repo_model::Answer),
    TabHover(strip::TabSlot, Tab, bool),
    RefreshPeriod(refresher::Period),
    RefresherStarted(u64, Result<refresher::Started, String>),
    PipelineRefresherStarted(u64, Result<refresher::Started, String>),
    Pipelines(Pipelines),
    Diagnostics(Lints),
    StripScrolled(RepoId, u32, iced::widget::scrollable::Viewport),
    StripMenu {
        project: RepoId,
        group: u32,
        kind: strip::StripKind,
        at: iced::Point,
    },
    StripNav(crate::widgets::menu::Msg<strip::StripAct>),
    StripZoom(RepoId, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Overlay {
    Palette,
    Settings,
    Quick,
}

struct App {
    window_state: WindowState,
    bus: BusHandle,
    agents: AgentWiring,
    pool: Pool,
    db: Option<PathBuf>,
    pages: Pages,
    open: Vec<Page>,
    loose: Tabs,
    sides: Sides,
    code_prefs: CodePrefs,
    profiles: ProfileState,
    overlay: Option<Overlay>,
    palette: Palette,
    hud: Hud,
    rail: ProjectsView,
    projects: HashMap<RepoId, RepoView>,
    alerts: alerts::Alerts,
    settings: SettingsView,
    quick: views::quick::QuickView,
    look: Look,
    tab_strip: TabStrip,
    carried: Carried,
    background: Background,
    zone: mono_core::zone::LocalZone,
}

fn keyed(id: RepoId, task: Task<repo::Msg>) -> Task<Message> {
    task.map(move |m| Message::Project(id, m))
}

impl App {
    fn selected(&self) -> Option<&RepoView> {
        self.projects.get(&self.rail.model.selected()?)
    }

    fn on_selected(&mut self, f: impl FnOnce(&mut RepoView) -> Task<repo::Msg>) -> Task<Message> {
        let Some(id) = self.rail.model.selected() else {
            return Task::none();
        };
        match self.projects.get_mut(&id) {
            Some(v) => keyed(id, f(v)),
            None => Task::none(),
        }
    }

    fn set_look(&mut self, look: Look) {
        self.look = look;
        self.rail.follow(look);
        self.settings.follow(look);
        self.palette.follow(look);
        self.pages.look(look);
        for v in self.projects.values_mut() {
            v.follow(look);
        }
    }

    fn tabs(&self) -> &Tabs {
        self.selected().map_or(&self.loose, |v| &v.model.tabs)
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs()
            .active()
            .filter(|t| !matches!(t, Tab::Page(p) if !self.open.contains(p)))
    }

    fn front_page(&self) -> Option<Page> {
        match self.active_tab() {
            Some(Tab::Page(p)) => Some(*p),
            _ => None,
        }
    }

    fn page_covers(&self) -> bool {
        Pages::covers(self.front_page())
    }

    fn focus_tab(&mut self, tab: Tab) -> Task<Message> {
        if self.selected().is_some() {
            self.on_selected(|v| v.apply(repo_model::Msg::FocusTab(tab)))
        } else {
            self.loose.focus(&tab);
            Task::none()
        }
    }

    fn close_page(&mut self, p: Page) -> Task<Message> {
        self.open.retain(|q| *q != p);
        self.pages.closed(p);
        self.loose.close(&Tab::Page(p));
        let tab = Tab::Page(p);
        Task::batch(self.projects.iter_mut().map(|(id, v)| {
            let id = *id;
            v.apply(repo_model::Msg::CloseTab(tab.clone()))
                .map(move |m| Message::Project(id, m))
        }))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let was = self.overlay;
        let front_was = self.front_page();
        let stamp = self.search_stamp();
        let mut task = self.dispatch(message);
        task = Task::batch([task, self.reconcile()]);
        if stamp.is_some() && self.search_stamp() != stamp {
            let changed = views::search::model::Msg::Changed;
            let again = self.page_msg(PageMsg::Search(views::search::Msg::Model(changed)));
            task = Task::batch([task, again]);
        }
        let sig = self.strip_signature();
        if sig != self.tab_strip.strip_sig {
            self.tab_strip.strip_sig = sig;
            task = Task::batch([task, self.reveal_tabs()]);
        }
        let staged = self
            .pages
            .stage(front_was, self.front_page(), self.overlay.is_some());
        task = Task::batch([task, self.run_step(staged)]);
        if was == Some(Overlay::Settings) && self.overlay != Some(Overlay::Settings) {
            let closed = self
                .settings
                .update(views::settings::Msg::Model(
                    views::settings::model::Msg::Closed,
                ))
                .map(Message::Settings);
            return Task::batch([task, closed]);
        }
        task
    }

    fn reconcile(&mut self) -> Task<Message> {
        let mut task = Task::batch([
            self.shelve_rail(),
            self.spread_profile(),
            self.sync_alerts(),
            self.sync_tray(),
        ]);
        if self.profiles.pages_profile != self.window_profile() {
            task = Task::batch([task, self.profile_pages()]);
        }
        task = Task::batch([task, self.sync_place(), self.spread_leases()]);
        if let Some((slot, tab)) = &self.tab_strip.tab_hover
            && self.tab_at(*slot).as_ref() != Some(tab)
        {
            self.tab_strip.tab_hover = None;
        }
        task
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            iced::event::listen_with(chords::chord_of),
            Subscription::run_with(self.bus.clone(), bus::bus_events),
            Subscription::run_with(bus::ApprovalFeed(self.agents.clone()), bus::approval_notes)
                .map(Message::Approval),
            refreshers::watches(self),
            iced::window::close_requests().map(Message::Closing),
            Subscription::run(crate::tray::events).map(Message::Tray),
            self.pages.listen().map(Message::Page),
        ];
        if self.hud.visible() {
            subs.push(iced::window::frames().map(Message::Frame));
        }
        if self.projects.values().any(|v| v.holding().is_some()) {
            subs.push(iced::event::listen_with(dictation_release));
        }
        if self.sides.splitter.dragging() || self.sides.rail_splitter.dragging() {
            subs.push(iced::event::listen_with(window::drag_event));
        }
        Subscription::batch(subs)
    }
}

fn dictation_release(
    event: iced::Event,
    _: iced::event::Status,
    _: iced::window::Id,
) -> Option<Message> {
    use iced::keyboard::{self, Key, key::Named};
    use iced::mouse;
    let ends = match event {
        iced::Event::Keyboard(keyboard::Event::KeyReleased { key, .. }) => {
            key == Key::Named(Named::Space)
        }
        iced::Event::Mouse(mouse::Event::ButtonReleased(button)) => button == mouse::Button::Left,
        iced::Event::Window(iced::window::Event::Unfocused) => true,
        _ => false,
    };
    ends.then_some(Message::DictationReleased)
}

#[cfg(test)]
mod tests;
