use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, row};
use iced::{Border, Color, Element, Length};

use crate::icons::ui::{self, Ui};
use crate::theme::{self, Look, color};
use crate::widgets::menu;

const GAP: f32 = 4.0;
const DISABLED: f32 = theme::DISABLED;

fn style(l: Look, status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let fill = if hot { l.selected() } else { l.raised() };
    button::Style {
        background: Some(color(fill).into()),
        text_color: color(theme::TEXT),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

fn choice_style(l: Look, on: bool, status: button::Status) -> button::Style {
    let mut s = if on {
        button::Style {
            background: Some(color(l.selected()).into()),
            text_color: color(theme::TEXT_STRONG),
            border: Border {
                radius: l.radius_row().into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    } else {
        style(l, status)
    };
    if status == button::Status::Disabled {
        s.background = s.background.map(|b| b.scale_alpha(DISABLED));
        s.text_color = s.text_color.scale_alpha(DISABLED);
    }
    s
}

pub(crate) fn choice<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    on: bool,
    press: M,
) -> Element<'a, M> {
    choice_or(l, label, on, Ok(press))
}

pub(crate) fn choice_or<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    on: bool,
    press: Result<M, String>,
) -> Element<'a, M> {
    let (press, why) = match press {
        Ok(m) => (Some(m), None),
        Err(why) => (None, Some(why)),
    };
    let face = button(face(l, Size::Chip, None, label.into(), false))
        .height(l.chip())
        .padding([0.0, theme::MAX_PAD])
        .on_press_maybe(press)
        .style(move |_, status| choice_style(l, on, status));
    match why {
        Some(why) => {
            crate::kit::button::with_tip(l, face, why, iced::widget::tooltip::Position::Bottom)
        }
        None => face.into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Size {
    Chip,
    Control,
}

impl Size {
    fn height(self, l: Look) -> f32 {
        match self {
            Size::Chip => l.chip(),
            Size::Control => l.ctrl(),
        }
    }

    fn text(self, l: Look) -> f32 {
        match self {
            Size::Chip => l.meta(),
            Size::Control => l.ui,
        }
    }
}

fn face<'a, M: 'a>(
    l: Look,
    size: Size,
    icon: Option<Ui>,
    label: String,
    caret: bool,
) -> iced::widget::Row<'a, M> {
    let small = l.icon_sm();
    let mut line = row![]
        .spacing(GAP)
        .height(Length::Fill)
        .align_y(Vertical::Center);
    if let Some(icon) = icon {
        line = line.push(ui::view(icon, small));
    }
    line = line.push(l.text(label).size(size.text(l)).wrapping(Wrapping::None));
    if caret {
        line = line.push(ui::view(Ui::CaretDown, small));
    }
    line
}

pub(crate) fn chip<'a, M: Clone + 'a>(
    l: Look,
    icon: Option<Ui>,
    label: impl Into<String>,
    caret: bool,
    press: M,
) -> Element<'a, M> {
    button(face(l, Size::Chip, icon, label.into(), caret))
        .height(l.chip())
        .padding([0.0, theme::MAX_PAD])
        .on_press(press)
        .style(move |_, status| style(l, status))
        .into()
}

pub(crate) fn chip_at<'a, M: Clone + 'a>(
    l: Look,
    icon: Option<Ui>,
    label: impl Into<String>,
    caret: bool,
    open: impl Fn(iced::Point) -> M + 'a,
) -> Element<'a, M> {
    chip_at_in(l, Size::Chip, icon, label, caret, open)
}

pub(crate) fn chip_at_in<'a, M: Clone + 'a>(
    l: Look,
    size: Size,
    icon: Option<Ui>,
    label: impl Into<String>,
    caret: bool,
    open: impl Fn(iced::Point) -> M + 'a,
) -> Element<'a, M> {
    let face = button(face(l, size, icon, label.into(), caret))
        .height(size.height(l))
        .padding([0.0, theme::MAX_PAD])
        .on_press_with(move || open(menu::pointer().unwrap_or(iced::Point::ORIGIN)))
        .style(move |_, status| style(l, status));
    menu::Trigger::watch(face).into()
}

