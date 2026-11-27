use std::time::Duration;

use iced::widget::canvas::{self, Action, Event};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Color, Element, Length, Point, Rectangle, border, mouse};
use mono_agents::audit::CacheState;
use mono_agents::harness::{Question, Usage};

use super::{Bubble, Laid, Side};
use crate::kit;
use crate::theme::{self, Look, color};
use crate::views::session::select::span;
use crate::views::session::view::PERMIT_DENY;

pub(crate) const GUTTER_COLS: usize = 4;

pub(crate) fn inner_cols(cols: usize) -> usize {
    cols.saturating_sub(2 * GUTTER_COLS).max(8)
}

pub(crate) fn face_on(laid: &Laid, ix: usize) -> Option<Side> {
    laid.bubble_of(ix).filter(|b| b.first == ix).map(|b| b.side)
}

pub(crate) fn corners(b: &Bubble, ix: usize, r: f32) -> border::Radius {
    let top = if ix == b.first { r } else { 0.0 };
    let bottom = if ix == b.last { r } else { 0.0 };
    border::Radius {
        top_left: top,
        top_right: top,
        bottom_right: bottom,
        bottom_left: bottom,
    }
}

pub(crate) fn tone(l: Look, side: Side) -> u32 {
    match side {
        Side::Mine => l.selected(),
        Side::Model | Side::Note(_) => l.raised(),
    }
}

pub(crate) fn rim(l: Look, side: Side) -> u32 {
    match side {
        Side::Mine | Side::Note(_) => l.border_strong(),
        Side::Model => l.border(),
    }
}

pub(crate) fn round(l: Look, side: Side) -> f32 {
    match side {
        Side::Note(_) => l.radius(),
        Side::Mine | Side::Model => l.radius_row(),
    }
}

pub(crate) const NOTE_LINE: f32 = 2.0;
pub(crate) const RIM: f32 = 1.0;
const FACE_DROP: f32 = 2.0;

fn edges(b: &Bubble, ix: usize) -> (f32, f32) {
    let on = |yes: bool| if yes { 1.0 } else { 0.0 };
    (on(ix == b.first), on(ix == b.last))
}

pub(crate) fn row_in<'a, M: 'a>(
    l: Look,
    laid: &Laid,
    ix: usize,
    body: Element<'a, M>,
    face: impl Fn(Side) -> Element<'a, M>,
) -> Element<'a, M> {
    let h = super::height_of(l, laid, ix);
    let k = super::scale(l);
    let gutter = span(l, GUTTER_COLS);
    let slot = |side: Side| -> Element<'a, M> {
        let inner: Element<'a, M> = if face_on(laid, ix) == Some(side) {
            face(side)
        } else {
            space().into()
        };
        container(inner)
            .width(gutter)
            .height(Length::Fill)
            .padding(iced::Padding::ZERO.top(FACE_DROP * k))
            .center_x(gutter)
            .into()
    };
    let middle: Element<'a, M> = match laid.bubble_of(ix).copied() {
        None => container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        Some(b) => {
            let (bg, edge) = (color(tone(l, b.side)), color(rim(l, b.side)));
            let r = round(l, b.side);
            let radius = corners(&b, ix, r);
            let inner_radius = corners(&b, ix, (r - RIM).max(0.0));
            let shadow = if matches!(b.side, Side::Note(_)) && ix == b.last {
                theme::raised_shadow()
            } else {
                iced::Shadow::default()
            };
            let (top, bottom) = edges(&b, ix);
            let pad = f32::from(super::EDGE_PX) * k - RIM;
            let body: Element<'a, M> = match b.side {
                Side::Note(line) => row![
                    container(space())
                        .width(NOTE_LINE)
                        .height(Length::Fill)
                        .style(move |_| container::Style::default().background(color(line))),
                    container(body)
                        .padding(iced::Padding::ZERO.left(span(l, super::BUBBLE_PAD) - NOTE_LINE)),
                ]
                .into(),
                Side::Mine | Side::Model => container(body)
                    .padding(iced::Padding::ZERO.left(span(l, super::BUBBLE_PAD) - RIM))
                    .into(),
            };
            let fill = container(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.top(pad * top).bottom(pad * bottom))
                .clip(true)
                .style(move |_| container::Style {
                    background: Some(bg.into()),
                    border: border::Border {
                        radius: inner_radius,
                        ..border::Border::default()
                    },
                    ..container::Style::default()
                });
            let boxed = container(fill)
                .width(span(l, b.width))
                .height(Length::Fill)
                .padding(iced::Padding {
                    top: RIM * top,
                    right: RIM,
                    bottom: RIM * bottom,
                    left: RIM,
                })
                .style(move |_| container::Style {
                    background: Some(edge.into()),
                    border: border::Border {
                        radius,
                        ..border::Border::default()
                    },
                    shadow,
                    ..container::Style::default()
                });
            row![
                space().width(span(l, b.at)),
                boxed,
                space().width(Length::Fill)
            ]
            .into()
        }
    };
    row![slot(Side::Model), middle, slot(Side::Mine)]
        .height(h)
        .padding(iced::Padding::ZERO.right(kit::row::SCROLLBAR))
        .into()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gauge {
    pub(crate) read: u64,
    pub(crate) write: u64,
    pub(crate) fresh: u64,
    pub(crate) out: Option<u64>,
    pub(crate) window: Option<u64>,
    pub(crate) cost: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Read,
    Written,
    New,
    Out,
}

