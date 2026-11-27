use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard;
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};

use super::super::diff::{DiffDoc, Entry, Mode, Row, Shown};
use super::super::{Msg, NO_W};
use super::wrap::{self, Wraps};
use super::{BAR_W, code_pad};
use crate::theme::{self, Look};
use crate::views::repo::chrome::mono_width;
use crate::widgets::clip::is_letter;
use crate::widgets::virtual_list::{Sparse, px};

type Renderer = iced::Renderer;

pub(crate) type Caret = (usize, usize);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Side {
    Old,
    #[default]
    New,
}

#[derive(Debug, Default)]
struct State {
    doc: usize,
    side: Side,
    anchor: Option<Caret>,
    head: Option<Caret>,
    dragging: bool,
    all: u64,
}

pub(crate) struct Geo<'a> {
    pub(crate) look: Look,
    pub(crate) doc: &'a DiffDoc,
    pub(crate) mode: Mode,
    pub(crate) shown: Shown,
    pub(crate) extra: Vec<(usize, f32)>,
    pub(crate) pitch: f32,
    pub(crate) offset: f32,
    pub(crate) wrap: Option<&'a Wraps>,
}

impl Geo<'_> {
    fn sparse(&self) -> Sparse<'_> {
        Sparse::new(self.pitch.max(1.0), &self.extra)
    }

    fn doc_row(&self, ix: usize) -> Option<usize> {
        match self.shown.entry(ix)? {
            Entry::Row(r) => Some(r),
            Entry::Card(_) | Entry::Note => None,
        }
    }

    pub(crate) fn line_of(&self, ix: usize, side: Side) -> Option<usize> {
        let r = self.doc_row(ix)?;
        match (self.doc.rows(self.mode).get(r)?, side) {
            (Row::Line { line, .. }, _) => Some(*line),
            (Row::Pair { left, .. }, Side::Old) => left.map(|c| c.line),
            (Row::Pair { right, .. }, Side::New) => right.map(|c| c.line),
            _ => None,
        }
    }

    fn text(&self, ix: usize, side: Side) -> Option<&str> {
        self.line_of(ix, side)
            .and_then(|l| self.doc.lines.get(l))
            .map(|l| l.text.as_str())
    }

    fn lines(&self, ix: usize) -> usize {
        match (self.wrap, self.doc_row(ix)) {
            (Some(w), Some(r)) => w.lines(r),
            _ => 1,
        }
    }

    fn cols(&self) -> usize {
        self.wrap.map_or(usize::MAX, |w| w.cols.max(1))
    }

    fn advance(&self) -> f32 {
        mono_width("0", self.look.mono).max(1.0)
    }

    fn pad(&self) -> f32 {
        (self.look.row_h() - wrap::line_h(self.look)) / 2.0
    }

    pub(crate) fn code_x(&self, side: Side, width: f32) -> f32 {
        let l = self.look;
        match (self.mode, side) {
            (Mode::Stacked, _) => BAR_W + 2.0 * NO_W + l.mono + code_pad(l),
            (Mode::Mirror, Side::Old) => BAR_W + NO_W + code_pad(l),
            (Mode::Mirror, Side::New) => (width - 1.0) / 2.0 + 1.0 + BAR_W + NO_W + code_pad(l),
        }
    }

    pub(crate) fn side_at(&self, x: f32, width: f32) -> Side {
        match self.mode {
            Mode::Mirror if x < width / 2.0 => Side::Old,
            _ => Side::New,
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "floored or rounded and clamped at zero"
    )]
    pub(crate) fn caret_at(&self, p: Point, side: Side, width: f32) -> Caret {
        let s = self.sparse();
        let n = self.shown.count();
        let y = (p.y + self.offset).max(0.0);
        let ix = s.range(y, 0.0, n).start.min(n.saturating_sub(1));
        let within = y - s.top(ix) - self.pad();
        let k = self.lines(ix);
        let line = ((within / wrap::line_h(self.look)).floor().max(0.0) as usize).min(k - 1);
        let col = ((p.x - self.code_x(side, width)) / self.advance())
            .round()
            .max(0.0) as usize;
        let start = if k > 1 { line * self.cols() } else { 0 };
        let len = self.text(ix, side).map_or(0, |t| t.chars().count());
        (ix, (start + col).min(len))
    }

    pub(crate) fn selected(&self, side: Side, a: Caret, b: Caret) -> String {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let mut out: Vec<String> = Vec::new();
        for ix in start.0..=end.0 {
            let Some(text) = self.text(ix, side) else {
                continue;
            };
            let n = text.chars().count();
            let from = if ix == start.0 { start.1.min(n) } else { 0 };
            let to = if ix == end.0 { end.1.min(n) } else { n };
            out.push(
                text.chars()
                    .skip(from)
                    .take(to.saturating_sub(from))
                    .collect(),
            );
        }
        out.join("\n")
    }

    pub(crate) fn whole(&self, side: Side) -> Option<(Caret, Caret)> {
        let n = self.shown.count();
        let first = (0..n).find(|ix| self.text(*ix, side).is_some())?;
        let last = (0..n).rev().find(|ix| self.text(*ix, side).is_some())?;
        let len = self.text(last, side).map_or(0, |t| t.chars().count());
        Some(((first, 0), (last, len)))
    }

    fn marks(&self, side: Side, a: Caret, b: Caret, rect: Rectangle) -> Vec<Rectangle> {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let s = self.sparse();
        let shown = s.range(self.offset, rect.height, self.shown.count());
        let (adv, lh, cols) = (self.advance(), wrap::line_h(self.look), self.cols());
        let x0 = rect.x + self.code_x(side, rect.width);
        let mut out = Vec::new();
        for ix in start.0.max(shown.start)..=end.0.min(shown.end.saturating_sub(1)) {
            let Some(text) = self.text(ix, side) else {
                continue;
            };
            let n = text.chars().count();
            let from = if ix == start.0 { start.1 } else { 0 };
            let to = if ix == end.0 { end.1 } else { n + 1 };
            let top = rect.y + s.top(ix) - self.offset + self.pad();
            for line in 0..self.lines(ix) {
                let (lo, hi) = if cols == usize::MAX {
                    (0, usize::MAX)
                } else {
                    (line * cols, (line + 1) * cols)
                };
                let (f, t) = (from.max(lo), to.min(hi));
                if f >= t {
                    continue;
                }
                out.push(Rectangle::new(
                    Point::new(x0 + px(f - lo, adv), top + px(line, lh)),
                    Size::new(px(t - f, adv), lh),
                ));
            }
        }
        out
    }
}