pub(crate) fn knob_still<'a, M: 'a>(
    l: Look,
    size: Size,
    icon: Ui,
    label: String,
    tone: u32,
) -> Element<'a, M> {
    let line = row![
        ui::view(icon, l.icon_sm()),
        l.text(label)
            .size(size.text(l))
            .color(color(tone))
            .wrapping(Wrapping::None),
    ]
    .spacing(GAP)
    .height(Length::Fill)
    .align_y(Vertical::Center);
    iced::widget::container(line)
        .height(size.height(l))
        .padding([0.0, theme::MAX_PAD])
        .style(move |_| {
            let b = style(l, button::Status::Active);
            iced::widget::container::Style {
                background: b.background,
                text_color: Some(b.text_color),
                border: b.border,
                ..iced::widget::container::Style::default()
            }
        })
        .into()
}

pub(crate) fn knob_at_in<'a, M: Clone + 'a>(
    l: Look,
    size: Size,
    icon: Ui,
    label: String,
    tone: u32,
    mark: Option<&'static str>,
    open: impl Fn(iced::Point) -> M + 'a,
) -> Element<'a, M> {
    let small = l.icon_sm();
    let mut line = row![ui::view(icon, small)]
        .spacing(GAP)
        .height(Length::Fill)
        .align_y(Vertical::Center);
    line = line.push(
        l.text(label)
            .size(size.text(l))
            .color(color(tone))
            .wrapping(Wrapping::None),
    );
    if let Some(mark) = mark {
        let word = l.text(mark).size(l.meta()).color(color(theme::MODIFIED));
        line = line.push(word.wrapping(Wrapping::None));
    }
    line = line.push(ui::view(Ui::CaretDown, small));
    let face = button(line)
        .height(size.height(l))
        .padding([0.0, theme::MAX_PAD])
        .on_press_with(move || open(menu::pointer().unwrap_or(iced::Point::ORIGIN)))
        .style(move |_, status| style(l, status));
    menu::Trigger::watch(face).into()
}

pub(crate) fn chip_extra(l: Look, icon: bool, caret: bool) -> f32 {
    let part = l.icon_sm() + GAP;
    2.0 * theme::MAX_PAD + f32::from(u8::from(icon)) * part + f32::from(u8::from(caret)) * part
}

fn tag_style(l: Look, tone: u32) -> iced::widget::container::Style {
    iced::widget::container::Style {
        background: Some(color(l.raised()).into()),
        text_color: Some(color(tone)),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..iced::widget::container::Style::default()
    }
}

pub(crate) fn tag<'a, M: 'a>(
    l: Look,
    icon: Option<Ui>,
    label: impl Into<String>,
) -> Element<'a, M> {
    tag_in(l, icon, label, theme::TEXT)
}

pub(crate) fn tag_in<'a, M: 'a>(
    l: Look,
    icon: Option<Ui>,
    label: impl Into<String>,
    tone: u32,
) -> Element<'a, M> {
    tag_face(l, icon, label.into(), tone, theme::ui_font(), false)
}

pub(crate) fn tag_mini<'a, M: 'a>(l: Look, label: impl Into<String>, tone: u32) -> Element<'a, M> {
    tag_sized(
        l,
        None,
        label.into(),
        (tone, theme::ui_font(), false),
        l.mini(),
    )
}

fn strong_font() -> iced::Font {
    iced::Font {
        weight: iced::font::Weight::Semibold,
        ..theme::ui_font()
    }
}

pub(crate) fn tag_strong<'a, M: 'a>(
    l: Look,
    label: impl Into<String>,
    tone: u32,
) -> Element<'a, M> {
    tag_face(l, None, label.into(), tone, strong_font(), false)
}

pub(crate) fn tag_strong_width(l: Look, label: &str) -> f32 {
    2.0 * theme::MAX_PAD + crate::views::repo::chrome::width_in(label, l.meta(), strong_font())
}

