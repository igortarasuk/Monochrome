use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use iced::advanced::widget::{self, Operation, Tree, operation::Scrollable, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::scrollable::{AbsoluteOffset, Viewport};
use iced::widget::{column, keyed_column, space};
use iced::{Element, Event, Length, Rectangle, Size, Task, Vector};
use mono_core::domain::RepoId;

#[allow(
    clippy::cast_precision_loss,
    reason = "row and lane counts stay below 2^24"
)]
pub(crate) fn px(n: usize, each: f32) -> f32 {
    n as f32 * each
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to >= 0 and rounded before the cast; `as` saturates"
)]
pub(crate) fn rows_in(pixels: f32, row_h: f32, round: fn(f32) -> f32) -> usize {
    round(pixels / row_h).max(0.0) as usize
}

const BOOT_ROWS: usize = 48;

pub(crate) fn visible_range(offset: f32, height: f32, n: usize, row_h: f32) -> Range<usize> {
    if n == 0 || row_h <= 0.0 {
        return 0..0;
    }
    let offset = offset.max(0.0);
    let first = rows_in(offset, row_h, f32::floor).min(n);
    let end = rows_in(offset + height.max(0.0), row_h, f32::ceil).min(n);
    first..end.max(first)
}

pub(crate) fn sized_range(offset: f32, height: f32, heights: &[f32]) -> Range<usize> {
    let offset = offset.max(0.0);
    let bottom = offset + height.max(0.0);
    let mut top = 0.0;
    let mut first = None;
    for (i, h) in heights.iter().enumerate() {
        if top >= bottom {
            let first = first.unwrap_or(i);
            return first..i;
        }
        if first.is_none() && top + h > offset {
            first = Some(i);
        }
        top += h;
    }
    let n = heights.len();
    first.unwrap_or(n)..n
}

#[derive(Clone, Debug)]
pub(crate) struct Sparse<'e> {
    pitch: f32,
    extra: &'e [(usize, f32)],
    prefix: Vec<f32>,
}

impl<'e> Sparse<'e> {
    pub(crate) fn new(pitch: f32, extra: &'e [(usize, f32)]) -> Self {
        debug_assert!(extra.windows(2).all(|w| w[0].0 < w[1].0), "sorted");
        let mut prefix = Vec::with_capacity(extra.len() + 1);
        let mut sum = 0.0;
        prefix.push(sum);
        for (_, h) in extra {
            sum += h - pitch;
            prefix.push(sum);
        }
        Self {
            pitch,
            extra,
            prefix,
        }
    }

    pub(crate) fn top(&self, ix: usize) -> f32 {
        let k = self.extra.partition_point(|(i, _)| *i < ix);
        px(ix, self.pitch) + self.prefix[k]
    }

    pub(crate) fn height(&self, ix: usize) -> f32 {
        match self.extra.binary_search_by_key(&ix, |(i, _)| *i) {
            Ok(k) => self.extra[k].1,
            Err(_) => self.pitch,
        }
    }

    pub(crate) fn range(&self, offset: f32, height: f32, n: usize) -> Range<usize> {
        let offset = offset.max(0.0);
        let bottom = offset + height.max(0.0);
        let first = first_where(n, |ix| self.top(ix + 1) > offset);
        let end = first_where(n, |ix| self.top(ix) >= bottom);
        first..end.max(first)
    }
}

