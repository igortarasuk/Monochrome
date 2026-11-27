use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, space};
use iced::{Border, Color, Element, Length};

use crate::icons::ui::{self, Ui};
use crate::theme::{self, Look, color};
use crate::widgets::menu;

pub(crate) const PAD: f32 = 8.0;
pub(crate) const GAP: f32 = 8.0;
const DISABLED: f32 = theme::DISABLED;

pub(crate) const BAR: f32 = 2.0;
pub(crate) const BAR_PAD: f32 = PAD - BAR;
pub(crate) const SCROLLBAR: f32 = 14.0;
const LINE_GAP: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowState {
    Rest,
    Hover,
    Selected,
    Focused,
}

impl RowState {
    pub(crate) fn of(selected: bool, focused: bool, hovered: bool) -> Self {
        match (selected, focused, hovered) {
            (true, true, _) => RowState::Focused,
            (true, false, _) => RowState::Selected,
            (false, _, true) => RowState::Hover,
            (false, _, false) => RowState::Rest,
        }
    }

    pub(crate) fn selected(self) -> bool {
        matches!(self, RowState::Selected | RowState::Focused)
    }
}

pub(crate) fn list_fill(l: Look, state: RowState) -> (Option<u32>, Option<u32>) {
    match state {
        RowState::Rest => (None, None),
        RowState::Hover => (Some(l.raised()), None),
        RowState::Selected => (Some(l.selected()), None),
        RowState::Focused => (Some(l.selected()), Some(theme::ACCENT)),
    }
}

pub(crate) fn list_row<'a, M: 'a>(
    l: Look,
    content: impl Into<Element<'a, M>>,
    state: RowState,
) -> Element<'a, M> {
    let (fill, bar) = list_fill(l, state);
    let h = l.row_h();
    let bar = container(space().width(BAR).height(h)).style(move |_| container::Style {
        background: bar.map(|c| color(c).into()),
        ..container::Style::default()
    });
    container(
        row![
            bar,
            container(content)
                .padding(iced::Padding::from([0.0, BAR_PAD]).right(PAD))
                .width(Length::Fill)
                .center_y(h)
        ]
        .height(h),
    )
    .width(Length::Fill)
    .height(h)
    .clip(true)
    .style(move |_| container::Style {
        background: fill.map(|c| color(c).into()),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

pub(crate) fn list_button<'a, M: Clone + 'a>(
    l: Look,
    content: impl Into<Element<'a, M>>,
    state: RowState,
    press: Option<M>,
) -> Element<'a, M> {
    let h = l.row_h();
    let bar = list_fill(l, state).1;
    let bar = container(space().width(BAR).height(h)).style(move |_| container::Style {
        background: bar.map(|c| color(c).into()),
        ..container::Style::default()
    });
    let face = row![
        bar,
        container(content)
            .padding(iced::Padding::from([0.0, BAR_PAD]).right(PAD))
            .width(Length::Fill)
            .center_y(h)
    ]
    .height(h);
    button(face)
        .padding(0)
        .width(Length::Fill)
        .height(h)
        .clip(true)
        .on_press_maybe(press)
        .style(move |_, status| two_line_style(l, state, status))
        .into()
}

pub(crate) fn meta_line(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" • ")
}

pub(crate) fn two_line_room(l: Look, width: f32) -> f32 {
    (text_room(width) - l.icon() - GAP).max(0.0)
}

pub(crate) fn text_room(width: f32) -> f32 {
    (width - BAR - BAR_PAD - PAD).max(0.0)
}

pub(crate) fn fit_meta(l: Look, parts: &[&str], room: f32) -> String {
    let measure = |t: &str| crate::views::repo::chrome::ui_width(t, l.meta());
    let mut keep = parts.len();
    loop {
        let line = meta_line(&parts[..keep]);
        if keep <= 1 || measure(&line) <= room {
            return crate::layout::elide_to(&line, room, &measure);
        }
        keep -= 1;
    }
}

