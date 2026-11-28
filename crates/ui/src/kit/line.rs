use iced::widget::{container, space};
use iced::{Element, Length};

use crate::theme::{self, Look, color};

pub(crate) const HAIRLINE: f32 = 1.0;

pub(crate) const ACCENT_LINE: f32 = 2.0;

pub(crate) fn accent_tab<'a, M: 'a>(
    l: Look,
    on: bool,
    face: iced::Color,
    content: impl Into<Element<'a, M>>,
) -> container::Container<'a, M> {
    let face = container(iced::widget::column![
        space().height(ACCENT_LINE),
        content.into()
    ])
    .height(Length::Fill)
    .style(move |_| rounded(l, Some(face)));
    let mark = container(space())
        .width(Length::Fill)
        .height(ACCENT_LINE)
        .style(move |_| container::Style {
            background: on.then(|| color(theme::ACCENT).into()),
            border: iced::Border {
                radius: top(l.radius_row()),
                ..iced::Border::default()
            },
            ..container::Style::default()
        });
    container(iced::widget::stack![face, mark])
}

fn top(r: f32) -> iced::border::Radius {
    iced::border::Radius {
        top_left: r,
        top_right: r,
        bottom_right: 0.0,
        bottom_left: 0.0,
    }
}

fn rounded(l: Look, tone: Option<iced::Color>) -> container::Style {
    container::Style {
        background: tone.map(Into::into),
        border: iced::Border {
            radius: top(l.radius_row()),
            ..iced::Border::default()
        },
        ..container::Style::default()
    }
}

fn style(l: Look) -> container::Style {
    fill(l.border())
}

/// The strong one-pixel outline on the row radius, with nothing behind it.
pub(crate) fn outline(l: Look) -> container::Style {
    container::Style {
        border: iced::Border {
            color: color(l.border_strong()),
            width: HAIRLINE,
            radius: l.radius_row().into(),
        },
        ..container::Style::default()
    }
}

/// A solid rectangle in `tone`.
pub(crate) fn fill(tone: u32) -> container::Style {
    container::Style {
        background: Some(color(tone).into()),
        ..container::Style::default()
    }
}

pub(crate) fn vline<'a, M: 'a>(l: Look) -> Element<'a, M> {
    container(space())
        .width(HAIRLINE)
        .height(Length::Fill)
        .style(move |_| style(l))
        .into()
}

pub(crate) fn hline<'a, M: 'a>(l: Look) -> Element<'a, M> {
    container(space())
        .width(Length::Fill)
        .height(HAIRLINE)
        .style(move |_| style(l))
        .into()
}

pub(crate) fn hline_strong<'a, M: 'a>(l: Look) -> Element<'a, M> {
    let tone = l.border_strong();
    container(space())
        .width(Length::Fill)
        .height(HAIRLINE)
        .style(move |_| fill(tone))
        .into()
}

#[cfg(test)]
mod tests {
    use iced::widget::{column, container, row};
    use iced::{Element, Length, Size};

    use super::*;

    fn bounds(el: Element<'_, ()>, id: &'static str) -> iced::Rectangle {
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            Size::new(200.0, 100.0),
            el,
        );
        ui.find(iced::widget::Id::new(id)).unwrap().bounds()
    }

    #[test]
    fn a_vline_is_one_pixel_wide_and_fills_the_height() {
        let el = row![
            space().width(Length::Fill),
            container(vline(Look::DEFAULT)).id("v"),
            space().width(Length::Fill),
        ]
        .height(Length::Fill)
        .into();
        let b = bounds(el, "v");
        assert!((b.width - 1.0).abs() < f32::EPSILON, "{b:?}");
        assert!((b.height - 100.0).abs() < f32::EPSILON, "{b:?}");
    }

    #[test]
    fn an_hline_is_one_pixel_tall_and_fills_the_width() {
        let el = column![container(hline(Look::DEFAULT)).id("h")].into();
        let b = bounds(el, "h");
        assert!((b.height - 1.0).abs() < f32::EPSILON, "{b:?}");
        assert!((b.width - 200.0).abs() < f32::EPSILON, "{b:?}");
    }

    #[test]
    fn a_strong_hline_is_one_pixel_tall_in_the_strong_tone() {
        let el = column![container(hline_strong(Look::DEFAULT)).id("h")].into();
        let b = bounds(el, "h");
        assert!((b.height - 1.0).abs() < f32::EPSILON, "{b:?}");
        assert!((b.width - 200.0).abs() < f32::EPSILON, "{b:?}");
        let strong = fill(Look::DEFAULT.border_strong());
        assert_eq!(
            strong.background,
            Some(color(crate::theme::BORDER_STRONG).into())
        );
    }

    #[test]
    fn the_accent_top_is_two_pixels_and_accent_only_when_on() {
        let l = Look::DEFAULT;
        for on in [true, false] {
            let inner = container(space().height(10.0)).id("c");
            let tab = accent_tab(l, on, color(crate::theme::BG), inner)
                .id("a")
                .width(200.0)
                .height(30.0);
            let a = bounds(column![tab].into(), "a");
            let inner = container(space().height(10.0)).id("c");
            let tab = accent_tab(l, on, color(crate::theme::BG), inner)
                .id("a")
                .height(30.0);
            let c = bounds(column![tab].into(), "c");
            assert!(
                (c.y - a.y - ACCENT_LINE).abs() < f32::EPSILON,
                "{a:?} {c:?}"
            );
            assert!((a.width - 200.0).abs() < f32::EPSILON, "{a:?}");
        }
        let on = rounded(l, Some(color(crate::theme::ACCENT)));
        assert_eq!(on.background, Some(color(crate::theme::ACCENT).into()));
        assert_eq!(
            on.border.radius,
            top(l.radius_row()),
            "rounded on top only (T1)"
        );
        assert_eq!(rounded(l, None).background, None);
    }

    #[test]
    fn a_tab_of_its_content_width_shows_in_a_horizontal_scroller() {
        let l = Look::DEFAULT;
        for on in [true, false] {
            let inner = container(space().width(60.0).height(10.0)).id("c");
            let tab = accent_tab(l, on, color(crate::theme::BG), inner)
                .id("a")
                .height(30.0);
            let strip = iced::widget::scrollable(row![tab]).direction(
                iced::widget::scrollable::Direction::Horizontal(
                    iced::widget::scrollable::Scrollbar::new(),
                ),
            );
            let a = bounds(strip.into(), "a");
            assert!((a.width - 60.0).abs() < f32::EPSILON, "{a:?}");
        }
    }

    #[test]
    fn a_hairline_is_drawn_in_the_themes_border_tone() {
        let s = style(Look::DEFAULT);
        assert_eq!(s.background, Some(color(crate::theme::BORDER).into()));
        assert_eq!(s.border, iced::Border::default(), "no outline");
        let black = Look {
            black: true,
            ..Look::DEFAULT
        };
        let s = style(black);
        assert_eq!(s.background, Some(color(crate::theme::BORDER_BLACK).into()));
    }
}