fn first_where(n: usize, hit: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if hit(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

pub(crate) fn offset_for_row(ix: usize, height: f32, n: usize, row_h: f32) -> f32 {
    let max = (px(n, row_h) - height).max(0.0);
    px(ix, row_h).clamp(0.0, max)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Port {
    pub offset: f32,
    pub height: f32,
    pub width: f32,
    pub content: f32,
}

impl From<Viewport> for Port {
    fn from(v: Viewport) -> Self {
        Self {
            offset: v.absolute_offset().y,
            height: v.bounds().height,
            width: v.content_bounds().width,
            content: v.content_bounds().height,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Follow {
    Rows(f32),
    Token(fn(crate::theme::Look) -> f32),
}

#[derive(Debug, Clone)]
pub(crate) struct VirtualList {
    id: widget::Id,
    asked: Option<Instant>,
    row_h: f32,
    scale: Option<Follow>,
    offset: f32,
    height: f32,
    measured: bool,
    source: u64,
    width: Option<f32>,
    barred: bool,
    track_width: bool,
}

impl VirtualList {
    #[cfg(test)]
    pub(crate) fn new(id: &'static str, row_h: f32) -> Self {
        Self::with(id, row_h, None)
    }

    pub(crate) fn rows(id: &'static str) -> Self {
        Self::scaled(id, 1.0)
    }

    pub(crate) fn scaled(id: &'static str, n: f32) -> Self {
        let mut list = Self::with(id, 0.0, Some(Follow::Rows(n)));
        list.follow(crate::theme::Look::default());
        list
    }

    pub(crate) fn token(id: &'static str, token: fn(crate::theme::Look) -> f32) -> Self {
        let mut list = Self::with(id, 0.0, Some(Follow::Token(token)));
        list.follow(crate::theme::Look::default());
        list
    }

    fn with(id: &'static str, row_h: f32, scale: Option<Follow>) -> Self {
        Self {
            id: widget::Id::new(id),
            asked: None,
            row_h,
            scale,
            offset: 0.0,
            height: 0.0,
            measured: false,
            source: 0,
            width: None,
            barred: false,
            track_width: false,
        }
    }

    #[must_use]
    pub(crate) fn of_project(mut self, name: &'static str, project: RepoId) -> Self {
        self.id = widget::Id::from(format!("{name}-{}", project.0));
        self
    }

    pub(crate) fn id(&self) -> &widget::Id {
        &self.id
    }

    #[must_use]
    pub(crate) fn tracking_width(mut self) -> Self {
        self.track_width = true;
        self
    }

    pub(crate) fn width(&self) -> Option<f32> {
        self.width
    }

    pub(crate) fn width_beside_bar(&self) -> Option<f32> {
        let bar = if self.barred {
            0.0
        } else {
            crate::kit::scroll::ROOM
        };
        self.width.map(|w| (w - bar).max(0.0))
    }

    pub(crate) fn set_source<M: Send + 'static>(&mut self, key: u64) -> Task<M> {
        if key == self.source {
            return Task::none();
        }
        self.source = key;
        self.width = None;
        self.offset = 0.0;
        iced::widget::operation::scroll_to(
            self.id.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(0.0),
            },
        )
    }

    pub(crate) fn show_source_sparse<M: Send + 'static>(
        &mut self,
        key: u64,
        at: Option<f32>,
        n: usize,
        extra: &[(usize, f32)],
    ) -> Task<M> {
        if key != self.source {
            self.width = None;
        }
        self.source = key;
        let total = Sparse::new(self.row_height(), extra).top(n);
        let offset = match at {
            Some(o) => o.max(0.0),
            None if self.measured => (total - self.height).max(0.0),
            None => f32::MAX,
        };
        self.set_offset(offset)
    }

    pub(crate) fn reset_height(&mut self) {
        self.measured = false;
    }

    pub(crate) fn forget_width(&mut self) {
        self.width = None;
    }

    #[cfg(test)]
    pub(crate) fn measured(&self) -> bool {
        self.measured
    }

    pub(crate) fn row_height(&self) -> f32 {
        self.row_h
    }

    pub(crate) fn follow(&mut self, look: crate::theme::Look) {
        if let Some(follow) = self.scale {
            let h = match follow {
                Follow::Rows(n) => (look.row_h() * n).round(),
                Follow::Token(token) => token(look),
            };
            if self.row_h > 0.0 {
                self.offset = self.offset / self.row_h * h;
            }
            self.row_h = h;
        }
    }

    pub(crate) fn offset(&self) -> f32 {
        self.offset
    }

    pub(crate) fn height(&self) -> f32 {
        if self.measured {
            self.height
        } else {
            px(BOOT_ROWS, self.row_h)
        }
    }

    fn offset_in(&self, n: usize) -> f32 {
        let max = (px(n, self.row_height()) - self.height()).max(0.0);
        self.offset.clamp(0.0, max)
    }

    pub(crate) fn visible(&self, n: usize) -> Range<usize> {
        visible_range(self.offset_in(n), self.height(), n, self.row_height())
    }

    pub(crate) fn scrolled(&mut self, port: Port) {
        self.offset = port.offset.max(0.0);
        self.height = port.height;
        self.width = Some(port.width);
        self.barred = port.content > port.height;
        self.measured = true;
    }

    pub(crate) fn restore<M: Send + 'static>(&self) -> Task<M> {
        iced::widget::operation::scroll_to(
            self.id.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(self.offset),
            },
        )
    }

    pub(crate) fn scroll_to_row<M: Send + 'static>(&mut self, ix: usize, n: usize) -> Task<M> {
        self.offset = offset_for_row(ix, self.height(), n, self.row_height());
        iced::widget::operation::scroll_to(
            self.id.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(self.offset),
            },
        )
    }

    pub(crate) fn reveal<M: Send + 'static>(&mut self, ix: usize, n: usize) -> Task<M> {
        let top = px(ix, self.row_height());
        if top < self.offset {
            self.scroll_to_row(ix, n)
        } else if top + self.row_height() > self.offset + self.height() {
            let rows_in_view = rows_in(self.height(), self.row_height(), f32::floor).max(1);
            self.scroll_to_row((ix + 1).saturating_sub(rows_in_view), n)
        } else {
            Task::none()
        }
    }

    pub(crate) fn reveal_sized<M: Send + 'static>(
        &mut self,
        ix: usize,
        heights: &[f32],
    ) -> Task<M> {
        let Some(h) = heights.get(ix) else {
            return Task::none();
        };
        let top: f32 = heights[..ix].iter().sum();
        let total: f32 = heights.iter().sum();
        let view = self.height();
        let want = if top < self.offset {
            top
        } else if top + h > self.offset + view {
            top + h - view
        } else {
            return Task::none();
        };
        self.offset = want.clamp(0.0, (total - view).max(0.0));
        iced::widget::operation::scroll_to(
            self.id.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(self.offset),
            },
        )
    }

    pub(crate) fn reveal_sparse<M: Send + 'static>(
        &mut self,
        ix: usize,
        n: usize,
        extra: &[(usize, f32)],
    ) -> Task<M> {
        if ix >= n {
            return Task::none();
        }
        let s = Sparse::new(self.row_height(), extra);
        let (top, h, total) = (s.top(ix), s.height(ix), s.top(n));
        let view = self.height();
        let want = if top < self.offset {
            top
        } else if top + h > self.offset + view {
            top + h - view
        } else {
            return Task::none();
        };
        self.set_offset(want.clamp(0.0, (total - view).max(0.0)))
    }

    pub(crate) fn scroll_to_sparse<M: Send + 'static>(
        &mut self,
        ix: usize,
        n: usize,
        extra: &[(usize, f32)],
    ) -> Task<M> {
        let s = Sparse::new(self.row_height(), extra);
        let max = (s.top(n) - self.height()).max(0.0);
        self.set_offset(s.top(ix.min(n)).clamp(0.0, max))
    }

    pub(crate) fn visible_sparse(&self, n: usize, extra: &[(usize, f32)]) -> Range<usize> {
        let s = Sparse::new(self.row_height(), extra);
        let offset = self.offset.clamp(0.0, (s.top(n) - self.height()).max(0.0));
        s.range(offset, self.height(), n)
    }

    fn set_offset<M: Send + 'static>(&mut self, offset: f32) -> Task<M> {
        self.offset = offset;
        self.asked = Some(Instant::now());
        iced::widget::operation::scroll_to(
            self.id.clone(),
            AbsoluteOffset {
                x: None,
                y: Some(self.offset),
            },
        )
    }

    pub(crate) fn view_sparse<'a, M: 'a>(
        &self,
        n: usize,
        extra: &[(usize, f32)],
        row: impl Fn(usize, Range<f32>) -> Element<'a, M>,
        on_scroll: impl Fn(Port) -> M + 'a,
    ) -> Element<'a, M> {
        let s = Sparse::new(self.row_height(), extra);
        let total = s.top(n);
        let view = self.height();
        let offset = self.offset.clamp(0.0, (total - view).max(0.0));
        let range = s.range(offset, view, n);
        let above = s.top(range.start);
        let below = total - s.top(range.end);
        let seen = |ix: usize| {
            let top = s.top(ix);
            offset - top..offset + view - top
        };
        self.build(
            range,
            [above, below, total],
            |ix| row(ix, seen(ix)),
            on_scroll,
        )
    }

    pub(crate) fn view<'a, M: 'a>(
        &self,
        n: usize,
        row: impl Fn(usize) -> Element<'a, M>,
        on_scroll: impl Fn(Port) -> M + 'a,
    ) -> Element<'a, M> {
        let range = self.visible(n);
        let row_h = self.row_height();
        let above = px(range.start, row_h);
        let below = px(n - range.end, row_h);
        self.build(range, [above, below, px(n, row_h)], row, on_scroll)
    }

    pub(crate) fn view_sized<'a, M: 'a>(
        &self,
        heights: &[f32],
        row: impl Fn(usize) -> Element<'a, M>,
        on_scroll: impl Fn(Port) -> M + 'a,
    ) -> Element<'a, M> {
        let total: f32 = heights.iter().sum();
        let offset = self.offset.clamp(0.0, (total - self.height()).max(0.0));
        let range = sized_range(offset, self.height(), heights);
        let above: f32 = heights[..range.start].iter().sum();
        let below: f32 = heights[range.end..].iter().sum();
        self.build(range, [above, below, total], row, on_scroll)
    }

    fn build<'a, M: 'a>(
        &self,
        range: Range<usize>,
        [above, below, total]: [f32; 3],
        row: impl Fn(usize) -> Element<'a, M>,
        on_scroll: impl Fn(Port) -> M + 'a,
    ) -> Element<'a, M> {
        let rows = keyed_column(range.map(|ix| (ix, column![row(ix)].into()))).width(Length::Fill);
        let on_scroll: Rc<dyn Fn(Port) -> M + 'a> = Rc::new(on_scroll);
        let report = Rc::clone(&on_scroll);
        let list = crate::kit::scroll::vertical(column![
            space().height(above),
            rows,
            space().height(below)
        ])
        .id(self.id.clone())
        .on_scroll(move |v| report(v.into()))
        .width(Length::Fill)
        .height(Length::Fill);
        Element::new(Watched {
            content: list.into(),
            id: self.id.clone(),
            want: self.offset,
            asked: self.asked,
            on_scroll,
            built: above..total - below,
            content_h: total,
            track_width: self.track_width,
            width: self.width,
        })
    }
}

