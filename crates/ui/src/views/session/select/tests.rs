use iced::widget::text;
use iced_test::Simulator;

use super::*;
use crate::views::session::transcript::{Tone, layout};

fn gutter(l: Look) -> f32 {
    span(l, transcript::draw::GUTTER_COLS)
}

fn x_of(l: Look, laid: &Laid, row: usize, col: f32) -> f32 {
    origin(l, laid, row) + col * cell_of(l, laid, row)
}

fn two_rows() -> Laid {
    let line = |t: &str, indent| Row::Line {
        text: t.into(),
        tone: Tone::Plain,
        indent,
        cont: false,
    };
    Laid {
        rows: vec![line("abcd", false), line("efgh", true)],
        ..Laid::default()
    }
}

#[test]
fn origin_is_the_indent_pad() {
    let l = Look::DEFAULT;
    let laid = two_rows();
    let g = gutter(l);
    let (work, sc) = (span(l, transcript::BUBBLE_PAD), small_cell(l));
    assert!((origin(l, &laid, 0) - g - work).abs() < 0.01, "a work row");
    let framed = origin(l, &laid, 1) - g - work - 2.0 * sc - body_inset(l);
    assert!(framed.abs() < 0.01, "a body row sits inside its frame");
    assert!((origin(l, &laid, 9) - g).abs() < 0.01);
    assert!(sc < cell(l).0, "machine rows are mono 12 (C1)");
}

#[test]
fn origin_steps_past_a_cards_threads_and_its_glyph() {
    let l = Look::DEFAULT;
    let (cw, _) = cell(l);
    let mut t = crate::views::session::transcript::Transcript::default();
    t.push(mono_agents::harness::SessionEvent::ToolCall {
        id: "a".into(),
        name: "Agent".into(),
        input: serde_json::json!({"description": "go"}),
    });
    t.push(mono_agents::harness::SessionEvent::under(
        Some("a"),
        mono_agents::harness::SessionEvent::Text { text: "hi".into() },
    ));
    let (entries, open) = t.input();
    let laid = layout(&entries, &open, 60);
    let glyph = transcript::SLOT_COLS + 1;
    #[allow(clippy::cast_precision_loss, reason = "small constants")]
    let (head, nested) = (glyph as f32 * cw, transcript::NEST_COLS as f32 * cw);
    let g = gutter(l);
    assert!((origin(l, &laid, 0) - g - head).abs() < 0.01);
    assert!((origin(l, &laid, 1) - g - nested).abs() < 0.01);
    assert!((span(l, 2) - 2.0 * cw).abs() < 0.01);
}

#[test]
fn caret_at_rounds_to_a_char_and_clamps() {
    let l = Look::DEFAULT;
    let laid = two_rows();
    let h = 20.0;
    assert_eq!(
        caret_at(l, &laid, Point::new(x_of(l, &laid, 0, 2.4), 5.0), 0.0, h),
        (0, 2)
    );
    assert_eq!(
        caret_at(l, &laid, Point::new(x_of(l, &laid, 0, 99.0), 5.0), 0.0, h),
        (0, 4)
    );
    assert_eq!(caret_at(l, &laid, Point::new(-5.0, -5.0), 0.0, h), (0, 0));
    assert_eq!(caret_at(l, &laid, Point::new(0.0, 5.0), h, h), (1, 0));
    assert_eq!(caret_at(l, &laid, Point::new(0.0, 900.0), 0.0, h), (1, 0));
}

#[test]
fn spans_cover_the_picked_chars_and_line_ends() {
    let l = Look::DEFAULT;
    let laid = two_rows();
    let sc = small_cell(l);
    let s = spans(l, &laid, (1, 2), (0, 1), 300.0);
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].0, 0);
    assert!((s[0].1 - x_of(l, &laid, 0, 1.0)).abs() < 0.01 && (s[0].2 - 4.0 * sc).abs() < 0.01);
    assert!((s[1].1 - x_of(l, &laid, 1, 0.0)).abs() < 0.01 && (s[1].2 - 2.0 * sc).abs() < 0.01);
    let mut diff = laid;
    diff.rows
        .push(Row::Diff(crate::views::repo::diff::Row::Rule));
    assert_eq!(spans(l, &diff, (2, 0), (2, 0), 300.0), [(2, 0.0, 300.0)]);
}

