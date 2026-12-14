use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, row, space};
use iced::{Background, Border, Element, Length};

use crate::icons::ui::{self, Ui};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;

pub(crate) const PAD: f32 = 12.0;
const GAP: f32 = theme::MAX_PAD;
const SELECTION: f32 = 0.2;

fn frame(l: Look, focused: bool) -> (Background, Border) {
    let outline = if focused {
        theme::ACCENT
    } else {
        l.border_strong()
    };
    (
        color(l.bg()).into(),
        Border {
            color: color(outline),
            width: 1.0,
            radius: l.radius_row().into(),
        },
    )
}

fn launcher_style(l: Look) -> button::Style {
    let (background, border) = frame(l, false);
    button::Style {
        background: Some(background),
        text_color: color(l.ink_faint()),
        border,
        ..button::Style::default()
    }
}

pub(crate) fn launcher<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    label: &str,
    hint: &str,
    width: f32,
    press: M,
) -> Element<'a, M> {
    let room = (width - 2.0 * PAD - l.icon() - GAP).max(0.0);
    let measure = |t: &str| ui_width(t, l.ui);
    let hint = if measure(label) + GAP + measure(hint) <= room {
        hint
    } else {
        ""
    };
    let cut = [elide_to(label, room, &measure), hint.to_owned()];
    let faint = color(l.ink_faint());
    let mut line = row![
        ui::bare(icon, l.icon()).color(faint),
        l.text(cut[0].clone()).color(faint).wrapping(Wrapping::None),
        space().width(Length::Fill),
    ]
    .spacing(GAP)
    .height(Length::Fill)
    .align_y(Vertical::Center);
    if !cut[1].is_empty() {
        line = line.push(
            l.text(cut[1].clone())
                .size(l.meta())
                .color(faint)
                .wrapping(Wrapping::None),
        );
    }
    button(line)
        .width(width)
        .height(l.ctrl())
        .padding([0.0, PAD])
        .on_press(press)
        .style(move |_, _| launcher_style(l))
        .into()
}

fn input_style(
    l: Look,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    let focused = matches!(status, iced::widget::text_input::Status::Focused { .. });
    let (background, border) = frame(l, focused);
    iced::widget::text_input::Style {
        background,
        border,
        icon: color(l.ink_faint()),
        placeholder: color(l.ink_faint()),
        value: color(l.ink()),
        selection: theme::alpha(theme::ACCENT, SELECTION),
    }
}

pub(crate) fn input<'a, M: Clone + 'a>(
    l: Look,
    id: &'static str,
    icon: Option<Ui>,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + 'a,
) -> Element<'a, M> {
    input_submit(l, id, icon, placeholder, value, on_input, None)
}

pub(crate) fn input_submit<'a, M: Clone + 'a>(
    l: Look,
    id: &'static str,
    icon: Option<Ui>,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + 'a,
    on_submit: Option<M>,
) -> Element<'a, M> {
    let mut field = field(l, placeholder, value, on_input).id(id);
    if let Some(submit) = on_submit {
        field = field.on_submit(submit);
    }
    dress(l, field, icon)
}

pub(crate) fn input_mono<'a, M: Clone + 'a>(
    l: Look,
    id: &'static str,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + 'a,
    on_submit: Option<M>,
) -> Element<'a, M> {
    let mut field = field(l, placeholder, value, on_input)
        .id(id)
        .font(theme::mono_font())
        .size(l.meta());
    if let Some(submit) = on_submit {
        field = field.on_submit(submit);
    }
    dress(l, field, None)
}

pub(crate) fn input_maybe<'a, M: Clone + 'a>(
    l: Look,
    id: &'static str,
    icon: Option<Ui>,
    placeholder: &str,
    value: &str,
    on_input: Option<impl Fn(String) -> M + 'a>,
) -> Element<'a, M> {
    let field = plain(l, placeholder, value).id(id).on_input_maybe(on_input);
    dress(l, field, icon)
}

fn dress<'a, M: Clone + 'a>(
    l: Look,
    mut field: iced::widget::TextInput<'a, M>,
    icon: Option<Ui>,
) -> Element<'a, M> {
    use iced::widget::text_input;
    if let Some(icon) = icon {
        field = field.icon(text_input::Icon {
            font: iced::Font::with_name("Phosphor"),
            code_point: icon.glyph(),
            size: Some(l.icon().into()),
            spacing: GAP,
            side: text_input::Side::Left,
        });
    }
    iced::widget::container(field)
        .height(l.ctrl())
        .center_y(l.ctrl())
        .into()
}