pub(crate) fn leaps(from: f32, to: f32, height: f32) -> bool {
    (from - to).abs() > height / 2.0
}

fn strayed(want: f32, port: Port) -> Option<f32> {
    let want = want.clamp(0.0, (port.content - port.height).max(0.0));
    leaps(want, port.offset, port.height).then_some(want)
}

struct Watched<'a, M> {
    content: Element<'a, M>,
    id: widget::Id,
    want: f32,
    asked: Option<Instant>,
    on_scroll: Rc<dyn Fn(Port) -> M + 'a>,
    built: Range<f32>,
    content_h: f32,
    track_width: bool,
    width: Option<f32>,
}

struct Probe {
    id: widget::Id,
    found: Option<Port>,
}

impl Operation for Probe {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&self.id) {
            self.found = Some(Port {
                offset: translation.y,
                height: bounds.height,
                width: content_bounds.width,
                content: content_bounds.height,
            });
        }
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Watched<'_, M> {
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
        if !matches!(
            event,
            Event::Window(iced::window::Event::RedrawRequested(_))
        ) {
            return;
        }
        let mut probe = Probe {
            id: self.id.clone(),
            found: None,
        };
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, &mut probe);
        let Some(port) = probe.found else { return };
        if let Some(want) = strayed(self.want, port) {
            tracing::info!(
                list = ?self.id,
                from = want,
                to = port.offset,
                height = port.height,
                content = port.content,
                asked_ms_ago = ?self.asked.map(|t| t.elapsed().as_millis()),
                "a list moved without input"
            );
        }
        let bottom = (port.offset + port.height).min(self.content_h);
        let covered = port.offset >= self.built.start - 0.5 && bottom <= self.built.end + 0.5;
        let resized = self.track_width && self.width.is_none_or(|w| (w - port.width).abs() > 0.5);
        if !covered || resized {
            shell.publish((self.on_scroll)(port));
        }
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

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "the values compared are exact")]
mod tests {
    use super::*;