impl Part {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Part::Read => "cache read",
            Part::Written => "cache written",
            Part::New => "new",
            Part::Out => "out",
        }
    }

    pub(crate) fn fill(self) -> Color {
        match self {
            Part::Read => theme::alpha(theme::ACCENT, READ_ALPHA),
            Part::Written => theme::alpha(theme::ACCENT, WRITTEN_ALPHA),
            Part::New => color(theme::TEXT_STRONG),
            Part::Out => color(theme::UNTRACKED),
        }
    }
}

const READ_ALPHA: f32 = 0.85;
const READ_UNDER: f32 = 0.18;
const WRITTEN_ALPHA: f32 = 0.62;
const STRIPE: f32 = 2.0;
const STRIPE_PITCH: f32 = 6.0;
const NEW_MIN: f32 = 2.0;
pub(crate) const BAR_W: f32 = 80.0;
pub(crate) const BAR_H: f32 = 8.0;
const CARD_BAR_H: f32 = 14.0;

pub(crate) fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", f64_of(n) / 1e3),
        _ => {
            let m = format!("{:.1}", f64_of(n) / 1e6);
            format!("{}M", m.trim_end_matches(".0"))
        }
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "token counts stay far below 2^52"
)]
fn f64_of(n: u64) -> f64 {
    n as f64
}

#[allow(
    clippy::cast_precision_loss,
    reason = "token counts stay far below 2^24 per pixel"
)]
fn f32_of(n: u64) -> f32 {
    n as f32
}

impl Gauge {
    pub(crate) fn prompt(&self) -> u64 {
        self.read + self.write + self.fresh
    }

    pub(crate) fn cached(&self) -> u64 {
        (self.read * 100).checked_div(self.prompt()).unwrap_or(0)
    }

    pub(crate) fn summary(&self) -> String {
        let used = match self.window {
            Some(w) => format!("{} / {}", tokens(self.prompt()), tokens(w)),
            None => tokens(self.prompt()),
        };
        format!("{used} · cache {}%", self.cached())
    }

    pub(crate) fn parts(&self) -> Vec<(Part, u64)> {
        [
            (Part::Read, self.read),
            (Part::Written, self.write),
            (Part::New, self.fresh),
            (Part::Out, self.out.unwrap_or(0)),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .collect()
    }

    pub(crate) fn widths(&self, w: f32) -> Vec<(Part, f32)> {
        let parts = self.parts();
        let total = f32_of(parts.iter().map(|(_, n)| n).sum::<u64>()).max(1.0);
        let mut out: Vec<(Part, f32)> = parts
            .iter()
            .map(|(p, n)| {
                let x = w * f32_of(*n) / total;
                (*p, if *p == Part::New { x.max(NEW_MIN) } else { x })
            })
            .collect();
        let over = out.iter().map(|(_, x)| x).sum::<f32>() - w;
        if over > 0.0
            && let Some(widest) = out.iter_mut().max_by(|a, b| a.1.total_cmp(&b.1))
        {
            widest.1 -= over;
        }
        out
    }
}

pub(crate) fn gauge(requests: &[Usage], window: Option<u64>) -> Option<Gauge> {
    requests.last().map(|u| Gauge {
        read: u.cache_read,
        write: u.cache_write,
        fresh: u.input,
        out: u.output,
        window,
        cost: None,
    })
}

struct Bar {
    look: Look,
    gauge: Gauge,
}

impl<M> canvas::Program<M> for Bar {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let l = self.look;
        let size = bounds.size();
        let mut f = canvas::Frame::new(renderer, size);
        let r = l.radius_row().min(size.height / 2.0);
        let outline = canvas::Path::rounded_rectangle(Point::ORIGIN, size, r.into());
        f.fill(&outline, color(l.surface()));
        let mut x = 0.0;
        for (part, w) in self.gauge.widths(size.width) {
            let at = Point::new(x, 0.0);
            let piece = iced::Size::new(w, size.height);
            if part == Part::Read {
                f.fill_rectangle(at, piece, theme::alpha(theme::ACCENT, READ_UNDER));
                let lines = canvas::Path::new(|p| {
                    for (a, b) in crate::widgets::hatch::segments(w, size.height, STRIPE_PITCH) {
                        p.move_to(Point::new(x + a.x, a.y));
                        p.line_to(Point::new(x + b.x, b.y));
                    }
                });
                f.stroke(
                    &lines,
                    canvas::Stroke::default()
                        .with_width(STRIPE)
                        .with_color(part.fill()),
                );
            } else {
                f.fill_rectangle(at, piece, part.fill());
            }
            x += w;
        }
        f.stroke(
            &outline,
            canvas::Stroke::default()
                .with_width(1.0)
                .with_color(color(l.border_strong())),
        );
        vec![f.into_geometry()]
    }
}