fn two_line_style(l: Look, state: RowState, status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let state = if state == RowState::Rest && hot {
        RowState::Hover
    } else {
        state
    };
    button::Style {
        background: list_fill(l, state).0.map(|f| color(f).into()),
        text_color: color(theme::TEXT),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

fn two_line_face<'a, M: 'a>(
    l: Look,
    lead: Option<Element<'a, M>>,
    first: Element<'a, M>,
    meta: String,
    trailing: Option<Element<'a, M>>,
    state: RowState,
) -> Element<'a, M> {
    let h = l.row2();
    let icon = l.icon();
    let indent = lead.is_some();
    let mut one = row![].spacing(GAP).align_y(Vertical::Center);
    if let Some(lead) = lead {
        one = one.push(container(lead).center_x(icon));
    }
    let mut lines = column![one.push(first)].spacing(LINE_GAP);
    if !meta.is_empty() {
        let mut two = row![].spacing(GAP);
        if indent {
            two = two.push(space().width(icon));
        }
        lines = lines.push(
            two.push(
                l.text(meta)
                    .size(l.meta())
                    .color(color(theme::TEXT_MUTED))
                    .wrapping(Wrapping::None),
            ),
        );
    }
    let lines = container(lines).width(Length::Fill).clip(true);
    let mut body = row![lines].spacing(GAP).align_y(Vertical::Center);
    if let Some(t) = trailing {
        body = body.push(t);
    }
    barred(l, body.into(), state, h)
}

fn barred<'a, M: 'a>(l: Look, body: Element<'a, M>, state: RowState, h: f32) -> Element<'a, M> {
    let bar = list_fill(l, state).1;
    let bar = container(space().width(BAR).height(h)).style(move |_| container::Style {
        background: bar.map(|c| color(c).into()),
        ..container::Style::default()
    });
    row![
        bar,
        container(body)
            .padding(iced::Padding::from([0.0, BAR_PAD]).right(PAD))
            .width(Length::Fill)
            .center_y(h)
    ]
    .height(h)
    .into()
}

const TEXT_LINE: f32 = 1.3;

pub(crate) fn row3(l: Look) -> f32 {
    let lines = crate::kit::avatar::side(l) + l.mini() + l.meta() * TEXT_LINE + 2.0 * LINE_GAP;
    (l.row2() + l.icon()).max(lines.ceil())
}

pub(crate) fn three_line_row<'a, M: Clone + 'a>(
    l: Look,
    lead: Element<'a, M>,
    top: Element<'a, M>,
    name: Element<'a, M>,
    foot: Element<'a, M>,
    state: RowState,
    press: Option<M>,
) -> Element<'a, M> {
    let one = row![lead, top].spacing(GAP).align_y(Vertical::Center);
    let lines = column![one, name, foot].spacing(LINE_GAP);
    let lines = container(lines).width(Length::Fill).clip(true);
    let face = barred(l, lines.into(), state, row3(l));
    row_button(l, face, state, press, row3(l))
}

pub(crate) fn two_line_row<'a, M: Clone + 'a>(
    l: Look,
    lead: Element<'a, M>,
    first: Element<'a, M>,
    meta: String,
    trailing: Option<Element<'a, M>>,
    state: RowState,
    press: Option<M>,
) -> Element<'a, M> {
    two_line_button(
        l,
        two_line_face(l, Some(lead), first, meta, trailing, state),
        state,
        press,
    )
}

pub(crate) fn two_line_text<'a, M: Clone + 'a>(
    l: Look,
    first: Element<'a, M>,
    meta: String,
    state: RowState,
    press: Option<M>,
) -> Element<'a, M> {
    let face = two_line_face(l, None, first, meta, None, state);
    two_line_button(l, face, state, press)
}

