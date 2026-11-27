use iced::widget::text::Wrapping;
use iced::widget::{button, container, mouse_area, tooltip};
use iced::{Border, Element};

use crate::icons::ui::{self, Ui};
use crate::theme::{self, Look, color};
use crate::widgets::menu::{self, Trigger};

const DISABLED: f32 = theme::DISABLED;

fn style(l: Look, active: bool, status: button::Status) -> button::Style {
    let rest = theme::TEXT_MUTED;
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let tone = if hot || active {
        color(theme::TEXT)
    } else if status == button::Status::Disabled {
        color(rest).scale_alpha(DISABLED)
    } else {
        color(rest)
    };
    button::Style {
        background: hot.then(|| color(l.raised()).into()),
        text_color: tone,
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub(crate) fn icon_button<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    active: bool,
    press: M,
) -> Element<'a, M> {
    icon_button_maybe(l, icon, active, Some(press))
}

pub(crate) fn icon_button_maybe<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    active: bool,
    press: Option<M>,
) -> Element<'a, M> {
    button(container(ui::bare(icon, l.icon())).center(l.ctrl()))
        .padding(0)
        .on_press_maybe(press)
        .style(move |_, status| style(l, active, status))
        .into()
}

pub(crate) fn icon_button_small<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    press: Option<M>,
) -> Element<'a, M> {
    button(container(ui::bare(icon, l.icon_sm())).center(l.chip()))
        .padding(0)
        .on_press_maybe(press)
        .style(move |_, status| style(l, false, status))
        .into()
}

pub(crate) fn glyph_button<'a, M: Clone + 'a>(l: Look, icon: Ui, press: M) -> Element<'a, M> {
    button(ui::bare(icon, l.icon()))
        .padding(0)
        .on_press(press)
        .style(move |_, status| style(l, false, status))
        .into()
}

pub(crate) fn icon_menu<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    open: impl Fn(iced::Point) -> M + 'a,
) -> Element<'a, M> {
    icon_menu_on(l, icon, false, open)
}

pub(crate) fn icon_menu_on<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    active: bool,
    open: impl Fn(iced::Point) -> M + 'a,
) -> Element<'a, M> {
    let face = button(container(ui::bare(icon, l.icon_sm())).center(l.chip()))
        .padding(0)
        .on_press_with(move || open(menu::pointer().unwrap_or(iced::Point::ORIGIN)))
        .style(move |_, status| style(l, active, status));
    Trigger::watch(face).into()
}

const TIP_PAD: [f32; 2] = [4.0, 8.0];

pub(crate) fn tool_button<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    tip: String,
    press: Option<M>,
) -> Element<'a, M> {
    with_tip(
        l,
        icon_button_maybe(l, icon, false, press),
        tip,
        tooltip::Position::Bottom,
    )
}

pub(crate) fn tool_toggle<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    tip: String,
    active: bool,
    press: M,
) -> Element<'a, M> {
    let face = button(container(ui::bare(icon, l.icon())).center(l.ctrl()))
        .padding(0)
        .on_press(press)
        .style(move |_, status| style(l, active, status));
    with_tip(l, face, tip, tooltip::Position::Bottom)
}

pub(crate) fn tool_refused<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    tip: String,
    press: M,
) -> Element<'a, M> {
    let face = button(container(ui::bare(icon, l.icon())).center(l.ctrl()))
        .padding(0)
        .on_press(press)
        .style(move |_, _| style(l, false, button::Status::Disabled));
    with_tip(l, face, tip, tooltip::Position::Bottom)
}

const COUNT_PAD: f32 = 6.0;

pub(crate) fn tool_count<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    label: String,
    tip: String,
    press: Option<M>,
) -> Element<'a, M> {
    let face = iced::widget::row![
        ui::bare(icon, l.icon()),
        l.text(label).size(l.meta()).wrapping(Wrapping::None),
    ]
    .spacing(4)
    .align_y(iced::alignment::Vertical::Center);
    let b = button(container(face).center_y(l.ctrl()))
        .padding([0.0, COUNT_PAD])
        .height(l.ctrl())
        .on_press_maybe(press)
        .style(move |_, status| style(l, false, status));
    with_tip(l, b, tip, tooltip::Position::Bottom)
}