fn drag(u: &mut Simulator<'_, Msg>, from: Point, to: Point) {
    u.point_at(from);
    let _ = u.simulate([
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::CursorMoved { position: to }),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
}

fn copies(u: Simulator<'_, Msg>) -> Vec<String> {
    u.into_messages()
        .filter_map(|m| match m {
            Msg::Copy(t) => Some(t),
            _ => None,
        })
        .collect()
}

#[test]
fn a_drag_copies_and_a_click_does_not() {
    let l = Look::DEFAULT;
    let laid = two_rows();
    let (from, to) = (x_of(l, &laid, 0, 1.0), x_of(l, &laid, 1, 2.0));
    let el = select(
        3,
        &laid,
        (0.0, 20.0),
        l,
        text("rows").width(iced::Length::Fill),
    );
    let mut u = Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el);
    drag(&mut u, Point::new(from, 5.0), Point::new(to, 25.0));
    assert!(
        u.snapshot(&iced::Theme::Dark).is_ok(),
        "draws the selection"
    );
    drag(&mut u, Point::new(from, 5.0), Point::new(from, 5.0));
    assert_eq!(copies(u), ["bcd\nef"]);
}

#[test]
fn a_press_the_content_takes_starts_no_selection() {
    let l = Look::DEFAULT;
    let laid = two_rows();
    let el = select(
        3,
        &laid,
        (0.0, 20.0),
        l,
        iced::widget::button(text("fold")).on_press(Msg::Blur(3)),
    );
    let mut u = Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el);
    drag(&mut u, Point::new(5.0, 5.0), Point::new(40.0, 5.0));
    assert!(copies(u).is_empty());
}

#[test]
fn an_empty_transcript_starts_no_selection() {
    let laid = layout(&[], &transcript::Open::default(), 40);
    let el = select(3, &laid, (0.0, 20.0), Look::DEFAULT, text("none"));
    let mut u = Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el);
    drag(&mut u, Point::new(5.0, 5.0), Point::new(80.0, 5.0));
    assert!(copies(u).is_empty());
}

fn ctrl_key(c: &str, code: iced::keyboard::key::Code) -> Event {
    use iced::keyboard::{self, Key, Modifiers};
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character(c.into()),
        modified_key: Key::Character(c.into()),
        physical_key: keyboard::key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::COMMAND,
        text: None,
        repeat: false,
    })
}

#[test]
fn ctrl_c_copies_the_selection_again_on_any_layout() {
    use iced::keyboard::key::Code;
    let l = Look::DEFAULT;
    let laid = two_rows();
    let (from, to) = (x_of(l, &laid, 0, 1.0), x_of(l, &laid, 1, 2.0));
    let el = select(
        3,
        &laid,
        (0.0, 20.0),
        l,
        text("rows").width(iced::Length::Fill),
    );
    let mut u = Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el);
    drag(&mut u, Point::new(from, 5.0), Point::new(to, 25.0));
    let _ = u.simulate([ctrl_key("c", Code::KeyC), ctrl_key("ψ", Code::KeyC)]);
    assert_eq!(copies(u), ["bcd\nef", "bcd\nef", "bcd\nef"]);
}

#[test]
fn ctrl_c_without_a_selection_copies_nothing() {
    use iced::keyboard::key::Code;
    let laid = two_rows();
    let el = select(3, &laid, (0.0, 20.0), Look::DEFAULT, text("rows"));
    let mut u = Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el);
    let _ = u.simulate([ctrl_key("c", Code::KeyC)]);
    assert!(copies(u).is_empty());
}

fn right_press(u: &mut Simulator<'_, Msg>, at: Point) {
    u.point_at(at);
    let _ = u.simulate([Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Right,
    ))]);
}