pub(crate) fn bar<'a, M: 'a>(l: Look, g: &Gauge, (w, h): (f32, f32)) -> Element<'a, M> {
    canvas::Canvas::new(Bar { look: l, gauge: *g })
        .width(w)
        .height(h)
        .into()
}

pub(crate) const CTX: &str = "ctx";

fn scaled(l: Look, px: f32) -> f32 {
    (px * l.meta() / 12.0).round()
}

pub(crate) fn status_gauge<'a, M: Clone + 'a>(
    l: Look,
    (g, cache): (&Gauge, Option<&CacheState>),
    press: M,
) -> Element<'a, M> {
    let meta = |s: String| {
        l.text(s)
            .size(l.meta())
            .font(theme::mono_font())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None)
    };
    let mut parts: Vec<Element<'a, M>> = vec![
        meta(CTX.to_owned()).into(),
        bar(l, g, (scaled(l, BAR_W), scaled(l, BAR_H))),
        meta(g.summary()).into(),
    ];
    parts.extend(cache.and_then(|c| crate::views::session::cache::bar_item(l, c)));
    kit::status::pressable_with(l, parts, press)
}

pub(crate) const CARD_TITLE: &str = "Context · last request";

pub(crate) fn gauge_card<'a, M: 'a>(
    l: Look,
    (g, cache): (&Gauge, Option<&CacheState>),
    w: f32,
) -> Element<'a, M> {
    let mono = |s: String, tone: u32| {
        l.text(s)
            .size(l.meta())
            .font(theme::mono_font())
            .color(color(tone))
            .wrapping(Wrapping::None)
    };
    let key = |part: Part, n: u64| -> Element<'a, M> {
        row![
            container(space())
                .width(scaled(l, BAR_H))
                .height(scaled(l, BAR_H))
                .style(move |_| container::Style::default().background(part.fill())),
            mono(format!("{} {}", part.label(), n), theme::TEXT_MUTED),
        ]
        .spacing(4)
        .align_y(iced::alignment::Vertical::Center)
        .into()
    };
    let legend = row(g.parts().into_iter().map(|(p, n)| key(p, n)))
        .spacing(8)
        .wrap();
    let pct = |n: u64, of: u64| {
        let tenths = (n * 1000).checked_div(of).unwrap_or(0);
        format!("{}.{}%", tenths / 10, tenths % 10)
    };
    let mut kv: Vec<(&'static str, String)> = vec![(
        "prompt",
        match g.window {
            Some(win) => format!(
                "{} ({} of {})",
                g.prompt(),
                pct(g.prompt(), win),
                tokens(win)
            ),
            None => g.prompt().to_string(),
        },
    )];
    kv.push(("cache", format!("hit {}%", g.cached())));
    if let Some(o) = g.out {
        kv.push(("out", o.to_string()));
    }
    if let Some(c) = g.cost {
        kv.push(("run", super::dollars(c)));
    }
    let key_w = scaled(l, 64.0).max(
        crate::views::repo::chrome::mono_width(crate::views::session::cache::KEY, l.meta()) + 8.0,
    );
    let lines = column(kv.into_iter().map(|(k, v)| {
        row![
            container(mono(k.to_owned(), theme::TEXT_FAINT)).width(key_w),
            mono(v, theme::TEXT),
        ]
        .into()
    }))
    .push(cache.map(|c| crate::views::session::cache::card_row(l, c, key_w)))
    .spacing(2);
    let title = l
        .text(CARD_TITLE)
        .font(iced::Font {
            weight: iced::font::Weight::Semibold,
            ..theme::ui_font()
        })
        .color(color(theme::TEXT_STRONG));
    column![title, bar(l, g, (w, scaled(l, CARD_BAR_H))), legend, lines]
        .spacing(8)
        .into()
}

