use iced::widget::{column, container, opaque, row, stack};
use iced::{Element, Length};
use mono_core::layout::splits::Axis;

use super::{App, Message, Overlay, frame, strip, titlebar};
use crate::keymap::Action;
use crate::kit;
use crate::layout::{self, Pane};
use crate::pages::Page;
use crate::tabs::{SplitAct, Tab};
use crate::theme::{self, Look, color};
use crate::views;
use crate::views::projects;
use crate::views::repo::model::{self as repo_model};
use crate::views::repo::{self, RepoView};
use crate::widgets::splits;

fn faint<'a>(l: Look, s: &str) -> Element<'a, Message> {
    l.text(s.to_owned()).color(color(l.ink_faint())).into()
}

pub(super) const NO_PROJECT: &str = "No projects yet. Add a working directory with «+» next to Projects \
                          on the left, or run `monochrome <path>` in a terminal.";

impl App {
    pub(super) fn editor_keys(&self) -> bool {
        self.overlay.is_none()
            && self.window_state.quit.is_none()
            && self
                .selected()
                .is_none_or(|v| v.model.ask.is_none() && !v.model.takes_keys())
    }

    pub(super) fn view(&self) -> Element<'_, Message> {
        let l = self.look;
        let mut middle = row![];
        let mut lines = Vec::new();
        let mut x = 0.0;
        let working = self.working();
        let switcher = self.profile_bar();
        if self.sides.panes.is_open(Pane::Rail) {
            let w = self.sides.rail_splitter.width();
            let rail = self
                .rail
                .view_working(
                    l,
                    w,
                    |id| self.projects.get(&id).and_then(RepoView::rail_counter),
                    (&working, switcher.as_ref()),
                )
                .map(Message::Rail);
            middle = middle.push(
                frame::pane(
                    frame::Part::Rail,
                    side_block(l, rail),
                    l,
                    kit::block::ground(l),
                )
                .padding(iced::Padding::new(kit::block::GAP).right(0.0))
                .width(w + kit::block::GAP)
                .height(Length::Fill),
            );
            x += w + kit::block::GAP;
            lines.push((x + grip_offset(), Message::RailSplitterPressed));
        }
        let selected = self.selected();
        if let Some(v) = selected
            && self.sides.panes.is_open(Pane::Workspace)
        {
            let id = v.id();
            let w = self.sides.splitter.width();
            let body = v.workspace(l).map(move |m| Message::Project(id, m));
            middle = middle.push(
                frame::pane(
                    frame::Part::Workspace,
                    side_block(l, body),
                    l,
                    kit::block::ground(l),
                )
                .padding(iced::Padding::new(kit::block::GAP).right(0.0))
                .width(w + kit::block::GAP)
                .height(Length::Fill),
            );
            lines.push((
                x + w + kit::block::GAP + grip_offset(),
                Message::SplitterPressed,
            ));
        }
        let main = match selected {
            Some(v) => with_terminal(l, v, self.main_pane(l)),
            None => self.main_pane(l),
        };
        middle = middle.push(
            frame::pane(frame::Part::Main, main, l, kit::block::ground(l))
                .width(Length::Fill)
                .height(Length::Fill),
        );
        if let Some(v) = selected
            && self.sides.panes.is_open(Pane::Detail)
        {
            let id = v.id();
            let body = v.detail(l).map(move |m| Message::Project(id, m));
            middle = middle.push(
                frame::pane(
                    frame::Part::Detail,
                    side_block(l, column![frame::detail_header(l), body]),
                    l,
                    kit::block::ground(l),
                )
                .padding(iced::Padding::new(kit::block::GAP).left(0.0))
                .width(layout::DETAIL_W + kit::block::GAP)
                .height(Length::Fill),
            );
        }
        let middle = stack![middle.height(Length::Fill), frame::grips(lines)];
        let zoomed = selected.filter(|v| !self.page_covers() && v.session_zoomed());
        let frame = match zoomed {
            Some(v) => {
                let id = v.id();
                let page = v.session_tab(l).map(move |m| Message::Project(id, m));
                column![
                    frame::pane(frame::Part::Main, page, l, kit::block::ground(l))
                        .padding(kit::block::GAP)
                        .width(Length::Fill)
                        .height(Length::Fill)
                ]
            }
            None => column![middle.height(Length::Fill), self.status_bar(l)],
        };
        let title = selected.map_or_else(
            || "Monochrome".to_owned(),
            |v| format!("{} — Monochrome", v.name()),
        );
        let bar = titlebar::Bar {
            title,
            project: selected.map(|v| v.name().to_owned()),
            branch: selected.and_then(repo::RepoView::branch_chip),
            rail_open: self.sides.panes.is_open(Pane::Rail),
            bell: (self.alerts.feed.unread(), self.alerts.bell),
        };
        let frame = column![titlebar::view(l, bar), frame];
        let root = container(frame)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(crate::glass::fill(l, l.bg(), crate::glass::WINDOW).into()),
                text_color: Some(color(l.ink())),
                ..Default::default()
            });
        let mut layers = vec![root.into()];
        match self.overlay {
            Some(Overlay::Palette) => layers.push(opaque(self.palette.view(
                l,
                Message::PaletteInput,
                Message::Run,
                Message::PaletteScrolled,
                Message::Shade,
            ))),
            Some(Overlay::Settings) => {
                let card = self.settings.view(l).map(Message::Settings);
                layers.push(opaque(stack![kit::popover::shade(Message::Shade), card]));
            }
            Some(Overlay::Quick) => {
                let card = self.quick_card(l);
                layers.push(opaque(stack![kit::popover::shade(Message::Shade), card]));
            }
            None => {}
        }
        if let Some(b) = switcher
            .as_ref()
            .filter(|b| b.open && zoomed.is_none() && self.sides.panes.is_open(Pane::Rail))
        {
            let origin = iced::Point::new(kit::block::GAP, titlebar::height(l) + kit::block::GAP);
            let w = self.sides.rail_splitter.width();
            let menu = projects::profile_menu(l, b, origin, w);
            layers.push(opaque(menu.map(Message::Rail)));
        }
        let selected = selected.filter(|_| !self.page_covers());
        if let Some(v) = selected {
            let id = v.id();
            if let Some(panel) = v.ci_view(l) {
                layers.push(panel.map(move |m| Message::Project(id, m)));
            }
            if let Some(panel) = v.usage_view(l) {
                layers.push(panel.map(move |m| Message::Project(id, m)));
            }
            if let Some(panel) = v.context_view(l) {
                layers.push(panel.map(move |m| Message::Project(id, m)));
            }
            let under_chip = titlebar::chip_anchor(l, v.name());
            if let Some(pop) = v.branch_view(l, under_chip) {
                layers.push(opaque(pop.map(move |m| Message::Project(id, m))));
            }
            for layer in [
                v.finder_view(l),
                v.menu_view(l),
                v.branch_menu_view(l),
                v.attach_menu_view(l),
                v.explorer_menu_view(l),
                v.changes_menu_view(l),
                v.start_menu_view(l),
                v.session_menu_view(l),
                v.history_menu_view(l),
                v.clip_menu_view(l),
                v.ask_view(l),
            ]
            .into_iter()
            .flatten()
            {
                layers.push(opaque(layer.map(move |m| Message::Project(id, m))));
            }
        }
        if let Some(layer) = self.pages.layer(self.front_page(), l) {
            layers.push(opaque(layer.map(Message::Page)));
        }
        if let Some(layer) = self.rail.overlay(l) {
            layers.push(opaque(layer.map(Message::Rail)));
        }
        if let Some(open) = &self.tab_strip.strip_menu {
            layers.push(opaque(strip::menu_view(l, open)));
        }
        if self.overlay.is_none()
            && let Some(toasts) = self.toasts_view(l)
        {
            layers.push(toasts);
        }
        if let Some(bell) = self.bell_view(l) {
            layers.push(opaque(bell));
        }
        if let Some(saving) = self.window_state.quit {
            let files = self.dirty_files();
            layers.push(opaque(repo::chrome::ask(
                l,
                &files,
                saving,
                Message::QuitAnswer,
            )));
        }
        if self.hud.visible() {
            layers.push(self.hud.view(l));
        }
        layers.push(titlebar::edges());
        stack(layers).into()
    }

    pub(super) fn main_pane(&self, l: Look) -> Element<'_, Message> {
        let Some(v) = self.selected() else {
            let items = self.page_tabs(None, 0);
            let bar = (!items.is_empty()).then(|| strip::strip(l, &items, None, 0.0, None));
            return column![]
                .push(bar)
                .push(self.main_body(l))
                .spacing(kit::block::GAP)
                .padding(kit::block::GAP)
                .height(Length::Fill)
                .into();
        };
        let id = v.id();
        let tabs = &v.model.tabs;
        let layout = tabs.layout();
        let focus = layout.focus();
        let zoomed = tabs.zoomed();
        let page = self.front_page();
        let project = move |m: repo_model::Msg| Message::Project(id, m.into());
        let names: Vec<String> = self
            .rail
            .model
            .projects()
            .into_iter()
            .map(|p| p.1)
            .collect();
        let backdrop = views::repo::empty::Backdrop {
            picture: self.rail.model.background(),
            projects: &names,
            focused: self.window_state.focused,
        };
        let group_view = |g: &mono_core::layout::splits::Group<Tab>| -> Element<'_, Message> {
            let focused = g.id == focus;
            let items = self.group_items(v, g, focused, page);
            let gid = g.id;
            let scroll: strip::OnScroll<'_> =
                Box::new(move |vp| Message::StripScrolled(id, gid, vp));
            let bar = (!items.is_empty()).then(|| {
                strip::strip_with_menu(
                    l,
                    &items,
                    Some(id),
                    Some((strip::strip_id(id, gid), scroll)),
                    self.tab_strip
                        .strips
                        .get(&(id, gid))
                        .map_or(0.0, |s| s.offset),
                    Some(strip::buttons(l, id, gid, zoomed == Some(gid))),
                )
            });
            let body = match page {
                Some(p) if focused => self.page(l, p),
                _ => v
                    .group_view(l, g.id, self.editor_keys(), &backdrop)
                    .map(move |m| Message::Project(id, m)),
            };
            let session =
                page.is_none_or(|_| !focused) && matches!(g.active_tab(), Some(Tab::Session));
            let own = page.is_some() && focused;
            let body = if session || own {
                body
            } else {
                kit::block::block(l, kit::block::Level::Body, body)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            };
            column![]
                .push(bar)
                .push(body)
                .spacing(kit::block::GAP)
                .padding(kit::block::GAP)
                .height(Length::Fill)
                .into()
        };
        if let Some(g) = zoomed.and_then(|z| layout.group(z)) {
            return group_view(g);
        }
        let children = layout.groups().into_iter().map(group_view).collect();
        let mut view = splits::Splits::new(
            splits::Shape::of(layout.root()),
            children,
            move |split, first, total| {
                project(repo_model::Msg::Split(SplitAct::Resize {
                    split,
                    first,
                    total,
                }))
            },
        )
        .look(l);
        if tabs.dragging() {
            view = view.on_drop(move |zone| project(repo_model::Msg::Split(SplitAct::Drop(zone))));
        }
        view.into()
    }

    pub(super) fn main_body(&self, l: Look) -> Element<'_, Message> {
        if let Some(Tab::Page(p)) = self.active_tab() {
            return self.page(l, *p);
        }
        let say: Element<'_, Message> = match self.rail.model.selected() {
            Some(_) => faint(l, "opening…"),
            None if !self.rail.model.is_loaded() => faint(l, "reading projects…"),
            None => l.text(NO_PROJECT).color(color(l.ink_muted())).into(),
        };
        kit::block::body(l, say)
    }

    pub(super) fn page(&self, l: Look, p: Page) -> Element<'_, Message> {
        self.pages.page(p, l).map(Message::Page)
    }

    pub(super) fn vector_light<'a>(&self, l: Look) -> Element<'a, Message> {
        let p = self
            .settings
            .embed
            .vectors
            .as_ref()
            .map(mono_agents::embed::index::IndexHandle::progress);
        let state = views::settings::tools::vector_state(p.as_ref());
        let dot = l
            .text("●")
            .size(l.meta())
            .color(color(views::settings::tools::tone(l, &state)));
        let word = l
            .text(views::settings::tools::LIGHT)
            .size(l.meta())
            .color(color(l.ink_muted()));
        let face = kit::status::pressable_with(
            l,
            vec![
                row![
                    crate::icons::ui::bare(crate::icons::ui::Ui::Diamond, l.icon_sm())
                        .color(color(l.ink_muted())),
                    word,
                    dot
                ]
                .spacing(4)
                .align_y(iced::alignment::Vertical::Center)
                .into(),
            ],
            Message::Run(Action::OpenSettings),
        );
        let tip = format!("Memory search: {}", state.detail());
        kit::tip::with_tip(l, face, tip, iced::widget::tooltip::Position::Top)
    }

    pub(super) fn status_bar<'a>(&'a self, l: Look) -> Element<'a, Message> {
        let Some(v) = self.selected() else {
            return frame::status_bar(l, Vec::new(), None, vec![self.vector_light(l)]);
        };
        let id = v.id();
        let to_app = |e: Element<'a, repo::Msg>| e.map(move |m| Message::Project(id, m));
        let left = v.status_left(l).into_iter().map(to_app).collect();
        let mut right: Vec<Element<'a, Message>> =
            v.status_right(l).into_iter().map(to_app).collect();
        let title = |s: &str| self.session_title(s);
        let trouble = self
            .settings
            .sync
            .status()
            .and_then(|s| views::settings::sync::trouble(s, &title));
        if let Some(t) = trouble {
            let part = kit::status::Part::muted(l, Some(crate::icons::ui::Ui::ArrowsClockwise), t)
                .all_in(theme::WARNING);
            let open = Message::Run(Action::OpenSettings);
            right.insert(0, kit::status::pressable(l, vec![part], Some(open)));
        }
        right.push(self.vector_light(l));
        frame::status_bar(l, left, v.status_notice(l).map(to_app), right)
    }
}

fn side_block<'a>(l: Look, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    kit::block::block(l, kit::block::Level::Body, content)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn grip_offset() -> f32 {
    (kit::block::GAP - kit::line::HAIRLINE) / 2.0
}

fn with_terminal<'a>(l: Look, v: &'a RepoView, main: Element<'a, Message>) -> Element<'a, Message> {
    let id = v.id();
    let resize = move |_, first, total| Message::Project(id, repo::Msg::TermResize(first, total));
    if !v.term.terminal_open() {
        return splits::Splits::new(splits::Shape::Leaf(0), vec![main], resize)
            .look(l)
            .into();
    }
    let shape = splits::Shape::Split {
        id: 0,
        axis: Axis::Column,
        ratio: v.term.terminal_ratio(),
        first: Box::new(splits::Shape::Leaf(0)),
        second: Box::new(splits::Shape::Leaf(1)),
    };
    let pane = container(v.terminal_pane(l).map(move |m| Message::Project(id, m)))
        .padding(iced::Padding::new(kit::block::GAP).top(0.0))
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    splits::Splits::new(shape, vec![main, pane], resize)
        .look(l)
        .into()
}