fn tag_face<'a, M: 'a>(
    l: Look,
    icon: Option<Ui>,
    label: String,
    tone: u32,
    font: iced::Font,
    ring: bool,
) -> Element<'a, M> {
    tag_sized(l, icon, label, (tone, font, ring), l.chip())
}

fn tag_sized<'a, M: 'a>(
    l: Look,
    icon: Option<Ui>,
    label: String,
    (tone, font, ring): (u32, iced::Font, bool),
    height: f32,
) -> Element<'a, M> {
    let small = l.icon_sm();
    let mut line = row![]
        .spacing(GAP)
        .height(Length::Fill)
        .align_y(Vertical::Center);
    if let Some(icon) = icon {
        line = line.push(ui::view(icon, small));
    }
    line = line.push(
        l.text(label)
            .size(l.meta())
            .font(font)
            .wrapping(Wrapping::None),
    );
    iced::widget::container(line)
        .height(height)
        .padding([0.0, theme::MAX_PAD])
        .style(move |_| {
            if ring {
                ring_style(l, tone)
            } else {
                tag_style(l, tone)
            }
        })
        .into()
}

pub(crate) fn tag_ring<'a, M: 'a>(l: Look, label: impl Into<String>, tone: u32) -> Element<'a, M> {
    tag_face(l, None, label.into(), tone, theme::ui_font(), true)
}

fn ring_style(l: Look, tone: u32) -> iced::widget::container::Style {
    let mut s = tag_style(l, tone);
    s.border.color = color(tone);
    s.border.width = 1.0;
    s
}

pub(crate) fn tag_width(l: Look, label: &str, icon: bool) -> f32 {
    let lead = if icon { l.icon_sm() + GAP } else { 0.0 };
    2.0 * theme::MAX_PAD + lead + crate::views::repo::chrome::ui_width(label, l.meta())
}

pub(crate) fn dot_size(l: Look) -> f32 {
    (l.icon() / 2.0).round()
}

pub(crate) fn dot_lead(l: Look) -> f32 {
    dot_size(l) + GAP
}

fn dot<'a, M: 'a>(c: Color, d: f32) -> Element<'a, M> {
    iced::widget::container(iced::widget::space())
        .width(d)
        .height(d)
        .style(move |_| iced::widget::container::Style {
            background: Some(c.into()),
            border: Border {
                radius: (d / 2.0).into(),
                ..Border::default()
            },
            ..iced::widget::container::Style::default()
        })
        .into()
}

fn marked_face<'a, M: 'a>(l: Look, mark: Option<Color>, label: String) -> iced::widget::Row<'a, M> {
    let mut line = row![]
        .spacing(GAP)
        .height(Length::Fill)
        .align_y(Vertical::Center);
    if let Some(c) = mark {
        line = line.push(dot(c, dot_size(l)));
    }
    line.push(l.text(label).size(l.meta()).wrapping(Wrapping::None))
}

pub(crate) fn tag_dot<'a, M: 'a>(
    l: Look,
    mark: Option<Color>,
    label: impl Into<String>,
    tone: u32,
) -> Element<'a, M> {
    iced::widget::container(marked_face(l, mark, label.into()))
        .height(l.chip())
        .padding([0.0, theme::MAX_PAD])
        .style(move |_| tag_style(l, tone))
        .into()
}

pub(crate) fn tag_dot_width(l: Look, label: &str, mark: bool) -> f32 {
    let lead = if mark { dot_lead(l) } else { 0.0 };
    2.0 * theme::MAX_PAD + lead + crate::views::repo::chrome::ui_width(label, l.meta())
}

fn tag_button_style(l: Look, tone: u32, status: button::Status) -> button::Style {
    button::Style {
        text_color: color(tone),
        ..style(l, status)
    }
}

pub(crate) fn tag_button<'a, M: Clone + 'a>(
    l: Look,
    mark: Option<Color>,
    label: impl Into<String>,
    tone: u32,
    press: M,
) -> Element<'a, M> {
    button(marked_face(l, mark, label.into()))
        .height(l.chip())
        .padding([0.0, theme::MAX_PAD])
        .on_press(press)
        .style(move |_, status| tag_button_style(l, tone, status))
        .into()
}

