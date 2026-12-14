use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use iced::widget::canvas::{self, Cache, Event, Frame, Geometry};
use iced::{Point, Rectangle, Renderer, Size, Theme, mouse};
use mono_core::editor::hunks::{Hunk, HunkKind};
use mono_core::editor::minimap::Bar;

use crate::highlight;
use crate::theme::{self, Look, alpha};
use crate::views::repo::model::{LineMark, severity_tone};

pub(crate) const WIDTH: f32 = 100.0;
const PITCH: f32 = 3.0;
const BAR_H: f32 = 2.0;
const CELL: f32 = 1.3;
const EDGE: f32 = 3.0;
const LEFT: f32 = 6.0;
const CODE_ALPHA: f32 = 0.35;
const MARK_ALPHA: f32 = 0.18;
const VIEW_ALPHA: f32 = 0.08;
const COMMITTED_ALPHA: f32 = 0.45;

pub(crate) struct Feed<'a> {
    pub(crate) rows: &'a [Vec<Bar>],
    pub(crate) version: u64,
    pub(crate) hunks: &'a [Hunk],
    pub(crate) committed: &'a [Hunk],
    pub(crate) lint: &'a [LineMark],
    pub(crate) marks: (u64, u64, u64),
    pub(crate) committed_key: u64,
}

pub(crate) fn mark_ranges(hunks: &[Hunk], lint: &[LineMark]) -> Vec<(Range<usize>, u32)> {
    let mut out: Vec<(Range<usize>, u32)> = hunks
        .iter()
        .map(|h| match h.kind {
            HunkKind::Added => (h.lines.clone(), theme::ADDED),
            HunkKind::Modified => (h.lines.clone(), theme::MODIFIED),
            HunkKind::Deleted => (h.lines.start..h.lines.start + 1, theme::REMOVED),
        })
        .collect();
    out.extend(
        lint.iter()
            .map(|m| (m.line..m.line + 1, severity_tone(m.severity))),
    );
    out.sort_by_key(|(r, _)| r.start);
    out
}

pub(crate) fn id() -> iced::widget::Id {
    iced::widget::Id::new("minimap")
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a height over a small pitch"
)]
fn fit(height: f32) -> usize {
    (height.max(0.0) / PITCH).floor() as usize
}

#[allow(clippy::cast_precision_loss, reason = "line counts stay small")]
fn step(total: usize, height: f32) -> f32 {
    let fit = fit(height);
    if total <= fit || total < 2 {
        PITCH
    } else {
        PITCH * fit.saturating_sub(1) as f32 / (total - 1) as f32
    }
}

#[allow(clippy::cast_precision_loss, reason = "line counts stay small")]
pub(crate) fn offset(total: usize, top: usize, height: f32) -> f32 {
    let top = top.min(total.saturating_sub(1)) as f32;
    top - top * step(total, height) / PITCH
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a small non-negative line"
)]
pub(crate) fn first_line(total: usize, top: usize, height: f32) -> usize {
    offset(total, top, height).max(0.0).floor() as usize
}

#[allow(clippy::cast_precision_loss, reason = "line counts stay small")]
pub(crate) fn viewport(total: usize, top: usize, visible: usize, size: Size) -> Rectangle {
    let y = top.min(total.saturating_sub(1)) as f32 * step(total, size.height);
    let h = (visible as f32 * PITCH).min(size.height - y).max(0.0);
    Rectangle::new(Point::new(0.0, y), Size::new(size.width, h))
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the result is clamped to the document"
)]
pub(crate) fn top_for(total: usize, height: f32, (y, grab): (f32, f32)) -> usize {
    let line = ((y - grab).max(0.0) / step(total, height)).round();
    (line as usize).min(total.saturating_sub(1))
}

pub(crate) struct Minimap<'a, M> {
    feed: Feed<'a>,
    look: Look,
    total: usize,
    top: usize,
    visible: usize,
    on_scroll: Box<dyn Fn(usize) -> M + 'a>,
}

impl<'a, M> Minimap<'a, M> {
    pub(crate) fn new(
        look: Look,
        feed: Feed<'a>,
        (total, top, visible): (usize, usize, usize),
        on_scroll: impl Fn(usize) -> M + 'a,
    ) -> Self {
        Self {
            feed,
            look,
            total,
            top,
            visible,
            on_scroll: Box::new(on_scroll),
        }
    }

