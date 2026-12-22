use std::sync::Arc;

use super::super::super::diff::{self as d, HunkOp};
use super::super::fixtures::{WORKTREE, at, kinds, loaded};
use super::super::{Msg, PanelAct};
use super::*;
use mono_git::state::{Conflict, ConflictKind};

fn act(m: &mut RepoModel, section: Section, path: &str, act: FileAct) -> Vec<Effect> {
    let generation = m.latest();
    m.update(Msg::FileAct {
        generation,
        section,
        path: path.into(),
        act,
    })
}

fn yes(m: &mut RepoModel) -> Vec<Effect> {
    let generation = m.latest();
    m.update(Msg::ConfirmDiscard {
        generation,
        yes: true,
    })
}

fn with(m: &mut RepoModel, snap: Snapshot) {
    let snap = Arc::new(snap);
    m.update(Msg::Changed(snap.clone()));
    let tree = super::super::tree_doc(&snap, &m.changes.collapsed, m.changes.changes_layout);
    m.update(Msg::Tree(snap.generation, Arc::new(tree)));
}

#[test]
fn each_kind_stages_unstages_or_asks_before_a_discard() {
    let mut m = loaded();
    let fx = act(&mut m, Section::Unstaged, "letters.txt", FileAct::Stage);
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Stage { paths })] if paths == &["letters.txt"])
    );
    m.pending = None;
    let fx = act(&mut m, Section::Untracked, "notes.txt", FileAct::Stage);
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Stage { paths })] if paths == &["notes.txt"])
    );
    m.pending = None;
    let fx = act(&mut m, Section::Staged, "src/a.rs", FileAct::Unstage);
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Unstage { paths })] if paths == &["src/a.rs"])
    );
    m.pending = None;
    assert!(act(&mut m, Section::Untracked, "notes.txt", FileAct::Discard).is_empty());
    assert_eq!(
        m.changes.discard_ask.as_ref().unwrap().text,
        "Delete notes.txt? This cannot be undone"
    );
    let fx = yes(&mut m);
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Discard { paths })] if paths == &["notes.txt"]),
        "{fx:?}"
    );
    assert!(m.changes.discard_ask.is_none());
    m.pending = None;
    act(&mut m, Section::Unstaged, "letters.txt", FileAct::Discard);
    assert_eq!(
        m.changes.discard_ask.as_ref().unwrap().text,
        "Discard changes to letters.txt? This cannot be undone"
    );
    let generation = m.latest();
    let no = m.update(Msg::ConfirmDiscard {
        generation,
        yes: false,
    });
    assert!(
        no.is_empty() && m.changes.discard_ask.is_none(),
        "a no runs nothing"
    );
    assert_eq!(FileAct::toggle(Section::Staged), FileAct::Unstage);
    assert_eq!(FileAct::toggle(Section::Untracked), FileAct::Stage);
}

#[test]
fn a_refused_act_says_why_and_runs_nothing() {
    let mut m = loaded();
    let why = |m: &RepoModel, s, a| m.file_refusal(s, a).unwrap();
    assert!(why(&m, Section::Staged, FileAct::Discard).contains("unstage it first"));
    assert_eq!(
        why(&m, Section::Staged, FileAct::Stage),
        "Stage: the file is staged"
    );
    assert!(why(&m, Section::Unstaged, FileAct::Unstage).starts_with("Unstage:"));
    assert!(act(&mut m, Section::Staged, "src/a.rs", FileAct::Discard).is_empty());
    assert!(m.notice().unwrap().contains("unstage it first"));
    assert!(m.changes.discard_ask.is_none());
    let mut s = (*at(2)).clone();
    s.conflicted = vec![Conflict {
        path: "c.txt".into(),
        kind: ConflictKind::BothModified,
    }];
    with(&mut m, s);
    assert!(why(&m, Section::Conflicted, FileAct::Discard).contains("resolve it first"));
    let mut s = (*at(3)).clone();
    s.head = HeadState::Detached {
        commit: "c0ffee".into(),
    };
    with(&mut m, s);
    assert!(why(&m, Section::Unstaged, FileAct::Stage).contains("HEAD is detached"));
    assert!(act(&mut m, Section::Unstaged, "letters.txt", FileAct::Stage).is_empty());
    let mut s = (*at(4)).clone();
    s.head = HeadState::Bisecting;
    with(&mut m, s);
    let w = why(&m, Section::Unstaged, FileAct::Discard);
    assert!(
        w.starts_with("Discard: not while") && w.contains("finish or abort"),
        "{w}"
    );
    assert!(
        RepoModel::default()
            .file_refusal(Section::Unstaged, FileAct::Stage)
            .unwrap()
            .contains("reading status")
    );
}

