use super::*;
use crate::views::session::model::TabId;

const TAB: TabId = 1;

fn names() -> Vec<String> {
    ["model", "clear", "compact", "review", "ponytail:ponytail"]
        .iter()
        .map(|n| (*n).to_owned())
        .collect()
}

fn open(query: &str) -> Suggest {
    Suggest::open(TAB, names(), query).unwrap()
}

#[test]
fn a_leading_slash_is_the_query_and_anything_else_is_not() {
    assert_eq!(typed("/rev"), Some("rev"));
    assert_eq!(typed("/"), Some(""));
    assert_eq!(typed("/rev\n"), Some("rev"));
    assert_eq!(typed("review"), None);
    assert_eq!(typed("/review the diff"), None);
    assert_eq!(typed("look at /review"), None);
    assert_eq!(typed(""), None);
}

#[test]
fn a_query_that_matches_nothing_opens_no_list() {
    assert!(Suggest::open(TAB, names(), "zzz").is_none());
    assert_eq!(open("").matching().len(), names().len());
}

#[test]
fn the_query_narrows_the_list_and_an_empty_match_closes_it() {
    let mut s = open("");
    assert!(s.retype("cl"));
    assert_eq!(s.matching(), ["clear"]);
    assert!(s.retype("c"));
    assert!(s.matching().len() > 1, "{:?}", s.matching());
    assert!(!s.retype("zzz"), "nothing matches, so it closes");
}

#[test]
fn the_selection_moves_within_the_matches_and_names_its_command() {
    let mut s = open("c");
    assert_eq!(s.selected(), s.matching()[0]);
    let _: iced::Task<()> = s.move_selection(1);
    assert_eq!(s.selected(), s.matching()[1]);
    let _: iced::Task<()> = s.move_selection(50);
    assert_eq!(s.selected(), *s.matching().last().unwrap());
    let _: iced::Task<()> = s.move_selection(-50);
    assert_eq!(s.selected(), s.matching()[0]);
}

#[test]
fn a_press_selects_its_row_and_one_past_the_end_is_dropped() {
    let mut s = open("c");
    let last = s.matching().len() - 1;
    s.select(last);
    assert_eq!(s.selected(), *s.matching().last().unwrap());
    s.select(last + 1);
    assert_eq!(s.selected(), *s.matching().last().unwrap(), "unchanged");
}

#[test]
fn the_list_draws_each_match_with_its_slash_and_plugin() {
    let s = open("");
    let mut ui = crate::testing::simulator(s.view(Look::DEFAULT));
    for name in ["/model", "/clear", "/compact", "/review", "/ponytail"] {
        assert!(ui.find(name).is_ok(), "{name}");
    }
    assert!(ui.find("ponytail").is_ok(), "the plugin names its command");
    ui.click("/clear").unwrap();
    let sent: Vec<Act> = ui.into_messages().collect();
    assert!(
        sent.iter().any(|a| matches!(a, Act::Pick(_))),
        "{sent:?} picks a row"
    );
}

#[test]
fn the_list_is_capped_at_its_rows_and_follows_the_look() {
    let many: Vec<String> = (0..100).map(|n| format!("c{n}")).collect();
    let mut s = Suggest::open(TAB, many, "c").unwrap();
    s.follow(Look::DEFAULT);
    s.scrolled(Port {
        offset: 0.0,
        height: 100.0,
        width: 200.0,
        content: 1000.0,
    });
    let height = crate::testing::simulator(s.view(Look::DEFAULT))
        .find("/c0")
        .unwrap()
        .bounds()
        .height;
    assert!(height > 0.0);
}

#[test]
fn an_act_and_a_list_are_cloned_compared_and_shown_in_debug() {
    let act = Act::Move(-1);
    assert_eq!(act, act.clone());
    assert_ne!(act, Act::Close);
    assert!(format!("{act:?}").contains("Move"));
    let s = open("c");
    assert!(format!("{s:?}").contains("Suggest"), "it names itself");
}

#[test]
fn scrolling_the_list_reports_its_viewport() {
    let many: Vec<String> = (0..200).map(|n| format!("c{n}")).collect();
    let mut s = Suggest::open(TAB, many, "c").unwrap();
    s.follow(Look::DEFAULT);
    let mut ui = iced_test::Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(400.0, 300.0),
        s.view(Look::DEFAULT),
    );
    ui.point_at(iced::Point::new(200.0, 150.0));
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
        delta: iced::mouse::ScrollDelta::Lines { x: 0.0, y: -4.0 },
    })]);
    let sent: Vec<Act> = ui.into_messages().collect();
    let port = sent.iter().find_map(|a| match a {
        Act::Scrolled(p) => Some(*p),
        _ => None,
    });
    let port = port.unwrap_or_else(|| panic!("no viewport in {sent:?}"));
    assert!(port.offset > 0.0 && port.content > port.height, "{port:?}");
    s.scrolled(port);
}
