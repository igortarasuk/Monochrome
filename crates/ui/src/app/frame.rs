use iced::widget::{column, container, mouse_area, row, space};
use iced::{Element, Length};

use super::Message;
use crate::icons::ui::Ui;
use crate::keymap::Action;
use crate::kit::{self, line::HAIRLINE};
use crate::layout::Pane;
use crate::theme::{self, Look, color};

pub(super) const GRIP_W: f32 = 5.0;

const GRIP_LEFT: f32 = (GRIP_W - HAIRLINE) / 2.0;

#[derive(Clone, Copy, Debug)]
pub(super) enum Part {
    Rail,
    Workspace,
    Main,
    Detail,
    Status,
}

impl Part {
    pub(super) fn id(self) -> iced::widget::Id {
        iced::widget::Id::new(match self {
            Part::Rail => "frame-rail",
            Part::Workspace => "frame-workspace",
            Part::Main => "frame-main",
            Part::Detail => "frame-detail",
            Part::Status => "frame-status",
        })
    }
}

pub(super) fn pane<'a>(
    part: Part,
    content: impl Into<Element<'a, Message>>,
    l: Look,
    surface: u32,
) -> container::Container<'a, Message> {
    container(content)
        .id(part.id())
        .style(move |_| pane_style(l, surface))
}

fn pane_style(l: Look, surface: u32) -> container::Style {
    container::Style {
        background: Some(crate::glass::fill(l, surface, crate::glass::PANE).into()),
        ..container::Style::default()
    }
}

pub(super) fn grips<'a>(lines: Vec<(f32, Message)>) -> Element<'a, Message> {
    let mut layer = row![].height(Length::Fill);
    let mut x = 0.0_f32;
    for (line, press) in lines {
        let left = (line - GRIP_LEFT).max(x);
        layer = layer.push(space().width(left - x)).push(
            mouse_area(space().width(GRIP_W).height(Length::Fill))
                .interaction(iced::mouse::Interaction::ResizingHorizontally)
                .on_press(press),
        );
        x = left + GRIP_W;
    }
    layer.into()
}

pub(super) fn detail_header<'a>(l: Look) -> Element<'a, Message> {
    let close = kit::button::icon_button(
        l,
        Ui::X,
        false,
        Message::Run(Action::TogglePane(Pane::Detail)),
    );
    row![
        container(l.text("Details").color(color(theme::TEXT_MUTED))).width(Length::Fill),
        close,
    ]
    .height(l.header())
    .padding([0.0, theme::MAX_PAD])
    .align_y(iced::alignment::Vertical::Center)
    .into()
}

const STATUS_EDGE: f32 = kit::status::EDGE;

pub(super) fn status_bar<'a>(
    l: Look,
    left: Vec<Element<'a, Message>>,
    fill: Option<Element<'a, Message>>,
    right: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let gap = kit::status::SPACING;
    let middle = container(fill.unwrap_or_else(|| space().into()))
        .width(Length::Fill)
        .clip(true);
    let line = row![row(left).spacing(gap), middle, row(right).spacing(gap)]
        .spacing(gap)
        .align_y(iced::alignment::Vertical::Center);
    let bar = container(line)
        .id(Part::Status.id())
        .width(Length::Fill)
        .height(l.status())
        .padding([0.0, STATUS_EDGE])
        .align_y(iced::alignment::Vertical::Center)
        .style(move |_| container::Style {
            background: Some(crate::glass::fill(l, l.surface(), crate::glass::PANE).into()),
            ..container::Style::default()
        });
    column![kit::line::hline(l), bar].into()
}

#[cfg(test)]
mod tests {
    use iced::Size;
    use iced::widget::stack;

    use super::*;
    use crate::testing::ph;

    fn sim(el: Element<'_, Message>) -> iced_test::Simulator<'_, Message> {
        iced_test::Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el)
    }

