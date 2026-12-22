use std::sync::Arc;

use mono_core::editor::Command;

use super::*;
use crate::tabs::Tab;
use crate::testing::simulator;
use crate::views::repo::model::{self, RepoAction, RepoModel};
use crate::views::repo::tests::view_with_model;
use crate::views::session::SessionEnv;
use crate::views::session::grid::GridSnap;

fn project() -> (RepoView, tokio::runtime::Runtime) {
    let (v, rt) = view_with_model(RepoModel::default());
    let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
    (v.with_sessions(Arc::new(fake), SessionEnv::default()), rt)
}

fn drawn(v: &mut RepoView, tab: session::model::TabId) {
    let frame = Arc::new(GridSnap::default());
    let _ = v.update(Msg::Term(session::Msg::Frame(tab, frame)));
}

#[test]
fn the_toggle_opens_a_shell_in_the_root_and_hides_the_pane() {
    let (mut v, _rt) = project();
    assert!(!v.term.terminal_open());
    assert_eq!(v.terminal_dir(), PathBuf::from("/r"));
    let _ = v.update(Msg::ToggleTerminal);
    assert!(v.term.terminal_open());
    assert_eq!(v.term_page.model.tabs.len(), 1);
    assert_eq!(v.term_page.model.tabs[0].title, "r — shell");
    let _ = v.perform(RepoAction::ToggleTerminal);
    assert!(!v.term.terminal_open());
    let _ = v.perform(RepoAction::ToggleTerminal);
    assert_eq!(v.term_page.model.tabs.len(), 1, "no second shell");
    assert!(v.available(RepoAction::ToggleTerminal));
}

#[test]
fn a_bottom_shell_takes_the_keys_from_a_session_shell_and_ctrl_w_closes_it() {
    let (mut v, _rt) = project();
    let _ = v.new_terminal();
    let top = v.session_page.model.active.unwrap();
    let _ = v.update(Msg::Session(session::Msg::Frame(top, Arc::default())));
    assert!(v.terminal_keys() && !v.bottom_keys());
    let _ = v.toggle_terminal();
    let tab = v.term_page.model.active.unwrap();
    drawn(&mut v, tab);
    assert!(v.bottom_keys());
    assert!(!v.session_page.terminal_focused(), "one shell has the keys");
    assert!(v.session_zoomable());
    let _ = v.session_zoom().unwrap();
    assert!(v.session_zoomed(), "the bottom pane zoomed");
    let _ = v.session_zoom().unwrap();
    assert!(!v.session_zoomed());
    let _ = v.update(Msg::Session(session::Msg::Focus(Focus::Terminal(top))));
    assert!(!v.bottom_keys(), "the session's shell took them back");
    drawn(&mut v, tab);
    let _ = v.update(Msg::Term(session::Msg::Focus(Focus::Terminal(tab))));
    assert!(v.bottom_keys());
    let _ = v.bottom_close();
    assert!(v.term_page.model.tabs.is_empty());
    assert!(
        !v.term.terminal_open(),
        "closing the last shell hides the pane"
    );
    let _ = v.bottom_close();
    assert_eq!(v.end_all_shells().len(), 0, "the shells never started");
}

#[test]
fn open_in_terminal_starts_in_the_folder_and_the_divider_keeps_a_share() {
    let (mut v, _rt) = project();
    let _ = v.open_terminal_at("src");
    assert!(v.term.terminal_open());
    assert_eq!(v.term_page.model.tabs.len(), 1);
    assert!((v.term.terminal_ratio() - MAIN_SHARE).abs() < f32::EPSILON);
    let _ = v.update(Msg::TermResize(300.0, 600.0));
    assert!((v.term.terminal_ratio() - 0.5).abs() < f32::EPSILON);
    v.term.terminal_resized(1.0, 600.0);
    assert!(
        (v.term.terminal_ratio() - 0.1).abs() < f32::EPSILON,
        "clamped"
    );
    v.term.terminal_resized(1.0, 0.0);
    assert!(
        (v.term.terminal_ratio() - 0.1).abs() < f32::EPSILON,
        "no size: kept"
    );
}

#[test]
fn send_to_terminal_takes_the_cursors_line_or_the_selection() {
    let mut m = crate::testing::editor_model("run.sh", "echo acme\nls -la\n");
    assert_eq!(send_text(m.doc()).as_deref(), Some("echo acme"));
    m.command(Command::SelectAll);
    assert_eq!(send_text(m.doc()).as_deref(), Some("echo acme\nls -la"));
    let blank = crate::testing::editor_model("blank.sh", "\n");
    assert_eq!(send_text(blank.doc()), None);
}

#[test]
fn send_to_terminal_from_the_editor_opens_a_shell_that_gets_the_line() {
    let (mut v, _rt) = project();
    assert!(!v.available(RepoAction::SendToTerminal), "no file");
    let _ = v.perform(RepoAction::SendToTerminal);
    assert!(!v.term.terminal_open(), "nothing to send");
    v.model.tabs.open(Tab::File("run.sh".into()));
    let doc = crate::testing::editor_model("run.sh", "make test\n");
    v.model
        .editors
        .docs
        .insert("run.sh".into(), model::Doc::Open(Box::new(doc)));
    assert!(v.available(RepoAction::SendToTerminal));
    let _ = v.perform(RepoAction::SendToTerminal);
    assert!(v.term.terminal_open());
    assert_eq!(v.term_page.model.tabs.len(), 1, "a shell for the paste");
}

#[test]
fn a_transcript_code_block_goes_to_the_bottom_pane() {
    let (mut v, _rt) = project();
    let _ = v.update(Msg::Session(session::Msg::SendText("ls".into())));
    assert!(v.term.terminal_open());
    assert_eq!(v.term_page.model.tabs.len(), 1);
    assert!(
        v.session_page.model.tabs.is_empty(),
        "not the Sessions page"
    );
}

#[test]
fn the_status_bar_toggle_says_terminal_and_sends_the_toggle() {
    let (mut v, _rt) = project();
    let l = Look::DEFAULT;
    let items: Element<'_, Msg> = iced::widget::row(v.status_right(l)).into();
    let mut ui = simulator(items);
    ui.click(super::super::status_view::TERMINAL).unwrap();
    let sent: Vec<Msg> = ui.into_messages().collect();
    assert!(matches!(sent.as_slice(), [Msg::ToggleTerminal]));
    let _ = v.toggle_terminal();
    let pane = v.terminal_pane(l);
    let mut ui = simulator(pane);
    assert!(ui.find("r — shell").is_ok(), "the pane's tab");
    assert!(ui.find("SHELL is not set").is_ok());
}

#[test]
fn the_pane_stays_while_a_shell_is_left_or_the_problems_list_is_open() {
    let (mut v, _rt) = project();
    let _ = v.update(Msg::ToggleTerminal);
    let _ = v.term_msg(session::Msg::NewShell, None);
    let first = v.term_page.model.tabs[0].id;
    let _ = v.term_msg(session::Msg::Close(first), None);
    assert!(v.term.terminal_open(), "one shell is left");
    let _ = v.term.show_problems();
    let last = v.term_page.model.tabs[0].id;
    let _ = v.term_msg(session::Msg::Close(last), None);
    assert!(v.term.terminal_open(), "the problems list keeps the pane");
    let _ = v.hide_problems();
    assert!(!v.term.terminal_open());
}
