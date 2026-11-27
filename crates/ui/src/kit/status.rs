use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, container, row};
use iced::{Border, Element, Length};

use crate::icons::ui::{self, Ui};
use crate::theme::{self, Look, color};

pub(crate) const GAP: f32 = 4.0;
pub(crate) const PART_GAP: f32 = 8.0;
pub(crate) const PAD: f32 = 4.0;
pub(crate) const EDGE: f32 = 6.0 - PAD;
pub(crate) const SPACING: f32 = 4.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) icon: Option<Ui>,
    pub(crate) label: String,
    pub(crate) icon_tone: u32,
    pub(crate) label_tone: u32,
}

impl Part {
    pub(crate) fn muted(icon: Option<Ui>, label: impl Into<String>) -> Self {
        Self {
            icon,
            label: label.into(),
            icon_tone: theme::TEXT_MUTED,
            label_tone: theme::TEXT_MUTED,
        }
    }

    pub(crate) fn icon_in(self, tone: u32) -> Self {
        Self {
            icon_tone: tone,
            ..self
        }
    }

    pub(crate) fn all_in(self, tone: u32) -> Self {
        Self {
            icon_tone: tone,
            label_tone: tone,
            ..self
        }
    }
}

pub(crate) fn part<'a, M: 'a>(l: Look, p: Part) -> Element<'a, M> {
    let mut one = row![].spacing(GAP).align_y(Vertical::Center);
    if let Some(icon) = p.icon {
        one = one.push(ui::bare(icon, l.icon_sm()).color(color(p.icon_tone)));
    }
    one.push(
        l.text(p.label)
            .size(l.meta())
            .color(color(p.label_tone))
            .wrapping(Wrapping::None),
    )
    .into()
}

fn line<'a, M: 'a>(l: Look, parts: Vec<Part>) -> Element<'a, M> {
    let mut out = row![]
        .spacing(PART_GAP)
        .height(Length::Fill)
        .align_y(Vertical::Center);
    for p in parts {
        out = out.push(part(l, p));
    }
    out.into()
}

pub(crate) fn item<'a, M: 'a>(l: Look, part: Part) -> Element<'a, M> {
    plain(l, vec![part])
}

fn plain<'a, M: 'a>(l: Look, parts: Vec<Part>) -> Element<'a, M> {
    container(line(l, parts))
        .height(l.status())
        .padding([0.0, PAD])
        .into()
}

fn style(l: Look, status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hot.then(|| color(l.raised()).into()),
        text_color: color(theme::TEXT_MUTED),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub(crate) fn pressable<'a, M: Clone + 'a>(
    l: Look,
    parts: Vec<Part>,
    press: Option<M>,
) -> Element<'a, M> {
    let Some(press) = press else {
        return plain(l, parts);
    };
    button(line(l, parts))
        .height(l.status())
        .padding([0.0, PAD])
        .on_press(press)
        .style(move |_, status| style(l, status))
        .into()
}

pub(crate) fn pressable_with<'a, M: Clone + 'a>(
    l: Look,
    content: Vec<Element<'a, M>>,
    press: M,
) -> Element<'a, M> {
    let line = row(content)
        .spacing(PART_GAP)
        .height(Length::Fill)
        .align_y(Vertical::Center);
    button(line)
        .height(l.status())
        .padding([0.0, PAD])
        .on_press(press)
        .style(move |_, status| style(l, status))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{ph, simulator};

    fn bounds(el: Element<'_, u8>) -> iced::Rectangle {
        let mut ui = simulator(container(el).id("item"));
        ui.find(iced::widget::Id::new("item")).unwrap().bounds()
    }

    #[test]
    fn an_item_draws_a_small_glyph_then_a_meta_label_centred_in_the_bar_height() {
        let l = Look::DEFAULT;
        let el = item(l, Part::muted(Some(Ui::GitBranch), "main"));
        let b = bounds(el);
        assert!((b.height - l.status()).abs() < 0.5, "{b:?}");
        let mut ui = simulator(container(item::<u8>(
            l,
            Part::muted(Some(Ui::GitBranch), "main"),
        )));
        let icon = ui.find(ph(Ui::GitBranch).as_str()).unwrap().bounds();
        let label = ui.find("main").unwrap().bounds();
        assert!((icon.height - l.icon_sm()).abs() < 0.5, "{icon:?}");
        assert!((icon.x - PAD).abs() < 0.5, "padded: {icon:?}");
        assert!(
            (icon.x + icon.width + GAP - label.x).abs() < 0.5,
            "{icon:?} {label:?}"
        );
        let mid = l.status() / 2.0;
        for r in [icon, label] {
            assert!((r.y + r.height / 2.0 - mid).abs() < 1.0, "centred: {r:?}");
        }
        assert!(label.height < 20.0, "a 12 px label: {label:?}");
    }

    #[test]
    fn a_pressable_item_sends_its_message_once_for_all_its_parts() {
        let l = Look::DEFAULT;
        let parts = vec![
            Part::muted(Some(Ui::XCircle), "1").icon_in(theme::ERROR),
            Part::muted(Some(Ui::Warning), "2").icon_in(theme::MODIFIED),
        ];
        let mut ui = simulator(pressable(l, parts.clone(), Some(7_u8)));
        let one = ui.find("1").unwrap().bounds();
        let two = ui.find("2").unwrap().bounds();
        let next = one.x + one.width + PART_GAP + l.icon_sm() + GAP;
        assert!((next - two.x).abs() < 1.0, "{one:?} {two:?}");
        ui.click("2").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7]);
        let mut ui = simulator(pressable::<u8>(l, parts, None));
        ui.click("1").unwrap();
        assert_eq!(ui.into_messages().count(), 0, "plain without a press");
        let b = bounds(pressable(l, vec![Part::muted(None, "LF")], Some(0)));
        assert!((b.height - l.status()).abs() < 0.5, "{b:?}");
    }

    #[test]
    fn the_tones_reach_the_glyph_and_the_label() {
        let p = Part::muted(Some(Ui::Warning), "n");
        assert_eq!(
            (p.icon_tone, p.label_tone),
            (theme::TEXT_MUTED, theme::TEXT_MUTED)
        );
        let p = p.icon_in(theme::MODIFIED);
        assert_eq!(
            (p.icon_tone, p.label_tone),
            (theme::MODIFIED, theme::TEXT_MUTED)
        );
        let p = p.all_in(theme::ERROR);
        assert_eq!((p.icon_tone, p.label_tone), (theme::ERROR, theme::ERROR));
    }

    #[test]
    fn hover_raises_a_pressable_item_one_tone_in_both_themes() {
        use button::Status::{Active, Hovered, Pressed};
        for l in [
            Look::DEFAULT,
            Look {
                black: true,
                ..Look::DEFAULT
            },
        ] {
            assert_eq!(style(l, Active).background, None);
            for s in [Hovered, Pressed] {
                assert_eq!(style(l, s).background, Some(color(l.raised()).into()));
            }
            assert_eq!(style(l, Active).border.radius, l.radius_row().into());
        }
    }
}
