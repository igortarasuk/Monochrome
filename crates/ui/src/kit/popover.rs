use iced::widget::{container, mouse_area, opaque, responsive, space, stack};
use iced::{Border, Element, Length, Padding, Point};

use crate::theme::{Look, color};
use crate::widgets::virtual_list::{px, rows_in};

pub(crate) const PAD: f32 = crate::theme::MAX_PAD;
pub(crate) const MAX_SHARE: f32 = 0.6;
const MARGIN: f32 = crate::theme::MAX_PAD;

pub(crate) fn card_style(l: Look) -> container::Style {
    container::Style {
        background: Some(color(l.raised()).into()),
        border: Border {
            color: color(l.border_strong()),
            width: crate::kit::line::HAIRLINE,
            radius: l.radius_popover().into(),
        },
        shadow: crate::theme::raised_shadow(),
        ..container::Style::default()
    }
}

pub(crate) fn card<'a, M: 'a>(
    l: Look,
    id: &'static str,
    content: impl Into<Element<'a, M>>,
    width: f32,
    max_height: f32,
) -> Element<'a, M> {
    container(content)
        .id(id)
        .padding(PAD)
        .width(width)
        .max_height(max_height)
        .clip(true)
        .style(move |_| card_style(l))
        .into()
}

pub(crate) fn max_height(height: f32, y: f32) -> f32 {
    (height * MAX_SHARE).min(height - y - MARGIN).max(0.0)
}

pub(crate) fn left(window: f32, at: f32, width: f32) -> f32 {
    at.min(window - width).max(0.0)
}

pub(crate) fn anchored<'a, M: Clone + 'a>(
    at: Point,
    width: f32,
    close: M,
    card: impl Fn(f32) -> Element<'a, M> + 'a,
) -> Element<'a, M> {
    layer(
        move |window| Point::new(left(window.width, at.x, width), at.y),
        close,
        card,
    )
}

pub(crate) fn centred<'a, M: Clone + 'a>(
    top: f32,
    width: f32,
    close: M,
    card: impl Fn(f32) -> Element<'a, M> + 'a,
) -> Element<'a, M> {
    layer(
        move |window| Point::new(middle(window.width, width), top),
        close,
        card,
    )
}

pub(crate) fn middle(window: f32, width: f32) -> f32 {
    ((window - width) / 2.0).max(0.0)
}

pub(crate) fn list_height(row: f32, n: usize, cap: f32, chrome: f32) -> f32 {
    let fit = rows_in(cap - chrome, row, f32::floor).max(1);
    px(n.clamp(1, fit), row)
}

pub(crate) fn shade<'a, M: Clone + 'a>(close: M) -> Element<'a, M> {
    mouse_area(space().width(Length::Fill).height(Length::Fill))
        .on_press(close)
        .into()
}

fn layer<'a, M: Clone + 'a>(
    place: impl Fn(iced::Size) -> Point + 'a,
    close: M,
    card: impl Fn(f32) -> Element<'a, M> + 'a,
) -> Element<'a, M> {
    responsive(move |window| {
        let at = place(window);
        let placed = container(opaque(card(max_height(window.height, at.y))))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: at.y,
                left: at.x,
                ..Padding::ZERO
            });
        stack![shade(close.clone()), placed].into()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use iced::widget::Id;

    use super::*;

    fn layer(at: Point) -> Element<'static, u8> {
        let l = Look::DEFAULT;
        anchored(at, 300.0, 9, move |cap| {
            card(l, "card", l.text("Branches"), 300.0, cap)
        })
    }

    #[test]
    fn the_card_sits_at_its_anchor_and_a_press_outside_closes_it() {
        let size = iced::Size::new(1000.0, 600.0);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            layer(Point::new(150.0, 34.0)),
        );
        let b = ui.find(Id::new("card")).unwrap().bounds();
        assert!(
            (b.x - 150.0).abs() < 0.5 && (b.y - 34.0).abs() < 0.5,
            "{b:?}"
        );
        assert!((b.width - 300.0).abs() < 0.5, "{b:?}");
        let t = ui.find("Branches").unwrap().bounds();
        assert!((t.x - b.x - PAD).abs() < 0.5, "8 px inside: {t:?}");
        ui.click("Branches").unwrap();
        ui.point_at(Point::new(900.0, 500.0));
        let _ = ui.simulate([
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
            iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                iced::mouse::Button::Left,
            )),
        ]);
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [9]);
    }

    #[test]
    fn a_card_near_the_right_edge_moves_left_to_stay_inside() {
        let size = iced::Size::new(400.0, 600.0);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            size,
            layer(Point::new(250.0, 34.0)),
        );
        let b = ui.find(Id::new("card")).unwrap().bounds();
        assert!((b.x - 100.0).abs() < 0.5, "{b:?}");
        assert!((left(1000.0, 150.0, 460.0) - 150.0).abs() < f32::EPSILON);
        assert!(
            left(200.0, 150.0, 460.0).abs() < f32::EPSILON,
            "never left of 0"
        );
    }

    #[test]
    fn a_centred_card_sits_in_the_middle_and_its_shade_closes_it() {
        let l = Look::DEFAULT;
        let size = iced::Size::new(1000.0, 600.0);
        let layer = centred(40.0, 400.0, 7u8, move |cap| {
            card(l, "card", l.text("Palette"), 400.0, cap)
        });
        let mut ui = iced_test::Simulator::with_size(crate::testing::settings(), size, layer);
        let b = ui.find(Id::new("card")).unwrap().bounds();
        assert!(
            (b.x - 300.0).abs() < 0.5 && (b.y - 40.0).abs() < 0.5,
            "{b:?}"
        );
        ui.click("Palette").unwrap();
        ui.point_at(Point::new(50.0, 500.0));
        let _ = ui.simulate([
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
            iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                iced::mouse::Button::Left,
            )),
        ]);
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7]);
        assert!((middle(1000.0, 400.0) - 300.0).abs() < f32::EPSILON);
        assert!(middle(300.0, 400.0).abs() < f32::EPSILON, "never left of 0");
    }

    #[test]
    fn a_list_takes_its_rows_until_the_cap_then_the_whole_rows_that_fit() {
        assert!((list_height(24.0, 3, 480.0, 60.0) - 72.0).abs() < 0.01);
        assert!(
            (list_height(24.0, 100, 480.0, 60.0) - 408.0).abs() < 0.01,
            "17 rows"
        );
        assert!(
            (list_height(24.0, 0, 480.0, 60.0) - 24.0).abs() < 0.01,
            "one row"
        );
        assert!(
            (list_height(24.0, 9, 50.0, 60.0) - 24.0).abs() < 0.01,
            "one row"
        );
    }

    #[test]
    fn a_card_takes_at_most_sixty_percent_and_stops_above_the_bottom() {
        assert!((max_height(1000.0, 34.0) - 600.0).abs() < 0.01);
        assert!((max_height(100.0, 60.0) - 32.0).abs() < 0.01);
        assert!(max_height(50.0, 60.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_card_is_raised_with_a_strong_outline_and_popover_corners() {
        for l in [
            Look::DEFAULT,
            Look {
                theme: mono_core::settings::Theme::Black,
                ..Look::DEFAULT
            },
        ] {
            let s = card_style(l);
            assert_eq!(s.background, Some(color(l.raised()).into()));
            assert_eq!(s.border.color, color(l.border_strong()));
            assert!((s.border.width - 1.0).abs() < f32::EPSILON);
            assert_eq!(s.border.radius, l.radius_popover().into());
        }
    }
}