    fn key(&self, size: Size) -> u64 {
        let mut h = DefaultHasher::new();
        let f = &self.feed;
        let rows = (f.rows.as_ptr() as usize, f.rows.len());
        let tones = (self.look.theme, self.look.code);
        (f.version, rows, f.marks, f.committed_key, tones).hash(&mut h);
        (self.total, self.top, self.visible).hash(&mut h);
        (size.width.to_bits(), size.height.to_bits()).hash(&mut h);
        h.finish()
    }

    #[allow(clippy::cast_precision_loss, reason = "rows and columns stay small")]
    fn paint(&self, f: &mut Frame, size: Size) {
        let l = self.look;
        let first = first_line(self.total, self.top, size.height);
        let lift = offset(self.total, self.top, size.height);
        let shown = first..first + fit(size.height) + 2;
        let w = size.width;
        let y_of = |line: usize| (line as f32 - lift) * PITCH;
        for (r, tone) in mark_ranges(self.feed.committed, &[]) {
            let (a, b) = (r.start.max(shown.start), r.end.min(shown.end));
            if a >= b {
                continue;
            }
            let (y, h) = (y_of(a), (b - a) as f32 * PITCH);
            f.fill_rectangle(
                Point::new(w - EDGE, y),
                Size::new(EDGE, h),
                alpha(tone, COMMITTED_ALPHA),
            );
        }
        for (r, tone) in mark_ranges(self.feed.hunks, self.feed.lint) {
            let (a, b) = (r.start.max(shown.start), r.end.min(shown.end));
            if a >= b {
                continue;
            }
            let (y, h) = (y_of(a), (b - a) as f32 * PITCH);
            f.fill_rectangle(Point::new(0.0, y), Size::new(w, h), alpha(tone, MARK_ALPHA));
            let edge = theme::color(tone);
            f.fill_rectangle(Point::new(w - EDGE, y), Size::new(EDGE, h), edge);
        }
        let rows = self.feed.rows;
        let end = shown.end.min(rows.len());
        for (i, bars) in rows[first.min(end)..end].iter().enumerate() {
            let y = y_of(first + i);
            for b in bars {
                let x = LEFT + f32::from(b.col) * CELL;
                let len = (f32::from(b.len) * CELL).min(w - x - EDGE);
                if len <= 0.0 {
                    continue;
                }
                let tone = b
                    .class
                    .map_or(l.ink(), |c| highlight::class_color(l, usize::from(c)));
                let at = Point::new(x, y + (PITCH - BAR_H) / 2.0);
                f.fill_rectangle(at, Size::new(len, BAR_H), alpha(tone, CODE_ALPHA));
            }
        }
        let view = viewport(self.total, self.top, self.visible, size);
        f.fill_rectangle(view.position(), view.size(), alpha(l.ink(), VIEW_ALPHA));
    }
}

#[derive(Default)]
pub(crate) struct State {
    cache: Cache,
    key: Cell<Option<u64>>,
    drag: Option<f32>,
}

impl<M> canvas::Program<M> for Minimap<'_, M> {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        let size = bounds.size();
        let scroll = |y: f32, grab: f32| {
            let top = top_for(self.total, size.height, (y, grab));
            let action = if top == self.top {
                canvas::Action::request_redraw()
            } else {
                canvas::Action::publish((self.on_scroll)(top))
            };
            Some(action.and_capture())
        };
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                let view = viewport(self.total, self.top, self.visible, size);
                let grab = if view.contains(p) {
                    p.y - view.y
                } else {
                    view.height / 2.0
                };
                state.drag = Some(grab);
                scroll(p.y, grab)
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let grab = state.drag?;
                scroll(position.y - bounds.y, grab)
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.drag.take().map(|_| canvas::Action::request_redraw())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let key = self.key(bounds.size());
        if state.key.get() != Some(key) {
            state.cache.clear();
            state.key.set(Some(key));
        }
        let map = state.cache.draw(renderer, bounds.size(), |f| {
            self.paint(f, bounds.size());
        });
        vec![map]
    }

    fn mouse_interaction(
        &self,
        _: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests;
