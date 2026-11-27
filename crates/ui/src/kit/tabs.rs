use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, container, row};
use iced::{Border, Element};

use crate::theme::{self, Look, color};

pub(crate) const PAD: f32 = 5.0;
pub(crate) const GAP: f32 = 2.0;
pub(crate) const EXTRA: f32 = PAD * 2.0 + GAP;

fn style(l: Look, on: bool, status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let (fill, text) = if on {
        (Some(l.selected()), theme::TEXT_STRONG)
    } else if status == button::Status::Disabled {
        (None, theme::TEXT_FAINT)
    } else if hot {
        (Some(l.raised()), theme::TEXT)
    } else {
        (None, theme::TEXT_MUTED)
    };
    button::Style {
        background: fill.map(|f| color(f).into()),
        text_color: color(text),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub(crate) fn pill_tabs<'a, M: Clone + 'a>(
    l: Look,
    items: impl IntoIterator<Item = (String, bool, M)>,
) -> Element<'a, M> {
    pill_tabs_maybe(l, items.into_iter().map(|(t, on, m)| (t, on, Some(m))))
}

pub(crate) fn pill_tabs_maybe<'a, M: Clone + 'a>(
    l: Look,
    items: impl IntoIterator<Item = (String, bool, Option<M>)>,
) -> Element<'a, M> {
    pill_row(l, items).into()
}

pub(crate) fn pill_wrap<'a, M: Clone + 'a>(
    l: Look,
    items: impl IntoIterator<Item = (String, bool, Option<M>)>,
) -> Element<'a, M> {
    pill_row(l, items).wrap().vertical_spacing(GAP).into()
}

fn pill_row<'a, M: Clone + 'a>(
    l: Look,
    items: impl IntoIterator<Item = (String, bool, Option<M>)>,
) -> iced::widget::Row<'a, M> {
    row(items
        .into_iter()
        .map(|(label, on, press)| pill(l, label, on, press).into()))
    .spacing(GAP)
    .align_y(Vertical::Center)
}

pub(crate) fn pill<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    on: bool,
    press: Option<M>,
) -> button::Button<'a, M> {
    button(
        container(l.text(label.into()).wrapping(Wrapping::None))
            .center_y(l.pill())
            .padding([0.0, PAD]),
    )
    .padding(0)
    .height(l.pill())
    .on_press_maybe(press)
    .style(move |_, status| style(l, on, status))
}

#[cfg(test)]
mod tests {
    use iced::widget::container;

    use super::*;
    use crate::testing::simulator;

    fn three(l: Look, active: usize) -> Element<'static, u8> {
        let items = ["Sessions", "Explorer", "Changes"]
            .into_iter()
            .enumerate()
            .map(move |(ix, t)| (t.to_owned(), ix == active, u8::try_from(ix).unwrap()));
        container(pill_tabs(l, items)).id("tabs").into()
    }

    #[test]
    fn pills_sit_left_to_right_two_pixels_apart_and_pill_high() {
        let l = Look::DEFAULT;
        let mut ui = simulator(three(l, 1));
        let b = ui.find(iced::widget::Id::new("tabs")).unwrap().bounds();
        assert!((b.height - l.pill()).abs() < 0.5, "{b:?}");
        let r: Vec<_> = ["Sessions", "Explorer", "Changes"]
            .iter()
            .map(|t| ui.find(*t).unwrap().bounds())
            .collect();
        assert!((r[0].x - b.x - PAD).abs() < 0.5, "5 px padding: {:?}", r[0]);
        for w in r.windows(2) {
            let gap = w[1].x - (w[0].x + w[0].width);
            assert!((gap - (2.0 * PAD + GAP)).abs() < 1.0, "{gap}");
        }
        let mid = b.y + b.height / 2.0;
        for t in &r {
            assert!((t.y + t.height / 2.0 - mid).abs() < 1.0, "centred: {t:?}");
        }
    }

    #[test]
    fn a_pill_without_a_message_is_faint_and_sends_nothing() {
        let l = Look::DEFAULT;
        let items = [
            ("On".to_owned(), false, Some(1u8)),
            ("Off".to_owned(), false, None),
        ];
        let mut ui = simulator(pill_tabs_maybe(l, items));
        ui.click("Off").unwrap();
        ui.click("On").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [1]);
        let faint = style(l, false, button::Status::Disabled);
        assert_eq!(faint.text_color, color(theme::TEXT_FAINT));
        assert!(faint.background.is_none());
    }

    #[test]
    fn wrapped_pills_take_a_new_line_rather_than_squeeze() {
        use crate::testing::geometry::{first_overlap, uncut_ui};
        let l = Look::DEFAULT;
        let words = ["acceptEdits", "bypassPermissions", "dontAsk", "plan"];
        let items = words.map(|w| (w.to_owned(), false, Some(0u8)));
        let el = container(pill_wrap(l, items)).width(160.0);
        let mut ui = simulator(el);
        let r: Vec<_> = words
            .iter()
            .map(|t| ui.find(*t).unwrap().bounds())
            .collect();
        for (w, b) in words.iter().zip(&r) {
            assert!(uncut_ui(l, w, *b), "{w} squeezed: {b:?}");
        }
        assert!(r[1].y > r[0].y, "the second pill wraps: {r:?}");
        assert_eq!(first_overlap(&r), None);
    }

    #[test]
    fn a_press_on_a_pill_sends_its_message() {
        let mut ui = simulator(three(Look::DEFAULT, 0));
        ui.click("Changes").unwrap();
        ui.click("Sessions").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [2, 0]);
    }

    #[test]
    fn the_active_pill_is_selected_and_the_rest_quiet_until_hovered() {
        use button::Status::{Active, Hovered, Pressed};
        for l in [
            Look::DEFAULT,
            Look {
                black: true,
                ..Look::DEFAULT
            },
        ] {
            for (on, status, fill, text) in [
                (true, Active, Some(l.selected()), theme::TEXT_STRONG),
                (true, Hovered, Some(l.selected()), theme::TEXT_STRONG),
                (false, Active, None, theme::TEXT_MUTED),
                (false, Hovered, Some(l.raised()), theme::TEXT),
                (false, Pressed, Some(l.raised()), theme::TEXT),
            ] {
                let s = style(l, on, status);
                assert_eq!(
                    s.background,
                    fill.map(|f| color(f).into()),
                    "{on} {status:?}"
                );
                assert_eq!(s.text_color, color(text), "{on} {status:?}");
                assert_eq!(s.border.radius, l.radius_row().into());
                assert!(s.border.width.abs() < f32::EPSILON, "no outline");
            }
        }
    }

    #[test]
    fn pills_grow_with_the_fonts() {
        let big = Look {
            ui: 20.0,
            ..Look::DEFAULT
        };
        let mut ui = simulator(three(big, 2));
        let b = ui.find(iced::widget::Id::new("tabs")).unwrap().bounds();
        assert!((b.height - big.pill()).abs() < 0.5, "{b:?}");
        assert!(big.pill() > Look::DEFAULT.pill());
    }

    #[test]
    fn one_pill_is_pill_high_and_sends_its_press() {
        let el = container(pill(Look::DEFAULT, "Source", false, Some(7u8))).id("p");
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("p")).unwrap().bounds();
        assert!(
            (b.height - Look::DEFAULT.pill()).abs() < f32::EPSILON,
            "{b:?}"
        );
        ui.click("Source").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7]);
    }
}