#[test]
fn a_running_op_refuses_every_file_act() {
    let mut m = loaded();
    m.update(Msg::MessageEdited("Fix".into()));
    let g = m.latest();
    m.update(Msg::Panel {
        generation: g,
        act: PanelAct::Op(Op::Commit),
    });
    let w = m.file_refusal(Section::Unstaged, FileAct::Stage).unwrap();
    assert_eq!(w, "Stage: an operation is running");
    assert!(act(&mut m, Section::Unstaged, "letters.txt", FileAct::Stage).is_empty());
}

#[test]
fn a_press_of_an_older_snapshot_or_tree_acts_on_nothing() {
    let mut m = loaded();
    let old = m.latest();
    m.update(Msg::Changed(at(2)));
    let press = Msg::FileAct {
        generation: old,
        section: Section::Unstaged,
        path: "letters.txt".into(),
        act: FileAct::Stage,
    };
    assert!(m.update(press).is_empty());
    assert_eq!(m.notice(), Some(MOVED));
    assert!(act(&mut m, Section::Unstaged, "letters.txt", FileAct::Stage).is_empty());
    let tree = super::super::tree_doc(&at(2), &m.changes.collapsed, Layout::Tree);
    m.update(Msg::Tree(2, Arc::new(tree)));
    assert!(act(&mut m, Section::Unstaged, "gone.txt", FileAct::Stage).is_empty());
    assert!(!act(&mut m, Section::Unstaged, "letters.txt", FileAct::Stage).is_empty());
}

#[test]
fn a_discard_question_belongs_to_its_snapshot() {
    let mut m = loaded();
    act(&mut m, Section::Unstaged, "letters.txt", FileAct::Discard);
    let asked = m.changes.discard_ask.as_ref().unwrap().generation;
    m.update(Msg::Changed(at(2)));
    assert!(m.changes.discard_ask.is_none(), "a newer snapshot drops it");
    let fx = m.update(Msg::ConfirmDiscard {
        generation: asked,
        yes: true,
    });
    assert!(fx.is_empty());
    let tree = super::super::tree_doc(&at(2), &m.changes.collapsed, Layout::Tree);
    m.update(Msg::Tree(2, Arc::new(tree)));
    act(&mut m, Section::Unstaged, "letters.txt", FileAct::Discard);
    let fx = m.update(Msg::ConfirmDiscard {
        generation: 1,
        yes: true,
    });
    assert!(fx.is_empty() && m.notice() == Some(MOVED));
}