    fn port(offset: f32, height: f32) -> Port {
        Port {
            offset,
            height,
            width: 300.0,
            content: 0.0,
        }
    }

    #[test]
    fn only_a_leap_from_the_wanted_offset_counts_as_a_stray_move() {
        let at = |offset| Port {
            content: 1000.0,
            ..port(offset, 200.0)
        };
        assert_eq!(strayed(f32::MAX, at(800.0)), None, "the end is where asked");
        assert_eq!(strayed(800.0, at(740.0)), None, "a few rows");
        assert_eq!(strayed(800.0, at(0.0)), Some(800.0), "reset to the start");
    }

    #[test]
    fn pixel_conversions() {
        assert!((px(3, 22.0) - 66.0).abs() < f32::EPSILON);
        assert_eq!(rows_in(45.0, 22.0, f32::floor), 2);
        assert_eq!(rows_in(45.0, 22.0, f32::ceil), 3);
        assert_eq!(rows_in(-5.0, 22.0, f32::floor), 0);
        assert_eq!(rows_in(f32::NAN, 22.0, f32::floor), 0);
    }

    #[test]
    fn visible_range_covers_viewport() {
        assert_eq!(visible_range(0.0, 100.0, 1000, 22.0), 0..5);
        assert_eq!(visible_range(30.0, 100.0, 1000, 22.0), 1..6);
        assert_eq!(visible_range(21_900.0, 100.0, 1000, 22.0), 995..1000);
        assert_eq!(visible_range(50_000.0, 100.0, 1000, 22.0), 1000..1000);
        assert_eq!(visible_range(0.0, 100.0, 0, 22.0), 0..0);
    }

