use super::*;

fn text(t: &str) -> SessionEvent {
    SessionEvent::Text { text: t.into() }
}

#[test]
fn my_bubble_takes_72_percent_and_the_answer_the_whole_row_less_its_pads() {
    assert_eq!(bubble_cols(Side::Model, 100), 98);
    assert_eq!(bubble_cols(Side::Mine, 100), 75);
    assert_eq!(bubble_cols(Side::Note(0), 100), 98);
    assert_eq!(bubble_cols(Side::Mine, 4), 8, "never below eight");
}

#[test]
fn my_message_hugs_its_longest_line_on_the_right() {
    let mut t = Transcript::default();
    t.sent("why does\nit fail?".into());
    let l = laid(&t, 60);
    assert_eq!(
        l.bubbles,
        [Bubble {
            first: 0,
            last: 1,
            side: Side::Mine,
            at: 60 - 10,
            width: 10,
        }]
    );
}

#[test]
fn a_long_message_of_mine_wraps_at_three_quarters() {
    let mut t = Transcript::default();
    t.sent("word ".repeat(30));
    let l = laid(&t, 40);
    let b = l.bubbles[0];
    assert!(b.last > b.first, "it wraps");
    for r in b.first..=b.last {
        assert!(row_text(&l, r).chars().count() <= bubble_cols(Side::Mine, 40));
    }
    assert_eq!(b.at + b.width, 40, "flush right");
}

#[test]
fn the_answer_is_a_model_bubble_on_the_left_hugging_its_lines() {
    let mut t = Transcript::default();
    t.sent("hi".into());
    t.push(text(&"answer ".repeat(20)));
    let l = laid(&t, 40);
    let b = *l.bubbles.last().unwrap();
    assert_eq!((b.side, b.at), (Side::Model, 0));
    let room = bubble_cols(Side::Model, 40);
    let longest = (b.first..=b.last)
        .map(|r| row_text(&l, r).chars().count())
        .max()
        .unwrap();
    assert!(longest <= room, "{longest} past {room}");
    assert_eq!(b.width, longest + 2 * BUBBLE_PAD);
    assert_eq!(b.first, l.starts[1]);
    assert_eq!(l.bubble_of(b.first), Some(&b));
    assert_eq!(
        l.bubble_of(b.first - 1),
        None,
        "the gap between is no bubble"
    );
}

#[test]
fn a_long_answer_fills_a_wide_window_past_my_bubbles_share() {
    let mut t = Transcript::default();
    t.sent("hi".into());
    t.push(text(&"answer ".repeat(60)));
    let l = laid(&t, 160);
    let b = *l.bubbles.last().unwrap();
    let longest = (b.first..=b.last)
        .map(|r| row_text(&l, r).chars().count())
        .max()
        .unwrap();
    assert!(
        longest > bubble_cols(Side::Mine, 160),
        "{longest} stops at my share"
    );
    assert!(b.at + b.width <= 160, "never past the row");
}

#[test]
fn an_answers_bubble_ends_with_the_answer_and_no_chips() {
    let mut t = Transcript::default();
    t.sent("go".into());
    t.push(SessionEvent::ToolCall {
        id: "a".into(),
        name: "Bash".into(),
        input: serde_json::json!({ "command": "ls" }),
    });
    t.push(SessionEvent::ToolResult {
        id: "a".into(),
        content: "x".into(),
        is_error: false,
    });
    t.push(text("done"));
    let l = laid(&t, 60);
    let b = *l.bubbles.last().unwrap();
    assert_eq!(row_text(&l, b.last), "done");
    assert_eq!(b.last, l.rows.len() - 1, "nothing follows the answer");
}

#[test]
fn a_silent_end_and_a_tool_row_are_no_bubble() {
    let mut t = Transcript::default();
    t.push(text("ok"));
    t.push(SessionEvent::Done {
        success: true,
        text: "ok".into(),
    });
    t.push(SessionEvent::ToolCall {
        id: "a".into(),
        name: "Bash".into(),
        input: serde_json::json!({ "command": "ls" }),
    });
    let l = laid(&t, 60);
    assert_eq!(l.bubbles.len(), 1, "{:?}", l.bubbles);
    let call = l.starts[2];
    assert_eq!(l.bubble_of(call), None);
}