pub(crate) fn mini_tool<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    tip: String,
    press: Option<M>,
) -> Element<'a, M> {
    let face = button(container(ui::bare(icon, l.icon_sm())).center(l.mini()))
        .padding(0)
        .on_press_maybe(press)
        .style(move |_, status| style(l, false, status));
    with_tip(l, face, tip, tooltip::Position::Bottom)
}

pub(crate) fn small_tool<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    tip: String,
    press: Option<M>,
) -> Element<'a, M> {
    with_tip(
        l,
        icon_button_small(l, icon, press),
        tip,
        tooltip::Position::Bottom,
    )
}

pub(crate) fn small_toggle<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    tip: String,
    active: bool,
    press: M,
) -> Element<'a, M> {
    let face = button(container(ui::bare(icon, l.icon_sm())).center(l.chip()))
        .padding(0)
        .on_press(press)
        .style(move |_, status| style(l, active, status));
    with_tip(l, face, tip, tooltip::Position::Bottom)
}

pub(crate) fn with_tip<'a, M: 'a>(
    l: Look,
    face: impl Into<Element<'a, M>>,
    tip: String,
    side: tooltip::Position,
) -> Element<'a, M> {
    tooltip(face, tip_box(l, tip), side).into()
}

fn primary_icon_style(l: Look, status: button::Status) -> button::Style {
    let off = |c: u32| {
        let c = color(c);
        if status == button::Status::Disabled {
            c.scale_alpha(DISABLED)
        } else {
            c
        }
    };
    button::Style {
        background: Some(off(theme::ACCENT).into()),
        text_color: off(l.accent_text()),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub(crate) fn primary_icon<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    tip: String,
    press: Option<M>,
) -> Element<'a, M> {
    let face = button(container(ui::bare(icon, l.icon())).center(l.ctrl()))
        .padding(0)
        .on_press_maybe(press)
        .style(move |_, status| primary_icon_style(l, status));
    with_tip(l, face, tip, tooltip::Position::Top)
}

pub(crate) fn tip_box<'a, M: 'a>(l: Look, tip: String) -> Element<'a, M> {
    container(
        l.text(tip)
            .size(l.meta())
            .color(color(theme::TEXT))
            .wrapping(Wrapping::None),
    )
    .padding(TIP_PAD)
    .style(move |_| crate::kit::popover::card_style(l))
    .into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Primary,
    Secondary,
    Ghost,
}

pub(crate) const TEXT_PAD: f32 = 12.0;
pub(crate) const MINI_PAD: f32 = 6.0;

fn text_style(l: Look, kind: Kind, status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let off = |c: u32| {
        let c = color(c);
        if status == button::Status::Disabled {
            c.scale_alpha(DISABLED)
        } else {
            c
        }
    };
    let (fill, text, outline) = match kind {
        Kind::Primary => (Some(theme::ACCENT), l.accent_text(), None),
        Kind::Secondary => (
            Some(if hot { l.selected() } else { l.raised() }),
            theme::TEXT,
            Some(l.border_strong()),
        ),
        Kind::Ghost => (hot.then(|| l.raised()), theme::TEXT, None),
    };
    let lifted = kind == Kind::Secondary && status != button::Status::Disabled;
    button::Style {
        background: fill.map(|f| off(f).into()),
        text_color: off(text),
        border: Border {
            color: outline.map_or(iced::Color::TRANSPARENT, off),
            width: if outline.is_some() { 1.0 } else { 0.0 },
            radius: l.radius_row().into(),
        },
        shadow: if lifted {
            theme::raised_shadow()
        } else {
            iced::Shadow::default()
        },
        ..button::Style::default()
    }
}

pub(crate) fn text_button<'a, M: Clone + 'a>(
    l: Look,
    kind: Kind,
    label: impl Into<String>,
    press: Option<M>,
) -> Element<'a, M> {
    text_face(l, kind, label.into())
        .on_press_maybe(press)
        .into()
}

fn text_face<'a, M: 'a>(l: Look, kind: Kind, label: String) -> button::Button<'a, M> {
    let mut text = l.text(label).wrapping(Wrapping::None);
    if kind == Kind::Primary {
        text = text.font(iced::Font {
            weight: iced::font::Weight::Semibold,
            ..theme::ui_font()
        });
    }
    button(container(text).center_y(l.ctrl()))
        .padding([0.0, TEXT_PAD])
        .height(l.ctrl())
        .style(move |_, status| text_style(l, kind, status))
}