    #[test]
    fn visible_range_exact_row_boundaries() {
        assert_eq!(visible_range(44.0, 44.0, 100, 22.0), 2..4);
        assert_eq!(visible_range(-10.0, 22.0, 100, 22.0), 0..1);
        assert_eq!(visible_range(0.0, 0.0, 100, 22.0), 0..0);
    }

    #[test]
    fn visible_range_in_the_middle_of_100k_rows() {
        let r = visible_range(50_000.0 * 20.0, 600.0, 100_000, 20.0);
        assert_eq!(r, 50_000..50_030);
    }

    #[test]
    fn sized_rows_meet_the_viewport_by_their_own_heights() {
        let h = [10.0, 50.0, 20.0, 30.0, 40.0];
        assert_eq!(sized_range(0.0, 30.0, &h), 0..2);
        assert_eq!(sized_range(60.0, 20.0, &h), 2..3);
        assert_eq!(sized_range(59.0, 1.0, &h), 1..2);
        assert_eq!(sized_range(70.0, 1000.0, &h), 2..5);
        assert_eq!(sized_range(500.0, 10.0, &h), 5..5);
        assert_eq!(sized_range(0.0, 0.0, &h), 0..0);
        assert_eq!(sized_range(-5.0, 10.0, &h), 0..1);
        assert_eq!(sized_range(0.0, 10.0, &[]), 0..0);
    }

