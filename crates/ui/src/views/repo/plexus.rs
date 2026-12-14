use std::time::{Duration, Instant};

use iced::widget::canvas::{self, Action, Event, Path, Stroke};
use iced::{Point, Rectangle, Size, mouse, window};

use crate::theme::{self, Look, motion};

pub(crate) const NODES: usize = 28;
const LABEL_EVERY: usize = 4;
pub(crate) const LABELS: usize = NODES / LABEL_EVERY;
pub(crate) const WORK_CAP: usize = 512;
pub(crate) const NODE: f32 = 2.0;
pub(crate) const EDGE: f32 = 1.0;
const NODE_ALPHA: f32 = 0.15;
const EDGE_ALPHA: f32 = 0.12;
const LABEL_ALPHA: f32 = 0.35;
const PULL: f32 = 0.25;
const REACH: f32 = 1.4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pull {
    pub(crate) at: Point,
    pub(crate) amount: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Node {
    pub(crate) ix: usize,
    pub(crate) at: Point,
    pub(crate) fade: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Scene {
    pub(crate) nodes: Vec<Node>,
    pub(crate) edges: Vec<(usize, usize, f32)>,
    pub(crate) labels: Vec<(usize, Rectangle, f32)>,
    pub(crate) work: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub(crate) size: Size,
    pub(crate) seed: u64,
    pub(crate) still: Rectangle,
    pub(crate) label_w: Vec<f32>,
    pub(crate) label_h: f32,
    pub(crate) gap: f32,
    pub(crate) fade: f32,
}

fn mix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[allow(clippy::cast_precision_loss, reason = "24 bits fit an f32 exactly")]
fn unit(state: &mut u64) -> f32 {
    (mix(state) >> 40) as f32 / (1u64 << 24) as f32
}

fn tri(s: f32) -> f32 {
    1.0 - (s.rem_euclid(2.0) - 1.0).abs()
}

fn velocity(values: [f32; 4]) -> (f32, f32) {
    let [_, _, angle, pick] = values;
    let pass = motion::ambient(pick).as_secs_f32();
    let a = angle * std::f32::consts::TAU;
    let (cos, sin) = (a.cos(), a.sin());
    let main = cos.abs().max(sin.abs());
    (cos / main / pass, sin / main / pass)
}

fn drift(values: [f32; 4], t: f32) -> (f32, f32) {
    let [u, v, _, _] = values;
    let (vx, vy) = velocity(values);
    (tri(u + t * vx), tri(v + t * vy))
}

fn to_rect(p: Point, r: Rectangle) -> f32 {
    let dx = (r.x - p.x).max(p.x - r.x - r.width).max(0.0);
    let dy = (r.y - p.y).max(p.y - r.y - r.height).max(0.0);
    dx.hypot(dy)
}

fn to_segment(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx * dx + dy * dy;
    let k = if len > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(Point::new(a.x + k * dx, a.y + k * dy))
}

fn segment_to_rect(a: Point, b: Point, r: Rectangle) -> f32 {
    if crosses(a, b, r) {
        return 0.0;
    }
    let corners = [
        Point::new(r.x, r.y),
        Point::new(r.x + r.width, r.y),
        Point::new(r.x, r.y + r.height),
        Point::new(r.x + r.width, r.y + r.height),
    ];
    corners
        .into_iter()
        .map(|c| to_segment(c, a, b))
        .chain([to_rect(a, r), to_rect(b, r)])
        .fold(f32::INFINITY, f32::min)
}

fn between(a: Rectangle, b: Rectangle) -> f32 {
    let dx = (a.x - b.x - b.width).max(b.x - a.x - a.width).max(0.0);
    let dy = (a.y - b.y - b.height).max(b.y - a.y - a.height).max(0.0);
    dx.hypot(dy)
}

fn fade(d: f32, over: f32) -> f32 {
    if over <= 0.0 {
        return if d > 0.0 { 1.0 } else { 0.0 };
    }
    motion::linear(d / over)
}

fn crosses(a: Point, b: Point, r: Rectangle) -> bool {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    let sides = [
        (-dx, a.x - r.x),
        (dx, r.x + r.width - a.x),
        (-dy, a.y - r.y),
        (dy, r.y + r.height - a.y),
    ];
    for (p, q) in sides {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
            continue;
        }
        let k = q / p;
        if p < 0.0 {
            lo = lo.max(k);
        } else {
            hi = hi.min(k);
        }
        if lo > hi {
            return false;
        }
    }
    true
}

fn label_box(p: Point, w: f32, l: &Layout) -> (Rectangle, f32) {
    let y = p.y - l.label_h / 2.0;
    let b = Rectangle::new(Point::new(p.x + NODE + l.gap, y), Size::new(w, l.label_h));
    let room = (l.size.width - b.x - b.width)
        .min(b.y)
        .min(l.size.height - b.y - b.height);
    let edge = if room < 0.0 { 0.0 } else { fade(room, l.fade) };
    (b, edge.min(fade(between(b, l.still), l.fade)))
}

pub(crate) fn frame(t: f32, l: &Layout, pull: Option<Pull>) -> Scene {
    let mut scene = Scene {
        nodes: Vec::with_capacity(NODES),
        edges: Vec::new(),
        labels: Vec::new(),
        work: 0,
    };
    let room = Size::new(l.size.width - 2.0 * NODE, l.size.height - 2.0 * NODE);
    if room.width <= 0.0 || room.height <= 0.0 {
        return scene;
    }
    let inner = Rectangle::new(Point::new(NODE, NODE), room);
    let reach = reach(l.size);
    let mut state = l.seed;
    for ix in 0..NODES {
        scene.work += 1;
        let values = [(); 4].map(|()| unit(&mut state));
        let (x, y) = drift(values, t);
        let mut p = Point::new(inner.x + x * room.width, inner.y + y * room.height);
        if let Some(pull) = pull {
            let d = p.distance(pull.at);
            if d < reach && pull.amount > 0.0 {
                let k = PULL * pull.amount * motion::ease_out(1.0 - d / reach);
                p = Point::new(p.x + (pull.at.x - p.x) * k, p.y + (pull.at.y - p.y) * k);
            }
        }
        let p = Point::new(
            p.x.clamp(inner.x, inner.x + room.width),
            p.y.clamp(inner.y, inner.y + room.height),
        );
        let near = fade(to_rect(p, l.still), l.fade);
        if near > 0.0 {
            scene.nodes.push(Node {
                ix,
                at: p,
                fade: near,
            });
        }
    }
    for (i, a) in scene.nodes.iter().enumerate() {
        for (j, b) in scene.nodes.iter().enumerate().skip(i + 1) {
            scene.work += 1;
            let d = a.at.distance(b.at);
            if d >= reach {
                continue;
            }
            let clear = fade(segment_to_rect(a.at, b.at, l.still), l.fade);
            let alpha = EDGE_ALPHA * (1.0 - d / reach) * a.fade * b.fade * clear;
            if alpha > 0.0 {
                scene.edges.push((i, j, alpha));
            }
        }
    }
    for n in &scene.nodes {
        let label = n.ix / LABEL_EVERY;
        if n.ix % LABEL_EVERY != 0 || label >= l.label_w.len() {
            continue;
        }
        scene.work += 1;
        let (b, shown) = label_box(n.at, l.label_w[label], l);
        let mut shown = shown.min(n.fade);
        for (_, other, _) in &scene.labels {
            scene.work += 1;
            shown = shown.min(fade(between(b, *other), l.fade));
        }
        if shown > 0.0 {
            scene.labels.push((label, b, shown));
        }
    }
    debug_assert!(scene.work <= WORK_CAP, "frame budget");
    scene
}

pub(crate) fn reach(size: Size) -> f32 {
    (size.width * size.height / to_f32(NODES)).sqrt() * REACH
}

#[allow(clippy::cast_precision_loss, reason = "node counts are tiny")]
fn to_f32(n: usize) -> f32 {
    n as f32
}

pub(crate) fn still_zone(pane: Size, block: Size, margin: f32) -> Rectangle {
    Rectangle::new(
        Point::new(
            (pane.width - block.width) / 2.0 - margin,
            (pane.height - block.height) / 2.0 - margin,
        ),
        Size::new(block.width + 2.0 * margin, block.height + 2.0 * margin),
    )
}

pub(crate) fn fits(l: Look, pane: Size, block: Size) -> bool {
    pane.width - block.width >= l.side() && pane.height - block.height >= 2.0 * l.row2()
}

#[derive(Debug, Default)]
pub(crate) struct Clock {
    t: Duration,
    last: Option<Instant>,
    cursor: Option<Point>,
    toward: bool,
    since: Duration,
    from: f32,
}

impl Clock {
    fn advance(&mut self, now: Instant) {
        if let Some(last) = self.last {
            self.t += now
                .saturating_duration_since(last)
                .min(motion::AMBIENT_STEP);
        }
        self.last = Some(now);
    }

    fn amount(&self) -> f32 {
        let gone = self.t.saturating_sub(self.since);
        if self.toward {
            let k = motion::ease_out(motion::progress(gone, motion::FAST));
            self.from + (1.0 - self.from) * k
        } else {
            self.from * (1.0 - motion::ease_in(motion::progress(gone, motion::BASE)))
        }
    }

    fn point(&mut self, at: Option<Point>) {
        if at.is_some() != self.toward {
            self.from = self.amount();
            self.since = self.t;
            self.toward = at.is_some();
        }
        if at.is_some() {
            self.cursor = at;
        }
    }

    fn pull(&self) -> Option<Pull> {
        let at = self.cursor?;
        let amount = self.amount();
        (amount > 0.0).then_some(Pull { at, amount })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Plexus {
    pub(crate) look: Look,
    pub(crate) seed: u64,
    pub(crate) block: Size,
    pub(crate) labels: Vec<(String, f32)>,
    pub(crate) live: bool,
}

impl Plexus {
    pub(crate) fn layout(&self, size: Size) -> Layout {
        let l = self.look;
        Layout {
            size,
            seed: self.seed,
            still: still_zone(size, self.block, l.row_h()),
            label_w: self.labels.iter().map(|(_, w)| *w).collect(),
            label_h: (l.meta() * 1.3).ceil(),
            gap: theme::MAX_PAD / 2.0,
            fade: l.row2(),
        }
    }

    pub(crate) fn scene(&self, clock: &Clock, size: Size) -> Scene {
        frame(clock.t.as_secs_f32(), &self.layout(size), clock.pull())
    }
}

impl<M> canvas::Program<M> for Plexus {
    type State = Clock;

    fn update(
        &self,
        clock: &mut Clock,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<M>> {
        if !self.look.motion {
            clock.last = None;
            return None;
        }
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                if !self.live {
                    clock.last = None;
                    return None;
                }
                clock.advance(*now);
                clock.point(cursor.position_in(bounds));
                Some(Action::request_redraw_at(*now + motion::AMBIENT_TICK))
            }
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                clock.point(cursor.position_in(bounds));
                None
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        clock: &Clock,
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let l = self.look;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let scene = self.scene(clock, bounds.size());
        let tone = l.ink();
        for (a, b, alpha) in &scene.edges {
            let stroke = Stroke::default()
                .with_width(EDGE)
                .with_color(theme::alpha(tone, *alpha));
            frame.stroke(&Path::line(scene.nodes[*a].at, scene.nodes[*b].at), stroke);
        }
        for n in &scene.nodes {
            let dot = theme::alpha(tone, NODE_ALPHA * n.fade);
            frame.fill(&Path::circle(n.at, NODE / 2.0), dot);
        }
        for (ix, b, shown) in &scene.labels {
            frame.fill_text(canvas::Text {
                content: self.labels[*ix].0.clone(),
                position: b.position(),
                color: theme::alpha(l.ink_muted(), LABEL_ALPHA * shown),
                size: self.look.meta().into(),
                font: theme::ui_font(),
                ..canvas::Text::default()
            });
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests;
