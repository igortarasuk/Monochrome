use iced::widget::{button, container};
use iced::{Border, Element, Length};

use crate::kit::button::hot;
use crate::theme::{self, Look, color};

pub(crate) const PAD: f32 = theme::MAX_PAD;

pub(crate) fn card<'a, M: 'a>(l: Look, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content)
        .width(Length::Fill)
        .padding(PAD)
        .style(move |_| style(l))
        .into()
}

fn style(l: Look) -> container::Style {
    container::Style {
        background: Some(color(l.raised()).into()),
        border: Border {
            color: color(l.border_strong()),
            width: crate::kit::line::HAIRLINE,
            radius: l.radius_card().into(),
        },
        shadow: theme::raised_shadow(),
        ..Default::default()
    }
}

/// A raised panel with a one-pixel outline in `tone` and no shadow: a question the app asks, an
/// approval, a notice that wants an answer. The caller sets an id or a width if it needs one.
pub(crate) fn outlined<'a, M: 'a>(
    l: Look,
    tone: u32,
    content: impl Into<Element<'a, M>>,
) -> container::Container<'a, M> {
    container(content)
        .padding(PAD)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(l.raised()).into()),
            border: Border {
                color: color(tone),
                width: 1.0,
                radius: l.radius_popover().into(),
            },
            ..container::Style::default()
        })
}

fn left_line<'a, M: 'a>(tone: u32, r: f32) -> Element<'a, M> {
    container(iced::widget::space())
        .width(crate::kit::line::ACCENT_LINE)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(tone).into()),
            border: Border {
                radius: iced::border::Radius::default().top_left(r).bottom_left(r),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

pub(crate) fn lined<'a, M: 'a>(
    l: Look,
    tone: u32,
    content: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let edge = left_line(tone, l.radius_card());
    let inner = container(content).padding(PAD).width(Length::Fill);
    container(iced::widget::row![edge, inner].height(Length::Shrink))
        .width(Length::Fill)
        .style(move |_| style(l))
        .into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Plain,
    Selected,
    Alert,
}

fn button_style(l: Look, edge: Edge, status: button::Status) -> button::Style {
    let fill = if hot(status) {
        l.selected()
    } else {
        l.raised()
    };
    let line = match edge {
        Edge::Plain => l.border_strong(),
        Edge::Selected => theme::ACCENT,
        Edge::Alert => theme::REMOVED,
    };
    button::Style {
        background: Some(color(fill).into()),
        text_color: color(theme::TEXT),
        border: Border {
            color: color(line),
            width: crate::kit::line::HAIRLINE,
            radius: l.radius_popover().into(),
        },
        shadow: theme::raised_shadow(),
        ..button::Style::default()
    }
}

pub(crate) fn card_button<'a, M: Clone + 'a>(
    l: Look,
    content: impl Into<Element<'a, M>>,
    edge: Edge,
    height: impl Into<Length>,
    press: M,
) -> Element<'a, M> {
    card_button_lined(l, content, edge, None, height, press)
}

pub(crate) fn card_button_lined<'a, M: Clone + 'a>(
    l: Look,
    content: impl Into<Element<'a, M>>,
    edge: Edge,
    line: Option<u32>,
    height: impl Into<Length>,
    press: M,
) -> Element<'a, M> {
    let inner = container(content).padding(PAD).clip(true);
    let face: Element<'a, M> = match line {
        Some(tone) => iced::widget::row![left_line(tone, l.radius_popover()), inner]
            .height(Length::Fill)
            .into(),
        None => inner.into(),
    };
    button(face)
        .padding(0)
        .width(Length::Fill)
        .height(height)
        .on_press(press)
        .style(move |_, status| button_style(l, edge, status))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_holds_its_content_eight_pixels_in() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = card(l, l.text("x"));
        let mut sim = crate::testing::simulator(el);
        let t = sim.find("x").unwrap().bounds();
        assert!((t.x - PAD).abs() < 0.5 && (t.y - PAD).abs() < 0.5, "{t:?}");
        assert!(sim.snapshot(&iced::Theme::Dark).is_ok());
    }

    #[test]
    fn a_lined_card_keeps_its_content_height_with_the_line_inside_its_left_edge() {
        let l = Look::DEFAULT;
        let page: Element<'_, u8> = iced::widget::column![
            container(lined(l, theme::WARNING, l.text("x"))).id("c"),
            l.text("under")
        ]
        .into();
        let size = iced::Size::new(400.0, 600.0);
        let mut sim = iced_test::Simulator::with_size(crate::testing::settings(), size, page);
        let b = sim.find(iced::widget::Id::new("c")).unwrap().bounds();
        let t = sim.find("x").unwrap().bounds();
        assert!(
            (t.x - b.x - crate::kit::line::ACCENT_LINE - PAD).abs() < 0.5,
            "{t:?}"
        );
        assert!(
            (b.height - t.height - 2.0 * PAD).abs() < 0.5,
            "shrinks: {b:?}"
        );
        let under = sim.find("under").unwrap().bounds();
        assert!((under.y - b.y - b.height).abs() < 0.5, "{under:?}");
    }

    #[test]
    fn a_card_is_raised_with_the_strong_line_and_the_card_radius_in_both_themes() {
        for l in [
            Look::DEFAULT,
            Look {
                black: true,
                ..Look::DEFAULT
            },
        ] {
            let s = style(l);
            assert_eq!(s.background, Some(color(l.raised()).into()));
            assert_eq!(s.border.color, color(l.border_strong()));
            assert!((s.border.width - 1.0).abs() < f32::EPSILON);
            assert_eq!(s.border.radius, l.radius_card().into());
        }
    }

    #[test]
    fn a_card_button_holds_its_content_eight_pixels_in_and_sends_its_message() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(card_button(l, l.text("x"), Edge::Plain, 60.0, 4))
            .id("c")
            .into();
        let mut sim = crate::testing::simulator(el);
        let b = sim.find(iced::widget::Id::new("c")).unwrap().bounds();
        assert!((b.height - 60.0).abs() < 0.5, "{b:?}");
        let t = sim.find("x").unwrap().bounds();
        assert!((t.x - b.x - PAD).abs() < 0.5 && (t.y - b.y - PAD).abs() < 0.5);
        sim.click("x").unwrap();
        assert_eq!(sim.into_messages().collect::<Vec<_>>(), [4]);
    }

    #[test]
    fn a_card_buttons_edge_names_its_state_and_hover_raises_it() {
        use button::Status::{Active, Hovered};
        for l in [
            Look::DEFAULT,
            Look {
                black: true,
                ..Look::DEFAULT
            },
        ] {
            for (edge, line) in [
                (Edge::Plain, l.border_strong()),
                (Edge::Selected, theme::ACCENT),
                (Edge::Alert, theme::REMOVED),
            ] {
                let s = button_style(l, edge, Active);
                assert_eq!(s.border.color, color(line), "{edge:?}");
                assert!((s.border.width - 1.0).abs() < f32::EPSILON);
                assert_eq!(s.border.radius, l.radius_popover().into());
                assert_eq!(s.background, Some(color(l.raised()).into()));
                let hot = button_style(l, edge, Hovered);
                assert_eq!(hot.background, Some(color(l.selected()).into()));
            }
        }
    }
}
