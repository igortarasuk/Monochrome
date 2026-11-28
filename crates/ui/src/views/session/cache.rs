use iced::mouse;
use iced::widget::canvas;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row};
use iced::{Element, Event, Length, Point, Rectangle};
use mono_agents::audit::{CacheState, Ttl};
use time::OffsetDateTime;

use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::mono_width;
use crate::views::repo::search_view::thousands;

pub(crate) const KEY: &str = "cache TTL";
pub(crate) const NOT_IN_REQUEST: &str = "not in the request";
pub(crate) const EXPIRED: &str = "cache expired";
pub(crate) const RESUME: &str = "Resume";
pub(crate) const FRESH: &str = "Fresh session";
pub(crate) const PRICE_UNKNOWN: &str = "price unknown: no price table yet";

const EVERY: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Left {
    Counting(i64),
    Expired(i64),
}

pub(crate) fn left(c: &CacheState, now: OffsetDateTime) -> Option<Left> {
    let secs = (c.expires_at? - now).whole_seconds();
    Some(if secs > 0 {
        Left::Counting(secs)
    } else {
        Left::Expired(-secs)
    })
}

pub(crate) fn clock(secs: i64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

pub(crate) fn ago(secs: i64) -> String {
    match secs {
        ..60 => format!("{secs}s ago"),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86_400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

pub(crate) fn ttl_name(t: Ttl) -> &'static str {
    match t {
        Ttl::FiveMinutes => "5 min",
        Ttl::OneHour => "1 hour",
    }
}

pub(crate) fn bar_word(c: &CacheState, now: OffsetDateTime) -> Option<(String, u32)> {
    Some(match left(c, now)? {
        Left::Counting(s) => (format!("cache {}", clock(s)), theme::TEXT_MUTED),
        Left::Expired(_) => (EXPIRED.to_owned(), theme::WARNING),
    })
}

pub(crate) fn card_value(c: &CacheState, now: OffsetDateTime) -> Vec<(String, u32)> {
    let (Some(ttl), Some(l)) = (c.ttl, left(c, now)) else {
        return vec![(NOT_IN_REQUEST.to_owned(), theme::TEXT_FAINT)];
    };
    match l {
        Left::Counting(s) => vec![(
            format!("{} (cache_control) · {} left", ttl_name(ttl), clock(s)),
            theme::TEXT,
        )],
        Left::Expired(s) => vec![
            (format!("{} · ", ttl_name(ttl)), theme::TEXT),
            (format!("expired {}", ago(s)), theme::WARNING),
        ],
    }
}

pub(crate) fn expired_at(c: &CacheState, now: OffsetDateTime) -> Option<OffsetDateTime> {
    c.expired(now).filter(|e| *e).and(c.expires_at)
}

pub(crate) fn expired_title(c: &CacheState, now: OffsetDateTime) -> String {
    match left(c, now) {
        Some(Left::Expired(s)) => format!("Cache expired {}", ago(s)),
        _ => "Cache expired".to_owned(),
    }
}

pub(crate) fn expired_body(c: &CacheState) -> String {
    format!(
        "Resuming re-writes {} tokens to the cache; {PRICE_UNKNOWN}. A fresh session starts without them.",
        thousands(usize::try_from(c.rewrite_tokens).unwrap_or(usize::MAX))
    )
}

#[derive(Clone, Copy)]
enum Shape {
    Bar,
    Card,
}

struct Countdown {
    look: Look,
    state: CacheState,
    shape: Shape,
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

impl Countdown {
    fn parts(&self) -> Vec<(String, u32, iced::Font)> {
        let t = now();
        match self.shape {
            Shape::Bar => bar_word(&self.state, t)
                .map(|(w, tone)| {
                    vec![
                        (Ui::Clock.glyph().to_string(), tone, ui::font()),
                        (format!(" {w}"), tone, theme::mono_font()),
                    ]
                })
                .unwrap_or_default(),
            Shape::Card => card_value(&self.state, t)
                .into_iter()
                .map(|(w, tone)| (w, tone, theme::mono_font()))
                .collect(),
        }
    }
}

impl<M> canvas::Program<M> for Countdown {
    type State = kit::activity::Clock;

    fn update(
        &self,
        clock: &mut kit::activity::Clock,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        clock.tick(event, true, EVERY)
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
        let size = self.look.meta();
        let mut x = 0.0;
        for (text, tone, font) in self.parts() {
            let w = if font == theme::mono_font() {
                mono_width(&text, size)
            } else {
                size
            };
            frame.fill_text(canvas::Text {
                content: text,
                position: Point::new(x, bounds.height / 2.0),
                color: color(tone),
                size: size.into(),
                font,
                align_y: iced::alignment::Vertical::Center,
                ..canvas::Text::default()
            });
            x += w;
        }
        vec![frame.into_geometry()]
    }
}

fn countdown<'a, M: 'a>(l: Look, c: &CacheState, shape: Shape, width: f32) -> Element<'a, M> {
    canvas::Canvas::new(Countdown {
        look: l,
        state: c.clone(),
        shape,
    })
    .width(width)
    .height(Length::Fill)
    .into()
}

pub(crate) fn bar_item<'a, M: 'a>(l: Look, c: &CacheState) -> Option<Element<'a, M>> {
    c.expires_at?;
    let w =
        l.meta() + mono_width(" cache 00:00", l.meta()).max(mono_width(" cache expired", l.meta()));
    Some(countdown(l, c, Shape::Bar, w.ceil()))
}

pub(crate) fn card_row<'a, M: 'a>(l: Look, c: &CacheState, key_w: f32) -> Element<'a, M> {
    let key = l
        .text(KEY)
        .size(l.meta())
        .font(theme::mono_font())
        .color(color(theme::TEXT_FAINT))
        .wrapping(Wrapping::None);
    let value: Element<'a, M> = if c.ttl.is_some() && c.expires_at.is_some() {
        let widest = format!("{} (cache_control) · 00:00 left", ttl_name(Ttl::OneHour));
        let w = mono_width(&widest, l.meta()).ceil();
        container(countdown(l, c, Shape::Card, w))
            .height(l.meta() * 1.4)
            .into()
    } else {
        l.text(NOT_IN_REQUEST)
            .size(l.meta())
            .font(iced::Font {
                style: iced::font::Style::Italic,
                ..theme::mono_font()
            })
            .color(color(theme::TEXT_FAINT))
            .wrapping(Wrapping::None)
            .into()
    };
    row![container(key).width(key_w), value].into()
}

pub(crate) fn expired_card<'a, M: Clone + 'a>(
    l: Look,
    c: &CacheState,
    now: OffsetDateTime,
    (resume, fresh): (M, M),
) -> Element<'a, M> {
    const GAP: f32 = theme::MAX_PAD;
    let title = row![
        ui::bare(Ui::Clock, l.icon_sm()).color(color(theme::WARNING)),
        l.text(expired_title(c, now))
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph),
    ]
    .spacing(6)
    .align_y(iced::alignment::Vertical::Center);
    let body = column![
        title,
        l.text(expired_body(c))
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::WordOrGlyph),
        row![
            kit::button::primary(l, RESUME, Some(resume)),
            kit::button::secondary(l, FRESH, Some(fresh)),
        ]
        .spacing(GAP)
        .align_y(iced::alignment::Vertical::Center),
    ]
    .spacing(GAP);
    kit::card::lined(l, theme::WARNING, body)
}

#[cfg(test)]
mod tests;
