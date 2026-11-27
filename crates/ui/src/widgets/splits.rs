use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};
use mono_core::layout::splits::{Axis, Edge, Node, ratio_at};

use crate::theme::{self, Look, color};

type Renderer = iced::Renderer;

pub(crate) const DIVIDER: f32 = 5.0;
pub(crate) const MIN_PANE: f32 = 120.0;
const EDGE_SHARE: f32 = 0.25;
const DRAG_SLOP: f32 = 6.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    Leaf(u32),
    Split {
        id: u32,
        axis: Axis,
        ratio: f32,
        first: Box<Shape>,
        second: Box<Shape>,
    },
}

impl Shape {
    pub(crate) fn of<T>(node: &Node<T>) -> Self {
        match node {
            Node::Leaf(g) => Shape::Leaf(g.id),
            Node::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => Shape::Split {
                id: *id,
                axis: *axis,
                ratio: *ratio,
                first: Box::new(Shape::of(first)),
                second: Box::new(Shape::of(second)),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Divider {
    pub split: u32,
    pub axis: Axis,
    pub area: Rectangle,
    pub rect: Rectangle,
}

pub(crate) fn arrange(
    shape: &Shape,
    area: Rectangle,
    live: Option<(u32, f32)>,
) -> (Vec<(u32, Rectangle)>, Vec<Divider>) {
    fn walk(
        s: &Shape,
        r: Rectangle,
        live: Option<(u32, f32)>,
        leaves: &mut Vec<(u32, Rectangle)>,
        dividers: &mut Vec<Divider>,
    ) {
        match s {
            Shape::Leaf(id) => leaves.push((*id, r)),
            Shape::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => {
                let ratio = live.filter(|(l, _)| l == id).map_or(*ratio, |(_, r)| r);
                let (a, d, b) = match axis {
                    Axis::Row => {
                        let w = (r.width - DIVIDER).max(0.0);
                        let fw = (w * ratio).round();
                        (
                            Rectangle { width: fw, ..r },
                            Rectangle {
                                x: r.x + fw,
                                width: DIVIDER.min(r.width),
                                ..r
                            },
                            Rectangle {
                                x: r.x + fw + DIVIDER,
                                width: (w - fw).max(0.0),
                                ..r
                            },
                        )
                    }
                    Axis::Column => {
                        let h = (r.height - DIVIDER).max(0.0);
                        let fh = (h * ratio).round();
                        (
                            Rectangle { height: fh, ..r },
                            Rectangle {
                                y: r.y + fh,
                                height: DIVIDER.min(r.height),
                                ..r
                            },
                            Rectangle {
                                y: r.y + fh + DIVIDER,
                                height: (h - fh).max(0.0),
                                ..r
                            },
                        )
                    }
                };
                dividers.push(Divider {
                    split: *id,
                    axis: *axis,
                    area: r,
                    rect: d,
                });
                walk(first, a, live, leaves, dividers);
                walk(second, b, live, leaves, dividers);
            }
        }
    }
    let (mut leaves, mut dividers) = (Vec::new(), Vec::new());
    walk(shape, area, live, &mut leaves, &mut dividers);
    (leaves, dividers)
}

pub(crate) fn edge_at(r: Rectangle, p: Point) -> Option<Edge> {
    if !r.contains(p) {
        return None;
    }
    let fx = (p.x - r.x) / r.width.max(1.0);
    let fy = (p.y - r.y) / r.height.max(1.0);
    [
        (fx, Edge::Left),
        (1.0 - fx, Edge::Right),
        (fy, Edge::Top),
        (1.0 - fy, Edge::Bottom),
    ]
    .into_iter()
    .filter(|(d, _)| *d < EDGE_SHARE)
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map(|(_, e)| e)
}

pub(crate) fn edge_rect(r: Rectangle, edge: Edge) -> Rectangle {
    match edge {
        Edge::Left => Rectangle {
            width: r.width / 2.0,
            ..r
        },
        Edge::Right => Rectangle {
            x: r.x + r.width / 2.0,
            width: r.width / 2.0,
            ..r
        },
        Edge::Top => Rectangle {
            height: r.height / 2.0,
            ..r
        },
        Edge::Bottom => Rectangle {
            y: r.y + r.height / 2.0,
            height: r.height / 2.0,
            ..r
        },
    }
}

#[derive(Default)]
struct State {
    drag: Option<(Divider, f32)>,
    press_at: Option<Point>,
    zone: Option<(u32, Edge)>,
}

type OnDrop<'a, M> = Box<dyn Fn(Option<(u32, Edge)>) -> M + 'a>;

pub(crate) struct Splits<'a, M> {
    shape: Shape,
    children: Vec<Element<'a, M>>,
    on_resize: Box<dyn Fn(u32, f32, f32) -> M + 'a>,
    on_drop: Option<OnDrop<'a, M>>,
    line: u32,
}

impl<'a, M> Splits<'a, M> {
    pub(crate) fn new(
        shape: Shape,
        children: Vec<Element<'a, M>>,
        on_resize: impl Fn(u32, f32, f32) -> M + 'a,
    ) -> Self {
        Self {
            shape,
            children,
            on_resize: Box::new(on_resize),
            on_drop: None,
            line: theme::BORDER,
        }
    }

    pub(crate) fn look(mut self, l: Look) -> Self {
        self.line = l.border();
        self
    }

    pub(crate) fn on_drop(mut self, f: impl Fn(Option<(u32, Edge)>) -> M + 'a) -> Self {
        self.on_drop = Some(Box::new(f));
        self
    }

    fn live(state: &State) -> Option<(u32, f32)> {
        state.drag.map(|(d, r)| (d.split, r))
    }
}

impl<M> Widget<M, iced::Theme, Renderer> for Splits<'_, M> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let live = Self::live(tree.state.downcast_ref::<State>());
        let (leaves, _) = arrange(&self.shape, Rectangle::with_size(size), live);
        let nodes = self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(&leaves)
            .map(|((child, t), (_, r))| {
                child
                    .as_widget_mut()
                    .layout(t, renderer, &layout::Limits::new(Size::ZERO, r.size()))
                    .move_to(r.position())
            })
            .collect();
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((child, t), l) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                child.as_widget_mut().operate(t, l, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        let (leaves, dividers) = arrange(&self.shape, bounds, Self::live(state));
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.press_at = cursor.position();
                if let Some(d) = cursor
                    .position()
                    .and_then(|p| dividers.iter().find(|d| d.rect.contains(p)))
                {
                    let ratio = match d.axis {
                        Axis::Row => (d.rect.x - d.area.x) / (d.area.width - DIVIDER).max(1.0),
                        Axis::Column => (d.rect.y - d.area.y) / (d.area.height - DIVIDER).max(1.0),
                    };
                    state.drag = Some((*d, ratio));
                    shell.capture_event();
                    return;
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some((d, _)) = state.drag {
                    let (at, total) = match d.axis {
                        Axis::Row => (position.x - d.area.x, d.area.width - DIVIDER),
                        Axis::Column => (position.y - d.area.y, d.area.height - DIVIDER),
                    };
                    state.drag = Some((d, ratio_at(at, total, MIN_PANE)));
                    shell.invalidate_layout();
                    shell.request_redraw();
                    shell.capture_event();
                    return;
                }
                if self.on_drop.is_some() {
                    let zone = leaves
                        .iter()
                        .find_map(|(id, r)| edge_at(*r, *position).map(|e| (*id, e)));
                    if zone != state.zone {
                        state.zone = zone;
                        shell.request_redraw();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some((d, ratio)) = state.drag.take() {
                    let total = match d.axis {
                        Axis::Row => d.area.width - DIVIDER,
                        Axis::Column => d.area.height - DIVIDER,
                    };
                    shell.publish((self.on_resize)(d.split, ratio * total, total));
                    shell.capture_event();
                    return;
                }
                if let Some(on_drop) = &self.on_drop {
                    let moved = match (state.press_at, cursor.position()) {
                        (Some(a), Some(b)) => a.distance(b) > DRAG_SLOP,
                        _ => false,
                    };
                    let zone = state.zone.take().filter(|_| moved);
                    shell.publish(on_drop(zone));
                }
            }
            _ => {}
        }
        for ((child, t), l) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child
                .as_widget_mut()
                .update(t, event, l, cursor, renderer, clipboard, shell, viewport);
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
        let state = tree.state.downcast_ref::<State>();
        let (_, dividers) = arrange(&self.shape, layout.bounds(), Self::live(state));
        let over = state.drag.map(|(d, _)| d).or_else(|| {
            cursor
                .position()
                .and_then(|p| dividers.iter().find(|d| d.rect.contains(p)).copied())
        });
        if let Some(d) = over {
            return match d.axis {
                Axis::Row => mouse::Interaction::ResizingHorizontally,
                Axis::Column => mouse::Interaction::ResizingVertically,
            };
        }
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((c, t), l)| {
                c.as_widget()
                    .mouse_interaction(t, l, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        let state = tree.state.downcast_ref::<State>();
        for ((c, t), l) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            c.as_widget()
                .draw(t, renderer, theme, style, l, cursor, viewport);
        }
        let (leaves, dividers) = arrange(&self.shape, layout.bounds(), Self::live(state));
        let quad = |r: &mut Renderer, rect: Rectangle, c: iced::Color| {
            r.fill_quad(
                renderer::Quad {
                    bounds: rect,
                    ..renderer::Quad::default()
                },
                c,
            );
        };
        for d in &dividers {
            let line = match d.axis {
                Axis::Row => Rectangle {
                    x: (d.rect.center_x()).floor(),
                    width: 1.0,
                    ..d.rect
                },
                Axis::Column => Rectangle {
                    y: (d.rect.center_y()).floor(),
                    height: 1.0,
                    ..d.rect
                },
            };
            let c = if state.drag.is_some_and(|(g, _)| g.split == d.split) {
                theme::ACCENT
            } else {
                self.line
            };
            quad(renderer, line, color(c));
        }
        if self.on_drop.is_some()
            && let Some((id, edge)) = state.zone
            && let Some((_, r)) = leaves.iter().find(|(g, _)| *g == id)
        {
            quad(renderer, edge_rect(*r, edge), theme::selection());
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, Renderer>> {
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, M: 'a> From<Splits<'a, M>> for Element<'a, M> {
    fn from(s: Splits<'a, M>) -> Self {
        Element::new(s)
    }
}

#[cfg(test)]
mod tests;