#[test]
fn stage_all_and_discard_all_take_every_unstaged_and_untracked_file() {
    let mut m = loaded();
    assert_eq!(m.all_paths(), ["letters.txt", "notes.txt"]);
    let g = m.latest();
    let fx = m.update(Msg::AllAct {
        generation: g,
        act: AllAct::Stage,
    });
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Stage { paths })] if paths.len() == 2)
    );
    m.pending = None;
    let fx = m.update(Msg::AllAct {
        generation: g,
        act: AllAct::Discard,
    });
    assert!(fx.is_empty());
    assert_eq!(
        m.changes.discard_ask.as_ref().unwrap().text,
        "Discard 2 changes? This cannot be undone"
    );
    assert!(
        matches!(&yes(&mut m)[..], [Effect::PanelOp(_, _, OpRequest::DiscardAll { paths })] if paths.len() == 2)
    );
    m.update(Msg::PanelEnd(super::super::OpEnd::Done));
    let mut s = (*at(2)).clone();
    s.unstaged.clear();
    s.untracked.clear();
    with(&mut m, s);
    assert_eq!(
        m.all_refusal(AllAct::Stage).as_deref(),
        Some("Stage All Changes: nothing to stage")
    );
    assert_eq!(
        m.all_refusal(AllAct::Discard).as_deref(),
        Some("Discard All Changes: nothing to discard")
    );
    let mut s = (*at(3)).clone();
    s.head = HeadState::Detached {
        commit: "c0ffee".into(),
    };
    with(&mut m, s);
    let w = m.all_refusal(AllAct::Stage).unwrap();
    assert!(w.starts_with("Stage All Changes: HEAD is detached"), "{w}");
    assert_eq!(AllAct::Discard.title(), "Discard All Changes");
}

#[test]
fn the_tree_takes_space_delete_and_enter_once_a_row_was_pressed() {
    let mut m = loaded();
    m.workspace = WorkspaceTab::Changes;
    assert!(!m.changes_takes_keys());
    let key = DiffKey::Path {
        section: Section::Unstaged,
        path: "letters.txt".into(),
    };
    m.update(Msg::ChangesRow(key.clone()));
    assert!(m.changes_takes_keys());
    let fx = m.update(Msg::ChangesKey(ChangesKey::Toggle));
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Stage { .. })]),
        "{fx:?}"
    );
    m.pending = None;
    m.update(Msg::ChangesKey(ChangesKey::Discard));
    assert!(
        m.changes.discard_ask.is_some() && !m.changes_takes_keys(),
        "the question has them"
    );
    m.changes.discard_ask = None;
    m.update(Msg::ChangesKey(ChangesKey::Open));
    assert!(m.tabs.shows(&Tab::Diff(key)));
    m.update(Msg::ChangesBlur);
    assert!(!m.changes_takes_keys());
    let staged = DiffKey::Path {
        section: Section::Staged,
        path: "src/a.rs".into(),
    };
    m.update(Msg::ChangesRow(staged));
    m.pending = None;
    let fx = m.update(Msg::ChangesKey(ChangesKey::Toggle));
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Unstage { .. })]),
        "{fx:?}"
    );
}

#[test]
fn the_layout_flips_between_tree_and_list_and_reads_the_tree_again() {
    let mut m = loaded();
    assert_eq!(m.changes.changes_layout, Layout::Tree);
    let fx = m.update(Msg::ChangesLayout);
    assert!(
        matches!(&fx[..], [Effect::LoadTree(_, _, Layout::List)]),
        "{fx:?}"
    );
    let fx = m.update(Msg::ChangesLayout);
    assert!(matches!(&fx[..], [Effect::LoadTree(_, _, Layout::Tree)]));
    assert!(RepoModel::default().update(Msg::ChangesLayout).is_empty());
}

fn all_doc() -> Arc<d::DiffDoc> {
    let files = mono_git::parse::diff::parse_diff(WORKTREE).unwrap();
    let files = files.into_iter().map(|f| (f, HunkOp::Stage)).collect();
    Arc::new(d::build_review(DiffKey::Changes, files, d::LONG_LINE))
}