fn two_line_button<'a, M: Clone + 'a>(
    l: Look,
    face: Element<'a, M>,
    state: RowState,
    press: Option<M>,
) -> Element<'a, M> {
    row_button(l, face, state, press, l.row2())
}

fn row_button<'a, M: Clone + 'a>(
    l: Look,
    face: Element<'a, M>,
    state: RowState,
    press: Option<M>,
    h: f32,
) -> Element<'a, M> {
    button(face)
        .padding(0)
        .width(Length::Fill)
        .height(h)
        .clip(true)
        .on_press_maybe(press)
        .style(move |_, status| two_line_style(l, state, status))
        .into()
}

pub(crate) fn two_line_row_at<'a, M: Clone + 'a>(
    l: Look,
    lead: Element<'a, M>,
    first: Element<'a, M>,
    meta: String,
    state: RowState,
    open: impl Fn(iced::Point) -> M + 'a,
) -> Element<'a, M> {
    let face = button(two_line_face(l, Some(lead), first, meta, None, state))
        .padding(0)
        .width(Length::Fill)
        .height(l.row2())
        .clip(true)
        .on_press_with(move || open(menu::pointer().unwrap_or(iced::Point::ORIGIN)))
        .style(move |_, status| two_line_style(l, state, status));
    menu::Trigger::watch(face).into()
}

pub(crate) fn lit(l: Look) -> iced::Background {
    color(l.selected()).into()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tones {
    pub(crate) label: Color,
    pub(crate) icon: Color,
}

pub(crate) fn tones(selected: bool, enabled: bool) -> Tones {
    let (label, icon) = if selected {
        (theme::TEXT_STRONG, theme::TEXT)
    } else {
        (theme::TEXT, theme::TEXT_MUTED)
    };
    let alpha = if enabled { 1.0 } else { DISABLED };
    Tones {
        label: color(label).scale_alpha(alpha),
        icon: color(icon).scale_alpha(alpha),
    }
}

fn style(l: Look, selected: bool, status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let fill = if selected {
        Some(l.selected())
    } else if hot {
        Some(l.raised())
    } else {
        None
    };
    button::Style {
        background: fill.map(|f| color(f).into()),
        text_color: tones(selected, status != button::Status::Disabled).label,
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

pub(crate) fn nav_row<'a, M: Clone + 'a>(
    l: Look,
    lead: Element<'a, M>,
    label: Element<'a, M>,
    trailing: Option<Element<'a, M>>,
    selected: bool,
    press: Option<M>,
) -> Element<'a, M> {
    let mut line = row![lead, label]
        .spacing(GAP)
        .height(Length::Fill)
        .align_y(Vertical::Center);
    if let Some(t) = trailing {
        line = line.push(
            container(t)
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Right),
        );
    }
    button(line)
        .width(Length::Fill)
        .height(l.ctrl())
        .padding([0.0, PAD])
        .on_press_maybe(press)
        .style(move |_, status| style(l, selected, status))
        .into()
}

pub(crate) fn nav_item<'a, M: Clone + 'a>(
    l: Look,
    icon: Ui,
    label: &'a str,
    selected: bool,
    press: Option<M>,
) -> Element<'a, M> {
    let t = tones(selected, press.is_some());
    nav_row(
        l,
        ui::bare(icon, l.icon()).color(t.icon).into(),
        l.text(label).color(t.label).wrapping(Wrapping::None).into(),
        None,
        selected,
        press,
    )
}

pub(crate) fn guides<'a, M: 'a>(l: Look, depth: usize, strong: Option<usize>) -> Element<'a, M> {
    let h = l.row_h();
    row((0..depth).map(|level| {
        let tone = if strong == Some(level) {
            theme::TEXT_FAINT
        } else {
            l.border_strong()
        };
        container(
            container(space().width(crate::kit::line::HAIRLINE).height(h)).style(move |_| {
                container::Style {
                    background: Some(color(tone).into()),
                    ..container::Style::default()
                }
            }),
        )
        .center_x(crate::widgets::tree::INDENT)
        .height(h)
        .into()
    }))
    .into()
}

