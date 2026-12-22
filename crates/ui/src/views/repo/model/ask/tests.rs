use std::sync::Arc;

use super::super::fixtures::{kinds, loaded};
use super::super::{Doc, EditorInput, Input, Msg};
use super::*;
use mono_core::editor::Command;
use mono_core::layout::splits::Axis;

fn with_files(files: &[&str]) -> RepoModel {
    let mut m = loaded();
    for rel in files {
        m.update(Msg::OpenAt((*rel).into(), 1));
        m.update(Msg::DocLoaded(
            (*rel).into(),
            Ok(Arc::new(crate::testing::editor_model(rel, "a\n"))),
        ));
    }
    m
}

fn type_in(m: &mut RepoModel, group: u32, rel: &str) {
    m.update(Msg::Edit {
        group,
        rel: rel.into(),
        input: EditorInput {
            input: Input::Command(Command::Type("x".into())),
            rows: 10,
            cols: 40,
        },
    });
}

fn file(rel: &str) -> Tab {
    Tab::File(rel.into())
}

fn run_saves(m: &mut RepoModel, fx: Vec<Effect>, dir: &std::path::Path) -> Vec<Effect> {
    let mut out = Vec::new();
    for e in fx {
        if let Effect::Save(rel, job) = e {
            let path = dir.join(&rel);
            crate::testing::put(&path, "a\n");
            out.extend(m.update(Msg::Saved(rel, job.run(&path))));
        }
    }
    out
}

#[test]
fn closing_a_clean_tab_does_not_ask() {
    let mut m = with_files(&["a.txt"]);
    m.update(Msg::CloseTab(file("a.txt")));
    assert!(m.ask.is_none() && !m.tabs.shows(&file("a.txt")));
}

#[test]
fn closing_a_dirty_tab_asks_and_cancel_keeps_everything() {
    let mut m = with_files(&["a.txt"]);
    type_in(&mut m, 0, "a.txt");
    assert!(m.update(Msg::CloseTab(file("a.txt"))).is_empty());
    let ask = m.ask.clone().expect("asked");
    assert_eq!(ask.files, ["a.txt"]);
    assert!(m.tabs.shows(&file("a.txt")), "nothing closed yet");
    m.update(Msg::Answer(Answer::Cancel));
    assert!(m.ask.is_none() && m.tabs.shows(&file("a.txt")));
    assert!(m.editors.model("a.txt").unwrap().is_dirty());
    m.update(Msg::CloseTab(file("a.txt")));
    m.update(Msg::Escape);
    assert!(m.ask.is_none() && m.tabs.shows(&file("a.txt")));
}

#[test]
fn dont_save_drops_the_edits_and_closes() {
    let mut m = with_files(&["a.txt"]);
    type_in(&mut m, 0, "a.txt");
    m.update(Msg::CloseTab(file("a.txt")));
    m.update(Msg::Answer(Answer::Discard));
    assert!(m.ask.is_none());
    assert!(!m.tabs.shows(&file("a.txt")));
    assert!(!m.editors.docs.contains_key("a.txt"), "the edits are gone");
}

#[test]
fn save_writes_then_closes_and_a_failed_save_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_files(&["a.txt"]);
    type_in(&mut m, 0, "a.txt");
    m.update(Msg::CloseTab(file("a.txt")));
    let fx = m.update(Msg::Answer(Answer::Save));
    assert_eq!(kinds(&fx), ["save"]);
    assert!(m.ask.as_ref().unwrap().saving);
    assert!(m.editors.saving_any());
    assert!(m.update(Msg::Answer(Answer::Save)).is_empty());
    run_saves(&mut m, fx, dir.path());
    assert!(m.ask.is_none());
    assert!(!m.tabs.shows(&file("a.txt")));
    assert_eq!(
        crate::testing::read(dir.path().join("a.txt")).as_deref(),
        Some("xa\n")
    );
    let mut m = with_files(&["b.txt"]);
    type_in(&mut m, 0, "b.txt");
    m.update(Msg::CloseTab(file("b.txt")));
    let fx = m.update(Msg::Answer(Answer::Save));
    let [Effect::Save(rel, job)] = fx.as_slice() else {
        panic!("{:?}", kinds(&fx));
    };
    m.update(Msg::Saved(rel.clone(), job.lost()));
    let ask = m.ask.as_ref().expect("still asking");
    assert!(!ask.saving, "the buttons are back");
    assert!(m.tabs.shows(&file("b.txt")));
    assert!(!m.errors.is_empty(), "the card says why");
}

#[test]
fn another_tab_of_the_file_keeps_it_so_no_question() {
    let mut m = with_files(&["a.txt"]);
    type_in(&mut m, 0, "a.txt");
    m.update(Msg::Split(SplitAct::Split(Axis::Row)));
    let groups: Vec<u32> = m.tabs.layout().groups().iter().map(|g| g.id).collect();
    assert_eq!(groups.len(), 2);
    let ix = |m: &RepoModel, g: u32| {
        m.tabs
            .layout()
            .group(g)
            .and_then(|grp| grp.tabs.iter().position(|t| *t == file("a.txt")))
            .unwrap()
    };
    let i = ix(&m, groups[1]);
    m.update(Msg::Split(SplitAct::Close {
        group: groups[1],
        ix: i,
    }));
    assert!(m.ask.is_none(), "the other group still shows it");
    let i = ix(&m, groups[0]);
    m.update(Msg::Split(SplitAct::Close {
        group: groups[0],
        ix: i,
    }));
    assert!(m.ask.is_some());
}