pub(crate) fn field<'a, M: Clone + 'a>(
    l: Look,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + 'a,
) -> iced::widget::TextInput<'a, M> {
    plain(l, placeholder, value).on_input(on_input)
}

fn plain<'a, M: Clone + 'a>(
    l: Look,
    placeholder: &str,
    value: &str,
) -> iced::widget::TextInput<'a, M> {
    let v = ((l.ctrl() - l.ui * 1.3) / 2.0).max(0.0);
    iced::widget::text_input(placeholder, value)
        .size(l.ui)
        .font(theme::ui_font())
        .padding(iced::Padding::from([v, PAD]))
        .style(move |_, status| input_style(l, status))
}

pub(crate) fn check<'a, M: 'a>(l: Look, on: bool) -> iced::widget::Checkbox<'a, M> {
    iced::widget::checkbox(on)
        .text_size(l.ui)
        .font(theme::ui_font())
        .style(move |_, status| check_style(l, status))
}

fn check_style(l: Look, status: iced::widget::checkbox::Status) -> iced::widget::checkbox::Style {
    use iced::widget::checkbox::Status;
    let checked = match status {
        Status::Active { is_checked }
        | Status::Hovered { is_checked }
        | Status::Disabled { is_checked } => is_checked,
    };
    let (background, mut border) = frame(l, false);
    if checked {
        border.color = color(theme::ACCENT);
    }
    iced::widget::checkbox::Style {
        background: if checked {
            color(theme::ACCENT).into()
        } else {
            background
        },
        icon_color: color(l.accent_text()),
        border,
        text_color: Some(color(l.ink())),
    }
}

fn area_style(l: Look) -> iced::widget::text_editor::Style {
    iced::widget::text_editor::Style {
        background: Background::Color(iced::Color::TRANSPARENT),
        border: Border::default(),
        placeholder: color(l.ink_faint()),
        value: color(l.ink()),
        selection: theme::alpha(theme::ACCENT, SELECTION),
    }
}

pub(crate) fn boxed_style(
    l: Look,
    status: iced::widget::text_editor::Status,
) -> iced::widget::text_editor::Style {
    let focused = matches!(status, iced::widget::text_editor::Status::Focused { .. });
    let (background, border) = frame(l, focused);
    iced::widget::text_editor::Style {
        background,
        border,
        ..area_style(l)
    }
}

pub(crate) fn area<'a, M: Clone + 'a>(
    l: Look,
    content: &'a iced::widget::text_editor::Content,
    placeholder: &'a str,
    rows: f32,
) -> iced::widget::TextEditor<'a, iced::advanced::text::highlighter::PlainText, M> {
    iced::widget::text_editor(content)
        .placeholder(placeholder)
        .size(l.ui)
        .font(theme::ui_font())
        .height(l.row_h() * rows)
        .padding(iced::Padding::from([0.0, 0.0]))
        .wrapping(Wrapping::WordOrGlyph)
        .style(move |_, _| area_style(l))
}

fn select_style(
    l: Look,
    status: iced::widget::pick_list::Status,
) -> iced::widget::pick_list::Style {
    let open = matches!(status, iced::widget::pick_list::Status::Opened { .. });
    let (background, border) = frame(l, open);
    iced::widget::pick_list::Style {
        text_color: color(l.ink()),
        placeholder_color: color(l.ink_faint()),
        handle_color: color(l.ink_muted()),
        background,
        border,
    }
}

fn menu_style(l: Look) -> iced::widget::overlay::menu::Style {
    iced::widget::overlay::menu::Style {
        background: color(l.raised()).into(),
        border: Border {
            color: color(l.border_strong()),
            width: 1.0,
            radius: l.radius_popover().into(),
        },
        text_color: color(l.ink()),
        selected_text_color: color(l.ink_strong()),
        selected_background: color(l.selected()).into(),
        shadow: iced::Shadow::default(),
    }
}

pub(crate) fn select<'a, T, L, V, M>(
    l: Look,
    options: L,
    selected: Option<V>,
    placeholder: &str,
    on_select: impl Fn(T) -> M + 'a,
) -> iced::widget::PickList<'a, T, L, V, M>
where
    T: ToString + PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
    M: Clone + 'a,
{
    let v = ((l.ctrl() - l.ui * 1.3) / 2.0).max(0.0);
    iced::widget::pick_list(options, selected, on_select)
        .placeholder(placeholder)
        .text_size(l.ui)
        .font(theme::ui_font())
        .padding(iced::Padding::from([v, PAD]))
        .style(move |_, status| select_style(l, status))
        .menu_style(move |_| menu_style(l))
}