fn caret_style(status: button::Status) -> button::Style {
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        text_color: color(if hot { theme::TEXT } else { theme::TEXT_FAINT }),
        ..button::Style::default()
    }
}

pub(crate) fn caret<'a, M: Clone + 'a>(
    l: Look,
    has_children: bool,
    expanded: bool,
    press: Option<M>,
) -> Element<'a, M> {
    let size = l.meta();
    if !has_children {
        return space().width(size).into();
    }
    let glyph = if expanded {
        Ui::CaretDown
    } else {
        Ui::CaretRight
    };
    button(ui::bare(glyph, size))
        .padding(0)
        .on_press_maybe(press)
        .style(|_, status| caret_style(status))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{ph, simulator};

    fn two(l: Look, state: RowState, press: Option<u8>) -> Element<'static, u8> {
        let t = tones(state.selected(), true);
        container(two_line_row(
            l,
            ui::bare(Ui::Check, l.icon())
                .color(color(theme::ACCENT))
                .into(),
            l.text("main").color(t.label).into(),
            meta_line(&["4 days ago", "", "fix the quality page"]),
            Some(l.text("Drop").into()),
            state,
            press,
        ))
        .width(300)
        .id("two")
        .into()
    }

    #[test]
    fn a_two_line_row_is_row2_high_with_the_icon_on_line_one_and_the_meta_under() {
        let l = Look::DEFAULT;
        let mut ui = simulator(two(l, RowState::Rest, Some(3)));
        let b = ui.find(iced::widget::Id::new("two")).unwrap().bounds();
        assert!((b.height - l.row2()).abs() < 0.5, "{b:?}");
        let icon = ui.find(ph(Ui::Check).as_str()).unwrap().bounds();
        let name = ui.find("main").unwrap().bounds();
        let meta = ui
            .find("4 days ago • fix the quality page")
            .unwrap()
            .bounds();
        let drop = ui.find("Drop").unwrap().bounds();
        assert!(
            (icon.height - l.icon()).abs() < 0.5,
            "a 16 px icon: {icon:?}"
        );
        assert!((icon.x - b.x - PAD).abs() < 0.5, "8 px in: {icon:?}");
        assert!(
            (icon.y + icon.height / 2.0 - (name.y + name.height / 2.0)).abs() < 1.0,
            "the icon is centred on line one: {icon:?} {name:?}"
        );
        assert!((name.x - icon.x - icon.width - GAP).abs() < 0.5, "{name:?}");
        assert!((meta.x - name.x).abs() < 0.5, "the meta under the name");
        assert!(meta.y >= name.y + name.height, "line two under line one");
        assert!(meta.height < name.height, "meta is the smaller size");
        let mid = b.y + b.height / 2.0;
        let lines = (name.y + meta.y + meta.height) / 2.0;
        assert!(
            (lines - mid).abs() < 1.0,
            "the lines are centred: {lines} {mid}"
        );
        assert!(
            (drop.x + drop.width - (b.x + b.width - PAD)).abs() < 1.0,
            "the trailing slot at the right edge: {drop:?}"
        );
        ui.click("main").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [3]);
        let mut dead = simulator(two(l, RowState::Rest, None));
        dead.click("main").unwrap();
        assert_eq!(dead.into_messages().count(), 0);
    }

    #[test]
    fn a_row_without_meta_centres_its_one_line_and_a_row_at_reports_the_pointer() {
        let l = Look::DEFAULT;
        let el: Element<'_, iced::Point> = container(two_line_row_at(
            l,
            ui::bare(Ui::Plus, l.icon()).into(),
            l.text("Create branch").into(),
            String::new(),
            RowState::Rest,
            |p| p,
        ))
        .width(300)
        .id("at")
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("at")).unwrap().bounds();
        assert!((b.height - l.row2()).abs() < 0.5, "{b:?}");
        let t = ui.find("Create branch").unwrap().bounds();
        let mid = b.y + b.height / 2.0;
        assert!(
            (t.y + t.height / 2.0 - mid).abs() < 1.0,
            "one line, centred: {t:?}"
        );
        ui.click("Create branch").unwrap();
        let sent: Vec<_> = ui.into_messages().collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(b.contains(sent[0]), "{sent:?} in {b:?}");
    }

    #[test]
    fn the_meta_joins_its_parts_with_a_bullet_and_skips_empty_ones() {
        assert_eq!(
            meta_line(&["Acme D.", "4 days ago", "fix"]),
            "Acme D. • 4 days ago • fix"
        );
        assert_eq!(meta_line(&["", " ", "fix"]), "fix");
        assert_eq!(meta_line(&[]), "");
    }

    #[test]
    fn the_meta_fits_its_room_by_leaving_out_whole_parts_from_the_end() {
        let l = Look::DEFAULT;
        let w = |t: &str| crate::views::repo::chrome::ui_width(t, l.meta());
        let parts = ["ended", "model-a", "3 h ago", "12 audited calls"];
        let all = meta_line(&parts);
        assert_eq!(
            fit_meta(l, &parts, w(&all) + 1.0),
            all,
            "whole when it fits"
        );
        let two = meta_line(&parts[..2]);
        let three = meta_line(&parts[..3]);
        assert_eq!(fit_meta(l, &parts, f32::midpoint(w(&two), w(&three))), two);
        assert_eq!(fit_meta(l, &parts, w("ended") + 0.5), "ended");
        let cut = fit_meta(l, &parts, w("end…") + 0.5);
        assert_eq!(cut, "end…", "only the first part is ever cut");
        assert_eq!(fit_meta(l, &[], 100.0), "");
    }

    #[test]
    fn the_two_line_room_is_what_the_text_gets_beside_the_icon() {
        let l = Look::DEFAULT;
        let width = 240.0;
        let el: Element<'_, u8> = container(two_line_row(
            l,
            ui::bare(Ui::Check, l.icon()).into(),
            l.text("name").into(),
            String::new(),
            None,
            RowState::Rest,
            None,
        ))
        .width(width)
        .into();
        let mut ui = simulator(el);
        let name = ui.find("name").unwrap().bounds();
        let room = two_line_room(l, width);
        assert!((width - name.x - PAD - room).abs() < 0.5, "{name:?} {room}");
        assert!(
            two_line_room(l, 10.0).abs() < f32::EPSILON,
            "never below zero"
        );
    }

    #[test]
    fn a_text_row_starts_its_lines_eight_pixels_in_without_an_icon() {
        let l = Look::DEFAULT;
        let width = 240.0;
        let el: Element<'_, u8> = container(two_line_text(
            l,
            l.text("ls -la").into(),
            meta_line(&["command", "agent"]),
            RowState::Selected,
            Some(7),
        ))
        .width(width)
        .id("text")
        .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("text")).unwrap().bounds();
        assert!((b.height - l.row2()).abs() < 0.5, "{b:?}");
        let name = ui.find("ls -la").unwrap().bounds();
        let meta = ui.find("command • agent").unwrap().bounds();
        assert!((name.x - b.x - PAD).abs() < 0.5, "8 px in: {name:?}");
        assert!((meta.x - name.x).abs() < 0.5, "the meta under the name");
        assert!(meta.y >= name.y + name.height, "line two under line one");
        let lines = (name.y + meta.y + meta.height) / 2.0;
        assert!((lines - (b.y + b.height / 2.0)).abs() < 1.0, "centred");
        ui.click("ls -la").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [7]);
        assert!((text_room(width) - (width - 2.0 * PAD)).abs() < 0.5);
        assert!(text_room(4.0).abs() < f32::EPSILON, "never below zero");
        let mut dead = simulator(two_line_text(
            l,
            l.text("ls").into(),
            String::new(),
            RowState::Rest,
            None::<u8>,
        ));
        dead.click("ls").unwrap();
        assert_eq!(dead.into_messages().count(), 0);
    }

    #[test]
    fn a_two_line_row_fills_by_state_and_rises_under_the_pointer_at_rest() {
        use RowState::{Focused, Rest, Selected};
        use button::Status::{Active, Disabled, Hovered, Pressed};
        for l in [
            Look::DEFAULT,
            Look {
                black: true,
                ..Look::DEFAULT
            },
        ] {
            for (state, status, fill) in [
                (Rest, Active, None),
                (Rest, Disabled, None),
                (Rest, Hovered, Some(l.raised())),
                (Rest, Pressed, Some(l.raised())),
                (Selected, Hovered, Some(l.selected())),
                (Focused, Active, Some(l.selected())),
            ] {
                let s = two_line_style(l, state, status);
                assert_eq!(
                    s.background,
                    fill.map(|f| color(f).into()),
                    "{state:?} {status:?}"
                );
                assert_eq!(s.text_color, color(theme::TEXT), "never dimmed");
                assert_eq!(s.border.radius, l.radius_row().into());
            }
        }
        let mut ui = simulator(two(Look::DEFAULT, RowState::Focused, Some(1)));
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    }

    #[test]
    fn a_list_row_is_row_high_with_its_content_eight_pixels_in() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(list_row(l, l.text("main.rs"), RowState::Rest))
            .width(200)
            .id("row")
            .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("row")).unwrap().bounds();
        assert!((b.height - l.row_h()).abs() < 0.5 && (b.width - 200.0).abs() < 0.5);
        let t = ui.find("main.rs").unwrap().bounds();
        assert!((t.x - b.x - PAD).abs() < 0.5, "bar + padding = 8 px: {t:?}");
        let right: Element<'_, u8> = container(list_row(
            l,
            container(l.text("M"))
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Right),
            RowState::Rest,
        ))
        .width(200)
        .into();
        let m = simulator(right).find("M").unwrap().bounds();
        assert!(
            (200.0 - m.x - m.width - PAD).abs() < 0.5,
            "8 px right: {m:?}"
        );
        assert!((t.y + t.height / 2.0 - (b.y + b.height / 2.0)).abs() < 1.0);
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    }

    #[test]
    fn a_list_button_is_a_list_row_that_presses_and_rises_under_the_pointer() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> =
            container(list_button(l, l.text("a.rs"), RowState::Rest, Some(5)))
                .width(200)
                .id("row")
                .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("row")).unwrap().bounds();
        assert!((b.height - l.row_h()).abs() < 0.5 && (b.width - 200.0).abs() < 0.5);
        let t = ui.find("a.rs").unwrap().bounds();
        assert!((t.x - b.x - PAD).abs() < 0.5, "bar + padding = 8 px: {t:?}");
        ui.click("a.rs").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [5]);
        let right: Element<'_, u8> = container(list_button(
            l,
            container(l.text("Ctrl+P"))
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Right),
            RowState::Rest,
            None,
        ))
        .width(200)
        .id("row")
        .into();
        let mut ui = simulator(right);
        let b = ui.find(iced::widget::Id::new("row")).unwrap().bounds();
        let t = ui.find("Ctrl+P").unwrap().bounds();
        assert!(
            (b.x + b.width - t.x - t.width - PAD).abs() < 0.5,
            "8 px at the right too: {t:?} in {b:?}"
        );
        let mut off = simulator(list_button(
            l,
            l.text("a.rs"),
            RowState::Selected,
            None::<u8>,
        ));
        assert!(off.snapshot(&iced::Theme::Dark).is_ok());
        off.click("a.rs").unwrap();
        assert_eq!(off.into_messages().count(), 0, "drawn, never acted on");
    }

    #[test]
    fn a_list_row_fills_by_state_and_only_the_focused_one_has_the_bar() {
        for l in [
            Look::DEFAULT,
            Look {
                black: true,
                ..Look::DEFAULT
            },
        ] {
            assert_eq!(list_fill(l, RowState::Rest), (None, None));
            assert_eq!(list_fill(l, RowState::Hover), (Some(l.raised()), None));
            assert_eq!(list_fill(l, RowState::Selected), (Some(l.selected()), None));
            assert_eq!(
                list_fill(l, RowState::Focused),
                (Some(l.selected()), Some(theme::ACCENT))
            );
        }
        assert!((BAR - 2.0).abs() < f32::EPSILON && (BAR + BAR_PAD - 8.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_row_state_comes_from_selection_focus_and_the_pointer() {
        use RowState::{Focused, Hover, Rest, Selected};
        for (sel, focus, hover, want) in [
            (false, false, false, Rest),
            (false, true, false, Rest),
            (false, false, true, Hover),
            (false, true, true, Hover),
            (true, false, false, Selected),
            (true, false, true, Selected),
            (true, true, false, Focused),
            (true, true, true, Focused),
        ] {
            let got = RowState::of(sel, focus, hover);
            assert_eq!(got, want, "{sel} {focus} {hover}");
            assert_eq!(got.selected(), sel);
        }
    }

    #[test]
    fn a_nav_row_is_control_high_with_icon_then_label_and_sends_its_message() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> =
            container(nav_item(l, Ui::CalendarBlank, "Calendar", false, Some(5)))
                .width(200)
                .id("row")
                .into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("row")).unwrap().bounds();
        assert!((b.height - l.ctrl()).abs() < 0.5, "{b:?}");
        let icon = ui.find(ph(Ui::CalendarBlank).as_str()).unwrap().bounds();
        let label = ui.find("Calendar").unwrap().bounds();
        assert!((icon.height - 16.0).abs() < 0.5, "a 16 px icon: {icon:?}");
        assert!((icon.x - b.x - PAD).abs() < 0.5, "8 px padding: {icon:?}");
        assert!(
            (label.x - icon.x - icon.width - GAP).abs() < 0.5,
            "{label:?}"
        );
        let mid = b.y + b.height / 2.0;
        for r in [icon, label] {
            assert!((r.y + r.height / 2.0 - mid).abs() < 1.0, "centred: {r:?}");
        }
        ui.click("Calendar").unwrap();
        assert_eq!(ui.into_messages().collect::<Vec<_>>(), [5]);
    }

    #[test]
    fn the_trailing_slot_sits_at_the_right_edge() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(nav_row(
            l,
            ui::view(Ui::Sparkle, l.icon()).into(),
            l.text("acme").into(),
            Some(l.text("+3").into()),
            false,
            Some(1),
        ))
        .width(200)
        .into();
        let mut ui = simulator(el);
        let label = ui.find("acme").unwrap().bounds();
        let count = ui.find("+3").unwrap().bounds();
        assert!(count.x > label.x + label.width);
        assert!(
            (count.x + count.width - (200.0 - PAD)).abs() < 1.0,
            "{count:?}"
        );
    }

    #[test]
    fn a_row_without_a_message_is_drawn_faint_and_sends_nothing() {
        let mut ui = simulator(nav_item(
            Look::DEFAULT,
            Ui::Notepad,
            "Notes",
            false,
            None::<u8>,
        ));
        ui.click("Notes").unwrap();
        assert_eq!(ui.into_messages().count(), 0);
        let off = tones(false, false);
        assert!((off.label.a - 0.4).abs() < 1e-6 && (off.icon.a - 0.4).abs() < 1e-6);
        assert_eq!(off.label, color(theme::TEXT).scale_alpha(0.4));
    }

    #[test]
    fn hover_raises_a_row_and_selection_fills_it_with_strong_text() {
        use button::Status::{Active, Disabled, Hovered, Pressed};
        for l in [
            Look::DEFAULT,
            Look {
                black: true,
                ..Look::DEFAULT
            },
        ] {
            for (selected, status, fill) in [
                (false, Active, None),
                (false, Hovered, Some(l.raised())),
                (false, Pressed, Some(l.raised())),
                (false, Disabled, None),
                (true, Active, Some(l.selected())),
                (true, Hovered, Some(l.selected())),
            ] {
                let s = style(l, selected, status);
                assert_eq!(
                    s.background,
                    fill.map(|f| color(f).into()),
                    "{selected} {status:?}"
                );
                assert_eq!(s.border.radius, l.radius_row().into());
                assert!(s.border.width.abs() < f32::EPSILON, "no outline");
            }
        }
        assert_eq!(
            tones(true, true),
            Tones {
                label: color(theme::TEXT_STRONG),
                icon: color(theme::TEXT)
            }
        );
        assert_eq!(
            tones(false, true),
            Tones {
                label: color(theme::TEXT),
                icon: color(theme::TEXT_MUTED)
            }
        );
    }

    #[test]
    fn guides_take_an_indent_per_level_and_the_strong_one_is_faint() {
        let l = Look::DEFAULT;
        let el: Element<'_, u8> = container(guides(l, 3, Some(1))).id("g").into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("g")).unwrap().bounds();
        let indent = crate::widgets::tree::INDENT;
        assert!((b.width - 3.0 * indent).abs() < 0.5, "{b:?}");
        assert!((b.height - l.row_h()).abs() < 0.5, "{b:?}");
        let el: Element<'_, u8> = container(guides(l, 0, None)).id("g").into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("g")).unwrap().bounds();
        assert!(b.width.abs() < 0.5, "a root has no guide: {b:?}");
    }

    #[test]
    fn a_caret_turns_presses_and_a_leaf_keeps_its_room() {
        use button::Status::{Active, Hovered};
        let l = Look::DEFAULT;
        for (open, glyph) in [(false, Ui::CaretRight), (true, Ui::CaretDown)] {
            let mut ui = simulator(caret(l, true, open, Some(4_u8)));
            let g = ui.find(ph(glyph).as_str()).unwrap().bounds();
            assert!((g.height - l.meta()).abs() < 0.5, "12 px: {g:?}");
            ui.click(ph(glyph).as_str()).unwrap();
            assert_eq!(ui.into_messages().collect::<Vec<_>>(), [4]);
        }
        let el: Element<'_, u8> = container(caret(l, false, false, Some(4))).id("c").into();
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("c")).unwrap().bounds();
        assert!((b.width - l.meta()).abs() < 0.5, "{b:?}");
        assert!(ui.find(ph(Ui::CaretRight).as_str()).is_err());
        assert_eq!(caret_style(Active).text_color, color(theme::TEXT_FAINT));
        assert_eq!(caret_style(Hovered).text_color, color(theme::TEXT));
    }

    #[test]
    fn a_row_that_opens_a_menu_where_it_was_pressed_is_drawn_and_presses() {
        let l = Look::DEFAULT;
        let lead = l.text("+").into();
        let first = l.text("Row").into();
        let el = two_line_row_at(l, lead, first, "meta".into(), RowState::Rest, |_| 1_u8);
        let mut ui = simulator(el);
        assert!(ui.snapshot(&l.iced_theme()).is_ok());
        ui.click("Row").unwrap();
        assert_eq!(ui.into_messages().count(), 1);
    }

    #[test]
    fn a_lit_row_takes_the_themes_selected_tone() {
        let black = Look {
            black: true,
            ..Look::DEFAULT
        };
        for l in [Look::DEFAULT, black] {
            assert_eq!(lit(l), color(l.selected()).into());
        }
    }
}
