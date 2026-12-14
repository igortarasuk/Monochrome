use super::super::{Transcript, layout};
use super::*;

use mono_agents::harness::Usage;

fn laid(t: &Transcript, cols: usize) -> Laid {
    let (entries, open) = t.input();
    layout(&entries, &open, cols)
}

fn chat() -> Transcript {
    let mut t = Transcript::default();
    t.sent("why?".into());
    t.push(mono_agents::harness::SessionEvent::Text {
        text: "because\n\nof this".into(),
    });
    t
}

#[test]
fn the_rows_lose_both_gutters_but_keep_eight() {
    assert_eq!(inner_cols(100), 100 - 2 * GUTTER_COLS);
    assert_eq!(inner_cols(10), 8);
}

#[test]
fn a_face_shows_on_a_bubbles_first_row_only() {
    let l = laid(&chat(), 60);
    let mine = l.bubbles[0];
    let model = l.bubbles[1];
    assert_eq!(face_on(&l, mine.first), Some(Side::Mine));
    assert_eq!(face_on(&l, model.first), Some(Side::Model));
    assert!(model.last > model.first);
    assert_eq!(face_on(&l, model.last), None);
    assert_eq!(face_on(&l, mine.first + 1), None, "the gap");
}

#[test]
fn a_bubble_rounds_its_top_on_the_first_row_and_bottom_on_the_last() {
    let b = Bubble {
        first: 2,
        last: 4,
        side: Side::Model,
        at: 0,
        width: 10,
    };
    let r = |ix| {
        let c = corners(&b, ix, 4.0);
        (c.top_left, c.top_right, c.bottom_right, c.bottom_left)
    };
    assert_eq!(r(2), (4.0, 4.0, 0.0, 0.0));
    assert_eq!(r(3), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(r(4), (0.0, 0.0, 4.0, 4.0));
    let one = Bubble { last: 2, ..b };
    assert_eq!(corners(&one, 2, 4.0).bottom_left, 4.0);
}

#[test]
fn mine_draw_in_the_selected_tone_the_models_raised() {
    let l = Look::DEFAULT;
    assert_eq!(tone(l, Side::Mine), l.selected());
    assert_eq!(tone(l, Side::Model), l.raised());
}

fn usage(id: &str, read: u64, write: u64, fresh: u64, out: Option<u64>) -> Usage {
    Usage {
        message_id: id.into(),
        request_id: None,
        model: None,
        input: fresh,
        cache_read: read,
        cache_write: write,
        output: out,
        at: None,
    }
}

fn fixture() -> Gauge {
    gauge(&[usage("m", 16569, 18556, 2, Some(485))], Some(1_000_000)).unwrap()
}

#[test]
fn the_gauge_is_the_last_requests_split() {
    assert_eq!(gauge(&[], None), None);
    let g = gauge(
        &[usage("a", 1, 1, 1, None), usage("b", 10, 20, 3, None)],
        None,
    )
    .unwrap();
    assert_eq!((g.read, g.write, g.fresh, g.out), (10, 20, 3, None));
    assert_eq!(g.prompt(), 33);
}

#[test]
fn the_summary_reads_prompt_window_and_cache() {
    let g = fixture();
    assert_eq!(g.cached(), 47);
    assert_eq!(g.summary(), "35.1k / 1M · cache 47%");
    let bare = Gauge {
        out: None,
        window: None,
        ..g
    };
    assert_eq!(bare.summary(), "35.1k · cache 47%");
    let empty = Gauge {
        read: 0,
        write: 0,
        fresh: 0,
        out: None,
        window: None,
        cost: None,
    };
    assert_eq!(empty.cached(), 0, "no division by zero");
    assert_eq!(
        (tokens(999), tokens(1_500_000)),
        ("999".into(), "1.5M".into())
    );
}

#[test]
fn the_bar_scales_to_prompt_and_out_in_four_parts() {
    let g = fixture();
    let n: Vec<(Part, u64)> = g.parts();
    assert_eq!(
        n,
        [
            (Part::Read, 16569),
            (Part::Written, 18556),
            (Part::New, 2),
            (Part::Out, 485)
        ]
    );
    let no_new = Gauge { fresh: 0, ..g };
    assert_eq!(no_new.parts().len(), 3);
    let w = g.widths(80.0);
    let total: f32 = w.iter().map(|(_, x)| x).sum();
    assert!((total - 80.0).abs() < 1e-3, "the parts fill the bar: {w:?}");
    assert!(w[2].1 >= 2.0, "the new tokens still show: {w:?}");
    let fills: Vec<Color> = n.iter().map(|(p, _)| p.fill(Look::DEFAULT)).collect();
    assert!(
        fills.windows(2).all(|c| c[0] != c[1]),
        "each part its own colour"
    );
}

#[test]
fn a_row_draws_mine_on_the_right_and_the_models_on_the_left() {
    use iced::widget::{column, text};
    use iced_test::Simulator;
    let l = Look::DEFAULT;
    let laid = laid(&chat(), 40);
    let face = |side: Side| -> Element<'_, ()> {
        text(match side {
            Side::Mine => "ME",
            Side::Model => "AI",
            Side::Note(_) => "NOTE",
        })
        .into()
    };
    let rows: Vec<Element<'_, ()>> = (0..laid.rows.len())
        .map(|ix| {
            let body = text(super::super::row_text(&laid, ix)).into();
            row_in(l, &laid, ix, body, face)
        })
        .collect();
    let width = span(l, 40 + 2 * GUTTER_COLS);
    let mut u = Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(width, 400.0),
        column(rows),
    );
    let me = u.find("ME").unwrap().bounds();
    let ai = u.find("AI").unwrap().bounds();
    let why = u.find("why?").unwrap().bounds();
    let because = u.find("because").unwrap().bounds();
    assert!(me.x > why.x + why.width - 0.5, "my face right of my words");
    assert!(
        ai.x + ai.width <= because.x + 0.5,
        "its face left of its words"
    );
    assert!(why.x > because.x, "mine sit right of the answer");
}