pub(crate) fn slider<'a, M: Clone + 'a>(
    l: Look,
    range: std::ops::RangeInclusive<u16>,
    value: u16,
    step: u16,
    (on_change, on_release): (impl Fn(u16) -> M + 'a, M),
) -> Element<'a, M> {
    let rail = l.border();
    let knob = l.ui.round() / 2.0;
    iced::widget::slider(range, value, on_change)
        .step(step)
        .on_release(on_release)
        .style(move |_, _| iced::widget::slider::Style {
            rail: iced::widget::slider::Rail {
                backgrounds: (
                    crate::theme::color(crate::theme::ACCENT).into(),
                    crate::theme::color(rail).into(),
                ),
                width: 4.0,
                border: iced::Border {
                    radius: l.radius_row().into(),
                    ..iced::Border::default()
                },
            },
            handle: iced::widget::slider::Handle {
                shape: iced::widget::slider::HandleShape::Circle { radius: knob },
                background: crate::theme::color(l.ink_strong()).into(),
                border_width: 0.0,
                border_color: iced::Color::TRANSPARENT,
            },
        })
        .into()
}

#[cfg(test)]
mod tests {
    use iced::widget::container;

    use super::*;
    use crate::testing::{ph, simulator};

    #[test]
    fn a_boxed_editor_is_framed_and_its_outline_turns_accent_on_focus() {
        use iced::widget::text_editor::Status;
        let l = Look::DEFAULT;
        let rest = boxed_style(l, Status::Active);
        let on = boxed_style(l, Status::Focused { is_hovered: false });
        assert!((rest.border.width - 1.0).abs() < f32::EPSILON);
        assert_eq!(on.border.color, color(theme::ACCENT));
        assert_ne!(rest.border.color, on.border.color);
        assert_eq!(rest.placeholder, color(l.ink_faint()));
    }