pub(crate) struct DiffSelect<'a> {
    geo: Geo<'a>,
    all: u64,
    content: Element<'a, Msg>,
}

pub(crate) fn select<'a>(geo: Geo<'a>, all: u64, content: Element<'a, Msg>) -> Element<'a, Msg> {
    Element::new(DiffSelect { geo, all, content })
}

fn doc_key(doc: &DiffDoc, mode: Mode) -> usize {
    std::ptr::from_ref(doc) as usize ^ mode.ix()
}

impl DiffSelect<'_> {
    fn picked(&self, state: &State) -> Option<String> {
        match (state.anchor, state.head) {
            (Some(a), Some(b)) if a != b => Some(self.geo.selected(state.side, a, b)),
            _ => None,
        }
    }

    fn state<'s>(&self, tree: &'s mut Tree) -> &'s mut State {
        let key = doc_key(self.geo.doc, self.geo.mode);
        let s = tree.state.downcast_mut::<State>();
        if s.doc != key {
            *s = State {
                doc: key,
                all: s.all,
                ..State::default()
            };
        }
        s
    }
}

impl Widget<Msg, iced::Theme, Renderer> for DiffSelect<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
        let all = self.all;
        let state = self.state(tree);
        if all > state.all {
            state.all = all;
            if let Some((a, b)) = self.geo.whole(state.side) {
                (state.anchor, state.head) = (Some(a), Some(b));
            }
        }
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let bounds = layout.bounds();
        let rel = |p: Point| Point::new(p.x - bounds.x, p.y - bounds.y);
        let captured = shell.is_event_captured();
        let empty = self.geo.shown.count() == 0;
        let picked = self.picked(self.state(tree));
        let state = self.state(tree);
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.anchor = None;
                state.head = None;
                if let Some(p) = cursor.position_over(bounds)
                    && !captured
                    && !empty
                {
                    let p = rel(p);
                    state.side = self.geo.side_at(p.x, bounds.width);
                    state.anchor = Some(self.geo.caret_at(p, state.side, bounds.width));
                    state.head = state.anchor;
                    state.dragging = true;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let Some(p) = cursor.position_over(bounds)
                    && !captured
                {
                    shell.publish(Msg::DiffClipOpen(p, picked));
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) if !captured
                && modifiers.command()
                && !modifiers.alt()
                && is_letter(key, *physical_key, 'c') =>
            {
                if let Some(text) = picked {
                    shell.publish(Msg::DiffCopy(text));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                state.head = Some(self.geo.caret_at(rel(*position), state.side, bounds.width));
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                match (state.anchor, state.head) {
                    (Some(a), Some(b)) if a != b => {
                        shell.publish(Msg::DiffCopy(self.geo.selected(state.side, a, b)));
                    }
                    _ => {
                        state.anchor = None;
                        state.head = None;
                    }
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let inner = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );
        match inner {
            mouse::Interaction::None if cursor.is_over(layout.bounds()) => mouse::Interaction::Text,
            other => other,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let state = tree.state.downcast_ref::<State>();
        let (Some(a), Some(b)) = (state.anchor, state.head) else {
            return;
        };
        if state.doc != doc_key(self.geo.doc, self.geo.mode) || a == b {
            return;
        }
        let bounds = layout.bounds();
        let marks = self.geo.marks(state.side, a, b, bounds);
        renderer.with_layer(bounds, |r| {
            for m in marks {
                r.fill_quad(
                    renderer::Quad {
                        bounds: m,
                        ..renderer::Quad::default()
                    },
                    theme::selection(),
                );
            }
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Msg, iced::Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