pub(crate) fn mini<'a, M: Clone + 'a>(
    l: Look,
    kind: Kind,
    label: impl Into<String>,
    press: Option<M>,
) -> Element<'a, M> {
    let mut text = l.text(label.into()).size(l.meta()).wrapping(Wrapping::None);
    if kind == Kind::Primary {
        text = text.font(iced::Font {
            weight: iced::font::Weight::Semibold,
            ..theme::ui_font()
        });
    }
    button(container(text).center_y(l.mini()))
        .padding([0.0, MINI_PAD])
        .height(l.mini())
        .on_press_maybe(press)
        .style(move |_, status| text_style(l, kind, status))
        .into()
}

pub(crate) fn secondary_at<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    open: impl Fn(iced::Point) -> M + 'a,
) -> Element<'a, M> {
    let face = text_face(l, Kind::Secondary, label.into())
        .on_press_with(move || open(menu::pointer().unwrap_or(iced::Point::ORIGIN)));
    Trigger::watch(face).into()
}

pub(crate) fn primary<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    press: Option<M>,
) -> Element<'a, M> {
    text_button(l, Kind::Primary, label, press)
}

pub(crate) fn primary_refused<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    press: M,
) -> Element<'a, M> {
    text_face(l, Kind::Primary, label.into())
        .on_press(press)
        .style(move |_, _| text_style(l, Kind::Primary, button::Status::Disabled))
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

fn split_style(l: Look, side: Side, status: button::Status) -> button::Style {
    let mut s = text_style(l, Kind::Primary, status);
    let fill = color(theme::COMMIT);
    s.background = Some(
        if status == button::Status::Disabled {
            fill.scale_alpha(DISABLED)
        } else {
            fill
        }
        .into(),
    );
    let r = l.radius_row();
    let (left, right) = if side == Side::Left {
        (r, 0.0)
    } else {
        (0.0, r)
    };
    s.border.radius = iced::border::Radius {
        top_left: left,
        top_right: right,
        bottom_right: right,
        bottom_left: left,
    };
    s
}

pub(crate) fn primary_split<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    label: impl Into<String>,
    press: Option<M>,
    open: impl Fn(iced::Point) -> M + 'a,
) -> Element<'a, M> {
    let text = l
        .text(label.into())
        .font(iced::Font {
            weight: iced::font::Weight::Semibold,
            ..theme::ui_font()
        })
        .wrapping(Wrapping::None);
    let face = iced::widget::row![ui::bare(icon, l.icon_sm()), text]
        .spacing(4)
        .align_y(iced::alignment::Vertical::Center);
    let main = button(
        container(face)
            .center_x(iced::Length::Fill)
            .center_y(l.ctrl()),
    )
    .width(iced::Length::Fill)
    .height(l.ctrl())
    .padding([0.0, TEXT_PAD])
    .clip(true)
    .on_press_maybe(press)
    .style(move |_, status| split_style(l, Side::Left, status));
    let caret = button(container(ui::bare(Ui::CaretDown, l.icon_sm())).center(l.ctrl()))
        .padding(0)
        .on_press_with(move || open(menu::pointer().unwrap_or(iced::Point::ORIGIN)))
        .style(move |_, status| split_style(l, Side::Right, status));
    iced::widget::row![main, Trigger::watch(caret)]
        .spacing(1)
        .width(iced::Length::Fill)
        .into()
}

pub(crate) fn secondary<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    press: Option<M>,
) -> Element<'a, M> {
    text_button(l, Kind::Secondary, label, press)
}

pub(crate) fn ghost<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    press: Option<M>,
) -> Element<'a, M> {
    text_button(l, Kind::Ghost, label, press)
}