struct Elapsed {
    look: Look,
    since: i64,
}

pub(crate) const TICK: Duration = Duration::from_millis(100);

pub(crate) fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

pub(crate) fn running_for(since: i64, now: i64) -> String {
    super::seconds(u64::try_from(now - since).unwrap_or(0))
}

impl<M> canvas::Program<M> for Elapsed {
    type State = kit::activity::Clock;

    fn update(
        &self,
        clock: &mut kit::activity::Clock,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<Action<M>> {
        clock.tick(event, self.look.motion, TICK)
    }

    fn draw(
        &self,
        _: &kit::activity::Clock,
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill_text(canvas::Text {
            content: running_for(self.since, unix_ms()),
            position: Point::new(elapsed_right(self.look, bounds.width), bounds.height / 2.0),
            color: color(theme::TEXT_FAINT),
            size: super::prose::work_size(self.look).into(),
            font: theme::mono_font(),
            align_x: iced::advanced::text::Alignment::Right,
            align_y: iced::alignment::Vertical::Center,
            ..canvas::Text::default()
        });
        vec![frame.into_geometry()]
    }
}

pub(crate) fn elapsed_right(l: Look, width: f32) -> f32 {
    width - crate::views::repo::chrome::mono_width(" ", super::prose::work_size(l))
}

pub(crate) fn elapsed<'a, M: 'a>(l: Look, since: i64) -> Element<'a, M> {
    let w = crate::views::repo::chrome::mono_width("000.0 s ", super::prose::work_size(l));
    canvas::Canvas::new(Elapsed { look: l, since })
        .width(w)
        .height(Length::Fill)
        .into()
}

pub(crate) const ANSWER_ID: &str = "question-answer";
pub(crate) const ANSWER_SEND: &str = "Send answer";
pub(crate) const ANSWER_HINT: &str = "Or type an answer";

pub(crate) struct Answers<'a, M> {
    pub(crate) pick: Box<dyn Fn(String) -> M + 'a>,
    pub(crate) toggle: Box<dyn Fn(String) -> M + 'a>,
    pub(crate) text: Box<dyn Fn(String) -> M + 'a>,
    pub(crate) send: Option<M>,
    pub(crate) deny: M,
}

pub(crate) fn answer_of(picks: &[String], typed: &str) -> Option<String> {
    let typed = typed.trim();
    if !typed.is_empty() {
        return Some(typed.to_owned());
    }
    (!picks.is_empty()).then(|| multi_answer(picks))
}

pub(crate) fn multi_answer(picks: &[String]) -> String {
    picks.join(", ")
}

pub(crate) fn question<'a, M: Clone + 'a>(
    l: Look,
    q: &'a Question,
    (n, of): (usize, usize),
    (picks, typed): (&[String], &'a str),
    on: Answers<'a, M>,
    edge: u32,
) -> Element<'a, M> {
    let head = if of > 1 {
        format!("{} · {n} of {of}", q.header)
    } else {
        q.header.clone()
    };
    let meta = |s: String, tone: u32| {
        l.text(s)
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::WordOrGlyph)
    };
    let mut body = column![
        meta(head, theme::TEXT_MUTED),
        l.text(q.question.clone())
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph),
    ]
    .spacing(span(l, 1) / 2.0);
    for o in &q.options {
        let pressed: Element<'a, M> = if q.multi_select {
            let label = o.label.clone();
            let toggle = (on.toggle)(label.clone());
            iced::widget::checkbox(picks.contains(&o.label))
                .label(label)
                .text_size(l.ui)
                .font(theme::ui_font())
                .style(move |_, status| kit::input::check_style(l, status))
                .on_toggle(move |_| toggle.clone())
                .into()
        } else {
            kit::button::secondary(l, o.label.clone(), Some((on.pick)(o.label.clone())))
        };
        let mut option = column![pressed];
        if !o.description.trim().is_empty() {
            option = option.push(meta(o.description.clone(), theme::TEXT_MUTED));
        }
        body = body.push(option);
    }
    let field = kit::input::input_submit(
        l,
        ANSWER_ID,
        None,
        ANSWER_HINT,
        typed,
        on.text,
        on.send.clone(),
    );
    body = body.push(field);
    body = body.push(
        row![
            kit::button::primary(l, ANSWER_SEND, on.send),
            kit::button::secondary(l, PERMIT_DENY, Some(on.deny)),
        ]
        .spacing(span(l, 1)),
    );
    container(body)
        .padding(kit::card::PAD)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(l.raised()).into()),
            border: border::Border {
                color: color(edge),
                width: 1.0,
                radius: l.radius_popover().into(),
            },
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests;
