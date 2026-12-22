use std::time::Duration;

use super::super::agent::{AgentLink, Cmd, Out};
use super::approval::ARM;
use super::*;
use mono_agents::harness::Permission;
use std::time::Instant;

const CAPTURE: &str =
    include_str!("../../../../../../tests/fixtures/claude/ask-user-question.jsonl");

fn running() -> (
    SessionModel,
    TabId,
    tokio::sync::mpsc::UnboundedReceiver<Cmd>,
) {
    let mut m = SessionModel::new("acme", "zsh");
    let Effect::StartAgent { id, .. } = m.start_agent("claude", false) else {
        panic!("an agent start");
    };
    let (link, rx) = AgentLink::new();
    assert_eq!(m.agent_ready(id, link, Header::default(), None), Some(1));
    (m, id, rx)
}

fn ask() -> SessionEvent {
    CAPTURE
        .lines()
        .filter_map(mono_agents::harness::claude::parse_line)
        .find(|e| matches!(e, SessionEvent::PermissionAsked(_)))
        .expect("the capture holds the ask")
}

fn later() -> Instant {
    Instant::now() + ARM * 2 + Duration::from_millis(1)
}

#[test]
fn a_question_shows_as_its_own_activity_not_as_waiting_for_approval() {
    let (mut m, id, _rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), Out::Event(ask()));
    let a = m.agent(id).unwrap();
    assert!(a.asks.question_pending() && a.asks.asking());
    assert_eq!(a.activity().1, "Question");
    assert_eq!(a.asks.questions["id_0004"].questions.len(), 1);
}

#[test]
fn a_question_is_answered_with_the_answer_and_never_allowed_unanswered() {
    let (mut m, id, mut rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), Out::Event(ask()));
    assert!(m.permit(id, 1, "id_0004", true, later()).is_empty());
    assert!(rx.try_recv().is_err());
    m.answer_question(id, 1, "id_0004", "Red", Instant::now());
    assert!(rx.try_recv().is_err());
    m.answer_question(id, 1, "id_0004", "Blue", later());
    let want = Permission::Answer(vec![("Do you prefer red or blue?".into(), "Blue".into())]);
    assert_eq!(rx.try_recv().unwrap(), Cmd::Answer("id_0004".into(), want));
    let a = m.agent(id).unwrap();
    assert!(!a.asks.question_pending() && a.asks.approval.is_empty());
    assert!(a.asks.questions.is_empty());
}

#[test]
fn deny_still_refuses_a_question() {
    let (mut m, id, mut rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), Out::Event(ask()));
    m.permit(id, 1, "id_0004", false, later());
    assert!(matches!(
        rx.try_recv().unwrap(),
        Cmd::Answer(_, Permission::Deny { .. })
    ));
    assert!(m.agent(id).unwrap().asks.questions.is_empty());
}

#[test]
fn a_blank_answer_is_not_an_answer() {
    let (mut m, id, mut rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), Out::Event(ask()));
    m.answer_question(id, 1, "id_0004", "  ", later());
    assert!(rx.try_recv().is_err() && m.agent(id).unwrap().asks.question_pending());
}

#[test]
fn an_answered_question_folds_to_one_answered_line() {
    let (mut m, id, _rx) = running();
    m.agent_out(id, 1, 1, Instant::now(), Out::Event(ask()));
    m.answer_question(id, 1, "id_0004", "Blue", later());
    let t = &m.agent(id).unwrap().transcript;
    let (entries, open) = t.input();
    let laid = transcript::layout(&entries, &open, 80);
    let rows: Vec<String> = (0..laid.rows.len())
        .map(|r| transcript::row_text(&laid, r))
        .collect();
    let line = format!("▸ {}Blue", transcript::ANSWERED);
    assert!(rows.contains(&line), "{rows:?}");
    assert!(!rows.iter().any(|r| r.contains("asks for permission")));
    let ix = entries
        .iter()
        .position(|e| matches!(&**e, transcript::Entry::Ask { .. }))
        .unwrap();
    let mut t = t.clone();
    assert!(t.toggle(ix), "it opens");
    assert!(!t.answered("id_0004", &[]), "answered once");
}