#[test]
fn closing_a_group_asks_once_for_all_its_dirty_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_files(&["a.txt", "b.txt", "c.txt"]);
    type_in(&mut m, 0, "a.txt");
    type_in(&mut m, 0, "c.txt");
    m.update(Msg::Split(SplitAct::CloseGroup));
    let ask = m.ask.clone().expect("asked");
    assert_eq!(ask.files, ["a.txt", "c.txt"]);
    assert!(matches!(ask.closing, Closing::Group(_)));
    let fx = m.update(Msg::Answer(Answer::Save));
    assert_eq!(kinds(&fx), ["save", "save"]);
    let more = run_saves(&mut m, fx, dir.path());
    assert!(!kinds(&more).contains(&"save"));
    assert!(m.ask.is_none());
    assert!(m.tabs.layout().groups().iter().all(|g| g.tabs.is_empty()));
}

#[test]
fn quitting_lists_and_saves_every_dirty_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_files(&["b.txt", "a.txt"]);
    assert!(m.editors.dirty_files().is_empty());
    type_in(&mut m, 0, "a.txt");
    m.update(Msg::FocusTab(file("b.txt")));
    type_in(&mut m, 0, "b.txt");
    assert_eq!(m.editors.dirty_files(), ["a.txt", "b.txt"]);
    let fx = m.update(Msg::SaveAll);
    assert_eq!(kinds(&fx), ["save", "save"]);
    run_saves(&mut m, fx, dir.path());
    assert!(m.editors.dirty_files().is_empty() && !m.editors.saving_any());
    assert!(m.answer(Answer::Save).is_empty());
}

#[test]
fn a_read_only_file_never_asks_and_a_closed_tab_is_not_closed_twice() {
    let mut m = with_files(&["a.txt"]);
    type_in(&mut m, 0, "a.txt");
    m.update(Msg::CloseTab(file("a.txt")));
    let group = m.tabs.focus_group();
    m.tabs.act(SplitAct::Close { group, ix: 0 });
    let fx = m.update(Msg::Answer(Answer::Discard));
    assert!(kinds(&fx).is_empty());
    let mut m = loaded();
    m.update(Msg::OpenAt("x.txt".into(), 1));
    m.editors.docs.insert(
        "x.txt".into(),
        Doc::Failed(super::super::ErrorCard::plain("t", "d")),
    );
    m.update(Msg::CloseTab(file("x.txt")));
    assert!(m.ask.is_none());
}

#[test]
fn a_second_close_waits_for_the_open_question() {
    let mut m = with_files(&["a.txt", "b.txt"]);
    type_in(&mut m, 0, "a.txt");
    type_in(&mut m, 0, "b.txt");
    m.update(Msg::CloseTab(file("a.txt")));
    m.update(Msg::CloseTab(file("b.txt")));
    let ask = m.ask.clone().unwrap();
    assert_eq!(ask.files, ["a.txt"], "the first question stays");
    assert!(matches!(ask.closing, Closing::Tab { ref tab, .. } if *tab == file("a.txt")));
}

#[test]
fn a_file_dirtied_after_the_question_opened_is_asked_about_again() {
    let mut m = with_files(&["a.txt", "b.txt"]);
    type_in(&mut m, 0, "a.txt");
    m.update(Msg::Split(SplitAct::CloseGroup));
    assert_eq!(m.ask.as_ref().unwrap().files, ["a.txt"]);
    type_in(&mut m, 0, "b.txt");
    assert!(m.update(Msg::Answer(Answer::Discard)).is_empty());
    assert_eq!(
        m.ask.as_ref().unwrap().files,
        ["a.txt", "b.txt"],
        "asked again, naming both"
    );
    assert!(m.editors.model("b.txt").is_some(), "nothing dropped yet");
    m.update(Msg::Answer(Answer::Discard));
    assert!(m.ask.is_none());
    let dir = tempfile::tempdir().unwrap();
    let mut m = with_files(&["a.txt"]);
    type_in(&mut m, 0, "a.txt");
    m.update(Msg::CloseTab(file("a.txt")));
    let fx = m.save_dirty();
    run_saves(&mut m, fx, dir.path());
    m.update(Msg::Answer(Answer::Save));
    assert!(m.ask.is_none() && !m.tabs.shows(&file("a.txt")));
}

#[test]
fn close_others_keeps_the_pressed_tab_and_asks_about_a_dirty_one_first() {
    let mut m = with_files(&["a.txt", "b.txt", "c.txt"]);
    type_in(&mut m, 0, "a.txt");
    type_in(&mut m, 0, "c.txt");
    let g = m.tabs.focus_group();
    let ix = m
        .tabs
        .layout()
        .group(g)
        .unwrap()
        .tabs
        .iter()
        .position(|t| *t == file("b.txt"))
        .unwrap();
    let before = m.tabs.layout().group(g).unwrap().tabs.len();
    m.update(Msg::Split(SplitAct::CloseOthers { group: g, ix }));
    let ask = m.ask.clone().expect("a dirty tab is not closed silently");
    assert_eq!(ask.files, ["a.txt", "c.txt"]);
    assert_eq!(
        m.tabs.layout().group(g).unwrap().tabs.len(),
        before,
        "nothing closed before the answer"
    );
    m.update(Msg::Answer(Answer::Discard));
    assert_eq!(m.tabs.layout().group(g).unwrap().tabs, vec![file("b.txt")]);
    assert_eq!(m.tabs.active(), Some(&file("b.txt")));
}