    #[test]
    fn a_sized_list_builds_only_the_rows_in_view() {
        let mut list = VirtualList::new("sized", 20.0);
        list.scrolled(port(100.0, 50.0));
        let heights = [40.0; 100];
        let el: Element<'_, Port> = list.view_sized(
            &heights,
            |i| iced::widget::text(format!("row {i}")).into(),
            |p| p,
        );
        let mut ui = crate::testing::simulator(el);
        assert!(ui.find("row 3").is_ok());
        assert!(ui.find("row 0").is_err());
        assert!(ui.find("row 9").is_err());
    }

    fn spelled(n: usize, pitch: f32, extra: &[(usize, f32)]) -> Vec<f32> {
        let mut h = vec![pitch; n];
        for (i, x) in extra {
            h[*i] = *x;
        }
        h
    }

    #[test]
    fn sparse_ranges_and_offsets_equal_the_sized_ones() {
        let extra = [(0, 60.0), (3, 100.0), (4, 30.0), (9, 72.0)];
        let (n, pitch) = (12, 24.0);
        let heights = spelled(n, pitch, &extra);
        let s = Sparse::new(pitch, &extra);
        let mut top = 0.0;
        for (ix, h) in heights.iter().enumerate() {
            assert_eq!(s.top(ix), top, "top of {ix}");
            assert_eq!(s.height(ix), *h, "height of {ix}");
            top += h;
        }
        assert_eq!(s.top(n), top, "the total");
        let mut offset = -5.0;
        while offset < top + 50.0 {
            for height in [0.0, 1.0, 23.0, 61.0, 150.0, 1000.0] {
                let sized = sized_range(offset, height, &heights);
                assert_eq!(s.range(offset, height, n), sized, "{offset} {height}");
            }
            offset += 7.0;
        }
        let none = Sparse::new(pitch, &[]);
        assert_eq!(
            none.range(100.0, 50.0, 1000),
            visible_range(100.0, 50.0, 1000, pitch)
        );
        assert_eq!(none.range(0.0, 50.0, 0), 0..0);
    }

    #[test]
    fn a_sparse_reveal_and_scroll_match_the_sized_ones() {
        let extra = [(1, 80.0), (4, 44.0)];
        let heights = spelled(6, 24.0, &extra);
        for ix in [0, 1, 3, 5, 9] {
            for start in [0.0, 40.0, 130.0] {
                let mut sized = VirtualList::new("t", 24.0);
                sized.scrolled(port(start, 100.0));
                let mut sparse = sized.clone();
                let _: Task<()> = sized.reveal_sized(ix, &heights);
                let _: Task<()> = sparse.reveal_sparse(ix, heights.len(), &extra);
                assert_eq!(sparse.offset(), sized.offset(), "row {ix} from {start}");
            }
        }
        let mut list = VirtualList::new("t", 24.0);
        list.scrolled(port(0.0, 100.0));
        let _: Task<()> = list.scroll_to_sparse(4, 6, &extra);
        assert_eq!(list.offset(), 120.0, "clamped to the content");
        let _: Task<()> = list.scroll_to_sparse(1, 6, &extra);
        assert_eq!(list.offset(), 24.0);
        assert_eq!(list.visible_sparse(6, &extra), 1..3);
    }

    #[test]
    fn a_sparse_list_builds_only_the_rows_in_view() {
        let mut list = VirtualList::new("sparse", 20.0);
        list.scrolled(port(100_000.0 * 20.0 / 2.0, 60.0));
        let extra = [(10, 300.0), (50_000, 400.0)];
        let el: Element<'_, Port> = list.view_sparse(
            100_000,
            &extra,
            |i, seen| {
                let from = format!("{i} from {}", seen.start);
                let row = iced::widget::text(format!("row {i}"));
                iced::widget::column![row, iced::widget::text(from)].into()
            },
            |p| p,
        );
        let mut ui = crate::testing::simulator(el);
        assert!(ui.find("row 49986").is_ok(), "the card above shifts rows");
        let s = Sparse::new(20.0, &extra);
        let from = 100_000.0 * 20.0 / 2.0 - s.top(49_986);
        assert!(
            ui.find(format!("49986 from {from}")).is_ok(),
            "its pixels in view"
        );
        assert!(ui.find("row 49985").is_err());
        assert!(ui.find("row 0").is_err());
        assert!(ui.find("row 50000").is_err());
    }

    #[test]
    fn offset_for_row_clamps_to_content() {
        assert_eq!(offset_for_row(10, 100.0, 1000, 20.0), 200.0);
        assert_eq!(offset_for_row(999, 100.0, 1000, 20.0), 19_900.0);
        assert_eq!(offset_for_row(5, 100.0, 3, 20.0), 0.0);
    }

    #[test]
    fn look_rows_follow_the_font_size_setting() {
        let mut rows = VirtualList::rows("t");
        let cards = VirtualList::scaled("c", 4.0);
        assert_eq!(rows.row_height(), 24.0);
        assert_eq!(cards.row_height(), 96.0);
        let _: Task<()> = rows.scroll_to_row(10, 1000);
        let big = crate::theme::Look {
            ui: 20.0,
            ..crate::theme::Look::default()
        };
        rows.follow(big);
        assert_eq!(rows.row_height(), 34.0);
        assert_eq!(rows.visible(1000).start, 10, "the same row stays on top");
        let mut fixed = VirtualList::new("f", 22.0);
        fixed.follow(big);
        assert_eq!(fixed.row_height(), 22.0);
    }

    #[test]
    fn token_rows_take_the_token_of_each_look_and_keep_the_top_row() {
        let mut nav = VirtualList::token("n", crate::theme::Look::ctrl);
        assert_eq!(nav.row_height(), 28.0);
        let _: Task<()> = nav.scroll_to_row(10, 1000);
        let big = crate::theme::Look {
            ui: 20.0,
            ..crate::theme::Look::default()
        };
        nav.follow(big);
        assert_eq!(nav.row_height(), big.ctrl());
        assert_eq!(nav.visible(1000).start, 10, "the same row stays on top");
    }

    #[test]
    fn restore_keeps_the_model_offset() {
        let mut list = VirtualList::new("t", 20.0);
        assert!(!list.measured());
        assert_eq!(list.height(), px(BOOT_ROWS, 20.0));
        let _: Task<()> = list.scroll_to_row(500, 1000);
        let before = list.offset();
        let _: Task<()> = list.restore();
        assert_eq!(list.offset(), before);
        assert_eq!(list.visible(1000).start, 500);
    }

    #[test]
    fn a_list_that_shrinks_shows_its_first_rows_not_a_blank_area() {
        let mut list = VirtualList::new("t", 20.0);
        list.scrolled(port(list.offset(), 200.0));
        let _: Task<()> = list.scroll_to_row(99, 100);
        assert_eq!(list.offset(), 1800.0);
        assert_eq!(list.visible(10), 0..10, "the content fits: top, every row");
        assert_eq!(list.visible(30), 20..30, "the viewport ends at the content");
    }

    #[test]
    fn collapsing_a_group_keeps_its_header_in_view() {
        let mut list = VirtualList::new("t", 20.0);
        list.scrolled(port(list.offset(), 200.0));
        let _: Task<()> = list.scroll_to_row(99, 100);
        assert!(list.visible(20).contains(&19));
        let mut mid = VirtualList::new("t", 20.0);
        mid.scrolled(port(mid.offset(), 200.0));
        let _: Task<()> = mid.scroll_to_row(40, 100);
        assert_eq!(mid.visible(95).start, 40);
    }

    #[test]
    fn a_shown_source_lands_where_it_was_left_or_at_its_end() {
        let mut list = VirtualList::new("t", 20.0);
        let _: Task<()> = list.show_source_sparse(3, None, 100, &[]);
        assert_eq!(list.visible(100).end, 100, "unmeasured: the end");
        list.scrolled(port(list.offset(), 200.0));
        let _: Task<()> = list.show_source_sparse(4, None, 100, &[]);
        assert_eq!(list.offset(), 1800.0, "the last screenful");
        assert_eq!(list.visible(100), 90..100);
        let _: Task<()> = list.show_source_sparse(3, Some(400.0), 100, &[]);
        assert_eq!((list.offset(), list.visible(100).start), (400.0, 20));
        let _: Task<()> = list.show_source_sparse(3, Some(-5.0), 100, &[]);
        assert_eq!(list.offset(), 0.0);
        let _: Task<()> = list.show_source_sparse(3, None, 5, &[]);
        assert_eq!(list.offset(), 0.0, "rows that fit: the top is the end");
    }

    #[test]
    fn another_source_starts_at_the_top_and_the_same_one_keeps_its_place() {
        let mut list = VirtualList::new("t", 20.0);
        list.scrolled(port(list.offset(), 200.0));
        let _: Task<()> = list.set_source(7);
        let _: Task<()> = list.scroll_to_row(50, 100);
        let _: Task<()> = list.set_source(7);
        assert_eq!(list.offset(), 1000.0, "same source: kept");
        let _: Task<()> = list.set_source(8);
        assert_eq!(list.offset(), 0.0, "new source: top");
        assert_eq!(list.visible(100).start, 0);
    }

    #[test]
    fn the_rows_built_never_start_past_the_content() {
        let mut list = VirtualList::new("t", 20.0);
        list.scrolled(port(list.offset(), 200.0));
        let _: Task<()> = list.scroll_to_row(99, 100);
        let el: Element<'_, ()> =
            list.view(10, |ix| iced::widget::text(format!("r{ix}")).into(), |_| ());
        let mut ui = crate::testing::simulator(el);
        for ix in 0..10 {
            assert!(ui.find(format!("r{ix}")).is_ok(), "r{ix}");
        }
    }

    #[test]
    fn a_viewport_that_grows_re_anchors_the_rows_at_the_top() {
        let mut list = VirtualList::new("t", 20.0);
        list.scrolled(port(list.offset(), 200.0));
        let _: Task<()> = list.scroll_to_row(29, 30);
        assert_eq!(list.offset(), 400.0, "scrolled to the end of 30 rows");
        let size = iced::Size::new(300.0, 1000.0);
        let build = |list: &VirtualList| -> Element<'_, Port> {
            list.view(30, |ix| iced::widget::text(format!("r{ix}")).into(), |p| p)
        };
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), size, build(&list));
        assert!(ui.find("r0").is_err(), "built for the old viewport");
        let redraw = iced::Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        ));
        let _ = ui.simulate([redraw]);
        for port in ui.into_messages() {
            list.scrolled(port);
        }
        assert_eq!((list.offset(), list.height()), (0.0, 1000.0));
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), size, build(&list));
        for ix in [0, 15, 29] {
            assert!(ui.find(format!("r{ix}")).is_ok(), "r{ix} after the rebuild");
        }
    }

    fn grown_past_a_screenful() -> VirtualList {
        let mut list = VirtualList::new("t", 20.0);
        list.scrolled(port(0.0, 800.0));
        let _: Task<()> = list.scroll_to_row(119, 120);
        assert_eq!(list.offset(), 1600.0, "the end of 2400 px at 800 px");
        let build = |list: &VirtualList| -> Element<'_, Port> {
            list.view(120, |ix| iced::widget::text(format!("r{ix}")).into(), |p| p)
        };
        let size = iced::Size::new(300.0, 2000.0);
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), size, build(&list));
        assert!(ui.find("r0").is_err(), "built for the old viewport");
        let at = std::time::Instant::now();
        let _ = ui.simulate([iced::Event::Window(iced::window::Event::RedrawRequested(
            at,
        ))]);
        for port in ui.into_messages() {
            list.scrolled(port);
        }
        list
    }

    #[test]
    fn a_viewport_that_grows_past_a_screenful_is_covered_by_its_real_height() {
        let list = grown_past_a_screenful();
        assert_eq!((list.offset(), list.height()), (0.0, 2000.0));
        let el: Element<'_, ()> = list.view(
            120,
            |ix| iced::widget::text(format!("r{ix}")).into(),
            |_| (),
        );
        let size = iced::Size::new(300.0, 2000.0);
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
        for ix in [0, 60, 99] {
            assert!(ui.find(format!("r{ix}")).is_ok(), "r{ix} in 2000 px");
        }
        assert!(ui.find("r100").is_err(), "no row beyond the viewport");
    }

    #[test]
    fn reveal_after_the_window_grew_uses_the_real_height() {
        let mut list = grown_past_a_screenful();
        let _: Task<()> = list.reveal(110, 120);
        assert_eq!(list.offset(), 220.0, "row 111 ends the 100 rows in view");
    }

    #[test]
    fn reveal_scrolls_minimally() {
        let mut list = VirtualList::new("t", 20.0);
        list.scrolled(port(list.offset(), 100.0));
        let _: Task<()> = list.reveal(3, 1000);
        assert_eq!(list.offset(), 0.0);
        let _: Task<()> = list.reveal(7, 1000);
        assert_eq!(list.offset(), 60.0);
        let _: Task<()> = list.reveal(1, 1000);
        assert_eq!(list.offset(), 20.0);
    }

    #[test]
    fn a_sized_reveal_scrolls_minimally_by_the_rows_own_heights() {
        let heights = [36.0, 44.0, 44.0, 24.0, 44.0, 44.0];
        let mut list = VirtualList::new("t", 24.0);
        list.scrolled(port(0.0, 100.0));
        let _: Task<()> = list.reveal_sized(1, &heights);
        assert_eq!(list.offset(), 0.0, "in view: no scroll");
        let _: Task<()> = list.reveal_sized(3, &heights);
        assert_eq!(list.offset(), 48.0, "row 3 ends the view");
        let _: Task<()> = list.reveal_sized(0, &heights);
        assert_eq!(list.offset(), 0.0, "row 0 starts it");
        let _: Task<()> = list.reveal_sized(5, &heights);
        assert_eq!(list.offset(), 136.0, "never past the content");
        let _: Task<()> = list.reveal_sized(9, &heights);
        assert_eq!(list.offset(), 136.0, "no such row");
    }

    #[test]
    fn a_tracking_list_reports_a_new_width_even_when_its_rows_cover_the_viewport() {
        let size = iced::Size::new(300.0, 200.0);
        let redraw = || {
            iced::Event::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            ))
        };
        let ports = |list: &VirtualList| -> Vec<Port> {
            let el: Element<'_, Port> =
                list.view(5, |ix| iced::widget::text(format!("r{ix}")).into(), |p| p);
            let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, el);
            let _ = ui.simulate([redraw()]);
            ui.into_messages().collect()
        };
        let mut plain = VirtualList::new("t", 20.0);
        plain.scrolled(port(0.0, 200.0));
        assert!(ports(&plain).is_empty(), "covered: nothing to report");
        let mut wide = VirtualList::new("t", 20.0).tracking_width();
        assert_eq!(wide.width(), None);
        wide.scrolled(port(0.0, 200.0));
        assert_eq!(wide.width(), Some(300.0));
        assert!(ports(&wide).is_empty(), "the same width: nothing");
        wide.scrolled(Port {
            width: 500.0,
            ..port(0.0, 200.0)
        });
        let sent = ports(&wide);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!((sent[0].width - 300.0).abs() < 0.5);
    }

    fn same_shape(a: &iced::advanced::widget::Tree, b: &iced::advanced::widget::Tree) -> bool {
        a.tag == b.tag
            && a.children.len() == b.children.len()
            && a.children
                .iter()
                .zip(&b.children)
                .all(|(x, y)| same_shape(x, y))
    }

    #[test]
    fn rows_of_another_type_under_the_same_key_get_fresh_state() {
        use iced::advanced::widget::Tree;
        use iced::widget::button;
        let list = VirtualList::new("t", 22.0);
        let buttons: Element<'_, ()> = list.view(
            5,
            |ix| button(iced::widget::text(format!("b{ix}"))).into(),
            |_| (),
        );
        let texts: Element<'_, ()> =
            list.view(5, |ix| iced::widget::text(format!("t{ix}")).into(), |_| ());
        let mut tree = Tree::new(&buttons);
        tree.diff(&texts);
        assert!(
            same_shape(&tree, &Tree::new(&texts)),
            "stale widget state kept"
        );
    }
}