#[test]
fn the_combined_tab_is_drawn_only_for_its_generation() {
    let mut m = loaded();
    let fx = m.update(Msg::Select(DiffKey::Changes));
    assert!(m.tabs.shows(&Tab::Diff(DiffKey::Changes)));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::LoadDiff(1, DiffKey::Changes))),
        "{:?}",
        kinds(&fx)
    );
    let fx = m.update(Msg::Changed(at(2)));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::LoadDiff(2, DiffKey::Changes)))
    );
    m.update(Msg::Diff(1, DiffKey::Changes, Ok(all_doc())));
    assert!(
        m.diff_state.diff.get().is_none(),
        "generation 1 is never drawn"
    );
    m.update(Msg::Diff(2, DiffKey::Changes, Ok(all_doc())));
    assert_eq!(m.diff_state.diff.generation(), 2);
    assert_eq!(m.file_place(0), Some((1, 1)));
    m.update(Msg::Changed(at(3)));
    let press = Msg::FileAct {
        generation: 2,
        section: Section::Unstaged,
        path: "letters.txt".into(),
        act: FileAct::Stage,
    };
    assert!(m.update(press).is_empty());
    assert_eq!(m.notice(), Some(MOVED));
}

#[test]
fn stage_and_discard_hold_the_panel_lock_until_a_snapshot_shows_them() {
    let mut m = loaded();
    let fx = act(&mut m, Section::Unstaged, "letters.txt", FileAct::Stage);
    assert!(matches!(&fx[..], [Effect::PanelOp(..)]), "{fx:?}");
    assert!(m.pending.is_some(), "a stage holds index.lock");
    assert!(act(&mut m, Section::Untracked, "notes.txt", FileAct::Discard).is_empty());
    assert!(m.changes.discard_ask.is_none());
    assert!(m.notice().is_some_and(|n| n.contains("running")));
    m.update(Msg::PanelEnd(super::super::OpEnd::Done));
    assert!(m.pending.is_some());
    let next = m.latest() + 1;
    with(&mut m, (*at(next)).clone());
    assert!(m.pending.is_none(), "the refresh unlocked the panel");
}

#[test]
fn a_confirmed_discard_runs_as_a_panel_op() {
    let mut m = loaded();
    assert!(act(&mut m, Section::Untracked, "notes.txt", FileAct::Discard).is_empty());
    let fx = yes(&mut m);
    assert!(
        matches!(&fx[..], [Effect::PanelOp(_, _, OpRequest::Discard { .. })]),
        "{fx:?}"
    );
    assert!(m.pending.is_some());
}

#[test]
fn an_intent_to_add_file_is_asked_about_as_a_delete() {
    let mut m = loaded();
    let mut s = (*at(2)).clone();
    s.unstaged.push(mono_git::state::Change {
        path: "src/new.rs".into(),
        kind: mono_git::state::ChangeKind::Added,
        from: None,
    });
    assert_eq!(
        ask_text(&s, &["src/new.rs".into()]),
        "Delete new.rs? This cannot be undone"
    );
    assert_eq!(
        ask_text(&s, &["letters.txt".into()]),
        "Discard changes to letters.txt? This cannot be undone"
    );
    with(&mut m, s);
    act(&mut m, Section::Unstaged, "src/new.rs", FileAct::Discard);
    let ask = m.changes.discard_ask.as_ref().unwrap();
    assert_eq!(ask.text, "Delete new.rs? This cannot be undone");
    assert!(!ask.all, "one file keeps its refusals");
    assert!(matches!(
        &yes(&mut m)[..],
        [Effect::PanelOp(_, _, OpRequest::Discard { .. })]
    ));
}

#[test]
fn a_discard_all_that_skipped_paths_names_them() {
    let mut m = loaded();
    let g = m.latest();
    m.update(Msg::AllAct {
        generation: g,
        act: AllAct::Discard,
    });
    assert!(m.changes.discard_ask.as_ref().unwrap().all);
    assert!(!yes(&mut m).is_empty());
    let left: Vec<String> = ["nested/", "vendor", "a/", "b/", "c/"]
        .iter()
        .map(|p| (*p).to_owned())
        .collect();
    m.update(Msg::PanelEnd(super::super::OpEnd::Skipped(left.clone())));
    assert_eq!(
        m.notice(),
        Some("Discarded the rest; left alone, discard by hand: nested/, vendor, a/ and 2 more")
    );
    assert_eq!(
        skipped_text(&left[..1]),
        "Discarded the rest; left alone, discard by hand: nested/"
    );
}
