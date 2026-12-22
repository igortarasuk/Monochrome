use iced::{Task, window};

use super::strip::StripMenu;
use super::{App, Message, alerts};
use crate::layout::Pane;
use crate::tabs::Tab;
use crate::views::repo::RepoView;
use crate::widgets::menu;

impl App {
    pub(super) fn dispatch(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Chord(..) | Message::Pressed | Message::Modifiers(_)
                if self.window_state.main.is_none() =>
            {
                Task::none()
            }
            Message::Focus(id, _) if self.window_state.main != Some(id) => Task::none(),
            Message::Chord(chord, status) => {
                self.window_state.focused = true;
                self.on_chord(chord, status)
            }
            Message::Pressed => {
                self.window_state.focused = true;
                self.on_selected(|v| {
                    v.pressed();
                    Task::none()
                })
            }
            Message::Run(action) => {
                self.overlay = None;
                self.perform(action)
            }
            Message::Bus(event) => self.bus_msg(&event),
            Message::BusLagged(n) => self.bus_lagged(n),
            Message::Approval(note) => {
                self.approval(&note);
                Task::none()
            }
            Message::Backend(info) => {
                tracing::info!("{info}");
                Task::none()
            }
            Message::Frame(at) => {
                self.frame(at);
                Task::none()
            }
            Message::DictationReleased => self.dictation_released(),
            Message::PaletteInput(query) => self.palette.typed(query),
            Message::Shade => {
                self.overlay = None;
                Task::none()
            }
            Message::PaletteScrolled(viewport) => {
                self.palette.scrolled(viewport);
                Task::none()
            }
            Message::Rail(msg) => self.rail_msg(msg),
            Message::Project(id, msg) => self.project_msg(id, msg),
            Message::Settings(msg) => self.settings_msg(msg),
            Message::Page(msg) => self.page_msg(msg),
            Message::PlannerReady(r) => self.planner_ready(r),
            Message::Quick(msg) => self.quick_apply(msg),
            Message::FocusPage(p) => self.focus_tab(Tab::Page(p)),
            Message::ClosePage(p) => self.close_page(p),
            Message::FocusPanel => {
                let open = self.show_pane(Pane::Workspace);
                Task::batch([open, self.on_selected(RepoView::focus_panel)])
            }
            Message::Alert(m) => self.alert_msg(m),
            Message::AlertPermission(p) => {
                self.alert_permission(p);
                Task::none()
            }
            Message::Modifiers(m) => {
                self.window_state.modifiers = m;
                Task::none()
            }
            Message::Focus(_, on) => {
                self.window_state.focused = on;
                if on {
                    alerts::ask_permission(&self.pool, false)
                } else {
                    Task::none()
                }
            }
            Message::CloseRequested => self.close_requested(),
            Message::Closing(id) => self.window_closing(id),
            Message::Tray(event) => self.tray_event(event),
            Message::Placed(id, placed) => self.window_state.placed(id, placed),
            Message::QuitAnswer(a) => self.quit_answer(a),
            Message::WindowDrag => self.window_state.on_main(window::drag),
            Message::WindowMaximize => self.window_state.on_main(window::toggle_maximize),
            Message::WindowMinimize => self.window_state.on_main(|id| window::minimize(id, true)),
            Message::WindowResize(d) => self
                .window_state
                .on_main(move |id| window::drag_resize(id, d)),
            Message::SplitterPressed => {
                self.sides.splitter.press();
                Task::none()
            }
            Message::RailSplitterPressed => {
                self.sides.rail_splitter.press();
                Task::none()
            }
            Message::SplitterMoved(x) => {
                self.sides.splitter.moved(x);
                self.sides.rail_splitter.moved(x);
                Task::none()
            }
            Message::SplitterReleased => {
                Task::batch([self.workspace_released(), self.rail_released()])
            }
            Message::WidthLoaded(saved) => {
                if let Some(w) = saved {
                    self.sides.splitter.restore(w);
                }
                self.relayout_selected()
            }
            Message::RailWidthLoaded(saved) => {
                if let Some(w) = saved {
                    self.sides.rail_splitter.restore(w);
                }
                self.relayout_selected()
            }
            Message::IgnoredLoaded(saved) => match saved {
                Some(show) => self.set_show_ignored(show),
                None => Task::none(),
            },
            Message::WindowProfileLoaded(saved) => {
                if self.profiles.window_profile.is_none() {
                    self.profiles.window_profile = saved;
                }
                Task::none()
            }
            Message::WidthSaved(result) => {
                warn_unsaved(result, "workspace width");
                Task::none()
            }
            Message::RailWidthSaved(result) => {
                warn_unsaved(result, "rail width");
                Task::none()
            }
            Message::IgnoredSaved(result) => {
                warn_unsaved(result, "show-ignored choice");
                Task::none()
            }
            Message::WindowProfileSaved(result) => {
                warn_unsaved(result, "window profile");
                Task::none()
            }
            Message::TabHover(slot, tab, on) => {
                if on {
                    self.tab_strip.tab_hover = Some((slot, tab));
                } else if self.tab_strip.hovered(slot, &tab) {
                    self.tab_strip.tab_hover = None;
                }
                Task::none()
            }
            Message::StripScrolled(id, group, viewport) => {
                let st = self.tab_strip.strips.entry((id, group)).or_default();
                st.offset = viewport.absolute_offset().x;
                st.width = Some(viewport.bounds().width);
                self.reveal_tabs()
            }
            Message::StripMenu {
                project,
                group,
                kind,
                at,
            } => {
                self.tab_strip.strip_menu = Some(StripMenu {
                    project,
                    group,
                    kind,
                    at,
                    nav: menu::Nav::default(),
                });
                Task::none()
            }
            Message::StripNav(m) => self.strip_nav(m),
            Message::StripZoom(id, group) => self.strip_zoom(id, group),
            Message::RefreshPeriod(period) => {
                self.background.refresh = Some(period);
                self.sync_refresher()
            }
            Message::RefresherStarted(seq, result) => self.refresher_started(seq, result),
            Message::PipelineRefresherStarted(seq, result) => {
                self.pipeline_refresher_started(seq, result)
            }
            Message::Pipelines(found) => self.pipelines_found(found),
            Message::Diagnostics(found) => self.lints_found(found),
        }
    }
    pub(super) fn dictation_released(&mut self) -> Task<Message> {
        let held: Vec<_> = self
            .projects
            .iter()
            .filter_map(|(id, v)| v.holding().map(|tab| (*id, tab)))
            .collect();
        let mut tasks = Vec::new();
        for (id, tab) in held {
            let up = crate::views::session::Msg::DictateUp(tab);
            tasks.push(self.project_msg(id, crate::views::repo::Msg::Session(up)));
        }
        Task::batch(tasks)
    }
}

fn warn_unsaved(result: Result<(), String>, what: &str) {
    if let Err(e) = result {
        tracing::warn!("{what} not saved: {e}");
    }
}
