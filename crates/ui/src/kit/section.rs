use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, container, row, space};
use iced::{Element, Length};

use crate::icons::ui::{self, Ui};
use crate::kit::button::icon_button_small;
use crate::theme::{self, Look, color};

pub(crate) const TOP: f32 = 12.0;
pub(crate) const PAD: f32 = theme::MAX_PAD;
pub(crate) const GAP: f32 = 4.0;

pub(crate) fn label_text<'a>(l: Look, s: impl Into<String>) -> iced::widget::Text<'a> {
    l.text(s.into())
        .size(l.meta())
        .font(label_font())
        .color(color(theme::TEXT_MUTED))
        .wrapping(Wrapping::None)
}

pub(crate) fn label_width(l: Look, s: &str) -> f32 {
    crate::views::repo::chrome::width_in(s, l.meta(), label_font())
}

fn label_font() -> iced::Font {
    iced::Font {
        weight: iced::font::Weight::Semibold,
        ..theme::ui_font()
    }
}

pub(crate) fn plus<'a, M: Clone + 'a>(l: Look, press: Option<M>) -> Element<'a, M> {
    icon_button_small(l, Ui::Plus, press)
}

fn line<'a, M: 'a>(
    l: Look,
    lead: Vec<Element<'a, M>>,
    trailing: Option<Element<'a, M>>,
) -> iced::widget::Row<'a, M> {
    let mut r = row(lead)
        .spacing(GAP)
        .height(l.row_h())
        .align_y(Vertical::Center);
    if let Some(t) = trailing {
        r = r.push(space().width(Length::Fill)).push(t);
    }
    r
}

pub(crate) fn section_label<'a, M: 'a>(
    l: Look,
    text: &str,
    trailing: Option<Element<'a, M>>,
) -> Element<'a, M> {
    container(line(l, vec![label_text(l, text).into()], trailing))
        .width(Length::Fill)
        .padding(iced::Padding::from([0.0, PAD]).top(TOP))
        .into()
}

pub(crate) fn fold_label<'a, M: Clone + 'a>(
    l: Look,
    open: bool,
    label: Element<'a, M>,
    trailing: Option<Element<'a, M>>,
    height: f32,
    press: M,
) -> Element<'a, M> {
    let caret = if open { Ui::CaretDown } else { Ui::CaretRight };
    let lead = vec![ui::view(caret, l.icon_sm()).into(), label];
    let top = (height - l.row_h()).max(0.0);
    let fold = button(line(l, lead, None))
        .width(Length::Fill)
        .height(height)
        .padding(iced::Padding::ZERO.left(PAD).top(top))
        .on_press(press)
        .style(|_, _| button::Style::default());
    let mut head = row![fold].height(height).align_y(Vertical::Bottom);
    if let Some(t) = trailing {
        head = head.push(container(t).center_y(l.row_h()));
    }
    container(head)
        .width(Length::Fill)
        .padding(iced::Padding::ZERO.right(PAD))
        .into()
}

#[cfg(test)]
mod tests {
    use iced::widget::{column, container};

    use super::*;
    use crate::testing::{ph, simulator};

