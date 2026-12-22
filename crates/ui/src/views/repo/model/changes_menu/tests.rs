use super::super::fixtures::{at, kinds, loaded, on_feature};
use super::super::{Binding, Msg, OpEnd};
use super::*;
use mono_git::ops::OpRequest;

fn labels(items: &[Item<Act, ()>]) -> Vec<(String, bool, Option<String>)> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Act {
                label,
                enabled,
                hint,
                ..
            } => Some((label.clone(), *enabled, hint.clone())),
            _ => None,
        })
        .collect()
}

fn row_at(section: Section, path: &str) -> Msg {
    Msg::ChangesMenu {
        target: Target::Row {
            section,
            path: path.into(),
        },
        at: (10.0, 20.0),
    }
}

#[test]
fn a_file_row_menu_has_every_act_of_the_reference() {
    let mut m = loaded();
    m.update(row_at(Section::Unstaged, "letters.txt"));
    assert!(m.takes_keys());
    let got: Vec<String> = labels(&m.changes_menu_items().unwrap())
        .into_iter()
        .map(|(l, on, _)| {
            assert!(on, "{l} is offered");
            l
        })
        .collect();
    assert_eq!(
        got,
        [
            "Open",
            "Open diff",
            "Stage",
            "Discard changes…",
            "Copy path",
            "Copy relative path",
            "Why did this change?",
        ]
    );
    let fx = m.update(Msg::ChangesPick(Act::Why));
    assert!(
        matches!(&fx[..], [Effect::Why(p)] if p == "letters.txt"),
        "{fx:?}"
    );
    assert!(m.changes.changes_menu.is_none(), "a pick closes it");
    assert!(m.update(Msg::ChangesPick(Act::Why)).is_empty());
}

#[test]
fn a_staged_row_offers_unstage_and_says_why_it_cannot_discard() {
    let mut m = loaded();
    m.update(row_at(Section::Staged, "src/a.rs"));
    let items = labels(&m.changes_menu_items().unwrap());
    assert_eq!(items[2], ("Unstage".into(), true, None));
    let (label, on, hint) = &items[3];
    assert_eq!((label.as_str(), *on), ("Discard changes…", false));
    assert!(
        hint.as_deref().unwrap().contains("unstage it first"),
        "{hint:?}"
    );
}

#[test]
fn each_row_pick_does_its_act_on_the_file() {
    let pick = |section, act| {
        let mut m = loaded();
        m.update(row_at(section, "letters.txt"));
        let fx = m.update(Msg::ChangesPick(act));
        (m, fx)
    };
    let (_, fx) = pick(Section::Unstaged, Act::CopyRelative);
    assert!(matches!(&fx[..], [Effect::CopyText(p)] if p == "letters.txt"));
    let (_, fx) = pick(Section::Unstaged, Act::CopyPath);
    assert!(matches!(&fx[..], [Effect::Copy(p)] if p == "letters.txt"));
    let (_, fx) = pick(Section::Unstaged, Act::File(FileAct::Stage));
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Stage { paths })] if paths == &["letters.txt"]),
        "{fx:?}"
    );
    let (m, fx) = pick(Section::Unstaged, Act::File(FileAct::Discard));
    assert!(fx.is_empty(), "a discard asks first");
    assert_eq!(m.changes.discard_ask.unwrap().paths, ["letters.txt"]);
    let (m, _) = pick(Section::Unstaged, Act::OpenDiff);
    let key = DiffKey::Path {
        section: Section::Unstaged,
        path: "letters.txt".into(),
    };
    assert_eq!(m.diff_state.selection, Some(key.clone()));
    assert!(m.tabs.shows(&Tab::Diff(key)));
    let (m, _) = pick(Section::Unstaged, Act::Open);
    assert!(m.tabs.shows(&Tab::File("letters.txt".into())));
}

#[test]
fn a_pick_from_a_menu_of_an_older_snapshot_only_says_so() {
    let mut m = loaded();
    m.update(row_at(Section::Unstaged, "letters.txt"));
    m.update(Msg::Changed(at(2)));
    let fx = m.update(Msg::ChangesPick(Act::File(FileAct::Stage)));
    assert!(fx.is_empty(), "{fx:?}");
    assert_eq!(m.notice(), Some(super::super::changes_acts::MOVED));
}