pub(crate) fn hold<'a, M: Clone + 'a>(
    l: Look,
    label: impl Into<String>,
    enabled: bool,
    down: M,
    up: M,
) -> Element<'a, M> {
    if !enabled {
        return secondary(l, label, None);
    }
    let face = text_face(l, Kind::Secondary, label.into())
        .style(move |_, _| text_style(l, Kind::Secondary, button::Status::Active));
    mouse_area(face)
        .on_press(down)
        .on_release(up.clone())
        .on_exit(up)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{ph, simulator};

    #[test]
    fn a_hold_button_sends_down_on_press_and_up_on_release() {
        use iced::{Event, mouse};
        let l = Look::DEFAULT;
        let mut ui = simulator(hold(l, "Hold", true, 1_u8, 2_u8));
        let at = ui.find("Hold").unwrap().bounds().center();
        ui.point_at(at);
        let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))]);
        let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        ))]);
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [1, 2]);
        let mut off = simulator(hold(l, "Hold", false, 1_u8, 2_u8));
        off.click("Hold").unwrap();
        assert_eq!(off.into_messages().count(), 0, "disabled sends nothing");
    }

    #[test]
    fn the_split_primary_fills_its_width_and_its_parts_send_their_messages() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> =
            iced::widget::container(primary_split(l, Ui::Check, "Commit", Some(1_u8), |_| 2_u8))
                .width(300.0)
                .into();
        let mut ui = simulator(el);
        let label = ui.find("Commit").unwrap().bounds();
        let caret = ui.find(ph(Ui::CaretDown).as_str()).unwrap().bounds();
        let check = ui.find(ph(Ui::Check).as_str()).unwrap().bounds();
        assert!(check.x + check.width <= label.x, "the glyph leads");
        let middle = (300.0 - l.ctrl()) / 2.0;
        let centre = (check.x + label.x + label.width) / 2.0;
        assert!(
            (centre - middle).abs() < 2.0,
            "centred: {centre} vs {middle}"
        );
        assert!(
            caret.x > 300.0 - l.ctrl(),
            "the caret at the right: {caret:?}"
        );
        ui.click("Commit").unwrap();
        ui.click(ph(Ui::CaretDown).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [1, 2]);
        let off = split_style(l, Side::Left, button::Status::Disabled);
        let on = split_style(l, Side::Left, button::Status::Active);
        assert!(off.text_color.a < on.text_color.a, "disabled at 40 %");
        assert!(on.border.radius.top_right.abs() < f32::EPSILON);
        let right = split_style(l, Side::Right, button::Status::Active);
        assert!(right.border.radius.top_left.abs() < f32::EPSILON);
    }

    #[test]
    fn the_split_primary_is_the_commit_tone_not_the_accent() {
        let l = Look::DEFAULT;
        let on = split_style(l, Side::Left, button::Status::Active);
        assert_eq!(on.background, Some(color(theme::COMMIT).into()));
        assert_eq!(on.text_color, color(l.accent_text()));
        let off = split_style(l, Side::Left, button::Status::Disabled);
        assert_eq!(
            off.background,
            Some(color(theme::COMMIT).scale_alpha(DISABLED).into())
        );
    }

    #[test]
    fn an_icon_button_is_a_control_square_and_sends_its_message() {
        let mut ui = simulator(icon_button(Look::DEFAULT, Ui::Gear, false, 7_u8));
        let b = ui.find(ph(Ui::Gear).as_str()).unwrap().bounds();
        assert!((b.height - 16.0).abs() < 0.5, "a 16 px glyph: {b:?}");
        ui.click(ph(Ui::Gear).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7]);
    }

    #[test]
    fn the_icon_button_is_quiet_until_touched_or_active() {
        use button::Status::{Active, Disabled, Hovered, Pressed};
        let l = Look::DEFAULT;
        let raised = Some(color(l.raised()).into());
        let muted = color(theme::TEXT_MUTED);
        let text = color(theme::TEXT);
        for (active, status, tone, fill) in [
            (false, Active, muted, None),
            (false, Disabled, muted.scale_alpha(0.4), None),
            (false, Hovered, text, raised),
            (false, Pressed, text, raised),
            (true, Active, text, None),
            (true, Hovered, text, raised),
        ] {
            let s = style(l, active, status);
            assert_eq!(s.text_color, tone, "{active} {status:?}");
            assert_eq!(s.background, fill, "{active} {status:?}");
            assert!(s.border.width.abs() < f32::EPSILON, "no outline");
            assert_eq!(s.border.radius, l.radius_row().into());
        }
        let black = Look {
            black: true,
            ..Look::DEFAULT
        };
        assert_eq!(
            style(black, false, Hovered).background,
            Some(color(black.raised()).into())
        );
    }

    #[test]
    fn an_icon_button_without_a_message_is_drawn_and_sends_nothing() {
        let mut ui = simulator(icon_button_maybe(
            Look::DEFAULT,
            Ui::Bell,
            false,
            None::<u8>,
        ));
        ui.click(ph(Ui::Bell).as_str()).unwrap();
        assert_eq!(ui.into_messages().count(), 0);
    }

    #[test]
    fn the_small_icon_button_is_a_chip_square_with_a_small_glyph() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(icon_button_small(l, Ui::Plus, Some(2)))
            .id("b")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
        assert!((b.width - l.chip()).abs() < 0.5 && (b.height - l.chip()).abs() < 0.5);
        let g = ui.find(ph(Ui::Plus).as_str()).unwrap().bounds();
        assert!((g.height - 14.0).abs() < 0.5, "a 14 px glyph: {g:?}");
        ui.click(ph(Ui::Plus).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [2]);
        let mut off = simulator(icon_button_small(l, Ui::Plus, None::<u8>));
        off.click(ph(Ui::Plus).as_str()).unwrap();
        assert_eq!(off.into_messages().count(), 0);
    }

    #[test]
    fn an_icon_menu_is_a_chip_square_and_reports_where_it_was_pressed() {
        let l = Look::DEFAULT;
        let el: Element<'_, iced::Point> =
            container(icon_menu(l, Ui::DotsThree, |p| p)).id("b").into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
        assert!((b.width - l.chip()).abs() < 0.5 && (b.height - l.chip()).abs() < 0.5);
        let g = ui.find(ph(Ui::DotsThree).as_str()).unwrap().bounds();
        assert!((g.height - l.icon_sm()).abs() < 0.5, "a 14 px glyph: {g:?}");
        ui.click(ph(Ui::DotsThree).as_str()).unwrap();
        let sent: Vec<_> = ui.into_messages().collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(b.contains(sent[0]), "{sent:?} in {b:?}");
    }

    #[test]
    fn a_refused_tool_is_faint_and_still_presses() {
        use button::Status::{Active, Disabled};
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(tool_refused(l, Ui::PaperPlaneRight, "no".into(), 3))
            .id("b")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
        assert!((b.width - l.ctrl()).abs() < 0.5, "a control square: {b:?}");
        ui.click(ph(Ui::PaperPlaneRight).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [3]);
        assert_ne!(style(l, false, Disabled), style(l, false, Active));
    }

    #[test]
    fn a_count_tool_draws_its_glyph_then_its_count_and_sends() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(tool_count(
            l,
            Ui::ChatCircle,
            "3 · 1 outdated".into(),
            "Next comment".into(),
            Some(5),
        ))
        .id("b")
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
        assert!((b.height - l.ctrl()).abs() < 0.5, "{b:?}");
        let g = ui.find(ph(Ui::ChatCircle).as_str()).unwrap().bounds();
        let t = ui.find("3 · 1 outdated").unwrap().bounds();
        assert!(g.x + g.width <= t.x, "glyph, then count");
        assert!((t.height - l.meta() * 1.3).abs() < 1.0, "meta text: {t:?}");
        ui.click("3 · 1 outdated").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [5]);
        let mut off = simulator(tool_count(
            l,
            Ui::ChatCircle,
            "0".into(),
            "t".into(),
            None::<u8>,
        ));
        off.click("0").unwrap();
        assert_eq!(off.into_messages().count(), 0);
    }

    #[test]
    fn a_refused_primary_is_drawn_disabled_and_still_presses() {
        use button::Status::{Active, Disabled};
        let l = Look::DEFAULT;
        let mut ui = simulator(primary_refused(l, "Sync", 9_u8));
        ui.click("Sync").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [9]);
        let off = text_style(l, Kind::Primary, Disabled);
        assert_ne!(off, text_style(l, Kind::Primary, Active));
    }

    #[test]
    fn the_primary_icon_button_is_an_accent_control_square_that_sends_or_rests_disabled() {
        use button::Status::{Active, Disabled, Hovered};
        let l = Look::DEFAULT;
        let el: Element<'_, u8> =
            container(primary_icon(l, Ui::PaperPlaneRight, "Send".into(), Some(4)))
                .id("b")
                .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
        assert!((b.width - l.ctrl()).abs() < 0.5 && (b.height - l.ctrl()).abs() < 0.5);
        let g = ui.find(ph(Ui::PaperPlaneRight).as_str()).unwrap().bounds();
        assert!((g.height - l.icon()).abs() < 0.5, "a 16 px glyph: {g:?}");
        assert!(ui.find("Send").is_err(), "the tip shows on hover only");
        ui.click(ph(Ui::PaperPlaneRight).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [4]);
        let mut off = simulator(primary_icon(
            l,
            Ui::PaperPlaneRight,
            "Send".into(),
            None::<u8>,
        ));
        off.click(ph(Ui::PaperPlaneRight).as_str()).unwrap();
        assert_eq!(off.into_messages().count(), 0);
        for l in [l, Look { black: true, ..l }] {
            for status in [Active, Hovered] {
                let s = primary_icon_style(l, status);
                assert_eq!(
                    s.background,
                    Some(color(theme::ACCENT).into()),
                    "{status:?}"
                );
                assert_eq!(s.text_color, color(l.accent_text()));
                assert_eq!(s.border.radius, l.radius_row().into());
            }
            let s = primary_icon_style(l, Disabled);
            assert_eq!(
                s.background,
                Some(color(theme::ACCENT).scale_alpha(0.4).into())
            );
        }
    }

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
    fn a_glyph_button_is_the_glyph_alone_and_sends_its_message() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(glyph_button(l, Ui::CaretRight, 6)).id("g").into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("g")).unwrap().bounds();
        assert!(
            (b.height - l.icon()).abs() < 0.5,
            "no square around it: {b:?}"
        );
        ui.click(ph(Ui::CaretRight).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [6]);
    }

    #[test]
    fn the_icon_button_grows_with_the_fonts() {
        let big = Look {
            ui: 20.0,
            ..Look::DEFAULT
        };
        let el: Element<'_, u8> = container(icon_button(big, Ui::Bell, true, 1))
            .id("b")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
        assert!((b.width - big.ctrl()).abs() < 0.5, "{b:?}");
        assert!((b.height - big.ctrl()).abs() < 0.5, "{b:?}");
    }

    #[test]
    fn a_tool_button_is_a_control_square_that_a_refusal_disables() {
        let l = Look::DEFAULT;
        for (press, sent) in [(Some(3_u8), vec![3_u8]), (None, vec![])] {
            let el: Element<'_, u8> = container(tool_button(l, Ui::Gear, "Fetch".into(), press))
                .id("t")
                .into();
            let mut ui = simulator(el);
            let b = ui.find(iced::widget::Id::new("t")).unwrap().bounds();
            assert!((b.width - l.ctrl()).abs() < 0.5 && (b.height - l.ctrl()).abs() < 0.5);
            assert!(ui.find("Fetch").is_err(), "the tip shows on hover only");
            ui.click(ph(Ui::Gear).as_str()).unwrap();
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), sent, "{press:?}");
        }
        let off = style(l, false, button::Status::Disabled);
        assert_eq!(
            off.text_color,
            color(theme::TEXT_MUTED).scale_alpha(DISABLED)
        );
        assert!(
            off.background.is_none(),
            "a disabled button is never raised"
        );
    }

    #[test]
    fn a_small_toggle_is_a_chip_square_with_a_tip_and_bright_while_active() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(small_toggle(l, Ui::Eye, "Show".into(), true, 7))
            .id("t")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("t")).unwrap().bounds();
        assert!((b.width - l.chip()).abs() < 0.5 && (b.height - l.chip()).abs() < 0.5);
        assert!(ui.find("Show").is_err(), "the tip shows on hover only");
        ui.click(ph(Ui::Eye).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7]);
    }

    #[test]
    fn a_tool_toggle_is_a_control_square_bright_while_active() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(tool_toggle(
            l,
            Ui::TextColumns,
            "Side by side".into(),
            true,
            5,
        ))
        .id("t")
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("t")).unwrap().bounds();
        assert!((b.width - l.ctrl()).abs() < 0.5 && (b.height - l.ctrl()).abs() < 0.5);
        assert!(
            ui.find("Side by side").is_err(),
            "the tip shows on hover only"
        );
        ui.click(ph(Ui::TextColumns).as_str()).unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [5]);
        assert_eq!(
            style(l, true, button::Status::Active).text_color,
            color(theme::TEXT)
        );
        assert_eq!(
            style(l, false, button::Status::Active).text_color,
            color(theme::TEXT_MUTED)
        );
    }

    #[test]
    fn a_small_tool_is_a_chip_square_that_presses_unless_disabled() {
        let l = Look::DEFAULT;
        for (press, sent) in [(Some(2_u8), vec![2_u8]), (None, vec![])] {
            let el: Element<'_, u8> =
                container(small_tool(l, Ui::ArrowSquareOut, "Open File".into(), press))
                    .id("s")
                    .into();
            let mut ui = simulator(el);
            let b = ui.find(iced::widget::Id::new("s")).unwrap().bounds();
            assert!((b.width - l.chip()).abs() < 0.5 && (b.height - l.chip()).abs() < 0.5);
            let g = ui.find(ph(Ui::ArrowSquareOut).as_str()).unwrap().bounds();
            assert!((g.height - l.icon_sm()).abs() < 0.5, "{g:?}");
            assert!(ui.find("Open File").is_err(), "the tip shows on hover only");
            ui.click(ph(Ui::ArrowSquareOut).as_str()).unwrap();
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), sent);
        }
    }

    #[test]
    fn a_tip_box_is_meta_text_on_the_card() {
        let l = Look::DEFAULT;
        let mut ui = simulator(tip_box::<u8>(l, "Pull: nothing to pull".into()));
        let t = ui.find("Pull: nothing to pull").unwrap().bounds();
        assert!(t.height < l.ui * 1.4, "meta size: {t:?}");
    }

    #[test]
    fn mini_text_buttons_are_mini_high_with_six_pixels_beside_a_meta_label() {
        let l = Look::DEFAULT;
        for kind in [Kind::Primary, Kind::Secondary, Kind::Ghost] {
            let el: Element<'_, u8> = container(mini(l, kind, "Continue here", Some(7)))
                .id("m")
                .into();
            let mut ui = simulator(el);
            let b = ui.find(iced::widget::Id::new("m")).unwrap().bounds();
            let t = ui.find("Continue here").unwrap().bounds();
            assert!((b.height - l.mini()).abs() < 0.5, "{kind:?}: {b:?}");
            assert!(
                (t.x - b.x - MINI_PAD).abs() < 0.5,
                "{kind:?}: {t:?} in {b:?}"
            );
            let full = container(text_button(l, kind, "Continue here", Some(7)));
            let mut big = simulator(full);
            let wide = big.find("Continue here").unwrap().bounds();
            assert!(t.width < wide.width, "{kind:?}: a meta label");
            ui.click("Continue here").unwrap();
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7], "{kind:?}");
            let mut off = simulator(mini(l, kind, "Continue here", None::<u8>));
            off.click("Continue here").unwrap();
            assert_eq!(off.into_messages().count(), 0, "{kind:?}: disabled");
        }
    }

    #[test]
    fn text_buttons_are_a_control_high_with_twelve_pixels_beside_the_label() {
        let l = Look::DEFAULT;
        for kind in [Kind::Primary, Kind::Secondary, Kind::Ghost] {
            let el: Element<'_, u8> = container(text_button(l, kind, "Commit", Some(4)))
                .id("b")
                .into();
            let mut ui = simulator(el);
            let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
            let t = ui.find("Commit").unwrap().bounds();
            assert!((b.height - l.ctrl()).abs() < 0.5, "{kind:?}: {b:?}");
            assert!(
                (t.x - b.x - TEXT_PAD).abs() < 0.5,
                "{kind:?}: {t:?} in {b:?}"
            );
            let mid = |r: iced::Rectangle| r.y + r.height / 2.0;
            assert!((mid(t) - mid(b)).abs() < 1.0, "{kind:?}: centred");
            ui.click("Commit").unwrap();
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), [4], "{kind:?}");
            let mut off = simulator(text_button(l, kind, "Commit", None::<u8>));
            off.click("Commit").unwrap();
            assert_eq!(off.into_messages().count(), 0, "{kind:?}: disabled");
        }
        for (f, kind) in [
            (
                primary::<u8> as fn(Look, &'static str, Option<u8>) -> Element<'static, u8>,
                "primary",
            ),
            (secondary::<u8>, "secondary"),
            (ghost::<u8>, "ghost"),
        ] {
            let mut ui = simulator(f(l, "Go", Some(1)));
            ui.click("Go").unwrap();
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), [1], "{kind}");
        }
    }

    #[test]
    fn the_text_buttons_follow_doc_twelve_in_both_themes() {
        use button::Status::{Active, Disabled, Hovered};
        for black in [false, true] {
            let l = Look {
                black,
                ..Look::DEFAULT
            };
            let raised = Some(color(l.raised()).into());
            let p = text_style(l, Kind::Primary, Active);
            assert_eq!(p.background, Some(color(theme::ACCENT).into()));
            assert_eq!(p.text_color, color(l.accent_text()));
            assert!(p.border.width.abs() < f32::EPSILON);
            let s = text_style(l, Kind::Secondary, Active);
            assert_eq!(s.background, raised, "raised (I1)");
            assert_eq!(s.text_color, color(theme::TEXT));
            assert_eq!(s.border.color, color(l.border_strong()));
            assert!((s.border.width - 1.0).abs() < f32::EPSILON);
            assert_eq!(s.shadow, theme::raised_shadow(), "it lies over its block");
            assert_eq!(
                text_style(l, Kind::Secondary, Hovered).background,
                Some(color(l.selected()).into())
            );
            assert_eq!(
                text_style(l, Kind::Secondary, Disabled).shadow,
                iced::Shadow::default()
            );
            let g = text_style(l, Kind::Ghost, Active);
            assert_eq!(g.background, None);
            assert!(g.border.width.abs() < f32::EPSILON, "no outline");
            assert_eq!(text_style(l, Kind::Ghost, Hovered).background, raised);
            let off = text_style(l, Kind::Primary, Disabled);
            assert_eq!(off.text_color, color(l.accent_text()).scale_alpha(0.4));
            assert_eq!(
                off.background,
                Some(color(theme::ACCENT).scale_alpha(0.4).into())
            );
            for kind in [Kind::Primary, Kind::Secondary, Kind::Ghost] {
                assert_eq!(
                    text_style(l, kind, Active).border.radius,
                    l.radius_row().into()
                );
            }
        }
        assert_ne!(
            Look::DEFAULT.accent_text(),
            Look {
                black: true,
                ..Look::DEFAULT
            }
            .accent_text()
        );
    }

    #[test]
    fn a_secondary_at_is_a_control_high_outlined_button_reporting_where_it_was_pressed() {
        let l = Look::DEFAULT;
        let el: Element<'_, iced::Point> =
            container(secondary_at(l, "New workstream in repo…", |p| p))
                .id("b")
                .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("b")).unwrap().bounds();
        assert!((b.height - l.ctrl()).abs() < 0.5, "{b:?}");
        let t = ui.find("New workstream in repo…").unwrap().bounds();
        assert!((t.x - b.x - TEXT_PAD).abs() < 0.5, "12 px in: {t:?}");
        ui.click("New workstream in repo…").unwrap();
        let sent: Vec<_> = ui.into_messages().collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(b.contains(sent[0]), "{sent:?} in {b:?}");
    }

    #[test]
    fn a_refused_primary_is_drawn_faint_and_still_presses() {
        let l = Look::DEFAULT;
        let mut ui = simulator(primary_refused(l, "Sync", 3_u8));
        assert!(ui.snapshot(&l.iced_theme()).is_ok());
        ui.click("Sync").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn toolbar_buttons_and_a_held_button_draw_in_their_styles() {
        let l = Look::DEFAULT;
        let faces: Vec<Element<'_, u8>> = vec![
            tool_refused(l, Ui::Funnel, "why".into(), 1),
            tool_count(l, Ui::Funnel, "3".into(), "count".into(), Some(2)),
            small_toggle(l, Ui::Funnel, "toggle".into(), true, 3),
            hold(l, "Hold", true, 4, 5),
        ];
        for face in faces {
            assert!(simulator(face).snapshot(&l.iced_theme()).is_ok());
        }
        let mut ui = simulator(tool_count(
            l,
            Ui::Funnel,
            "3".into(),
            "c".into(),
            Some(2_u8),
        ));
        ui.click("3").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [2]);
    }
}
