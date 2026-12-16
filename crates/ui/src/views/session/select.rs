use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};

use super::Msg;
use super::clip_menu::{ClipOn, Pick};
use super::model::TabId;
use super::term_view::cell;
use super::transcript::{self, Caret, Laid, Row, row_text, selected_text};
use crate::theme::{self, Look};
use crate::widgets::clip::{Surface, is_letter};
use iced::keyboard;

type Renderer = iced::Renderer;

#[derive(Debug, Default)]
struct State {
    tab: TabId,
    anchor: Option<Caret>,
    head: Option<Caret>,
    dragging: bool,
    pointer: Option<Point>,
    all: u64,
}

struct Select<'a> {
    id: TabId,
    laid: &'a Laid,
    offset: f32,
    row_h: f32,
    look: Look,
    all: u64,
    content: Element<'a, Msg>,
}

#[cfg(test)]
fn select<'a>(
    id: TabId,
    laid: &'a Laid,
    at: (f32, f32),
    look: Look,
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    select_all(id, laid, at, (look, 0), content)
}

pub(super) fn select_all<'a>(
    id: TabId,
    laid: &'a Laid,
    at: (f32, f32),
    (look, all): (Look, u64),
    content: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    Element::new(Select {
        id,
        laid,
        offset: at.0,
        row_h: at.1,
        look,
        all,
        content: content.into(),
    })
}

fn picked(laid: &Laid, a: Option<Caret>, b: Option<Caret>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) if a != b => Some(selected_text(laid, a, b)),
        _ => None,
    }
}

fn whole(laid: &Laid) -> Option<(Caret, Caret)> {
    let last = laid.rows.len().checked_sub(1)?;
    Some(((0, 0), (last, row_text(laid, last).chars().count())))
}

fn origin(l: Look, laid: &Laid, ix: usize) -> f32 {
    let threads = span(l, laid.depth_of(ix) * transcript::NEST_COLS);
    let bubble = laid
        .bubble_of(ix)
        .map_or(0, |b| b.at + transcript::BUBBLE_PAD);
    span(l, transcript::draw::GUTTER_COLS + bubble)
        + threads
        + match laid.rows.get(ix) {
            Some(Row::Card(_)) => span(l, transcript::SLOT_COLS + 1),
            _ => lead(l, laid, ix),
        }
}

pub(super) fn lead(l: Look, laid: &Laid, ix: usize) -> f32 {
    let work = if laid.depth_of(ix) == 0 {
        span(l, transcript::BUBBLE_PAD)
    } else {
        0.0
    };
    match laid.rows.get(ix) {
        Some(r @ Row::Line { indent: true, .. }) => {
            let under =
                work + crate::widgets::virtual_list::px(transcript::THOUGHT_LEAD, small_cell(l));
            if transcript::is_body(r) {
                under + body_inset(l)
            } else {
                under
            }
        }
        Some(r) if transcript::small(r) => work,
        _ => 0.0,
    }
}

pub(super) fn body_inset(l: Look) -> f32 {
    transcript::draw::RIM + f32::from(transcript::BODY_PAD_PX) * transcript::scale(l)
}

fn small_cell(l: Look) -> f32 {
    crate::views::repo::chrome::mono_width("0", transcript::prose::work_size(l))
}

fn cell_of(l: Look, laid: &Laid, row: usize) -> f32 {
    if laid.rows.get(row).is_some_and(transcript::small) {
        small_cell(l)
    } else {
        cell(l).0
    }
}

fn sparse_row(l: Look, laid: &Laid, y: f32, pitch: f32) -> usize {
    let extra = transcript::extra_at(l, laid);
    let s = crate::widgets::virtual_list::Sparse::new(pitch.max(1.0), &extra);
    s.range(y.max(0.0), 0.0, laid.rows.len()).start
}

#[allow(clippy::cast_precision_loss, reason = "a row's few columns")]
pub(super) fn span(l: Look, cols: usize) -> f32 {
    cols as f32 * cell(l).0
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "floored or rounded and clamped at zero"
)]
pub(super) fn caret_at(l: Look, laid: &Laid, p: Point, offset: f32, row_h: f32) -> Caret {
    let last = laid.rows.len().saturating_sub(1);
    let row = sparse_row(l, laid, p.y + offset, row_h).min(last);
    let x = p.x - origin(l, laid, row);
    if let Some(segs) = prose_segs(laid, row) {
        let fit = transcript::prose::Fit::of(l);
        return (row, transcript::prose::caret(&fit, segs, x));
    }
    let cw = cell_of(l, laid, row).max(1.0);
    let col = (x / cw).round().max(0.0) as usize;
    (row, col.min(row_text(laid, row).chars().count()))
}

fn prose_segs(laid: &Laid, row: usize) -> Option<&[transcript::Seg]> {
    match laid.rows.get(row) {
        Some(r @ Row::Md { segs, .. }) if transcript::prose::prose(r) => Some(segs),
        _ => None,
    }
}

fn x_at(l: Look, fit: &transcript::prose::Fit, laid: &Laid, row: usize, col: usize) -> f32 {
    match prose_segs(laid, row) {
        Some(segs) => transcript::prose::x_of(fit, segs, col),
        None => crate::widgets::virtual_list::px(col, cell_of(l, laid, row)),
    }
}

struct Edge {
    by: f32,
    found: Option<f32>,
}

impl Operation for Edge {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        if self.found.is_none() {
            operate(self);
        }
    }

    fn scrollable(
        &mut self,
        _: Option<&iced::advanced::widget::Id>,
        bounds: Rectangle,
        content: Rectangle,
        at: Vector,
        state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        if self.found.is_some() {
            return;
        }
        let max = (content.height - bounds.height).max(0.0);
        let now = (at.y + self.by).clamp(0.0, max);
        if (now - at.y).abs() > f32::EPSILON {
            state.scroll_by(
                iced::widget::scrollable::AbsoluteOffset {
                    x: 0.0,
                    y: now - at.y,
                },
                bounds,
                content,
            );
        }
        self.found = Some(now);
    }
}

