use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, mouse_area, opaque, responsive, stack};
use iced::{Element, Event, Length, Padding, Point, Rectangle, Size, Vector};

use crate::icons::ui::Ui;
use crate::theme::{self, Look, color};

const WIDTH_AT_13: f32 = 248.0;

pub(crate) fn width(ui: f32) -> f32 {
    (WIDTH_AT_13 * ui / 13.0).round()
}
const PAD: f32 = 4.0;
const SEP_H: f32 = 9.0;
const ROW_PAD: f32 = 6.0;
const MARK_W: f32 = 12.0;
const ICON_GAP: f32 = 6.0;
const HINT_GAP: f32 = 8.0;

fn text_w(s: &str, size: f32) -> f32 {
    let n = u16::try_from(s.chars().count()).unwrap_or(u16::MAX);
    f32::from(n) * size * 0.6
}

fn mono_w(l: Look, s: &str) -> f32 {
    text_w(s, l.mono)
}

fn hint_room(l: Look, label: &str) -> f32 {
    let inner = width(l.ui) - 2.0 * PAD - 2.0 * ROW_PAD - MARK_W - HINT_GAP;
    (inner - text_w(label, l.ui)).max(0.0)
}

#[cfg(test)]
pub(crate) fn fit_hint(l: Look, label: &str, hint: &str) -> String {
    fit_hint_after(l, label, hint, 0.0)
}

fn fit_hint_after(l: Look, label: &str, hint: &str, lead: f32) -> String {
    let room = (hint_room(l, label) - lead).max(0.0);
    crate::layout::elide_to(hint, room, &|s| mono_w(l, s))
}