#[cfg(test)]
mod tests {
    use iced::widget::container;

    use super::*;
    use crate::testing::{ph, simulator};

    fn bounds(el: Element<'_, u8>) -> iced::Rectangle {
        let mut ui = simulator(container(el).id("chip"));
        ui.find(iced::widget::Id::new("chip")).unwrap().bounds()
    }

    #[test]
    fn a_chip_shows_its_icon_label_and_caret_in_order_and_sends_its_message() {
        let l = Look::DEFAULT;
        let mut ui = simulator(chip(l, Some(Ui::GitBranch), "main", true, 3_u8));
        let icon = ui.find(ph(Ui::GitBranch).as_str()).unwrap().bounds();
        let label = ui.find("main").unwrap().bounds();
        let caret = ui.find(ph(Ui::CaretDown).as_str()).unwrap().bounds();
        assert!(icon.x + icon.width <= label.x && label.x + label.width <= caret.x);
        assert!((icon.height - 14.0).abs() < 0.5, "a 14 px icon: {icon:?}");
        ui.click("main").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn a_chip_is_chip_high_and_drops_what_it_is_not_given() {
        let l = Look::DEFAULT;
        let b = bounds(chip(l, None, "Auto", false, 0));
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        let mut ui =
            simulator(container(chip(l, Some(Ui::GitBranch), "main", true, 0_u8)).id("chip"));
        let chip_box = ui.find(iced::widget::Id::new("chip")).unwrap().bounds();
        let mid = chip_box.y + chip_box.height / 2.0;
        for t in [ph(Ui::GitBranch), "main".to_owned(), ph(Ui::CaretDown)] {
            let r = ui.find(t.as_str()).unwrap().bounds();
            assert!(
                (r.y + r.height / 2.0 - mid).abs() < 1.0,
                "{t:?} centred: {r:?} in {chip_box:?}"
            );
        }
        let mut ui = simulator(chip(l, None, "Auto", false, 0_u8));
        assert!(ui.find(ph(Ui::CaretDown).as_str()).is_err(), "no caret");
        let with = bounds(chip(l, None, "Auto", true, 0));
        assert!(with.width > b.width, "the caret takes room");
    }

    #[test]
    fn a_chip_at_reports_where_it_was_pressed_and_its_extra_holds_it() {
        let l = Look::DEFAULT;
        let el: Element<'_, iced::Point> = container(chip_at(l, None, "model-x", true, |p| p))
            .id("at")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("at")).unwrap().bounds();
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        assert!(ui.find(ph(Ui::CaretDown).as_str()).is_ok());
        ui.click("model-x").unwrap();
        let sent: Vec<_> = ui.into_messages().collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(b.contains(sent[0]), "{sent:?} in {b:?}");
        let label = crate::views::repo::chrome::ui_width("model-x", l.meta());
        let w = bounds(chip(l, None, "model-x", true, 0)).width;
        assert!((label + chip_extra(l, false, true) - w).abs() < 1.5, "{w}");
        let w = bounds(chip(l, Some(Ui::GitBranch), "model-x", false, 0)).width;
        assert!((label + chip_extra(l, true, false) - w).abs() < 1.5, "{w}");
        assert!(chip_extra(l, true, true) > chip_extra(l, false, true));
    }