const EDGE_STEP: (f32, f32, f32) = (0.5, 2.0, 60.0);

fn edge_step(bounds: Rectangle, p: Point) -> f32 {
    let (k, low, high) = EDGE_STEP;
    let past = if p.y < bounds.y {
        p.y - bounds.y
    } else if p.y > bounds.y + bounds.height {
        p.y - bounds.y - bounds.height
    } else {
        return 0.0;
    };
    past.signum() * (past.abs() * k).clamp(low, high)
}

fn inside(bounds: Rectangle, p: Point) -> Point {
    let bottom = bounds.y + (bounds.height - 1.0).max(0.0);
    Point::new(p.x, p.y.clamp(bounds.y, bottom))
}

impl Select<'_> {
    fn state<'s>(&self, tree: &'s mut Tree) -> &'s mut State {
        let s = tree.state.downcast_mut::<State>();
        if s.tab != self.id {
            *s = State {
                tab: self.id,
                all: s.all,
                ..State::default()
            };
        }
        s
    }
}

impl Widget<Msg, iced::Theme, Renderer> for Select<'_> {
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
        let (all, laid) = (self.all, self.laid);
        let state = self.state(tree);
        if all > state.all {
            state.all = all;
            if let Some((a, b)) = whole(laid) {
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
        let held = {
            let s = self.state(tree);
            s.pointer.filter(|_| s.dragging)
        };
        let by = match (event, held) {
            (Event::Window(iced::window::Event::RedrawRequested(_)), Some(p)) => {
                edge_step(bounds, p)
            }
            _ => 0.0,
        };
        let mut edge = Edge { by, found: None };
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, &mut edge);
        let (l, laid, row_h) = (self.look, self.laid, self.row_h);
        let offset = edge.found.unwrap_or(self.offset);
        let scrolls = edge.found.is_some();
        let at = |p: Point| {
            let p = if scrolls { inside(bounds, p) } else { p };
            let rel = Point::new(p.x - bounds.x, p.y - bounds.y);
            caret_at(l, laid, rel, offset, row_h)
        };
        let captured = shell.is_event_captured();
        let state = self.state(tree);
        if let Some(p) = held {
            match event {
                Event::Window(iced::window::Event::RedrawRequested(_)) if by != 0.0 => {
                    state.head = Some(at(p));
                    shell.request_redraw();
                }
                Event::Mouse(mouse::Event::WheelScrolled { .. }) => {
                    state.head = Some(at(p));
                    shell.request_redraw();
                }
                _ => {}
            }
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.anchor = None;
                state.head = None;
                if let Some(p) = cursor.position_over(bounds)
                    && !captured
                    && !laid.rows.is_empty()
                {
                    state.anchor = Some(at(p));
                    state.head = state.anchor;
                    state.dragging = true;
                    state.pointer = Some(p);
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let Some(p) = cursor.position_over(bounds)
                    && !captured
                {
                    let text = picked(laid, state.anchor, state.head);
                    let on = Pick::new(ClipOn::Transcript(self.id), text);
                    shell.publish(Msg::ClipOpen(on.open(Surface::Text, p)));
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
                if let Some(text) = picked(laid, state.anchor, state.head) {
                    shell.publish(Msg::Copy(text));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                state.head = Some(at(*position));
                state.pointer = Some(*position);
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                state.pointer = None;
                match (state.anchor, state.head) {
                    (Some(a), Some(b)) if a != b => {
                        shell.publish(Msg::Copy(selected_text(laid, a, b)));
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
        if state.tab != self.id || a == b {
            return;
        }
        let bounds = layout.bounds();
        let extra = transcript::extra_at(self.look, self.laid);
        let s = crate::widgets::virtual_list::Sparse::new(self.row_h.max(1.0), &extra);
        let shown = s.range(self.offset, bounds.height, self.laid.rows.len());
        let marks = spans_in(self.look, self.laid, a, b, bounds.width, shown);
        renderer.with_layer(bounds, |r| {
            for (row, x, w) in marks {
                let (y, h) = (bounds.y + s.top(row) - self.offset, s.height(row));
                if y + h < bounds.y || y > bounds.y + bounds.height {
                    continue;
                }
                r.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle::new(Point::new(bounds.x + x, y), Size::new(w, h)),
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

#[cfg(test)]
fn spans(l: Look, laid: &Laid, a: Caret, b: Caret, width: f32) -> Vec<(usize, f32, f32)> {
    spans_in(l, laid, a, b, width, 0..laid.rows.len())
}

fn spans_in(
    l: Look,
    laid: &Laid,
    a: Caret,
    b: Caret,
    width: f32,
    shown: std::ops::Range<usize>,
) -> Vec<(usize, f32, f32)> {
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    let last = laid.rows.len().saturating_sub(1);
    let fit = transcript::prose::Fit::of(l);
    (start.0.max(shown.start)..=end.0.min(last).min(shown.end.saturating_sub(1)))
        .map(|r| {
            if matches!(laid.rows[r], Row::Diff(_)) {
                return (r, 0.0, width);
            }
            let n = row_text(laid, r).chars().count();
            let from = if r == start.0 { start.1 } else { 0 };
            let to = if r == end.0 { end.1 } else { n + 1 };
            let left = x_at(l, &fit, laid, r, from);
            let x = origin(l, laid, r) + left;
            let w = x_at(l, &fit, laid, r, to.max(from)) - left;
            (r, x, w)
        })
        .collect()
}

#[cfg(test)]
mod tests;
