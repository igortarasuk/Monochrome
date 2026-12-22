use std::sync::Arc;

use mono_git::state::Snapshot;

use super::super::Msg;
use super::super::fixtures::{at, kinds, loaded};
use super::*;

fn press(m: &mut RepoModel, kind: Generate) -> Vec<Effect> {
    m.update(Msg::Generate(kind))
}

fn answer(m: &mut RepoModel, kind: Generate, r: Result<Generated, String>) {
    m.update(Msg::Generated(kind, r));
}

#[test]
fn the_commit_sparkle_asks_once_and_lays_the_message_down_as_a_draft() {
    let mut m = loaded();
    m.update(Msg::MessageEdited("old".into()));
    let epoch = m.message_epoch();
    assert_eq!(m.generate_refusal(Generate::Commit), None);
    let fx = press(&mut m, Generate::Commit);
    assert_eq!(kinds(&fx), ["generate"]);
    assert_eq!(m.commit.generating(), Some(Generate::Commit));
    assert_eq!(m.generate_refusal(Generate::Commit), Some(GENERATING));
    assert!(press(&mut m, Generate::Commit).is_empty(), "one at a time");
    answer(
        &mut m,
        Generate::Commit,
        Ok(Generated::Commit("Add b\n\n- b".into())),
    );
    assert_eq!(m.commit.generating(), None);
    assert_eq!(m.message(), "Add b\n\n- b");
    assert_ne!(m.message_epoch(), epoch, "the box shows it");
    assert!(m.pending.is_none(), "nothing is committed");
}

#[test]
fn nothing_staged_refuses_with_a_line() {
    let mut m = loaded();
    let clean = Snapshot {
        generation: 2,
        staged: Vec::new(),
        ..(*at(2)).clone()
    };
    m.update(Msg::Changed(Arc::new(clean)));
    assert!(press(&mut m, Generate::Commit).is_empty());
    assert_eq!(
        m.commit.generate_note(Generate::Commit),
        Some(NOTHING_STAGED)
    );
    assert_eq!(m.commit.generate_note(Generate::Mr), None);
}

#[test]
fn a_refused_or_failed_fork_is_said_in_the_field_row() {
    let mut m = loaded();
    m.update(Msg::MessageEdited("kept".into()));
    press(&mut m, Generate::Commit);
    answer(&mut m, Generate::Commit, Err("Model replied: no".into()));
    assert_eq!(
        m.commit.generate_note(Generate::Commit),
        Some("Model replied: no")
    );
    assert_eq!(m.message(), "kept", "the draft stays");
    assert_eq!(m.commit.generating(), None);
    let fx = press(&mut m, Generate::Commit);
    assert_eq!(kinds(&fx), ["generate"]);
    assert_eq!(
        m.commit.generate_note(Generate::Commit),
        None,
        "a new ask clears it"
    );
}

#[test]
fn an_answer_nobody_asked_for_is_dropped() {
    let mut m = loaded();
    answer(&mut m, Generate::Commit, Ok(Generated::Commit("x".into())));
    assert_eq!(m.message(), "");
}

#[test]
fn the_merge_request_text_fills_the_open_card() {
    let mut m = loaded();
    assert!(press(&mut m, Generate::Mr).is_empty());
    assert_eq!(m.commit.generate_note(Generate::Mr), Some(NO_CARD));
    let snap = m.snapshot.clone().unwrap();
    m.ask_mr(m.latest(), &snap);
    let fx = press(&mut m, Generate::Mr);
    assert_eq!(kinds(&fx), ["generate"]);
    answer(
        &mut m,
        Generate::Mr,
        Ok(Generated::Mr {
            title: "Add b".into(),
            body: "## Summary".into(),
        }),
    );
    let ask = m.remote.mr_ask().unwrap();
    assert_eq!(
        (ask.title.as_str(), ask.body.as_str()),
        ("Add b", "## Summary")
    );
    assert!(m.pending.is_none(), "nothing is created");
}

#[test]
fn a_merge_request_text_for_a_closed_card_says_so() {
    let mut m = loaded();
    let snap = m.snapshot.clone().unwrap();
    m.ask_mr(m.latest(), &snap);
    press(&mut m, Generate::Mr);
    m.remote.confirm_mr = None;
    answer(
        &mut m,
        Generate::Mr,
        Ok(Generated::Mr {
            title: "t".into(),
            body: String::new(),
        }),
    );
    assert_eq!(m.commit.generate_note(Generate::Mr), Some(CARD_GONE));
}