    #[test]
    fn a_control_chip_is_taller_and_its_label_larger_than_a_chip_s() {
        let l = Look::DEFAULT;
        let small: Element<'_, iced::Point> =
            container(chip_at(l, None, "Bypass permissions", true, |p| p))
                .id("at")
                .into();
        let tall: Element<'_, iced::Point> = container(chip_at_in(
            l,
            Size::Control,
            None,
            "Bypass permissions",
            true,
            |p| p,
        ))
        .id("at")
        .into();
        let box_of = |el| {
            let mut ui = simulator(el);
            let b = ui.find(iced::widget::Id::new("at")).unwrap().bounds();
            let label = ui.find("Bypass permissions").unwrap().bounds();
            (b, label)
        };
        let (small_box, small_label) = box_of(small);
        let (tall_box, tall_label) = box_of(tall);
        assert!((small_box.height - l.chip()).abs() < 0.5, "{small_box:?}");
        assert!((tall_box.height - l.ctrl()).abs() < 0.5, "{tall_box:?}");
        assert!(tall_box.height > small_box.height);
        assert!(
            tall_label.width > small_label.width,
            "a 13 px label is wider than a 12 px one: {tall_label:?} {small_label:?}"
        );
        assert!((Size::Chip.text(l) - l.meta()).abs() < f32::EPSILON);
        assert!((Size::Control.text(l) - l.ui).abs() < f32::EPSILON);
    }

    #[test]
    fn a_tag_is_a_chip_high_label_that_never_presses() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = tag(l, Some(Ui::Sparkle), "model-x");
        let b = bounds(el);
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        assert!(
            b.width <= tag_width(l, "model-x", true) + 1.0,
            "the estimate holds it: {b:?}"
        );
        let mut ui = simulator(tag::<u8>(l, None, "work"));
        let _ = ui.click("work");
        assert_eq!(ui.into_messages().count(), 0);
        for l in [l, Look { black: true, ..l }] {
            let s = tag_style(l, theme::TEXT);
            assert_eq!(s.background, Some(color(l.raised()).into()));
            assert_eq!(s.border.radius, l.radius_row().into());
        }
        assert!(tag_width(l, "x", true) > tag_width(l, "x", false));
    }

    #[test]
    fn a_choice_chip_is_chip_high_sends_its_message_and_the_picked_one_is_strong() {
        use button::Status::{Active, Hovered};
        let l = Look::DEFAULT;
        let b = bounds(choice(l, "Files", true, 0));
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        let label = crate::views::repo::chrome::ui_width("Files", l.meta());
        assert!((label + chip_extra(l, false, false) - b.width).abs() < 1.5);
        let mut ui = simulator(choice(l, "Files", false, 7_u8));
        ui.click("Files").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7]);
        for l in [l, Look { black: true, ..l }] {
            for status in [Active, Hovered] {
                let on = choice_style(l, true, status);
                assert_eq!(on.background, Some(color(l.selected()).into()));
                assert_eq!(on.text_color, color(theme::TEXT_STRONG));
                assert_eq!(on.border.radius, l.radius_row().into());
                let off = choice_style(l, false, status);
                assert_eq!(off.background, style(l, status).background);
                assert_eq!(off.text_color, color(theme::TEXT));
            }
        }
    }

    #[test]
    fn a_chip_is_raised_and_hover_raises_it_one_tone() {
        use button::Status::{Active, Hovered, Pressed};
        for l in [
            Look::DEFAULT,
            Look {
                black: true,
                ..Look::DEFAULT
            },
        ] {
            for (status, fill) in [
                (Active, l.raised()),
                (Hovered, l.selected()),
                (Pressed, l.selected()),
            ] {
                let s = style(l, status);
                assert_eq!(s.background, Some(color(fill).into()), "{status:?}");
                assert_eq!(s.text_color, color(theme::TEXT));
                assert_eq!(s.border.radius, l.radius_row().into());
            }
        }
    }

    #[test]
    fn a_toned_tag_draws_its_label_in_the_tone_and_never_presses() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = tag_in(l, None, "review", theme::MODIFIED);
        let b = bounds(el);
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        assert!(b.width <= tag_width(l, "review", false) + 1.0, "{b:?}");
        let mut ui = simulator(tag_in::<u8>(l, None, "review", theme::MODIFIED));
        let _ = ui.click("review");
        assert_eq!(ui.into_messages().count(), 0);
        let s = tag_style(l, theme::MODIFIED);
        assert_eq!(s.text_color, Some(color(theme::MODIFIED)));
        assert_eq!(s.background, Some(color(l.raised()).into()));
    }

    #[test]
    fn a_refused_choice_is_drawn_at_forty_percent_and_sends_nothing() {
        use button::Status::{Active, Disabled};
        let l = Look::DEFAULT;
        let mut ui = simulator(choice_or(
            l,
            "merged",
            false,
            Err::<u8, _>("not merged".into()),
        ));
        ui.click("merged").unwrap();
        assert_eq!(ui.into_messages().count(), 0);
        let mut ui = simulator(choice_or(l, "doing", false, Ok(5_u8)));
        ui.click("doing").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [5]);
        let b = bounds(choice_or(l, "merged", false, Err("why".into())));
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        for on in [false, true] {
            let live = choice_style(l, on, Active);
            let off = choice_style(l, on, Disabled);
            assert_eq!(off.text_color, live.text_color.scale_alpha(DISABLED));
            assert_eq!(
                off.background,
                live.background.map(|f| f.scale_alpha(DISABLED))
            );
        }
    }

    #[test]
    fn a_strong_tag_draws_its_label_at_six_hundred_and_its_width_holds_it() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(tag_strong(l, "verified", theme::ADDED))
            .id("chip")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("chip")).unwrap().bounds();
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        assert!(
            (b.width - tag_strong_width(l, "verified")).abs() < 1.0,
            "{b:?}"
        );
        assert!(tag_strong_width(l, "verified") > tag_width(l, "verified", false));
    }

    #[test]
    fn a_marked_tag_leads_with_its_dot_and_its_width_holds_it() {
        let l = Look::DEFAULT;
        let red = color(theme::REMOVED);
        let el: Element<'_, u8> = container(tag_dot(l, Some(red), "api", theme::TEXT))
            .id("chip")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("chip")).unwrap().bounds();
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        assert!(
            (b.width - tag_dot_width(l, "api", true)).abs() < 1.0,
            "{b:?}"
        );
        let label = ui.find("api").unwrap().bounds();
        let lead = theme::MAX_PAD + dot_lead(l);
        assert!(
            (label.x - b.x - lead).abs() < 1.0,
            "the dot first: {label:?}"
        );
        let _ = ui.click("api");
        assert_eq!(ui.into_messages().count(), 0, "a tag never presses");
        let plain = bounds(tag_dot(l, None, "api", theme::TEXT));
        assert!((plain.width - tag_dot_width(l, "api", false)).abs() < 1.0);
        assert!((plain.width - tag_width(l, "api", false)).abs() < 1.0);
        assert!((dot_size(l) - 8.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_tag_button_sends_its_message_and_keeps_its_tone_under_the_pointer() {
        use button::Status::{Active, Hovered};
        let l = Look::DEFAULT;
        let b = bounds(tag_button(l, None, "15h / 40h", theme::ADDED, 1));
        assert!((b.height - l.chip()).abs() < 0.5, "{b:?}");
        assert!((b.width - tag_dot_width(l, "15h / 40h", false)).abs() < 1.0);
        let mut ui = simulator(tag_button(l, None, "15h / 40h", theme::ADDED, 6_u8));
        ui.click("15h / 40h").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [6]);
        for l in [l, Look { black: true, ..l }] {
            let rest = tag_button_style(l, theme::REMOVED, Active);
            assert_eq!(rest.text_color, color(theme::REMOVED));
            assert_eq!(rest.background, Some(color(l.raised()).into()));
            let hot = tag_button_style(l, theme::REMOVED, Hovered);
            assert_eq!(hot.background, Some(color(l.selected()).into()));
            assert_eq!(hot.text_color, color(theme::REMOVED));
        }
    }

    #[test]
    fn a_ringed_tag_is_the_tag_with_a_one_pixel_line_in_its_tone() {
        let l = Look::DEFAULT;
        let plain = tag_style(l, theme::TEXT_MUTED);
        let ring = ring_style(l, theme::TEXT_MUTED);
        assert_eq!(ring.background, plain.background);
        assert_eq!(ring.border.radius, plain.border.radius, "the chip radius");
        assert_eq!(ring.border.color, color(theme::TEXT_MUTED));
        assert!((ring.border.width - 1.0).abs() < f32::EPSILON);
        let mut ui = simulator(tag_ring::<u8>(l, "default", theme::TEXT_MUTED));
        assert!(ui.find("default").is_ok());
    }
}
