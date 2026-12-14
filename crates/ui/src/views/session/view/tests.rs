use super::cards::ask_tone;
use super::rows::{md_row_in, slant};
use super::*;
use crate::views::session::model::ApprovalCard;
use crate::views::session::transcript::Seg;
use iced::font::Style as FontStyle;

#[test]
fn each_run_state_reads_its_status_token() {
    let words = [
        (RunState::Starting, ("starting…", theme::TEXT_MUTED)),
        (RunState::Running, ("working…", theme::WORKING)),
        (RunState::Done(true), ("done", theme::DONE)),
        (RunState::Done(false), ("ended", theme::TEXT_MUTED)),
        (RunState::Stopped, ("stopped", theme::TEXT_MUTED)),
        (RunState::Failed("x".into()), ("failed", theme::FAILED)),
    ];
    for (s, want) in words {
        assert_eq!(state_word(Look::DEFAULT, &s), want, "{s:?}");
    }
    assert_ne!(
        state_word(Look::DEFAULT, &RunState::Stopped).1,
        theme::WAITING,
        "stopped never reads as waiting"
    );
}

#[test]
fn thinking_is_grey_italic_and_a_question_waits() {
    assert_eq!(tone(Look::DEFAULT, Tone::Thinking), theme::TEXT_MUTED);
    assert_eq!(tone(Look::DEFAULT, Tone::Ask), theme::WAITING);
    let all = [
        Tone::Plain,
        Tone::Muted,
        Tone::Thinking,
        Tone::Error,
        Tone::Good,
        Tone::Bad,
        Tone::User,
        Tone::Ask,
        Tone::Answered,
    ];
    assert_eq!(
        tone(Look::DEFAULT, Tone::Answered),
        theme::TEXT_MUTED,
        "an answered question is grey"
    );
    let slant_of: Vec<Tone> = all.into_iter().filter(|t| slanted(*t)).collect();
    assert_eq!(slant_of, [Tone::Thinking]);
}

#[test]
fn slant_sets_only_the_style() {
    let f = theme::mono_font();
    assert_eq!(slant(f, true).style, FontStyle::Italic);
    assert_eq!(
        slant(f, false),
        iced::Font {
            style: FontStyle::Normal,
            ..f
        }
    );
    assert_eq!(slant(f, true).family, f.family);
}

#[test]
fn a_session_tab_has_its_background_and_no_outline() {
    let l = Look::DEFAULT;
    let s = tab_style(l, theme::BG);
    assert_eq!(s.background, Some(color(theme::BG).into()));
    assert!(s.border.width.abs() < f32::EPSILON, "no accent outline");
    assert_eq!(
        (s.border.radius.top_left, s.border.radius.bottom_left),
        (l.radius_row(), 0.0),
        "rounded on top only (T1)"
    );
}

#[test]
fn a_thinking_markdown_row_draws_its_text() {
    let segs = vec![Seg {
        text: "pondering".into(),
        ..Seg::default()
    }];
    let el: Element<'_, ()> = md_row_in(Look::DEFAULT, &segs, Tone::Thinking, false);
    let mut ui = crate::testing::simulator(el);
    assert!(ui.find("pondering").is_ok());
}

#[test]
fn the_header_meta_is_the_session_only_in_one_mono_line() {
    let h = Header {
        workstream: Some("main".into()),
        cost: Some(0.11),
        context: Some(35_100),
        window: Some(1_000_000),
        ..Header::default()
    };
    let meta = header_meta(&h, None);
    assert_eq!(meta, ["on main", "$0.1100"]);
    assert!(
        !meta.iter().any(|m| m.contains("ctx")),
        "context lives in the status bar"
    );
    let l = Look::DEFAULT;
    let el: Element<'_, ()> = meta_label(l, meta.join(META_SEP));
    assert!(
        crate::testing::simulator(el)
            .find("on main · $0.1100")
            .is_ok()
    );
}

#[test]
fn a_question_card_is_outlined_in_question_a_permission_in_waiting() {
    use mono_agents::harness::SessionEvent;
    let capture = include_str!("../../../../../../tests/fixtures/claude/ask-user-question.jsonl");
    let Some(SessionEvent::PermissionAsked(ask)) = capture
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| matches!(e, SessionEvent::PermissionAsked(_)))
    else {
        panic!("the capture holds the ask");
    };
    assert_eq!(ask_tone(&ApprovalCard::of(1, &ask)), theme::QUESTION);
    let mut shapeless = (*ask).clone();
    shapeless.input = serde_json::json!({});
    assert_eq!(ask_tone(&ApprovalCard::of(1, &shapeless)), theme::WAITING);
    let mut bash = (*ask).clone();
    bash.tool_name = "Bash".into();
    assert_eq!(ask_tone(&ApprovalCard::of(1, &bash)), theme::WAITING);
}
