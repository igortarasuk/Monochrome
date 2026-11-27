use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{container, row, space};
use iced::{Element, Length};

use crate::icons::ui::{self, Ui};
use crate::kit::button::icon_button_small;
pub(crate) use crate::kit::row::PAD;
use crate::kit::section::GAP;
use crate::layout::elide_to;
use crate::theme::{Look, color};
use crate::views::repo::chrome::ui_width;

pub(crate) fn room(l: Look, width: f32, dismiss: bool) -> f32 {
    let close = if dismiss { GAP + l.chip() } else { 0.0 };
    (width - 2.0 * PAD - l.icon_sm() - 2.0 * GAP - close).max(0.0)
}

pub(crate) fn notice<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    tone: u32,
    text: &str,
    width: f32,
    dismiss: Option<M>,
) -> Element<'a, M> {
    let measure = |t: &str| ui_width(t, l.ui);
    let cut = elide_to(text, room(l, width, dismiss.is_some()), &measure);
    let mut line = row![
        ui::bare(icon, l.icon_sm()).color(color(tone)),
        l.text(cut).color(color(tone)).wrapping(Wrapping::None),
        space().width(Length::Fill),
    ]
    .spacing(GAP)
    .height(l.row_h())
    .align_y(Vertical::Center);
    if let Some(m) = dismiss {
        line = line.push(icon_button_small(l, Ui::X, Some(m)));
    }
    container(line).width(width).padding([0.0, PAD]).into()
}

pub(crate) fn empty<'a, M: 'a>(l: Look, text: &str) -> Element<'a, M> {
    container(
        l.text(text.to_owned())
            .color(color(crate::theme::TEXT_MUTED))
            .wrapping(Wrapping::WordOrGlyph)
            .align_x(iced::alignment::Horizontal::Center),
    )
    .center_x(Length::Fill)
    .padding([0.0, PAD])
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{ph, simulator};
    use crate::theme;

    #[test]
    fn a_notice_is_one_row_with_its_icon_text_and_close_in_order() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(notice(
            l,
            Ui::Warning,
            theme::ERROR,
            "stage not saved",
            300.0,
            Some(3),
        ))
        .id("n")
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("n")).unwrap().bounds();
        assert!((b.height - l.row_h()).abs() < 0.5, "{b:?}");
        let icon = ui.find(ph(Ui::Warning).as_str()).unwrap().bounds();
        let text = ui.find("stage not saved").unwrap().bounds();
        let close = ui.find(ph(Ui::X).as_str()).unwrap().bounds();
        assert!((icon.height - l.icon_sm()).abs() < 0.5, "14 px: {icon:?}");
        assert!((icon.x - b.x - PAD).abs() < 0.5, "8 px in: {icon:?}");
        assert!(icon.x + icon.width <= text.x && text.x + text.width <= close.x);
        assert!(close.x + close.width <= b.x + b.width - PAD + 0.5);
        ui.click(ph(Ui::X).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn a_long_notice_is_cut_with_an_ellipsis_to_its_room() {
        crate::testing::load_fonts();
        let l = Look::DEFAULT;
        let long = "the board changed underneath, look again, and again, and again";
        let w = 200.0;
        let el: Element<'_, u8> = notice(l, Ui::Info, theme::TEXT_MUTED, long, w, None);
        let mut ui = simulator(el);
        assert!(ui.find(long).is_err(), "cut");
        let r = room(l, w, false);
        let cut = elide_to(long, r, &|t: &str| ui_width(t, l.ui));
        assert!(cut.ends_with('…'), "{cut}");
        let t = ui.find(cut.as_str()).unwrap().bounds();
        assert!(t.width <= r + 0.5, "{t:?} in {r}");
        assert!(room(l, w, true) < r, "the close takes room");
        let el: Element<'_, u8> = container(notice(l, Ui::Info, theme::TEXT, long, w, Some(1)))
            .id("n")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("n")).unwrap().bounds();
        let x = ui.find(ph(Ui::X).as_str()).unwrap().bounds();
        let mid = b.x + b.width - PAD - l.chip() / 2.0;
        assert!((x.x + x.width / 2.0 - mid).abs() < 0.5, "8 px in: {x:?}");
        assert!(room(l, 0.0, true).abs() < f32::EPSILON);
    }

    #[test]
    fn an_empty_state_is_one_muted_sentence_centred_in_its_slot() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(empty(l, "Nothing planned"))
            .width(300)
            .id("e")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("e")).unwrap().bounds();
        let t = ui.find("Nothing planned").unwrap().bounds();
        let mid = b.x + b.width / 2.0;
        assert!((t.x + t.width / 2.0 - mid).abs() < 1.0, "centred: {t:?}");
        let long = "word ".repeat(30);
        let el: Element<'_, u8> = container(empty(l, long.trim())).width(200).into();
        let mut ui = simulator(el);
        let t = ui.find(long.trim()).unwrap().bounds();
        assert!(t.width <= 200.0 - 2.0 * PAD + 0.5, "wrapped: {t:?}");
        assert!(t.height > l.ui * 2.0, "on several lines: {t:?}");
    }
}