fn menus(u: Simulator<'_, Msg>) -> Vec<(Option<String>, bool)> {
    u.into_messages()
        .filter_map(|m| match m {
            Msg::ClipOpen(o) => Some((o.target.text, o.selected)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_right_press_opens_the_text_menu_and_select_all_picks_every_row() {
    let l = Look::DEFAULT;
    let laid = two_rows();
    let el = select(3, &laid, (0.0, 20.0), l, text("rows"));
    let mut u = Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el);
    right_press(&mut u, Point::new(5.0, 5.0));
    assert_eq!(menus(u), [(None, false)]);
    let mut tree = Tree::new(select(3, &laid, (0.0, 20.0), l, text("rows")).as_widget());
    let el = select_all(3, &laid, (0.0, 20.0), (l, 1), text("rows"));
    el.as_widget().diff(&mut tree);
    let st = tree.state.downcast_ref::<State>();
    assert_eq!((st.anchor, st.head), (Some((0, 0)), Some((1, 4))));
}

#[test]
fn a_right_press_the_content_takes_opens_no_menu() {
    let laid = two_rows();
    let fold = iced::widget::mouse_area(text("fold")).on_right_press(Msg::Blur(3));
    let el = select(3, &laid, (0.0, 20.0), Look::DEFAULT, fold);
    let mut u = Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el);
    right_press(&mut u, Point::new(5.0, 5.0));
    assert!(menus(u).is_empty());
}

#[test]
fn whole_spans_every_row_and_nothing_when_empty() {
    assert_eq!(whole(&two_rows()), Some(((0, 0), (1, 4))));
    assert_eq!(whole(&Laid::default()), None);
}

#[test]
fn on_a_prose_row_the_caret_and_the_highlight_follow_the_measured_letters() {
    use crate::views::session::transcript::Seg;
    let l = Look::DEFAULT;
    let segs = vec![Seg {
        text: "iiii WWWW".into(),
        ..Seg::default()
    }];
    let laid = Laid {
        rows: vec![Row::Md {
            segs: segs.clone(),
            tone: Tone::Plain,
            code: false,
            cont: None,
        }],
        ..Laid::default()
    };
    let fit = transcript::prose::Fit::of(l);
    let edge = transcript::prose::x_of(&fit, &segs, 5);
    assert!(edge < span(l, 5), "narrow letters end before five cells");
    let at = Point::new(gutter(l) + edge, 1.0);
    assert_eq!(caret_at(l, &laid, at, 0.0, l.row_h()), (0, 5));
    let marked = spans(l, &laid, (0, 0), (0, 5), 500.0);
    assert!((marked[0].2 - edge).abs() < 0.01, "{marked:?}");
}

#[test]
fn selection_spans_measure_only_the_rows_on_screen() {
    let l = Look::DEFAULT;
    let seg = |t: &str, bold| transcript::Seg {
        text: t.into(),
        bold,
        ..transcript::Seg::default()
    };
    let row = Row::Md {
        segs: vec![
            seg("the quick brown fox jumps over ", false),
            seg("the lazy", true),
            seg(" dog", false),
        ],
        tone: Tone::Plain,
        code: false,
        cont: None,
    };
    let laid = Laid {
        rows: vec![row; 100_000],
        ..Laid::default()
    };
    let warm = spans_in(l, &laid, (0, 3), (0, 10), 800.0, 0..1);
    assert_eq!(warm.len(), 1);
    let t = std::time::Instant::now();
    let marks = spans_in(l, &laid, (0, 3), (99_999, 10), 800.0, 500..510);
    assert!(
        t.elapsed() < std::time::Duration::from_millis(500),
        "one frame took {:?}",
        t.elapsed()
    );
    let rows: Vec<usize> = marks.iter().map(|(r, _, _)| *r).collect();
    assert_eq!(rows, (500..510).collect::<Vec<_>>());
    let whole = spans_in(l, &laid, (0, 3), (2, 10), 800.0, 0..3);
    assert!(whole[0].1 > whole[1].1, "the first row starts at its caret");
    assert!(whole[2].2 < whole[1].2, "the last row ends at its caret");
}

fn many_rows(n: usize) -> Laid {
    let line = |i: usize| Row::Line {
        text: format!("line {i}"),
        tone: Tone::Plain,
        indent: false,
        cont: false,
    };
    Laid {
        rows: (0..n).map(line).collect(),
        ..Laid::default()
    }
}

#[test]
fn a_drag_past_the_bottom_edge_scrolls_and_selects_the_rows_below() {
    let l = Look::DEFAULT;
    let laid = many_rows(200);
    let mut list = crate::widgets::virtual_list::VirtualList::new("drag-edge", 20.0);
    list.scrolled(crate::widgets::virtual_list::Port {
        offset: 0.0,
        height: 100.0,
        width: 300.0,
        content: 4000.0,
    });
    let rows = list.view(
        laid.rows.len(),
        |ix| text(row_text(&laid, ix)).height(20.0).into(),
        |_| Msg::Unsplit,
    );
    let el = select(3, &laid, (0.0, 20.0), l, rows);
    let mut u = Simulator::with_size(crate::testing::settings(), Size::new(300.0, 100.0), el);
    let start = Point::new(x_of(l, &laid, 0, 0.0), 5.0);
    let below = Point::new(x_of(l, &laid, 0, 3.0), 160.0);
    u.point_at(start);
    let _ = u.simulate([
        Event::Mouse(mouse::Event::CursorMoved { position: start }),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    ]);
    u.point_at(below);
    let _ = u.simulate([Event::Mouse(mouse::Event::CursorMoved { position: below })]);
    let frame = || {
        Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        ))
    };
    for _ in 0..10 {
        let _ = u.simulate([frame()]);
    }
    let _ = u.simulate([Event::Mouse(mouse::Event::ButtonReleased(
        mouse::Button::Left,
    ))]);
    let got = copies(u);
    let picked = got.last().cloned().unwrap_or_default();
    assert!(
        picked.lines().count() > 10 && picked.starts_with("line 0"),
        "{got:?}"
    );
}
