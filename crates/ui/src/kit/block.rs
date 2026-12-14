use iced::widget::container;
use iced::{Border, Element, Length};

use crate::theme::{self, Look, color};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level {
    Bar,
    Body,
}

pub(crate) const GAP: f32 = theme::MAX_PAD;

pub(crate) fn tone(l: Look, level: Level) -> u32 {
    match level {
        Level::Bar => l.raised(),
        Level::Body => l.bg(),
    }
}

pub(crate) fn ground(l: Look) -> u32 {
    l.surface()
}

pub(crate) fn inset(l: Look) -> f32 {
    (l.radius() * (1.0 - std::f32::consts::FRAC_1_SQRT_2)).ceil()
}

pub(crate) fn block<'a, M: 'a>(
    l: Look,
    level: Level,
    content: impl Into<Element<'a, M>>,
) -> container::Container<'a, M> {
    container(content)
        .padding(inset(l))
        .style(move |_| style(l, level))
}

pub(crate) fn bar<'a, M: 'a>(l: Look, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    block(l, Level::Bar, content).width(Length::Fill).into()
}

pub(crate) fn body<'a, M: 'a>(l: Look, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    block(l, Level::Body, content)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

pub(crate) fn room(l: Look, outer: f32) -> f32 {
    (outer - 2.0 * inset(l)).max(0.0)
}

pub(crate) fn split(l: Look, outer: f32, side: f32) -> f32 {
    room(l, outer - side - GAP)
}

fn style(l: Look, level: Level) -> container::Style {
    container::Style {
        background: Some(crate::glass::fill(l, tone(l, level), crate::glass::PANE).into()),
        border: Border {
            color: color(l.border_strong()),
            width: crate::kit::line::HAIRLINE,
            radius: l.radius().into(),
        },
        ..container::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::{column, text};

    #[test]
    fn bars_are_raised_bodies_on_the_background_both_on_the_ground() {
        for l in [
            Look::DEFAULT,
            Look {
                theme: mono_core::settings::Theme::Black,
                ..Look::DEFAULT
            },
        ] {
            assert_eq!(tone(l, Level::Bar), l.raised());
            assert_eq!(tone(l, Level::Body), l.bg());
            assert_eq!(ground(l), l.surface());
            for level in [Level::Bar, Level::Body] {
                let s = style(l, level);
                assert_eq!(s.background, Some(color(tone(l, level)).into()));
                assert_eq!(s.border.color, color(l.border_strong()));
                assert!((s.border.width - 1.0).abs() < f32::EPSILON);
                assert_eq!(s.border.radius, l.radius().into());
            }
        }
        assert!((GAP - 8.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_square_child_stays_inside_the_rounded_corner() {
        for l in [
            Look::DEFAULT,
            Look {
                mono: 28.0,
                ..Look::DEFAULT
            },
        ] {
            let r = l.radius();
            let d = r - inset(l);
            assert!(d * std::f32::consts::SQRT_2 <= r, "{r} {}", inset(l));
            assert!(inset(l) >= crate::kit::line::HAIRLINE);
        }
        let l = Look::DEFAULT;
        let el: Element<'_, ()> = block(l, Level::Body, text("x")).into();
        let mut sim = crate::testing::simulator(el);
        let b = sim.find("x").unwrap().bounds();
        assert!(
            (b.x - inset(l)).abs() < 0.5 && (b.y - inset(l)).abs() < 0.5,
            "{b:?}"
        );
    }

    #[test]
    fn a_bar_and_a_body_hold_their_content_inside_and_the_rooms_leave_the_insets() {
        let l = Look::DEFAULT;
        let i = inset(l);
        assert!((room(l, 100.0) - (100.0 - 2.0 * i)).abs() < f32::EPSILON);
        assert!(room(l, 1.0).abs() < f32::EPSILON);
        assert!((split(l, 300.0, 100.0) - room(l, 300.0 - 100.0 - GAP)).abs() < f32::EPSILON);
        let el: Element<'_, ()> = column![bar(l, text("top")), body(l, text("rest"))].into();
        let mut sim = crate::testing::simulator(el);
        let top = sim.find("top").unwrap().bounds();
        let rest = sim.find("rest").unwrap().bounds();
        assert!(
            (top.x - i).abs() < 0.5 && rest.y > top.y + top.height,
            "{top:?} {rest:?}"
        );
    }
}