    #[test]
    fn a_launcher_is_an_input_at_rest_and_sends_its_message() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(launcher(
            l,
            Ui::MagnifyingGlass,
            "Search",
            "Ctrl+K",
            180.0,
            4,
        ))
        .id("box")
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("box")).unwrap().bounds();
        assert!(
            (b.height - l.ctrl()).abs() < 0.5 && (b.width - 180.0).abs() < 0.5,
            "{b:?}"
        );
        let icon = ui.find(ph(Ui::MagnifyingGlass).as_str()).unwrap().bounds();
        let label = ui.find("Search").unwrap().bounds();
        let key = ui.find("Ctrl+K").unwrap().bounds();
        assert!((icon.height - 16.0).abs() < 0.5, "a 16 px icon: {icon:?}");
        assert!((icon.x - b.x - PAD).abs() < 0.5, "12 px padding: {icon:?}");
        assert!(icon.x + icon.width <= label.x && label.x + label.width <= key.x);
        assert!(
            key.x + key.width <= b.x + b.width - PAD + 0.5,
            "the key at the right"
        );
        let mid = b.y + b.height / 2.0;
        for r in [icon, label, key] {
            assert!((r.y + r.height / 2.0 - mid).abs() < 1.0, "centred: {r:?}");
        }
        ui.click("Search").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [4]);
    }

    #[test]
    fn a_narrow_launcher_cuts_its_hint_first() {
        let mut ui = simulator(launcher(
            Look::DEFAULT,
            Ui::MagnifyingGlass,
            "Search",
            "Ctrl+K",
            112.0,
            0_u8,
        ));
        assert!(ui.find("Search").is_ok(), "the label stays whole");
        assert!(ui.find("Ctrl+K").is_err(), "the key goes first");
        let mut tiny = simulator(launcher(
            Look::DEFAULT,
            Ui::MagnifyingGlass,
            "Search",
            "Ctrl+K",
            60.0,
            0_u8,
        ));
        assert!(tiny.find("Search").is_err() && tiny.find("Ctrl+K").is_err());
    }

    #[test]
    fn the_box_is_bg_with_a_strong_outline_and_the_focus_is_the_accent() {
        use iced::widget::text_input::Status;
        for l in [
            Look::DEFAULT,
            Look {
                theme: mono_core::settings::Theme::Black,
                ..Look::DEFAULT
            },
        ] {
            let s = launcher_style(l);
            assert_eq!(s.background, Some(color(l.bg()).into()));
            assert_eq!(s.border.color, color(l.border_strong()));
            assert!((s.border.width - 1.0).abs() < f32::EPSILON);
            assert_eq!(s.border.radius, l.radius_row().into());
            assert_eq!(s.text_color, color(l.ink_faint()));
            let rest = input_style(l, Status::Active);
            assert_eq!(rest.border.color, color(l.border_strong()));
            assert_eq!(rest.background, color(l.bg()).into());
            assert_eq!(rest.placeholder, color(l.ink_faint()));
            assert_eq!(rest.value, color(l.ink()));
            let focus = input_style(l, Status::Focused { is_hovered: false });
            assert_eq!(focus.border.color, color(theme::ACCENT));
            assert!((focus.border.width - 1.0).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn an_input_is_control_high_and_sends_what_is_typed() {
        let l = Look::DEFAULT;
        let el: Element<'_, String> = container(input(
            l,
            "in-box",
            Some(Ui::MagnifyingGlass),
            "Filter",
            "",
            |t| t,
        ))
        .id("in")
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("in")).unwrap().bounds();
        assert!((b.height - l.ctrl()).abs() < 0.5, "{b:?}");
        ui.click("Filter").unwrap();
        let _ = ui.typewrite("ab");
        assert!(
            ui.find(iced::widget::Id::new("in-box")).is_ok(),
            "the id reaches the field"
        );
        let typed: Vec<String> = ui.into_messages().collect();
        assert_eq!(typed, ["a", "ab"]);
    }

    #[test]
    fn a_mono_input_is_control_high_shows_its_value_and_submits() {
        let l = Look::DEFAULT;
        let value = "http://127.0.0.1:11434";
        let el: Element<'_, String> = container(input_mono(
            l,
            "mono-box",
            "host",
            value,
            |t| t,
            Some("enter".to_owned()),
        ))
        .id("mono")
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("mono")).unwrap().bounds();
        assert!((b.height - l.ctrl()).abs() < 0.5, "{b:?}");
        assert!(ui.find(value).is_ok(), "the value is drawn");
        ui.click(value).unwrap();
        let _ = ui.tap_key(iced::keyboard::key::Named::Enter);
        let sent: Vec<String> = ui.into_messages().collect();
        assert_eq!(sent, ["enter"]);
    }

    #[test]
    fn an_input_with_a_submit_sends_it_on_enter() {
        let l = Look::DEFAULT;
        let el: Element<'_, String> = input_submit(
            l,
            "in-box",
            None,
            "Find",
            "x",
            |t| t,
            Some("enter".to_owned()),
        );
        let mut ui = simulator(el);
        ui.click("x").unwrap();
        let _ = ui.tap_key(iced::keyboard::key::Named::Enter);
        let sent: Vec<String> = ui.into_messages().collect();
        assert_eq!(sent, ["enter"]);
    }

    #[test]
    fn an_input_without_its_edit_is_drawn_and_takes_nothing() {
        let l = Look::DEFAULT;
        for (on, want) in [(true, vec!["a".to_owned()]), (false, Vec::new())] {
            let edit = on.then_some(|t: String| t);
            let el: Element<'_, String> = container(input_maybe(
                l,
                "q",
                Some(Ui::MagnifyingGlass),
                "Query",
                "",
                edit,
            ))
            .id("in")
            .into();
            let mut ui = simulator(el);
            let b = ui.find(iced::widget::Id::new("in")).unwrap().bounds();
            assert!((b.height - l.ctrl()).abs() < 0.5, "{b:?}");
            ui.click("Query").unwrap();
            let _ = ui.typewrite("a");
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), want, "{on}");
        }
    }

    #[test]
    fn a_field_is_a_control_high_input_that_sends_what_is_typed() {
        let l = Look::DEFAULT;
        let el: Element<'_, String> = container(field(l, "Path", "", |t| t)).id("f").into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("f")).unwrap().bounds();
        assert!((b.height - l.ctrl()).abs() < 1.0, "{b:?}");
        ui.click("Path").unwrap();
        let _ = ui.typewrite("a");
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn a_check_box_is_an_input_at_rest_and_accent_when_checked() {
        use iced::widget::checkbox::Status;
        let l = Look::DEFAULT;
        let off = check_style(l, Status::Active { is_checked: false });
        assert_eq!(off.background, color(l.bg()).into());
        assert_eq!(off.border.color, color(l.border_strong()));
        assert_eq!(off.border.radius, l.radius_row().into());
        let on = check_style(l, Status::Hovered { is_checked: true });
        assert_eq!(on.background, color(theme::ACCENT).into());
        assert_eq!(on.icon_color, color(l.accent_text()));
        assert_eq!(on.text_color, Some(color(l.ink())));
        let still = check_style(l, Status::Disabled { is_checked: true });
        assert_eq!(still.background, color(theme::ACCENT).into());
    }

    #[test]
    fn an_input_area_is_its_rows_high_shows_its_placeholder_and_reports_edits() {
        let l = Look::DEFAULT;
        let content = iced::widget::text_editor::Content::new();
        let el: Element<'_, iced::widget::text_editor::Action> =
            container(area(l, &content, "Ask", 3.0).on_action(|a| a))
                .id("area")
                .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("area")).unwrap().bounds();
        assert!((b.height - l.row_h() * 3.0).abs() < 0.5, "{b:?}");
        ui.point_at(b.center());
        ui.simulate(iced_test::simulator::click());
        let _ = ui.typewrite("q");
        assert!(ui.into_messages().count() > 0, "edits are reported");
    }

    #[test]
    fn the_input_area_has_no_box_and_reads_as_text_in_both_themes() {
        {
            let s = area_style(Look::DEFAULT);
            assert_eq!(s.background, Background::Color(iced::Color::TRANSPARENT));
            assert!(s.border.width.abs() < f32::EPSILON, "no outline");
            assert_eq!(s.placeholder, color(Look::DEFAULT.ink_faint()));
            assert_eq!(s.value, color(Look::DEFAULT.ink()));
            assert!((s.selection.a - 0.2).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn a_select_is_a_control_high_input_whose_menu_opens_and_picks() {
        use iced::widget::pick_list::Status;
        let l = Look::DEFAULT;
        let names = ["Todo".to_owned(), "Done".to_owned()];
        let el: Element<'_, String> =
            container(select(l, &names[..], None::<String>, "status", |s| s))
                .id("s")
                .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("s")).unwrap().bounds();
        assert!((b.height - l.ctrl()).abs() < 1.0, "{b:?}");
        for at in [
            b.center(),
            iced::Point::new(b.center_x(), b.y + b.height + l.ui),
        ] {
            ui.point_at(at);
            ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved {
                position: at,
            })]);
            ui.simulate(iced_test::simulator::click());
        }
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), ["Todo".to_owned()]);
        for l in [
            l,
            Look {
                theme: mono_core::settings::Theme::Black,
                ..l
            },
        ] {
            let rest = select_style(l, Status::Active);
            assert_eq!(rest.border.color, color(l.border_strong()));
            assert_eq!(rest.background, color(l.bg()).into());
            assert_eq!(rest.placeholder_color, color(l.ink_faint()));
            let open = select_style(l, Status::Opened { is_hovered: false });
            assert_eq!(open.border.color, color(theme::ACCENT));
            let m = menu_style(l);
            assert_eq!(m.background, color(l.raised()).into());
            assert_eq!(m.selected_background, color(l.selected()).into());
            assert_eq!(m.selected_text_color, color(l.ink_strong()));
            assert_eq!(m.border.radius, l.radius_popover().into());
        }
    }

    #[test]
    fn a_select_opens_its_menu_and_a_pick_sends_the_option() {
        use iced::mouse::{Button, Event};
        let l = Look::DEFAULT;
        let options = vec!["alpha".to_owned(), "beta".to_owned()];
        let pick = select(l, options, None::<String>, "pick one", |s| s);
        let el: Element<'_, String> = container(pick).id("box").width(200).into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("box")).unwrap().bounds();
        let on = iced::Point::new(b.x + 20.0, b.y + b.height / 2.0);
        ui.point_at(on);
        let _ = ui.simulate([
            iced::Event::Mouse(Event::CursorMoved { position: on }),
            iced::Event::Mouse(Event::ButtonPressed(Button::Left)),
            iced::Event::Mouse(Event::ButtonReleased(Button::Left)),
        ]);
        assert!(
            ui.snapshot(&l.iced_theme()).is_ok(),
            "the open menu is drawn"
        );
        let second = iced::Point::new(b.x + 20.0, b.y + b.height + l.ctrl() * 1.5);
        ui.point_at(second);
        let _ = ui.simulate([
            iced::Event::Mouse(Event::CursorMoved { position: second }),
            iced::Event::Mouse(Event::ButtonPressed(Button::Left)),
            iced::Event::Mouse(Event::ButtonReleased(Button::Left)),
        ]);
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), ["beta".to_owned()]);
    }
}
