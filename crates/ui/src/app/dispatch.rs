use iced::{Task, window};

use super::strip::StripMenu;
use super::{App, Message, alerts, keyed};
use crate::keymap::{Action, GroupAction};
use crate::layout::Pane;
use crate::tabs::{SplitAct, Tab};
use crate::views::repo::RepoView;
use crate::views::repo::model::{self as repo_model};
use crate::widgets::menu;

impl App {
    pub(super) fn dispatch(&mut self, message: Message) -> Task<Message> {
        match message {
            // With the window closed, the only keys and clicks are the popup's.
            Message::Chord(..) | Message::Pressed | Message::Modifiers(_)
                if self.main.is_none() =>
            {
                Task::none()
            }
            // A closing popup or a closed window says it lost the keyboard late: that is not the
            // main window's.
            Message::Focus(id, _) if self.main != Some(id) => Task::none(),
            Message::Chord(chord, status) => {
                self.focused = true;
                self.on_chord(chord, status)
            }
            Message::Pressed => {
                self.focused = true;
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
                self.modifiers = m;
                Task::none()
            }
            Message::Focus(_, on) => {
                self.focused = on;
                if on {
                    alerts::ask_permission(&self.pool, false)
                } else {
                    Task::none()
                }
            }
            Message::CloseRequested => self.close_requested(),
            Message::Closing(id) => self.window_closing(id),
            Message::Tray(event) => self.tray_event(event),
            Message::Placed(id, placed) => self.placed(id, placed),
            Message::QuitAnswer(a) => self.quit_answer(a),
            Message::WindowDrag => self.on_main(window::drag),
            Message::WindowMaximize => self.on_main(window::toggle_maximize),
            Message::WindowMinimize => self.on_main(|id| window::minimize(id, true)),
            Message::WindowResize(d) => self.on_main(move |id| window::drag_resize(id, d)),
            Message::SplitterPressed => {
                self.splitter.press();
                Task::none()
            }
            Message::RailSplitterPressed => {
                self.rail_splitter.press();
                Task::none()
            }
            Message::SplitterMoved(x) => {
                self.splitter.moved(x);
                self.rail_splitter.moved(x);
                Task::none()
            }
            Message::SplitterReleased => {
                Task::batch([self.workspace_released(), self.rail_released()])
            }
            Message::WidthLoaded(saved) => {
                if let Some(w) = saved {
                    self.splitter.restore(w);
                }
                self.relayout_selected()
            }
            Message::RailWidthLoaded(saved) => {
                if let Some(w) = saved {
                    self.rail_splitter.restore(w);
                }
                self.relayout_selected()
            }
            Message::IgnoredLoaded(saved) => match saved {
                Some(show) => self.set_show_ignored(show),
                None => Task::none(),
            },
            Message::WindowProfileLoaded(saved) => {
                if self.window_profile.is_none() {
                    self.window_profile = saved;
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
                    self.tab_hover = Some((slot, tab));
                } else if self.hovered(slot, &tab) {
                    self.tab_hover = None;
                }
                Task::none()
            }
            Message::StripScrolled(id, group, viewport) => {
                let st = self.strips.entry((id, group)).or_default();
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
                self.strip_menu = Some(StripMenu {
                    project,
                    group,
                    kind,
                    at,
                    nav: menu::Nav::default(),
                });
                Task::none()
            }
            Message::StripNav(m) => self.strip_nav(m),
            Message::StripZoom(id, group) => {
                if self.rail.model.selected() != Some(id) {
                    return Task::none();
                }
                let focus = keyed(
                    id,
                    self.projects.get_mut(&id).map_or_else(Task::none, |v| {
                        v.apply(repo_model::Msg::Split(SplitAct::FocusGroup(group)))
                    }),
                );
                focus.chain(self.perform(Action::Group(GroupAction::Zoom)))
            }
            Message::RefreshPeriod(period) => {
                self.refresh = Some(period);
                self.sync_refresher()
            }
            Message::RefresherStarted(seq, result) => {
                match result {
                    Ok(started) => self.refresher.started(seq, started),
                    Err(why) => {
                        tracing::warn!("merge request refresher: {why}");
                        self.refresher.failed(seq);
                    }
                }
                Task::none()
            }
            Message::PipelineRefresherStarted(seq, result) => {
                match result {
                    Ok(started) => self.pipeline_refresher.started(seq, started),
                    Err(why) => {
                        tracing::warn!("pipeline refresher: {why}");
                        self.pipeline_refresher.failed(seq);
                    }
                }
                Task::none()
            }
            Message::Pipelines(found) => self.pipelines_found(found),
            Message::Diagnostics(found) => self.lints_found(found),
        }
    }
}

fn warn_unsaved(result: Result<(), String>, what: &str) {
    if let Err(e) = result {
        tracing::warn!("{what} not saved: {e}");
    }
}
