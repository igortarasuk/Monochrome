use iced::Element;
use iced::widget::text::Wrapping;
use iced::widget::{container, tooltip};

use crate::theme::{self, Look, color};

const PAD: [f32; 2] = [4.0, 8.0];

pub(crate) fn with_tip<'a, M: 'a>(
    l: Look,
    face: impl Into<Element<'a, M>>,
    tip: String,
    side: tooltip::Position,
) -> Element<'a, M> {
    tooltip(face, tip_box(l, tip), side).into()
}

pub(crate) fn tip_box<'a, M: 'a>(l: Look, tip: String) -> Element<'a, M> {
    container(
        l.text(tip)
            .size(l.meta())
            .color(color(theme::TEXT))
            .wrapping(Wrapping::None),
    )
    .padding(PAD)
    .style(move |_| crate::kit::popover::card_style(l))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::ui::Ui;
    use crate::kit::button::icon_button;
    use crate::testing::{ph, simulator};

    #[test]
    fn a_tipped_button_draws_its_face_only_until_hovered_and_presses() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(with_tip(
            l,
            icon_button(l, Ui::Stop, false, 1),
            "Stop".into(),
            tooltip::Position::Bottom,
        ))
        .id("b")
        .into();
        let mut ui = simulator(el);
        assert!(ui.find("Stop").is_err(), "no tip at rest");
        let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
        assert!(
            (b.width - Look::DEFAULT.ctrl()).abs() < 0.5,
            "the face alone: {b:?}"
        );
        ui.click(ph(Ui::Stop).as_str()).unwrap();
        assert_eq!(
            ui.into_messages().collect::<Vec<_>>(),
            [1],
            "the face presses"
        );
    }

    #[test]
    fn a_tip_box_is_meta_text_on_the_card() {
        let l = Look::DEFAULT;
        let mut ui = simulator(tip_box::<u8>(l, "Pull: nothing to pull".into()));
        let t = ui.find("Pull: nothing to pull").unwrap().bounds();
        assert!(t.height < l.ui * 1.4, "meta size: {t:?}");
    }
}