#[test]
fn the_header_menu_holds_the_primary_actions_and_history() {
    let mut m = on_feature(Binding::Orphan);
    m.update(Msg::ChangesMenu {
        target: Target::More,
        at: (0.0, 0.0),
    });
    let items = labels(&m.changes_menu_items().unwrap());
    let names: Vec<&str> = items.iter().map(|i| i.0.as_str()).collect();
    assert_eq!(names, ["Fetch", "Pull", "Push", "Create MR", "History"]);
    assert!(items[0].1, "Fetch is offered");
    assert!(
        items[2].1 && items[3].1,
        "Push and Create MR are offered on a branch"
    );
    m.update(Msg::ChangesPick(Act::History));
    assert!(m.tabs.shows(&Tab::History));
    m.update(Msg::ChangesMenu {
        target: Target::More,
        at: (0.0, 0.0),
    });
    let fx = m.update(Msg::ChangesPick(Act::Primary(Primary::Fetch)));
    assert_eq!(kinds(&fx), ["panel-op"]);
}

fn in_step(m: &mut RepoModel) {
    let snap = mono_git::state::Snapshot {
        behind: 0,
        ..(*at(2)).clone()
    };
    m.update(Msg::Changed(std::sync::Arc::new(snap)));
}

#[test]
fn the_commit_caret_offers_commit_commit_and_push_mr_and_amend() {
    let mut m = on_feature(Binding::Orphan);
    in_step(&mut m);
    let open = |m: &mut RepoModel| {
        m.update(Msg::ChangesMenu {
            target: Target::Commit,
            at: (0.0, 0.0),
        })
    };
    open(&mut m);
    let items = labels(&m.changes_menu_items().unwrap());
    let names: Vec<&str> = items.iter().map(|i| i.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "Commit",
            "Commit & Push",
            "Commit, Push & Create MR",
            "Amend"
        ]
    );
    for (label, on, hint) in &items {
        assert!(!on, "{label}: an empty message");
        assert_eq!(hint.as_deref(), Some("message is empty"), "{label}");
    }
    m.update(Msg::MessageEdited("Fix it".into()));
    let items = labels(&m.changes_menu_items().unwrap());
    assert!(items.iter().all(|i| i.1), "{items:?}");
    let fx = m.update(Msg::ChangesPick(Act::CommitPush));
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Commit { message })] if message == "Fix it"),
        "{fx:?}"
    );
    m.update(Msg::PanelEnd(OpEnd::Done));
    let fx = m.update(Msg::Changed(at(3)));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::PanelOp(_, _, OpRequest::Push { .. }))),
        "the push follows the commit: {:?}",
        kinds(&fx)
    );
    open(&mut m);
    m.update(Msg::MessageEdited("Reword".into()));
    let fx = m.update(Msg::ChangesPick(Act::Amend));
    assert!(fx.is_empty(), "the push is running: {fx:?}");
}

#[test]
fn a_failed_commit_never_pushes() {
    let mut m = on_feature(Binding::Orphan);
    in_step(&mut m);
    m.update(Msg::MessageEdited("Fix it".into()));
    m.update(Msg::ChangesMenu {
        target: Target::Commit,
        at: (0.0, 0.0),
    });
    let fx = m.update(Msg::ChangesPick(Act::CommitPush));
    assert_eq!(kinds(&fx), ["panel-op"], "the commit runs");
    let card = super::super::ErrorCard::plain("Commit failed", "hook");
    m.update(Msg::PanelEnd(OpEnd::Failed(card)));
    let fx = m.update(Msg::Changed(at(3)));
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::PanelOp(_, _, OpRequest::Push { .. }))),
        "{:?}",
        kinds(&fx)
    );
}

#[test]
fn escape_and_enter_close_or_pick() {
    let mut m = loaded();
    let open = |m: &mut RepoModel| m.update(row_at(Section::Unstaged, "b.txt"));
    open(&mut m);
    m.update(Msg::Escape);
    assert!(m.changes.changes_menu.is_none());
    open(&mut m);
    m.update(Msg::MenuKey(Key::Up));
    let fx = m.update(Msg::MenuKey(Key::Enter));
    assert!(
        matches!(&fx[..], [Effect::Why(p)] if p == "b.txt"),
        "{fx:?}"
    );
    open(&mut m);
    assert!(m.update(Msg::MenuKey(Key::Esc)).is_empty());
    assert!(m.changes.changes_menu.is_none());
    assert_eq!(op_word(Op::Amend), "Amend");
    assert_eq!(op_word(Op::Commit), "Commit");
}