fn heights_turn() -> Laid {
    let mut t = Transcript::default();
    t.sent("go".into());
    t.push(SessionEvent::Thinking {
        text: "plan".into(),
    });
    t.push(call("a", "Bash", r#"{"command":"ls"}"#));
    t.push(result("a", "x", false));
    t.push(text("ok"));
    t.sent("next".into());
    laid(&t, 60)
}

#[test]
fn rows_take_the_mocks_heights_and_work_rows_sit_without_gaps() {
    let l = heights_turn();
    assert_eq!(
        l.extra,
        [(0, 34), (1, 8), (2, 24), (3, 8), (4, 34), (5, 12), (6, 34)],
        "bubble 20+7+7, counter row 24, gap 8 by work and 12 between messages"
    );
    let look = crate::theme::Look::DEFAULT;
    assert_eq!(pitch(look), 20.0);
    assert_eq!(height_of(look, &l, 2), 24.0);
}

#[test]
fn a_caret_finds_its_row_by_the_rows_heights() {
    let l = heights_turn();
    let look = crate::theme::Look::DEFAULT;
    let extra = extra_at(look, &l);
    let s = crate::widgets::virtual_list::Sparse::new(pitch(look), &extra);
    for ix in 0..l.rows.len() {
        let mid = s.top(ix) + s.height(ix) / 2.0;
        let p = iced::Point::new(0.0, mid);
        let at = crate::views::session::select::caret_at(look, &l, p, 0.0, pitch(look));
        assert_eq!(at.0, ix, "row {ix} at {mid}");
    }
}

#[test]
fn a_call_row_shows_how_long_it_took_when_the_engine_timed_it() {
    let mut t = Transcript::default();
    t.push(call("a", "Bash", r#"{"command":"ls"}"#));
    for (at, result) in [(1_000, false), (2_400, true)] {
        t.push(SessionEvent::At {
            id: "a".into(),
            at,
            result,
        });
    }
    t.push(result("a", "x", false));
    t.push(call("b", "Bash", r#"{"command":"pwd"}"#));
    let l = laid(&t, 60);
    let took: Vec<&str> = l
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Tool { took, .. } => Some(took.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(took, ["1.4 s", ""], "an untimed call says nothing");
}

#[test]
fn a_running_call_carries_its_start_and_a_finished_one_does_not() {
    let mut t = Transcript::default();
    t.push(call("a", "Bash", r#"{"command":"ls"}"#));
    t.push(SessionEvent::At {
        id: "a".into(),
        at: 5_000,
        result: false,
    });
    let started = |l: &Laid| {
        l.rows.iter().find_map(|r| match r {
            Row::Tool { started, mark, .. } => Some((*started, *mark)),
            _ => None,
        })
    };
    assert_eq!(started(&laid(&t, 60)), Some((Some(5_000), "…")));
    t.push(result("a", "x", false));
    assert_eq!(started(&laid(&t, 60)), Some((None, "✓")));
    assert_eq!(draw::running_for(5_000, 6_200), "1.2 s");
}

#[test]
fn a_running_time_keeps_the_same_gap_before_its_mark_as_a_finished_one() {
    use crate::views::repo::chrome::mono_width;
    let l = crate::theme::Look::DEFAULT;
    let size = super::super::prose::work_size(l);
    drop(crate::testing::simulator::<()>(iced::widget::text("fonts")));
    let mono = |t: &'static str| {
        iced::widget::text(t)
            .size(size)
            .font(crate::theme::mono_font())
    };
    let running = iced::widget::row![
        iced::widget::container(draw::elapsed::<()>(l, 5_000)).id("clock"),
        mono("…"),
    ]
    .height(24);
    let mut ui = crate::testing::simulator(running);
    let mark = ui.find("…").unwrap().bounds();
    let clock = ui.find(iced::widget::Id::new("clock")).unwrap().bounds();
    assert!(
        (mark.x - (clock.x + clock.width)).abs() < 0.5,
        "{mark:?} {clock:?}"
    );
    let gap = mark.x - (clock.x + draw::elapsed_right(l, clock.width));
    let mut done = crate::testing::simulator::<()>(iced::widget::row![mono("0.3 s "), mono("✓")]);
    let tick = done.find("✓").unwrap().bounds();
    let done_gap = tick.x - mono_width("0.3 s", size);
    assert!(gap > 0.0, "the clock does not touch the mark");
    assert!((gap - done_gap).abs() < 0.5, "{gap} vs {done_gap}");
}

#[test]
fn an_opened_result_is_one_framed_body_of_shorter_lines() {
    let mut t = Transcript::default();
    t.push(call("a", "Bash", r#"{"command":"ls"}"#));
    t.push(result("a", "one\ntwo\nthree", false));
    assert!(t.toggle(0));
    let l = laid(&t, 60);
    let bodies: Vec<usize> = (0..l.rows.len())
        .filter(|ix| body_edges(&l, *ix).is_some())
        .collect();
    assert!(bodies.len() >= 3, "{bodies:?}");
    let (first, last) = (bodies[0], *bodies.last().unwrap());
    assert_eq!(body_edges(&l, first), Some((true, false)));
    assert_eq!(body_edges(&l, last), Some((false, true)));
    let h = |ix: usize| l.extra.iter().find(|e| e.0 == ix).map(|e| e.1);
    assert_eq!(h(first), Some(BODY_LINE_PX + BODY_EDGE_PX));
    assert_eq!(h(bodies[1]), Some(BODY_LINE_PX), "18 px inside the frame");
    assert_eq!(body_edges(&l, 0), None, "the call row is no body");
}