fn icon_lead(l: Look, icon: Option<Ui>) -> f32 {
    icon.map_or(0.0, |_| crate::icons::ui::small(l) + ICON_GAP)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Item<A, C> {
    Act {
        label: String,
        hint: Option<String>,
        act: A,
        enabled: bool,
        danger: bool,
        checked: bool,
        icon: Option<Ui>,
    },
    Sep,
    Sub {
        label: String,
        items: Vec<Item<A, C>>,
    },
    Custom {
        slot: C,
        height: f32,
        cells: Vec<A>,
    },
}

impl<A, C> Item<A, C> {
    pub(crate) fn act(label: impl Into<String>, act: A) -> Self {
        Item::Act {
            label: label.into(),
            hint: None,
            act,
            enabled: true,
            danger: false,
            checked: false,
            icon: None,
        }
    }

    pub(crate) fn custom(slot: C, height: f32) -> Self {
        Item::Custom {
            slot,
            height,
            cells: Vec::new(),
        }
    }

    pub(crate) fn keyed(slot: C, height: f32, cells: Vec<A>) -> Self {
        Item::Custom {
            slot,
            height,
            cells,
        }
    }

    pub(crate) fn sub(label: impl Into<String>, items: Vec<Item<A, C>>) -> Self {
        Item::Sub {
            label: label.into(),
            items,
        }
    }

    pub(crate) fn danger(mut self) -> Self {
        if let Item::Act { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }

    pub(crate) fn disabled(mut self, why: &str) -> Self {
        if let Item::Act { enabled, hint, .. } = &mut self {
            *enabled = false;
            *hint = Some(why.to_owned());
        }
        self
    }

    pub(crate) fn hint(mut self, text: &str) -> Self {
        if let Item::Act { hint, .. } = &mut self {
            *hint = Some(text.to_owned());
        }
        self
    }

    pub(crate) fn checked(mut self, on: bool) -> Self {
        if let Item::Act { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    pub(crate) fn icon(mut self, glyph: Ui) -> Self {
        if let Item::Act { icon, .. } = &mut self {
            *icon = Some(glyph);
        }
        self
    }

    fn selectable(&self) -> bool {
        match self {
            Item::Act { enabled, .. } => *enabled,
            Item::Sub { .. } => true,
            Item::Custom { cells, .. } => !cells.is_empty(),
            Item::Sep => false,
        }
    }

    fn height(&self, row_h: f32) -> f32 {
        match self {
            Item::Sep => SEP_H,
            Item::Custom { height, .. } => *height,
            Item::Act { .. } | Item::Sub { .. } => row_h,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Esc,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome<A> {
    Stay,
    Close,
    Act(A),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Msg<A> {
    Act(A),
    Hover(Vec<usize>),
    Open(Vec<usize>),
    Dismiss,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Nav {
    path: Vec<usize>,
    cell: usize,
}

fn level<'a, A, C>(items: &'a [Item<A, C>], prefix: &[usize]) -> Option<&'a [Item<A, C>]> {
    let mut cur = items;
    for ix in prefix {
        match cur.get(*ix)? {
            Item::Sub { items, .. } => cur = items,
            _ => return None,
        }
    }
    Some(cur)
}

fn step<A, C>(rows: &[Item<A, C>], from: Option<usize>, down: bool) -> Option<usize> {
    let n = rows.len();
    (1..=n)
        .map(|k| match (from, down) {
            (Some(f), true) => (f + k) % n,
            (Some(f), false) => (f + n - k % n) % n,
            (None, true) => k - 1,
            (None, false) => n - k,
        })
        .find(|ix| rows[*ix].selectable())
}

impl Nav {
    pub(crate) fn path(&self) -> &[usize] {
        &self.path
    }

    fn lit(&self, path: &[usize]) -> bool {
        self.path.starts_with(path)
    }

    pub(crate) fn focus(&self, path: &[usize]) -> Option<usize> {
        (self.path == path).then_some(self.cell)
    }

    pub(crate) fn key<A: Clone, C>(&mut self, key: Key, items: &[Item<A, C>]) -> Outcome<A> {
        let depth = self.path.len();
        let here = level(items, &self.path[..depth.saturating_sub(1)]).unwrap_or(items);
        let on = here.get(self.path.last().copied().unwrap_or(usize::MAX));
        let cells = match on {
            Some(Item::Custom { cells, .. }) => cells.as_slice(),
            _ => &[],
        };
        match key {
            Key::Down | Key::Up => {
                if let Some(ix) = step(here, self.path.last().copied(), key == Key::Down) {
                    self.path.truncate(depth.saturating_sub(1));
                    self.path.push(ix);
                    self.cell = 0;
                }
                Outcome::Stay
            }
            Key::Right if self.cell + 1 < cells.len() => {
                self.cell += 1;
                Outcome::Stay
            }
            Key::Right => {
                self.descend(items);
                Outcome::Stay
            }
            Key::Enter => match on {
                Some(Item::Act {
                    act, enabled: true, ..
                }) => Outcome::Act(act.clone()),
                Some(Item::Custom { cells, .. }) if self.cell < cells.len() => {
                    Outcome::Act(cells[self.cell].clone())
                }
                Some(Item::Sub { .. }) => {
                    self.descend(items);
                    Outcome::Stay
                }
                _ => Outcome::Stay,
            },
            Key::Left if self.cell > 0 && !cells.is_empty() => {
                self.cell -= 1;
                Outcome::Stay
            }
            Key::Left => {
                if depth > 1 {
                    self.path.pop();
                    self.cell = 0;
                }
                Outcome::Stay
            }
            Key::Esc if depth > 1 => {
                self.path.pop();
                self.cell = 0;
                Outcome::Stay
            }
            Key::Esc => Outcome::Close,
        }
    }

    fn descend<A, C>(&mut self, items: &[Item<A, C>]) {
        let Some(Item::Sub { items: sub, .. }) =
            level(items, &self.path[..self.path.len().saturating_sub(1)])
                .and_then(|rows| rows.get(*self.path.last()?))
        else {
            return;
        };
        if let Some(first) = step(sub, None, true) {
            self.path.push(first);
            self.cell = 0;
        }
    }

    pub(crate) fn hover(&mut self, path: &[usize]) {
        if self.path != path {
            self.cell = 0;
        }
        self.path = path.to_vec();
    }

    pub(crate) fn open<A: Clone, C>(&mut self, path: &[usize], items: &[Item<A, C>]) {
        self.path = path.to_vec();
        self.cell = 0;
        self.descend(items);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Placement {
    At(Point),
    BottomRight { right: f32, bottom: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Panel {
    pub(crate) origin: Point,
    pub(crate) size: Size,
    pub(crate) prefix: Vec<usize>,
}

pub(crate) fn panels<A, C>(
    items: &[Item<A, C>],
    path: &[usize],
    at: Placement,
    window: Size,
    row_h: f32,
    width: f32,
) -> Vec<Panel> {
    let size_of = |rows: &[Item<A, C>]| {
        Size::new(
            width,
            rows.iter().map(|i| i.height(row_h)).sum::<f32>() + 2.0 * PAD,
        )
    };
    let fit = |v: f32, len: f32, room: f32| v.min(room - len).max(0.0);
    let first = size_of(items);
    let origin = match at {
        Placement::At(p) => Point::new(
            fit(p.x, first.width, window.width),
            fit(p.y, first.height, window.height),
        ),
        Placement::BottomRight { right, bottom } => Point::new(
            (window.width - right - first.width).max(0.0),
            (window.height - bottom - first.height).max(0.0),
        ),
    };
    let mut out = vec![Panel {
        origin,
        size: first,
        prefix: Vec::new(),
    }];
    for depth in 1..path.len() {
        let prefix = &path[..depth];
        let Some(rows) = level(items, prefix) else {
            break;
        };
        let parent = &out[depth - 1];
        let Some(above) = level(items, &prefix[..depth - 1]) else {
            break;
        };
        let offset: f32 = above[..prefix[depth - 1]]
            .iter()
            .map(|i| i.height(row_h))
            .sum();
        let size = size_of(rows);
        let right = parent.origin.x + parent.size.width;
        let x = if right + size.width <= window.width {
            right
        } else {
            (parent.origin.x - size.width).max(0.0)
        };
        let y = fit(parent.origin.y + PAD + offset, size.height, window.height);
        out.push(Panel {
            origin: Point::new(x, y),
            size,
            prefix: prefix.to_vec(),
        });
    }
    out
}

pub(crate) fn card_style(l: Look) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| crate::kit::popover::card_style(l)
}

fn row_view<'a, A: Clone + 'a, C>(
    l: Look,
    item: &Item<A, C>,
    path: Vec<usize>,
    lit: bool,
    focus: Option<usize>,
    custom: &impl Fn(&C, Option<usize>) -> Element<'a, Msg<A>>,
) -> Element<'a, Msg<A>> {
    let style = move |danger: bool, faint: bool| {
        move |t: &iced::Theme, s: button::Status| {
            let mut st = button::text(t, s);
            st.text_color = color(if danger {
                theme::ERROR
            } else if faint {
                theme::TEXT_FAINT
            } else {
                theme::TEXT
            });
            st.background = lit.then(|| crate::kit::row::lit(l));
            st
        }
    };
    match item {
        Item::Sep => container(
            container(iced::widget::space())
                .height(1)
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(color(l.border()).into()),
                    ..Default::default()
                }),
        )
        .height(SEP_H)
        .padding(Padding {
            top: 4.0,
            bottom: 4.0,
            left: 0.0,
            right: 0.0,
        })
        .into(),
        Item::Custom { slot, height, .. } => container(custom(slot, focus))
            .height(*height)
            .width(Length::Fill)
            .into(),
        Item::Act {
            label,
            hint,
            act,
            enabled,
            danger,
            checked,
            icon,
        } => {
            let mut line =
                iced::widget::row![l.text(if *checked { "•" } else { "" }).width(MARK_W)]
                    .align_y(iced::alignment::Vertical::Center);
            if let Some(g) = icon {
                line = line
                    .push(crate::icons::ui::bare(*g, crate::icons::ui::small(l)))
                    .push(iced::widget::space().width(ICON_GAP));
            }
            let mut line = line
                .push(l.text(label.clone()).wrapping(Wrapping::None))
                .push(iced::widget::space().width(Length::Fill));
            let lead = icon_lead(l, *icon);
            let shown = hint
                .as_ref()
                .map(|h| (h, fit_hint_after(l, label, h, lead)));
            if let Some((_, s)) = &shown {
                line = line.push(
                    l.text(s.clone())
                        .size(l.mono)
                        .color(color(theme::TEXT_MUTED))
                        .wrapping(Wrapping::None),
                );
            }
            let b = button(line)
                .padding([0.0, ROW_PAD])
                .width(Length::Fill)
                .height(l.row_h())
                .style(style(*danger, !*enabled))
                .on_press_maybe(enabled.then(|| Msg::Act(act.clone())));
            let face: Element<'a, Msg<A>> = match shown {
                Some((h, s)) if s != *h => crate::kit::button::with_tip(
                    l,
                    b,
                    h.clone(),
                    iced::widget::tooltip::Position::Bottom,
                ),
                _ => b.into(),
            };
            mouse_area(face).on_enter(Msg::Hover(path)).into()
        }
        Item::Sub { label, .. } => {
            let line = iced::widget::row![
                l.text("").width(MARK_W),
                l.text(label.clone())
                    .wrapping(Wrapping::None)
                    .width(Length::Fill),
                l.text("▸").color(color(theme::TEXT_MUTED)),
            ]
            .align_y(iced::alignment::Vertical::Center);
            let b = button(line)
                .padding([0.0, ROW_PAD])
                .width(Length::Fill)
                .height(l.row_h())
                .style(style(false, false))
                .on_press(Msg::Open(path.clone()));
            mouse_area(b).on_enter(Msg::Hover(path)).into()
        }
    }
}

pub(crate) fn view<'a, A: Clone + 'a, C: 'a>(
    l: Look,
    items: Vec<Item<A, C>>,
    nav: Nav,
    at: Placement,
    custom: impl Fn(&C, Option<usize>) -> Element<'a, Msg<A>> + 'a,
) -> Element<'a, Msg<A>> {
    responsive(move |window| {
        let away = mouse_area(
            iced::widget::space()
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .on_press(Msg::Dismiss)
        .on_right_press(Msg::Dismiss);
        let mut layers: Vec<Element<'a, Msg<A>>> = vec![away.into()];
        for panel in panels(&items, nav.path(), at, window, l.row_h(), width(l.ui)) {
            let Some(rows) = level(&items, &panel.prefix) else {
                continue;
            };
            let mut col = column![].width(Length::Fill);
            for (ix, item) in rows.iter().enumerate() {
                let mut path = panel.prefix.clone();
                path.push(ix);
                let lit = nav.lit(&path);
                let focus = nav.focus(&path);
                col = col.push(row_view(l, item, path, lit, focus, &custom));
            }
            let card = container(col)
                .padding(PAD)
                .width(panel.size.width)
                .height(panel.size.height)
                .style(card_style(l));
            layers.push(
                container(opaque(card))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(Padding {
                        top: panel.origin.y,
                        left: panel.origin.x,
                        right: 0.0,
                        bottom: 0.0,
                    })
                    .into(),
            );
        }
        stack(layers).into()
    })
    .into()
}

pub(crate) fn view_plain<'a, A: Clone + 'a>(
    l: Look,
    items: Vec<Item<A, ()>>,
    nav: Nav,
    at: Placement,
) -> Element<'a, Msg<A>> {
    view(l, items, nav, at, |(), _| iced::widget::space().into())
}

thread_local! {
    static POINTER: std::cell::Cell<Option<Point>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn pointer() -> Option<Point> {
    POINTER.with(std::cell::Cell::get)
}

pub(crate) struct Trigger<'a, M> {
    content: Element<'a, M>,
    right: Option<Box<dyn Fn(Point) -> M + 'a>>,
    left: Option<Box<dyn Fn(Point) -> M + 'a>>,
}

impl<'a, M> Trigger<'a, M> {
    pub(crate) fn new(
        content: impl Into<Element<'a, M>>,
        on_right: impl Fn(Point) -> M + 'a,
    ) -> Self {
        Self {
            content: content.into(),
            right: Some(Box::new(on_right)),
            left: None,
        }
    }

    pub(crate) fn watch(content: impl Into<Element<'a, M>>) -> Self {
        Self {
            content: content.into(),
            right: None,
            left: None,
        }
    }

    pub(crate) fn on_left(
        content: impl Into<Element<'a, M>>,
        on_left: impl Fn(Point) -> M + 'a,
    ) -> Self {
        Self {
            content: content.into(),
            right: None,
            left: Some(Box::new(on_left)),
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Trigger<'_, M> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event {
            POINTER.with(|p| p.set(Some(*position)));
        }
        if shell.is_event_captured() {
            return;
        }
        let Event::Mouse(mouse::Event::ButtonPressed(button)) = event else {
            return;
        };
        let report = match button {
            mouse::Button::Right => self.right.as_ref(),
            mouse::Button::Left => self.left.as_ref(),
            _ => None,
        };
        if let (Some(f), Some(inside)) = (report, cursor.position_over(layout.bounds())) {
            let at = POINTER.with(std::cell::Cell::get).unwrap_or(inside);
            shell.publish(f(at));
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a, M: 'a> From<Trigger<'a, M>> for Element<'a, M> {
    fn from(t: Trigger<'a, M>) -> Self {
        Element::new(t)
    }
}

#[cfg(test)]
mod tests;
