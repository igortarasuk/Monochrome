use iced::widget::scrollable::Viewport;
use iced::widget::text::Wrapping;
use iced::widget::{button, container, mouse_area, row, space};
use iced::{Element, Length, Point, Task};
use mono_core::domain::RepoId;

use super::{App, Message, TabStrip, keyed};
use crate::icons::ui::{self, Ui};
use crate::keymap::Action;
use crate::keymap::GroupAction;
use crate::pages::Page;
use crate::tabs::SplitAct;
use crate::tabs::{
    self, TAB_GAP, TAB_SPACING, Tab, TabIcon, close_rect, elide_middle, tab_height, tab_width,
    title_room,
};
use crate::theme::{self, Look, color};
use crate::views::repo::RepoView;
use crate::views::repo::model::{self as repo_model};
use crate::widgets::menu::{self, Item, Nav, Trigger};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TabSlot {
    pub(super) group: Option<u32>,
    pub(super) ix: usize,
}

#[derive(Clone, Debug)]
pub(super) struct TabItem {
    pub(super) tab: Tab,
    pub(super) slot: TabSlot,
    pub(super) icon: TabIcon,
    pub(super) on: bool,
    pub(super) dirty: bool,
    pub(super) preview: bool,
    pub(super) hovered: bool,
    pub(super) hits: Option<usize>,
    pub(super) label: Option<String>,
    pub(super) press: Message,
    pub(super) close: Message,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StripKind {
    Plus,
    Split,
    Tab(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StripAct {
    NewFile,
    OpenFile,
    SearchProject,
    NewTerminal,
    Group(GroupAction),
    Close,
    CloseOthers,
    CloseAll,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct StripMenu {
    pub(super) project: RepoId,
    pub(super) group: u32,
    pub(super) kind: StripKind,
    pub(super) at: Point,
    pub(super) nav: Nav,
}

pub(super) fn items(kind: StripKind) -> Vec<Item<StripAct, ()>> {
    let hinted =
        |label: &str, act, chord: &str| Item::act(label, act).hint(&crate::keymap::keys(chord));
    match kind {
        StripKind::Plus => vec![
            hinted("New File", StripAct::NewFile, "Ctrl+N"),
            hinted("Open File", StripAct::OpenFile, "Ctrl+O"),
            hinted("Search Project", StripAct::SearchProject, "Ctrl+Shift+F"),
            Item::Sep,
            Item::act("New Terminal", StripAct::NewTerminal),
        ],
        StripKind::Split => vec![
            hinted(
                "Split Right",
                StripAct::Group(GroupAction::SplitRight),
                "Ctrl+\\",
            ),
            Item::act("Split Left", StripAct::Group(GroupAction::SplitLeft)),
            Item::act("Split Up", StripAct::Group(GroupAction::SplitUp)),
            hinted(
                "Split Down",
                StripAct::Group(GroupAction::SplitDown),
                "Ctrl+Shift+\\",
            ),
        ],
        StripKind::Tab(_) => vec![
            hinted("Close", StripAct::Close, "Ctrl+W"),
            Item::act("Close Others", StripAct::CloseOthers),
            Item::act("Close All", StripAct::CloseAll),
        ],
    }
}

pub(super) fn strip_id(project: RepoId, group: u32) -> iced::widget::Id {
    iced::widget::Id::from(format!("strip-{project:?}-{group}"))
}

fn icon_w(l: Look) -> f32 {
    (l.ui * 1.6).round()
}

fn full_title(item: &TabItem) -> String {
    match (&item.tab, item.hits, &item.label) {
        (_, _, Some(label)) => label.clone(),
        (Tab::Search, Some(n), None) => format!("{} · {n}", item.tab.title()),
        _ => item.tab.title(),
    }
}

fn title(l: Look, item: &TabItem) -> String {
    elide_middle(&full_title(item), title_room(l.ui, icon_w(l)))
}

pub(super) fn fitted(l: Look, items: &[TabItem], room: f32) -> Vec<f32> {
    let floors: Vec<f32> = items
        .iter()
        .map(|i| tabs::tab_floor(full_title(i).chars().count(), l.ui, icon_w(l)))
        .collect();
    tabs::fit_widths(&widths(l, items), &floors, room, TAB_SPACING)
}

pub(super) fn widths(l: Look, items: &[TabItem]) -> Vec<f32> {
    items
        .iter()
        .map(|i| {
            let n = title(l, i).chars().count();
            if n < full_title(i).chars().count() {
                tabs::TAB_MAX
            } else {
                tab_width(n, l.ui, icon_w(l))
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Close,
    Dot,
    Empty,
}

pub(super) fn close_mark(item: &TabItem) -> Mark {
    if item.hovered || (item.on && !item.dirty) {
        Mark::Close
    } else if item.dirty {
        Mark::Dot
    } else {
        Mark::Empty
    }
}

pub(super) fn accent_id() -> iced::widget::Id {
    iced::widget::Id::new("tab-accent")
}

pub(super) fn dot_id() -> iced::widget::Id {
    iced::widget::Id::new("tab-dot")
}

pub(super) fn icon_id() -> iced::widget::Id {
    iced::widget::Id::new("tab-icon")
}

pub(super) fn bar_id() -> iced::widget::Id {
    iced::widget::Id::new("tab-strip")
}

fn swatch<'a>(w: f32, h: f32, tone: u32, radius: f32) -> iced::widget::Container<'a, Message> {
    container(space().width(w).height(h)).style(move |_| container::Style {
        background: Some(color(tone).into()),
        border: iced::Border {
            radius: radius.into(),
            ..iced::Border::default()
        },
        ..Default::default()
    })
}

fn title_font(preview: bool) -> iced::Font {
    iced::Font {
        style: if preview {
            iced::font::Style::Italic
        } else {
            iced::font::Style::Normal
        },
        ..theme::ui_font()
    }
}

fn tab_view<'a>(l: Look, item: &TabItem, w: f32, project: Option<RepoId>) -> Element<'a, Message> {
    let h = tab_height(l);
    let on = item.on;
    let side = ui::size(l);
    let glyph: Element<'a, Message> = match item.icon {
        TabIcon::File(icon) => crate::icons::view(l, icon, l.ui, false),
        TabIcon::Glyph(g) => ui::view(l, g, side).into(),
    };
    let icon = container(glyph).center_x(side).center_y(side).id(icon_id());
    let mark = close_mark(item);
    let hit = close_rect(w, h - ACCENT_H);
    let tone = color(l.ink_muted());
    let dot = (l.ui * 8.0 / 13.0).round();
    let face: Element<'a, Message> = match mark {
        Mark::Close => ui::view(l, Ui::X, ui::size(l) - 2.0).color(tone).into(),
        Mark::Dot => swatch(dot, dot, l.ink_muted(), dot / 2.0)
            .id(dot_id())
            .into(),
        Mark::Empty => space().into(),
    };
    let close = container(face).center_x(hit.width).center_y(hit.height);
    let close: Element<'a, Message> = if mark == Mark::Close {
        button(close)
            .padding(0)
            .width(hit.width)
            .height(hit.height)
            .style(button::text)
            .on_press(item.close.clone())
            .into()
    } else {
        close.into()
    };
    let room = tabs::title_chars(w, l.ui, icon_w(l)).min(title_room(l.ui, icon_w(l)));
    let label = l
        .text(elide_middle(&full_title(item), room))
        .font(title_font(item.preview))
        .color(color(if on { l.ink_strong() } else { l.ink_muted() }))
        .wrapping(Wrapping::None);
    let body = row![
        container(icon).width(icon_w(l)),
        container(label).width(Length::Fill).clip(true),
        close,
    ]
    .spacing(TAB_GAP)
    .align_y(iced::alignment::Vertical::Center)
    .padding([0.0, w - hit.x - hit.width])
    .height(h - ACCENT_H);
    let bg = if on {
        l.bg()
    } else {
        crate::kit::block::tone(l, crate::kit::block::Level::Bar)
    };
    let face = crate::glass::fill(l, bg, crate::glass::PANE);
    let mut tab = crate::kit::line::accent_tab(l, on, face, body)
        .width(w)
        .height(h);
    if on {
        tab = tab.id(accent_id());
    }
    let area = mouse_area(tab)
        .on_press(item.press.clone())
        .on_middle_press(item.close.clone())
        .on_enter(Message::TabHover(item.slot, item.tab.clone(), true))
        .on_exit(Message::TabHover(item.slot, item.tab.clone(), false))
        .interaction(iced::mouse::Interaction::Pointer);
    match (project, item.slot.group, &item.tab) {
        (_, _, Tab::Page(_)) | (None, _, _) | (_, None, _) => area.into(),
        (Some(project), Some(group), _) => {
            let ix = item.slot.ix;
            Trigger::new(area, move |at| Message::StripMenu {
                project,
                group,
                kind: StripKind::Tab(ix),
                at,
            })
            .into()
        }
    }
}

pub(super) const MARK_W: f32 = 12.0;
const ACCENT_H: f32 = crate::kit::line::ACCENT_LINE;

pub(super) type OnScroll<'a> = Box<dyn Fn(Viewport) -> Message + 'a>;

pub(super) fn strip<'a>(
    l: Look,
    items: &[TabItem],
    scroll: Option<(iced::widget::Id, OnScroll<'a>)>,
    offset: f32,
    end: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    strip_with_menu(l, items, None, scroll, offset, end)
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Geometry {
    pub(super) widths: Vec<f32>,
    pub(super) total: f32,
    pub(super) view: f32,
    pub(super) offset: f32,
    pub(super) over: bool,
}

impl Geometry {
    pub(super) fn of(l: Look, items: &[TabItem], bar: f32, offset: f32) -> Self {
        let widths = fitted(l, items, bar);
        let total: f32 = widths.iter().map(|w| w + TAB_SPACING).sum();
        let over = total > bar;
        let view = if over { bar - 2.0 * MARK_W } else { bar };
        let offset = offset.clamp(0.0, (total - view).max(0.0));
        Self {
            widths,
            total,
            view,
            offset,
            over,
        }
    }

    pub(super) fn of_view(l: Look, items: &[TabItem], view: f32, offset: f32) -> Self {
        Self::of(l, items, view + 2.0 * MARK_W, offset)
    }

    pub(super) fn hidden_left(&self) -> bool {
        self.over && self.offset > 0.5
    }

    pub(super) fn hidden_right(&self) -> bool {
        self.over && self.total > self.offset + self.view + 0.5
    }

    pub(super) fn reveal(&self, active: usize) -> Option<f32> {
        let x = tabs::reveal_offset(&self.widths, active, self.offset, self.view)?;
        Some(x.min(self.total - self.view).max(0.0))
    }
}

fn gutter<'a>(l: Look, shown: bool, glyph: Ui) -> Element<'a, Message> {
    let face: Element<'a, Message> = if shown {
        ui::view(l, glyph, l.meta()).into()
    } else {
        space().into()
    };
    container(face)
        .center_x(MARK_W)
        .center_y(tab_height(l))
        .into()
}

pub(super) fn strip_with_menu<'a>(
    l: Look,
    items: &[TabItem],
    project: Option<RepoId>,
    scroll: Option<(iced::widget::Id, OnScroll<'a>)>,
    offset: f32,
    end: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let h = tab_height(l);
    let items = items.to_vec();
    let scroll = scroll.map(|(id, f)| (id, std::rc::Rc::new(f)));
    let bar = iced::widget::responsive(move |size| {
        let g = Geometry::of(l, &items, size.width, offset);
        let tabs = row(items.iter().zip(&g.widths).flat_map(|(i, w)| {
            [
                tab_view(l, i, *w, project),
                swatch(TAB_SPACING, h, l.border(), 0.0).into(),
            ]
        }));
        let mut bar = crate::kit::scroll::horizontal(tabs, crate::kit::scroll::STRIP, None)
            .width(Length::Fill);
        if let Some((id, on_scroll)) = &scroll {
            let on_scroll = on_scroll.clone();
            bar = bar.id(id.clone()).on_scroll(move |v| on_scroll(v));
        }
        if !g.over {
            return bar.into();
        }
        row![
            gutter(l, g.hidden_left(), Ui::CaretLeft),
            bar,
            gutter(l, g.hidden_right(), Ui::CaretRight),
        ]
        .align_y(iced::alignment::Vertical::Center)
        .into()
    });
    let mut line = row![container(bar).width(Length::Fill).height(h)]
        .align_y(iced::alignment::Vertical::Center);
    if let Some(end) = end {
        line = line.push(end);
    }
    let bar = container(line).height(h).width(Length::Fill);
    crate::kit::block::block(l, crate::kit::block::Level::Bar, bar)
        .width(Length::Fill)
        .id(bar_id())
        .into()
}

pub(super) fn buttons<'a>(
    l: Look,
    project: RepoId,
    group: u32,
    zoomed: bool,
) -> Element<'a, Message> {
    let glyph = |g: Ui| {
        container(ui::view(l, g, ui::size(l)))
            .center_x(l.ctrl())
            .center_y(l.ctrl())
    };
    let menu_button = |g: Ui, kind| {
        Trigger::on_left(glyph(g), move |at| Message::StripMenu {
            project,
            group,
            kind,
            at,
        })
    };
    let zoom = button(glyph(if zoomed {
        Ui::ArrowsInSimple
    } else {
        Ui::ArrowsOutSimple
    }))
    .padding(0)
    .style(button::text)
    .on_press(Message::StripZoom(project, group));
    row![
        menu_button(Ui::Plus, StripKind::Plus),
        menu_button(Ui::Columns, StripKind::Split),
        zoom
    ]
    .align_y(iced::alignment::Vertical::Center)
    .padding([0.0, theme::MAX_PAD / 2.0])
    .into()
}

pub(super) fn menu_view<'a>(l: Look, open: &StripMenu) -> Element<'a, Message> {
    menu::view_plain(
        l,
        items(open.kind),
        open.nav.clone(),
        menu::Placement::At(open.at),
    )
    .map(Message::StripNav)
}

pub(super) fn reveal(l: Look, items: &[TabItem], offset: f32, view: f32) -> Option<f32> {
    let active = items.iter().position(|i| i.on)?;
    Geometry::of_view(l, items, view, offset).reveal(active)
}

#[derive(Clone, Debug, Default)]
pub(super) struct StripState {
    pub(super) offset: f32,
    pub(super) width: Option<f32>,
    pub(super) seen: Option<(Tab, usize)>,
    pub(super) pending: bool,
}

pub(super) type StripSig = (Vec<(u32, Option<Tab>, usize)>, Option<Tab>);

impl App {
    pub(super) fn strip_nav(&mut self, m: menu::Msg<StripAct>) -> Task<Message> {
        let Some(open) = &mut self.tab_strip.strip_menu else {
            return Task::none();
        };
        match m {
            menu::Msg::Act(act) => self.strip_pick(act),
            menu::Msg::Hover(path) => {
                open.nav.hover(&path);
                Task::none()
            }
            menu::Msg::Open(path) => {
                let items = items(open.kind);
                open.nav.open(&path, &items);
                Task::none()
            }
            menu::Msg::Dismiss => {
                self.tab_strip.strip_menu = None;
                Task::none()
            }
        }
    }

    pub(super) fn strip_pick(&mut self, act: StripAct) -> Task<Message> {
        let Some(open) = self.tab_strip.strip_menu.take() else {
            return Task::none();
        };
        if self.rail.model.selected() != Some(open.project) {
            return Task::none();
        }
        let focus = keyed(
            open.project,
            self.projects
                .get_mut(&open.project)
                .map_or_else(Task::none, |v| {
                    v.apply(repo_model::Msg::Split(SplitAct::FocusGroup(open.group)))
                }),
        );
        let then = match act {
            StripAct::NewFile => self.perform(Action::NewFile),
            StripAct::OpenFile => self.perform(Action::OpenFile),
            StripAct::SearchProject => self.perform(Action::SearchProject),
            StripAct::Group(g) => self.perform(Action::Group(g)),
            StripAct::NewTerminal => self.on_selected(RepoView::new_terminal),
            StripAct::Close | StripAct::CloseOthers | StripAct::CloseAll => {
                return focus.chain(self.close_from_menu(open.project, open.group, open.kind, act));
            }
        };
        focus.chain(then)
    }

    pub(super) fn close_from_menu(
        &mut self,
        project: RepoId,
        group: u32,
        kind: StripKind,
        act: StripAct,
    ) -> Task<Message> {
        let StripKind::Tab(ix) = kind else {
            return Task::none();
        };
        let split = match act {
            StripAct::Close => SplitAct::Close { group, ix },
            StripAct::CloseOthers => SplitAct::CloseOthers { group, ix },
            StripAct::CloseAll => SplitAct::CloseGroup,
            _ => return Task::none(),
        };
        keyed(
            project,
            self.projects
                .get_mut(&project)
                .map_or_else(Task::none, |v| v.apply(repo_model::Msg::Split(split))),
        )
    }

    pub(super) fn group_items(
        &self,
        v: &RepoView,
        g: &mono_core::layout::splits::Group<Tab>,
        focused: bool,
        page: Option<Page>,
    ) -> Vec<TabItem> {
        let id = v.id();
        let project = move |m: repo_model::Msg| Message::Project(id, m.into());
        let slot = |ix| TabSlot {
            group: Some(g.id),
            ix,
        };
        let mut items: Vec<TabItem> = g
            .tabs
            .iter()
            .enumerate()
            .map(|(ix, t)| {
                let group = g.id;
                TabItem {
                    tab: t.clone(),
                    slot: slot(ix),
                    icon: v.tab_icon(t),
                    hits: match t {
                        Tab::Search => v.model.search.search_hits(),
                        _ => None,
                    },
                    label: matches!(t, Tab::History).then(|| v.name().to_owned()),
                    dirty: match t {
                        Tab::File(rel) | Tab::Preview(rel) => v
                            .model
                            .editors
                            .model(rel)
                            .is_some_and(mono_core::editor::EditorModel::is_dirty),
                        _ => false,
                    },
                    preview: v.model.tabs.is_preview(t),
                    hovered: self.tab_strip.hovered(slot(ix), t),
                    on: ix == g.active && !(focused && page.is_some()),
                    press: project(repo_model::Msg::Split(SplitAct::Press { group, ix })),
                    close: project(repo_model::Msg::Split(SplitAct::Close { group, ix })),
                }
            })
            .collect();
        if focused {
            items.extend(self.page_tabs(Some(g.id), g.tabs.len()));
        }
        items
    }

    pub(super) fn tab_at(&self, slot: TabSlot) -> Option<Tab> {
        let page = |ix: usize| self.open.get(ix).map(|p| Tab::Page(*p));
        let Some(v) = self.selected() else {
            return slot.group.is_none().then(|| page(slot.ix)).flatten();
        };
        let layout = v.model.tabs.layout();
        let g = layout.group(slot.group?)?;
        match g.tabs.get(slot.ix) {
            Some(t) => Some(t.clone()),
            None if g.id == layout.focus() => page(slot.ix - g.tabs.len()),
            None => None,
        }
    }

    pub(super) fn strip_signature(&self) -> StripSig {
        let page = match self.active_tab() {
            Some(t @ Tab::Page(_)) => Some(t.clone()),
            _ => None,
        };
        let Some(v) = self.selected() else {
            return (Vec::new(), page);
        };
        let groups = v
            .model
            .tabs
            .layout()
            .groups()
            .iter()
            .map(|g| (g.id, g.active_tab().cloned(), g.tabs.len()))
            .collect();
        (groups, page)
    }

    pub(super) fn reveal_tabs(&mut self) -> Task<Message> {
        let Some(v) = self.selected() else {
            return Task::none();
        };
        let id = v.id();
        let layout = v.model.tabs.layout();
        let focus = layout.focus();
        let page = match self.active_tab() {
            Some(Tab::Page(p)) => Some(*p),
            _ => None,
        };
        let groups: Vec<(u32, Vec<TabItem>)> = layout
            .groups()
            .into_iter()
            .map(|g| (g.id, self.group_items(v, g, g.id == focus, page)))
            .collect();
        let l = self.look;
        let live: Vec<u32> = groups.iter().map(|(g, _)| *g).collect();
        self.tab_strip
            .strips
            .retain(|(p, g), _| *p != id || live.contains(g));
        let mut tasks = Vec::new();
        for (group, items) in groups {
            let active = items
                .iter()
                .find(|i| i.on)
                .map(|i| (i.tab.clone(), items.len()));
            let st = self.tab_strip.strips.entry((id, group)).or_default();
            if st.seen != active {
                st.seen = active;
                st.pending = true;
            }
            let Some(view) = st.width.filter(|_| st.pending) else {
                continue;
            };
            st.pending = false;
            if let Some(x) = reveal(l, &items, st.offset, view) {
                st.offset = x;
                tasks.push(iced::widget::operation::scroll_to(
                    strip_id(id, group),
                    iced::widget::scrollable::AbsoluteOffset {
                        x: Some(x),
                        y: None,
                    },
                ));
            }
        }
        Task::batch(tasks)
    }

    pub(super) fn page_tabs(&self, group: Option<u32>, from: usize) -> Vec<TabItem> {
        let active = self.active_tab();
        self.open
            .iter()
            .enumerate()
            .map(|(ix, p)| {
                let tab = Tab::Page(*p);
                let slot = TabSlot {
                    group,
                    ix: from + ix,
                };
                TabItem {
                    slot,
                    icon: crate::tabs::TabIcon::Glyph(crate::tabs::page_glyph(*p)),
                    hits: None,
                    label: None,
                    on: active == Some(&tab),
                    dirty: false,
                    preview: false,
                    hovered: self.tab_strip.hovered(slot, &tab),
                    press: Message::FocusPage(*p),
                    close: Message::ClosePage(*p),
                    tab,
                }
            })
            .collect()
    }
    pub(super) fn strip_zoom(&mut self, id: RepoId, group: u32) -> Task<Message> {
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
}

impl TabStrip {
    pub(super) fn hovered(&self, slot: TabSlot, tab: &Tab) -> bool {
        self.tab_hover
            .as_ref()
            .is_some_and(|(s, t)| *s == slot && t == tab)
    }
}