    #[test]
    fn a_pane_has_no_padding_and_no_outline() {
        let el = container(pane(
            Part::Main,
            container(space().width(Length::Fill)).id("in"),
            Look::DEFAULT,
            theme::BG,
        ))
        .id("out")
        .into();
        let mut ui = sim(el);
        let inner = ui.find(iced::widget::Id::new("in")).unwrap().bounds();
        let outer = ui.find(iced::widget::Id::new("out")).unwrap().bounds();
        assert!(
            (inner.x - outer.x).abs() < f32::EPSILON,
            "{inner:?} {outer:?}"
        );
        assert!((inner.width - outer.width).abs() < f32::EPSILON);
        assert!(ui.find(Part::Main.id()).is_ok(), "the pane carries its id");
        let s = pane_style(Look::DEFAULT, theme::BG);
        assert_eq!(s.background, Some(color(theme::BG).into()));
        assert_eq!(s.border, iced::Border::default(), "no box");
    }

    fn pressed_at(x: f32) -> Vec<Message> {
        let mut ui = sim(grips(vec![
            (100.0, Message::RailSplitterPressed),
            (200.0, Message::SplitterPressed),
        ]));
        ui.point_at(iced::Point::new(x, 50.0));
        let _ = ui.simulate(iced_test::simulator::click());
        ui.into_messages().collect()
    }

    #[test]
    fn each_grip_is_five_pixels_centred_on_its_hairline_and_sends_its_message() {
        let rail = |x| matches!(pressed_at(x)[..], [Message::RailSplitterPressed]);
        assert!(rail(98.5) && rail(100.5) && rail(102.5));
        assert!(pressed_at(97.5).is_empty() && pressed_at(103.5).is_empty());
        assert!(matches!(pressed_at(198.5)[..], [Message::SplitterPressed]));
        assert!(matches!(pressed_at(202.5)[..], [Message::SplitterPressed]));
        assert!(pressed_at(150.0).is_empty(), "between grips nothing");
    }

    #[test]
    fn a_grip_layer_over_a_button_leaves_the_button_its_press_off_the_grip() {
        let under = iced::widget::button(space().width(Length::Fill).height(Length::Fill))
            .on_press(Message::CloseRequested);
        let el = stack![under, grips(vec![(100.0, Message::SplitterPressed)])].into();
        let mut ui = sim(el);
        ui.point_at(iced::Point::new(20.0, 50.0));
        let _ = ui.simulate(iced_test::simulator::click());
        let sent: Vec<Message> = ui.into_messages().collect();
        assert!(
            sent.iter().any(|m| matches!(m, Message::CloseRequested)),
            "{sent:?}"
        );
    }

    #[test]
    fn the_detail_header_is_a_header_high_and_its_x_closes_the_pane() {
        let l = Look::DEFAULT;
        let el = container(detail_header(l)).id("h").into();
        let mut ui = sim(el);
        let h = ui.find(iced::widget::Id::new("h")).unwrap().bounds();
        assert!((h.height - l.header()).abs() < 0.5, "{h:?}");
        ui.click(ph(Ui::X).as_str()).unwrap();
        let sent: Vec<Message> = ui.into_messages().collect();
        assert!(
            sent.iter()
                .any(|m| matches!(m, Message::Run(Action::TogglePane(Pane::Detail)))),
            "{sent:?}"
        );
    }

    #[test]
    fn the_status_bar_is_a_hairline_over_its_height_with_its_groups_at_the_edges() {
        let l = Look::DEFAULT;
        let left = vec![l.text("left").into()];
        let right = vec![l.text("right").into()];
        let fill = Some(l.text("notice").into());
        let el = container(status_bar(l, left, fill, right)).id("bar").into();
        let mut ui = sim(el);
        let b = ui.find(iced::widget::Id::new("bar")).unwrap().bounds();
        assert!((b.height - (HAIRLINE + 24.0)).abs() < 0.5, "{b:?}");
        let body = ui.find(Part::Status.id()).unwrap().bounds();
        assert!((body.y - HAIRLINE).abs() < 0.5, "under the line: {body:?}");
        assert!((body.height - 24.0).abs() < 0.5, "{body:?}");
        let left = ui.find("left").unwrap().bounds();
        let notice = ui.find("notice").unwrap().bounds();
        let right = ui.find("right").unwrap().bounds();
        assert!(left.y > HAIRLINE, "the text sits under the line: {left:?}");
        assert!((left.x - STATUS_EDGE).abs() < 0.5, "{left:?}");
        assert!(
            (right.x + right.width - (body.width - STATUS_EDGE)).abs() < 0.5,
            "at the right edge: {right:?} in {body:?}"
        );
        assert!(left.x + left.width < notice.x && notice.x + notice.width < right.x);
    }
}
