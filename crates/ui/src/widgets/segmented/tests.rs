use super::*;

const SEGS: [Segment<'static>; 2] = [
    Segment {
        label: "Preview",
        tip: "Preview",
    },
    Segment {
        label: "Source",
        tip: "Source",
    },
];

fn sim(active: usize) -> iced_test::Simulator<'static, usize> {
    crate::testing::simulator(segmented(Look::DEFAULT, &SEGS, active, |ix| ix))
}

#[test]
fn both_labels_show() {
    let mut ui = sim(0);
    assert!(ui.find("Preview").is_ok());
    assert!(ui.find("Source").is_ok());
}

#[test]
fn a_press_on_the_other_segment_sends_its_index() {
    let mut ui = sim(0);
    ui.click("Source").unwrap();
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [1]);
    let mut ui = sim(1);
    ui.click("Preview").unwrap();
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [0]);
}

#[test]
fn a_press_on_the_active_segment_sends_nothing() {
    let mut ui = sim(1);
    ui.click("Source").unwrap();
    assert!(ui.into_messages().next().is_none());
}

#[test]
fn a_press_on_the_active_segment_does_not_reach_the_content_under_it() {
    let under = iced::widget::button("body")
        .width(iced::Length::Fill)
        .height(iced::Length::Fill)
        .on_press(99);
    let over = container(segmented(Look::DEFAULT, &SEGS, 1, |ix| ix))
        .width(iced::Length::Fill)
        .height(iced::Length::Fill)
        .align_x(iced::alignment::Horizontal::Right);
    let mut ui = crate::testing::simulator(iced::widget::stack![under, over]);
    ui.click("Source").unwrap();
    assert!(ui.into_messages().next().is_none(), "swallowed by the box");
}

#[test]
fn the_box_the_lit_segment_and_the_hint_are_drawn() {
    let theme = Look::DEFAULT.iced_theme();
    let mut ui = sim(0);
    assert!(ui.snapshot(&theme).is_ok());
    let hint = kit::tip::tip_box::<usize>(Look::DEFAULT, "a hint".into());
    assert!(crate::testing::simulator(hint).snapshot(&theme).is_ok());
}