#[test]
fn the_typed_answer_wins_then_the_picks_joined() {
    let picks = vec!["Red".to_owned(), "Blue".to_owned()];
    assert_eq!(answer_of(&picks, "  teal "), Some("teal".to_owned()));
    assert_eq!(answer_of(&picks, " "), Some("Red, Blue".to_owned()));
    assert_eq!(answer_of(&[], ""), None);
}

fn asked(multi: bool) -> mono_agents::harness::Question {
    mono_agents::harness::Question {
        question: "Which colour?".into(),
        header: "Colour".into(),
        options: vec![
            mono_agents::harness::QuestionOption {
                label: "Red".into(),
                description: "warm".into(),
            },
            mono_agents::harness::QuestionOption {
                label: "Blue".into(),
                description: String::new(),
            },
        ],
        multi_select: multi,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Said {
    Pick(String),
    Toggle(String),
    Text(String),
    Send,
    Deny,
}

fn card_messages(multi: bool, picks: &[String], press: &str) -> Vec<Said> {
    use iced_test::Simulator;
    let q = asked(multi);
    let on = Answers {
        pick: Box::new(Said::Pick),
        toggle: Box::new(Said::Toggle),
        text: Box::new(Said::Text),
        send: (!picks.is_empty()).then_some(Said::Send),
        deny: Said::Deny,
    };
    let el = question(Look::DEFAULT, &q, (1, 2), (picks, ""), on, theme::WAITING);
    let mut u = Simulator::with_size(
        crate::testing::settings(),
        iced::Size::new(600.0, 600.0),
        el,
    );
    assert!(u.find("Colour · 1 of 2").is_ok());
    assert!(u.find("Which colour?").is_ok());
    assert!(u.find("warm").is_ok(), "an option's description");
    u.click(press).unwrap();
    u.into_messages().collect()
}

#[test]
fn a_press_on_an_option_answers_with_its_label() {
    assert_eq!(card_messages(false, &[], "Red"), [Said::Pick("Red".into())]);
    assert_eq!(card_messages(false, &[], PERMIT_DENY), [Said::Deny]);
}

#[test]
fn a_multi_select_toggles_and_sends_its_picks() {
    assert_eq!(
        card_messages(true, &[], "Blue"),
        [Said::Toggle("Blue".into())]
    );
    let picks = vec!["Red".to_owned()];
    assert_eq!(card_messages(true, &picks, ANSWER_SEND), [Said::Send]);
}

#[test]
fn the_status_gauge_names_the_context_then_its_summary() {
    let g = fixture();
    let mut u = crate::testing::simulator(status_gauge::<()>(Look::DEFAULT, (&g, None), ()));
    let ctx = u.find(CTX).unwrap().bounds();
    let said = u.find(g.summary().as_str()).unwrap().bounds();
    assert!(ctx.x < said.x, "the label, the bar, then the numbers");
    assert!(
        said.x - (ctx.x + ctx.width) >= BAR_W,
        "room for the 80 px bar between"
    );
}

#[test]
fn a_note_row_keeps_a_tone_line_at_its_left_edge() {
    use iced::widget::text;
    let mut t = Transcript::default();
    t.push(mono_agents::harness::SessionEvent::ToolCall {
        id: "n".into(),
        name: super::super::compact::NOTE_TOOL.into(),
        input: serde_json::json!({ "kind": "decision", "text": "keep it" }),
    });
    let l = laid(&t, 60);
    let b = l.bubbles[0];
    assert_eq!(b.side, Side::Note(theme::ADDED), "a decision's tone");
    assert_eq!(tone(Look::DEFAULT, b.side), Look::DEFAULT.raised());
    let row = row_in::<()>(Look::DEFAULT, &l, b.first, text("x").into(), |_| {
        text("face").into()
    });
    let mut u = crate::testing::simulator(row);
    assert!(u.find("face").is_err(), "a note has no face");
    assert!(u.find("x").is_ok());
}

#[test]
fn a_multi_select_answer_is_the_picks_joined_until_a_capture_says_otherwise() {
    let picks = vec!["Blue".to_owned(), "Red".to_owned()];
    assert_eq!(multi_answer(&picks), "Blue, Red");
    assert_eq!(answer_of(&picks, ""), Some("Blue, Red".to_owned()));
}