    #[test]
    fn a_section_label_is_meta_semibold_muted_under_twelve_pixels() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(column![
            container(space()).height(10).width(10).id("above"),
            container(section_label(l, "Monos", Some(plus(l, Some(1))))).id("label"),
        ])
        .width(200)
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("label")).unwrap().bounds();
        assert!((b.height - (l.row_h() + TOP)).abs() < 0.5, "{b:?}");
        let text = ui.find("Monos").unwrap().bounds();
        assert!((text.x - b.x - PAD).abs() < 0.5, "8 px padding: {text:?}");
        assert!(text.y >= b.y + TOP - 0.5, "12 px above: {text:?} in {b:?}");
        let add = ui.find(ph(Ui::Plus).as_str()).unwrap().bounds();
        assert!((add.x + add.width - (200.0 - PAD)).abs() < 1.0 + (l.chip() - l.icon_sm()) / 2.0);
        let mid = b.y + TOP + l.row_h() / 2.0;
        for r in [text, add] {
            assert!((r.y + r.height / 2.0 - mid).abs() < 1.0, "centred: {r:?}");
        }
        ui.click(ph(Ui::Plus).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn the_label_width_is_what_the_label_draws() {
        for l in [
            Look::DEFAULT,
            Look {
                ui: 16.0,
                ..Look::DEFAULT
            },
        ] {
            let el: Element<'_, u8> = container(label_text(l, "Description")).into();
            let mut ui = simulator(el);
            let drawn = ui.find("Description").unwrap().bounds().width;
            let w = label_width(l, "Description");
            assert!((w - drawn).abs() < 1.0, "{w} vs {drawn}");
            let plain = crate::views::repo::chrome::ui_width("Description", l.meta());
            assert!(w > plain, "600 is wider than 400: {w} vs {plain}");
        }
    }

    #[test]
    fn the_label_text_is_twelve_pixels_at_weight_six_hundred() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = label_text(l, "Projects").into();
        let mut ui = simulator(el);
        let b = ui.find("Projects").unwrap().bounds();
        assert!(b.height < l.ui * 1.4, "meta size: {b:?}");
        let wide: Element<'_, u8> = l.text("Projects").size(l.meta()).into();
        let mut plain = simulator(wide);
        let regular = plain.find("Projects").unwrap().bounds();
        assert!(b.width > regular.width, "600 is wider than 400");
    }

    #[test]
    fn a_fold_label_turns_its_caret_and_sends_its_message() {
        let l = Look::DEFAULT;
        for (open, caret) in [(true, Ui::CaretDown), (false, Ui::CaretRight)] {
            let el: Element<'_, u8> = container(fold_label(
                l,
                open,
                label_text(l, "Zabbix (2)").into(),
                None,
                l.ctrl(),
                9,
            ))
            .id("fold")
            .into();
            let mut ui = simulator(el);
            let b = ui.find(iced::widget::Id::new("fold")).unwrap().bounds();
            assert!((b.height - l.ctrl()).abs() < 0.5, "{b:?}");
            let c = ui.find(ph(caret).as_str()).unwrap().bounds();
            let t = ui.find("Zabbix (2)").unwrap().bounds();
            assert!(c.x + c.width <= t.x, "the caret first");
            assert!(
                t.y >= b.y + l.ctrl() - l.row_h() - 0.5,
                "at the bottom: {t:?}"
            );
            ui.click("Zabbix (2)").unwrap();
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), [9]);
        }
    }

    #[test]
    fn a_fold_labels_trailing_action_is_its_own_press() {
        let l = Look::DEFAULT;
        for (action, want) in [(Some(2), vec![2]), (None, vec![])] {
            let trailing = icon_button_small(l, Ui::ArrowsClockwise, action);
            let label = label_text(l, "Problems").into();
            let el: Element<'_, u8> =
                container(fold_label(l, true, label, Some(trailing), l.row_h(), 9))
                    .width(300)
                    .into();
            let mut ui = simulator(el);
            ui.click(ph(Ui::ArrowsClockwise).as_str()).unwrap();
            let sent: Vec<u8> = ui.into_messages().collect();
            assert_eq!(sent, want, "the action alone, never the fold ({action:?})");
        }
        let label = label_text(l, "Problems").into();
        let again = Some(icon_button_small(l, Ui::ArrowsClockwise, Some(2)));
        let el: Element<'_, u8> = container(fold_label(l, true, label, again, l.row_h(), 9))
            .width(300)
            .into();
        let mut ui = simulator(el);
        ui.click("Problems").unwrap();
        assert_eq!(
            ui.into_messages().collect::<Vec<_>>(),
            [9],
            "the label folds"
        );
    }
}
