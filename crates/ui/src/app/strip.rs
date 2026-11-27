use iced::widget::scrollable::Viewport;
use iced::widget::text::Wrapping;
use iced::widget::{button, container, mouse_area, row, space};
use iced::{Element, Length, Point};
use mono_core::domain::RepoId;

use super::Message;
use crate::icons::ui::{self, Ui};
use crate::keymap::GroupAction;
use crate::tabs::{
    self, TAB_GAP, TAB_SPACING, Tab, TabIcon, close_rect, elide_middle, tab_height, tab_width,
    title_room,
};
use crate::theme::{self, Look, color};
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
        TabIcon::Glyph(g) => ui::view(g, side).into(),
    };
    let icon = container(glyph).center_x(side).center_y(side).id(icon_id());
    let mark = close_mark(item);
    let hit = close_rect(w, h - ACCENT_H);
    let tone = color(theme::TEXT_MUTED);
    let dot = (l.ui * 8.0 / 13.0).round();
    let face: Element<'a, Message> = match mark {
        Mark::Close => ui::view(Ui::X, ui::size(l) - 2.0).color(tone).into(),
        Mark::Dot => swatch(dot, dot, theme::TEXT_MUTED, dot / 2.0)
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
        .color(color(if on {
            theme::TEXT_STRONG
        } else {
            theme::TEXT_MUTED
        }))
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
    hidden_left: bool,
    end: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    strip_with_menu(l, items, None, scroll, (hidden_left, 0.0), end)
}

pub(super) fn strip_with_menu<'a>(
    l: Look,
    items: &[TabItem],
    project: Option<RepoId>,
    scroll: Option<(iced::widget::Id, OnScroll<'a>)>,
    (hidden_left, offset): (bool, f32),
    end: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let h = tab_height(l);
    let items = items.to_vec();
    let scroll = scroll.map(|(id, f)| (id, std::rc::Rc::new(f)));
    let bar = iced::widget::responsive(move |size| {
        let ws = fitted(l, &items, size.width);
        let total: f32 = ws.iter().map(|w| w + TAB_SPACING).sum();
        let over = total > size.width + 0.5;
        let hidden_right = over && total > offset + size.width - MARK_W + 0.5;
        let tabs = row(items.iter().zip(ws).flat_map(|(i, w)| {
            [
                tab_view(l, i, w, project),
                swatch(TAB_SPACING, h, l.border(), 0.0).into(),
            ]
        }));
        let mut bar = crate::kit::scroll::horizontal(tabs, crate::kit::scroll::STRIP, None)
            .width(Length::Fill);
        if let Some((id, on_scroll)) = &scroll {
            let on_scroll = on_scroll.clone();
            bar = bar.id(id.clone()).on_scroll(move |v| on_scroll(v));
        }
        let mut line = row![bar].align_y(iced::alignment::Vertical::Center);
        if hidden_right {
            line = line.push(
                container(ui::view(Ui::CaretRight, l.meta()))
                    .center_x(MARK_W)
                    .center_y(h),
            );
        }
        line.into()
    });
    let bar = container(bar).width(Length::Fill).height(h);
    let mut line = row![].align_y(iced::alignment::Vertical::Center);
    if hidden_left {
        line = line.push(
            container(ui::view(Ui::CaretLeft, l.meta()))
                .center_x(MARK_W)
                .center_y(h),
        );
    }
    line = line.push(bar);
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
        container(ui::view(g, ui::size(l)))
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
    tabs::reveal_offset(&fitted(l, items, view + MARK_W), active, offset, view)
}
